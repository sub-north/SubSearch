use super::*;

const FIXTURE: Payload = [b"example executable", b"dll", b"notice", b"{}"];

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        Self(stage(&std::env::temp_dir()).unwrap())
    }

    fn programs(&self) -> PathBuf {
        self.0.join("Programs")
    }

    fn root(&self) -> PathBuf {
        self.programs().join(APP)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn copies_exactly_four_files_and_keeps_updates() {
    let s = Sandbox::new();
    install(&s.programs(), FIXTURE).unwrap();
    assert_eq!(fs::read_dir(s.root()).unwrap().count(), 4);
    for (name, data) in PARTS.into_iter().zip(FIXTURE) {
        assert_eq!(fs::read(s.root().join(name)).unwrap(), data);
    }
    let updates = s.root().join("Sub Search Updates");
    fs::create_dir(&updates).unwrap();
    fs::write(updates.join("active.json"), b"unchanged").unwrap();
    check(&s.root(), FIXTURE).unwrap();
    assert!(install(&s.programs(), FIXTURE).is_err());
    assert_eq!(fs::read(updates.join("active.json")).unwrap(), b"unchanged");
}

#[test]
fn occupied_directory_survives_and_stage_is_cleaned() {
    let s = Sandbox::new();
    fs::create_dir_all(s.root()).unwrap();
    assert!(install(&s.programs(), FIXTURE).is_err());
    let other = s.root().join("unrelated");
    fs::write(&other, b"keep").unwrap();
    assert!(install(&s.programs(), FIXTURE).is_err());
    assert!(check(&s.root(), FIXTURE).is_err());
    assert_eq!(fs::read(other).unwrap(), b"keep");
    assert_eq!(fs::read_dir(s.root()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(s.programs()).unwrap().count(), 1);
}

#[test]
fn rejects_mismatch_in_either_binary_including_last_chunk() {
    let data = vec![1; 65537];
    for part in 0..2 {
        let s = Sandbox::new();
        let mut payload = FIXTURE;
        payload[part] = &data;
        install(&s.programs(), payload).unwrap();
        check(&s.root(), payload).unwrap();
        let mut changed = data.clone();
        changed[65536] = 2;
        fs::write(s.root().join(PARTS[part]), changed).unwrap();
        assert!(check(&s.root(), payload).is_err());
    }
}

#[test]
fn shortcut_collision_does_not_replace_existing_file() {
    let s = Sandbox::new();
    let new = s.0.join("new.lnk");
    let old = s.0.join("Sub Search.lnk");
    fs::write(&new, b"new").unwrap();
    fs::write(&old, b"old").unwrap();
    assert!(publish(&new, &old).is_err());
    assert_eq!(fs::read(old).unwrap(), b"old");
}

#[cfg(unix)]
#[test]
fn refuses_linked_directories_and_files() {
    use std::os::unix::fs::symlink;
    let s = Sandbox::new();
    let other = s.0.join("other");
    fs::create_dir(&other).unwrap();
    symlink(&other, s.programs()).unwrap();
    assert!(install(&s.programs(), FIXTURE).is_err());
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);

    let s = Sandbox::new();
    install(&s.programs(), FIXTURE).unwrap();
    let dll = s.root().join(PARTS[1]);
    let other = s.0.join("elsewhere");
    fs::rename(&dll, &other).unwrap();
    symlink(other, dll).unwrap();
    assert!(check(&s.root(), FIXTURE).is_err());
}
