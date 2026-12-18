//! WebView2 lives on the window's single UI apartment. Callbacks notify the
//! frame by posted messages so no modal UI or nested loops run inside COM.
use crate::{
    emblem::Emblem,
    frame::{self, shortcut},
    navigation::{HOME, Shield, web_url},
    store::Store,
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use url::Url;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HWND, RECT},
        UI::Shell::SHCreateMemStream,
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result as WinResult, w},
};

pub const PANEL: &str = "https://settings.glass.invalid/";
const PANEL_CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

// A posted FINISH belongs to one navigation. Several callbacks may be
// delivered in a single COM turn, before the frame drains its message queue.
#[derive(Default)]
struct Completions {
    latest: Cell<u64>,
    queue: RefCell<std::collections::VecDeque<(u64, bool)>>,
}
impl Completions {
    fn take(&self) -> Option<bool> {
        let (id, success) = self.queue.borrow_mut().pop_front()?;
        (id == self.latest.get()).then_some(success)
    }
}

// Keep the script's original WindowProxy alive. Dropping an abandoned
// request always completes it with Handled=true and no unmanaged popup.
pub struct PopupRequest {
    pub url: String,
    pub separate: bool,
    args: ICoreWebView2NewWindowRequestedEventArgs,
    guard: ICoreWebView2Deferral,
}
impl PopupRequest {
    pub fn bind(&self, view: &ICoreWebView2) -> WinResult<()> {
        unsafe { self.args.SetNewWindow(view) }
    }
}
impl Drop for PopupRequest {
    fn drop(&mut self) {
        unsafe {
            let _ = self.guard.Complete();
        }
    }
}
pub fn popup_allowed(raw: &str) -> bool {
    raw == "about:blank" || ordinary_url(raw).is_some_and(|u| u.as_str() != HOME)
}

#[derive(Clone)]
pub struct Browser {
    pub controller: ICoreWebView2Controller,
    pub view: ICoreWebView2,
    panel: bool,
    completed: Rc<Completions>,
    suspension: Rc<Cell<bool>>,
    muted_for_home: Rc<Cell<bool>>,
    emblem: Rc<Emblem>,
    #[cfg(feature = "autofill-candidate")]
    #[allow(clippy::type_complexity)]
    autofill_result: std::sync::Arc<
        std::sync::Mutex<Option<(u64, String, crate::autofill::Login, std::time::Instant)>>,
    >,
    #[cfg(feature = "autofill-candidate")]
    autofill_last: Rc<Cell<u64>>,
    #[cfg(feature = "autofill-candidate")]
    autofill_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

fn take_string(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut s = PWSTR::null();
    get(&mut s)?;
    Ok(CoTaskMemPWSTR::from(s).to_string())
}

/// Start WebView2 creation on its owning STA without a second message loop.
/// Both completions report into the window's normal dispatch queue.
pub fn environment(
    dir: &Path,
    ready: impl FnOnce(Option<ICoreWebView2Environment>) + 'static,
) -> WinResult<()> {
    let path = HSTRING::from(dir.as_os_str());
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    let args = HSTRING::from(
        "--enable-gpu-rasterization --enable-zero-copy --ignore-gpu-blocklist --enable-features=BackForwardCache,CanvasOopRasterization --disable-background-networking --disable-component-update --disable-default-apps --disable-domain-reliability --disable-client-side-phishing-detection --disable-features=OptimizationHints,MediaRouter,InterestFeedContentSuggestions --no-first-run --no-default-browser-check",
    );
    // SAFETY: options is created on this STA before environment creation.
    let _ = unsafe { options.SetAdditionalBrowserArguments(&args) };
    let handler =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
            ready(status.ok().and(env));
            Ok(())
        }));
    // SAFETY: WebView2 copies the strings and retains the callback until done.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &path, &options, &handler)
    }
}

pub fn controller(
    env: &ICoreWebView2Environment,
    host: HWND,
    ready: impl FnOnce(Option<ICoreWebView2Controller>) + 'static,
) -> WinResult<()> {
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |status, controller| {
            let c = status.ok().and(controller).filter(|c| unsafe {
                if c.SetIsVisible(false).is_ok() {
                    true
                } else {
                    let _ = c.Close();
                    false
                }
            });
            ready(c);
            Ok(())
        },
    ));
    // SAFETY: the caller owns the HWND on this STA. Late completions are discarded.
    unsafe { env.CreateCoreWebView2Controller(host, &handler) }
}

