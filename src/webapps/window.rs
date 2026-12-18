//! Windows integration for standalone web apps: Start menu and Desktop
//! shortcuts, and the lightweight app-mode window that drives the existing
//! WebView2 viewer engine (`crate::web`) with a dedicated profile.
use super::*;
use crate::{
    frame, glass,
    navigation::{Shield, web_url},
    store::Store,
    web::{self, Browser},
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ffi::OsStr,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2Environment,
};
use windows::{
    Win32::{
        Foundation::HWND as ComWindow,
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DONT_VERIFY,
            PropertiesSystem::IPropertyStore, SHGetKnownFolderPath,
            SetCurrentProcessExplicitAppUserModelID, ShellLink,
        },
    },
    core::{GUID, HSTRING, Interface},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, UpdateWindow,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

const SHORTCUT_DIR: &str = "Sub Search Apps";
const APP_RESULT: u32 = WM_APP + 25;
const APP_POPUP: u32 = WM_APP + 26;
const FAIL_ENV: usize = 1;
const FAIL_ENGINE: usize = 2;
const FAIL_NAV: usize = 3;
const FAIL_REPEAT: usize = 4;
const WINDOW_TITLE: &str = "Sub Search Web App";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn message_box(text: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(WINDOW_TITLE).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

// ---------------------------------------------------------------------------
// Shortcuts and taskbar identity
// ---------------------------------------------------------------------------

pub(super) fn aumid(id: &str) -> String {
    format!("SubNorth.SubSearch.WebApp.{id}")
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0.cast()));
        path.is_absolute().then_some(path)
    }
}

/// Start menu apps folder and the user's Desktop. Both are resolved from
/// Windows known folders so redirected folders are respected.
pub(super) fn shortcut_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(programs) = known_folder(&FOLDERID_Programs) {
        dirs.push(programs.join(SHORTCUT_DIR));
    }
    if let Some(desktop) = known_folder(&FOLDERID_Desktop) {
        dirs.push(desktop);
    }
    dirs
}

unsafe fn write_shortcut(path: &Path, launcher: &Path, app: &WebApp) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target = HSTRING::from(launcher);
        link.SetPath(&target)?;
        // App ids contain no spaces or quotes; the launcher forwards this
        // option to the active update build instead of opening a frozen copy.
        link.SetArguments(&HSTRING::from(format!("{MODE_ARG} {}", app.id)))?;
        link.SetDescription(&HSTRING::from(format!("{} · Sub Search web app", app.name)))?;
        link.SetIconLocation(&target, 0)?;
        if let Some(dir) = launcher.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        let store = link.cast::<IPropertyStore>()?;
        crate::shell_id::set(&store, &PKEY_AppUserModel_ID, OsStr::new(&aumid(&app.id)))?;
        store.Commit()?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(path), true)
    }
}

pub(super) fn publish_shortcuts(
    app: &WebApp,
    launcher: &Path,
    dirs: &[PathBuf],
) -> Result<(), String> {
    let mut last_error = None;
    let mut created = 0usize;
    for dir in dirs {
        if let Err(error) = fs::create_dir_all(dir) {
            last_error = Some(format!(
                "Could not create the shortcut folder {}. {error}",
                dir.display()
            ));
            continue;
        }
        let path = dir.join(format!("{}.lnk", app.name));
        match unsafe { write_shortcut(&path, launcher, app) } {
            Ok(()) => created += 1,
            Err(error) => {
                let _ = fs::remove_file(&path);
                last_error = Some(format!(
                    "Windows could not create the shortcut {}. {error}",
                    path.display()
                ));
            }
        }
    }
    if created > 0 {
        Ok(())
    } else {
        Err(last_error
            .unwrap_or_else(|| "Windows could not locate the Start menu or Desktop folder.".into()))
    }
}

