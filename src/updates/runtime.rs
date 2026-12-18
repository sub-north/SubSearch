//! Windows lifecycle. No task, service, scheduled polling or background
//! launcher. The previous process lives only through a requested handoff.
use super::*;
use std::{
    cell::Cell,
    env,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

const KEY: [u8; 32] = *include_bytes!("../../assets/update-public-key.bin");
const TRIAL: &str = "--sub-search-update-trial";
const ROLLBACK: &str = "--sub-search-update-rollback";
const ACK: &[u8; 16] = b"Sub Search ready";

fn mode() -> Mode {
    match env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some(TRIAL) => Mode::Trial,
        Some(ROLLBACK) => Mode::Rollback,
        Some("--load-home" | "--bitwarden-check" | "--candidate") => Mode::Tool,
        _ => Mode::Normal,
    }
}

fn launcher_path(exe: &Path) -> Option<PathBuf> {
    let folder = exe.parent()?;
    let root = if folder.file_name()?.to_str() == Some(&format!("build-{BUILD}"))
        && folder.parent()?.file_name()?.to_str() == Some(UPDATES)
    {
        folder.parent()?.parent()?
    } else {
        folder
    };
    Some(root.join(EXE))
}

pub fn launcher() -> Option<PathBuf> {
    launcher_path(&env::current_exe().ok()?)
}

fn here() -> Option<Installation> {
    Some(Installation {
        root: launcher()?.parent()?.to_owned(),
        key: KEY,
    })
}

fn program(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    if let Some(dir) = path.parent() {
        cmd.current_dir(dir);
    }
    cmd
}

// Launch the selected build for the same user intent. App mode keeps its app
// id across the handoff; other launcher flags are not copied.
fn handoff(path: &Path, args: impl IntoIterator<Item = std::ffi::OsString>) -> Command {
    let mut cmd = program(path);
    cmd.args(crate::webapps::updater_args(args));
    cmd
}

pub fn redirect() -> bool {
    if mode() != Mode::Normal {
        return false;
    }
    let Some(i) = here() else { return false };
    if let Ok(Some(app)) = i.next_program() {
        return handoff(&app.program, env::args_os().skip(1))
            .spawn()
            .is_ok();
    }
    false
}

#[derive(Clone)]
struct Progress {
    phase: Phase,
    next: Option<Manifest>,
}
impl Progress {
    fn new(phase: Phase) -> Self {
        Self { phase, next: None }
    }
}

pub struct Control {
    gate: LaunchGate,
    slot: Arc<Mutex<Progress>>,
    trial: Cell<bool>,
    requested: Cell<Option<u32>>,
}
impl Default for Control {
    fn default() -> Self {
        let mode = mode();
        let phase = match mode {
            Mode::Trial => Phase::Updated,
            Mode::Rollback => Phase::Rollback,
            Mode::Tool => Phase::Paused,
            Mode::Normal => Phase::Checking,
        };
        Self {
            gate: LaunchGate::default(),
            slot: Arc::new(Mutex::new(Progress::new(phase))),
            trial: Cell::new(mode == Mode::Trial),
            requested: Cell::default(),
        }
    }
}
impl Control {
    pub fn is_trial(&self) -> bool {
        self.trial.get()
    }
    pub fn acknowledge(&self) -> bool {
        if !self.trial.take() {
            return false;
        }
        let mut stdout = io::stdout().lock();
        stdout.write_all(ACK).and_then(|_| stdout.flush()).is_ok()
    }
    pub fn start(&self, notify: impl Fn() + Send + 'static) {
        if !self.gate.begin(mode()) {
            return;
        }
        let slot = self.slot.clone();
        if thread::Builder::new()
            .name("Sub Search launch update".into())
            .spawn(move || {
                let set = |progress| {
                    if let Ok(mut p) = slot.lock() {
                        *p = progress;
                    }
                    notify();
                };
                let result = here()
                    .ok_or(Phase::Paused)
                    .and_then(|i| i.check(http::get, || set(Progress::new(Phase::Downloading))));
                set(match result {
                    Ok(Some(m)) => Progress {
                        phase: Phase::Ready,
                        next: Some(m),
                    },
                    Ok(None) => Progress::new(Phase::Current),
                    Err(reason) => Progress::new(reason),
                })
            })
            .is_err()
            && let Ok(mut p) = self.slot.lock()
        {
            *p = Progress::new(Phase::Unavailable);
        }
    }
    pub fn snapshot(&self) -> serde_json::Value {
        let p = self
            .slot
            .lock()
            .map(|p| p.clone())
            .unwrap_or_else(|_| Progress::new(Phase::Unavailable));
        serde_json::json!({"phase":p.phase,"version":env!("CARGO_PKG_VERSION"),"next":p.next.map(|m|m.version)})
    }
    pub fn ready(&self) -> Option<u32> {
        self.slot.lock().ok()?.next.as_ref().map(|m| m.build)
    }
    pub fn request(&self, build: u32) {
        if self.ready() == Some(build) {
            self.requested.set(Some(build))
        }
    }
    pub fn requested(&self) -> Option<u32> {
        self.requested.get()
    }
}