impl Browser {
    pub fn attach(
        hwnd: HWND,
        controller: ICoreWebView2Controller,
        env: &ICoreWebView2Environment,
        shield: Rc<Shield>,
        store: Rc<Store>,
        id: usize,
        panel: bool,
    ) -> Result<Self> {
        // SAFETY: the controller is live and accessed only on its apartment.
        let view = unsafe {
            controller.CoreWebView2().inspect_err(|_| {
                let _ = controller.Close();
            })?
        };
        let browser = Self {
            controller,
            view,
            panel,
            completed: Rc::default(),
            suspension: Rc::default(),
            muted_for_home: Rc::default(),
            emblem: Rc::new(Emblem::new(hwnd.0)),
            #[cfg(feature = "autofill-candidate")]
            autofill_result: Default::default(),
            #[cfg(feature = "autofill-candidate")]
            autofill_last: Default::default(),
            #[cfg(feature = "autofill-candidate")]
            autofill_busy: Default::default(),
        };
        if let Err(err) = browser.configure(hwnd, env.clone(), shield, store, id) {
            // SAFETY: this controller was just created on the UI apartment.
            unsafe {
                let _ = browser.controller.Close();
            }
            return Err(err.into());
        }
        Ok(browser)
    }

    fn configure(
        &self,
        hwnd: HWND,
        env: ICoreWebView2Environment,
        shield: Rc<Shield>,
        store: Rc<Store>,
        id: usize,
    ) -> WinResult<()> {
        let panel = self.panel;
        let v = &self.view;
        let mut token = 0;
        let started = self.completed.clone();
        let finished = self.completed.clone();
        let origin = Rc::new(RefCell::new(web_url(HOME)));
        let current = origin.clone();
        let starting_icon = self.emblem.clone();
        let source_icon = self.emblem.clone();
        let finished_icon = self.emblem.clone();
        let failed_icon = self.emblem.clone();
        // SAFETY: all event arguments and out pointers are used synchronously on
        // WebView2's STA. Handlers own their state, never the view/controller.
        unsafe {
            let settings = v.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(panel)?;
            settings.SetIsBuiltInErrorPageEnabled(!panel)?;
            if panel {
                settings.SetAreDevToolsEnabled(false)?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                configure_panel(v, hwnd, id)?;
            } else if let Ok(api) = v.cast::<ICoreWebView2_15>() {
                let icon = self.emblem.clone();
                // Favicon support is optional. Older runtimes can still browse.
                let _ = api.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                        if let Some(view) = sender {
                            request_icon(&view, &icon, false);
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }
            if let Ok(s) = settings.cast::<ICoreWebView2Settings4>() {
                s.SetIsPasswordAutosaveEnabled(false)?;
                s.SetIsGeneralAutofillEnabled(false)?;
            }
            if let Ok(s) = settings.cast::<ICoreWebView2Settings8>() {
                s.SetIsReputationCheckingRequired(true)?;
            }
            v.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let raw = take_string(|p| a.Uri(p))?;
                        if !navigation_allowed(panel, &raw) {
                            a.SetCancel(true)?;
                            frame::event(hwnd.0, id, frame::SYNC);
                            return Ok(());
                        }
                        let mut navigation_id = 0;
                        a.NavigationId(&mut navigation_id)?;
                        starting_icon.clear();
                        started.latest.set(navigation_id);
                        frame::event(hwnd.0, id, frame::START);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            v.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, args| {
                    if let Some(s) = sender {
                        let committed = source_icon.clear();
                        let url = take_string(|p| s.Source(p))?;
                        *current.borrow_mut() = web_url(&url);
                        // A fragment or pushState change may have no navigation
                        // completion. Refresh only an already committed page.
                        let mut new_document = BOOL::default();
                        if committed
                            && let Some(a) = args
                            && a.IsNewDocument(&mut new_document).is_ok()
                            && !new_document.as_bool()
                            && icon_page(&url)
                        {
                            source_icon.request(&s, &url, true);
                        }
                        frame::event(hwnd.0, id, frame::SYNC);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            v.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
                    frame::event(hwnd.0, id, frame::SYNC);
                    Ok(())
                })),
                &mut token,
            )?;
            v.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    if let Some(a) = args {
                        let mut navigation_id = 0;
                        a.NavigationId(&mut navigation_id)?;
                        if navigation_id == finished.latest.get() {
                            let mut success = BOOL::default();
                            a.IsSuccess(&mut success)?;
                            if !panel
                                && success.as_bool()
                                && let Some(view) = sender
                            {
                                request_icon(&view, &finished_icon, true);
                            }
                            finished
                                .queue
                                .borrow_mut()
                                .push_back((navigation_id, success.as_bool()));
                            frame::event(hwnd.0, id, frame::FINISH);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let popup_shield = shield.clone();
            let popup_origin = origin.clone();
            v.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                        if panel {
                            return Ok(());
                        }
                        let mut initiated = BOOL::default();
                        a.IsUserInitiated(&mut initiated)?;
                        let url = take_string(|p| a.Uri(p))?;
                        let separate = a.WindowFeatures().is_ok_and(|features| {
                            let (mut size, mut position) = (BOOL::default(), BOOL::default());
                            let _ = features.HasSize(&mut size);
                            let _ = features.HasPosition(&mut position);
                            size.as_bool() || position.as_bool()
                        });
                        // Block scripted popunder/ad windows (separate resized windows)
                        // while allowing normal user-clicked target="_blank" tab links
                        // (t.co, email click trackers, shorteners, Reddit, OAuth, etc.).
                        let blocked_ad = separate
                            && popup_origin.borrow().as_ref().is_some_and(|page| {
                                popup_shield.enabled(page)
                                    && (url == "about:blank"
                                        || popup_shield.blocks(page, &url, "document", "GET")
                                        || popup_looks_like_ad(page, &url))
                            });
                        if initiated.as_bool() && !blocked_ad && popup_allowed(&url) {
                            let guard = a.GetDeferral()?;
                            frame::popup(
                                hwnd.0,
                                id,
                                PopupRequest {
                                    url,
                                    separate,
                                    args: a,
                                    guard,
                                },
                            );
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if !panel {
                v.add_WindowCloseRequested(
                    &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                        frame::event(hwnd.0, id, frame::CLOSE_POPUP);
                        Ok(())
                    })),
                    &mut token,
                )?;
                if let Ok(v4) = v.cast::<ICoreWebView2_4>() {
                    v4.add_DownloadStarting(
                        &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                            if let Some(a) = args {
                                let dest = take_string(|p| a.ResultFilePath(p)).unwrap_or_default();
                                let uri = a
                                    .DownloadOperation()
                                    .ok()
                                    .and_then(|op| take_string(|p| op.Uri(p)).ok())
                                    .unwrap_or_default();
                                let file_name = Path::new(&dest)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or(&dest);
                                let allow = confirm_download(hwnd.0, file_name, &uri);
                                if !allow {
                                    let _ = a.SetCancel(true);
                                    let _ = a.SetHandled(true);
                                }
                            }
                            Ok(())
                        })),
                        &mut token,
                    )?;
                }
            }
            v.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        if let Ok(api) = a.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                            api.SetSavesInProfile(false)?;
                        }
                        if panel {
                            return a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                        }
                        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                        a.PermissionKind(&mut kind)?;
                        let uri = take_string(|p| a.Uri(p))?;
                        a.SetState(permission_state(&store, &uri, kind))?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            v.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                        a.ProcessFailedKind(&mut kind)?;
                        let action = match kind {
                            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                                frame::RESTART
                            }
                            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => frame::RETRY,
                            _ => return Ok(()),
                        };
                        failed_icon.clear();
                        frame::event(hwnd.0, id, action);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut key = 0;
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                        a.KeyEventKind(&mut kind)?;
                        if matches!(
                            kind,
                            COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                                | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                        ) {
                            a.VirtualKey(&mut key)?;
                            if let Some(action) = shortcut(key) {
                                a.SetHandled(true)?;
                                frame::key_command(hwnd.0, id, action);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.controller.add_MoveFocusRequested(
                &MoveFocusRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                        frame::event(hwnd.0, id, frame::FOCUS);
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // Only the local panel intercepts all requests. Ordinary views
            // intercept just the built-in list and reserved local resources.
            let advanced = v.cast::<ICoreWebView2_22>().ok();
            // Shared and service workers fan out to all matching views. Only
            // document requests have an unambiguous per-tab blocking policy.
            let sources = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT;
            let patterns = if panel {
                vec![format!("{PANEL}*")]
            } else {
                vec![format!("{HOME}*"), format!("{PANEL}*"), "*://*/*".into()]
            };
            for pattern in patterns {
                let pattern = HSTRING::from(pattern);
                if let Some(api) = &advanced {
                    api.AddWebResourceRequestedFilterWithRequestSourceKinds(
                        &pattern,
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                        sources,
                    )?;
                } else {
                    v.AddWebResourceRequestedFilter(
                        &pattern,
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    )?;
                }
            }
            v.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        if panel {
                            handle_request(&args, &env, &shield, None, true)?;
                        } else {
                            let page = origin.borrow();
                            handle_request(&args, &env, &shield, page.as_ref(), false)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Ok(api) = v.cast::<ICoreWebView2_9>() {
                api.add_IsDefaultDownloadDialogOpenChanged(
                    &IsDefaultDownloadDialogOpenChangedEventHandler::create(Box::new(
                        move |_, _| {
                            frame::event(hwnd.0, id, frame::SYNC);
                            Ok(())
                        },
                    )),
                    &mut token,
                )?;
            }
            // The compositor sees only opaque pages. Home is painted entirely
            // by the native frame. The hidden controller still owns history.
            #[cfg(all(test, feature = "autofill-candidate"))]
            if let Some(directory) = std::env::var_os("SUBVAULT_AUTOFILL_TEST_SITE") {
                let view3 = v.cast::<ICoreWebView2_3>()?;
                let path = HSTRING::from(directory.as_os_str());
                view3.SetVirtualHostNameToFolderMapping(
                    w!("login.subvault-test.invalid"),
                    &path,
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                )?;
                view3.SetVirtualHostNameToFolderMapping(
                    w!("other.subvault-test.invalid"),
                    &path,
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                )?;
            }
            self.controller.SetIsVisible(false)?;
        }
        Ok(())
    }

    pub fn navigate(&self, url: &str) -> WinResult<()> {
        if !navigation_allowed(self.panel, url) {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: the string stays alive for Navigate. NavigationStarting
        // separately checks redirects and navigations initiated by the page.
        unsafe { self.view.Navigate(&HSTRING::from(url)) }
    }
    pub fn location(&self) -> WinResult<String> {
        // SAFETY: Source allocates a COM-owned PWSTR, released by take_string.
        unsafe { take_string(|p| self.view.Source(p)) }
    }
    pub fn title(&self) -> String {
        // SAFETY: DocumentTitle allocates a COM string on this apartment.
        unsafe { take_string(|p| self.view.DocumentTitle(p)).unwrap_or_default() }
    }

    pub fn emblem(&self) -> &Emblem {
        &self.emblem
    }

    // Starting a later navigation invalidates any earlier queued completion.
    pub fn completion(&self) -> Option<bool> {
        self.completed.take()
    }

    pub fn pause_at_home(&self) {
        if let Ok(api) = self.view.cast::<ICoreWebView2_8>() {
            let mut muted = BOOL::default();
            // Only undo a mute that Glass applied itself.
            unsafe {
                if api.IsMuted(&mut muted).is_ok()
                    && !muted.as_bool()
                    && api.SetIsMuted(true).is_ok()
                {
                    self.muted_for_home.set(true);
                }
            }
        }
        self.suspend();
    }
    pub fn restore_from_home(&self) {
        self.resume();
        if self.muted_for_home.take()
            && let Ok(api) = self.view.cast::<ICoreWebView2_8>()
        {
            unsafe {
                let _ = api.SetIsMuted(false);
            }
        }
    }
    pub fn suspend(&self) {
        if self.suspension.get() {
            return;
        }
        let Ok(api) = self.view.cast::<ICoreWebView2_8>() else {
            return;
        };
        let mut visible = BOOL::default();
        let mut audio = BOOL::default();
        // SAFETY: query this controller only on its owning apartment. The
        // completion owns its flag and will release it even after tab close.
        unsafe {
            if self.controller.IsVisible(&mut visible).is_err()
                || visible.as_bool()
                || api.IsDocumentPlayingAudio(&mut audio).is_err()
                || audio.as_bool()
            {
                return;
            }
            let pending = self.suspension.clone();
            let view_ref = self.view.clone();
            pending.set(true);
            let done = TrySuspendCompletedHandler::create(Box::new(move |result, accepted| {
                // A refusal may still have an S_OK HRESULT. Restore normal memory target.
                if result.is_err() || !accepted {
                    pending.set(false);
                    if let Ok(mem) = view_ref.cast::<ICoreWebView2_19>() {
                        let _ = mem.SetMemoryUsageTargetLevel(
                            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
                        );
                    }
                }
                Ok(())
            }));
            if let Ok(mem) = self.view.cast::<ICoreWebView2_19>() {
                let _ = mem.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
            if api.TrySuspend(&done).is_err() {
                self.suspension.set(false);
                if let Ok(mem) = self.view.cast::<ICoreWebView2_19>() {
                    let _ = mem
                        .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
                }
            }
        }
    }

    /// True while a suspension was requested and WebView2 accepted it. A
    /// refusal clears the flag asynchronously; the sleep timer retries later.
    pub fn suspended(&self) -> bool {
        self.suspension.get()
    }

    pub fn resume(&self) {
        if self.suspension.take()
            && let Ok(api) = self.view.cast::<ICoreWebView2_3>()
        {
            // SAFETY: same STA as controller creation.
            unsafe {
                let _ = api.Resume();
            }
        }
        if let Ok(api) = self.view.cast::<ICoreWebView2_19>() {
            unsafe {
                let _ = api.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            }
        }
    }

    #[cfg(feature = "autofill-candidate")]
    pub fn start_autofill(&self, hwnd: HWND, id: usize) {
        if self.panel || !crate::autofill::maybe_paired() {
            return;
        }
        let Ok(raw) = self.location() else { return };
        let Ok(url) = Url::parse(&raw) else { return };
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url
                .host_str()
                .is_none_or(|h| h.ends_with('.') || h.ends_with(".glass.invalid"))
        {
            return;
        }
        let origin = url.origin().ascii_serialization();
        let nav = self.completed.latest.get();
        if nav == 0 || self.autofill_last.replace(nav) == nav {
            return;
        }
        let slot = self.autofill_result.clone();
        let done = self.completed.clone();
        let handle = hwnd.0 as usize;
        let busy = self.autofill_busy.clone();
        let js = HSTRING::from(format!(
            "{}({},null)",
            include_str!("../assets/autofill.js"),
            serde_json::to_string(&origin).unwrap_or_default()
        ));
        let callback = ExecuteScriptCompletedHandler::create(Box::new(move |status, data| {
            if status.is_err()
                || data != "true"
                || done.latest.get() != nav
                || busy.swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                return Ok(());
            }
            let (origin, slot, busy) = (origin.clone(), slot.clone(), busy.clone());
            std::thread::spawn(move || {
                if let Some(login) = crate::autofill::query(&origin)
                    && let Ok(mut result) = slot.lock()
                {
                    *result = Some((nav, origin, login, std::time::Instant::now()));
                    frame::event(handle as *mut std::ffi::c_void, id, frame::AUTOFILL_READY);
                }
                busy.store(false, std::sync::atomic::Ordering::Release);
            });
            Ok(())
        }));
        unsafe {
            let _ = self.view.ExecuteScript(&js, &callback);
        }
    }

    #[cfg(feature = "autofill-candidate")]
    pub fn finish_autofill(&self, active: bool) {
        let Some((nav, origin, login, at)) =
            self.autofill_result.lock().ok().and_then(|mut t| t.take())
        else {
            return;
        };
        if !active
            || self.panel
            || self.completed.latest.get() != nav
            || at.elapsed() > std::time::Duration::from_millis(500)
        {
            return;
        }
        let Ok(raw) = self.location() else { return };
        let Ok(url) = Url::parse(&raw) else { return };
        if url.origin().ascii_serialization() != origin
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return;
        }
        let args = serde_json::json!({"username":login.username,"password":login.password});
        let payload = HSTRING::from(format!(
            "{}({},{})",
            include_str!("../assets/autofill.js"),
            serde_json::to_string(&origin).unwrap_or_default(),
            args
        ));
        unsafe {
            let _ = self.view.ExecuteScript(&payload, None);
        }
    }

    pub fn translate(&self, manual: bool) {
        if self.panel
            || self
                .site()
                .is_none_or(|site| site.as_str().starts_with(HOME))
        {
            return;
        }
        let script = HSTRING::from(format!(
            "{}({manual})",
            include_str!("../assets/translate.js")
        ));
        // SAFETY: WebView2 copies the string during the call. No return data
        // from the document is needed or passed to native commands.
        unsafe {
            let _ = self.view.ExecuteScript(&script, None);
        }
    }

    pub fn post(&self, state: &serde_json::Value) {
        if self.panel && self.location().as_deref() == Ok(PANEL) {
            // SAFETY: WebView2 copies the JSON during this STA call.
            unsafe {
                let _ = self
                    .view
                    .PostWebMessageAsJson(&HSTRING::from(state.to_string()));
            }
        }
    }

    pub fn resize(&self, width: i32, height: i32) -> WinResult<()> {
        // SAFETY: these coordinates are local to the dedicated child host.
        unsafe {
            self.controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            })
        }
    }
    pub fn focus(&self) {
        // SAFETY: same STA and controller as at creation.
        unsafe {
            let _ = self
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    pub fn history(&self, back: bool) -> WinResult<bool> {
        let mut available = BOOL::default();
        // SAFETY: the out parameter is valid throughout the synchronous call.
        unsafe {
            if back {
                self.view.CanGoBack(&mut available)?;
                if available.as_bool() {
                    self.view.GoBack()?;
                }
            } else {
                self.view.CanGoForward(&mut available)?;
                if available.as_bool() {
                    self.view.GoForward()?;
                }
            }
        }
        Ok(available.as_bool())
    }
    pub fn downloads_open(&self) -> WinResult<bool> {
        let api = self.view.cast::<ICoreWebView2_9>()?;
        let mut visible = BOOL::default();
        // SAFETY: the boolean remains valid through this synchronous query.
        unsafe {
            api.IsDefaultDownloadDialogOpen(&mut visible)?;
        }
        Ok(visible.as_bool())
    }
    pub fn downloads(&self) -> WinResult<()> {
        let api = self.view.cast::<ICoreWebView2_9>()?;
        // SAFETY: same UI thread as the controller.
        unsafe {
            if self.downloads_open()? {
                api.CloseDefaultDownloadDialog()
            } else {
                api.OpenDefaultDownloadDialog()
            }
        }
    }
    pub fn site(&self) -> Option<Url> {
        self.location().ok().and_then(|s| web_url(&s))
    }
}

fn icon_page(source: &str) -> bool {
    // Match the exact URL policy Home applies when saving a tile.
    crate::store::library_url(source).is_ok()
}

fn request_icon(view: &ICoreWebView2, icon: &Emblem, committed: bool) {
    // SAFETY: called synchronously on the STA from this view's callback.
    if let Ok(source) = unsafe { take_string(|p| view.Source(p)) }
        && icon_page(&source)
    {
        icon.request(view, &source, committed);
    }
}

fn ordinary_url(raw: &str) -> Option<Url> {
    web_url(raw).filter(|url| {
        !url.host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "settings.glass.invalid")
    })
}

