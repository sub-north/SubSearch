//! Provide the same relaunch information for the root executable, updated
//! builds and portable installs, even when no Start menu link exists.
use crate::shell_id::{APP_ID, set};
use std::{ffi::OsString, path::Path};
use windows::{
    Win32::{
        Foundation::HWND,
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID as ID, PKEY_AppUserModel_RelaunchCommand as COMMAND,
            PKEY_AppUserModel_RelaunchDisplayNameResource as NAME,
            PKEY_AppUserModel_RelaunchIconResource as ICON,
        },
        System::Com::StructuredStorage::PROPVARIANT,
        UI::Shell::{
            PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            SetCurrentProcessExplicitAppUserModelID,
        },
    },
    core::{HSTRING, Result},
};

pub fn identify_process() {
    // A missing shell service must never prevent browsing.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID));
    }
}

fn relaunch(exe: &Path) -> [OsString; 3] {
    let wrap = |prefix: &str, suffix: &str| {
        let mut value = OsString::from(prefix);
        value.push(exe);
        value.push(suffix);
        value
    };
    // Resource 102 is the display name. Icon index 0 is the first icon
    // group in every supported launcher, including preview 1.
    [wrap("\"", "\""), wrap("@", ",-102"), wrap("", ",0")]
}

fn configure(store: &IPropertyStore, exe: &Path) -> Result<()> {
    let [command, name, icon] = relaunch(exe);
    set(store, &COMMAND, &command)?;
    set(store, &NAME, &name)?;
    set(store, &ICON, &icon)?;
    // Explorer reads the relaunch fields at the time the ID is set.
    set(store, &ID, APP_ID.as_ref())
}

fn clear(store: &IPropertyStore) {
    for key in [ID, COMMAND, NAME, ICON] {
        unsafe {
            let _ = store.SetValue(&key, &PROPVARIANT::default());
        }
    }
}

pub fn attach(hwnd: windows_sys::Win32::Foundation::HWND) {
    let Some(exe) = crate::updates::launcher() else {
        return;
    };
    if let Ok(store) = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) }
        && configure(&store, &exe).is_err()
    {
        clear(&store);
    }
}

pub fn detach(hwnd: windows_sys::Win32::Foundation::HWND) {
    if let Ok(store) = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) } {
        clear(&store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn taskbar_relaunch_uses_quoted_stable_exe_without_update_flags() {
        let exe = Path::new(r"C:\Users\Zoë\Programs\Sub Search\Sub Search.exe");
        let [command, name, icon] = relaunch(exe);
        assert_eq!(command, format!("\"{}\"", exe.display()).as_str());
        assert_eq!(name, format!("@{},-102", exe.display()).as_str());
        assert_eq!(icon, format!("{},0", exe.display()).as_str());
        assert_eq!(APP_ID, "SubNorth.SubSearch.Browser");
    }
}
