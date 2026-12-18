//! Native window, accessible Win32 buttons and address edit. Single STA.
//! The thread-local stores an Rc, so nested Win32 messages take only shared
//! references and never an outstanding mutable borrow of the frame.
mod caption;
mod engine;
mod home;
mod icons;
mod timing;
use crate::board::Point;
use home::{Editor, Home};
mod pages;
mod native_settings;
mod omnibox;
mod settings;
use crate::{
    appearance::Appearance,
    desktop,
    glass::*,
    navigation::{HOME, Shield, destination_for, web_url},
    store::Store,
    strip::{Hit, Strip},
    tabs::Deck,
    web::{self, Browser, PANEL},
};
use serde_json::{Value, json};
use settings::Request;
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use windows::Win32::Foundation::HWND as ComWindow;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            LibraryLoader::GetModuleHandleW,
            SystemServices::SS_BLACKRECT,
        },
        UI::{
            Controls::{DRAWITEMSTRUCT, EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSELEAVE},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub const ACTION: u32 = WM_APP + 24;
const FIRST: usize = 100;
const EDIT: usize = 120;
const SITE: usize = 121;
pub const START: usize = 200;
pub const SYNC: usize = 201;
pub const FINISH: usize = 202;
pub const FOCUS: usize = 203;
pub const RESTART: usize = 204;
pub const RETRY: usize = 205;
pub const CLOSE_POPUP: usize = 239;
const GO_HOME: usize = 206;
const FULL: usize = 207;
const MEASURE_TIMER: usize = 7;
const ZOOM_IN: usize = 209;
const ZOOM_OUT: usize = 210;
const RESET: usize = 211;
const EXIT_FULL: usize = 212;
const SHIELD_TOGGLE: usize = 213;
const STOP: usize = 214;
const CLEAR: usize = 215;
const FROSTED: usize = 216;
const SOLID: usize = 217;
const NEW: usize = 218;
const NEW_WINDOW: usize = 249;
const AI_MODE: usize = 250;
#[cfg(feature = "autofill-candidate")]
pub const AUTOFILL_READY: usize = 251;
const WEBAPP: usize = 252;
pub const CLOSE_TAB: usize = 219;
const REOPEN: usize = 220;
const PREVIOUS_TAB: usize = 221;
const NEXT_TAB: usize = 222;
const SETTINGS: usize = 223;
const BOOKMARK: usize = 224;
const BOOKMARKS: usize = 225;
const HISTORY: usize = 226;
const TRANSLATE: usize = 227;
const PERMISSIONS: usize = 228;
const BRIDGE: usize = 229;
const PRIVACY: usize = 230;
const SAVE_HOME: usize = 231;
pub const ICON_READY: usize = 232;
const WARM: usize = 233;
const ENGINE_READY: usize = 234;
const VAULT_READY: usize = 236;
const UPDATES: usize = 237;
const UPDATE_CHANGED: usize = 238;
const ICON_TIMER: usize = 5;
const SPARE_TIMER: usize = 6;
const NOTICE_TIMER: usize = 2;
const VIEW_TIMER: usize = 3;
const TWEEN_TIMER: usize = 4;
const SELECT_TAB: usize = 240;
const LAST_TAB: usize = 248;
const SLEEP_TIMER: usize = 1;
const FINISHES: [(usize, Backdrop, &str); 3] = [
    (CLEAR, Backdrop::Transparent, "Clear glass"),
    (FROSTED, Backdrop::Acrylic, "Frosted glass"),
    (SOLID, Backdrop::Solid, "Solid background"),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn event(hwnd: HWND, tab: usize, action: usize) {
    unsafe {
        PostMessageW(hwnd, ACTION, action, tab as LPARAM);
    }
}
pub fn popup(hwnd: HWND, tab: usize, request: web::PopupRequest) {
    match crate::webapps::popup(hwnd, request) {
        Ok(()) => {}
        Err(request) => settings::enqueue(hwnd, tab, Request::Popup(request)),
    }
}
pub fn panel_message(hwnd: HWND, tab: usize, msg: Value) {
    settings::enqueue(hwnd, tab, Request::Panel(msg));
}
pub fn key_command(hwnd: HWND, source: usize, action: usize) {
    if action != SAVE_HOME {
        command(hwnd, action);
        return;
    }
    // Capture before posting. Ctrl+Tab or a navigation may already be queued.
    if let Some(frame) = window_frame(hwnd).filter(|f| f.active_id() == source) {
        let url = frame.tabs.borrow().current().url.clone();
        settings::enqueue(hwnd, source, Request::Save(url));
    }
}
pub fn command(hwnd: HWND, id: usize) {
    // SAFETY: numeric commands carry no borrowed pointers.
    unsafe {
        PostMessageW(hwnd, ACTION, id, 0);
    }
}
pub fn shortcut(key: u32) -> Option<usize> {
    // SAFETY: querying the current thread's input state.
    let (ctrl, alt, shift) = unsafe {
        (
            GetKeyState(VK_CONTROL.into()) < 0,
            GetKeyState(VK_MENU.into()) < 0,
            GetKeyState(VK_SHIFT.into()) < 0,
        )
    };
    match (key as u16, ctrl, alt) {
        (VK_L, true, false) | (VK_K, true, false) | (VK_E, true, false) | (VK_D, false, true) | (VK_F6, false, false) => Some(FOCUS),
        (VK_R, true, false) | (VK_F5, false, false) => Some(REFRESH),
        (VK_J, true, false) => Some(DOWNLOADS),
        (VK_HOME, false, true) => Some(GO_HOME),
        (VK_LEFT, false, true) => Some(BACK),
        (VK_RIGHT, false, true) => Some(NEXT),
        (VK_F11, false, false) if !shift => Some(FULL),
        (VK_W, true, false) | (VK_F4, true, false) => Some(CLOSE_TAB),
        (VK_N, true, false) if !shift => Some(NEW_WINDOW),
        (VK_T, true, false) => Some(if shift { REOPEN } else { NEW }),
        (VK_TAB, true, false) => Some(if shift { PREVIOUS_TAB } else { NEXT_TAB }),
        (VK_NEXT, true, false) => Some(NEXT_TAB),
        (VK_PRIOR, true, false) => Some(PREVIOUS_TAB),
        (VK_O, true, false) | (VK_B, true, false) if shift => Some(BOOKMARKS),
        (VK_H, true, false) => Some(HISTORY),
        (VK_S, true, false) if shift => Some(SAVE_HOME),
        (VK_D, true, false) => Some(BOOKMARK),
        (VK_OEM_COMMA, true, false) => Some(SETTINGS),
        (n @ VK_1..=VK_9, true, false) if !shift => Some(SELECT_TAB + usize::from(n - VK_1)),
        _ => None,
    }
}
fn message(hwnd: HWND, msg: &str) {
    // SAFETY: both strings live for the whole modal call.
    unsafe {
        MessageBoxW(
            hwnd,
            wide(msg).as_ptr(),
            w!("Sub Search"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

thread_local! {
    static FRAME: RefCell<Vec<Rc<Frame>>> = const { RefCell::new(Vec::new()) };
    static CLOSED_SESSIONS: RefCell<Vec<crate::tabs::Session>> = const { RefCell::new(Vec::new()) };
}
fn window_frame(hwnd: HWND) -> Option<Rc<Frame>> {
    FRAME.with(|v| v.borrow().iter().find(|f| f.hwnd == hwnd).cloned())
}
fn window_count() -> usize {
    FRAME.with(|v| v.borrow().len())
}
fn forget_tab_session(profile: &std::path::Path) -> std::io::Result<()> {
    CLOSED_SESSIONS.with(|v| v.take());
    match std::fs::remove_file(profile.join("tabs.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
fn regular_window_count() -> usize {
    FRAME.with(|v| v.borrow().iter().filter(|f| !f.popup_window).count())
}

struct Frame {
    hwnd: HWND,
    popup_window: bool,
    buttons: [HWND; LABELS.len()],
    edit: HWND,
    site: HWND,
    font: Cell<HFONT>,
    brush: HBRUSH,
    home_brush: HBRUSH,
    editor: Cell<Editor>,
    home: Rc<RefCell<Home>>,
    icons: icons::Icons,
    engine: engine::Engine,
    timing: timing::Timing,
    updates: Rc<crate::updates::Control>,
    vault: std::sync::Arc<std::sync::Mutex<crate::vault::Report>>,
    layout: Cell<Layout>,
    state: Cell<State>,
    pixels: RefCell<Vec<u8>>,
    label: RefCell<Vec<u8>>,
    backdrop: Cell<Backdrop>,
    preferred: Cell<Backdrop>,
    layered: bool,
    native_rounding: Cell<bool>,
    tabs: RefCell<Deck<Browser>>,
    env: RefCell<Option<ICoreWebView2Environment>>,
    profile: Option<std::path::PathBuf>,

    queue: RefCell<std::collections::VecDeque<(usize, Request)>>,
    store: Rc<Store>,
    appearance: RefCell<Appearance>,
    panel_context: RefCell<Value>,
    first_tab: Cell<usize>,
    hover: Cell<Option<Hit>>,
    pressing: Cell<Option<Hit>>,
    pressed_save: RefCell<Option<(usize, String)>>,
    panel_target: Cell<Option<&'static str>>,
    native_settings: RefCell<native_settings::NativeSettings>,
    omnibox: RefCell<omnibox::OmniboxPopup>,
    geometry: Cell<(i32, i32, bool, bool)>,
    minimised: Cell<bool>,
    shield: Rc<Shield>,
    url: RefCell<String>,
    saved: Cell<Option<(RECT, bool)>>,
    retry: Cell<Option<Instant>>,
}
impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: child controls have been destroyed and their GDI objects released.
        unsafe {
            DeleteObject(self.font.get());
            DeleteObject(self.brush);
            DeleteObject(self.home_brush);
            let ob = self.omnibox.borrow().hwnd;
            if !ob.is_null() { DestroyWindow(ob); }
        }
    }
}
impl Frame {
    fn create(hwnd: HWND, profile: Option<std::path::PathBuf>) -> Option<Rc<Self>> {
        Self::create_peer(hwnd, profile, None, false)
    }
    fn create_peer(
        hwnd: HWND,
        profile: Option<std::path::PathBuf>,
        parent: Option<&Frame>,
        popup_window: bool,
    ) -> Option<Rc<Self>> {
        // SAFETY: parent window and module are live on this thread. Child IDs
        // are integers in the HMENU slot, as required by CreateWindowExW.
        unsafe {
            let instance = GetModuleHandleW(null());
            let mut buttons = [null_mut(); LABELS.len()];
            for (i, name) in LABELS.iter().enumerate() {
                let b = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    wide(name).as_ptr(),
                    WS_CHILD | WS_TABSTOP | WS_CLIPSIBLINGS | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    (FIRST + i) as HMENU,
                    instance,
                    null(),
                );
                if b.is_null() || SetWindowSubclass(b, Some(button_proc), i, 0) == 0 {
                    return None;
                }
                buttons[i] = b;
            }
            // Isolate GDI's alpha-less EDIT painting (text, selection and
            // blinking caret) in an opaque surface within the glass frame.
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_TABSTOP | WS_CLIPSIBLINGS | ES_AUTOHSCROLL as u32,
                0,
                0,
                0,
                0,
                hwnd,
                EDIT as HMENU,
                instance,
                null(),
            );
            if edit.is_null() {
                return None;
            }
            let original_style = GetWindowLongPtrW(edit, GWL_EXSTYLE);
            SetWindowLongPtrW(edit, GWL_EXSTYLE, original_style | WS_EX_LAYERED as isize);
            let layered = SetLayeredWindowAttributes(edit, 0, 255, LWA_ALPHA) != 0;
            if !layered {
                // Without isolated child layers, keep the frame opaque too.
                SetWindowLongPtrW(edit, GWL_EXSTYLE, original_style);
            }
            SendMessageW(edit, EM_SETLIMITTEXT, 32768, 0);
            // Keep the renderer in its own opaque child. A visible transparent
            // HWND would exclude the home area from parent paint operations.
            let site = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | SS_BLACKRECT,
                0,
                0,
                0,
                0,
                hwnd,
                SITE as HMENU,
                instance,
                null(),
            );
            if site.is_null() {
                return None;
            }
            let store = parent.map(|f| f.store.clone()).unwrap_or_else(|| {
                Rc::new(profile.as_deref().map(Store::open).unwrap_or_default())
            });
            let deck = profile
                .as_deref()
                .filter(|_| parent.is_none())
                .filter(|_| store.data.borrow().settings.record_history)
                .and_then(crate::tabs::load_session)
                .unwrap_or_default();
            let f = Rc::new(Self {
                hwnd,
                popup_window,
                buttons,
                edit,
                site,
                font: Cell::new(null_mut()),
                brush: CreateSolidBrush(0x2a1a0c),
                home_brush: CreateSolidBrush(0x221810),
                editor: Cell::default(),
                home: parent
                    .map(|p| p.home.clone())
                    .unwrap_or_else(|| Rc::new(RefCell::new(Home::open(profile.as_deref())))),
                icons: icons::Icons::default(),
                engine: engine::Engine::default(),
                timing: timing::Timing::new(),
                updates: parent.map(|p| p.updates.clone()).unwrap_or_default(),
                vault: Default::default(),
                layout: Cell::default(),
                state: Cell::default(),
                pixels: RefCell::default(),
                label: RefCell::default(),
                preferred: Cell::new(Backdrop::Solid),
                backdrop: Cell::new(Backdrop::Solid),
                layered,
                native_rounding: Cell::new(desktop::native_corners(hwnd, true)),
                tabs: RefCell::new(deck),
                env: RefCell::new(parent.and_then(|p| p.env.borrow().clone())),
                profile,

                queue: RefCell::default(),
                shield: parent
                    .map(|p| p.shield.clone())
                    .unwrap_or_else(|| Rc::new(Shield::with_store(store.clone()))),
                store,
                appearance: RefCell::default(),
                panel_context: RefCell::new(json!({"url":"","title":""})),
                first_tab: Cell::default(),
                hover: Cell::default(),
                pressing: Cell::default(),
                pressed_save: RefCell::default(),
                panel_target: Cell::default(),
                native_settings: RefCell::new(native_settings::NativeSettings::new()),
                omnibox: RefCell::new(omnibox::OmniboxPopup::default()),
                geometry: Cell::default(),
                minimised: Cell::default(),
                url: RefCell::new(HOME.into()),
                saved: Cell::default(),
                retry: Cell::default(),
            });
            FRAME.with(|v| v.borrow_mut().push(f.clone()));
            if let Err(e) = f.sync_appearance() {
                message(hwnd, &e);
            }
            Some(f)
        }
    }
    fn focus_content(&self) {
        // SAFETY: a hidden WebView2 cannot take focus. At home the top-level
        // HWND handles keyboard accelerators and receives clicks on the glass.
        unsafe {
            if IsWindowVisible(self.site) != 0
                && let Some(w) = self.browser()
            {
                w.focus();
            } else {
                SetFocus(self.hwnd);
            }
        }
    }

    fn show_site(&self, web: &Browser, show: bool) {
        // SAFETY: parent and controller are both owned by the UI thread.
        unsafe {
            let visible = IsWindowVisible(self.site) != 0;
            if show == visible {
                return;
            }
            if show {
                if self.editor.get() != Editor::Address {
                    self.dismiss_edit();
                }
                ShowWindow(self.site, SW_SHOWNOACTIVATE);
                let _ = web.controller.SetIsVisible(true);
                if GetFocus() != self.edit {
                    web.focus();
                }
            } else {
                let _ = web.controller.SetIsVisible(false);
                ShowWindow(self.site, SW_HIDE);
                if GetFocus() != self.edit {
                    SetFocus(self.hwnd);
                }
            }
            self.repaint_frame();
        }
    }
    fn update(&self, mutate: impl FnOnce(&mut State)) {
        let mut state = self.state.get();
        mutate(&mut state);
        if self.state.replace(state) != state {
            self.render();
        }
    }
    fn refresh_label(&self) {
        let l = self.layout.get();
        let current = self.url.borrow();
        let label = if current.as_str() == PANEL {
            "Sub Search settings"
        } else if current.as_str() == HOME {
            "Search or enter address"
        } else {
            &current
        };
        let mask = desktop::label_mask(self.font.get(), l.edit.w, l.edit.h, label);
        self.label.replace(mask);
    }
    fn render(&self) {
        let l = self.layout.get();
        if l.width == 0 {
            return;
        }
        let palette = self.appearance.borrow().palette(self.backdrop.get());
        if let Some(mut map) = draw_palette(l, self.state.get(), palette) {
            self.paint_tabs(&mut map);
            // The EDIT child covers the label during typing. The cached mask
            // avoids asking GDI to rasterise text on every hover.
            if self.state.get().focused != Some(ADDRESS) {
                paint_label(
                    &mut map,
                    l.edit,
                    &self.label.borrow(),
                    if self.url.borrow().as_str() == HOME {
                        211
                    } else {
                        250
                    },
                );
            }
            let mut bits = map.take();
            // Convert RGBA to premultiplied BGRA without dropping alpha.
            for p in bits.as_chunks_mut::<4>().0 {
                p.swap(0, 2)
            }
            self.pixels.replace(bits);
            // SAFETY: invalidation queues paint for the live children.
            unsafe {
                let header = RECT {
                    left: 0,
                    top: 0,
                    right: l.width,
                    bottom: l.height,
                };
                InvalidateRect(self.hwnd, &header, 0);
            }
        }
    }
    fn blit(&self, dc: HDC, offset: Area) {
        let bits = self.pixels.borrow();
        let l = self.layout.get();
        if bits.is_empty() || bits.len() != l.width as usize * l.height as usize * 4 {
            return;
        }
        let info = desktop::bitmap(l.width, l.height);
        // SAFETY: a top-down 32-bit DIB with tightly packed rows. GDI clips
        // the same cached bitmap to each owner's device context.
        unsafe {
            SetDIBitsToDevice(
                dc,
                -offset.x,
                -offset.y,
                l.width as u32,
                l.height as u32,
                0,
                0,
                0,
                l.height as u32,
                bits.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    }
    fn resize(&self) {
        // SAFETY: all handles belong to this window. SetWindowRgn takes
        // ownership only on success. Replace the font after WM_SETFONT.
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                return;
            }
            let mut r = RECT::default();
            GetClientRect(self.hwnd, &mut r);
            if r.right <= 0 || r.bottom <= 0 {
                return;
            }
            let max = IsZoomed(self.hwnd) != 0;
            let full = self.saved.get().is_some();
            let old = self.layout.get();
            let geom = (r.right, r.bottom, max, full);
            let previous = self.geometry.replace(geom);
            let l = Layout::new(r.right, GetDpiForWindow(self.hwnd).max(96), !max && !full);
            if geom == previous && l == old {
                return;
            }
            if l.scale != old.scale || l.font_size() != old.font_size() {
                let font = CreateFontW(
                    -l.font_size(),
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    0,
                    0,
                    ANTIALIASED_QUALITY.into(),
                    0,
                    w!("Segoe UI"),
                );
                SendMessageW(self.edit, WM_SETFONT, font as usize, 0);
                let prev = self.font.replace(font);
                if !prev.is_null() {
                    DeleteObject(prev);
                }
            }
            if full {
                self.dismiss_edit();
            }
            let mut state = self.state.get();
            state.maximised = max;
            self.state.set(state);
            // Update the cached geometry before child controls receive any
            // synchronous position or owner-draw messages.
            self.layout.set(l);
            if l != old {
                self.refresh_label();
            }
            if !full && (l != old || previous.3 || previous.2 != max) {
                self.render();
            }
            let move_flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS;
            for (i, (b, area)) in self.buttons.iter().zip(l.buttons).enumerate() {
                if old.buttons[i] == area && previous.3 == full {
                    continue;
                }
                SetWindowPos(
                    *b,
                    null_mut(),
                    area.x,
                    area.y,
                    area.w,
                    area.h,
                    move_flags | SWP_HIDEWINDOW,
                );
            }
            if l.edit != old.edit || self.editor.get() != Editor::Address {
                self.place_editor();
            }
            if self.native_rounding.get() {
                if old.radius != l.radius {
                    desktop::native_corners(self.hwnd, l.radius > 0);
                }
            } else {
                let region = if l.radius > 0 {
                    CreateRoundRectRgn(0, 0, r.right + 1, r.bottom + 1, l.radius * 2, l.radius * 2)
                } else {
                    null_mut()
                };
                if SetWindowRgn(self.hwnd, region, 0) == 0 && !region.is_null() {
                    DeleteObject(region);
                }
            }
            let border = if full || max {
                0
            } else {
                (3. * l.scale).round() as i32
            };
            let top = if full { 0 } else { l.height };
            let width = (r.right - 2 * border).max(1);
            let height = (r.bottom - top - border).max(1);
            SetWindowPos(
                self.site,
                null_mut(),
                border,
                top,
                width,
                height,
                move_flags,
            );
            if let Some(web) = self.browser() {
                let _ = web.resize(width, height);
            }
            self.repaint_frame();
        }
    }
    fn repaint_frame(&self) {
        // SAFETY: the parent and the child controls now have matching bounds.
        unsafe {
            RedrawWindow(
                self.hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_NOERASE,
            );
        }
    }
    fn button_at(&self, x: i32, y: i32) -> Option<usize> {
        if self.saved.get().is_some() {
            return None;
        }
        self.layout
            .get()
            .buttons
            .iter()
            .position(|a| x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h)
    }
    fn paint(&self) {
        // SAFETY: BeginPaint/EndPaint bracket the DC, and selected objects
        // are restored before the DC is released.
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(self.hwnd, &mut ps);
            // WS_CLIPCHILDREN keeps this off the WebView2 and edit surfaces.
            let top = if self.saved.get().is_none() {
                self.layout.get().height
            } else {
                0
            };
            let mut body = ps.rcPaint;
            body.top = body.top.max(top);
            if body.bottom > body.top {
                let mut bounds = RECT::default();
                GetClientRect(self.hwnd, &mut bounds);
                bounds.top = top;
                if self.native_settings_open() {
                    self.paint_native_settings(dc, body, bounds);
                } else {
                    self.paint_body(dc, body, bounds);
                }
            }
            if ps.rcPaint.top < top {
                self.blit(dc, Area::default());
            }
            EndPaint(self.hwnd, &ps);
        }
    }
    fn address(&self) {
        if self.editor.get() != Editor::Address {
            self.dismiss_edit();
        }
        if self.saved.get().is_some() {
            self.fullscreen();
        }
        let url = self.url.borrow().clone();
        let content = if url == HOME || url == PANEL {
            ""
        } else {
            &url
        };
        // SAFETY: the edit owns a copy of the supplied text.
        unsafe {
            if IsWindowVisible(self.edit) == 0 {
                SetWindowTextW(self.edit, wide(content).as_ptr());
                ShowWindow(self.edit, SW_SHOW);
            }
            SetFocus(self.edit);
            SendMessageW(self.edit, EM_SETSEL, 0, -1);
        }
    }
    fn dismiss_edit(&self) {
        // SAFETY: only affects the frame's child edit.
        unsafe {
            if IsWindowVisible(self.edit) != 0 {
                ShowWindow(self.edit, SW_HIDE);
                self.update(|s| {
                    if s.focused == Some(ADDRESS) {
                        s.focused = None;
                    }
                });
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
        if self.editor.replace(Editor::Address) != Editor::Address {
            self.place_editor();
        }
    }
    fn submit(&self) {
        let start = Instant::now();
        let mut buffer = vec![0u16; 32769];
        // SAFETY: space for the full EM_SETLIMITTEXT limit plus terminator.
        let len = unsafe { GetWindowTextW(self.edit, buffer.as_mut_ptr(), buffer.len() as i32) };
        let input = String::from_utf16_lossy(&buffer[..len.max(0) as usize]);
        if let Editor::Rename(id) = self.editor.get() {
            self.rename(id, &input);
            return;
        }
        let dest = {
            let data = self.store.data.borrow();
            let s = &data.settings;
            destination_for(
                &input,
                if self.editor.get() == Editor::Search {
                    &s.home_search
                } else {
                    &s.search
                },
            )
        };
        let Some(url) = dest else {
            message(
                self.hwnd,
                "Enter a web address or search terms. Only HTTP and HTTPS addresses are supported.",
            );
            return;
        };
        self.hide_omnibox();
        self.store.record_typed(&input);
        self.begin_trial(&url, start);
        self.dismiss_edit();
        self.navigate(url.as_str());
    }
    fn apply_finish(&self, style: Backdrop) {
        self.preferred.set(style);
        let actual = if self.layered {
            desktop::configure(self.hwnd, self.backdrop.get(), style)
        } else {
            Backdrop::Solid
        };
        self.backdrop.set(actual);
        self.render();
        self.repaint_frame();
    }
    fn menu(&self, site: bool) {
        // SAFETY: menu strings are copied by AppendMenuW. TrackPopupMenu is
        // called from a posted command, outside the WebView2 event stack.
        unsafe {
            let intent = {
                let d = self.tabs.borrow();
                let t = d.current();
                (d.active, t.id, t.url.clone())
            };
            let m = CreatePopupMenu();
            if m.is_null() {
                return;
            }
            let add = |id: usize, label: &str| {
                AppendMenuW(m, MF_STRING, id + 1, wide(label).as_ptr());
            };
            let area = self.layout.get().buttons[if site { SHIELD } else { MENU }];
            if site {
                if let Some(u) = self
                    .browser()
                    .and_then(|w| w.site())
                    .filter(|u| u.as_str() != HOME && u.as_str() != PANEL)
                {
                    if self.shield.configured() {
                        let text = if self.shield.enabled(&u) {
                            "Pause blocking for this site"
                        } else {
                            "Resume blocking for this site"
                        };
                        add(SHIELD_TOGGLE, text);
                    } else {
                        add(PRIVACY, "Blocking is off · Privacy settings…");
                    }
                    add(PERMISSIONS, "Site permissions…");
                    AppendMenuW(m, MF_SEPARATOR, 0, null());
                    let status = if u.scheme() == "https" {
                        "HTTPS"
                    } else {
                        "HTTP · Unencrypted"
                    };
                    AppendMenuW(
                        m,
                        MF_DISABLED,
                        0,
                        wide(&format!(
                            "{}   {}",
                            u.host_str().unwrap_or_default(),
                            status
                        ))
                        .as_ptr(),
                    );
                } else {
                    AppendMenuW(
                        m,
                        MF_DISABLED,
                        0,
                        w!("Local page · no third-party requests"),
                    );
                }
            } else {
                add(NEW, "New tab\tCtrl+T");
                add(REOPEN, "Reopen closed tab\tCtrl+Shift+T");
                add(CLOSE_TAB, "Close tab\tCtrl+W");
                AppendMenuW(m, MF_SEPARATOR, 0, null());
                add(GO_HOME, "Home\tAlt+Home");
                add(FOCUS, "Open address\tCtrl+L");
                let saved = self
                    .store
                    .data
                    .borrow()
                    .bookmarks
                    .iter()
                    .any(|e| e.url == *self.url.borrow());
                if self.url.borrow().as_str() != HOME && self.url.borrow().as_str() != PANEL {
                    add(
                        BOOKMARK,
                        if saved {
                            "Remove bookmark\tCtrl+D"
                        } else {
                            "Bookmark this page\tCtrl+D"
                        },
                    );
                    if self.tabs.borrow().current().can_save() {
                        add(SAVE_HOME, "Save to Home and close\tCtrl+Shift+S");
                    }
                    add(WEBAPP, "Turn Webpage into App…");
                    add(TRANSLATE, "Translate to English");
                }
                add(NEW_WINDOW, "New window\tCtrl+N");
                add(BOOKMARKS, "Bookmarks\tCtrl+Shift+O");
                add(HISTORY, "History\tCtrl+H");
                add(SETTINGS, "Settings\tCtrl+,");
                add(DOWNLOADS, "Downloads\tCtrl+J");
                add(
                    UPDATES,
                    if self.updates.ready().is_some() {
                        "Update ready…"
                    } else {
                        "Updates…"
                    },
                );
                AppendMenuW(m, MF_SEPARATOR, 0, null());
                for (id, style, name) in FINISHES {
                    let check = if self.backdrop.get() == style {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                    AppendMenuW(m, MF_STRING | check, id + 1, wide(name).as_ptr());
                }
                AppendMenuW(m, MF_SEPARATOR, 0, null());
                add(ZOOM_IN, "Zoom in");
                add(ZOOM_OUT, "Zoom out");
                add(RESET, "Actual size");
                add(FULL, "Full screen\tF11");
                AppendMenuW(m, MF_SEPARATOR, 0, null());
                add(CLOSE, "Close\tAlt+F4");
            }
            let mut p = POINT {
                x: area.x + area.w,
                y: area.y + area.h,
            };
            ClientToScreen(self.hwnd, &mut p);
            let chosen = TrackPopupMenu(
                m,
                TPM_RIGHTALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(m);
            if chosen as usize == SAVE_HOME + 1 {
                if self.active_id() == intent.1 {
                    self.save_tab(intent.0, intent.1, &intent.2);
                }
            } else if chosen > 0 {
                command(self.hwnd, chosen as usize - 1);
            }
        }
    }
    fn fullscreen(&self) {
        // SAFETY: save physical screen coordinates before changing the style.
        unsafe {
            if let Some((r, was_max)) = self.saved.take() {
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, STYLE as isize | WS_VISIBLE as isize);
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_FRAMECHANGED,
                );
                if was_max {
                    ShowWindow(self.hwnd, SW_MAXIMIZE);
                }
            } else {
                let was_max = IsZoomed(self.hwnd) != 0;
                if was_max {
                    ShowWindow(self.hwnd, SW_RESTORE);
                }
                let mut r = RECT::default();
                GetWindowRect(self.hwnd, &mut r);
                let monitor = monitor_info(self.hwnd).rcMonitor;
                self.saved.set(Some((r, was_max)));
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    (WS_VISIBLE | WS_POPUP | WS_CLIPCHILDREN) as isize,
                );
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    monitor.left,
                    monitor.top,
                    monitor.right - monitor.left,
                    monitor.bottom - monitor.top,
                    SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
            self.resize();
            self.focus_content();
        }
    }
    fn open_native_window(&self, popup_window: bool) -> Option<Rc<Frame>> {
        if self.updates.is_trial() || self.updates.requested().is_some() || window_count() >= 12 {
            return None;
        }
        // All windows are peers of the same profile writer. Each owns its own
        // deck and WebView controllers, but the store and board are shared.
        unsafe {
            let mut class = [0u16; 128];
            if GetClassNameW(self.hwnd, class.as_mut_ptr(), class.len() as i32) == 0 {
                return None;
            }
            let work = monitor_info(self.hwnd).rcWork;
            let mut src = RECT::default();
            GetWindowRect(self.hwnd, &mut src);
            let (sw, sh) = (work.right - work.left, work.bottom - work.top);
            let width = if popup_window {
                600
            } else {
                src.right - src.left
            }
            .min(sw * 94 / 100)
            .max(425);
            let height = if popup_window {
                680
            } else {
                src.bottom - src.top
            }
            .min(sh * 94 / 100)
            .max(320);
            let x = (src.left + 24).clamp(work.left, (work.right - width).max(work.left));
            let y = (src.top + 24).clamp(work.top, (work.bottom - height).max(work.top));
            let ex = (GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32) & WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex,
                class.as_ptr(),
                if popup_window {
                    w!("Sub Search - Site window")
                } else {
                    w!("Sub Search")
                },
                STYLE,
                x,
                y,
                width,
                height,
                if popup_window { self.hwnd } else { null_mut() },
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let Some(peer) =
                Frame::create_peer(hwnd, self.profile.clone(), Some(self), popup_window)
            else {
                DestroyWindow(hwnd);
                return None;
            };
            if peer.profile.is_some() && !popup_window {
                crate::taskbar::attach(hwnd);
            }
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            peer.resize();
            SetTimer(hwnd, SLEEP_TIMER, 15000, None);
            ShowWindow(hwnd, if ex == 0 { SW_SHOW } else { SW_SHOWNOACTIVATE });
            UpdateWindow(hwnd);
            Some(peer)
        }
    }
    fn dispatch(&self, id: usize) {
        let web = self.browser();
        match id {
            MIN | MAX | CLOSE => {
                // SAFETY: each command is executed by this frame's thread.
                unsafe {
                    match id {
                        CLOSE => {
                            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                        }
                        MAX => {
                            ShowWindow(
                                self.hwnd,
                                if IsZoomed(self.hwnd) != 0 {
                                    SW_RESTORE
                                } else {
                                    SW_MAXIMIZE
                                },
                            );
                        }
                        _ => {
                            ShowWindow(self.hwnd, SW_MINIMIZE);
                        }
                    }
                }
            }
            CLEAR | FROSTED | SOLID => {
                if let Some((_, style, _)) = FINISHES.iter().find(|(action, _, _)| *action == id) {
                    let mode = match id {
                        CLEAR => "clear",
                        FROSTED => "frosted",
                        _ => "solid",
                    };
                    if let Err(e) = self
                        .store
                        .action(&json!({"action":"set","key":"mode","value":mode}))
                    {
                        message(self.hwnd, &e);
                        return;
                    }
                    self.apply_finish(*style);
                    self.send_state(None, None);
                    if self.backdrop.get() != *style {
                        message(
                            self.hwnd,
                            "Windows could not apply this effect. Check Transparency effects in Personalisation and the contrast theme setting.",
                        );
                    }
                }
            }
            FOCUS => self.address(),

            MENU | SHIELD => self.menu(id == SHIELD),
            NEW_WINDOW => {
                self.open_native_window(false);
            }
            FULL | EXIT_FULL => {
                if id == FULL || self.saved.get().is_some() {
                    self.fullscreen()
                }
            }
            NEW | CLOSE_TAB | REOPEN | PREVIOUS_TAB | NEXT_TAB | SELECT_TAB..=LAST_TAB => {
                self.tab_command(id)
            }
            AI_MODE => self.navigate("https://www.google.com/ai"),
            GO_HOME => {
                self.cancel_request(self.active_id());
                if web.is_some() || self.tabs.borrow().current().section.is_some() {
                    self.navigate(HOME)
                } else {
                    self.dismiss_edit();
                    self.focus_content()
                }
            }
            BACK | STOP | REFRESH if web.is_none() && self.engine.waiting(self.active_id()) => {
                self.cancel_request(self.active_id());
            }
            PRIVACY => self.open_settings("privacy"),
            PREFERENCES => self.open_settings("general"),
            VAULT_READY => self.send_state(None, None),
            UPDATES => self.open_settings("updates"),
            UPDATE_CHANGED => {
                self.update(|s| s.update_ready = self.updates.ready().is_some());
                self.send_state(None, None);
            }
            SETTINGS | BOOKMARKS | HISTORY | PERMISSIONS => self.open_settings(match id {
                BOOKMARKS => "bookmarks",
                HISTORY => "history",
                PERMISSIONS => "permissions",
                _ => "general",
            }),
            WEBAPP => {
                let context = {
                    let tabs = self.tabs.borrow();
                    let tab = tabs.current();
                    (tab.section.is_none() && tab.url != HOME && web_url(&tab.url).is_some())
                        .then(|| json!({"url": tab.url, "title": tab.title}))
                };
                if let Some(context) = context {
                    self.panel_context.replace(context);
                    self.open_settings("webapps");
                }
            }
            TRANSLATE => {
                if let Some(w) = web
                    && self.normal_page()
                {
                    w.translate(true)
                }
            }
            BOOKMARK => self.bookmark(),
            BRIDGE => self.process_queue(),
            ICON_READY => self.icons_ready(),
            WARM => self.warm(),
            ENGINE_READY => self.drive_engine(),
            DOWNLOADS if self.tabs.borrow().current().overlay => {
                self.new_tab(HOME, None);
                self.wait_for_page(HOME, true);
            }
            REFRESH | STOP if self.tabs.borrow().current().overlay => {}
            DOWNLOADS if web.is_none() => {
                // The browser dialog needs a live controller, even from Home.
                if self.tabs.borrow().current().section.is_some() {
                    self.open_settings("downloads")
                } else {
                    self.wait_for_page(HOME, true);
                }
            }
            SYNC => self.page_event(self.active_id(), SYNC),
            _ => {
                if let Some(w) = web {
                    // SAFETY: COM calls run on the UI thread, with no shared borrow held.
                    let result = unsafe {
                        match id {
                            BACK | NEXT => self.step_history(&w, id == BACK),
                            REFRESH if self.state.get().loading => w.view.Stop(),
                            REFRESH => w.view.Reload(),
                            STOP => w.view.Stop(),
                            DOWNLOADS => {
                                self.show_site(&w, true);
                                let result = w.downloads();
                                if result.is_err() {
                                    command(self.hwnd, SYNC);
                                }
                                result
                            }
                            SHIELD_TOGGLE => {
                                if !self.normal_page() {
                                    return;
                                }
                                if let Some(u) = w.site()
                                    && let Err(e) = self.shield.toggle(&u)
                                {
                                    message(self.hwnd, &e);
                                    return;
                                }
                                command(self.hwnd, SYNC);
                                w.view.Reload()
                            }
                            ZOOM_IN | ZOOM_OUT | RESET => {
                                let mut f = 1.;
                                let _ = w.controller.ZoomFactor(&mut f);
                                let zoom = match id {
                                    ZOOM_IN => f + 0.1,
                                    ZOOM_OUT => f - 0.1,
                                    _ => 1.0,
                                };
                                w.controller.SetZoomFactor(zoom.clamp(0.25, 5.))
                            }
                            _ => Ok(()),
                        }
                    };
                    if result.is_err() {
                        message(
                            self.hwnd,
                            "The browser could not complete this action. Check that WebView2 is up to date.",
                        );
                    }
                }
            }
        }
    }
}
// Only our buttons own the caption. WS_CAPTION also asks DWM to draw a
// second minimise/maximise/close group over the extended glass.
const STYLE: u32 =
    WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN;
fn monitor_info(hwnd: HWND) -> MONITORINFO {
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: sized local buffer and nearest available monitor.
    unsafe {
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    mi
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if let Some(f) = window_frame(unsafe { GetAncestor(hwnd, GA_ROOT) }) {
        match msg {
            WM_MOUSEMOVE if f.state.get().hovered != Some(id) => {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: the button and request are valid for this call.
                unsafe {
                    TrackMouseEvent(&mut t);
                }
                f.update(|s| s.hovered = Some(id));
            }
            WM_MOUSELEAVE => f.update(|s| {
                if s.hovered == Some(id) {
                    s.hovered = None
                }
            }),
            WM_LBUTTONDOWN => f.update(|s| s.pressed = Some(id)),
            WM_CAPTURECHANGED | WM_LBUTTONUP => f.update(|s| s.pressed = None),
            WM_SETFOCUS => f.update(|s| s.focused = Some(id)),
            WM_KILLFOCUS => f.update(|s| s.focused = None),
            _ => {}
        }
    }
    // SAFETY: forward the original arguments in this subclass callback.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

fn hit_test(f: &Frame, lp: LPARAM) -> u32 {
    let mut p = POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    };
    let mut r = RECT::default();
    // SAFETY: the frame is live during WM_NCHITTEST.
    unsafe {
        ScreenToClient(f.hwnd, &mut p);
        GetClientRect(f.hwnd, &mut r);
    }
    let l = f.layout.get();
    if f.saved.get().is_some() {
        return HTCLIENT;
    }
    if !f.state.get().maximised {
        let edge = (6. * l.scale).round() as i32;
        match (
            p.x < edge,
            p.x >= r.right - edge,
            p.y < edge,
            p.y >= r.bottom - edge,
        ) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, true, _, _) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }
    if p.y < l.address.y && p.x < l.buttons[MIN].x && f.strip().hit(p.x, p.y).is_none() {
        HTCAPTION
    } else {
        HTCLIENT
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: Win32 supplies the documented pointer types for each message.
    // No lParam pointer escapes its message or survives a callback.
    unsafe {
        if msg == WM_NCCALCSIZE {
            // Reusing a rectangle from the previous client would copy controls
            // across the glass while resizing from the top or the left.
            return if wp != 0 { WVR_REDRAW as isize } else { 0 };
        }
        if msg == WM_WINDOWPOSCHANGING {
            let pos = &mut *(lp as *mut WINDOWPOS);
            let mut bounds = RECT::default();
            if pos.flags & SWP_NOSIZE == 0
                && GetWindowRect(hwnd, &mut bounds) != 0
                && (pos.cx != bounds.right - bounds.left || pos.cy != bounds.bottom - bounds.top)
            {
                pos.flags |= SWP_NOCOPYBITS;
            }
        }
        if msg == WM_NCACTIVATE {
            return DefWindowProcW(hwnd, msg, wp, -1);
        }
        if msg == WM_GETMINMAXINFO {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let info = &mut *(lp as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: 480 * dpi / 96,
                y: 320 * dpi / 96,
            };
            let monitor = monitor_info(hwnd);
            let work = monitor.rcWork;
            info.ptMaxPosition = POINT {
                x: work.left - monitor.rcMonitor.left,
                y: work.top - monitor.rcMonitor.top,
            };
            info.ptMaxSize = POINT {
                x: work.right - work.left,
                y: work.bottom - work.top,
            };
            return 0;
        }
        if let Some(f) = window_frame(hwnd) {
            if matches!(
                msg,
                WM_MOUSEMOVE
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONDBLCLK
                    | WM_LBUTTONUP
            ) && f.mouse_native_settings(msg, lp as i16 as i32, (lp >> 16) as i16 as i32)
            {
                return 0;
            }
            if matches!(
                msg,
                WM_MOUSEMOVE
                    | WM_MOUSELEAVE
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONDBLCLK
                    | WM_LBUTTONUP
                    | WM_MBUTTONUP
                    | WM_RBUTTONUP
                    | WM_CAPTURECHANGED
            ) && f.mouse_home(msg, Point::new(lp as i16 as f32, (lp >> 16) as i16 as f32))
            {
                return 0;
            }
            match msg {
                WM_ACTIVATE if wp & 0xffff != WA_INACTIVE as usize => {
                    let _ = f.sync_appearance();
                    f.refresh_active();
                    f.redraw_body();
                }
                WM_TIMER if wp == MEASURE_TIMER => {
                    f.poll_trial();
                    return 0;
                }
                WM_TIMER if wp == ICON_TIMER => {
                    f.flush_icons();
                    return 0;
                }
                WM_TIMER if wp == SPARE_TIMER => {
                    f.expire_spare();
                    return 0;
                }
                WM_TIMER if matches!(wp, VIEW_TIMER | NOTICE_TIMER | TWEEN_TIMER) => {
                    f.home_timer(wp);
                    return 0;
                }
                WM_MOUSEWHEEL if f.native_settings_open() => {
                    let delta = (wp >> 16) as i16 as i32 / 120 * 44;
                    f.scroll_native_settings(delta);
                    return 0;
                }
                WM_MOUSEWHEEL if f.on_home() => {
                    let mut pos = POINT {
                        x: lp as i16 as i32,
                        y: (lp >> 16) as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut pos);
                    if f.saved.get().is_some() || pos.y >= f.layout.get().height {
                        f.home_zoom(
                            Point::new(pos.x as f32, pos.y as f32),
                            1.12f32.powf((wp >> 16) as i16 as f32 / 120.),
                        );
                    }
                    return 0;
                }
                WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED | WM_SETTINGCHANGE => {
                    f.apply_finish(f.preferred.get());
                }
                WM_ERASEBKGND => return 1,
                WM_PAINT => {
                    f.paint();
                    return 0;
                }
                WM_NCHITTEST => return hit_test(&f, lp) as isize,
                WM_DPICHANGED => {
                    let r = *(lp as *const RECT);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                    f.resize();
                    return 0;
                }
                WM_SIZE => {
                    let mini = wp == SIZE_MINIMIZED as usize;
                    if f.minimised.replace(mini) != mini
                        && let Some(web) = f.browser()
                    {
                        let _ = web.controller.SetIsVisible(
                            wp != SIZE_MINIMIZED as usize && IsWindowVisible(f.site) != 0,
                        );
                    }
                    if wp != SIZE_MINIMIZED as usize {
                        f.resize();
                    }
                    return 0;
                }
                WM_EXITSIZEMOVE => f.repaint_frame(),
                WM_MOVE => {
                    f.hide_omnibox();
                    if let Some(w) = f.browser() {
                        let _ = w.controller.NotifyParentWindowPositionChanged();
                    }
                }
                WM_TIMER if wp == SLEEP_TIMER => {
                    f.sleep_tabs();
                    return 0;
                }
                WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONUP | WM_MBUTTONUP | WM_CAPTURECHANGED => {
                    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                    match msg {
                        WM_MOUSEMOVE => {
                            let b = f.button_at(x, y);
                            if f.state.get().hovered != b {
                                let mut t = TRACKMOUSEEVENT {
                                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                    dwFlags: TME_LEAVE,
                                    hwndTrack: hwnd,
                                    dwHoverTime: 0,
                                };
                                TrackMouseEvent(&mut t);
                                f.update(|s| s.hovered = b);
                            }
                            if b.is_some() {
                                return 0;
                            }
                        }
                        WM_MOUSELEAVE => {
                            if f.state.get().hovered.is_some() {
                                f.update(|s| s.hovered = None);
                            }
                        }
                        WM_CAPTURECHANGED => {
                            if f.state.get().pressed.is_some() {
                                f.update(|s| s.pressed = None);
                            }
                        }
                        WM_LBUTTONUP => {
                            if let Some(pressed) = f.state.get().pressed {
                                ReleaseCapture();
                                f.update(|s| s.pressed = None);
                                if f.button_at(x, y) == Some(pressed) {
                                    command(hwnd, pressed);
                                }
                                return 0;
                            }
                        }
                        _ => {}
                    }
                    f.caption_mouse(msg, lp);
                    return 0;
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                    if let Some(b) = f.button_at(x, y) {
                        f.update(|s| s.pressed = Some(b));
                        SetCapture(hwnd);
                        return 0;
                    }
                    if f.caption_mouse(WM_LBUTTONDOWN, lp) {
                        return 0;
                    }
                    let a = f.layout.get().address;
                    if x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h {
                        f.address();
                    } else {
                        f.focus_content();
                    }
                    return 0;
                }
                WM_DRAWITEM if (FIRST..FIRST + LABELS.len()).contains(&wp) => {
                    let item = &*(lp as *const DRAWITEMSTRUCT);
                    f.blit(item.hDC, f.layout.get().buttons[wp - FIRST]);
                    return 1;
                }
                WM_CTLCOLOREDIT if lp as HWND == f.edit => {
                    SetTextColor(wp as HDC, 0xffffff);
                    if f.editor.get() != Editor::Address {
                        SetBkColor(wp as HDC, 0x221810);
                        return f.home_brush as isize;
                    }
                    SetBkColor(wp as HDC, 0x2a1a0c);
                    return f.brush as isize;
                }
                WM_COMMAND => {
                    let id = wp & 0xffff;
                    let notice = (wp >> 16) as u32;
                    if id == EDIT && notice == EN_SETFOCUS {
                        if !matches!(f.editor.get(), Editor::Rename(_))
                            && f.profile.is_some()
                            && (f.browser().is_none() || f.tabs.borrow().current().overlay)
                        {
                            command(hwnd, WARM);
                        }
                        f.update(|s| {
                            s.focused = (f.editor.get() == Editor::Address).then_some(ADDRESS)
                        });
                    }
                    if id == EDIT && notice == EN_CHANGE {
                        f.refresh_omnibox();
                    }
                    if id == EDIT && notice == EN_KILLFOCUS {
                        f.hide_omnibox();
                        f.update(|s| s.focused = None);
                        f.dismiss_edit();
                    }
                    if (FIRST..FIRST + LABELS.len()).contains(&id) && notice == BN_CLICKED {
                        command(hwnd, id - FIRST);
                    }
                    return 0;
                }
                ACTION => {
                    if lp != 0 {
                        f.page_event(lp as usize, wp)
                    } else {
                        f.dispatch(wp)
                    }
                    return 0;
                }
                WM_CLOSE => {
                    KillTimer(hwnd, SLEEP_TIMER);
                    if KillTimer(hwnd, VIEW_TIMER) != 0 {
                        f.save_camera();
                    }
                    if let Some(profile) = f
                        .profile
                        .as_deref()
                        .filter(|_| !f.popup_window && !f.updates.is_trial())
                    {
                        if f.store.data.borrow().settings.record_history {
                            let session = f.tabs.borrow().snapshot();
                            if regular_window_count() == 1 {
                                let session =
                                    session.restore_with_prior(CLOSED_SESSIONS.with(|v| v.take()));
                                if crate::store::write_data(&profile.join("tabs.json"), &session)
                                    .is_err()
                                {
                                    message(
                                        hwnd,
                                        "Could not save open tabs. The last saved session was left unchanged.",
                                    );
                                }
                            } else if session.has_web_pages() {
                                CLOSED_SESSIONS.with(|v| {
                                    let mut all = v.borrow_mut();
                                    if all.len() >= 12 {
                                        all.remove(0);
                                    }
                                    all.push(session);
                                });
                            }
                        } else if regular_window_count() == 1
                            && forget_tab_session(profile).is_err()
                        {
                            message(hwnd, "Could not remove the saved tab session.");
                        }
                    }
                    f.flush_icons();
                    f.close_web();
                    DestroyWindow(hwnd);
                    return 0;
                }
                WM_DESTROY => {
                    if f.popup_window {
                        f.close_web();
                    }
                    if f.profile.is_some() {
                        crate::taskbar::detach(hwnd);
                    }
                    let removed = FRAME.with(|v| {
                        let mut all = v.borrow_mut();
                        all.iter()
                            .position(|entry| entry.hwnd == hwnd)
                            .map(|i| all.remove(i))
                    });
                    drop(removed);
                    if window_count() == 0 {
                        PostQuitMessage(0);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

impl Frame {
    fn handle_key(&self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
            return false;
        }
        let key = msg.wParam as u16;
        let edit = msg.hwnd == self.edit;
        let button = self.buttons.iter().position(|&b| b == msg.hwnd);
        if !edit && button.is_none() && msg.hwnd != self.hwnd {
            return false;
        }
        if msg.hwnd == self.hwnd && self.home_key(key) {
            return true;
        }
        if let Some(id) = shortcut(key.into()) {
            key_command(self.hwnd, self.active_id(), id);
            return true;
        }
        // SAFETY: operating on the focused native control on this UI thread.
        unsafe {
            match key {
                VK_DOWN if edit && self.omnibox_move_selection(true) => {}
                VK_UP if edit && self.omnibox_move_selection(false) => {}
                VK_RETURN if edit => self.submit(),
                VK_A if edit && GetKeyState(VK_CONTROL.into()) < 0 => {
                    SendMessageW(self.edit, EM_SETSEL, 0, -1);
                }
                VK_RETURN if button.is_some() => command(self.hwnd, button.unwrap_or_default()),
                VK_ESCAPE if edit && self.omnibox.borrow().visible => {
                    self.hide_omnibox();
                }
                VK_ESCAPE if edit => {
                    self.hide_omnibox();
                    self.dismiss_edit();
                    self.focus_content();
                }
                VK_ESCAPE if self.native_settings_open() => self.close_native_settings(),
                VK_ESCAPE if self.saved.get().is_some() => command(self.hwnd, EXIT_FULL),
                VK_ESCAPE => command(self.hwnd, STOP),
                VK_TAB => {
                    let backwards = GetKeyState(VK_SHIFT.into()) < 0;
                    let pos = if edit {
                        3
                    } else {
                        button.map_or(-1, |b| if b < 3 { b as i32 } else { b as i32 + 1 })
                    };
                    let target = pos + if backwards { -1 } else { 1 };
                    if target == 3 {
                        self.address();
                    } else if (0..=LABELS.len() as i32).contains(&target) {
                        SetFocus(
                            self.buttons[if target > 3 {
                                target as usize - 1
                            } else {
                                target as usize
                            }],
                        );
                    } else {
                        self.focus_content();
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

// One writer per Sub Search profile, even across multiple desktop sessions.
// Windows releases the exclusive file handle on normal exit or a crash.
fn writer_lock(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join("glass.lock"))
}
pub fn run() {
    run_window(true);
}
fn run_window(with_browser: bool) {
    // SAFETY: the window class, message loop and COM apartment are set up
    // and torn down in order on the main thread.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            message(null_mut(), "Could not initialise Windows COM.");
            return;
        }
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(GetModuleHandleW(null()), 101usize as _),
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("SubSearchBrowserFrame"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            message(null_mut(), "Could not register the Sub Search window.");
            CoUninitialize();
            return;
        }
        let profile = with_browser
            .then(|| std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from))
            .flatten()
            .filter(|p| p.is_absolute())
            .map(|p| p.join(crate::webapps::PROFILE_DIR));
        #[cfg(all(feature = "autofill-candidate", not(feature = "autofill-live")))]
        let profile = if with_browser {
            std::env::current_exe().ok().and_then(|exe| {
                exe.parent()
                    .map(|p| p.join("SubSearchAutofillDisposableProfile"))
            })
        } else {
            profile
        };
        if with_browser
            && profile
                .as_ref()
                .is_none_or(|p| std::fs::create_dir_all(p).is_err())
        {
            message(
                null_mut(),
                "Sub Search needs a writable local app data folder.",
            );
            CoUninitialize();
            return;
        }
        let _writer = match profile.as_deref().map(writer_lock).transpose() {
            Ok(lock) => lock,
            Err(error) => {
                let existing = FindWindowW(class.lpszClassName, null());
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32)
                    && !existing.is_null()
                    && IsWindowVisible(existing) != 0
                {
                    if IsIconic(existing) != 0 {
                        ShowWindowAsync(existing, SW_RESTORE);
                    }
                    let popup = GetLastActivePopup(existing);
                    SetForegroundWindow(if IsWindowVisible(popup) != 0 {
                        popup
                    } else {
                        existing
                    });
                } else {
                    message(
                        null_mut(),
                        "The Sub Search profile is in use or cannot be opened.",
                    );
                }
                CoUninitialize();
                return;
            }
        };
        let work = monitor_info(null_mut()).rcWork;
        let sw = work.right - work.left;
        let sh = work.bottom - work.top;
        let dpi = GetDpiForSystem().max(96) as i32;
        let width = (1495 * dpi / 96).min(sw * 94 / 100);
        let height = (895 * dpi / 96).min(sh * 90 / 100);
        let candidate = std::env::args_os()
            .nth(1)
            .is_some_and(|s| s == "--candidate");
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            if candidate {
                w!("Sub Search Candidate")
            } else {
                w!("Sub Search")
            },
            STYLE,
            work.left + (sw - width) / 2,
            work.top + (sh - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            message(null_mut(), "Could not create the Sub Search window.");
            CoUninitialize();
            return;
        }
        let mut requested = None;
        if let Some(f) = Frame::create(hwnd, profile) {
            if with_browser {
                crate::taskbar::attach(hwnd);
            }
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            f.resize();
            let trial = !cfg!(all(
                feature = "autofill-candidate",
                not(feature = "autofill-live")
            )) && with_browser
                && f.updates.is_trial();
            if !trial {
                ShowWindow(hwnd, SW_SHOW);
                UpdateWindow(hwnd);
            }
            if with_browser {
                #[cfg(not(all(feature = "autofill-candidate", not(feature = "autofill-live"))))]
                let window = hwnd as usize;
                #[cfg(not(all(feature = "autofill-candidate", not(feature = "autofill-live"))))]
                f.updates
                    .start(move || command(window as HWND, UPDATE_CHANGED));
                SetTimer(hwnd, SLEEP_TIMER, 15000, None);
                // Only a requested trial eagerly starts the engine. The ordinary
                // launch check runs independently of WebView2.
                if trial {
                    f.try_updated_engine()
                } else if std::env::args_os()
                    .nth(1)
                    .is_some_and(|s| s == "--load-home")
                {
                    f.navigate(HOME);
                } else {
                    f.resume_saved_tab();
                }
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                let owner = window_frame(GetAncestor(msg.hwnd, GA_ROOT));
                if !owner.is_some_and(|f| f.handle_key(&msg)) {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            f.close_web();
            requested = (!cfg!(all(
                feature = "autofill-candidate",
                not(feature = "autofill-live")
            )))
            .then(|| f.updates.requested())
            .flatten();
            FRAME.with(|v| v.take());
        } else {
            DestroyWindow(hwnd);
            message(null_mut(), "Could not create the toolbar.");
        }
        CoUninitialize();
        drop(_writer);
        if let Some(build) = requested
            && let Err(error) = crate::updates::restart(build)
        {
            message(null_mut(), error);
        }
    }
}

#[test]
#[ignore = "Interactive smoke test. Close the window to finish."]
fn standalone_native_frame() {
    run_window(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_has_one_writer() {
        let dir = std::env::temp_dir().join(format!("glass-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = writer_lock(&dir).unwrap();
        assert!(writer_lock(&dir).is_err());
        drop(first);
        drop(writer_lock(&dir).unwrap());
        std::fs::remove_file(dir.join("glass.lock")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn native_resize_and_input() {
        // The test uses a dedicated empty frame. Never attach to a user profile.
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(null()),
                lpfnWndProc: Some(window_proc),
                lpszClassName: w!("SubSearchResizeTest"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let hwnd = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("Sub Search test"),
                STYLE,
                10,
                10,
                980,
                550,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            assert!(!hwnd.is_null());
            let f = Frame::create(hwnd, None).unwrap();
            f.resize();
            ShowWindow(hwnd, SW_SHOW);
            f.address();
            SetWindowTextW(f.edit, w!("example.org"));
            SendMessageW(f.edit, EM_SETSEL, 3, 7);
            let mut alpha = 0;
            let mut flags = 0;
            let protected = GetLayeredWindowAttributes(f.edit, null_mut(), &mut alpha, &mut flags)
                != 0
                && flags & LWA_ALPHA != 0
                && alpha == 255;
            let mut position = WINDOWPOS {
                hwnd,
                cx: 800,
                cy: 400,
                flags: SWP_NOZORDER | SWP_NOMOVE,
                ..Default::default()
            };
            SendMessageW(hwnd, WM_WINDOWPOSCHANGING, 0, (&raw mut position) as isize);
            let no_copy = position.flags & SWP_NOCOPYBITS != 0;
            position.cx = 980;
            position.cy = 550;
            position.flags = SWP_NOZORDER;
            SendMessageW(hwnd, WM_WINDOWPOSCHANGING, 0, (&raw mut position) as isize);
            let keeps_pixels = position.flags & SWP_NOCOPYBITS == 0;
            let caption = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION;
            let begin_resize = Instant::now();
            for n in 0..40 {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    500 + 18 * n,
                    340 + 7 * n,
                    SWP_NOMOVE | SWP_NOZORDER,
                );
                UpdateWindow(hwnd);
            }
            eprintln!(
                "40 sequential SetWindowPos and UpdateWindow calls took {:?}",
                begin_resize.elapsed()
            );
            let mut start = 0u32;
            let mut end = 0u32;
            SendMessageW(
                f.edit,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&raw mut start) as usize,
                (&raw mut end) as isize,
            );
            // An opaque site needs a separate child, but on Home it must
            // never obscure or clip the parent's background after a resize.
            let site = GetDlgItem(hwnd, SITE as i32);
            let mut bounds = RECT::default();
            GetWindowRect(site, &mut bounds);
            let host_ready =
                !site.is_null() && bounds.right - bounds.left > 500 && IsWindowVisible(site) == 0;
            let chars = GetWindowTextLengthW(f.edit);
            // A user who turns off glass must get opaque pixels throughout,
            // including the next resize, even with the address editor active.
            f.dispatch(SOLID);
            f.resize();
            let solid = f
                .pixels
                .borrow()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 255)
                && f.backdrop.get().background()[3] == 255;

            let focused = GetFocus() == f.edit;
            eprintln!(
                "opaque input layer {protected}, suppress old pixels {no_copy}, caption {caption:#x}, chars {chars}, selection {start}..{end}, focus {focused}"
            );
            f.dismiss_edit();
            let first = f.active_id();
            assert!(f.choose_image(r"C:\missing\test-example-05.png").is_err());
            assert!(f.store.data.borrow().settings.image.is_empty());
            f.dispatch(NEW);
            let second = f.active_id();
            assert_ne!(second, first);
            assert_eq!(GetFocus(), f.edit);
            f.dispatch(PREVIOUS_TAB);
            assert_eq!(first, f.active_id());
            let y = f.layout.get().address.y / 2;
            let strip = f.strip();
            let tab_x = |i| {
                (0..f.layout.get().width)
                    .find(|&x| strip.hit_for(x, y, |_| false) == Some(Hit::Tab(i)))
                    .expect("tab has a usable live drag target")
            };
            let point = |x: i32| ((y as isize) << 16) | x as isize;
            let from = tab_x(0);
            let to = tab_x(1);
            f.caption_mouse(WM_LBUTTONDOWN, point(from));
            f.caption_mouse(WM_MOUSEMOVE, point(to));
            f.caption_mouse(WM_LBUTTONUP, point(to));
            assert_eq!(f.tabs.borrow().active, 1);
            assert_eq!(f.active_id(), first);
            f.dispatch(CLOSE_TAB);
            assert_eq!(f.active_id(), second);
            f.dispatch(REOPEN);
            assert_eq!(f.tabs.borrow().items.len(), 2);
            let switch_start = Instant::now();
            for _ in 0..100 {
                f.dispatch(NEXT_TAB);
                UpdateWindow(hwnd);
            }
            eprintln!(
                "100 blank tab switches with UpdateWindow took {:?}",
                switch_start.elapsed()
            );
            assert!(f.env.borrow().is_none());
            assert!(f.tabs.borrow().items.iter().all(|t| t.web.is_none()));
            f.queue.borrow_mut().push_back((
                f.active_id(),
                Request::Panel(json!({"action":"set","key":"ads","value":false})),
            ));
            f.process_queue();
            assert!(f.store.data.borrow().settings.ads);
            f.test_home();
            DestroyWindow(hwnd);
            FRAME.with(|v| v.take());
            UnregisterClassW(class.lpszClassName, class.hInstance);
            assert!(
                protected,
                "editing text must be isolated from DWM alpha blending"
            );
            assert!(
                keeps_pixels,
                "moving the window must keep the last complete frame"
            );
            assert!(no_copy, "resizing must discard the former client pixels");
            assert_eq!(
                caption, 0,
                "two caption renderers can draw overlapping controls"
            );
            assert_eq!((chars, start, end, focused), (11, 3, 7, true));
            assert!(
                solid,
                "the solid setting must replace all translucent pixels"
            );
            assert!(
                host_ready,
                "site surface must be separate, positioned and hidden at home"
            );
        }
    }
}

#[cfg(test)]
mod native_session_smoke {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    #[cfg(feature = "autofill-candidate")]
    #[test]
    #[ignore = "Requires disposable Windows WebView2 and the authenticated dummy Vault"]
    fn paired_vault_autofills_the_active_exact_login() {
        fn wait(mut done: impl FnMut() -> bool, secs: u64) -> bool {
            let until = Instant::now() + Duration::from_secs(secs);
            let mut msg = MSG::default();
            while Instant::now() < until {
                unsafe {
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if msg.message != WM_QUIT {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
                if done() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            false
        }
        let dir = std::path::PathBuf::from(
            std::env::var_os("SUBVAULT_AUTOFILL_CANDIDATE_LINK").expect("disposable pair dir"),
        );
        let profile = dir.join("browser-profile");
        std::fs::create_dir_all(&profile).unwrap();
        let hinstance = unsafe { GetModuleHandleW(null()) };
        let class = w!("SubSearchAutofillFixtureWindow");
        let f = unsafe {
            assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
            assert_ne!(
                RegisterClassW(&WNDCLASSW {
                    hInstance: hinstance,
                    lpfnWndProc: Some(window_proc),
                    lpszClassName: class,
                    ..Default::default()
                }),
                0
            );
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                class,
                w!("Sub Search dummy autofill check"),
                STYLE,
                20,
                20,
                640,
                440,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            assert!(!hwnd.is_null());
            let f = Frame::create(hwnd, Some(profile)).unwrap();
            f.resize();
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            f
        };
        if std::env::var_os("SUBVAULT_AUTOFILL_EXPECT_LOCKED").is_some() {
            assert!(
                crate::autofill::query("https://login.subvault-test.invalid").is_none(),
                "locked Vault returned a login"
            );
            f.navigate("https://login.subvault-test.invalid/signin.html");
            assert!(wait(
                || f.browser().is_some_and(|b| b.title() == "Ready"),
                8
            ));
            assert!(
                !wait(|| f.browser().is_some_and(|b| b.title() != "Ready"), 2),
                "locked Vault filled a saved login"
            );
            eprintln!("PASS: real locked Vault leaves exact-origin login empty.");
            unsafe {
                SendMessageW(f.hwnd, WM_CLOSE, 0, 0);
                CoUninitialize();
            }
            return;
        }
        assert!(
            crate::autofill::query("https://login.subvault-test.invalid").is_some(),
            "authenticated dummy pipe returned no result before WebView"
        );
        f.navigate("https://login.subvault-test.invalid/signin.html");
        assert!(
            wait(
                || f.browser()
                    .is_some_and(|b| b.title() == "Filled without submit"),
                12
            ),
            "same-origin dummy login was not filled; actual title: {:?}",
            f.browser().map(|b| b.title())
        );
        eprintln!(
            "PASS: actual active WebView2 tab filled a dummy credential retrieved from the separately paired native process."
        );
        f.navigate("https://login.subvault-test.invalid/offsite.html");
        assert!(wait(
            || f.browser().is_some_and(|b| b.title() == "Ready"),
            8
        ));
        assert!(
            !wait(|| f.browser().is_some_and(|b| b.title() != "Ready"), 2),
            "off-site action filled or submitted"
        );
        eprintln!("PASS: exact host with an off-site form action stays empty.");
        f.navigate("https://other.subvault-test.invalid/signin.html");
        assert!(wait(
            || f.browser().is_some_and(|b| b.title() == "Ready"),
            8
        ));
        assert!(
            !wait(|| f.browser().is_some_and(|b| b.title() != "Ready"), 2),
            "other origin filled or submitted"
        );
        eprintln!("PASS: a different trusted local fixture origin stays empty.");
        unsafe {
            SendMessageW(f.hwnd, WM_CLOSE, 0, 0);
            CoUninitialize();
        }
    }

    /// Runs the actual Windows frame and WebView2 with a private test profile.
    /// The test site is local; no account, external website or user data is read.
    #[test]
    #[ignore = "Requires native Windows desktop and the Evergreen WebView2 runtime"]
    fn real_webview_popup_close_and_session_restart() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let page = format!("{origin}/start");
        let second = format!("{origin}/second");
        let work = format!("{origin}/work");
        thread::spawn(move || {
            for connection in listener.incoming() {
                let Ok(mut c) = connection else { continue };
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let mut req = [0u8; 8192];
                let Ok(n) = c.read(&mut req) else { continue };
                let request = String::from_utf8_lossy(&req[..n]);
                let body = if request.starts_with("GET /auth ") {
                    r#"<!doctype html><title>Testing opener</title><script>if(window.opener){window.opener.postMessage('native-popup-ok',location.origin);setTimeout(()=>window.close(),700)}</script>"#
                } else if request.starts_with("GET /second ") {
                    "<!doctype html><title>Second page</title>"
                } else {
                    "<!doctype html><title>First page</title>"
                };
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
        });
        fn wait(mut done: impl FnMut() -> bool, stage: &str) {
            let until = Instant::now() + Duration::from_secs(20);
            let mut msg = MSG::default();
            while Instant::now() < until {
                unsafe {
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if msg.message != WM_QUIT {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
                if done() {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("Native browser step timed out: {stage}");
        }
        let profile =
            std::env::temp_dir().join(format!("subsearch-native-smoke-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let hinstance = unsafe { GetModuleHandleW(null()) };
        let class = w!("SubSearchSessionSmoke");
        unsafe {
            assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
            assert_ne!(
                RegisterClassW(&WNDCLASSW {
                    hInstance: hinstance,
                    lpfnWndProc: Some(window_proc),
                    lpszClassName: class,
                    ..Default::default()
                }),
                0
            );
        }
        let open = || {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    class,
                    w!("Sub Search isolated smoke"),
                    STYLE,
                    40,
                    40,
                    980,
                    640,
                    null_mut(),
                    null_mut(),
                    hinstance,
                    null(),
                )
            };
            assert!(!hwnd.is_null());
            let f = Frame::create(hwnd, Some(profile.clone())).unwrap();
            f.resize();
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            f
        };
        let f = open();
        f.dispatch(NEW_WINDOW);
        assert_eq!(regular_window_count(), 2);
        let peer = FRAME.with(|frames| {
            frames
                .borrow()
                .iter()
                .find(|peer| peer.hwnd != f.hwnd)
                .unwrap()
                .clone()
        });
        assert!(Rc::ptr_eq(&f.store, &peer.store));
        assert!(!Rc::ptr_eq(&f, &peer));
        peer.navigate(&work);
        wait(
            || {
                peer.browser()
                    .is_some_and(|b| b.location().as_deref() == Ok(&work))
            },
            "peer opens a separate real page",
        );
        assert_eq!(f.tabs.borrow().items.len(), 1);
        unsafe {
            SendMessageW(peer.hwnd, WM_CLOSE, 0, 0);
        }
        assert_eq!(regular_window_count(), 1);
        assert_ne!(unsafe { IsWindow(f.hwnd) }, 0);
        f.navigate(&page);
        wait(
            || f.browser().is_some_and(|b| b.title() == "First page"),
            "navigate first real page",
        );
        f.navigate(&second);
        wait(|| f.browser().is_some_and(|b| b.title() == "Second page"), "navigate within the same tab");
        f.dispatch(BACK);
        wait(|| f.browser().is_some_and(|b| b.title() == "First page"), "native Back");
        f.dispatch(NEXT);
        wait(|| f.browser().is_some_and(|b| b.title() == "Second page"), "native Forward");
        f.dispatch(REFRESH);
        // Native Edit control: replacing selected text with empty input is
        // the editing path used when the address is selected and deleted.
        unsafe {
            SendMessageW(f.edit, EM_SETSEL, 0, -1);
            SendMessageW(f.edit, windows_sys::Win32::UI::Controls::EM_REPLACESEL, 1, w!("") as isize);
            assert_eq!(GetWindowTextLengthW(f.edit), 0, "address text can be deleted");
        }
        f.navigate(&page);
        wait(|| f.browser().is_some_and(|b| b.title() == "First page"), "leave navigation test at opener");
        f.new_tab(&second, None);
        wait(
            || f.browser().is_some_and(|b| b.title() == "Second page"),
            "navigate second real page",
        );
        f.select_tab(0);
        let b = f.browser().unwrap();
        let ack = Rc::new(Cell::new(false));
        let ack2 = ack.clone();
        let cb = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
            ack2.set(result.is_ok());
            Ok(())
        }));
        unsafe {
            b.view.CallDevToolsProtocolMethod(
                &HSTRING::from("Runtime.evaluate"),
                &HSTRING::from(r#"{"expression":"window.addEventListener('message', e => { if (e.origin === location.origin && e.data === 'native-popup-ok') document.title = 'Popup worked'; }); window.open('/auth', 'sign-in', 'width=480,height=360') !== null","userGesture":true}"#),&cb).unwrap();
        }
        wait(
            || {
                FRAME.with(|frames| {
                    frames.borrow().iter().any(|p| {
                        p.popup_window && p.hwnd != f.hwnd && unsafe { IsWindow(p.hwnd) } != 0
                    })
                })
            },
            "login site request creates a separate native window",
        );
        // Use the fixture's own script for opener/close proof. Seeing the /auth
        // request and receiving a message is stronger than a tab count alone.
        wait(
            || {
                ack.get()
                    && window_count() == 1
                    && f.tabs
                        .borrow()
                        .items
                        .iter()
                        .all(|t| t.popup_parent.is_none())
                    && f.browser().is_some_and(|b| b.title() == "Popup worked")
            },
            "site popup keeps opener and closes only its native window",
        );
        f.open_settings("passwords");
        wait(
            || {
                f.browser()
                    .is_some_and(|b| b.title() == "Passwords · Sub Search")
            },
            "native Settings renders the correct section",
        );
        let checked = Rc::new(Cell::new(false));
        let checked2 = checked.clone();
        let verify =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
                let ok = status.is_ok()
                    && serde_json::from_str::<Value>(&data)
                        .is_ok_and(|v| v["result"]["value"] == true);
                checked2.set(ok);
                Ok(())
            }));
        let settings = f.browser().unwrap();
        unsafe {
            settings.view.CallDevToolsProtocolMethod(
                &HSTRING::from("Runtime.evaluate"),
                &HSTRING::from(r#"{"expression":"Boolean(document.querySelector('#subvault-import [data-action=subvaultOpen]')?.getClientRects().length) && Boolean(document.querySelector('#password-import [data-action=vaultOpen]')?.getClientRects().length) && Boolean(document.querySelector('#password-import [data-action=vaultImport]')?.getClientRects().length) && Boolean(document.querySelector('#vaultRun')) && !document.querySelector('#setup, #localWizard, #keeperRun') && !document.querySelector('#passwords').textContent.toLowerCase().includes('keepass')","returnByValue":true}"#), &verify
            ).unwrap();
        }
        wait(
            || checked.get(),
            "native Passwords settings shows SubVault and Bitwarden handoffs without a browser importer",
        );
        let panel_index = f.tabs.borrow().active;
        f.close_tab(panel_index);
        f.select_tab(0);
        unsafe {
            SendMessageW(f.hwnd, WM_CLOSE, 0, 0);
        }
        FRAME.with(|v| v.take());
        drop(f);
        let reopened = open();
        reopened.resume_saved_tab();
        wait(
            || {
                reopened
                    .browser()
                    .is_some_and(|b| b.title() == "First page")
            },
            "reopen selected real page",
        );
        {
            let tabs = reopened.tabs.borrow();
            assert_eq!(tabs.active, 1);
            assert_eq!(tabs.items.len(), 3);
            assert_eq!(tabs.items[0].url, work);
            assert_eq!(tabs.items[2].url, second);
            assert!(tabs.items[0].web.is_none());
            assert!(tabs.items[2].web.is_none());
        }
        unsafe {
            SendMessageW(reopened.hwnd, WM_CLOSE, 0, 0);
        }
        FRAME.with(|v| v.take());
        drop(reopened);
        unsafe {
            CoUninitialize();
        }
    }
}
