// Shared with Setup. This ID must stay unchanged in every build, including
// a trial or a rollback. A path-based default would split the taskbar group.
use std::ffi::OsStr;
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        System::{Com::StructuredStorage::PROPVARIANT, Variant::VT_LPWSTR},
        UI::Shell::{PropertiesSystem::IPropertyStore, SHStrDupW},
    },
    core::{HSTRING, Result},
};

pub const APP_ID: &str = "SubNorth.SubSearch.Browser";

pub fn set(store: &IPropertyStore, key: &PROPERTYKEY, value: &OsStr) -> Result<()> {
    // Shell strings are VT_LPWSTR. The owned PROPVARIANT frees the
    // CoTaskMem-allocated string after SetValue takes its copy.
    let mut variant = PROPVARIANT::default();
    unsafe {
        let text = SHStrDupW(&HSTRING::from(value))?;
        let data = &mut *variant.Anonymous.Anonymous;
        data.vt = VT_LPWSTR;
        data.Anonymous.pwszVal = text;
        store.SetValue(key, &variant)
    }
}
