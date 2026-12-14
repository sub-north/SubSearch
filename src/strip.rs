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
    Close(usize),
    Add,
    Prev,
    Next,
}

#[derive(Clone, Copy)]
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
    pitch: i32,
    close: i32,
}

impl Strip {
    pub fn new(l: Layout, count: usize, active: usize, first: usize) -> Self {
        let px = |n: f32| (n * l.scale).round() as i32;
        let cell = |x, w| Area::new(x, 0, w, l.address.y);
        let home = cell(0, l.buttons[0].w);
        let add_w = px(30.);
        // Keep a permanent drag target before the window buttons. Both
        // chevron slots stay put while scrolling, even at either end.
        let room = l.buttons[MIN].x - px(48.) - home.w - add_w;
        let min_w = px(84.).max(1);
        let overflow = count > (room / min_w).max(0) as usize;
        let arrow = if overflow { px(24.) } else { 0 };
        let room = room - 2 * arrow;
        let capacity = (room / min_w).max(1) as usize;
        let visible = count.min(capacity);
        let active = active.min(count.saturating_sub(1));
        let first = first.clamp(
            (active + 1).saturating_sub(capacity),
            active.min(count - visible),
        );
        let pitch = (room / visible.max(1) as i32).min(px(192.)).max(1);
        let prev = cell(home.w, arrow);
        let next = cell(home.w + arrow + pitch * visible as i32, arrow);
        let add = cell(next.x + arrow, add_w);
        Self {
            first,
            last: (first + visible).saturating_sub(1),
            count,
            active,
            scale: l.scale,
            home,
            prev,
            next,
            add,
            pitch,
            close: px(24.),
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
        let offset = x - self.prev.x - self.prev.w;
        let i = self.first + (offset / self.pitch) as usize;
        let local = offset % self.pitch;
        if local < self.close {
            Some(Hit::Save(i))
        } else if local >= self.pitch - self.close {
            Some(Hit::Close(i))
        } else {
            Some(Hit::Tab(i))
        }
    }

    /// An unavailable save button leaves its full area available for dragging.
    pub fn hit_for(&self, x: i32, y: i32, can_save: impl Fn(usize) -> bool) -> Option<Hit> {
        match self.hit(x, y) {
            Some(Hit::Save(i)) if !can_save(i) => Some(Hit::Tab(i)),
            hit => hit,
        }
    }

    fn tab(&self, i: usize) -> Area {
        Area::new(
            self.prev.x + self.prev.w + self.pitch * (i - self.first) as i32,
            0,
            self.pitch,
            self.home.h,
        )
    }

    fn label<'a>(&self, i: usize, title: &'a str, leading_icon: bool) -> (Area, &'a str) {
        let tab = self.tab(i);
        let left = if leading_icon {
            self.close
        } else {
            (11. * self.scale).round() as i32
        };
        let area = Area::new(tab.x + left, tab.y, tab.w - left - self.close, tab.h);
        // Bound the UTF-16 conversion even for a maliciously long document
        // title. GDI adds the ellipsis at the actual available width.
        (area, &title[..title.floor_char_boundary(1024)])
    }

    /// Paint inside the selectable body and return the space left for text.
    fn paint_tab_icon<T>(
        &self,
        pix: &mut Pixmap,
        area: Area,
        tab: &crate::tabs::Tab<T>,
        lookup_icon: &impl Fn(&str) -> Option<Rc<Pixmap>>,
    ) -> Option<Area> {
        // During navigation the URL may still belong to the previous document.
        if tab.loading {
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
        if tab.section.is_some() || tab.url == crate::navigation::HOME {
            return Some(area);
        }
        let Some(logo) = lookup_icon(&tab.url) else {
            return Some(area);
        };

        let px = |n: f32| (n * self.scale).round() as i32;
        let size = px(16.);
        let offset = px(2.) + size + px(5.);
        // Center the logo between Save and Close when only an ellipsis would fit.
        let compact = area.w - offset < px(30.);
        let x = area.x + if compact { (area.w - size) / 2 } else { px(2.) };
        let y = area.y + (area.h - size) / 2;
        let scale = size as f32 / logo.width() as f32;
        let paint = PixmapPaint {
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
        (!compact).then(|| Area::new(area.x + offset, area.y, area.w - offset, area.h))
    }

    #[cfg(windows)]
    pub fn paint<T>(
        &self,
        pix: &mut Pixmap,
        font: windows_sys::Win32::Graphics::Gdi::HFONT,
        tabs: &[crate::tabs::Tab<T>],
        hover: Option<Hit>,
        lookup_icon: impl Fn(&str) -> Option<Rc<Pixmap>>,
    ) {
        use std::cell::RefCell;
        use windows_sys::Win32::Graphics::Gdi::HFONT;

        // Only retain the visible labels. Hover changes and selecting a
        // neighbouring tab can reuse their monochrome masks.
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
            // Reuse the same URL validation for the glyph and text offset.
            for (slot, mask) in masks.iter_mut().enumerate() {
                mask.can_save = tabs[self.first + slot].can_save();
            }
            self.controls(pix, hover, |i| {
                masks.get(i - self.first).is_some_and(|m| m.can_save)
            });
            for (slot, mask) in masks.iter_mut().enumerate() {
                let i = self.first + slot;
                let tab = &tabs[i];
                let (area, title) = self.label(i, &tab.title, tab.loading || mask.can_save);
                let Some(area) = self.paint_tab_icon(pix, area, tab, &lookup_icon) else {
                    continue;
                };
                let size = (area.w, area.h);
                if mask.font != font || mask.size != size || mask.title != title {
                    mask.font = font;
                    mask.size = size;
                    title.clone_into(&mut mask.title);
                    mask.coverage = crate::desktop::label_mask(font, area.w, area.h, title);
                }
                crate::glass::paint_label(pix, area, &mask.coverage, i != self.active);
            }
        });
    }

