//! A hidden, disposable STA process with no Settings bridge, WebView2
//! autofill, browser tabs, user accounts or real logins.
use super::{Check, FORM_URL, Issue, Provider, Report, allowed, popup_url};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND, RECT},
        UI::Shell::SHCreateMemStream,
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result as WinResult, w},
};
use windows_sys::Win32::{
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::WindowsAndMessaging::*,
};

type Test<T> = std::result::Result<T, Issue>;
const CONTROL: &str = include_str!("../../assets/check/control.js");
const STYLES: &str = include_str!("../../assets/check/form.js");
const POPUP: &str = include_str!("../../assets/check/popup.js");

fn string(f: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut p = PWSTR::null();
    f(&mut p)?;
    Ok(CoTaskMemPWSTR::from(p).to_string())
}

// Use a bounded pump only in the isolated diagnostic process. Never block
// the main browser UI, and never start a nested wait inside a COM callback.
fn pump() {
    // SAFETY: dispatch only messages for the calling STA.
    unsafe {
        let mut msg = MSG::default();
        for _ in 0..32 {
            if PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    std::thread::sleep(Duration::from_millis(5));
}
fn receive<T>(rx: Receiver<T>, end: Instant) -> Test<T> {
    while Instant::now() < end {
        match rx.try_recv() {
            Ok(v) => return Ok(v),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err(Issue::Runtime),
            _ => pump(),
        }
    }
    Err(Issue::Timeout)
}

pub(super) fn run(root: &Path, ext: &Path, report: &mut Report, provider: Provider) -> Test<()> {
    if [
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    ]
    .iter()
    .any(|k| std::env::var_os(k).is_some())
    {
        return Err(Issue::Isolation);
    }
    // SAFETY: main thread of the short-lived test process. COM references
    // are released before tearing down the host window and the apartment.
    unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(Issue::Runtime);
        }
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            windows_sys::core::w!("STATIC"),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            440,
            620,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        let result = if h.is_null() {
            Err(Issue::Runtime)
        } else {
            let res = inspect(HWND(h), root, ext, report, provider);
            DestroyWindow(h);
            res
        };
        CoUninitialize();
        result
    }
}

fn inspect(
    hwnd: HWND,
    root: &Path,
    ext: &Path,
    report: &mut Report,
    provider: Provider,
) -> Test<()> {
    let folder = root.join("WebView2");
    std::fs::create_dir(&folder).map_err(|_| Issue::Folder)?;
    let end = Instant::now() + Duration::from_secs(60);
    let (tx, rx) = channel();
    // SAFETY: all interfaces live on this STA. Only the temporary environment
    // opts in, with exclusive access and no inherited debugging arguments.
    unsafe {
        let options = CoreWebView2EnvironmentOptions::default();
        options.set_are_browser_extensions_enabled(true);
        options.set_exclusive_user_data_folder_access(true);
        options.set_is_custom_crash_reporting_enabled(true);
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
                let _ = tx.send(status.ok().and(env));
                Ok(())
            }));
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(folder.as_os_str()),
            &options,
            &handler,
        )
        .map_err(|_| Issue::Runtime)?;
        let env = receive(rx, end)?.ok_or(Issue::Runtime)?;
        let api = env
            .cast::<ICoreWebView2Environment7>()
            .map_err(|_| Issue::Runtime)?;
        let actual = string(|p| api.UserDataFolder(p)).map_err(|_| Issue::Isolation)?;
        if Path::new(&actual)
            .canonicalize()
            .map_err(|_| Issue::Isolation)?
            != folder.canonicalize().map_err(|_| Issue::Isolation)?
        {
            return Err(Issue::Isolation);
        }
        let (tx, rx) = channel();
        crate::web::controller(&env, hwnd, move |c| {
            let _ = tx.send(c);
        })
        .map_err(|_| Issue::Runtime)?;
        let controller = receive(rx, end)?.ok_or(Issue::Runtime)?;
        let result = exercise(&controller, &env, &folder, ext, end, report, provider);
        let _ = controller.Close();
        result
    }
}
fn exercise(
    c: &ICoreWebView2Controller,
    env: &ICoreWebView2Environment,
    folder: &Path,
    ext: &Path,
    end: Instant,
    report: &mut Report,
    _provider: Provider,
) -> Test<()> {
    // SAFETY: the caller owns the HWND, environment and controller on this STA.
    let (view, profile) = unsafe {
        c.SetBounds(RECT {
            left: 0,
            top: 0,
            right: 440,
            bottom: 620,
        })
        .map_err(|_| Issue::Runtime)?;
        let view = c.CoreWebView2().map_err(|_| Issue::Runtime)?;
        let profile = view
            .cast::<ICoreWebView2_13>()
            .and_then(|v| v.Profile())
            .map_err(|_| Issue::Runtime)?;
        let path = PathBuf::from(string(|p| profile.ProfilePath(p)).map_err(|_| Issue::Isolation)?);
        if !path
            .canonicalize()
            .map_err(|_| Issue::Isolation)?
            .starts_with(folder.canonicalize().map_err(|_| Issue::Isolation)?)
        {
            return Err(Issue::Isolation);
        }
        c.SetIsVisible(true).map_err(|_| Issue::Runtime)?;
        (view, profile)
    };
    let popup = Rc::new(RefCell::new(String::new()));
    configure(&view, env, popup.clone()).map_err(|_| Issue::Runtime)?;
    report.checks.push(Check::Isolated);
    if !navigate(&view, FORM_URL, end)? || !sees(&view, CONTROL, end)? {
        return Err(Issue::Form);
    }
    let profile = profile
        .cast::<ICoreWebView2Profile7>()
        .map_err(|_| Issue::Extension)?;
    let (tx, rx) = channel();
    let installed =
        ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |status, item| {
            let _ = tx.send(status.ok().and(item));
            Ok(())
        }));
    // SAFETY: the hash-verified extension directory lives past controller close.
    let address = unsafe {
        profile
            .AddBrowserExtension(&HSTRING::from(ext.as_os_str()), &installed)
            .map_err(|_| Issue::Extension)?;
        let item = receive(rx, end)?.ok_or(Issue::Extension)?;
        let mut enabled = BOOL::default();
        item.IsEnabled(&mut enabled).map_err(|_| Issue::Extension)?;
        if !enabled.as_bool() {
            return Err(Issue::Extension);
        }
        let id = string(|p| item.Id(p)).map_err(|_| Issue::Extension)?;
        report.checks.push(Check::Enabled);
        popup_url(&id).ok_or(Issue::Popup)?
    };
    popup.replace(address.clone());
    let styled = navigate(&view, FORM_URL, end)? && sees(&view, STYLES, end)?;
    if styled {
        report.checks.push(Check::Styles)
    }
    let ready = navigate(&view, &address, end)? && sees(&view, POPUP, end)?;
    if ready {
        report.checks.push(Check::Popup)
    }
    if !styled {
        return Err(Issue::Styles);
    }
    if !ready {
        return Err(Issue::Popup);
    }
    Ok(())
}

