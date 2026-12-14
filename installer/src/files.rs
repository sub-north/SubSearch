use std::{
    fs::{self, File, Metadata},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const APP: &str = "Sub Search";
pub const PARTS: [&str; 4] = [
    "Sub Search.exe",
    "WebView2Loader.dll",
    "THIRD-PARTY.txt",
    "update.json",
];
pub type Payload<'a> = [&'a [u8]; 4];

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub fn directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if ordinary(&meta) && meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other(format!("Cannot use {}", path.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// Keep both files open without write/delete sharing through process creation.
pub fn check(root: &Path, payload: Payload) -> io::Result<[File; 2]> {
    if !directory(root)? {
        return Err(io::Error::other("The installation folder is missing."));
    }
    let verify = |i: usize| -> io::Result<File> {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            };
            options
                .share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        }
        let path = root.join(PARTS[i]);
        let m = fs::symlink_metadata(&path)?;
        if !ordinary(&m) || !m.is_file() {
            return Err(io::Error::other("Unexpected file type."));
        }
        let mut file = options.open(path)?;
        let m = file.metadata()?;
        if !ordinary(&m) || !m.is_file() || m.len() != payload[i].len() as u64 {
            return Err(io::Error::other("Unexpected application file."));
        }
        let mut buf = [0u8; 65536];
        for chunk in payload[i].chunks(buf.len()) {
            file.read_exact(&mut buf[..chunk.len()])?;
            if &buf[..chunk.len()] != chunk {
                return Err(io::Error::other("Application files differ."));
            }
        }
        Ok(file)
    };
    Ok([verify(0)?, verify(1)?])
}

pub fn stage(parent: &Path) -> io::Result<PathBuf> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = parent.join(format!(".sub-search-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    Ok(path)
}

// Same-volume publication. MoveFileW refuses any existing target, even if
// another instance created it between the prompt and this call.
#[cfg(windows)]
pub fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
    unsafe { MoveFileW(&HSTRING::from(from), &HSTRING::from(to))? };
    Ok(())
}

// Host tests use a single writer. The Windows implementation above is atomic.
#[cfg(all(test, not(windows)))]
pub fn publish(from: &Path, to: &Path) -> io::Result<()> {
    if to.try_exists()? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

pub fn install(programs: &Path, payload: Payload) -> io::Result<()> {
    if !directory(programs)? {
        fs::create_dir(programs)?;
    }
    let temp = stage(programs)?;
    let mut created = Vec::new();
    let result = (|| {
        for (name, bytes) in PARTS.into_iter().zip(payload) {
            let path = temp.join(name);
            let mut file = File::create_new(&path)?;
            created.push(path);
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        publish(&temp, &programs.join(APP))
    })();
    if result.is_err() {
        for file in created {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(temp);
    }
    result
}

#[cfg(test)]
mod tests;
