//! Native tab strip within the existing caption.
use crate::glass::{Area, Layout, MIN, rounded};
use std::rc::Rc;
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke,
    Transform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Home,
    Tab(usize),
    Save(usize),
    Snooze(usize),
    Close(usize),
    Add,
    Prev,
    Next,
}

#[derive(Clone)]
pub struct Strip {
    pub first: usize,
    pub last: usize,
    count: usize,
    active: usize,
    scale: f32,
    home: Area,
    prev: Area,
    next: Area,
    add: Area,
    close: i32,
    rects: Vec<Area>,
    sleeping: Vec<bool>,
}

impl Strip {
    pub fn new(l: Layout, count: usize, active: usize, first: usize) -> Self {
        Self::new_with_snooze(l, count, active, first, &[])
    }

    pub fn new_with_snooze(
        l: Layout,
        count: usize,
        active: usize,
        first: usize,
        snoozed: &[bool],
    ) -> Self {
        let px = |n: f32| (n * l.scale).round() as i32;
        let cell = |x, w| Area::new(x, 0, w, l.address.y);
        let home = cell(0, l.buttons[0].w);
        let add_w = px(26.);
        let sleep_w = px(32.).max(1);
        let min_w = px(88.).max(1);
        let max_w = px(180.).max(1);
        let is_sleep = |i: usize| snoozed.get(i).copied().unwrap_or(false);
        let base_room = (l.buttons[MIN].x - px(48.) - home.w - add_w).max(sleep_w);
        let total_min: i32 = (0..count)
            .map(|i| if is_sleep(i) { sleep_w } else { min_w })
            .sum();
        let overflow = total_min > base_room;
        let arrow = if overflow { px(20.) } else { 0 };
        let room = (base_room - 2 * arrow).max(sleep_w);
        let active = active.min(count.saturating_sub(1));

        // Pick a contiguous visible window starting from `first` while guaranteeing `active` is visible.
        let mut start = first.min(active);
        let mut end = start;
        let cost = |i: usize| if is_sleep(i) { sleep_w } else { min_w };
        if count > 0 {
            let mut used = cost(start);
            while end + 1 < count && used + cost(end + 1) <= room {
                end += 1;
                used += cost(end);
            }
            // If `active` fell off the right edge, slide `start` forward until `active` fits.
            while end < active && end + 1 < count {
                end += 1;
                used += cost(end);
                while used > room && start < active {
                    used -= cost(start);
                    start += 1;
                }
            }
            // Fill any leftover space on the left.
            while start > 0 && used + cost(start - 1) <= room {
                start -= 1;
                used += cost(start);
            }
        }
        let visible = if count == 0 { 0 } else { end - start + 1 };
        let sleep_count = (start..start + visible).filter(|&i| is_sleep(i)).count() as i32;
        let awake_count = (visible as i32 - sleep_count).max(0);
        let awake_room = (room - sleep_count * sleep_w).max(0);
        let awake_w = if awake_count > 0 {
            (awake_room / awake_count).min(max_w).max(1)
        } else {
            min_w
        };

        let prev = cell(home.w, arrow);
        let mut x = prev.x + prev.w;
        let mut rects = Vec::with_capacity(visible);
        let mut sleeping = Vec::with_capacity(visible);
        for i in start..start + visible {
            let sl = is_sleep(i);
            let w = if sl { sleep_w } else { awake_w };
            rects.push(cell(x, w));
            sleeping.push(sl);
            x += w;
        }
        let next = cell(x, arrow);
        let add = cell(next.x + arrow, add_w);
        Self {
            first: start,
            last: if count == 0 { 0 } else { start + visible - 1 },
            count,
            active,
            scale: l.scale,
            home,
            prev,
            next,
            add,
            close: px(20.),
            rects,
            sleeping,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if y < 0 || y >= self.home.h || x < 0 || x >= self.add.x + self.add.w {
            return None;
        }
        if x < self.home.w {
            return Some(Hit::Home);
        }
        if x < self.prev.x + self.prev.w {
            return (self.first > 0).then_some(Hit::Prev);
        }
        if x >= self.add.x {
            return Some(Hit::Add);
        }
        if x >= self.next.x {
            return (self.last + 1 < self.count).then_some(Hit::Next);
        }
        for (slot, rect) in self.rects.iter().enumerate() {
            if x >= rect.x && x < rect.x + rect.w {
                let i = self.first + slot;
                if self.sleeping.get(slot).copied().unwrap_or(false) {
                    return Some(Hit::Tab(i));
                }
                let local = x - rect.x;
                if local < self.close {
                    return Some(Hit::Save(i));
                } else if local >= rect.w - self.close {
                    return Some(Hit::Close(i));
                } else if rect.w >= 3 * self.close && local >= rect.w - 2 * self.close {
                    return Some(Hit::Snooze(i));
                } else {
                    return Some(Hit::Tab(i));
                }
            }
        }
        None
    }

    /// An unavailable save button leaves its full area available for dragging.
    pub fn hit_for(&self, x: i32, y: i32, can_save: impl Fn(usize) -> bool) -> Option<Hit> {
        match self.hit(x, y) {
            Some(Hit::Save(i)) if !can_save(i) => Some(Hit::Tab(i)),
            hit => hit,
        }
    }

    fn tab(&self, i: usize) -> Area {
        self.rects[i - self.first]
    }

    fn label<'a>(&self, i: usize, title: &'a str, leading_icon: bool) -> (Area, &'a str) {
        let tab = self.tab(i);
        let left = if leading_icon {
            self.close
        } else {
            (8. * self.scale).round() as i32
        };
        let right = if tab.w >= 3 * self.close {
            2 * self.close
        } else {
            self.close
        };
        let area = Area::new(
            tab.x + left,
            tab.y,
            (tab.w - left - right).max(0),
            tab.h,
        );
        // Bound the UTF-16 conversion even for a maliciously long document
        // title. GDI adds the ellipsis at the actual available width.
        (area, &title[..title.floor_char_boundary(1024)])
    }