fn navigation_allowed(panel: bool, raw: &str) -> bool {
    if panel {
        raw == PANEL
    } else {
        raw == "about:blank" || ordinary_url(raw).is_some()
    }
}

fn trusted_message(top: &str, source: &str) -> bool {
    top == PANEL && source == PANEL
}

fn configure_panel(view: &ICoreWebView2, hwnd: HWND, id: usize) -> WinResult<()> {
    let mut token = 0;
    // SAFETY: callbacks read synchronous arguments on the UI apartment.
    // No frame has access to the native bridge, even during navigation.
    unsafe {
        view.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args {
                    a.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                if let (Some(view), Some(a)) = (sender, args) {
                    let top = take_string(|p| view.Source(p))?;
                    let source = take_string(|p| a.Source(p))?;
                    if trusted_message(&top, &source)
                        && let Ok(msg) =
                            serde_json::from_str::<serde_json::Value>(&take_string(|p| {
                                a.WebMessageAsJson(p)
                            })?)
                        && msg["action"].is_string()
                    {
                        frame::panel_message(hwnd.0, id, msg);
                    }
                }
                Ok(())
            })),
            &mut token,
        )
    }
}

fn permission_state(
    store: &Store,
    uri: &str,
    kind: COREWEBVIEW2_PERMISSION_KIND,
) -> COREWEBVIEW2_PERMISSION_STATE {
    let kind = match kind {
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microphone",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "location",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notifications",
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard",
        _ => return COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
    };
    // A subframe can request permission for a different origin than the tab.
    let Some(requester) = ordinary_url(uri) else {
        return COREWEBVIEW2_PERMISSION_STATE_DENY;
    };
    match store
        .permission(&requester.origin().ascii_serialization(), kind)
        .as_str()
    {
        "allow" => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        "deny" => COREWEBVIEW2_PERMISSION_STATE_DENY,
        _ => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
    }
}

