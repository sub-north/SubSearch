//! Toolbar dimensions are in device-independent pixels. The rendered bitmap
//! stores premultiplied alpha for composition by the Windows desktop manager.
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

pub const BACK: usize = 0;
pub const NEXT: usize = 1;
pub const REFRESH: usize = 2;
pub const PREFERENCES: usize = 3;
pub const SHIELD: usize = 4;
pub const DOWNLOADS: usize = 5;
pub const MENU: usize = 6;
pub const MIN: usize = 7;
pub const MAX: usize = 8;
pub const CLOSE: usize = 9;
pub const ADDRESS: usize = 10;
pub const LABELS: [&str; 10] = [
    "Back",
    "Forward",
    "Reload",
    "Settings",
    "Site protection",
    "Downloads",
    "Menu",
    "Minimise",
    "Maximise",
    "Close",
];

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Area {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn centre(self) -> (f32, f32) {
        (
            self.x as f32 + self.w as f32 / 2.,
            self.y as f32 + self.h as f32 / 2.,
        )
    }
    pub fn inset(self, dx: i32, dy: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w - 2 * dx, self.h - 2 * dy)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub buttons: [Area; LABELS.len()],
    pub address: Area,
    pub edit: Area,
    pub radius: i32,
}
impl Layout {
    pub fn font_size(self) -> i32 {
        (14. * self.scale).round() as i32
    }

