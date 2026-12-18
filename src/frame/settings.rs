//! Trusted settings have their own controller. Only the local page can send
//! JSON, and only an active panel may trigger a command. Nothing on the
//! native message queue contains a pointer supplied by the caller.
use super::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;

const SPLIT_HELP: &str = "https://support.nordvpn.com/hc/en-us/articles/19618692366865-What-is-Split-Tunneling-and-how-to-use-it-with-NordVPN";

pub(super) enum Request {
    Popup(web::PopupRequest),
    Save(String),
    Panel(Value),
}

pub(super) fn enqueue(hwnd: HWND, id: usize, request: Request) {
    if let Some(f) = window_frame(hwnd) {
        let mut q = f.queue.borrow_mut();
        if q.len() < 128 {
            q.push_back((id, request));
            command(hwnd, BRIDGE);
        }
    }
}
impl Frame {
    pub(super) fn sync_appearance(&self) -> Result<(), String> {
        let settings = self.store.data.borrow().settings.clone();
        let effect = match settings.mode.as_str() {
            "frosted" => Backdrop::Acrylic,
            "solid" => Backdrop::Solid,
            _ => Backdrop::Transparent,
        };
        let result = self.appearance.borrow_mut().sync(&settings);
        if effect != self.preferred.get() {
            self.apply_finish(effect)
        } else {
            self.render();
            self.repaint_frame();
        }
        result
    }
    pub(super) fn open_settings(&self, section: &'static str) {
        self.panel_target.set(Some(section));
        if self.tabs.borrow().current().section.is_none() {
            let d = self.tabs.borrow();
            let t = d.current();
            self.panel_context.replace(if self.normal_page() {
                json!({"url":t.url,"title":t.title})
            } else {
                json!({"url":"","title":""})
            });
        }
        self.show_native_settings(section);
    }
    pub(super) fn send_state(&self, section: Option<&str>, error: Option<String>) {
        if self.tabs.borrow().current().section.is_none() {
            return;
        }
        if let Some(w) = self.browser() {
            let mut state = self.store.snapshot();
            state["updates"] = self.updates.snapshot();
            state["type"] = json!("state");
            if let Ok(report) = self.vault.lock() {
                state["vault"] = json!(&*report);
            }
            state["current"] = self.panel_context.borrow().clone();
            state["subvaultError"] = json!(crate::vault::subvault_status());
            let mut error = error;
            match crate::webapps::list() {
                Ok(apps) => state["webapps"] = json!(apps),
                Err(e) => {
                    state["webapps"] = json!([]);
                    if error.is_none() {
                        error = Some(e);
                    }
                }
            }
            if let Some(s) = section {
                state["section"] = json!(s);
            }
            if let Some(e) = error {
                state["error"] = json!(e);
            }
            w.post(&state);
        }
    }
    pub(super) fn bookmark(&self) {
        if !self.normal_page() {
            return;
        }
        let result = {
            let d = self.tabs.borrow();
            let t = d.current();
            self.store.toggle_bookmark(&t.url, &t.title)
        };
        if let Err(e) = result {
            message(self.hwnd, &e);
        }
    }
    pub(super) fn process_queue(&self) {
        let Some((id, request)) = self.queue.borrow_mut().pop_front() else {
            return;
        };
        if self.active_id() != id {
            return;
        }
        let section = self.tabs.borrow().current().section;
        match request {
            Request::Save(url) => {
                let i = self.tabs.borrow().active;
                self.save_tab(i, id, &url);
            }
            Request::Popup(request) if section.is_none() => self.open_popup(request),
            Request::Panel(msg)
                if section.is_some()
                    && self
                        .browser()
                        .is_some_and(|w| w.location().as_deref() == Ok(PANEL)) =>
            {
                if msg["action"] == "ready" {
                    self.send_state(self.panel_target.take().or(section), None);
                    return;
                }
                let result = self.panel_action(&msg);
                if self.active_id() == id {
                    self.send_state(None, result.err());
                }
            }
            _ => {}
        }
    }
    // Decode the selection into a new cache before replacing the previous one.
    pub(super) fn choose_image(&self, path: &str) -> Result<(), String> {
        let mut settings = self.store.data.borrow().settings.clone();
        settings.image = path.into();
        let mut next = Appearance::default();
        next.sync(&settings)?;
        self.store.set_image(path)?;
        self.appearance.replace(next);
        self.repaint_frame();
        Ok(())
    }
    fn testing(&self) -> bool {
        self.vault.lock().map_or(true, |s| s.running())
    }
    fn check_vault(&self, provider: crate::vault::Provider) -> Result<(), String> {
        if self.testing() {
            return Ok(());
        }
        let slot = &self.vault;
        let report = slot.clone();
        if !report
            .lock()
            .map_err(|_| "Could not begin the check.")?
            .start()
        {
            return Ok(());
        }
        let hwnd = self.hwnd as usize;
        // The UI remains responsive and a second click cannot race the first.
        // Post only a notification. The result is held by this Frame.
        if std::thread::Builder::new()
            .name("Extension check".into())
            .spawn(move || {
                let result = crate::vault::launch(provider);
                if let Ok(mut slot) = report.lock() {
                    *slot = result;
                }
                command(hwnd as HWND, VAULT_READY);
            })
            .is_err()
        {
            if let Ok(mut state) = slot.lock() {
                *state = Default::default();
            }
            return Err("Could not start the compatibility check.".into());
        }
        Ok(())
    }
    fn panel_action(&self, msg: &Value) -> Result<(), String> {
        let action = msg["action"].as_str().ok_or("Missing action.")?;
        match action {
            "restartUpdate" => {
                if msg.as_object().is_none_or(|o| o.len() != 1)
                    || self.updates.requested().is_some()
                {
                    return Err("Invalid restart request.".into());
                }
                if self.testing() {
                    return Err("Finish the password check before restarting.".into());
                }
                if window_count() > 1 {
                    return Err(
                        "Close the other Sub Search windows before restarting to update.".into(),
                    );
                }
                let n = self.updates.ready().ok_or("No verified update is ready.")?;
                let answer = unsafe {
                    MessageBoxW(
                        self.hwnd,
                        w!(
                            "Restart Sub Search now? Open tabs are restored when history is enabled. Restarting can interrupt downloads. Save your work first. Your setup, Home and bookmarks stay in place."
                        ),
                        w!("Restart to update"),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    )
                };
                if answer == IDYES && unsafe { IsWindow(self.hwnd) } != 0 {
                    self.updates.request(n);
                    command(self.hwnd, CLOSE);
                }
            }
            "home" => self.navigate(HOME),
            "open" => {
                let url = msg["url"]
                    .as_str()
                    .and_then(web_url)
                    .ok_or("Invalid address.")?;
                if url.as_str() == PANEL || url.as_str() == HOME {
                    return Err("Choose a website.".into());
                }
                self.new_tab(url.as_str(), None);
            }
            "pickImage" => {
                if let Some(path) = crate::appearance::pick_image(self.hwnd) {
                    self.choose_image(&path)?;
                }
            }
            "downloads" => command(self.hwnd, DOWNLOADS),
            "vpnHelp" => self.new_tab(SPLIT_HELP, None),
            "vaultCheck" => self.check_vault(crate::vault::Provider::Bitwarden)?,

            "subvaultOpen" => {
                if msg.as_object().is_none_or(|o| o.len() != 1) {
                    return Err("Invalid SubVault request.".into());
                }
                crate::vault::open_subvault()?;
            }
            "vaultOpen" => crate::vault::open_desktop()?,
            key if key.starts_with("vault") => {
                let guide = crate::vault::guide(key).ok_or("Unknown Bitwarden guide.")?;
                self.new_tab(guide, None);
            }
            "vpn" | "vpnConnect" | "vpnDisconnect" => self.nordvpn(action)?,
            "webappCreate" => {
                if msg.as_object().is_none_or(|o| o.len() != 4) {
                    return Err("Invalid web app request.".into());
                }
                let field = |key: &str| msg[key].as_str().ok_or("Missing web app field.");
                crate::webapps::create(field("name")?, field("icon")?, field("url")?)?;
            }
            "webappOpen" => {
                if msg.as_object().is_none_or(|o| o.len() != 2) {
                    return Err("Invalid web app request.".into());
                }
                let id = msg["id"].as_str().ok_or("Missing web app.")?;
                crate::webapps::launch(id)?;
            }
            "webappRemove" => {
                if msg.as_object().is_none_or(|o| o.len() != 2) {
                    return Err("Invalid web app request.".into());
                }
                let id = msg["id"].as_str().ok_or("Missing web app.")?;
                crate::webapps::remove(id)?;
            }
            "networkSettings" => {
                // Fixed OS Settings URI. No page-controlled path or arguments.
                let result = unsafe {
                    ShellExecuteW(
                        self.hwnd,
                        w!("open"),
                        w!("ms-settings:network-vpn"),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    )
                };
                if result as usize <= 32 {
                    return Err("Could not open Windows VPN settings.".into());
                }
            }
            _ => {
                self.store.action(msg)?;
                if action == "set"
                    && msg["key"] == "record_history"
                    && msg["value"] == false
                    && let Some(profile) = self.profile.as_deref()
                {
                    forget_tab_session(profile)
                        .map_err(|_| "Could not remove the saved tab session.")?;
                }
                if action == "clearHistory" {
                    self.tabs.borrow_mut().forget_closed(None);
                }
                if action == "removeHistory" {
                    self.tabs.borrow_mut().forget_closed(msg["url"].as_str());
                }
                if action == "set"
                    && matches!(
                        msg["key"].as_str(),
                        Some(
                            "mode"
                                | "toolbar_opacity"
                                | "tint"
                                | "home_opacity"
                                | "image"
                                | "image_opacity"
                        )
                    )
                {
                    self.sync_appearance()?;
                    if self.preferred.get() != self.backdrop.get() {
                        return Err("Windows has fallen back to another finish. Check Windows transparency effects and your contrast theme.".into());
                    }
                }
            }
        }
        Ok(())
    }
    fn nordvpn(&self, action: &str) -> Result<(), String> {
        let exe = std::env::var_os("ProgramFiles")
            .into_iter()
            .map(|root| std::path::PathBuf::from(root).join(r"NordVPN\NordVPN.exe"))
            .find(|p| p.is_absolute() && p.is_file())
            .ok_or(
                "NordVPN was not found in Program Files. Open it from the Windows Start menu.",
            )?;
        let mut app = std::process::Command::new(&exe);
        match action {
            "vpnConnect" | "vpnDisconnect" => {
                let connect = action == "vpnConnect";
                let question = if connect {
                    "Ask NordVPN to connect this device? Other apps may also use the VPN. Check the result in NordVPN."
                } else {
                    "Ask NordVPN to disconnect this device? Other apps may lose VPN protection or connectivity. Check the result in NordVPN."
                };
                let answer = unsafe {
                    MessageBoxW(
                        self.hwnd,
                        wide(question).as_ptr(),
                        w!("Sub Search · NordVPN"),
                        MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2,
                    )
                };
                if answer != IDYES {
                    return Ok(());
                }
                app.arg(if connect { "--connect" } else { "--disconnect" });
            }
            "vpn" => {}
            _ => return Err("Unknown request.".into()),
        }
        app.spawn()
            .map_err(|_| "Could not start NordVPN. Open it from the Windows Start menu.")?;
        Ok(())
    }
}