pub(super) fn remove_shortcuts(app: &WebApp, dirs: &[PathBuf]) -> Result<(), String> {
    let mut result = Ok(());
    for dir in dirs {
        let path = dir.join(format!("{}.lnk", app.name));
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                if result.is_ok() {
                    result = Err(format!(
                        "The app was removed, but its shortcut {} could not be deleted. {error}",
                        path.display()
                    ));
                }
            }
        }
        if dir.file_name().is_some_and(|name| name == SHORTCUT_DIR) {
            // Only removes our own folder, and only when it is empty.
            let _ = fs::remove_dir(dir);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// App-mode window
// ---------------------------------------------------------------------------

struct Host {
    app: WebApp,
    profile: PathBuf,
    store: Rc<Store>,
    shield: Rc<Shield>,
    env: RefCell<Option<ICoreWebView2Environment>>,
    browser: RefCell<Option<Browser>>,
    popup: RefCell<Option<web::PopupRequest>>,
    resume: RefCell<Option<String>>,
    last_url: RefCell<Option<String>>,
    retry_at: Cell<Option<Instant>>,
    is_popup: bool,
}

thread_local! {
    static HOSTS: RefCell<HashMap<usize, Rc<Host>>> = RefCell::new(HashMap::new());
    static PENDING_POPUPS: RefCell<VecDeque<(usize, web::PopupRequest)>> = const { RefCell::new(VecDeque::new()) };
    static NEXT_ID: Cell<usize> = const { Cell::new(1) };
}

fn host(hwnd: HWND) -> Option<Rc<Host>> {
    HOSTS.with(|hosts| hosts.borrow().get(&(hwnd as usize)).cloned())
}

fn browser(hwnd: HWND) -> Option<Browser> {
    host(hwnd).and_then(|host| host.browser.borrow().clone())
}

fn work_area(hwnd: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    info.rcWork
}

unsafe fn register_class() -> bool {
    unsafe {
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hIcon: LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as _),
            lpfnWndProc: Some(app_window_proc),
            lpszClassName: w!("SubSearchWebAppWindow"),
            ..Default::default()
        };
        RegisterClassW(&class) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS
    }
}

fn focus_existing(title: &str) -> bool {
    unsafe {
        let hwnd = FindWindowW(w!("SubSearchWebAppWindow"), wide(title).as_ptr());
        if hwnd.is_null() {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        true
    }
}

/// Launch one registry entry in its own app window. The caller already
/// redirected through the active update build when one is installed.
pub fn run(app: App) {
    if let Err(error) = run_app(app) {
        message_box(&error);
    }
}

fn run_app(app: App) -> Result<(), String> {
    if !valid_id(&app.id) {
        return Err(
            "This web app shortcut is not valid. Create the app again in Sub Search Settings → Web apps."
                .into(),
        );
    }
    let root = profile_root().ok_or("Sub Search needs a writable local app data folder.")?;
    let registry = Registry::load(&root)?;
    let Some(entry) = registry.find(&app.id).cloned() else {
        return Err(
            "This web app is no longer in the Sub Search web app list. Open Settings → Web apps to create it again."
                .into(),
        );
    };
    let profile = app_profile(&root, &entry.id);
    fs::create_dir_all(&profile)
        .map_err(|error| format!("Could not create the web app profile folder. {error}"))?;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err("Could not initialise Windows COM.".into());
        }
    }
    let result = app_window(&profile, &entry);
    unsafe {
        CoUninitialize();
    }
    result
}

fn app_window(profile: &Path, app: &WebApp) -> Result<(), String> {
    // One window per app profile, like the browser's own writer lock.
    let _lock = match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(profile.join("glass.lock"))
    {
        Ok(lock) => lock,
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
            if focus_existing(&app.name) {
                return Ok(());
            }
            return Err("This web app is already open in another window.".into());
        }
        Err(error) => {
            return Err(format!(
                "The web app profile is in use or cannot be opened. {error}"
            ));
        }
    };
    let store = Rc::new(Store::open(profile));
    let host = Rc::new(Host {
        app: app.clone(),
        profile: profile.to_owned(),
        shield: Rc::new(Shield::with_store(store.clone())),
        store,
        env: RefCell::new(None),
        browser: RefCell::new(None),
        popup: RefCell::new(None),
        resume: RefCell::new(None),
        last_url: RefCell::new(None),
        retry_at: Cell::new(None),
        is_popup: false,
    });
    unsafe {
        if !register_class() {
            return Err("Could not register the web app window.".into());
        }
        let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(aumid(&app.id)));
        let work = work_area(std::ptr::null_mut());
        let (sw, sh) = (work.right - work.left, work.bottom - work.top);
        let dpi = GetDpiForSystem().max(96) as i32;
        let width = (1100 * dpi / 96).min(sw * 90 / 100).max(480);
        let height = (760 * dpi / 96).min(sh * 90 / 100).max(320);
        let hwnd = CreateWindowExW(
            0,
            w!("SubSearchWebAppWindow"),
            wide(&app.name).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + (sw - width) / 2,
            work.top + (sh - height) / 2,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("Could not create the web app window.".into());
        }
        HOSTS.with(|hosts| hosts.borrow_mut().insert(hwnd as usize, host));
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        start_engine(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn start_engine(hwnd: HWND) {
    let Some(host) = host(hwnd) else { return };
    let dir = host.profile.join("WebView2");
    if fs::create_dir_all(&dir).is_err() {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENV, 0);
        }
        return;
    }
    let started = web::environment(&dir, move |result| environment_ready(hwnd, result));
    if started.is_err() {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENV, 0);
        }
    }
}

