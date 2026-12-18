//! Small premultiplied RGBA surfaces for the native Home canvas.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use tiny_skia::*;
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub hovered: bool,
    pub pinned: bool,
    pub selected: bool,
    pub count: usize,
}

fn blank(w: i32, h: i32) -> Pixmap {
    Pixmap::new(w.max(1) as u32, h.max(1) as u32).unwrap()
}

type Rgba = [u8; 4];

fn ink([r, g, b, a]: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn rounded([x, y, w, h]: [f32; 4], _radius: f32) -> Path {
    let r = 0.;
    let k = r * 0.447715;
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - k, y, right, y + k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    p.line_to(x + r, bottom);
    p.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish().unwrap()
}

fn fill(p: &mut Pixmap, path: &Path, color: Rgba) {
    p.fill_path(
        path,
        &ink(color),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

// A narrow sky reflection at the top fades into dark, translucent glass.
fn surface(w: i32, h: i32, r: f32, top: Rgba, middle: Rgba, bottom: Rgba) -> Pixmap {
    let mut p = blank(w, h);
    let (w, h) = (p.width() as f32, p.height() as f32);
    let stop = |pos, [r, g, b, a]: Rgba| GradientStop::new(pos, Color::from_rgba8(r, g, b, a));
    let paint = Paint {
        shader: LinearGradient::new(
            Point::from_xy(0., 0.),
            Point::from_xy(0., h),
            vec![stop(0., top), stop(0.08, middle), stop(1., bottom)],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    p.fill_path(
        &rounded([0., 0., w, h], r),
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    p
}

fn line(p: &mut Pixmap, pts: &[(f32, f32)], width: f32, color: Rgba) {
    let mut path = PathBuilder::new();
    path.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        path.line_to(x, y)
    }
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(path) = path.finish() {
        p.stroke_path(&path, &ink(color), &stroke, Transform::identity(), None);
    }
}

enum Type {
    Body,
    Small(i32),
    Centered(i32),
}

fn label(
    p: &mut Pixmap,
    font: HFONT,
    text: &str,
    [x, y, w, h]: [i32; 4],
    color: Rgba,
    style: Type,
) {
    if w <= 0 || h <= 0 || text.is_empty() {
        return;
    }
    let text = &text[..text.floor_char_boundary(1024)];
    let mut face = LOGFONTW::default();
    let mut custom = std::ptr::null_mut();
    // SAFETY: get a copy of the caller's font. label_mask deselects our
    // temporary variation before we free it. The supplied font stays live.
    let mask = unsafe {
        if let Type::Small(size) | Type::Centered(size) = style
            && GetObjectW(font, size_of::<LOGFONTW>() as i32, (&raw mut face).cast()) != 0
        {
            face.lfHeight = -size.max(1);
            face.lfWidth = 0;
            if matches!(style, Type::Centered(_)) {
                face.lfWeight = FW_SEMIBOLD as i32
            }
            custom = CreateFontIndirectW(&face);
        }
        let mask =
            crate::desktop::label_mask(if custom.is_null() { font } else { custom }, w, h, text);
        if !custom.is_null() {
            DeleteObject(custom);
        }
        mask
    };
    // For a single letter or badge center the actual ink, not the font's
    // advance, which also contains uneven side bearings and descenders.
    let centered = matches!(style, Type::Centered(_));
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    if centered {
        for (i, _) in mask.iter().enumerate().filter(|(_, a)| **a > 0) {
            let (cx, cy) = (i as i32 % w, i as i32 / w);
            left = left.min(cx);
            top = top.min(cy);
            right = right.max(cx + 1);
            bottom = bottom.max(cy + 1);
        }
    }
    let (x, y) = (x + (w - left - right) / 2, y + (h - top - bottom) / 2);
    let (width, height) = (p.width() as i32, p.height() as i32);
    let dst = p.data_mut().as_chunks_mut::<4>().0;
    for (i, &a) in mask.iter().enumerate() {
        if a == 0 {
            continue;
        }
        let (cx, cy) = (x + i as i32 % w, y + i as i32 / w);
        if !(0..width).contains(&cx) || !(0..height).contains(&cy) {
            continue;
        }
        let alpha = (a as u16 * color[3] as u16 + 127) / 255;
        let pixel = &mut dst[(cy * width + cx) as usize];
        for (channel, src) in pixel.iter_mut().zip([color[0], color[1], color[2], 255]) {
            *channel = ((alpha * src as u16 + (255 - alpha) * *channel as u16 + 127) / 255) as u8;
        }
    }
}

fn google(p: &mut Pixmap, s: f32) {
    let mut piece = |mut b: PathBuilder, color| {
        b.close();
        p.fill_path(
            &b.finish().unwrap(),
            &ink(color),
            FillRule::Winding,
            Transform::from_row(s, 0., 0., s, 25. * s, 24. * s),
            None,
        );
    };
    let mut red = PathBuilder::new();
    red.move_to(-8.95, -4.4);
    red.cubic_to(-5.9, -10.7, 1.7, -11.85, 6.85, -7.3);
    red.line_to(3.9, -4.42);
    red.cubic_to(0.55, -7.33, -4.15, -5.9, -5.68, -1.84);
    piece(red, [234, 67, 53, 255]);
    let mut yellow = PathBuilder::new();
    yellow.move_to(-8.9, -4.57);
    yellow.cubic_to(-10.4, -1.66, -10.4, 1.66, -8.9, 4.57);
    yellow.line_to(-5.58, 2.02);
    yellow.quad_to(-6.3, 0., -5.58, -2.02);
    piece(yellow, [251, 188, 4, 255]);
    let mut green = PathBuilder::new();
    green.move_to(-8.98, 4.38);
    green.cubic_to(-6.22, 10.31, 1.7, 12.02, 6.72, 7.39);
    green.line_to(3.53, 4.77);
    green.cubic_to(0.65, 7.2, -4.15, 5.94, -5.58, 1.95);
    piece(green, [52, 168, 83, 255]);
    let mut blue = PathBuilder::new();
    blue.move_to(0., -1.9);
    blue.line_to(9.47, -1.9);
    blue.quad_to(10.4, 3.87, 6.58, 7.51);
    blue.line_to(3.46, 4.96);
    blue.quad_to(5.13, 3.95, 5.52, 1.92);
    blue.line_to(0., 1.92);
    piece(blue, [66, 133, 244, 255]);
}

fn provider_mark(p: &mut Pixmap, s: f32, provider: &str) -> &'static str {
    let polygon = |p: &mut Pixmap, pts: &[(f32, f32)], color| {
        let mut path = PathBuilder::new();
        path.move_to(pts[0].0 * s, pts[0].1 * s);
        for &(x, y) in &pts[1..] {
            path.line_to(x * s, y * s)
        }
        path.close();
        fill(p, &path.finish().unwrap(), color);
    };
    match provider {
        "google" => {
            google(p, s);
            "Google"
        }
        "bing" => {
            polygon(
                p,
                &[(18., 13.), (23., 16.), (23., 29.), (18., 32.)],
                [37, 157, 253, 255],
            );
            polygon(
                p,
                &[(18., 31.), (29., 24.), (33., 27.), (22., 34.), (18., 32.)],
                [46, 208, 222, 255],
            );
            polygon(
                p,
                &[(24., 19.), (32., 22.), (33., 27.), (26., 24.)],
                [111, 222, 249, 255],
            );
            "Bing"
        }
        _ => {
            let disc = |p: &mut Pixmap, x: f32, y: f32, r: f32, color| {
                fill(
                    p,
                    &PathBuilder::from_circle(x * s, y * s, r * s).unwrap(),
                    color,
                )
            };
            disc(p, 25., 24., 10., [228, 80, 45, 255]);
            disc(p, 24., 21.4, 4.5, [255; 4]);
            polygon(
                p,
                &[(20., 23.), (22., 32.), (28., 32.), (26., 23.)],
                [255; 4],
            );
            disc(p, 23.5, 20.5, 0.95, [12, 31, 54, 255]);
            polygon(
                p,
                &[(24., 22.5), (33., 21.5), (29., 24.), (31., 25.), (25., 25.)],
                [255, 190, 42, 255],
            );
            polygon(
                p,
                &[(21., 26.), (29., 29.), (29., 26.), (21., 29.)],
                [40, 161, 86, 255],
            );
            "DuckDuckGo"
        }
    }
}

pub fn search(w: i32, h: i32, provider: &str, hover: bool, focused: bool, font: HFONT) -> Pixmap {
    let s = h as f32 / 48.;
    let mut p = if focused {
        surface(
            w,
            h,
            24. * s,
            [47, 71, 95, 255],
            [16, 24, 34, 255],
            [16, 24, 34, 255],
        )
    } else if hover {
        surface(
            w,
            h,
            24. * s,
            [76, 88, 104, 224],
            [40, 49, 60, 221],
            [25, 31, 40, 228],
        )
    } else {
        surface(
            w,
            h,
            24. * s,
            [60, 71, 86, 221],
            [28, 34, 44, 217],
            [16, 21, 29, 224],
        )
    };
    let name = if provider == "rename" {
        let c = [218, 232, 255, 242];
        line(
            &mut p,
            &[
                (18. * s, 28. * s),
                (18. * s, 31. * s),
                (21. * s, 31. * s),
                (32. * s, 20. * s),
                (29. * s, 17. * s),
                (18. * s, 28. * s),
            ],
            1.6 * s,
            c,
        );
        line(
            &mut p,
            &[(27. * s, 19. * s), (30. * s, 22. * s)],
            1.6 * s,
            c,
        );
        ""
    } else {
        provider_mark(&mut p, s, provider)
    };
    let (x, y) = (w as f32 - 24. * s, h as f32 / 2.);
    let color = [226, 236, 249, if focused || hover { 236 } else { 163 }];
    line(&mut p, &[(x - 6. * s, y), (x + 6. * s, y)], 1.65 * s, color);
    line(
        &mut p,
        &[(x + s, y - 5. * s), (x + 6. * s, y), (x + s, y + 5. * s)],
        1.65 * s,
        color,
    );
    if !focused {
        let left = (46. * s).round() as i32;
        label(
            &mut p,
            font,
            &format!("Search {name} or enter address"),
            [left, 0, w - left - (42. * s).round() as i32, h],
            [228, 234, 244, 207],
            if (w as f32) < 336. * s {
                Type::Small((12. * s).round() as i32)
            } else {
                Type::Body
            },
        );
    }
    p
}

pub(crate) fn favicon(icon: &str) -> Option<Pixmap> {
    if icon.len() != 5464 {
        return None;
    }
    let mut p = Pixmap::new(32, 32)?;
    if STANDARD.decode_slice(icon, p.data_mut()).ok()? != 32 * 32 * 4 {
        return None;
    }
    let mut visible = false;
    for &[r, g, b, a] in p.data().as_chunks::<4>().0 {
        if r.max(g).max(b) > a {
            return None;
        }
        visible |= a > 0;
    }
    visible.then_some(p)
}

pub fn tile(w: i32, h: i32, title: &str, icon: &str, flags: Flags, font: HFONT) -> Pixmap {
    let s = h as f32 / 42.;
    let mut p = if flags.selected {
        surface(
            w,
            h,
            12. * s,
            [123, 172, 217, 235],
            [60, 100, 141, 219],
            [33, 61, 92, 229],
        )
    } else if flags.hovered {
        surface(
            w,
            h,
            12. * s,
            [87, 99, 116, 221],
            [47, 56, 69, 222],
            [30, 37, 47, 223],
        )
    } else {
        surface(
            w,
            h,
            12. * s,
            [60, 70, 85, 203],
            [32, 39, 50, 200],
            [18, 22, 30, 208],
        )
    };
    if let Some(logo) = favicon(icon) {
        let size = (26. * s).round().min(w as f32);
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        let x = ((w as f32 - size) * 0.5).round();
        let y = ((h as f32 - size) * 0.5).round();
        p.draw_pixmap(
            0,
            0,
            logo.as_ref(),
            &paint,
            Transform::from_row(size / 32., 0., 0., size / 32., x, y),
            None,
        );
    } else {
        const TINTS: [Rgba; 6] = [
            [141, 195, 255, 255],
            [175, 229, 204, 255],
            [214, 188, 255, 255],
            [249, 205, 161, 255],
            [158, 225, 237, 255],
            [250, 177, 191, 255],
        ];
        let domain = title.trim().trim_start_matches("www.");
        let c = domain.chars().find(|c| c.is_alphanumeric()).unwrap_or('?');
        let index = domain
            .bytes()
            .take(128)
            .fold(0u32, |v, b| v.wrapping_mul(31).wrapping_add(b as u32));
        let tint = TINTS[index as usize % TINTS.len()];
        label(
            &mut p,
            font,
            &c.to_uppercase().to_string(),
            [0, 0, w, h],
            tint,
            Type::Centered((20. * s).round() as i32),
        );
    }
    if flags.pinned {
        let color = [194, 220, 243, 212];
        line(
            &mut p,
            &[(6.6 * s, 12.4 * s), (11.2 * s, 7.8 * s)],
            1.35 * s,
            color,
        );
        line(
            &mut p,
            &[(9.7 * s, 6.6 * s), (12.4 * s, 9.3 * s)],
            2.25 * s,
            color,
        );
        line(
            &mut p,
            &[(6.8 * s, 8.2 * s), (10.8 * s, 12.2 * s)],
            1.6 * s,
            color,
        );
    }
    if flags.count > 1 {
        let count = if flags.count > 99 {
            "99+".into()
        } else {
            flags.count.to_string()
        };
        let bw = ((8. + 6. * count.len() as f32) * s).round() as i32;
        let bh = (14. * s).round() as i32;
        let x = w - bw - (2. * s).round() as i32;
        let y = (2. * s).round() as i32;
        fill(
            &mut p,
            &rounded([x as f32, y as f32, bw as f32, bh as f32], 7. * s),
            [202, 222, 245, 248],
        );
        label(
            &mut p,
            font,
            &count,
            [x, y, bw, bh],
            [10, 22, 38, 255],
            Type::Centered((10. * s).round() as i32),
        );
    }
    p
}

pub fn bubble(w: i32, h: i32, title: &str, subtitle: &str, font: HFONT) -> Pixmap {
    let s = h as f32 / 54.;
    let mut p = surface(
        w,
        h,
        13. * s,
        [53, 62, 75, 245],
        [26, 31, 41, 245],
        [15, 20, 28, 247],
    );
    let x = (14. * s).round() as i32;
    let width = w - 2 * x;
    let center = h / 2;
    let margin = (5. * s).round() as i32;
    label(
        &mut p,
        font,
        title,
        [x, margin, width, center - margin],
        [247, 249, 255, 255],
        Type::Body,
    );
    label(
        &mut p,
        font,
        subtitle,
        [x, center, width, center - margin],
        [185, 195, 211, 235],
        Type::Small((12. * s).round() as i32),
    );
    p
}

pub fn ai_mode(w: i32, h: i32, hot: bool, font: HFONT) -> Pixmap {
    let s = h as f32 / 30.;
    let tint = if hot {
        [56, 64, 87, 244]
    } else {
        [35, 42, 59, 223]
    };
    let mut p = surface(w, h, 12. * s, tint, tint, [94, 101, 131, 150]);
    let ink = [230, 234, 255, 249];
    line(
        &mut p,
        &[
            (12. * s, 9. * s),
            (13.5 * s, 13.5 * s),
            (18. * s, 15. * s),
            (13.5 * s, 16.5 * s),
            (12. * s, 21. * s),
            (10.5 * s, 16.5 * s),
            (6. * s, 15. * s),
            (10.5 * s, 13.5 * s),
            (12. * s, 9. * s),
        ],
        1.1 * s,
        ink,
    );
    let left = (24. * s).round() as i32;
    label(
        &mut p,
        font,
        "AI Mode",
        [left, 0, w - left, h],
        ink,
        Type::Small((12. * s).round() as i32),
    );
    p
}

pub fn group(w: i32, h: i32, name: &str, hot: bool, closed: bool, font: HFONT) -> Pixmap {
    let s = h as f32 / 22.;
    let mut p = if hot {
        surface(
            w,
            h,
            9. * s,
            [56, 68, 86, 190],
            [38, 46, 60, 184],
            [27, 36, 49, 184],
        )
    } else {
        surface(
            w,
            h,
            9. * s,
            [34, 43, 55, 135],
            [16, 22, 31, 127],
            [10, 16, 24, 129],
        )
    };
    let color = [232, 240, 251, if hot { 255 } else { 225 }];
    line(
        &mut p,
        &if closed {
            [(10. * s, 7.5 * s), (13.5 * s, 11. * s), (10. * s, 14.5 * s)]
        } else {
            [(8. * s, 9.5 * s), (11.5 * s, 13. * s), (15. * s, 9.5 * s)]
        },
        1.5 * s,
        color,
    );
    let left = (21. * s).round() as i32;
    label(
        &mut p,
        font,
        name,
        [left, 0, w - left - (8. * s) as i32, h],
        color,
        Type::Small((12. * s).round() as i32),
    );
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> HFONT {
        // SAFETY: Borrow the system-owned stock font for the duration of the tests.
        unsafe { GetStockObject(DEFAULT_GUI_FONT) }
    }

    fn pixel(p: &Pixmap, x: usize, y: usize) -> [u8; 4] {
        p.data().as_chunks::<4>().0[y * p.width() as usize + x]
    }

    #[test]
    fn focus_matches_edit_and_keeps_google_mark() {
        for scale in [1, 2, 3] {
            let (w, h) = (300 * scale, 48 * scale);
            let p = search(w, h, "google", false, true, font());
            let mut colors = [false; 4];
            for y in 0..h {
                for x in 0..w {
                    let c = pixel(&p, x as usize, y as usize);
                    if (46 * scale..w - 42 * scale).contains(&x)
                        && (13 * scale..35 * scale).contains(&y)
                    {
                        assert_eq!(c, [16, 24, 34, 255]);
                    }
                    if x < 46 * scale {
                        let [r, g, b, _] = c;
                        colors[0] |= r > 170 && g < 120;
                        colors[1] |= r > 200 && g > 150 && b < 100;
                        colors[2] |= g > 120 && r < 100 && b < 130;
                        colors[3] |= b > 180 && r < 110;
                    }
                }
            }
            assert!(colors.into_iter().all(|v| v));
        }
    }

    #[test]
    fn focused_search_keeps_distinct_bing_and_duckduckgo_icons() {
        let has = |provider: &str, color: fn(u8, u8, u8) -> bool| {
            let p = search(600, 96, provider, false, true, font());
            (0..96).any(|y| {
                (0..92).any(|x| {
                    let [r, g, b, _] = pixel(&p, x, y);
                    color(r, g, b)
                })
            })
        };
        assert!(has("duckduckgo", |r, g, b| r > 230 && g > 150 && b < 90)); // bill
        assert!(has("bing", |r, g, b| r < 80 && g > 190 && b > 180)); // folded ribbon
    }

    #[test]
    fn icon_is_centered_and_bad_data_falls_back_to_the_domain() {
        let sprite = |title: &str, icon: &str, key| tile(64, 42, title, icon, key, font());
        let default = Flags::default();
        let raw = [247, 132, 51, 255].repeat(32 * 32);
        let p = sprite("example.org", &STANDARD.encode(raw), default);
        assert_eq!(pixel(&p, 32, 21), [247, 132, 51, 255]);
        assert_ne!(pixel(&p, 6, 21), [247, 132, 51, 255]);
        let fallback = sprite("github.com", "", default);
        for icon in ["?".into(), STANDARD.encode([255, 1, 2, 0].repeat(32 * 32))] {
            assert_eq!(fallback, sprite("github.com", &icon, default));
        }
        assert_ne!(fallback, sprite("example.org", "", default));
        for flags in [
            Flags {
                count: 2,
                ..default
            },
            Flags {
                hovered: true,
                ..default
            },
            Flags {
                pinned: true,
                ..default
            },
            Flags {
                selected: true,
                ..default
            },
        ] {
            assert_ne!(fallback, sprite("github.com", "", flags));
        }
    }

    #[test]
    fn translucent_surfaces_keep_clean_corners_and_valid_alpha() {
        for s in [1, 2] {
            let f = font();
            for p in [
                search(470 * s, 48 * s, "bing", true, false, f),
                search(300 * s, 48 * s, "duckduckgo", false, false, f),
                tile(
                    64 * s,
                    42 * s,
                    "Apple",
                    "",
                    Flags {
                        count: 12,
                        ..Default::default()
                    },
                    f,
                ),
                group(140 * s, 22 * s, "News", true, false, f),
                bubble(230 * s, 54 * s, &"世界".repeat(512), "example.com", f),
            ] {
                // Square corners: the surface runs edge to edge, and the
                // corner pixels match their row instead of rounding artifacts.
                assert_eq!(pixel(&p, 0, 0), pixel(&p, 5, 0));
                assert_eq!(pixel(&p, 0, p.height() as usize - 1), pixel(&p, 5, p.height() as usize - 1));
                assert!(pixel(&p, 0, 0)[3] > 0);
                assert!(
                    p.data()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|px| px[..3].iter().all(|c| *c <= px[3]))
                );
                assert!(p.pixels().iter().any(|c| c.red() > 130));
                assert!(p.pixels().iter().any(|c| (80..250).contains(&c.alpha())));
            }
        }
    }
}