fn panel_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "" => Some((
            "text/html; charset=utf-8",
            include_bytes!("../assets/settings/index.html"),
        )),
        "settings.css" => Some((
            "text/css; charset=utf-8",
            include_bytes!("../assets/settings/settings.css"),
        )),
        "settings.js" => Some((
            "text/javascript; charset=utf-8",
            include_bytes!("../assets/settings/settings.js"),
        )),
        _ => None,
    }
}

fn handle_request(
    args: &ICoreWebView2WebResourceRequestedEventArgs,
    env: &ICoreWebView2Environment,
    shield: &Shield,
    page: Option<&Url>,
    panel: bool,
) -> WinResult<()> {
    // SAFETY: response streams and header strings are passed to WebView2
    // synchronously on its own UI thread. No request content is copied to disk.
    unsafe {
        let request = args.Request()?;
        let uri = take_string(|p| request.Uri(p))?;
        if panel || uri.starts_with(HOME) || uri.starts_with(PANEL) {
            let (asset, csp) = if panel {
                (uri.strip_prefix(PANEL).and_then(panel_asset), PANEL_CSP)
            } else {
                (
                    uri.strip_prefix(HOME)
                        .and_then(crate::navigation::home_asset),
                    include_str!("../assets/home.csp").trim(),
                )
            };
            let Some((mime, data)) = asset else {
                let missing = env.CreateWebResourceResponse(
                    None,
                    404,
                    w!("Not Found"),
                    w!("Cache-Control: no-store"),
                )?;
                return args.SetResponse(&missing);
            };
            let stream = SHCreateMemStream(Some(data)).ok_or(E_FAIL)?;
            let headers = HSTRING::from(format!(
                "Content-Type: {mime}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {csp}"
            ));
            let response = env.CreateWebResourceResponse(&stream, 200, w!("OK"), &headers)?;
            return args.SetResponse(&response);
        }
        let Some(page) = page else { return Ok(()) };
        if !shield.enabled(page) {
            return Ok(());
        }
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        args.ResourceContext(&mut context)?;
        let kind = match context {
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => return Ok(()),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
            _ => "other",
        };
        let method = take_string(|p| request.Method(p))?;
        if shield.blocks(page, &uri, kind, &method) {
            let blocked = env.CreateWebResourceResponse(
                None,
                403,
                w!("Blocked"),
                w!("Cache-Control: no-store"),
            )?;
            args.SetResponse(&blocked)?;
        }
        Ok(())
    }
}

