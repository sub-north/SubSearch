//! The diagnostic runs the same executable in a separate child process, before
//! frame creation. The only data returned to Settings is a typed local report.
use super::{Check, Issue, Provider, Report, State, probe};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Security::Cryptography::CryptHashCertificate2,
        System::SystemInformation::GetSystemDirectoryW,
    },
    core::w,
};

struct Package {
    archive: &'static str,
    release: &'static str,
    hash: &'static str,
    size: u64,
    popup: &'static str,
}
const BITWARDEN: Package = Package {
    archive: ARCHIVE,
    release: RELEASE,
    hash: HASH,
    size: SIZE,
    popup: "popup/index.html",
};
const ARCHIVE: &str = "oss-dist-chrome-2026.11.1.zip";
const RELEASE: &str = "https://github.com/bitwarden/clients/releases/download/browser-v2026.11.1/oss-dist-chrome-2026.11.1.zip";
const HASH: &str = "18444dfc673d1869fbcde50faf3225536e669a37f58d0142d9c4204c19320425";
const SIZE: u64 = 34_208_417;
const NO_WINDOW: u32 = 0x08000000;

pub fn open_desktop() -> Result<(), String> {
    let exe=[("ProgramFiles",r"Bitwarden\Bitwarden.exe"),("LOCALAPPDATA",r"Programs\Bitwarden\Bitwarden.exe")]
        .into_iter().filter_map(|(key,path)|Some(PathBuf::from(std::env::var_os(key)?).join(path)))
        .find(|p|p.is_absolute() && p.is_file())
        .ok_or("Bitwarden was not found in its usual install folders. Open it from Start or use Get Bitwarden.")?;
    Command::new(exe)
        .spawn()
        .map(|_| ())
        .map_err(|_| "Windows could not launch Bitwarden. Try the Start menu.".into())
}

pub(super) fn system_tool(name: &str) -> Option<Command> {
    use std::os::windows::ffi::OsStringExt;
    let mut chars = [0; 512];
    // SAFETY: owned buffer, capacity measured in UTF-16 code units.
    let len = unsafe { GetSystemDirectoryW(chars.as_mut_ptr(), chars.len() as u32) } as usize;
    if len == 0 || len >= chars.len() {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&chars[..len])).join(name);
    let mut cmd = Command::new(path);
    cmd.creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Some(cmd)
}

fn digest(bytes: &[u8]) -> Option<String> {
    let mut hash = [0u8; 32];
    let mut size = 32;
    let len = bytes.len().try_into().ok()?;
    // SAFETY: Crypt32 hashes the complete byte buffer synchronously.
    let ok = unsafe {
        CryptHashCertificate2(
            w!("SHA256"),
            0,
            std::ptr::null(),
            bytes.as_ptr(),
            len,
            hash.as_mut_ptr(),
            &mut size,
        )
    };
    (ok != 0 && size == 32).then(|| hash.iter().map(|b| format!("{b:02x}")).collect())
}

fn verified(path: &Path, package: &Package) -> Result<File, Issue> {
    // Permit readers only until tar has finished with these exact bytes.
    let mut file = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| Issue::Hash)?;
    if file.metadata().map_err(|_| Issue::Hash)?.len() != package.size {
        return Err(Issue::Hash);
    }
    let mut bytes = Vec::with_capacity(package.size as usize);
    file.read_to_end(&mut bytes).map_err(|_| Issue::Hash)?;
    if digest(&bytes).as_deref() != Some(package.hash) {
        return Err(Issue::Hash);
    }
    Ok(file)
}

fn prepare(root: &Path, report: &mut Report, package: &Package) -> Result<PathBuf, Issue> {
    let offline = std::env::current_exe()
        .map_err(|_| Issue::Folder)?
        .with_file_name(package.archive);
    let zip = root.join("release.zip");
    if offline.try_exists().map_err(|_| Issue::Hash)? {
        if !offline.is_file() || offline.metadata().map_err(|_| Issue::Hash)?.len() != package.size
        {
            return Err(Issue::Hash);
        }
        fs::copy(offline, &zip).map_err(|_| Issue::Folder)?;
    } else {
        let status = system_tool("curl.exe")
            .ok_or(Issue::Download)?
            .current_dir(root)
            .args([
                "-q",
                "--fail",
                "--silent",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "12",
                "--max-time",
                "90",
                "--max-filesize",
                &package.size.to_string(),
                "--output",
                "release.zip",
                package.release,
            ])
            .status()
            .map_err(|_| Issue::Download)?;
        if !status.success() {
            return Err(Issue::Download);
        }
    }
    let _verified = verified(&zip, package)?;
    report.checks.push(Check::Verified);
    let ext = root.join("extension");
    fs::create_dir(&ext).map_err(|_| Issue::Folder)?;
    let status = system_tool("tar.exe")
        .ok_or(Issue::Extract)?
        .current_dir(root)
        .env_remove("TAR_OPTIONS")
        .args(["-xf", "release.zip", "-C", "extension"])
        .status()
        .map_err(|_| Issue::Extract)?;
    if !status.success()
        || !ext.join("manifest.json").is_file()
        || !ext.join(package.popup).is_file()
    {
        return Err(Issue::Extract);
    }
    Ok(ext)
}