fn environment_ready(hwnd: HWND, result: Option<ICoreWebView2Environment>) {
    let Some(host) = host(hwnd) else { return };
    let Some(env) = result else {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENV, 0);
        }
        return;
    };
    host.env.replace(Some(env));
    request_controller(hwnd);
}

fn request_controller(hwnd: HWND) {
    let Some(host) = host(hwnd) else { return };
    let Some(env) = host.env.borrow().clone() else {
        return;
    };
    let started = web::controller(&env, ComWindow(hwnd), move |result| {
        controller_ready(hwnd, result)
    });
    if started.is_err() {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENGINE, 0);
        }
    }
}

fn controller_ready(hwnd: HWND, result: Option<ICoreWebView2Controller>) {
    let Some(host) = host(hwnd) else {
        if let Some(controller) = result {
            unsafe {
                let _ = controller.Close();
            }
        }
        return;
    };
    let Some(controller) = result else {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENGINE, 0);
        }
        return;
    };
    let Some(env) = host.env.borrow().clone() else {
        unsafe {
            let _ = controller.Close();
        }
        return;
    };
    let id = NEXT_ID.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    let Ok(web) = Browser::attach(
        ComWindow(hwnd),
        controller,
        &env,
        host.shield.clone(),
        host.store.clone(),
        id,
        false,
    ) else {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_ENGINE, 0);
        }
        return;
    };
    let mut bounds = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut bounds);
    }
    let _ = web.resize(
        (bounds.right - bounds.left).max(1),
        (bounds.bottom - bounds.top).max(1),
    );
    let popup = host.popup.borrow_mut().take();
    host.browser.replace(Some(web.clone()));
    if let Some(popup) = popup {
        if popup.bind(&web.view).is_err() {
            drop(popup);
            host.browser.take();
            unsafe {
                let _ = web.controller.Close();
                DestroyWindow(hwnd);
            }
            return;
        }
        // Dropping the request completes the WebView2 deferral after bind.
        drop(popup);
    } else {
        let target = host
            .resume
            .borrow_mut()
            .take()
            .unwrap_or_else(|| host.app.url.clone());
        host.last_url.replace(Some(target.clone()));
        if web.navigate(&target).is_err() {
            unsafe {
                PostMessageW(hwnd, APP_RESULT, FAIL_NAV, 0);
            }
            return;
        }
    }
    unsafe {
        let _ = web.controller.SetIsVisible(true);
    }
    web.focus();
}

fn restart_browser(hwnd: HWND) {
    let Some(host) = host(hwnd) else { return };
    let now = Instant::now();
    if host
        .retry_at
        .get()
        .is_some_and(|at| now.duration_since(at) < Duration::from_secs(10))
    {
        unsafe {
            PostMessageW(hwnd, APP_RESULT, FAIL_REPEAT, 0);
        }
        return;
    }
    host.retry_at.set(Some(now));
    if let Some(web) = host.browser.take() {
        if let Some(last) = host.last_url.borrow().clone() {
            host.resume.replace(Some(last));
        }
        unsafe {
            let _ = web.controller.Close();
        }
    }
    if host.env.borrow().is_none() {
        start_engine(hwnd);
    } else {
        request_controller(hwnd);
    }
}

fn drain_popups() {
    loop {
        let Some((owner, request)) = PENDING_POPUPS.with(|queue| queue.borrow_mut().pop_front())
        else {
            break;
        };
        let owner = owner as HWND;
        let Some(owner_host) = host(owner) else {
            continue;
        };
        let _ = open_popup(owner, &owner_host, request);
    }
}