    /// Paint inside the selectable body and return the space left for text.
    /// Snoozed tabs collapse to only their centered favicon (or moon icon).
    fn paint_tab_icon<T>(
        &self,
        pix: &mut Pixmap,
        area: Area,
        tab: &crate::tabs::Tab<T>,
        lookup_icon: &impl Fn(&str) -> Option<Rc<Pixmap>>,
        dim: bool,
    ) -> Option<Area> {
        // During navigation the URL may still belong to the previous document.
        if tab.loading && !dim {
            if let Some(dot) = PathBuilder::from_circle(
                area.x as f32 - self.close as f32 / 2.,
                area.centre().1,
                2.25 * self.scale,
            ) {
                let mut paint = Paint::default();
                paint.set_color_rgba8(153, 211, 242, 238);
                pix.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
            }
            return Some(area);
        }
        if !dim && (tab.section.is_some() || tab.url == crate::navigation::HOME) {
            return Some(area);
        }
        let Some(logo) = lookup_icon(&tab.url) else {
            return if dim {
                None
            } else {
                Some(area)
            };
        };

        let px = |n: f32| (n * self.scale).round() as i32;
        let size = px(16.);
        let offset = px(2.) + size + px(5.);
        // Center the logo when collapsed (snoozed) or too tight for text.
        let compact = dim || area.w - offset < px(24.);
        let x = area.x + if compact { (area.w - size) / 2 } else { px(2.) };
        let y = area.y + (area.h - size) / 2;
        let scale = size as f32 / logo.width() as f32;
        let paint = PixmapPaint {
            opacity: if dim { 0.72 } else { 1. },
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        pix.draw_pixmap(
            0,
            0,
            Pixmap::as_ref(&logo),
            &paint,
            Transform::from_row(scale, 0., 0., scale, x as f32, y as f32),
            None,
        );
        (!compact).then(|| Area::new(area.x + offset, area.y, (area.w - offset).max(0), area.h))
    }

    #[cfg(windows)]
    pub fn paint<T>(
        &self,
        pix: &mut Pixmap,
        font: windows_sys::Win32::Graphics::Gdi::HFONT,
        tabs: &[crate::tabs::Tab<T>],
        hover: Option<Hit>,
        lookup_icon: impl Fn(&str) -> Option<Rc<Pixmap>>,
        snoozed: impl Fn(usize) -> bool,
    ) {
        use std::cell::RefCell;
        use windows_sys::Win32::Graphics::Gdi::HFONT;

        #[derive(Default)]
        struct Mask {
            font: HFONT,
            size: (i32, i32),
            title: String,
            coverage: Vec<u8>,
            can_save: bool,
        }
        thread_local! {
            static MASKS: RefCell<Vec<Mask>> = const { RefCell::new(Vec::new()) };
        }
        MASKS.with_borrow_mut(|masks| {
            let end = tabs.len().min(self.count).min(self.last + 1);
            masks.resize_with(end.saturating_sub(self.first), Mask::default);
            for (slot, mask) in masks.iter_mut().enumerate() {
                mask.can_save = tabs[self.first + slot].can_save();
            }
            self.controls(
                pix,
                hover,
                |i| masks.get(i - self.first).is_some_and(|m| m.can_save),
                &snoozed,
            );
            for (slot, mask) in masks.iter_mut().enumerate() {
                let i = self.first + slot;
                let tab = &tabs[i];
                let sleeping = snoozed(i);
                if sleeping {
                    let body = self.tab(i);
                    let drew_icon = if let Some(logo) = lookup_icon(&tab.url) {
                        self.paint_tab_icon(pix, body, tab, &|_| Some(logo.clone()), true)
                            .is_none()
                    } else {
                        false
                    };
                    if !drew_icon {
                        let initial = tab
                            .title
                            .chars()
                            .find(|c| c.is_alphanumeric())
                            .map(|c| c.to_ascii_uppercase().to_string())
                            .unwrap_or_else(|| "•".into());
                        let text_area = body.inset((4. * self.scale).round() as i32, 0);
                        let cov = crate::desktop::label_mask(
                            font,
                            text_area.w.max(1),
                            text_area.h.max(1),
                            &initial,
                        );
                        crate::glass::paint_label(pix, text_area, &cov, 170);
                    }
                    // Consistent subtle sleeping indicator dot on the top-right corner.
                    let r = 2.4 * self.scale;
                    if let Some(dot) = PathBuilder::from_circle(
                        (body.x + body.w) as f32 - (5.5 * self.scale),
                        body.y as f32 + (7.5 * self.scale),
                        r,
                    ) {
                        let mut p = Paint::default();
                        p.set_color_rgba8(153, 211, 242, 220);
                        pix.fill_path(&dot, &p, FillRule::Winding, Transform::identity(), None);
                    }
                    continue;
                }
                let (area, title) = self.label(i, &tab.title, tab.loading || mask.can_save);
                let Some(area) = self.paint_tab_icon(pix, area, tab, &lookup_icon, false)
                else {
                    continue;
                };
                if area.w <= 0 {
                    continue;
                }
                let size = (area.w, area.h);
                if mask.font != font || mask.size != size || mask.title != title {
                    mask.font = font;
                    mask.size = size;
                    title.clone_into(&mut mask.title);
                    mask.coverage = crate::desktop::label_mask(font, area.w, area.h, title);
                }
                let opacity = if i != self.active { 211 } else { 250 };
                crate::glass::paint_label(pix, area, &mask.coverage, opacity);
            }
        });
    }

    fn controls(
        &self,
        pix: &mut Pixmap,
        hover: Option<Hit>,
        can_save: impl Fn(usize) -> bool,
        snoozed: impl Fn(usize) -> bool,
    ) {
        let s = self.scale;
        for (hit, area, enabled) in [
            (Hit::Home, self.home, true),
            (Hit::Prev, self.prev, self.first > 0),
            (Hit::Next, self.next, self.last + 1 < self.count),
            (Hit::Add, self.add, true),
        ] {
            if area.w != 0 {
                icon(
                    pix,
                    area,
                    s,
                    hit,
                    hover == Some(hit),
                    if enabled { 222 } else { 80 },
                );
            }
        }
        for i in self.first..self.count.min(self.last + 1) {
            let tab = self.tab(i);
            let active = i == self.active;
            let sleeping = snoozed(i);
            let hot = hover == Some(Hit::Tab(i));
            if active || hot || sleeping {
                let alpha = if active {
                    32
                } else if hot {
                    20
                } else {
                    12
                };
                let area = tab.inset((2. * s).round() as i32, (4. * s).round() as i32);
                rounded(pix, area, 0., [216, 232, 248, alpha]);
            }
            if sleeping {
                continue;
            }
            let opacity = if active || hot { 215 } else { 154 };
            if can_save(i) {
                let save = Area::new(tab.x, 0, self.close, tab.h);
                let hit = Hit::Save(i);
                icon(pix, save, s, hit, hover == Some(hit), opacity);
            }
            if tab.w >= 3 * self.close {
                let snooze = Area::new(tab.x + tab.w - 2 * self.close, 0, self.close, tab.h);
                let hit = Hit::Snooze(i);
                icon(pix, snooze, s, hit, hover == Some(hit), opacity);
            }
            let close = Area::new(tab.x + tab.w - self.close, 0, self.close, tab.h);
            let hit = Hit::Close(i);
            icon(pix, close, s, hit, hover == Some(hit), opacity);
        }
    }
}

fn icon(pix: &mut Pixmap, area: Area, s: f32, kind: Hit, hot: bool, opacity: u8) {
    let (x, y) = area.centre();
    let mut paint = Paint::default();
    let mut path = PathBuilder::new();
    if hot {
        let small = matches!(kind, Hit::Save(_) | Hit::Snooze(_) | Hit::Close(_));
        let size = ((if small { 18. } else { 22. }) * s).round() as i32;
        let target = area.inset((area.w - size) / 2, (area.h - size) / 2);
        rounded(pix, target, 0., [228, 243, 255, 25]);
    }
    let mut line = |points: &[(f32, f32)]| {
        path.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            path.line_to(x, y);
        }
    };
    match kind {
        Hit::Home => {
            line(&[(-7., 0.), (0., -6.), (7., 0.)]);
            line(&[
                (-5., -1.),
                (-5., 5.),
                (-1.5, 5.),
                (-1.5, 1.),
                (1.5, 1.),
                (1.5, 5.),
                (5., 5.),
                (5., -1.),
            ]);
        }
        Hit::Add => {
            line(&[(-5., 0.), (5., 0.)]);
            line(&[(0., -5.), (0., 5.)]);
        }
        Hit::Snooze(_) => {
            line(&[(2.0, -3.6), (4.9, -3.6), (2.0, -0.7), (4.9, -0.7)]);
            path.move_to(0.4, -4.4);
            path.cubic_to(-3.2, -4.4, -5.2, -1.5, -4.6, 1.9);
            path.cubic_to(-4.0, 4.6, -1.0, 5.8, 1.9, 4.4);
            path.cubic_to(-0.6, 4.0, -2.3, 1.9, -1.8, -0.7);
            path.cubic_to(-1.5, -2.4, -0.5, -3.6, 0.4, -4.4);
            path.close();
        }
        Hit::Prev | Hit::Next => {
            let d = if kind == Hit::Prev { 2. } else { -2. };
            line(&[(d, -4.), (-d, 0.), (d, 4.)]);
        }
        Hit::Close(_) => {
            line(&[(-3.3, -3.3), (3.3, 3.3)]);
            line(&[(-3.3, 3.3), (3.3, -3.3)]);
        }
        Hit::Save(_) => {
            line(&[(-3.5, -5.), (3.5, -5.), (3.5, 5.), (0., 2.5), (-3.5, 5.)]);
            path.close();
        }
        Hit::Tab(_) => return,
    }
    if let Some(path) = path.finish() {
        let stroke = Stroke {
            width: 1.2,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        paint.set_color_rgba8(250, 253, 255, if hot { 255 } else { opacity });
        pix.stroke_path(
            &path,
            &paint,
            &stroke,
            Transform::from_row(s, 0., 0., s, x, y),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Hit::*;

    fn targets(l: Layout, s: &Strip) -> Vec<Hit> {
        let mut row: Vec<_> = (0..l.width)
            .filter_map(|x| s.hit(x, l.address.y / 2))
            .collect();
        row.dedup();
        row
    }

    #[test]
    fn every_visible_tab_can_be_saved_selected_and_closed() {
        let l = Layout::new(1200, 96, true);
        let s = Strip::new(l, 3, 1, 9);
        assert_eq!(
            targets(l, &s),
            [
                Home,
                Save(0),
                Tab(0),
                Snooze(0),
                Close(0),
                Save(1),
                Tab(1),
                Snooze(1),
                Close(1),
                Save(2),
                Tab(2),
                Snooze(2),
                Close(2),
                Add,
            ]
        );
        assert_eq!((s.first, s.last), (0, 2));
    }

    #[test]
    fn unavailable_save_targets_remain_draggable() {
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 0, 0);
        for x in [88, 228] {
            assert_eq!(
                s.hit_for(x, 14, |_| false),
                Some(Tab(usize::from(x == 228)))
            );
        }
        assert_eq!(s.hit_for(52, 14, |_| false), Some(Tab(0)));
        assert_eq!(s.hit_for(52, 14, |i| i == 0), Some(Save(0)));
        assert_eq!(s.hit_for(230, 14, |i| i == 0), Some(Tab(1)));
        assert_eq!(s.hit_for(190, 14, |_| false), Some(Snooze(0)));
        assert_eq!(s.hit_for(210, 14, |_| false), Some(Close(0)));
    }

    #[test]
    fn active_tab_is_a_low_contrast_fill_without_a_rim() {
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 0, 0);
        let mut pix = Pixmap::new(l.width as u32, l.height as u32).unwrap();
        s.controls(&mut pix, None, |_| false, |_| false);
        let alpha = |y: usize| pix.pixels()[y * l.width as usize + 110].alpha();
        assert!((1..=48).contains(&alpha(14)));
        for y in 0..28 {
            assert!(alpha(y) <= alpha(14));
        }
        assert_eq!((alpha(0), alpha(27)), (0, 0));
    }

    #[test]
    fn loading_and_long_unicode_titles_leave_the_close_target_clear() {
        let l = Layout::new(480, 96, true);
        let s = Strip::new(l, 11, 9, 6);
        let title = "水".repeat(10_000);
        let (text, bounded) = s.label(9, &title, false);
        let (loading, _) = s.label(9, &title, true);
        assert!(bounded.len() < title.len() && !bounded.is_empty() && title.starts_with(bounded));
        assert!(loading.x > text.x);
        for a in [text, loading] {
            assert!(a.w > 32);
            assert_eq!(s.hit_for(a.x, a.y, |_| false), Some(Tab(9)));
            assert_eq!(s.hit(a.x + a.w - 1, a.y + a.h - 1), Some(Tab(9)));
        }
    }

    #[test]
    fn favicon_pixels_select_the_tab_and_leave_room_for_the_title_or_center() {
        let mut logo = Pixmap::new(32, 32).unwrap();
        logo.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let logo = Rc::new(logo);
        let mut deck = crate::tabs::Deck::<()>::default();
        deck.add("https://example.org/", None);
        deck.current_mut().web = Some(());
        let page = deck.current();
        let lookup = |url: &str| (url == "https://example.org/").then(|| logo.clone());
        for dpi in [96, 110, 120, 144, 192, 288] {
            for (width, count, active) in [(480, 60, 30), (980, 2, 1)] {
                let l = Layout::new(width * dpi / 96, dpi as u32, true);
                let s = Strip::new(l, count, active, 0);
                let mut pix = Pixmap::new(l.width as u32, l.address.y as u32).unwrap();
                s.controls(&mut pix, None, |_| true, |_| false);
                let (body, _) = s.label(active, "Example", page.can_save());
                let compact = (body.w - (2. * s.scale).round() as i32
                    - (16. * s.scale).round() as i32
                    - (5. * s.scale).round() as i32)
                    < (30. * s.scale).round() as i32;
                let title = s.paint_tab_icon(&mut pix, body, page, &lookup, false);
                let mut left = l.width;
                let mut right = 0;
                for (n, p) in pix.pixels().iter().enumerate() {
                    if p.red() < 245 || p.green() > 10 {
                        continue;
                    }
                    let (x, y) = (n as i32 % l.width, n as i32 / l.width);
                    assert_eq!(s.hit(x, y), Some(Tab(active)));
                    left = left.min(x);
                    right = right.max(x + 1);
                }
                assert!(right - left >= 14 * dpi / 96, "missing or tiny favicon");
                assert_eq!(s.hit(left - 1, body.h / 2), Some(Tab(active)));
                assert_eq!(s.hit(right, body.h / 2), Some(Tab(active)));
                if compact {
                    assert!(title.is_none());
                    assert!((left + right - 2 * body.x - body.w).abs() <= 1);
                } else {
                    let text = title.unwrap();
                    assert!(text.x > right && text.w > 32);
                    assert_eq!(text.x + text.w, body.x + body.w);
                }
            }
        }
    }

    #[test]
    fn missing_icon_keeps_full_title_and_navigation_replaces_previous_icon_with_dot() {
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 1, 0);
        let mut pix = Pixmap::new(l.width as u32, l.address.y as u32).unwrap();
        let mut deck = crate::tabs::Deck::<()>::default();
        deck.add("https://example.org/", None);
        deck.current_mut().web = Some(());
        let (area, _) = s.label(1, "Example", true);
        assert_eq!(
            s.paint_tab_icon(&mut pix, area, deck.current(), &|_| None, false),
            Some(area)
        );
        assert!(pix.pixels().iter().all(|p| p.alpha() == 0));
        deck.current_mut().loading = true;
        let no_lookup = |_: &str| panic!("old document URL during navigation");
        assert_eq!(
            s.paint_tab_icon(&mut pix, area, deck.current(), &no_lookup, false),
            Some(area)
        );
        assert!(pix.pixels().iter().any(|p| p.blue() > 150));
    }