fn scratch() -> Result<PathBuf, Issue> {
    // SAFETY: CoCreateGuid writes a new GUID without a COM apartment.
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| Issue::Folder)?;
    let path = std::env::temp_dir().join(format!("SubSearch-Check-{guid:?}"));
    if !path.is_absolute() {
        return Err(Issue::Folder);
    }
    fs::create_dir(&path).map_err(|_| Issue::Folder)?;
    Ok(path)
}

fn cleanup(root: &Path) -> bool {
    for _ in 0..32 {
        match fs::remove_dir_all(root) {
            Ok(()) => return true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            _ => sleep(Duration::from_millis(125)),
        }
    }
    false
}

fn perform(provider: Provider) -> Report {
    let mut r = Report::default();
    let Ok(root) = scratch() else {
        return Report::failed(Issue::Folder);
    };
    let package = match provider {
        Provider::Bitwarden => &BITWARDEN,
    };
    r.issue = prepare(&root, &mut r, package)
        .and_then(|ext| probe::run(&root, &ext, &mut r, provider))
        .err();
    r.cleanup = Some(cleanup(&root));
    r.state = if r.complete_for(provider) {
        State::Passed
    } else if r.checks.contains(&Check::Enabled) {
        State::Partial
    } else {
        State::Failed
    };
    r
}

pub fn check_process(provider: Provider) -> i32 {
    let report = perform(provider);
    if let Ok(data) = serde_json::to_vec(&report) {
        let _ = std::io::stdout().write_all(&data);
        let _ = std::io::stdout().flush();
    }
    if report.complete_for(provider) { 0 } else { 2 }
}

fn child(provider: Provider) -> Result<Report, Issue> {
    let mut cmd = Command::new(std::env::current_exe().map_err(|_| Issue::Helper)?);
    cmd.arg(match provider {
        Provider::Bitwarden => "--bitwarden-check",
    })
    .creation_flags(NO_WINDOW)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    // Do not inherit the regular browser's automation or user-data overrides.
    for name in [
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    ] {
        cmd.env_remove(name);
    }
    let mut child = cmd.spawn().map_err(|_| Issue::Helper)?;
    let start = Instant::now();
    loop {
        if child.try_wait().map_err(|_| Issue::Helper)?.is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(175) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Issue::Timeout);
        }
        sleep(Duration::from_millis(100));
    }
    let out = child.wait_with_output().map_err(|_| Issue::Helper)?;
    let r: Report = serde_json::from_slice(&out.stdout).map_err(|_| Issue::Helper)?;
    if !matches!(out.status.code(), Some(0 | 2))
        || r.complete_for(provider) != out.status.success()
        || (r.state == State::Passed) != r.complete_for(provider)
    {
        return Err(Issue::Helper);
    }
    Ok(r)
}

pub fn launch(provider: Provider) -> Report {
    child(provider).unwrap_or_else(|issue| Report {
        cleanup: Some(false),
        ..Report::failed(issue)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashing_and_rejection_are_local() {
        assert_eq!(
            digest(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        let dir = scratch().unwrap();
        let zip = dir.join("release.zip");
        fs::write(&zip, b"wrong").unwrap();
        assert_eq!(verified(&zip, &BITWARDEN).unwrap_err(), Issue::Hash);
        File::create(&zip).unwrap().set_len(SIZE).unwrap();
        assert_eq!(verified(&zip, &BITWARDEN).unwrap_err(), Issue::Hash);
        assert!(cleanup(&dir));
        assert!(!dir.exists());
    }
    #[test]
    fn temp_folders_are_distinct_and_cleanup_is_scoped() {
        let a = scratch().unwrap();
        let b = scratch().unwrap();
        assert_ne!(a, b);
        assert!(cleanup(&a));
        assert!(b.is_dir());
        assert!(cleanup(&b));
    }
}
