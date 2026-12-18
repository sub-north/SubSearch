//! The original executable is the permanent entry point. A release occupies a
//! separate folder. Only the small active record is switched after a good boot.
#[cfg(windows)]
mod http;
mod manifest;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
pub use runtime::{Control, launcher, redirect, restart};
#[cfg(test)]
mod tests;

use manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const RELEASES: &str = "https://github.com/sub-north/sub-search-releases/releases";
const BUILD: u32 = 9003;
const UPDATES: &str = "Sub Search Updates";
const EXE: &str = "Sub Search.exe";
const DLL: &str = "WebView2Loader.dll";
const NOTE: &str = "update.json";
const STATE: &str = "active.json";

#[derive(Serialize, Debug, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(not(windows), allow(dead_code))]
enum Phase {
    Checking,
    Downloading,
    Ready,
    Current,
    Unavailable,
    Rejected,
    Rollback,
    Updated,
    Paused,
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Ledger {
    active: u32,
    previous: u32,
    failed: u32,
}

struct Installation {
    root: PathBuf,
    key: [u8; 32],
}

// Retain read-only handles while starting a verified release.
struct Checked {
    program: PathBuf,
    manifest: Manifest,
    _exe: File,
    _dll: File,
}
fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}
fn directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && ordinary(&m) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(io::Error::other("Cannot use the update folder")),
    }
}
fn read(path: &Path, max: usize) -> io::Result<(Vec<u8>, File)> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || !ordinary(&m) || m.len() > max as u64 {
        return Err(io::Error::other("Not a regular update file"));
    }
    let mut data = Vec::with_capacity(m.len() as usize);
    (&mut file).take(max as u64 + 1).read_to_end(&mut data)?;
    if data.len() != m.len() as usize {
        return Err(io::Error::other("Incomplete update file"));
    }
    Ok((data, file))
}
fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()
}

impl Installation {
    fn dir(&self) -> PathBuf {
        self.root.join(UPDATES)
    }
    fn slot(&self, n: u32) -> PathBuf {
        self.dir().join(format!("build-{n}"))
    }
    fn ledger(&self) -> io::Result<Ledger> {
        if !directory(&self.dir())? {
            return Ok(Ledger::default());
        }
        match read(&self.dir().join(STATE), 1024) {
            Ok((raw, _)) => Ok(serde_json::from_slice(&raw)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Ledger::default()),
            Err(e) => Err(e),
        }
    }
    fn record(&self, l: &Ledger) -> io::Result<()> {
        if !directory(&self.dir())? {
            return Err(io::Error::other("Missing update folder"));
        }
        crate::store::write_data(&self.dir().join(STATE), l)
    }
    fn checked(&self, n: u32) -> Option<Checked> {
        let slot = self.slot(n);
        if n == 0 || !directory(&self.dir()).ok()? || !directory(&slot).ok()? {
            return None;
        }
        let (raw, _) = read(&slot.join(NOTE), 8192).ok()?;
        let manifest = manifest::verify(&raw, &self.key).ok()?;
        if manifest.build != n {
            return None;
        }
        let program = slot.join(EXE);
        let (app, exe) = read(&program, manifest.exe_bytes as usize).ok()?;
        let (loader, dll) = read(&slot.join(DLL), manifest.dll_bytes as usize).ok()?;
        manifest.verify_files(&app, &loader).then_some(Checked {
            program,
            manifest,
            _exe: exe,
            _dll: dll,
        })
    }