    #[test]
    fn overflow_keeps_active_visible_and_only_enables_valid_arrows() {
        let l = Layout::new(480, 96, true);
        let start = Strip::new(l, 50, 0, 40);
        let middle = Strip::new(l, 50, 24, 0);
        let end = Strip::new(l, 50, 49, 0);
        assert_eq!(start.first, 0);
        assert_eq!(middle.last, 24);
        assert_eq!(end.last, 49);
        for (s, prev, next, active) in [
            (&start, false, true, 0),
            (&middle, true, true, 24),
            (&end, true, false, 49),
        ] {
            let row = targets(l, s);
            assert!(row.contains(&Tab(active)) && row.contains(&Close(active)));
            assert_eq!(row.contains(&Prev), prev);
            assert_eq!(row.contains(&Next), next);
            assert!(row.contains(&Home) && row.contains(&Add));
        }
        let back = Strip::new(l, 50, middle.first - 1, middle.first);
        assert_eq!(back.first, middle.first - 1);
    }

    #[test]
    fn leaves_a_drag_region_and_does_not_cover_native_controls_or_navigation() {
        for dpi in [96, 110, 120, 144, 192, 288] {
            for width in [425, 480, 800, 1495] {
                let l = Layout::new(width * dpi / 96, dpi as u32, true);
                let s = Strip::new(l, 100, 80, 73);
                let row = targets(l, &s);
                assert!(row.contains(&Tab(80)) && row.contains(&Close(80)));
                assert!(row.contains(&Add));
                assert!(
                    s.add.x + s.add.w <= l.buttons[MIN].x - (48. * l.scale).round() as i32
                );
                let drag = l.buttons[MIN].x - (36. * l.scale).round() as i32;
                for x in drag..l.width {
                    assert_eq!(s.hit(x, l.address.y / 2), None);
                }
                for x in 0..l.width {
                    assert_eq!(s.hit(x, l.address.y), None);
                    assert_eq!(s.hit(x, -1), None);
                }
            }
        }
    }