fn open_popup(
    owner: HWND,
    owner_host: &Host,
    request: web::PopupRequest,
) -> Result<(), web::PopupRequest> {
    let Some(env) = owner_host.env.borrow().clone() else {
        return Err(request);
    };
    let name = web_url(&request.url)
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_end_matches('.').to_owned())
        })
        .filter(|host| !host.is_empty())
        .map_or_else(
            || owner_host.app.name.clone(),
            |host| format!("{host} · {}", owner_host.app.name),
        );
    let popup_host = Rc::new(Host {
        app: owner_host.app.clone(),
        profile: owner_host.profile.clone(),
        store: owner_host.store.clone(),
        shield: owner_host.shield.clone(),
        env: RefCell::new(Some(env)),
        browser: RefCell::new(None),
        popup: RefCell::new(Some(request)),
        resume: RefCell::new(None),
        last_url: RefCell::new(None),
        retry_at: Cell::new(None),
        is_popup: true,
    });
    let mut src = RECT::default();
    unsafe {
        GetWindowRect(owner, &mut src);
    }
    let work = work_area(owner);
    let (sw, sh) = (work.right - work.left, work.bottom - work.top);
    let dpi = unsafe { GetDpiForWindow(owner).max(96) } as i32;
    let width = (600 * dpi / 96).min(sw * 94 / 100).max(425);
    let height = (680 * dpi / 96).min(sh * 94 / 100).max(320);
    let x = (src.left + 24).clamp(work.left, (work.right - width).max(work.left));
    let y = (src.top + 24).clamp(work.top, (work.bottom - height).max(work.top));
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            w!("SubSearchWebAppWindow"),
            wide(&name).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            owner,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return match popup_host.popup.borrow_mut().take() {
            Some(request) => Err(request),
            None => Ok(()),
        };
    }
    HOSTS.with(|hosts| hosts.borrow_mut().insert(hwnd as usize, popup_host));
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }
    request_controller(hwnd);
    Ok(())
}

/// Called from `web.rs` when a page asks for a new window. App windows queue
/// a popup in the same app profile; ordinary browser windows keep their own
/// Frame queue and receive the request back unchanged.
pub fn popup(hwnd: HWND, request: web::PopupRequest) -> Result<(), web::PopupRequest> {
    if host(hwnd).is_none() {
        return Err(request);
    }
    PENDING_POPUPS.with(|queue| queue.borrow_mut().push_back((hwnd as usize, request)));
    unsafe {
        PostMessageW(hwnd, APP_POPUP, 0, 0);
    }
    Ok(())
}