    fn check(
        &self,
        mut get: impl FnMut(&str, usize) -> Result<Vec<u8>, ()>,
        downloading: impl FnOnce(),
    ) -> Result<Option<Manifest>, Phase> {
        let l = self.ledger().map_err(|_| Phase::Paused)?;
        let raw = get(&format!("{RELEASES}/latest/download/{NOTE}"), 8192)
            .map_err(|_| Phase::Unavailable)?;
        let m = manifest::verify(&raw, &self.key).map_err(|_| Phase::Rejected)?;
        if l.failed != 0 && m.build <= l.failed {
            return Err(Phase::Rollback);
        }
        if m.build <= BUILD.max(l.active) {
            return Ok(None);
        }
        let target = self.slot(m.build);
        if m.build == l.previous {
            return Err(Phase::Rejected);
        }
        if directory(&target).map_err(|_| Phase::Paused)? {
            match self.checked(m.build) {
                Some(app) if app.manifest == m => return Ok(Some(m)),
                Some(_) => return Err(Phase::Rejected),
                None => {
                    // A leftover folder for a build that is not active or
                    // previous is damaged or incomplete. Discard only its
                    // recognized files so it can be downloaded again.
                    self.discard(&target).map_err(|_| Phase::Paused)?;
                }
            }
        }
        downloading();
        let base = format!("{RELEASES}/download/build-{}", m.build);
        let exe = get(&format!("{base}/Sub-Search.exe"), m.exe_bytes as usize)
            .map_err(|_| Phase::Unavailable)?;
        let dll =
            get(&format!("{base}/{DLL}"), m.dll_bytes as usize).map_err(|_| Phase::Unavailable)?;
        if !m.verify_files(&exe, &dll) {
            return Err(Phase::Rejected);
        }
        self.stage(&target, &raw, &exe, &dll)
            .map_err(|_| Phase::Paused)?;
        Ok(Some(m))
    }

    fn discard(&self, slot: &Path) -> io::Result<()> {
        if !directory(slot)? {
            return Ok(());
        }
        for part in [EXE, DLL, NOTE] {
            match fs::remove_file(slot.join(part)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        fs::remove_dir(slot)
    }

    fn stage(&self, target: &Path, raw: &[u8], exe: &[u8], dll: &[u8]) -> io::Result<()> {
        let dir = self.dir();
        if !directory(&dir)? {
            fs::create_dir(&dir)?;
        }
        let temp = dir.join(format!(".download-{}-{}", std::process::id(), nonce()));
        fs::create_dir(&temp)?;
        let result = (|| {
            write_file(&temp.join(EXE), exe)?;
            write_file(&temp.join(DLL), dll)?;
            write_file(&temp.join(NOTE), raw)?;
            fs::rename(&temp, target)
        })();
        if result.is_err() {
            for part in [EXE, DLL, NOTE] {
                let _ = fs::remove_file(temp.join(part));
            }
            let _ = fs::remove_dir(temp);
        }
        result
    }

    fn apply(&self, n: u32, healthy: impl FnOnce(&Path) -> bool) -> Result<(), ()> {
        let mut l = self.ledger().map_err(|_| ())?;
        if n <= BUILD.max(l.active).max(l.failed) {
            return Err(());
        }
        let checked = self.checked(n).ok_or(())?;
        // Never point the normal launcher at a trial build. A crash or power
        // loss before confirmation leaves the old version selected.
        if !healthy(&checked.program) {
            l.failed = n;
            let _ = self.record(&l);
            return Err(());
        }
        let obsolete = l.previous;
        l.previous = l.active;
        l.active = n;
        l.failed = 0;
        self.record(&l).map_err(|_| ())?;
        if obsolete > 0 && obsolete < l.previous && self.checked(obsolete).is_some() {
            let old = self.slot(obsolete);
            // Remove only recognized, superseded application files.
            for part in [EXE, DLL, NOTE] {
                let _ = fs::remove_file(old.join(part));
            }
            let _ = fs::remove_dir(old);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Trial,
    Rollback,
    Tool,
}

#[derive(Default)]
struct LaunchGate(std::cell::Cell<bool>);
impl LaunchGate {
    fn begin(&self, mode: Mode) -> bool {
        mode == Mode::Normal && !self.0.replace(true)
    }
}

impl Installation {
    fn next_program(&self) -> io::Result<Option<Checked>> {
        let l = self.ledger()?;
        if l.active <= BUILD {
            return Ok(None);
        }
        if let Some(app) = self.checked(l.active) {
            return Ok(Some(app));
        }
        let previous = (l.previous > BUILD && l.previous < l.active)
            .then(|| self.checked(l.previous))
            .flatten();
        self.record(&Ledger {
            active: previous.as_ref().map_or(0, |app| app.manifest.build),
            previous: 0,
            failed: l.failed.max(l.active),
        })?;
        Ok(previous)
    }
}