    #[test]
    fn painted_controls_match_click_targets_without_spilling_past_caption() {
        for dpi in [96, 120, 192] {
            let l = Layout::new(800 * dpi / 96, dpi as u32, true);
            let s = Strip::new(l, 60, 30, 29);
            let mut pix = Pixmap::new(l.width as u32, l.height as u32).unwrap();
            s.controls(&mut pix, Some(Close(29)), |i| i == 29, |_| false);
            let mut painted = Vec::new();
            for (i, p) in pix.pixels().iter().enumerate() {
                if p.alpha() == 0 {
                    continue;
                }
                let x = i as i32 % l.width;
                let y = i as i32 / l.width;
                assert!(x < l.buttons[MIN].x && y < l.address.y);
                if let Some(hit) = s.hit(x, y) {
                    painted.push(hit);
                }
            }
            for hit in [
                Home,
                Prev,
                Next,
                Add,
                Tab(30),
                Save(29),
                Close(29),
                Close(30),
            ] {
                assert!(painted.contains(&hit), "{hit:?} has no visible pixels");
            }
            assert!(!painted.contains(&Tab(29)));
            assert!(!painted.contains(&Save(31)), "disabled action drew an icon");
        }
    }

    #[test]
    fn snooze_button_fits_at_minimum_width_and_keeps_the_drag_region() {
        let l = Layout::new(425, 96, true);
        for count in [1, 3, 40] {
            let s = Strip::new(l, count, count.saturating_sub(1), 0);
            let row = targets(l, &s);
            assert!(row.contains(&Add) && row.contains(&Home));
            assert!(row.contains(&Snooze(count.saturating_sub(1))));
            assert_eq!(row.contains(&Prev) || row.contains(&Next), count > 1);
            assert!(
                s.add.x + s.add.w <= l.buttons[MIN].x - (48. * l.scale).round() as i32,
                "add button must not reach the window buttons"
            );
            for x in s.add.x + s.add.w..l.width {
                assert_eq!(s.hit(x, l.address.y / 2), None, "drag region stays free");
            }
        }
    }

