//! A native, shared Home surface. Gesture previews are transient. A drop is
//! applied to a working copy, then published only after the file was replaced.
use super::*;
use crate::{
    board::{Board, Camera, IconSite},
    tiles,
};
use std::path::Path;
use tiny_skia::Pixmap;
mod paint;

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Editor {
    #[default]
    Address,
    Search,
    Rename(u32),
}
#[derive(Default, Copy, Clone, PartialEq, Eq, Debug)]
enum Target {
    #[default]
    Empty,
    Search,
    AiMode,
    Tile(usize),
    Group(u32),
}
#[derive(Clone, Copy)]
struct Stage {
    w: i32,
    top: i32,
    bottom: i32,
    scale: f32,
}
impl Stage {
    fn centre(self) -> Point {
        Point::new(self.w as f32 * 0.5, (self.bottom + self.top) as f32 * 0.5)
    }
    fn logical(self, p: Point) -> Point {
        (p - self.centre()) * (1. / self.scale)
    }
    fn half(self) -> Point {
        self.logical(Point::new(self.w as f32, self.bottom as f32))
    }
    fn area(self, c: Point, w: f32, h: f32) -> Area {
        let centre = self.centre() + c * self.scale;
        let (w, h) = (
            (w * self.scale).round() as i32,
            (h * self.scale).round() as i32,
        );
        Area::new(
            centre.x.round() as i32 - w / 2,
            centre.y.round() as i32 - h / 2,
            w,
            h,
        )
    }
    fn search(self) -> Area {
        self.area(
            Point::default(),
            (self.w as f32 / self.scale - 54.).clamp(164., 470.),
            48.,
        )
    }
    fn ai_mode(self) -> Area {
        let r = self.search();
        let px = |v: f32| (v * self.scale).round() as i32;
        Area::new(r.x + r.w - px(126.), r.y + px(9.), px(79.), r.h - px(18.))
    }
    fn tile(self, cam: Camera, p: Point) -> Area {
        self.area(cam.screen(p), 64. * cam.zoom, 42. * cam.zoom)
    }
}
fn inside(area: Area, p: Point) -> bool {
    let (x, y) = (p.x as i32, p.y as i32);
    x >= area.x && x < area.x + area.w && y >= area.y && y < area.y + area.h
}
fn box_area(a: Point, b: Point) -> Area {
    Area::new(
        a.x.min(b.x) as i32,
        a.y.min(b.y) as i32,
        (a.x - b.x).abs() as i32,
        (a.y - b.y).abs() as i32,
    )
}
struct Gesture {
    kind: Target,
    from: Point,
    to: Point,
    box_select: bool,
    ids: Vec<usize>,
    dragged: bool,
}
#[derive(Default)]
pub(super) struct Home {
    board: Board,
    icons_dirty: bool,
    error: Option<String>,
    hover: Target,
    selected: Vec<usize>,
    drag: Option<Gesture>,
    sprites: paint::Cache,
    search_sprite: Option<paint::SearchSprite>,
    pub(super) notice: Option<String>,
    tween: Option<(Instant, Vec<(usize, Point)>)>,
}
impl Home {
    pub(super) fn saved_icon(&self, site: &IconSite) -> Option<&str> {
        self.board.saved_icon(site)
    }
    pub(super) fn refresh_icon(&mut self, site: &IconSite, encoded: &str) -> bool {
        if self.error.is_some() || !self.board.refresh_icon(site, encoded) {
            return false;
        }
        // A background update must not interrupt selections, drags or animation.
        self.sprites
            .retain(|&index, _| !site.contains(&self.board.items[index]));
        self.icons_dirty = true;
        true
    }
    pub(super) fn flush_icons(&mut self, profile: &Path) {
        // If a best-effort refresh fails the previous file is intact. Keep
        // the pixels in memory for the next commit or a retry at shutdown.
        if self.icons_dirty && self.error.is_none() && self.board.persist(profile).is_ok() {
            self.icons_dirty = false;
        }
    }
    pub(super) fn open(path: Option<&Path>) -> Self {
        match path.map(Board::open).transpose() {
            Ok(b) => Self {
                board: b.unwrap_or_default(),
                ..Default::default()
            },
            Err(e) => Self {
                error: Some(format!("{e} The original home.json was preserved.")),
                ..Default::default()
            },
        }
    }
    fn camera(&self, s: Stage) -> Camera {
        let mut cam = self.board.camera;
        if let Some(d) = &self.drag
            && d.dragged
            && !d.box_select
            && d.kind == Target::Empty
        {
            cam.centre = cam.centre - (d.to - d.from) * (1. / (s.scale * cam.zoom));
        }
        cam
    }
    fn at(&self, s: Stage, i: usize) -> Point {
        let mut p = self.board.items[i].at;
        if let Some(d) = &self.drag
            && d.dragged
            && d.ids.contains(&i)
        {
            p = p + (d.to - d.from) * (1. / (s.scale * self.board.camera.zoom));
        }
        if let Some((time, offsets)) = &self.tween
            && let Some((_, offset)) = offsets.iter().find(|(id, _)| *id == i)
        {
            let t = (time.elapsed().as_secs_f32() / 0.18).min(1.);
            p = p + *offset * (1. - t).powi(3);
        }
        p
    }
    fn group_area(&self, s: Stage, id: u32) -> Option<Area> {
        let cam = self.camera(s);
        let p = self
            .board
            .members(id)
            .into_iter()
            .filter(|&i| self.board.visible(i))
            .map(|i| cam.screen(self.at(s, i)))
            .min_by(|a, b| a.y.total_cmp(&b.y))?;
        Some(s.area(p - Point::new(0., cam.zoom * 21. + 16.), 136., 22.))
    }
    fn hit(&self, s: Stage, p: Point, search: bool, skip: &[usize]) -> Target {
        if p.y < s.top as f32 {
            return Target::Empty;
        }
        if search && inside(s.search(), p) {
            return Target::Search;
        }
        for g in self.board.groups.iter().rev() {
            if self.group_area(s, g.id).is_some_and(|a| inside(a, p)) {
                return Target::Group(g.id);
            }
        }
        for i in (0..self.board.items.len()).rev() {
            if !skip.contains(&i)
                && self.board.visible(i)
                && inside(s.tile(self.camera(s), self.at(s, i)), p)
            {
                return Target::Tile(i);
            }
        }
        Target::Empty
    }
    fn group_for(&self, i: usize) -> Option<&crate::board::Group> {
        self.board
            .groups
            .iter()
            .find(|g| Some(g.id) == self.board.items[i].group)
    }
    fn unit(&self, i: usize) -> Vec<usize> {
        self.group_for(i)
            .filter(|g| g.closed)
            .map_or_else(|| vec![i], |g| self.board.members(g.id))
    }
    fn ids(&self, t: Target) -> Vec<usize> {
        match t {
            Target::Group(id) => self.board.members(id),
            Target::Tile(i) => {
                if self.selected.contains(&i) {
                    self.selected.clone()
                } else {
                    self.unit(i)
                }
            }
            _ => Vec::new(),
        }
    }
    fn commit<R>(
        &mut self,
        profile: Option<&Path>,
        change: impl FnOnce(&mut Board) -> Result<R, String>,
    ) -> Result<R, String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        let mut next = self.board.clone();
        let result = change(&mut next)?;
        if let Some(path) = profile {
            next.persist(path)?;
        }
        self.board = next;
        self.icons_dirty = false;
        self.sprites.clear();
        self.hover = Target::Empty;
        self.selected.clear();
        self.tween = None;
        Ok(result)
    }
}
impl Frame {
    fn stage(&self) -> Stage {
        let l = self.layout.get();
        Stage {
            w: l.width,
            top: if self.saved.get().is_some() {
                0
            } else {
                l.height
            },
            bottom: self.geometry.get().1,
            scale: l.scale.max(1.),
        }
    }
    pub(super) fn on_home(&self) -> bool {
        self.url.borrow().as_str() == HOME && unsafe { IsWindowVisible(self.site) == 0 }
    }
    fn home_search(&self) -> bool {
        self.store.data.borrow().settings.home_search != "off"
    }
    pub(super) fn redraw_body(&self) {
        let s = self.stage();
        let body = RECT {
            left: 0,
            top: s.top,
            right: s.w,
            bottom: s.bottom,
        };
        unsafe {
            InvalidateRect(self.hwnd, &body, 0);
        }
    }
    fn change(&self, operation: impl FnOnce(&mut Board)) -> bool {
        let result = self.home.borrow_mut().commit(self.profile.as_deref(), |b| {
            operation(b);
            Ok(())
        });
        self.redraw_body();
        if let Err(e) = result {
            message(self.hwnd, &e);
            return false;
        }
        true
    }
    pub(super) fn save_tab(&self, index: usize, id: usize, url: &str) {
        let (w, title) = {
            let d = self.tabs.borrow();
            let Some(tab) = d.items.get(index).filter(|t| t.matches_save(id, url)) else {
                return;
            };
            let Some(w) = tab.web.clone() else { return };
            (w, tab.title.clone())
        };
        if w.location().as_deref() != Ok(url) {
            return;
        }
        // A decode may have finished before its wake-up was dispatched.
        self.icons_ready();
        let icon = self.encoded_icon(url);
        let auto = self.store.data.borrow().settings.auto_group;
        let half = self.stage().half();
        let saved = self.home.borrow_mut().commit(self.profile.as_deref(), |b| {
            b.save(url, &title, icon, auto, half)
        });
        if let Err(e) = saved {
            message(self.hwnd, &format!("{e}\nThe tab is still open."));
            return;
        }
        if let Some(ticket) = w.emblem().for_save(url) {
            self.icons.hold(ticket);
        }
        // Never close a different page if navigation or a reordering happened.
        if w.location().as_deref() == Ok(url)
            && self
                .tabs
                .borrow()
                .items
                .get(index)
                .is_some_and(|t| t.matches_save(id, url))
        {
            self.close_tab(index);
            self.home.borrow_mut().notice = Some("Saved to Home".into());
            unsafe {
                SetTimer(self.hwnd, NOTICE_TIMER, 1200, None);
            }
            self.render();
            self.redraw_body();
        }
    }
    pub(super) fn reset_home_input(&self) {
        let release = {
            let mut home = self.home.borrow_mut();
            if home.hover != Target::Empty || !home.selected.is_empty() || home.drag.is_some() {
                self.redraw_body();
            }
            home.hover = Target::Empty;
            home.selected.clear();
            home.drag.take().is_some()
        };
        if release {
            unsafe {
                ReleaseCapture();
            }
        }
    }
    fn home_hit(&self, p: Point) -> Target {
        if self.store.data.borrow().settings.home_search == "google"
            && !matches!(self.editor.get(), Editor::Rename(_))
            && inside(self.stage().ai_mode(), p)
        {
            return Target::AiMode;
        }
        self.home.borrow().hit(
            self.stage(),
            p,
            self.home_search() || matches!(self.editor.get(), Editor::Rename(_)),
            &[],
        )
    }
    fn redraw_hover(&self, s: Stage, h: &Home, target: Target) {
        let r = match target {
            Target::Empty => return,
            Target::Search => s.search(),
            Target::AiMode => s.ai_mode(),
            Target::Group(id) => {
                let Some(r) = h.group_area(s, id) else { return };
                r
            }
            Target::Tile(i) => {
                // Include the complete tooltip on either side, including its
                // inward shift next to the edge of a small window.
                let r = s.tile(h.board.camera, h.at(s, i));
                let x = (228. * s.scale).ceil() as i32;
                let y = (64. * s.scale).ceil() as i32;
                Area::new(r.x - x, r.y - y, r.w + 2 * x, r.h + 2 * y)
            }
        };
        let dirty = RECT {
            left: r.x,
            top: r.y.max(s.top),
            right: r.x + r.w,
            bottom: r.y + r.h,
        };
        unsafe {
            InvalidateRect(self.hwnd, &dirty, 0);
        }
    }
    pub(super) fn new_search(&self) {
        if self.home_search() {
            self.edit_home(Editor::Search, "")
        } else {
            self.address()
        }
    }
    fn edit_home(&self, mode: Editor, content: &str) {
        self.dismiss_edit();
        self.editor.set(mode);
        self.place_editor();
        unsafe {
            SetWindowTextW(self.edit, wide(content).as_ptr());
            ShowWindow(self.edit, SW_SHOW);
            SetFocus(self.edit);
            SendMessageW(self.edit, EM_SETSEL, 0, -1);
        }
        self.redraw_body();
    }
    pub(super) fn place_editor(&self) {
        let s = self.stage();
        let mut e = self.layout.get().edit;
        if self.editor.get() != Editor::Address {
            let a = s.search();
            let start = (46. * s.scale).round() as i32;
            let h = (22. * s.scale).round() as i32;
            let tail = if self.editor.get() == Editor::Search
                && self.store.data.borrow().settings.home_search == "google"
            {
                131.
            } else {
                42.
            };
            e = Area::new(
                a.x + start,
                a.y + (a.h - h) / 2,
                a.w - start - (tail * s.scale).round() as i32,
                h,
            );
        }
        unsafe {
            SetWindowPos(
                self.edit,
                null_mut(),
                e.x,
                e.y,
                e.w.max(1),
                e.h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
    pub(super) fn rename(&self, id: u32, name: &str) {
        let result = self
            .home
            .borrow_mut()
            .commit(self.profile.as_deref(), |b| b.rename(id, name));
        if let Err(e) = result {
            message(self.hwnd, &e)
        } else {
            self.dismiss_edit();
            self.focus_content();
            self.redraw_body();
        }
    }
    pub(super) fn mouse_home(&self, msg: u32, p: Point) -> bool {
        let s = self.stage();
        let captured = self.home.borrow().drag.is_some();
        if !self.on_home()
            || self.pressing.get().is_some()
            || (!captured && p.y < s.top as f32 && msg != WM_MOUSELEAVE)
        {
            return false;
        }
        if captured
            && matches!(
                msg,
                WM_RBUTTONUP | WM_MBUTTONUP | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK
            )
        {
            return true;
        }
        let target = self.home_hit(p);
        match msg {
            WM_LBUTTONDBLCLK if target == Target::Empty => {
                self.change(|b| b.camera = Camera::default());
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if target == Target::AiMode {
                    if msg == WM_LBUTTONDOWN {
                        command(self.hwnd, AI_MODE);
                    }
                    return true;
                }
                if target == Target::Search {
                    if self.editor.get() == Editor::Address {
                        self.edit_home(Editor::Search, "")
                    } else {
                        let r = s.search();
                        if p.x >= (r.x + r.w) as f32 - 42. * s.scale
                            && unsafe { GetWindowTextLengthW(self.edit) } > 0
                        {
                            self.submit();
                        }
                    }
                    return true;
                }
                self.dismiss_edit();
                self.focus_content();
                let shift = unsafe { GetKeyState(VK_SHIFT.into()) < 0 };
                {
                    let mut h = self.home.borrow_mut();
                    if shift && let Target::Tile(i) = target {
                        let unit = h.unit(i);
                        if h.selected.contains(&i) {
                            h.selected.retain(|n| !unit.contains(n))
                        } else {
                            h.selected.extend(unit)
                        }
                        self.redraw_body();
                        return true;
                    }
                    let ids = h.ids(target);
                    if !matches!(target,Target::Tile(i) if h.selected.contains(&i)) {
                        h.selected.clear();
                    }
                    h.tween = None;
                    h.drag = Some(Gesture {
                        kind: target,
                        from: p,
                        to: p,
                        ids,
                        dragged: false,
                        box_select: shift && target == Target::Empty,
                    });
                }
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.redraw_body();
            }
            WM_MOUSEMOVE => {
                let mut h = self.home.borrow_mut();
                let mut dirty = false;
                if let Some(d) = &mut h.drag {
                    let delta = p - d.from;
                    d.to = p;
                    d.dragged |= delta.x.abs().max(delta.y.abs()) > 4. * s.scale;
                    dirty = d.dragged;
                }
                if dirty || target != h.hover {
                    if dirty {
                        self.redraw_body();
                    } else {
                        self.redraw_hover(s, &h, h.hover);
                        self.redraw_hover(s, &h, target);
                    }
                    h.hover = target;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        TrackMouseEvent(&mut track);
                    }
                }
                drop(h);
                if self.hover.take().is_some() {
                    self.render();
                }
            }
            WM_LBUTTONUP if captured => {
                let gesture = self.home.borrow_mut().drag.take().unwrap();
                unsafe {
                    ReleaseCapture();
                }
                self.drop_home(s, p, gesture);
            }
            WM_MOUSELEAVE | WM_CAPTURECHANGED => {
                let mut home = self.home.borrow_mut();
                if msg == WM_CAPTURECHANGED && home.drag.take().is_some() {
                    self.redraw_body();
                }
                if home.hover != Target::Empty {
                    home.hover = Target::Empty;
                    self.redraw_body();
                }
                return false;
            }
            WM_RBUTTONUP => self.home_menu(p, target),
            WM_MBUTTONUP => {
                if let Target::Tile(i) = target {
                    self.open_tile(i, true)
                }
            }
            _ => return false,
        }
        true
    }
    fn open_tile(&self, i: usize, new: bool) {
        let url = self.home.borrow().board.items[i].url.clone();
        if new {
            self.new_tab(&url, None)
        } else {
            self.navigate(&url)
        }
    }
    pub(super) fn home_zoom(&self, p: Point, factor: f32) {
        if self.home.borrow().drag.is_some() {
            return;
        }
        self.home
            .borrow_mut()
            .board
            .camera
            .zoom_at(self.stage().logical(p), factor);
        self.redraw_body();
        unsafe {
            SetTimer(self.hwnd, VIEW_TIMER, 350, None);
        }
    }
}
impl Frame {
    fn drop_home(&self, s: Stage, p: Point, d: Gesture) {
        if !d.dragged {
            if self.home_hit(p) != d.kind {
                return;
            }
            let group = match d.kind {
                Target::Group(id) => Some(id),
                Target::Tile(i) => self
                    .home
                    .borrow()
                    .group_for(i)
                    .filter(|g| g.closed)
                    .map(|g| g.id),
                _ => None,
            };
            if let Some(id) = group {
                self.change(|b| b.toggle(id));
            } else if let Target::Tile(i) = d.kind {
                self.open_tile(i, false)
            }
            return;
        }
        if d.box_select {
            let area = box_area(d.from, p);
            let mut h = self.home.borrow_mut();
            let mut selected = vec![];
            for (i, t) in h.board.items.iter().enumerate() {
                let c = s.centre() + h.board.camera.screen(t.at) * s.scale;
                if h.board.visible(i) && inside(area, c) {
                    selected.extend(h.unit(i))
                }
            }
            h.selected = selected;
            self.redraw_body();
            return;
        }
        if d.kind == Target::Empty {
            let cam = self.home.borrow().board.camera;
            self.change(|b| {
                b.camera.centre = cam.centre - (p - d.from) * (1. / (s.scale * cam.zoom))
            });
            return;
        }
        let hit = self.home.borrow().hit(s, p, self.home_search(), &d.ids);
        let dest = match hit {
            Target::Tile(i) => Some(i),
            Target::Group(id) => self
                .home
                .borrow()
                .board
                .members(id)
                .into_iter()
                .find(|i| !d.ids.contains(i)),
            _ => None,
        };
        let cam = self.home.borrow().board.camera;
        let mut delta = (p - d.from) * (1. / (s.scale * cam.zoom));
        let focus = s.search();
        let search = self.home_search();
        let mut starts = vec![];
        let moved = self.change(|b| {
            for &i in &d.ids {
                starts.push((i, b.items[i].at + delta));
            }
            if let Some(target) = dest {
                b.join(&d.ids, target);
                return;
            }
            // Leave room for the fixed search field, even when dropping a
            // selection. Keep relative offsets and settle as a unit.
            for &i in &d.ids {
                let q = cam.screen(b.items[i].at + delta);
                let margin = cam.zoom * 21. + 29.;
                if search
                    && q.x.abs() < focus.w as f32 / s.scale / 2. + cam.zoom * 32. + 5.
                    && q.y.abs() < margin
                {
                    delta.y += (if q.y >= 0. { margin } else { -margin } - q.y) / cam.zoom;
                }
            }
            b.move_by(&d.ids, delta);
            if let Target::Tile(i) = d.kind
                && d.ids.len() == 1
                && let Some(group) = b.items[i].group
            {
                let near = b.members(group).iter().any(|&n| {
                    n != i && {
                        let v = b.items[n].at - b.items[i].at;
                        v.x.abs() < 180. && v.y.abs() < 150.
                    }
                });
                if !near {
                    b.ungroup(&[i]);
                }
            }
        });
        if moved {
            let mut home = self.home.borrow_mut();
            let v = p - d.from;
            let glide =
                v * (0.05 / (s.scale * cam.zoom)).min(6. / v.x.abs().max(v.y.abs()).max(1.));
            let offsets = starts
                .into_iter()
                .map(|(i, start)| (i, start - home.board.items[i].at + glide))
                .collect();
            home.tween = Some((Instant::now(), offsets));
            unsafe {
                SetTimer(self.hwnd, TWEEN_TIMER, 16, None);
            }
        }
    }
    pub(super) fn home_timer(&self, id: usize) {
        unsafe {
            if id == TWEEN_TIMER {
                let mut h = self.home.borrow_mut();
                if h.tween
                    .as_ref()
                    .is_none_or(|(start, _)| start.elapsed() >= Duration::from_millis(180))
                {
                    h.tween = None;
                    KillTimer(self.hwnd, id);
                }
            } else {
                KillTimer(self.hwnd, id);
                if id == NOTICE_TIMER {
                    self.home.borrow_mut().notice = None;
                    self.render();
                } else if id == VIEW_TIMER {
                    self.save_camera();
                }
            }
        }
        self.redraw_body()
    }
    pub(super) fn save_camera(&self) {
        let Some(profile) = self.profile.as_deref() else {
            return;
        };
        let res = {
            let h = self.home.borrow();
            if h.error.is_some() {
                return;
            }
            h.board.persist(profile)
        };
        if let Err(e) = res {
            message(self.hwnd, &e);
        } else {
            self.home.borrow_mut().icons_dirty = false;
        }
    }
    pub(super) fn group_selection(&self) {
        let ids = self.home.borrow().selected.clone();
        if ids.len() > 1 {
            self.change(|b| {
                b.join(&ids[1..], ids[0]);
            });
        }
    }
    fn home_menu(&self, p: Point, target: Target) {
        self.dismiss_edit();
        let (group, ids, pinned) = {
            let home = self.home.borrow();
            let group = match target {
                Target::Tile(i) => home.group_for(i),
                Target::Group(id) => home.board.groups.iter().find(|g| g.id == id),
                _ => None,
            }
            .cloned();
            let ids = if target == Target::Empty {
                home.selected.clone()
            } else {
                home.ids(target)
            };
            let pinned = ids.iter().all(|&i| home.board.items[i].pinned);
            (group, ids, pinned)
        };
        let action = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let add = |id, label: &str| {
                AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
            };
            if let Target::Tile(_) = target {
                add(1, "Open in new tab");
            }
            if !ids.is_empty() {
                add(
                    2,
                    if pinned {
                        "Move to Later"
                    } else {
                        "Pin to Home"
                    },
                );
                if ids.len() > 1 && group.is_none() {
                    add(3, "Group selected sites\tCtrl+G");
                }
                if let Some(g) = &group {
                    add(
                        4,
                        if g.closed {
                            "Expand group"
                        } else {
                            "Collapse group"
                        },
                    );
                    add(5, "Rename group…");
                    add(6, "Ungroup");
                    if ids.len() == 1 {
                        add(7, "Move out of group");
                    }
                }
                add(
                    8,
                    if ids.len() == 1 {
                        "Remove from Home"
                    } else {
                        "Remove selected sites"
                    },
                );
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            add(9, "Reset view");
            add(10, "Fit all sites");
            if target == Target::Empty && self.home.borrow().board.items.iter().any(|t| !t.pinned) {
                add(12, "Clear Later…");
            }
            add(11, "Home settings…");
            let mut pos = POINT {
                x: p.x as i32,
                y: p.y as i32,
            };
            ClientToScreen(self.hwnd, &mut pos);
            let result = TrackPopupMenu(
                menu,
                TPM_NONOTIFY | TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            result
        };
        match action {
            1 => {
                if let Target::Tile(i) = target {
                    self.open_tile(i, true)
                }
            }
            2 => {
                self.change(|b| {
                    for &i in &ids {
                        b.items[i].pinned = !pinned
                    }
                });
            }
            3 => self.group_selection(),
            4..=6 => {
                if let Some(g) = group {
                    match action {
                        4 => {
                            self.change(|b| b.toggle(g.id));
                        }
                        5 => self.edit_home(Editor::Rename(g.id), &g.name),
                        _ => {
                            self.change(|b| b.ungroup(&b.members(g.id)));
                        }
                    }
                }
            }
            7 => {
                self.change(|b| b.ungroup(&ids));
            }
            8 => self.remove_home(&ids),
            9 => {
                self.change(|b| b.camera = Camera::default());
            }
            10 => self.fit_sites(),
            11 => self.open_settings("general"),
            12 => {
                let later: Vec<_> = self
                    .home
                    .borrow()
                    .board
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| (!t.pinned).then_some(i))
                    .collect();
                self.confirm_remove(&later,&format!("Clear Later? This removes {} unpinned sites from Home. Pinned sites will stay.",later.len()));
            }
            _ => {}
        }
    }
    pub(super) fn remove_home(&self, ids: &[usize]) {
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let prompt = if count == 1 {
            "Remove this site from Home?".to_owned()
        } else {
            format!("Remove {count} saved sites from Home?")
        };
        self.confirm_remove(ids, &prompt);
    }
    fn confirm_remove(&self, ids: &[usize], prompt: &str) {
        if unsafe {
            MessageBoxW(
                self.hwnd,
                wide(prompt).as_ptr(),
                w!("Sub Search"),
                MB_YESNO | MB_DEFBUTTON2,
            )
        } == IDYES
        {
            self.change(|b| b.remove(ids));
        }
    }
    pub(super) fn home_key(&self, key: u16) -> bool {
        if !self.on_home() {
            return false;
        }
        if self.home.borrow().drag.is_some() && key != VK_ESCAPE {
            return matches!(key, VK_DELETE | VK_G);
        }
        match key {
            VK_DELETE => {
                let ids = self.home.borrow().selected.clone();
                self.remove_home(&ids);
            }
            VK_G if unsafe { GetKeyState(VK_CONTROL.into()) < 0 } => self.group_selection(),
            VK_ESCAPE
                if self.home.borrow().drag.is_some() || !self.home.borrow().selected.is_empty() =>
            {
                self.reset_home_input();
                self.redraw_body();
            }
            _ => return false,
        }
        true
    }
    fn fit_sites(&self) {
        let stage = self.stage();
        let width = if self.home_search() {
            stage.search().w as f32 / (2. * stage.scale)
        } else {
            0.
        };
        self.change(|b| b.fit(stage.half(), width));
    }
}

#[cfg(test)]
impl Frame {
    pub(super) fn test_home(&self) {
        let s = self.stage();
        let c = s.centre();
        assert!(self.on_home());
        assert!(self.mouse_home(WM_LBUTTONDOWN, c));
        assert_eq!(self.editor.get(), Editor::Search);
        assert_eq!(unsafe { GetFocus() }, self.edit);
        self.address();
        assert_eq!(self.editor.get(), Editor::Address);
        self.dismiss_edit();
        assert!(self.change(|board| {
            for (i, x) in [-215., 180., 330.].into_iter().enumerate() {
                board
                    .save(
                        &format!("https://example.org/{i}"),
                        "Sample",
                        String::new(),
                        false,
                        s.half(),
                    )
                    .unwrap();
                board.items[i].at = Point::new(x, -120.);
            }
        }));
        let screen = |x, y| c + Point::new(x, y) * s.scale;
        let move_to = |a, b| {
            assert!(self.mouse_home(WM_LBUTTONDOWN, a));
            assert!(self.mouse_home(WM_MOUSEMOVE, b));
            assert!(self.mouse_home(WM_LBUTTONUP, b));
            self.home.borrow_mut().tween = None;
        };
        move_to(screen(-215., -120.), screen(-340., 90.));
        assert_eq!(self.home.borrow().board.items[0].at, Point::new(-340., 90.));
        move_to(screen(180., -120.), screen(330., -120.));
        let id = self.home.borrow().board.items[1].group.unwrap();
        self.edit_home(Editor::Rename(id), "Notes");
        self.submit();
        assert_eq!(self.home.borrow().board.groups[0].name, "Notes");
        self.change(|b| b.toggle(id));
        assert_eq!(self.home.borrow().unit(1), vec![1, 2]);
        self.drop_home(
            s,
            screen(570., 240.),
            Gesture {
                from: screen(-560., -240.),
                to: screen(570., 240.),
                kind: Target::Empty,
                ids: vec![],
                dragged: true,
                box_select: true,
            },
        );
        assert_eq!(self.home.borrow().selected, vec![0, 1, 2]);
        self.group_selection();
        assert_eq!(self.home.borrow().board.groups.len(), 1);
        assert!(
            self.home
                .borrow()
                .board
                .items
                .iter()
                .all(|c| c.group.is_some())
        );
        self.home_zoom(screen(120., 110.), 1.5);
        assert_eq!(self.home.borrow().board.camera.zoom, 1.5);
        assert_eq!(self.home_hit(c), Target::Search);
        let area = s.ai_mode();
        let (x, y) = area.centre();
        assert_eq!(self.home_hit(Point::new(x, y)), Target::AiMode);
        assert!(area.x > s.search().x && area.x + area.w < s.search().x + s.search().w);
        assert!(self.env.borrow().is_none());
    }
}
