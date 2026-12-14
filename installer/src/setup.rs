use crate::files::{self, APP, PARTS, Payload};
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    process::Command,
};
use windows::{
    Win32::{
        Storage::{EnhancedStorage::PKEY_AppUserModel_ID, FileSystem::GetDriveTypeW},
        System::{Com::*, WindowsProgramming::DRIVE_FIXED},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, Interface, w},
};

const PAYLOAD: Payload = [
    include_bytes!(concat!(env!("SUB_SEARCH_PAYLOAD"), "/Sub Search.exe")),
    include_bytes!(concat!(env!("SUB_SEARCH_PAYLOAD"), "/WebView2Loader.dll")),
    include_bytes!(concat!(env!("SUB_SEARCH_PAYLOAD"), "/THIRD-PARTY.txt")),
    include_bytes!(concat!(env!("SUB_SEARCH_PAYLOAD"), "/update.json")),
];

fn message(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Sub Search Setup"), style) }
}

pub fn error(text: &str) {
    message(text, MB_OK | MB_ICONERROR);
}

// Skip redirected network locations. Read the current user's shell paths
// without asking the shell to create or validate folders.
fn local_folder(id: &GUID) -> io::Result<PathBuf> {
    let dir = unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        path
    };
    let invalid = || io::Error::other("A local Windows user folder is unavailable.");
    let Some(Component::Prefix(prefix)) = dir.components().next() else {
        return Err(invalid());
    };
    if !matches!(prefix.kind(), Prefix::Disk(_)) || !dir.is_absolute() {
        return Err(invalid());
    }
    let mut parents = dir.ancestors().collect::<Vec<_>>();
    let drive = parents.pop().ok_or_else(invalid)?;
    if unsafe { GetDriveTypeW(&HSTRING::from(drive)) } != DRIVE_FIXED {
        return Err(invalid());
    }
    for folder in parents.into_iter().rev() {
        if !files::directory(folder)? {
            return Err(invalid());
        }
    }
    Ok(dir)
}

// Save privately, then publish without replacing any existing shortcut.
fn shortcut(root: &Path) -> io::Result<()> {
    let menu = local_folder(&FOLDERID_Programs)?;
    let temp = files::stage(&menu)?;
    let path = temp.join("Sub Search.lnk");
    let result = (|| -> io::Result<()> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let target = HSTRING::from(root.join(PARTS[0]).as_path());
            link.SetPath(&target)?;
            link.SetIconLocation(&target, 0)?;
            link.SetWorkingDirectory(&HSTRING::from(root))?;
            let store = link.cast::<PropertiesSystem::IPropertyStore>()?;
            crate::shell_id::set(&store, &PKEY_AppUserModel_ID, crate::shell_id::APP_ID.as_ref())?;
            store.Commit()?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(path.as_path()), true)?;
        }
        files::publish(&path, &menu.join("Sub Search.lnk"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir(temp);
    result
}

fn prompt_and_launch() -> io::Result<()> {
    let programs = local_folder(&FOLDERID_LocalAppData)?.join("Programs");
    let root = programs.join(APP);
    let exe = root.join(PARTS[0]);
    let existing = files::directory(&programs)? && files::directory(&root)?;
    let verify = || {
        files::check(&root, PAYLOAD).map_err(|_| {
            io::Error::other(format!(
                "Setup could not verify the application in this folder. It will not replace or open it.\n\n{}",
                root.display()
            ))
        })
    };
    let _verified = if existing {
        let files = verify()?;
        if message(
            "Sub Search is already installed. Open it now?",
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
        ) != IDYES
        {
            return Ok(());
        }
        files
    } else {
        let question = format!(
            "Install and open Sub Search for your Windows account?\n\n{}\n\nSetup will add a Start menu shortcut if available. Sub Search checks for signed updates when it opens.",
            root.display()
        );
        if message(&question, MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) != IDYES {
            return Ok(());
        }
        files::install(&programs, PAYLOAD)?;
        let files = verify()?;
        if shortcut(&root).is_err() {
            message(
                &format!(
                    "Sub Search is installed. Setup could not add a new Start menu shortcut. You can open it here\n\n{}",
                    exe.display()
                ),
                MB_OK | MB_ICONWARNING,
            );
        }
        files
    };
    Command::new(&exe).current_dir(&root).spawn().map_err(|e| {
        io::Error::other(format!(
            "Sub Search is installed but could not open.\n\n{}\n\n{e}",
            exe.display()
        ))
    })?;
    Ok(())
}

pub fn run() -> io::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = prompt_and_launch();
    unsafe { CoUninitialize() };
    result
}