unsafe extern "system" fn app_window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == frame::ACTION {
            if matches!(wp, frame::SYNC | frame::FINISH)
                && let Some(host) = host(hwnd)
                && let Some(web) = host.browser.borrow().clone()
                && let Ok(url) = web.location()
                && library_url(&url).is_ok()
            {
                host.last_url.replace(Some(url));
            }
            match wp {
                frame::CLOSE_POPUP | frame::CLOSE_TAB => {
                    DestroyWindow(hwnd);
                }
                frame::RESTART => restart_browser(hwnd),
                frame::RETRY => {
                    if let Some(web) = browser(hwnd) {
                        let _ = web.view.Reload();
                    }
                }
                glass::REFRESH => {
                    if let Some(web) = browser(hwnd) {
                        let _ = web.view.Reload();
                    }
                }
                glass::BACK | glass::NEXT => {
                    if let Some(web) = browser(hwnd) {
                        let _ = web.history(wp == glass::BACK);
                    }
                }
                glass::DOWNLOADS => {
                    if let Some(web) = browser(hwnd) {
                        let _ = web.downloads();
                    }
                }
                _ => {}
            }
            return 0;
        }
        if msg == APP_RESULT {
            let quiet = host(hwnd).is_none_or(|host| host.is_popup);
            DestroyWindow(hwnd);
            if !quiet {
                message_box(match wp {
                    FAIL_ENV => {
                        "The web app could not start the browser engine. Check the Microsoft Edge WebView2 Evergreen Runtime and your local app data folder."
                    }
                    FAIL_NAV => "This address could not be opened.",
                    FAIL_REPEAT => {
                        "The web page stopped responding again. Close the app and open it again."
                    }
                    _ => {
                        "The web app could not start the browser engine. Check that WebView2 is up to date."
                    }
                });
            }
            return 0;
        }
        match msg {
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: 480 * dpi / 96,
                    y: 320 * dpi / 96,
                };
                return 0;
            }
            WM_SIZE => {
                if wp != SIZE_MINIMIZED as usize
                    && let Some(web) = browser(hwnd)
                {
                    let mut bounds = RECT::default();
                    GetClientRect(hwnd, &mut bounds);
                    let _ = web.resize(
                        (bounds.right - bounds.left).max(1),
                        (bounds.bottom - bounds.top).max(1),
                    );
                }
                return 0;
            }
            WM_SETFOCUS => {
                if let Some(web) = browser(hwnd) {
                    web.focus();
                }
                return 0;
            }
            APP_POPUP => {
                drain_popups();
                return 0;
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                let host = HOSTS.with(|hosts| hosts.borrow_mut().remove(&(hwnd as usize)));
                if let Some(host) = host {
                    if let Some(web) = host.browser.borrow_mut().take() {
                        let _ = web.controller.Close();
                    }
                    host.env.take();
                }
                if HOSTS.with(|hosts| hosts.borrow().is_empty()) {
                    PostQuitMessage(0);
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Com;

    impl Com {
        fn new() -> Self {
            unsafe {
                let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            }
            Self
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "subsearch-webapp-win-{tag}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Read the saved shortcut back through the shell to prove its target
    // arguments, rather than trusting the write call alone.
    fn shortcut_arguments(path: &Path) -> String {
        use windows::Win32::System::Com::{IPersistFile, STGM_READ};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Load(&HSTRING::from(path), STGM_READ)
                .unwrap();
            let mut buffer = [0u16; 1024];
            link.GetArguments(&mut buffer).unwrap();
            let len = buffer
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(buffer.len());
            String::from_utf16_lossy(&buffer[..len])
        }
    }

    #[test]
    fn shortcuts_are_written_to_both_folders_and_removed_with_the_app() {
        let _com = Com::new();
        let root = temp_dir("shortcuts");
        let launcher = root.join("Sub Search.exe");
        fs::write(&launcher, b"").unwrap();
        let apps = root.join("StartMenu").join(SHORTCUT_DIR);
        let desktop = root.join("Desktop");
        fs::create_dir_all(&desktop).unwrap();
        let dirs = vec![apps.clone(), desktop.clone()];

        let app = create_in(
            &root,
            "Video",
            "V",
            "https://video.example/",
            &launcher,
            &dirs,
        )
        .unwrap();
        let menu_link = apps.join("Video.lnk");
        let desktop_link = desktop.join("Video.lnk");
        assert!(menu_link.is_file());
        assert!(desktop_link.is_file());
        assert!(fs::metadata(&menu_link).unwrap().len() > 0);
        // Both shortcuts hand the app id to the same launcher for update routing.
        let expected = format!("{MODE_ARG} {}", app.id);
        assert_eq!(shortcut_arguments(&menu_link), expected);
        assert_eq!(shortcut_arguments(&desktop_link), expected);
        assert_eq!(Registry::load(&root).unwrap().apps, vec![app.clone()]);
        // No usable shortcut folder rolls the registry entry back.
        let bad_root = root.join("bad");
        fs::create_dir_all(&bad_root).unwrap();
        assert!(
            create_in(
                &bad_root,
                "Video",
                "V",
                "https://video.example/",
                &launcher,
                &[]
            )
            .is_err()
        );
        assert!(Registry::load(&bad_root).unwrap().apps.is_empty());

        remove_in(&root, &app.id, &dirs).unwrap();
        assert!(!menu_link.exists());
        assert!(!desktop_link.exists());
        assert!(!apps.exists(), "empty Sub Search Apps folder is removed");
        assert!(desktop.exists(), "the Desktop folder itself is kept");
        assert!(Registry::load(&root).unwrap().apps.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn app_argument_for_shortcuts_and_parsing_agree() {
        let command = launch_command(
            Path::new(r"C:\Program Files\Sub Search\Sub Search.exe"),
            "notes-0a1b2c3d",
        );
        let args: Vec<OsString> = command.get_args().map(|arg| arg.to_os_string()).collect();
        assert_eq!(
            args,
            vec![
                OsString::from("--sub-search-app"),
                OsString::from("notes-0a1b2c3d")
            ]
        );
        assert_eq!(
            aumid("notes-0a1b2c3d"),
            "SubNorth.SubSearch.WebApp.notes-0a1b2c3d"
        );
        // The shortcut arguments select the app, not a browser window.
        assert_eq!(
            parse_launch(args),
            Some(App {
                id: "notes-0a1b2c3d".into()
            })
        );
    }
}