fn configure(
    view: &ICoreWebView2,
    env: &ICoreWebView2Environment,
    popup: Rc<RefCell<String>>,
) -> WinResult<()> {
    let mut token = 0;
    // SAFETY: handlers are installed before navigating. No messages or host
    // objects are exposed to the form or extension. Only the test URL and
    // the installed extension's own popup can be top-level documents.
    unsafe {
        let s = view.Settings()?;
        s.SetIsWebMessageEnabled(false)?;
        s.SetAreHostObjectsAllowed(false)?;
        s.SetAreDevToolsEnabled(false)?;
        s.SetIsBuiltInErrorPageEnabled(false)?;
        let s4 = s.cast::<ICoreWebView2Settings4>()?;
        s4.SetIsPasswordAutosaveEnabled(false)?;
        s4.SetIsGeneralAutofillEnabled(false)?;
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    let ok = string(|p| a.Uri(p)).is_ok_and(|u| allowed(&u, &popup.borrow()));
                    a.SetCancel(!ok)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetHandled(true)?
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a {
                    a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?
                }
                Ok(())
            })),
            &mut token,
        )?;
        let api = view.cast::<ICoreWebView2_22>()?;
        for pattern in [w!("https://*"), w!("http://*")] {
            api.AddWebResourceRequestedFilterWithRequestSourceKinds(
                pattern,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        }
        let env = env.clone();
        view.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move|_,args|{
            if let Some(a)=args {
                let req=a.Request()?;
                let uri=string(|p|req.Uri(p))?;
                let response=if uri==FORM_URL {
                    let body=SHCreateMemStream(Some(include_bytes!("../../assets/check/form.html"))).ok_or(E_FAIL)?;
                    env.CreateWebResourceResponse(&body,200,w!("OK"),w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; form-action 'none'; base-uri 'none'"))?
                } else {
                    env.CreateWebResourceResponse(None,403,w!("Forbidden"),w!("Cache-Control: no-store"))?
                };
                a.SetResponse(&response)?;
            }
            Ok(())
        })),&mut token)?;
    }
    Ok(())
}
fn navigate(view: &ICoreWebView2, url: &str, end: Instant) -> Test<bool> {
    let (tx, rx) = channel();
    let mut token = 0;
    let expected = url.to_owned();
    // SAFETY: remove this navigation's handler before the next navigation.
    unsafe {
        view.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |v, a| {
                let mut ok = BOOL::default();
                if let Some(a) = a {
                    a.IsSuccess(&mut ok)?
                }
                let target =
                    v.is_some_and(|v| string(|p| v.Source(p)).is_ok_and(|s| s == expected));
                let _ = tx.send(target && ok.as_bool());
                Ok(())
            })),
            &mut token,
        )
        .map_err(|_| Issue::Runtime)?;
        let result = if view.Navigate(&HSTRING::from(url)).is_ok() {
            receive(rx, end)
        } else {
            Ok(false)
        };
        let _ = view.remove_NavigationCompleted(token);
        result
    }
}

fn sees(view: &ICoreWebView2, js: &'static str, end: Instant) -> Test<bool> {
    let deadline = end.min(Instant::now() + Duration::from_secs(if js == POPUP { 35 } else { 5 }));
    while Instant::now() < deadline {
        let (tx, rx) = channel();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |status, data| {
            let _ = tx.send(status.is_ok() && data == "true");
            Ok(())
        }));
        // SAFETY: only static, boolean-only layout checks on a signed-out profile.
        if unsafe { view.ExecuteScript(&HSTRING::from(js), &handler) }.is_err() {
            return Ok(false);
        }
        if receive(rx, deadline)? {
            return Ok(true);
        }
        for _ in 0..20 {
            pump()
        }
    }
    Ok(false)
}
