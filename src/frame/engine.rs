//! One asynchronous startup at a time, with a single reusable blank controller.
//! The normal message loop remains free to handle typing, tab changes and close.
use super::*;
use crate::launch::{Launch, Request as Open, Work};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller;

#[derive(Default)]
pub(super) struct Engine {
    launch: RefCell<Launch>,
    spare: RefCell<Option<ICoreWebView2Controller>>,
    generation: Cell<u64>,
    failed: Cell<bool>,
    popups: RefCell<std::collections::HashMap<usize, web::PopupRequest>>,
}
impl Engine {
    pub(super) fn waiting(&self, id: usize) -> bool {
        self.launch.borrow().contains(id)
    }
}
impl Frame {
    pub(super) fn try_updated_engine(&self) {
        self.engine.launch.borrow_mut().preheat();
        self.drive_engine();
    }
    pub(super) fn warm(&self) {
        if self.profile.is_none()
            || (self.browser().is_some() && !self.tabs.borrow().current().overlay)
            || self.engine.spare.borrow().is_some()
            || unsafe { GetFocus() } != self.edit
            || std::env::var_os("GLASS_NO_PREWARM").is_some()
        {
            return;
        }
        self.engine.launch.borrow_mut().preheat();
        self.drive_engine();
    }
    pub(super) fn expire_spare(&self) {
        unsafe {
            KillTimer(self.hwnd, SPARE_TIMER);
        }
        if let Some(c) = self.engine.spare.take() {
            unsafe {
                let _ = c.Close();
            }
        }
    }
    pub(super) fn reset_engine(&self) {
        let e = &self.engine;
        e.generation.set(e.generation.get().wrapping_add(1));
        e.launch.take();
        let pending = e.popups.take();
        drop(pending);
        e.failed.set(false);
        self.expire_spare();
    }
    pub(super) fn cancel_request(&self, id: usize) {
        let popup = self.engine.popups.borrow_mut().remove(&id);
        drop(popup);
        if !self.engine.waiting(id) {
            return;
        }
        self.engine.launch.borrow_mut().cancel(id);
        if let Some(tab) = self.tabs.borrow_mut().by_id_mut(id) {
            tab.restore_home();
        }
        if self.active_id() == id {
            self.refresh_active();
        }
    }
    pub(super) fn wait_for_page(&self, url: &str, downloads: bool) {
        let id = self.active_id();
        self.engine.launch.borrow_mut().enqueue(id, url, downloads);
        self.tabs.borrow_mut().current_mut().loading = true;
        // If preparation already finished, bind this controller immediately.
        // Otherwise show the loading state during asynchronous creation.
        if self.engine.spare.borrow().is_none() {
            self.refresh_active();
        }
        self.drive_engine();
    }
    pub(super) fn open_popup(&self, popup: web::PopupRequest) {
        if popup.separate {
            if let Some(peer) = self.open_native_window(true) {
                peer.add_popup(popup);
            }
        } else {
            self.add_popup(popup);
        }
    }
    fn add_popup(&self, popup: web::PopupRequest) {
        if self
            .tabs
            .borrow()
            .items
            .iter()
            .filter(|t| t.popup_parent.is_some())
            .count()
            >= 8
        {
            return;
        }
        let old = self.browser();
        let url = popup.url.clone();
        let id = {
            let mut tabs = self.tabs.borrow_mut();
            let opener = tabs.current().id;
            tabs.add(&url, None);
            tabs.current_mut().popup_parent = Some(opener);
            if self.popup_window {
                tabs.close(0);
            }
            tabs.current().id
        };
        self.engine.popups.borrow_mut().insert(id, popup);
        self.engine.launch.borrow_mut().enqueue(id, &url, false);
        self.switch(old);
        self.drive_engine();
    }
    fn engine_error(&self, ids: Vec<usize>) {
        for id in &ids {
            let popup = self.engine.popups.borrow_mut().remove(id);
            drop(popup);
        }
        if ids.is_empty() {
            return;
        } // speculative failure, retry on explicit use
        {
            let mut tabs = self.tabs.borrow_mut();
            for id in &ids {
                if let Some(tab) = tabs.by_id_mut(*id) {
                    tab.restore_home();
                }
            }
        }
        self.refresh_active();
        self.redraw_body();
        message(
            self.hwnd,
            "Could not start the browser engine. Check the Microsoft Edge WebView2 Evergreen Runtime and your local app data folder.",
        );
    }
    fn startup_complete(&self, ok: bool) {
        self.engine.failed.set(!ok);
        self.engine.launch.borrow_mut().complete();
        command(self.hwnd, ENGINE_READY);
    }
    pub(super) fn drive_engine(&self) {
        let engine = &self.engine;
        if self.updates.is_trial() {
            if engine.failed.get() {
                command(self.hwnd, CLOSE);
                return;
            }
            if engine.spare.borrow().is_some() {
                if !self.updates.acknowledge() {
                    command(self.hwnd, CLOSE);
                    return;
                }
                unsafe {
                    ShowWindow(self.hwnd, SW_SHOW);
                    UpdateWindow(self.hwnd);
                }
                self.resume_saved_tab();
            }
        }
        if engine.failed.take() {
            let failed = engine.launch.borrow_mut().fail();
            self.engine_error(failed);
            return;
        }
        let Some(root) = self.profile.as_ref() else {
            return;
        };
        let env = self.env.borrow().clone();
        let ready = engine.spare.borrow().is_some();
        let work = engine.launch.borrow_mut().work(env.is_some(), ready);
        let generation = engine.generation.get();
        let hwnd = self.hwnd;
        let live = move || {
            window_frame(hwnd).filter(|f| {
                f.engine.generation.get() == generation && unsafe { IsWindow(hwnd) != 0 }
            })
        };
        match work {
            Work::Wait => {}
            Work::Environment => {
                let path = root.join("WebView2");
                if std::fs::create_dir_all(&path).is_err()
                    || web::environment(&path, move |result| {
                        if let Some(frame) = live() {
                            let ok = result.is_some();
                            frame.env.replace(result);
                            frame.startup_complete(ok);
                        }
                    })
                    .is_err()
                {
                    self.startup_complete(false);
                }
            }
            Work::Controller => {
                let env = env.expect("controller creation requires environment");
                if web::controller(&env, ComWindow(self.site), move |result| {
                    if let Some(frame) = live() {
                        let ok = result.is_some();
                        frame.engine.spare.replace(result);
                        if ok {
                            unsafe {
                                SetTimer(frame.hwnd, SPARE_TIMER, 30_000, None);
                            }
                        }
                        frame.startup_complete(ok);
                    } else if let Some(c) = result {
                        unsafe {
                            let _ = c.Close();
                        }
                    }
                })
                .is_err()
                {
                    self.startup_complete(false);
                }
            }
            Work::Go(r) => {
                unsafe {
                    KillTimer(hwnd, SPARE_TIMER);
                }
                let controller = engine.spare.take().expect("missing ready controller");
                self.bind_controller(controller, &env.expect("missing WebView2 environment"), r);
                // Allow other pending tabs to start even if this one was closed.
                command(hwnd, ENGINE_READY);
            }
        }
    }
    fn bind_controller(
        &self,
        controller: ICoreWebView2Controller,
        env: &ICoreWebView2Environment,
        request: Open,
    ) {
        let Open { id, url, downloads } = request;
        let popup = self.engine.popups.borrow_mut().remove(&id);
        let target = self
            .tabs
            .borrow()
            .items
            .iter()
            .find(|t| t.id == id && t.web.is_none())
            .map(|t| t.section.is_some());
        let Some(panel) = target.filter(|p| *p == (url == PANEL)) else {
            unsafe {
                let _ = controller.Close();
            }
            return;
        };
        let Ok(web) = Browser::attach(
            ComWindow(self.hwnd),
            controller,
            env,
            self.shield.clone(),
            self.store.clone(),
            id,
            panel,
        ) else {
            self.engine_error(vec![id]);
            return;
        };
        self.fit(&web);
        let attached = {
            let mut d = self.tabs.borrow_mut();
            if let Some(t) = d.by_id_mut(id).filter(|t| t.web.is_none()) {
                t.web = Some(web.clone());
                true
            } else {
                false
            }
        };
        if !attached {
            Self::dispose(web);
            return;
        }
        if let Some(popup) = popup {
            if popup.bind(&web.view).is_err() {
                drop(popup);
                let index = self.tabs.borrow().items.iter().position(|t| t.id == id);
                if self.popup_window {
                    command(self.hwnd, CLOSE);
                } else if let Some(index) = index {
                    self.close_tab(index);
                }
                return;
            }
            if id == self.active_id() {
                self.show_site(&web, true);
            }
            drop(popup);
        } else {
            self.start_navigation(id, &web, &url);
        }
        if downloads && id == self.active_id() {
            event(self.hwnd, id, DOWNLOADS);
        }
    }
}