    pub fn new(w: i32, dpi: u32, rounded: bool) -> Self {
        let scale = dpi as f32 / 96.;
        let px = |v: f32| (v * scale).round() as i32;
        let width = w.max(px(425.));
        let cell = px(40.);
        let cap = px(28.);
        let row = px(36.);
        let title_cell = px(46.);
        let height = px(69.);
        let mut buttons = [Area::default(); LABELS.len()];
        for i in 0..3 {
            buttons[i] = Area::new(i as i32 * cell, cap, cell, row);
            buttons[i + MIN] = Area::new(width - (3 - i as i32) * title_cell, 0, title_cell, cap);
        }
        for i in 0..4 {
            buttons[PREFERENCES + i] = Area::new(width - (4 - i as i32) * cell, cap, cell, row);
        }
        let address = Area::new(3 * cell, cap, width - 7 * cell, row);
        let field = px(21.);
        let edit = Area::new(
            address.x + px(36.),
            cap + (row - field) / 2,
            address.w - px(46.),
            field,
        );
        Self {
            width,
            height,
            scale,
            buttons,
            address,
            edit,
            radius: if rounded { px(10.) } else { 0 },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Solid,
    Acrylic,
    Transparent,
}

#[cfg(test)]
impl Backdrop {
    /// Blank start surface and thin resize margins. BGRA packed for Windows.
    pub fn background(self) -> [u8; 4] {
        match self {
            Self::Acrylic => [16, 7, 1, 48],
            Self::Transparent => [22, 12, 5, 156],
            Self::Solid => [27, 18, 11, 255],
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
pub struct State {
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub focused: Option<usize>,
    pub unshielded: bool,
    pub loading: bool,
    pub maximised: bool,
    pub update_ready: bool,
}

#[cfg(test)]
fn draw(l: Layout, state: State, mode: Backdrop) -> Option<Pixmap> {
    draw_palette(
        l,
        state,
        crate::appearance::Appearance::default().palette(mode),
    )
}

pub fn draw_palette(
    l: Layout,
    state: State,
    [title, navigation, foot]: [[u8; 4]; 3],
) -> Option<Pixmap> {
    let mut out = Pixmap::new(l.width as u32, l.height as u32)?;
    let a = l.address;
    let s = l.scale;
    let px = |v: f32| (v * s).round() as i32;
    let base = a.y + a.h;
    let mut paint = Paint {
        anti_alias: false,
        ..Paint::default()
    };
    // Let the three tints meet directly, keeping the user-selected opacity
    // through each row. Mix in some of the base tint to soften the steps.
    let mut row = |y: i32, h: i32, tint: [u8; 4], weight: u16| {
        let channel =
            |i: usize| ((tint[i] as u16 * weight + navigation[i] as u16 * (4 - weight)) / 4) as u8;
        let (r, g, b) = (channel(0), channel(1), channel(2));
        let grey = (r as u16 + 2 * g as u16 + b as u16) / 4;
        let smoke = |c: u8| ((3 * c as u16 + grey) / 4) as u8;
        paint.set_color_rgba8(smoke(r), smoke(g), smoke(b), tint[3]);
        if let Some(r) = Rect::from_xywh(0., y as f32, l.width as f32, h as f32) {
            out.fill_rect(r, &paint, Transform::identity(), None)
        }
    };
    row(0, a.y, title, 2);
    row(a.y, a.h, navigation, 4);
    row(base, l.height - base, foot, 1);
    if state.focused == Some(ADDRESS) {
        // Match the opaque native text editor exactly, including its margins.
        rounded(&mut out, a.inset(0, px(2.)), 9. * s, [12, 26, 42, 255]);
        let focus = Area::new(a.x + px(9.), base - px(4.), a.w - px(18.), px(2.));
        rounded(&mut out, focus, s, [145, 207, 244, 240]);
    }
    for (i, r) in l.buttons.iter().enumerate() {
        let caption = i >= MIN;
        if state.pressed == Some(i) || state.hovered == Some(i) {
            let colour = match (i, state.pressed == Some(i)) {
                (CLOSE, true) => [223, 86, 99, 135],
                (CLOSE, false) => [238, 102, 111, 85],
                (_, true) => [2, 10, 20, 84],
                (_, false) => [229, 243, 255, 23],
            };
            let target = if caption {
                r.inset(px(8.), px(3.))
            } else {
                r.inset(px(6.), px(5.))
            };
            rounded(&mut out, target, 8. * s, colour);
        }
        if state.focused == Some(i) {
            let mark = Area::new(r.x + r.w / 2 - px(6.), r.y + r.h - px(4.), px(12.), px(2.));
            rounded(&mut out, mark, s, [154, 214, 251, 240]);
        }
        let (x, y) = r.centre();
        let factor = if caption { 0.61 } else { 0.70 };
        glyph(&mut out, i, x, y, s * factor, state);
    }
    let (_, y) = a.centre();
    glyph(&mut out, ADDRESS, a.x as f32 + 18. * s, y, s * 0.68, state);
    Some(out)
}

pub fn rounded(pix: &mut Pixmap, area: Area, _radius: f32, [r, g, b, a]: [u8; 4]) {
    let x = area.x as f32;
    let y = area.y as f32;
    let right = x + area.w as f32;
    let bottom = y + area.h as f32;
    let radius = 0.;
    let mut path = PathBuilder::new();
    path.move_to(x + radius, y);
    path.line_to(right - radius, y);
    path.quad_to(right, y, right, y + radius);
    path.line_to(right, bottom - radius);
    path.quad_to(right, bottom, right - radius, bottom);
    path.line_to(x + radius, bottom);
    path.quad_to(x, bottom, x, bottom - radius);
    path.line_to(x, y + radius);
    path.quad_to(x, y, x + radius, y);
    path.close();
    if let Some(path) = path.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        pix.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

pub fn paint_label(pix: &mut Pixmap, area: Area, coverage: &[u8], opacity: u8) {
    paint_label_mut(&mut pix.as_mut(), area, coverage, opacity);
}

pub fn paint_label_mut(
    pix: &mut tiny_skia::PixmapMut<'_>,
    area: Area,
    coverage: &[u8],
    opacity: u8,
) {
    let (w, h) = (area.w as usize, area.h as usize);
    if coverage.len() != w * h || w == 0 {
        return;
    }
    let stride = pix.width() as usize;
    let pixels = pix.data_mut().as_chunks_mut::<4>().0;
    for (y, mask) in coverage.chunks_exact(w).enumerate() {
        let pos = (area.y as usize + y) * stride + area.x as usize;
        for (dst, coverage) in pixels[pos..pos + w].iter_mut().zip(mask) {
            if *coverage == 0 {
                continue;
            }
            let a = (*coverage as u16) * opacity as u16 / 255;
            for channel in dst {
                *channel = (a + (*channel as u16 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

fn glyph(p: &mut Pixmap, i: usize, x: f32, y: f32, s: f32, state: State) {
    let mut b = PathBuilder::new();
    let mut paint = Paint::default();
    let hot = state.hovered == Some(i) || state.focused == Some(i);
    paint.set_color_rgba8(246, 250, 255, if hot { 255 } else { 225 });
    let transform = Transform::from_row(s, 0., 0., s, x, y);
    let stroke = Stroke {
        width: if (MIN..=CLOSE).contains(&i) {
            1.8
        } else {
            1.75
        },
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let mut line = |points: &[(f32, f32)]| {
        b.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            b.line_to(x, y);
        }
    };
    match i {
        BACK | NEXT => {
            let d = if i == BACK { 1. } else { -1. };
            line(&[(d * 5., -9.), (-d * 5., 0.), (d * 5., 9.)]);
        }
        REFRESH if state.loading => {
            line(&[(-7., -7.), (7., 7.)]);
            line(&[(-7., 7.), (7., -7.)]);
        }
        REFRESH => {
            line(&[(9., -10.), (9., -3.), (2., -3.)]);
            b.move_to(9., -3.);
            b.cubic_to(5., -14., -10., -10., -10., 0.);
            b.cubic_to(-10., 11., 5., 14., 9., 4.);
        }
        PREFERENCES => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                line(&[(7. * a.cos(), 7. * a.sin()), (10. * a.cos(), 10. * a.sin())]);
            }
            b.push_circle(0., 0., 3.);
            b.push_circle(0., 0., 7.);
        }
        SHIELD => {
            if state.unshielded {
                paint.set_color_rgba8(255, 215, 173, 255);
                line(&[(-11., -11.), (11., 11.)]);
            } else {
                line(&[(-4., 0.), (-1., 3.), (5., -3.)]);
            }
            b.move_to(0., -12.);
            b.quad_to(5., -8., 10., -8.);
            b.line_to(10., 1.);
            b.quad_to(10., 7., 0., 12.);
            b.quad_to(-10., 7., -10., 1.);
            b.line_to(-10., -8.);
            b.quad_to(-5., -8., 0., -12.);
        }
        DOWNLOADS => {
            line(&[(0., -11.), (0., 5.)]);
            line(&[(-7., -2.), (0., 5.), (7., -2.)]);
            line(&[(-10., 6.), (-10., 10.), (10., 10.), (10., 6.)]);
        }
        MENU => {
            for cx in [-9., 0., 9.] {
                b.push_circle(cx, 0., 1.95);
            }
        }
        MIN => line(&[(-8., 0.), (8., 0.)]),
        MAX if state.maximised => {
            line(&[(-7., -4.), (4., -4.), (4., 7.), (-7., 7.), (-7., -4.)]);
            line(&[(-4., -5.), (-4., -7.), (7., -7.), (7., 4.), (5., 4.)]);
        }
        MAX => line(&[(-8., -8.), (8., -8.), (8., 8.), (-8., 8.), (-8., -8.)]),
        CLOSE => {
            line(&[(-8., -8.), (8., 8.)]);
            line(&[(-8., 8.), (8., -8.)]);
        }
        _ => {
            line(&[(4., 4.), (10., 10.)]);
            b.push_circle(-2., -2., 7.6);
        }
    }
    if let Some(path) = b.finish() {
        if i == MENU {
            p.fill_path(&path, &paint, tiny_skia::FillRule::Winding, transform, None);
            if state.update_ready
                && let Some(dot) = tiny_skia::PathBuilder::from_circle(11., -9., 4.5)
            {
                paint.set_color_rgba8(108, 235, 205, 255);
                p.fill_path(&dot, &paint, tiny_skia::FillRule::Winding, transform, None);
            }
        } else {
            p.stroke_path(&path, &paint, &stroke, transform, None)
        }
    }
}

#[test]
fn hover_and_press_feedback_stay_inside_each_control() {
    let l = Layout::new(980, 96, true);
    let neutral = draw(l, State::default(), Backdrop::Solid).unwrap();
    for (id, a) in l.buttons.into_iter().enumerate() {
        for pressed in [false, true] {
            let state = State {
                hovered: Some(id),
                pressed: pressed.then_some(id),
                ..Default::default()
            };
            let hot = draw(l, state, Backdrop::Solid).unwrap();
            let mut changed = 0;
            for y in a.y..a.y + a.h {
                for x in a.x..a.x + a.w {
                    let p = (y * l.width + x) as usize;
                    if hot.pixels()[p] != neutral.pixels()[p] {
                        assert!(
                            x >= a.x + 2 && x < a.x + a.w - 2 && y >= a.y + 2 && y < a.y + a.h - 2,
                            "feedback reached cell edge for control {id}"
                        );
                        changed += 1;
                    }
                }
            }
            assert!(changed > 40);
        }
    }
}

#[test]
fn attached_rows_have_no_bright_rules_or_bevels() {
    let l = Layout::new(980, 96, true);
    let pix = draw(l, State::default(), Backdrop::Solid).unwrap();
    let blue = |x: usize, y: usize| pix.pixels()[y * l.width as usize + x].blue();
    for y in 1..l.height as usize {
        assert!(blue(500, y).abs_diff(blue(500, y - 1)) < 18);
    }
    assert_ne!(blue(500, 14), blue(500, 46));
    assert_ne!(blue(500, 46), blue(500, 66));
    for x in [l.address.x, l.buttons[SHIELD].x] {
        assert!(blue(x as usize, 46).abs_diff(blue(500, 46)) < 12);
    }
}

#[test]
fn header_fits_at_supported_sizes() {
    for dpi in [96, 120, 144, 192, 288] {
        for width in [480, 800, 1495, 2560] {
            let l = Layout::new(width * dpi / 96, dpi as u32, true);
            assert!(l.edit.w > 100);
            assert!(l.font_size() <= l.edit.h);
            assert!(l.buttons[REFRESH].x + l.buttons[REFRESH].w == l.address.x);
            assert!(l.edit.x + l.edit.w < l.buttons[SHIELD].x);
            assert!(l.buttons[CLOSE].x + l.buttons[CLOSE].w <= l.width);
            assert!(l.edit.y > l.address.y && l.edit.y + l.edit.h < l.address.y + l.address.h);
        }
    }
    let l = Layout::new(1495, 96, false);
    assert_eq!(l.radius, 0);
    assert_eq!(l.buttons.len(), LABELS.len());
    for width in [480, 800, 1299, 1300, 1495, 3840] {
        let layout = Layout::new(width, 96, true);
        assert_eq!(
            (layout.height, layout.font_size(), layout.buttons[0].w),
            (69, 14, 40)
        );
        assert_eq!(layout.radius, 10);
    }
}

#[test]
fn glass_and_fallback_alpha() {
    let layout = Layout::new(1495, 96, true);
    for mode in [Backdrop::Solid, Backdrop::Acrylic, Backdrop::Transparent] {
        let map = draw(layout, State::default(), mode).unwrap();
        let pixels = map.data().as_chunks::<4>().0;
        assert!(pixels.iter().all(|p| p[..3].iter().all(|&v| v <= p[3])));
        assert_eq!(mode.background()[3] == 255, mode == Backdrop::Solid);
        for y in [12, 45, 66] {
            let sample = pixels[y * 1495 + 705];
            assert_eq!(sample[3] == 255, mode != Backdrop::Acrylic);
            assert!(sample[3] > 0);
            // Changing window width or position must not inject painted reflections.
            assert_eq!(sample, pixels[y * 1495 + 200]);
        }
        assert!(pixels.iter().any(|p| p[3] > 230));
    }
}

#[test]
fn label_preserves_transparency_outside_glyphs() {
    let l = Layout::new(800, 96, true);
    let mut pix = draw(l, State::default(), Backdrop::Acrylic).unwrap();
    let offset = (l.edit.y * l.width + l.edit.x) as usize;
    let mut mask = vec![0; (l.edit.w * l.edit.h) as usize];
    let original = pix.data().as_chunks::<4>().0[offset + 1];
    mask[0] = 255;
    paint_label(&mut pix, l.edit, &mask, 211);
    let data = pix.data().as_chunks::<4>().0;
    assert!(data[offset][3] > 210);
    assert_eq!(data[offset + 1], original);
}

#[test]
fn label_opacity_dims_snoozed_tabs() {
    let mut dim = Pixmap::new(80, 24).unwrap();
    let mut bright = Pixmap::new(80, 24).unwrap();
    let area = Area::new(4, 4, 72, 16);
    let mut mask = vec![0u8; (area.w * area.h) as usize];
    mask[0] = 255;
    paint_label(&mut dim, area, &mask, 122);
    paint_label(&mut bright, area, &mask, 250);
    let peak = |p: &Pixmap| p.data().as_chunks::<4>().0.iter().map(|px| px[3]).max().unwrap();
    let (d, b) = (peak(&dim), peak(&bright));
    assert!(d < b && d > 80 && b > 200, "dim {d} vs bright {b}");
}

#[test]
fn address_has_a_focus_boundary_and_visible_contrast() {
    let layout = Layout::new(1100, 96, true);
    for mode in [Backdrop::Solid, Backdrop::Transparent, Backdrop::Acrylic] {
        let neutral = draw(layout, State::default(), mode).unwrap();
        let editing = draw(
            layout,
            State {
                focused: Some(ADDRESS),
                ..State::default()
            },
            mode,
        )
        .unwrap();
        let pixels = editing.data().as_chunks::<4>().0;
        let dim = neutral.data().as_chunks::<4>().0;
        // Require a visible focus indicator outside the caret and selection.
        let x = (layout.address.x + layout.address.w / 2) as usize;
        assert!(
            (layout.address.y..layout.address.y + layout.address.h).any(|y| {
                let i = y as usize * 1100 + x;
                pixels[i][2].abs_diff(dim[i][2]) > 80
            })
        );
        let center = pixels[46 * 1100 + x];
        assert_eq!(center[3], 255);
        assert!(center[0].max(center[1]).max(center[2]) < 70);
    }
}

#[cfg(test)]
#[test]
#[ignore = "Run with cargo test --release header_timing -- --ignored --nocapture"]
fn header_timing() {
    let layout = Layout::new(1495, 96, true);
    let palette = crate::appearance::Appearance::default().palette(Backdrop::Transparent);
    let mut samples = Vec::new();
    for n in 0..220 {
        let start = std::time::Instant::now();
        let state = State {
            hovered: Some(n % LABELS.len()),
            ..Default::default()
        };
        let mut pixels = draw_palette(layout, state, palette).unwrap().take();
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2)
        }
        std::hint::black_box(&pixels);
        if n >= 20 {
            samples.push(start.elapsed())
        }
    }
    samples.sort_unstable();
    eprintln!(
        "1495 x 69, 200 samples after warmup, native toolbar raster and BGRA conversion only. Median {:?}, p95 {:?}",
        samples[99], samples[189]
    );
}

#[test]
fn preferences_sits_between_search_and_shield_at_every_scale() {
    for dpi in [96, 120, 144, 192, 288] {
        let l = Layout::new(480 * dpi / 96, dpi as u32, true);
        let k = l.buttons[PREFERENCES];
        assert_eq!(k.x, l.address.x + l.address.w);
        assert_eq!(k.x + k.w, l.buttons[SHIELD].x);
        assert_eq!(k.y, l.address.y);
        assert_eq!(l.buttons.len(), LABELS.len());
    }
}