    fn controls(&self, pix: &mut Pixmap, hover: Option<Hit>, can_save: impl Fn(usize) -> bool) {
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
            let hot = hover == Some(Hit::Tab(i));
            if active || hot {
                let alpha = if active { 32 } else { 15 };
                let area = tab.inset((2. * s).round() as i32, (3. * s).round() as i32);
                rounded(pix, area, 8. * s, [216, 232, 248, alpha]);
            }
            let opacity = if active || hot { 215 } else { 154 };
            if can_save(i) {
                let save = Area::new(tab.x, 0, self.close, tab.h);
                let hit = Hit::Save(i);
                icon(pix, save, s, hit, hover == Some(hit), opacity);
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
        let small = matches!(kind, Hit::Save(_) | Hit::Close(_));
        let size = ((if small { 18. } else { 22. }) * s).round() as i32;
        let target = area.inset((area.w - size) / 2, (area.h - size) / 2);
        rounded(pix, target, 6. * s, [228, 243, 255, 25]);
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
                Close(0),
                Save(1),
                Tab(1),
                Close(1),
                Save(2),
                Tab(2),
                Close(2),
                Add
            ]
        );
        assert_eq!((s.first, s.last), (0, 2));
    }

    #[test]
    fn unavailable_save_targets_remain_draggable() {
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 0, 0);
        for x in [88, 280] {
            assert_eq!(
                s.hit_for(x, 14, |_| false),
                Some(Tab(usize::from(x == 280)))
            );
        }
        assert_eq!(s.hit_for(52, 14, |_| false), Some(Tab(0)));
        assert_eq!(s.hit_for(52, 14, |i| i == 0), Some(Save(0)));
        assert_eq!(s.hit_for(244, 14, |i| i == 0), Some(Tab(1)));
        assert_eq!(s.hit_for(220, 14, |_| false), Some(Close(0)));
    }

    #[test]
    fn active_tab_is_a_low_contrast_fill_without_a_rim() {
        let l = Layout::new(980, 96, true);
        let s = Strip::new(l, 2, 0, 0);
        let mut pix = Pixmap::new(l.width as u32, l.height as u32).unwrap();
        s.controls(&mut pix, None, |_| false);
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
            for (width, count, active, compact) in [(480, 60, 30, true), (980, 2, 1, false)] {
                let l = Layout::new(width * dpi / 96, dpi as u32, true);
                let s = Strip::new(l, count, active, 0);
                let mut pix = Pixmap::new(l.width as u32, l.address.y as u32).unwrap();
                s.controls(&mut pix, None, |_| true);
                let (body, _) = s.label(active, "Example", page.can_save());
                let title = s.paint_tab_icon(&mut pix, body, page, &lookup);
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
            s.paint_tab_icon(&mut pix, area, deck.current(), &|_| None),
            Some(area)
        );
        assert!(pix.pixels().iter().all(|p| p.alpha() == 0));
        deck.current_mut().loading = true;
        let no_lookup = |_: &str| panic!("old document URL during navigation");
        assert_eq!(
            s.paint_tab_icon(&mut pix, area, deck.current(), &no_lookup),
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
            s.controls(&mut pix, Some(Close(29)), |i| i == 29);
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
}
