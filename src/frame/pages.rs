//! Switch controllers without rebuilding a page. Do not hold a Deck borrow
//! across a COM call or a Win32 call that may pump the message queue.
use super::*;

impl Frame {
    pub(super) fn active_id(&self) -> usize {
        self.tabs.borrow().current().id
    }
    pub(super) fn browser(&self) -> Option<Browser> {
        self.tabs.borrow().current().web.clone()
    }
    pub(super) fn normal_page(&self) -> bool {
        let tabs = self.tabs.borrow();
        let tab = tabs.current();
        tab.section.is_none() && tab.url != HOME && web_url(&tab.url).is_some()
    }
    pub(super) fn fit(&self, web: &Browser) {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.site, &mut r);
        }
        let _ = web.resize(r.right.max(1), r.bottom.max(1));
    }
    pub(super) fn load(&self, target: &str) {
        let panel = self.tabs.borrow().current().section.is_some();
        if (target == PANEL) != panel {
            return;
        }
        if let Some(w) = self.browser() {
            self.start_navigation(self.active_id(), &w, target);
        } else {
            self.wait_for_page(target, false);
        }
    }
    pub(super) fn start_navigation(&self, id: usize, w: &Browser, target: &str) {
        self.trial_dispatched(id);
        if w.navigate(target).is_err() {
            if let Some(t) = self.tabs.borrow_mut().by_id_mut(id) {
                t.loading = false;
            }
            self.refresh_active();
            message(self.hwnd, "This address could not be opened.");
        } else if self.active_id() == id && unsafe { GetFocus() } != self.edit {
            self.focus_content();
        }
    }
    /// The first destination has a native Home entry behind it. Preserve
    /// the live document and its forward history until the user goes elsewhere.
    pub(super) fn step_history(&self, w: &Browser, back: bool) -> windows::core::Result<()> {
        if self.tabs.borrow().current().overlay {
            if !back {
                self.tabs.borrow_mut().current_mut().overlay = false;
                w.restore_from_home();
                self.page_event(self.active_id(), SYNC);
                self.focus_content();
            }
            return Ok(());
        }
        let moved = w.history(back)?;
        if back && !moved && self.tabs.borrow_mut().current_mut().return_to_home() {
            self.dismiss_edit();
            self.show_site(w, false);
            w.pause_at_home();
            self.refresh_active();
            self.focus_content();
        }
        Ok(())
    }
    pub(super) fn leave_overlay(&self) {
        let old = {
            let mut d = self.tabs.borrow_mut();
            let t = d.current_mut();
            if !t.overlay {
                return;
            }
            t.overlay = false;
            t.web.take()
        };
        if let Some(w) = old {
            Self::dispose(w);
        }
    }
    pub(super) fn navigate(&self, target: &str) {
        if target == PANEL {
            self.open_settings("general");
            return;
        }
        if self.tabs.borrow().current().section.is_some() {
            // Keep the trusted controller out of regular navigation history.
            if target == HOME {
                let index = self.tabs.borrow().active;
                self.new_tab(HOME, None);
                self.close_tab(index);
            } else {
                self.new_tab(target, None);
            }
        } else {
            if target == HOME && self.tabs.borrow().current().overlay {
                return;
            }
            self.leave_overlay();
            self.load(target);
        }
    }
    pub(super) fn new_tab(&self, url: &str, section: Option<&'static str>) {
        let old = self.browser();
        self.tabs.borrow_mut().add(url, section);
        self.switch(old);
    }
    pub(super) fn select_tab(&self, index: usize) {
        let old = self.browser();
        let id = self.active_id();
        let was_snoozed = {
            let mut d = self.tabs.borrow_mut();
            let was = d.items.get(index).is_some_and(|t| t.snoozed);
            if let Some(tab) = d.items.get_mut(index) {
                tab.snoozed = false;
            }
            d.select(index);
            was
        };
        if self.active_id() != id {
            self.switch(old)
        } else if was_snoozed {
            if let Some(web) = self.browser() {
                web.resume();
            }
            self.render();
        }
    }
    pub(super) fn close_tab(&self, index: usize) {
        if index >= self.tabs.borrow().items.len() {
            return;
        }
        let selected = index == self.tabs.borrow().active;
        let old = {
            let mut tabs = self.tabs.borrow_mut();
            let old = tabs.close(index);
            if selected
                && let Some(opener) = old.popup_parent
                && let Some(index) = tabs.items.iter().position(|t| t.id == opener)
            {
                tabs.select(index);
            }
            old
        };
        self.cancel_request(old.id);
        if selected {
            self.switch(old.web.clone())
        } else {
            self.render()
        }
        if let Some(w) = old.web {
            Self::dispose(w)
        }
    }
    pub(super) fn tab_command(&self, action: usize) {
        let (active, len) = {
            let d = self.tabs.borrow();
            (d.active, d.items.len())
        };
        match action {
            NEW => {
                self.new_tab(HOME, None);
                self.new_search();
            }
            CLOSE_TAB => self.close_tab(active),
            REOPEN => {
                let old = self.browser();
                let reopened = self.tabs.borrow_mut().reopen();
                if reopened {
                    self.switch(old)
                }
            }
            PREVIOUS_TAB => self.select_tab((active + len - 1) % len),
            NEXT_TAB => self.select_tab((active + 1) % len),
            LAST_TAB => self.select_tab(len - 1),
            SELECT_TAB..=LAST_TAB => self.select_tab(action - SELECT_TAB),
            _ => {}
        }
    }
    pub(super) fn resume_saved_tab(&self) {
        self.switch(None);
    }
    pub(super) fn switch(&self, old: Option<Browser>) {
        self.native_settings.borrow_mut().open = false;
        self.cancel_trial();
        // All Home tabs share the same surface. Redraw on a URL change
        // or when focus/selection actually changes, not on every Ctrl+Tab.
        self.reset_home_input();
        self.dismiss_edit();
        self.hover.set(None);
        if let Some(w) = old {
            unsafe {
                let _ = w.controller.SetIsVisible(false);
            }
        }
        let (url, panel) = {
            let d = self.tabs.borrow();
            let t = d.current();
            (t.url.clone(), t.section.is_some())
        };
        self.refresh_active();
        let current = self.browser();
        if let Some(w) = &current {
            self.fit(w);
            unsafe {
                let _ = w.controller.NotifyParentWindowPositionChanged();
            }
            let overlay = self.tabs.borrow().current().overlay;
            if !overlay {
                w.resume();
            }
            if !overlay && (url != HOME || w.downloads_open().unwrap_or(false)) {
                unsafe {
                    if IsWindowVisible(self.site) == 0 {
                        ShowWindow(self.site, SW_SHOWNOACTIVATE);
                    }
                    let _ = w.controller.SetIsVisible(!self.minimised.get());
                }
                if panel {
                    self.send_state(self.panel_target.take(), None);
                }
                self.focus_content();
                return;
            }
        }
        unsafe {
            ShowWindow(self.site, SW_HIDE);
        }
        self.focus_content();
        if current.is_none() && url != HOME && !self.engine.waiting(self.active_id()) {
            self.load(&url)
        }
    }
    pub(super) fn refresh_active(&self) {
        let (url, loading) = {
            let d = self.tabs.borrow();
            (d.current().url.clone(), d.current().loading)
        };
        let mut state = self.state.get();
        state.loading = loading;
        state.unshielded = url != HOME
            && url != PANEL
            && web_url(&url).is_some_and(|site| !self.shield.enabled(&site));
        self.state.set(state);
        if *self.url.borrow() != url {
            let leaving_home = self.url.replace(url) == HOME;
            if leaving_home {
                self.reset_home_input();
            }
            self.redraw_body();
            self.refresh_label();
        }
        self.render();
    }
    pub(super) fn page_event(&self, id: usize, action: usize) {
        if action == CLOSE_POPUP {
            let index = self
                .tabs
                .borrow()
                .items
                .iter()
                .position(|t| t.id == id && t.popup_parent.is_some());
            if let Some(index) = index {
                if self.popup_window && self.tabs.borrow().items.len() == 1 {
                    command(self.hwnd, CLOSE);
                } else {
                    self.close_tab(index);
                }
            }
            return;
        }
        let Some(web) = self
            .tabs
            .borrow_mut()
            .by_id_mut(id)
            .and_then(|t| t.web.clone())
        else {
            return;
        };
        let active = self.active_id() == id;
        #[cfg(feature = "autofill-candidate")]
        if action == super::AUTOFILL_READY {
            web.finish_autofill(
                active
                    && self
                        .tabs
                        .borrow()
                        .items
                        .iter()
                        .any(|t| t.id == id && !t.overlay && t.popup_parent.is_none()),
            );
            return;
        }
        let overlay = self
            .tabs
            .borrow()
            .items
            .iter()
            .any(|t| t.id == id && t.overlay);
        if overlay && !matches!(action, RESTART | RETRY) {
            if action == FINISH {
                web.completion();
            }
            return;
        }
        match action {
            DOWNLOADS if active => self.dispatch(DOWNLOADS),
            FOCUS if active => self.address(),
            START => {
                if let Some(t) = self.tabs.borrow_mut().by_id_mut(id) {
                    t.loading = true;
                }
                if active {
                    self.refresh_active()
                } else {
                    self.render()
                }
            }
            FINISH | SYNC => {
                let visited = if action == FINISH {
                    let Some(success) = web.completion() else {
                        return;
                    };
                    success
                } else {
                    false
                };
                let Ok(url) = web.location() else { return };
                let transient = self
                    .tabs
                    .borrow()
                    .items
                    .iter()
                    .any(|t| t.id == id && t.popup_parent.is_some());
                if url.is_empty() || (url == "about:blank" && !transient) {
                    // A cancelled first navigation or download may leave the
                    // initial uncommitted document. It must never cover Home.
                    if action == FINISH {
                        let failed_panel = {
                            let mut d = self.tabs.borrow_mut();
                            let Some(t) = d.by_id_mut(id) else { return };
                            let panel = t.section.is_some();
                            t.restore_home();
                            if panel { t.web.take() } else { None }
                        };
                        if let Some(panel) = failed_panel {
                            Self::dispose(panel);
                        }
                        if active {
                            self.show_site(
                                &web,
                                self.browser().is_some() && web.downloads_open().unwrap_or(false),
                            );
                            self.refresh_active();
                        } else {
                            self.render();
                        }
                    }
                    return;
                }
                let title = match url.as_str() {
                    HOME => "Home".into(),
                    PANEL => match self
                        .tabs
                        .borrow()
                        .items
                        .iter()
                        .find(|t| t.id == id)
                        .and_then(|t| t.section)
                    {
                        Some("passwords") => "Passwords",
                        _ => "Settings",
                    }
                    .into(),
                    _ => {
                        let text = web.title();
                        if text.trim().is_empty() {
                            web_url(&url)
                                .and_then(|u| u.host_str().map(str::to_owned))
                                .unwrap_or_else(|| "New tab".into())
                        } else {
                            text.chars().filter(|c| !c.is_control()).take(180).collect()
                        }
                    }
                };
                let panel = {
                    let mut d = self.tabs.borrow_mut();
                    let Some(t) = d.by_id_mut(id) else { return };
                    if t.section.is_some() && url != PANEL {
                        return;
                    }
                    t.url.clone_from(&url);
                    t.title.clone_from(&title);
                    if action == FINISH {
                        t.loading = false
                    }
                    t.section.is_some()
                };
                if self.active_id() == id {
                    self.show_site(&web, url != HOME || web.downloads_open().unwrap_or(false));
                    self.refresh_active();
                } else {
                    self.render()
                }
                #[cfg(feature = "autofill-candidate")]
                if visited && active && !transient {
                    web.start_autofill(windows::Win32::Foundation::HWND(self.hwnd), id);
                }
                if visited && url != HOME && !panel && url != PANEL {
                    self.store.visit(&url, &title);
                    if let Some(error) = self.store.take_visit_notice() {
                        message(self.hwnd, &error);
                    }
                    if self.store.data.borrow().settings.translate {
                        web.translate(false)
                    }
                    if !active {
                        self.send_state(None, None);
                    }
                }
            }
            RESTART | RETRY => {
                if self
                    .retry
                    .get()
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
                {
                    if active {
                        message(
                            self.hwnd,
                            "The page stopped responding again. Please reopen Sub Search.",
                        )
                    }
                    return;
                }
                self.retry.set(Some(Instant::now()));
                if action == RESTART {
                    self.close_web();
                    let url = self.tabs.borrow().current().url.clone();
                    if url != HOME {
                        self.load(&url)
                    }
                } else {
                    unsafe {
                        let _ = web.view.Reload();
                    }
                }
            }
            _ => {}
        }
    }
    /// The Snooze button in the tab strip. Suspends every inactive tab that
    /// has a live surface and is not navigating. WebView2 may decline a
    /// suspension (visible or audio-playing pages); those keep their
    /// controller and history and simply stay awake. Selecting a snoozed tab
    /// resumes it through `switch`.
    pub(super) fn snooze_tab(&self, index: usize) {
        let (target_id, web, was_active, fallback) = {
            let mut d = self.tabs.borrow_mut();
            let len = d.items.len();
            let was_active = index == d.active;
            if index >= len || (was_active && len <= 1) {
                return;
            }
            let tab = &mut d.items[index];
            tab.snoozed = true;
            tab.loading = false;
            let web = tab.web.take();
            let id = tab.id;
            let fallback = if was_active {
                (0..len)
                    .filter(|&j| j != index)
                    .find(|&j| {
                        !d.items[j].snoozed
                            && !d.items[j].web.as_ref().is_some_and(|w| w.suspended())
                    })
                    .or_else(|| Some(if index > 0 { index - 1 } else { 1 }))
            } else {
                None
            };
            (id, web, was_active, fallback)
        };
        self.cancel_request(target_id);
        if was_active
            && let Some(other) = fallback
        {
            self.tabs.borrow_mut().items[other].snoozed = false;
            self.select_tab(other);
        }
        if let Some(web) = web {
            Self::dispose(web);
        }
        self.render();
    }
    pub(super) fn snooze_inactive_tabs(&self) {
        let candidates: Vec<Browser> = {
            let d = self.tabs.borrow();
            d.snoozable()
                .into_iter()
                .filter_map(|i| d.items[i].web.clone())
                .filter(|w| !w.suspended())
                .collect()
        };
        for web in candidates {
            web.suspend();
        }
        self.render();
    }
    pub(super) fn sleep_tabs(&self) {
        let minutes = self.store.data.borrow().settings.sleep_minutes;
        let now = Instant::now();
        let candidates: Vec<_> = self
            .tabs
            .borrow()
            .items
            .iter()
            .filter(|t| t.eligible(minutes, now))
            .filter_map(|t| t.web.clone().map(|w| (t.id, w)))
            .collect();
        for (id, w) in candidates {
            if id != self.active_id() {
                w.suspend();
            }
        }
    }
    pub(super) fn dispose(web: Browser) {
        unsafe {
            let _ = web.controller.Close();
        }
    }
    pub(super) fn close_web(&self) {
        self.cancel_trial();
        self.reset_engine();
        let controllers: Vec<_> = self
            .tabs
            .borrow_mut()
            .items
            .iter_mut()
            .filter_map(|t| {
                t.loading = false;
                t.overlay = false;
                t.web.take()
            })
            .collect();
        unsafe {
            if IsWindow(self.site) != 0 {
                ShowWindow(self.site, SW_HIDE);
            }
        }
        for w in controllers {
            Self::dispose(w)
        }
        self.env.take();
    }
}
