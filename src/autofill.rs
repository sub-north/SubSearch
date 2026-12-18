//! Windows-only candidate transport. No browser page has access to this module.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsString, c_void},
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIMIT: usize = 8192;
const REPARSE: u32 = 0x400;
const PEER_ACCESS: u32 = 0x101000;
#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}
#[link(name = "Crypt32")]
unsafe extern "system" {
    fn CryptUnprotectData(
        input: *const Blob,
        desc: *mut *mut u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *mut c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(p: *mut c_void) -> *mut c_void;
    fn GetNamedPipeServerProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn QueryFullProcessImageNameW(
        process: *mut c_void,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn WaitForSingleObject(h: *mut c_void, millis: u32) -> u32;
    fn PeekNamedPipe(
        pipe: *mut c_void,
        buf: *mut c_void,
        len: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(h: *mut c_void, b: *mut u8, n: u32, flags: u32) -> i32;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Pair {
    version: u32,
    pipe: String,
    token: String,
    browser: String,
    browser_sha: String,
    vault: String,
    vault_sha: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    nonce: String,
    origin: String,
    pub(super) username: String,
    pub(super) password: String,
}
impl Drop for Login {
    fn drop(&mut self) {
        // NUL is valid UTF-8. This overwrites this allocation, not the engine's copies.
        unsafe {
            self.username.as_mut_vec().fill(0);
            self.password.as_mut_vec().fill(0);
        }
    }
}
impl Drop for Pair {
    fn drop(&mut self) {
        unsafe {
            self.token.as_mut_vec().fill(0);
        }
    }
}
fn plain(path: &Path) -> Option<()> {
    if !path.is_absolute() {
        return None;
    }
    for a in path.ancestors() {
        if a.as_os_str().is_empty()
            || std::fs::symlink_metadata(a).ok()?.file_attributes() & REPARSE != 0
        {
            return None;
        }
    }
    Some(())
}
fn stable(path: &Path) -> Option<File> {
    plain(path)?;
    let f = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
        .ok()?;
    let m = f.metadata().ok()?;
    (m.is_file() && m.file_attributes() & REPARSE == 0).then_some(f)
}
fn hex_lower(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn hash_matches(f: &File, pin: &str) -> Option<()> {
    if !hex_lower(pin, 64) || f.metadata().ok()?.len() > 128 * 1024 * 1024 {
        return None;
    }
    let mut stream = f;
    let mut hash = Sha256::new();
    let mut b = [0u8; 32 * 1024];
    loop {
        let n = stream.read(&mut b).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&b[..n]);
    }
    (hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == pin)
        .then_some(())
}
fn same_path(a: &Path, b: &Path) -> Option<()> {
    plain(a)?;
    plain(b)?;
    let a = std::fs::canonicalize(a).ok()?;
    let b = std::fs::canonicalize(b).ok()?;
    a.to_str()?.eq_ignore_ascii_case(b.to_str()?).then_some(())
}
fn local_unprotect(mut input: Vec<u8>) -> Option<Pair> {
    let mut out = Blob {
        len: 0,
        data: std::ptr::null_mut(),
    };
    let b = Blob {
        len: input.len().try_into().ok()?,
        data: input.as_mut_ptr(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &b,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            1,
            &mut out,
        )
    };
    if ok == 0 || out.data.is_null() {
        return None;
    }
    let decoded = if out.len as usize <= LIMIT {
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.data, out.len as usize) };
        let p = serde_json::from_slice(bytes).ok();
        bytes.fill(0);
        p
    } else {
        None
    };
    unsafe {
        LocalFree(out.data.cast());
    }
    decoded
}
pub(super) fn maybe_paired() -> bool {
    pairing_file().is_some_and(|path| path.is_file())
}
fn pairing_file() -> Option<PathBuf> {
    #[cfg(feature = "autofill-live")]
    {
        Some(
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("SubVaultAutofill")
                .join("pair.bin"),
        )
    }
    #[cfg(not(feature = "autofill-live"))]
    {
        Some(PathBuf::from(std::env::var_os("SUBVAULT_AUTOFILL_CANDIDATE_LINK")?).join("pair.bin"))
    }
}
fn pairing() -> Option<Pair> {
    let p = pairing_file()?;
    let f = stable(&p)?;
    if f.metadata().ok()?.len() > 16384 {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(16385).read_to_end(&mut bytes).ok()?;
    let pair = local_unprotect(bytes)?;
    if pair.version != 1
        || !pair
            .pipe
            .strip_prefix("subvault-autofill-")
            .is_some_and(|id| hex_lower(id, 32))
        || !hex_lower(&pair.token, 64)
    {
        return None;
    }
    let me = std::env::current_exe().ok()?;
    let selected = Path::new(&pair.browser);
    same_path(&me, selected)?;
    hash_matches(&stable(selected)?, &pair.browser_sha)?;
    Some(pair)
}
struct Lease(OwnedHandle, #[allow(dead_code)] File);
impl Lease {
    fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == 258 }
    }
}
fn verified_server(file: &File, pair: &Pair) -> Option<Lease> {
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid) } == 0 || pid == 0 {
        return None;
    }
    let raw = unsafe { OpenProcess(PEER_ACCESS, 0, pid) };
    if raw.is_null() {
        return None;
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len) }
        == 0
        || len == 0
    {
        return None;
    }
    let actual = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
    let expected = Path::new(&pair.vault);
    same_path(&actual, expected)?;
    let f = stable(expected)?;
    hash_matches(&f, &pair.vault_sha)?;
    let lease = Lease(handle, f);
    lease.alive().then_some(lease)
}
fn read_bounded(p: &mut File, dest: &mut [u8], until: Instant) -> Option<()> {
    let mut at = 0;
    while at < dest.len() {
        if Instant::now() >= until {
            return None;
        }
        let mut available = 0;
        if unsafe {
            PeekNamedPipe(
                p.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }
        if available == 0 {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }
        let end = dest.len().min(at + available as usize);
        let n = p.read(&mut dest[at..end]).ok()?;
        if n == 0 {
            return None;
        }
        at += n;
    }
    Some(())
}
pub(super) fn query(origin: &str) -> Option<Login> {
    let pair = pairing();
    #[cfg(test)]
    eprintln!("autofill probe: local pair available={}", pair.is_some());
    let pair = pair?;
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(0x00110000)
        .open(format!(r"\\.\pipe\{}", pair.pipe));
    #[cfg(test)]
    eprintln!(
        "autofill probe: pipe open error={:?}",
        opened.as_ref().err().and_then(|e| e.raw_os_error())
    );
    let mut pipe = opened.ok()?;
    let peer = verified_server(&pipe, &pair);
    #[cfg(test)]
    eprintln!("autofill probe: host verified={}", peer.is_some());
    let peer = peer?;
    let mut r = [0u8; 16];
    if unsafe { BCryptGenRandom(std::ptr::null_mut(), r.as_mut_ptr(), r.len() as u32, 2) } != 0 {
        return None;
    }
    let nonce = r.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut request =
        serde_json::to_vec(&serde_json::json!({"nonce":nonce,"origin":origin,"token":pair.token}))
            .ok()?;
    if request.len() > LIMIT {
        return None;
    }
    let status = pipe
        .write_all(&(request.len() as u32).to_le_bytes())
        .and_then(|_| pipe.write_all(&request));
    request.fill(0);
    status.ok()?;
    let until = Instant::now() + Duration::from_millis(1750);
    let mut header = [0u8; 4];
    let got_header = read_bounded(&mut pipe, &mut header, until);
    #[cfg(test)]
    eprintln!("autofill probe: bounded header={}", got_header.is_some());
    got_header?;
    let n = u32::from_le_bytes(header) as usize;
    if !(2..=LIMIT).contains(&n) {
        return None;
    }
    let mut data = vec![0u8; n];
    let outcome = read_bounded(&mut pipe, &mut data, until)
        .and_then(|()| serde_json::from_slice::<Login>(&data).ok());
    data.fill(0);
    let login = outcome?;
    (peer.alive()
        && login.origin == origin
        && login.nonce == nonce
        && !login.username.is_empty()
        && login.username.len() <= 2048
        && !login.password.is_empty()
        && login.password.len() <= 8192)
        .then_some(login)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_lower_accepts_only_exact_lowercase_hex() {
        assert!(hex_lower("0123456789abcdef", 16));
        assert!(!hex_lower("0123456789abcdeF", 16));
        assert!(!hex_lower("0123456789abcde", 16));
        assert!(!hex_lower("0123456789abcdef0", 16));
        assert!(!hex_lower("0123456789abcdeg", 16));
    }

    #[test]
    fn pairing_file_targets_expected_location() {
        let Some(path) = pairing_file() else {
            return;
        };
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("pair.bin"));
        #[cfg(feature = "autofill-live")]
        assert_eq!(
            path.parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("SubVaultAutofill")
        );
    }

    #[test]
    fn plain_rejects_relative_paths() {
        assert!(plain(Path::new("relative\\pair.bin")).is_none());
    }
}