fn popup_looks_like_ad(page: &Url, target: &str) -> bool {
    if target == "about:blank" {
        return false;
    }
    let Ok(dest) = Url::parse(target) else {
        return false;
    };
    if dest.host_str() == page.host_str() {
        return false;
    }
    let lower = target.to_ascii_lowercase();
    [
        "popunder",
        "pop-under",
        "clickunder",
        "zoneid=",
        "subid=",
        "aff_id=",
        "clickid=",
        "/pop/",
        "/redirect.php",
        "/go.php",
        "/track.php",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn download_is_risky(file_name: &str) -> bool {
    let lower = file_name.trim().to_ascii_lowercase();
    [
        ".exe", ".msi", ".msix", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".jse", ".scr", ".com",
        ".pif", ".hta", ".reg", ".rar", ".zip", ".7z", ".iso", ".img", ".dll",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn download_prompt_text(file_name: &str, uri: &str) -> String {
    let source = Url::parse(uri)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| {
            if uri.trim().is_empty() {
                "unknown source".into()
            } else {
                uri.chars().take(120).collect()
            }
        });
    let safe_name = if file_name.trim().is_empty() {
        "unnamed file"
    } else {
        file_name
    };
    let warning = if download_is_risky(safe_name) {
        "\n\nWarning: This file type can run code or unpack programs on your PC."
    } else {
        ""
    };
    format!(
        "A site wants to download:\n\nFile: {safe_name}\nFrom: {source}{warning}\n\nAllow this download? Choosing No cancels it before anything is saved."
    )
}

fn confirm_download(hwnd: *mut std::ffi::c_void, file_name: &str, uri: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };
    let text: Vec<u16> = download_prompt_text(file_name, uri)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let title: Vec<u16> = "Sub Search — Confirm download"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let flags = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST;
    // SAFETY: NUL-terminated UTF-16 strings outlive the modal call on the UI thread.
    unsafe { MessageBoxW(hwnd, text.as_ptr(), title.as_ptr(), flags) == IDYES }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_and_empty_pages_never_request_favicons() {
        for page in [
            HOME,
            PANEL,
            "about:blank",
            "https://start.glass.invalid./other",
            "file:///x",
            "",
        ] {
            assert!(!icon_page(page));
        }
        assert!(icon_page("https://example.org/"));
        assert!(!icon_page(&format!(
            "https://example.org/{}",
            "x".repeat(4096)
        )));
    }

    #[test]
    fn stale_completions_cannot_consume_a_later_visit() {
        let events = Completions::default();
        events.latest.set(701);
        events.queue.borrow_mut().push_back((701, true));
        events.latest.set(702);
        events.queue.borrow_mut().push_back((702, false));
        assert_eq!(events.take(), None);
        assert_eq!(events.take(), Some(false));
        assert_eq!(events.take(), None);
    }
    #[test]
    fn settings_controller_stays_on_the_bundled_document() {
        assert!(navigation_allowed(true, PANEL));
        assert!(!navigation_allowed(false, PANEL));
        assert!(navigation_allowed(false, "https://example.org/"));
        for url in [
            "about:blank",
            "http://settings.glass.invalid/",
            "https://settings.glass.invalid.example/",
            "https://settings.glass.invalid:444/",
            "https://settings.glass.invalid/?q=1",
            "https://settings.glass.invalid/#history",
            "https://settings.glass.invalid/settings.js",
        ] {
            assert!(!navigation_allowed(true, url));
            assert!(!trusted_message(PANEL, url));
            assert!(!trusted_message(url, PANEL));
        }
        assert!(trusted_message(PANEL, PANEL));
        assert!(!navigation_allowed(false, "javascript:void(0)"));
    }

    #[test]
    fn ordinary_link_targets_exclude_the_panel_and_non_web_uris() {
        assert_eq!(
            ordinary_url("https://example.org/article")
                .unwrap()
                .as_str(),
            "https://example.org/article"
        );
        for url in [
            PANEL,
            "https://SETTINGS.glass.invalid./settings.js",
            "https://settings.glass.invalid:443/?query",
            "https://name:password@example.org/",
            "about:blank",
            "file:///local",
        ] {
            assert!(ordinary_url(url).is_none());
        }
    }

    #[test]
    fn only_three_local_assets_are_served() {
        for name in ["", "settings.css", "settings.js"] {
            assert!(!panel_asset(name).unwrap().1.is_empty());
        }
        for name in [
            "../glass.json",
            "settings.js?query",
            "settings.css/",
            "other.js",
        ] {
            assert!(panel_asset(name).is_none());
        }
    }

    #[test]
    fn permissions_use_the_requesting_origin_and_kind() {
        let store = Store::default();
        store
            .action(&serde_json::json!({
                "action":"permission", "origin":"https://site.example:8443",
                "kind":"camera", "state":"allow"
            }))
            .unwrap();
        let camera = COREWEBVIEW2_PERMISSION_KIND_CAMERA;
        let uri = "https://site.example:8443/call?id=1";
        assert_eq!(
            permission_state(&store, uri, camera),
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        );
        for other in [
            "https://site.example/",
            "http://site.example:8443/",
            "https://other.site.example:8443/",
        ] {
            assert_eq!(
                permission_state(&store, other, camera),
                COREWEBVIEW2_PERMISSION_STATE_DEFAULT
            );
        }
        assert_eq!(
            permission_state(&store, uri, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE),
            COREWEBVIEW2_PERMISSION_STATE_DEFAULT
        );
        assert_eq!(
            permission_state(&store, "file:///local", camera),
            COREWEBVIEW2_PERMISSION_STATE_DENY
        );
        for (label, kind) in [
            ("location", COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION),
            ("clipboard", COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ),
            ("notifications", COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS),
            ("microphone", COREWEBVIEW2_PERMISSION_KIND_MICROPHONE),
        ] {
            store
                .action(&serde_json::json!({
                    "action":"permission", "origin":"https://site.example:8443",
                    "kind":label, "state":"deny"
                }))
                .unwrap();
            assert_eq!(
                permission_state(&store, uri, kind),
                COREWEBVIEW2_PERMISSION_STATE_DENY
            );
        }
    }

    #[test]
    fn download_prompt_flags_risky_extensions_and_extracts_host() {
        assert!(download_is_risky("OperaSetup.exe"));
        assert!(download_is_risky("archive.part15.RAR"));
        assert!(!download_is_risky("notes.txt"));
        let msg = download_prompt_text("OperaSetup.exe", "https://werefilledwit.org/Tk/setup.exe");
        assert!(msg.contains("OperaSetup.exe"));
        assert!(msg.contains("werefilledwit.org"));
        assert!(msg.contains("Warning:"));
    }

    #[test]
    fn popup_ad_heuristic_blocks_cross_origin_redirects_only() {
        let page = Url::parse("https://example.com/").unwrap();
        assert!(popup_looks_like_ad(&page, "https://ad.net/go.php?zoneid=99"));
        assert!(popup_looks_like_ad(&page, "https://tracker.io/?clickid=abc"));
        assert!(!popup_looks_like_ad(&page, "https://accounts.google.com/o/oauth2/auth"));
        assert!(!popup_looks_like_ad(&page, "https://example.com/go.php?zoneid=1"));
    }
}
