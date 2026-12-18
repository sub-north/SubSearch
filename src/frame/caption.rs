use super::*;
impl Frame {
    pub(super) fn strip(&self) -> Strip {
        let d = self.tabs.borrow();
        let snoozed: Vec<bool> = d
            .items
            .iter()
            .map(|t| t.snoozed || t.web.as_ref().is_some_and(|w| w.suspended()))
            .collect();
        let s = Strip::new_with_snooze(
            self.layout.get(),
            d.items.len(),
            d.active,
            self.first_tab.get(),
            &snoozed,
        );
        self.first_tab.set(s.first);
        s
    }
    pub(super) fn paint_tabs(&self, map: &mut tiny_skia::Pixmap) {
        let strip = self.strip();
        let tabs = self.tabs.borrow();
        let hover = self
            .hover
            .get()
            .or_else(|| self.home.borrow().notice.is_some().then_some(Hit::Home));
        strip.paint(map, self.font.get(), &tabs.items, hover, |url| {
            self.lookup_icon(url)
        }, |i| {
            tabs.items[i].snoozed
                || tabs.items[i]
                    .web
                    .as_ref()
                    .is_some_and(|w| w.suspended())
        });
    }
    pub(super) fn caption_mouse(&self, msg: u32, lp: LPARAM) -> bool {
        if self.saved.get().is_some() {
            return false;
        }
        let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
        let strip = self.strip();
        let hit = strip.hit_for(x, y, |i| self.tabs.borrow().items[i].can_save());
        match msg {
            WM_LBUTTONDOWN => {
                let Some(pressed) = hit else { return false };
                if let Hit::Tab(i) = pressed {
                    if let Some(tab) = self.tabs.borrow_mut().items.get_mut(i) {
                        tab.snoozed = false;
                    }
                    self.select_tab(i);
                }
                if let Hit::Save(i) = pressed {
                    let d = self.tabs.borrow();
                    let t = &d.items[i];
                    self.pressed_save.replace(Some((t.id, t.url.clone())));
                }
                self.pressing.set(hit);
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            WM_MOUSEMOVE => {
                if let Some(Hit::Tab(from)) = self.pressing.get()
                    && let Some(Hit::Tab(to) | Hit::Close(to) | Hit::Snooze(to)) = hit
                    && from != to
                {
                    self.tabs.borrow_mut().reorder(from, to);
                    self.pressing.set(Some(Hit::Tab(to)));
                    self.hover.set(None);
                }
                if self.hover.replace(hit) != hit {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        TrackMouseEvent(&mut track);
                    }
                    self.render();
                }
            }
            WM_MOUSELEAVE => {
                if self.hover.take().is_some() {
                    self.render()
                }
            }
            WM_CAPTURECHANGED => {
                self.pressing.set(None);
                self.pressed_save.take();
            }
            WM_LBUTTONUP => {
                let Some(pressed) = self.pressing.take() else {
                    return false;
                };
                let intent = self.pressed_save.take();
                unsafe {
                    ReleaseCapture();
                }
                if Some(pressed) == hit {
                    match pressed {
                        Hit::Close(i) => self.close_tab(i),
                        Hit::Save(i) => {
                            if let Some((id, url)) = intent {
                                self.save_tab(i, id, &url);
                            }
                        }
                        Hit::Home => command(self.hwnd, GO_HOME),
                        Hit::Add => command(self.hwnd, NEW),
                        Hit::Snooze(i) => self.snooze_tab(i),
                        Hit::Prev => self.select_tab(strip.first.saturating_sub(1)),
                        Hit::Next => self.select_tab(strip.last + 1),
                        Hit::Tab(_) => self.focus_content(),
                    }
                }
            }
            WM_MBUTTONUP => {
                if let Some(Hit::Tab(i) | Hit::Close(i) | Hit::Save(i)) = hit {
                    self.close_tab(i)
                }
            }
            _ => return false,
        }
        true
    }
}