// The trial runs with its frame hidden until WebView2 has created a real
// controller. Only this child owns the write end of the acknowledgement pipe.
fn boot(path: &Path) -> bool {
    let Ok(mut child) = program(path).arg(TRIAL).stdout(Stdio::piped()).spawn() else {
        return false;
    };
    let Some(mut pipe) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("Sub Search startup confirmation".into())
        .spawn(move || {
            let mut data = [0u8; ACK.len()];
            let _ = tx.send(pipe.read_exact(&mut data).is_ok() && data == *ACK);
        });
    if rx.recv_timeout(Duration::from_secs(40)) == Ok(true) {
        thread::sleep(Duration::from_millis(400));
        if matches!(child.try_wait(), Ok(None)) {
            return true;
        }
    }
    // Never terminate an existing browser. Only the new, unconfirmed child
    // launched above can be stopped, before the previous version is reopened.
    let _ = child.kill();
    let _ = child.wait();
    false
}

pub fn restart(n: u32) -> Result<(), &'static str> {
    let mut started = false;
    let installed = here().is_some_and(|i| {
        i.apply(n, |path| {
            started = boot(path);
            started
        })
        .is_ok()
    });
    if installed {
        return Ok(());
    }
    if started {
        return Err(
            "The update opened but could not be saved. Next launch will use the previous version.",
        );
    }
    let path = env::current_exe().map_err(|_| "Please reopen the previous version.")?;
    program(&path)
        .arg(ROLLBACK)
        .spawn()
        .map(|_| ())
        .map_err(|_| "The update failed. Reopen Sub Search from the original folder.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launcher_path_resolves_root_and_versioned_slot() {
        let root = Path::new(r"C:\Apps\Sub Search");
        assert_eq!(launcher_path(&root.join(EXE)), Some(root.join(EXE)));
        let slot = root.join(UPDATES).join(format!("build-{BUILD}")).join(EXE);
        assert_eq!(launcher_path(&slot), Some(root.join(EXE)));
        let older = root.join("build-2").join(EXE);
        assert_eq!(launcher_path(&older), Some(older));
        let nested = root
            .join("nested")
            .join(UPDATES)
            .join(format!("build-{BUILD}"))
            .join(EXE);
        assert_eq!(launcher_path(&nested), Some(root.join("nested").join(EXE)));
        assert_eq!(launcher_path(Path::new("")), None);
    }

    #[test]
    fn build_handoff_keeps_app_mode_and_drops_other_flags() {
        let build = Path::new(r"C:\Sub Search\Sub Search Updates\build-9004\Sub Search.exe");
        let args = |items: &[&str]| -> Vec<std::ffi::OsString> {
            items.iter().map(std::ffi::OsString::from).collect()
        };

        let cmd = handoff(
            build,
            args(&["--sub-search-app", "youtube-1a2b3c4d", "--candidate"]),
        );
        assert_eq!(cmd.get_program(), build.as_os_str());
        assert_eq!(cmd.get_current_dir(), build.parent());
        let forwarded: Vec<_> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(forwarded, ["--sub-search-app", "youtube-1a2b3c4d"]);
        assert_eq!(
            crate::webapps::parse_launch(cmd.get_args().map(|arg| arg.to_os_string())),
            Some(crate::webapps::App {
                id: "youtube-1a2b3c4d".into()
            })
        );

        // Ordinary browser launches and other flags reach the build unchanged.
        let plain = handoff(build, args(&["--load-home"]));
        assert_eq!(plain.get_args().count(), 0);
        let equals = handoff(build, args(&["--sub-search-app=notes-0a1b2c3d"]));
        let equals: Vec<_> = equals
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(equals, ["--sub-search-app=notes-0a1b2c3d"]);
    }

    #[test]
    #[ignore = "Requires a disposable build of tests/fixtures/update_boot.rs"]
    fn signed_windows_handoff_then_failed_restart_falls_back() {
        let helper =
            fs::read(env::var_os("SUB_SEARCH_TEST_BOOT").expect("Missing boot fixture")).unwrap();
        let root = env::temp_dir().join(format!("search-handoff-{}", nonce()));
        fs::create_dir(&root).unwrap();
        let (_, key) = manifest::fixture(BUILD + 1, &helper, b"fixture");
        let i = Installation { root, key };
        let stage = |n| {
            let (raw, _) = manifest::fixture(n, &helper, b"fixture");
            i.check(
                |url, _| {
                    Ok(if url.ends_with("update.json") {
                        raw.clone()
                    } else if url.ends_with("exe") {
                        helper.clone()
                    } else {
                        b"fixture".to_vec()
                    })
                },
                || {},
            )
            .unwrap()
            .unwrap()
        };
        let first = stage(BUILD + 1);
        i.apply(first.build, boot).unwrap();
        assert_eq!(
            i.next_program().unwrap().unwrap().manifest.build,
            first.build
        );
        let next = stage(BUILD + 2);
        fs::write(i.slot(next.build).join("simulate-failure"), "").unwrap();
        assert!(i.apply(next.build, boot).is_err());
        assert_eq!(
            i.next_program().unwrap().unwrap().manifest.build,
            first.build
        );
        assert_eq!(i.ledger().unwrap().failed, next.build);
    }

    #[test]
    #[ignore = "Requires release artifacts in SUB_SEARCH_SIGNED_RELEASE"]
    fn published_bytes_match_compiled_key_and_version() {
        let folder = PathBuf::from(env::var_os("SUB_SEARCH_SIGNED_RELEASE").unwrap());
        let m = manifest::verify(&fs::read(folder.join(NOTE)).unwrap(), &KEY).unwrap();
        assert_eq!(m.build, BUILD);
        assert_eq!(m.version, env!("CARGO_PKG_VERSION"));
        assert!(m.verify_files(
            &fs::read(folder.join("Sub-Search.exe")).unwrap(),
            &fs::read(folder.join(DLL)).unwrap()
        ));
    }
}