    #[test]
    fn snoozed_tab_collapses_to_logo_only_and_expands_when_awake() {
        let l = Layout::new(1200, 96, true);
        let awake = Strip::new_with_snooze(l, 2, 1, 0, &[false, false]);
        let asleep = Strip::new_with_snooze(l, 2, 1, 0, &[true, false]);
        assert!(asleep.tab(0).w < awake.tab(0).w);
        assert_eq!(asleep.tab(0).w, (32. * asleep.scale).round() as i32);
        // Clicking anywhere on a sleeping tab wakes it (Tab(0)), no Close/Save/Snooze clutter.
        assert_eq!(asleep.hit(asleep.tab(0).x + 2, 14), Some(Tab(0)));
        assert_eq!(asleep.hit(asleep.tab(0).x + asleep.tab(0).w - 2, 14), Some(Tab(0)));
        // The awake neighbor keeps its Snooze button and gets bigger.
        assert!(targets(l, &asleep).contains(&Snooze(1)));
        assert!(asleep.tab(1).w >= awake.tab(1).w);
    }

    #[test]
    fn few_tabs_widen_to_the_cap_and_overflow_shrinks_them() {
        let l = Layout::new(1200, 96, true);
        let few = Strip::new(l, 2, 1, 0);
        assert_eq!(few.tab(1).x - few.tab(0).x, (180. * few.scale).round() as i32);
        let many = Strip::new(l, 60, 30, 29);
        assert!(
            many.tab(30).x - many.tab(29).x < 180 * l.scale as i32,
            "overflowing tabs shrink below the cap"
        );
        assert!(many.tab(30).x - many.tab(29).x >= 2 * many.close);
    }

    #[test]
    fn snoozed_favicons_stay_legible_but_dimmed() {
        let mut logo = Pixmap::new(32, 32).unwrap();
        logo.fill(tiny_skia::Color::from_rgba8(255, 255, 255, 255));
        let logo = Rc::new(logo);
        let mut deck = crate::tabs::Deck::<()>::default();
        deck.add("https://example.org/", None);
        deck.current_mut().web = Some(());
        let page = deck.current();
        let lookup = |url: &str| (url == "https://example.org/").then(|| logo.clone());
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 1, 0);
        let (area, _) = s.label(0, "Example", true);
        let mut awake = Pixmap::new(300, 60).unwrap();
        let mut asleep = Pixmap::new(300, 60).unwrap();
        s.paint_tab_icon(&mut awake, area, page, &lookup, false);
        s.paint_tab_icon(&mut asleep, area, page, &lookup, true);
        let peak = |p: &Pixmap| p.pixels().iter().map(|px| px.alpha()).max().unwrap();
        let (a, z) = (peak(&awake), peak(&asleep));
        assert!(a > 200, "awake favicon stays bright");
        assert!(z > 40 && z < a, "snoozed favicon is dimmed but visible");
    }
}
