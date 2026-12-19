//! Zero-latency native Settings overlay rendered directly with tiny_skia + GDI.
//! No WebView2 process, no loading screen, sharp 0px frosted-glass aesthetic.
use super::*;
use crate::glass::{Area, paint_label_mut};
use std::path::PathBuf;
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Transform};

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("appearance", "Appearance"),
    ("privacy", "Privacy"),
    ("passwords", "Passwords"),
    ("permissions", "Permissions"),
    ("network", "Network"),
    ("webapps", "Web apps"),
    ("updates", "Updates"),
    ("bookmarks", "Bookmarks"),
    ("history", "History"),
    ("downloads", "Downloads"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Close,
    Section(&'static str),
    ToggleBool(&'static str),
    SetStr(&'static str, String),
    SetNum(&'static str, u64),
    ClearHistory,
    RemoveException(String),
    RemovePermission(String, String),
    OpenUrl(String),
    RemoveBookmark(String),
    BookmarkCurrent,
    OpenSubVault,
    OpenBitwarden,
    OpenDownloads,
    OpenWindowsProxy,
    LaunchWebApp(String),
    RemoveWebApp(String),
}

#[derive(Default)]
pub(super) struct NativeSettings {
    pub open: bool,
    pub section: &'static str,
    pub scroll: i32,
    hover: Option<usize>,
    hits: Vec<(Area, Action)>,
    status: Option<String>,
    scratch: Vec<u8>,
}

impl NativeSettings {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            section: "general",
            scroll: 0,
            hover: None,
            hits: Vec::new(),
            status: None,
            scratch: Vec::new(),
        }
    }
}

fn fill_rect(pix: &mut PixmapMut<'_>, a: Area, rgba: [u8; 4]) {
    if a.w <= 0 || a.h <= 0 {
        return;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = (a.x as f32, a.y as f32);
    let (x1, y1) = ((a.x + a.w) as f32, (a.y + a.h) as f32);
    pb.move_to(x0, y0);
    pb.line_to(x1, y0);
    pb.line_to(x1, y1);
    pb.line_to(x0, y1);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
        pix.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn stroke_rect(pix: &mut PixmapMut<'_>, a: Area, rgba: [u8; 4]) {
    if a.w <= 1 || a.h <= 1 {
        return;
    }
    fill_rect(pix, Area::new(a.x, a.y, a.w, 1), rgba);
    fill_rect(pix, Area::new(a.x, a.y + a.h - 1, a.w, 1), rgba);
    fill_rect(pix, Area::new(a.x, a.y, 1, a.h), rgba);
    fill_rect(pix, Area::new(a.x + a.w - 1, a.y, 1, a.h), rgba);
}

fn draw_text(
    pix: &mut PixmapMut<'_>,
    font: HFONT,
    a: Area,
    text: &str,
    opacity: u8,
) {
    if a.w <= 2 || a.h <= 2 || text.is_empty() {
        return;
    }
    let bounded = &text[..text.floor_char_boundary(256)];
    let cov = crate::desktop::label_mask(font, a.w, a.h, bounded);
    paint_label_mut(pix, a, &cov, opacity);
}

impl Frame {
    pub(super) fn native_settings_open(&self) -> bool {
        self.native_settings.borrow().open
    }

    pub(super) fn show_native_settings(&self, section: &'static str) {
        {
            let mut ns = self.native_settings.borrow_mut();
            ns.open = true;
            ns.section = if SECTIONS.iter().any(|(k, _)| *k == section) {
                section
            } else {
                "general"
            };
            ns.scroll = 0;
            ns.hover = None;
            ns.status = None;
        }
        self.dismiss_edit();
        // SAFETY: hide the WebView2 container while the native Settings panel is shown.
        unsafe {
            ShowWindow(self.site, SW_HIDE);
            if let Some(w) = self.browser() {
                let _ = w.controller.SetIsVisible(false);
            }
        }
        self.redraw_body();
    }

    pub(super) fn close_native_settings(&self) {
        if !self.native_settings.borrow().open {
            return;
        }
        {
            let mut ns = self.native_settings.borrow_mut();
            ns.open = false;
            ns.hover = None;
            ns.hits.clear();
            ns.scratch.clear();
            ns.scratch.shrink_to_fit();
        }
        // Restore active web surface if not on HOME.
        let (url, overlay) = {
            let d = self.tabs.borrow();
            let t = d.current();
            (t.url.clone(), t.overlay)
        };
        if let Some(w) = self.browser()
            && !overlay
            && (url != HOME || w.downloads_open().unwrap_or(false))
        {
            unsafe {
                ShowWindow(self.site, SW_SHOWNOACTIVATE);
                let _ = w.controller.SetIsVisible(!self.minimised.get());
            }
        }
        self.redraw_body();
    }

    pub(super) fn scroll_native_settings(&self, delta: i32) {
        if !self.native_settings_open() {
            return;
        }
        {
            let mut ns = self.native_settings.borrow_mut();
            ns.scroll = (ns.scroll - delta).max(0);
        }
        self.redraw_body();
    }

    pub(super) fn paint_native_settings(&self, dc: HDC, _body: RECT, bounds: RECT) {
        let w = (bounds.right - bounds.left).max(1);
        let h = (bounds.bottom - bounds.top).max(1);
        let scale = self.layout.get().scale.max(1.);
        let px = |n: f32| (n * scale).round() as i32;
        let font = self.font.get();

        let need = w as usize * h as usize * 4;
        let mut bits = std::mem::take(&mut self.native_settings.borrow_mut().scratch);
        if bits.len() != need {
            bits.resize(need, 0);
        }
        let Some(mut pix) = PixmapMut::from_bytes(&mut bits, w as u32, h as u32) else {
            self.native_settings.borrow_mut().scratch = bits;
            return;
        };
        // Dimmed backdrop covering full body; clicking outside the card closes Settings.
        fill_rect(&mut pix, Area::new(0, 0, w, h), [8, 11, 15, 255]);

        let card_w = px(740.).min((w - px(48.)).max(px(360.)));
        let card_h = px(468.).min((h - px(32.)).max(px(280.)));
        let ox = ((w - card_w) / 2).max(0);
        let oy = ((h - card_h) / 2).max(0);
        let card = Area::new(ox, oy, card_w, card_h);

        let mut hits: Vec<(Area, Action)> = Vec::new();
        // Clicking the backdrop outside the modal closes Settings.
        if oy > 0 {
            hits.push((Area::new(0, 0, w, oy), Action::Close));
            hits.push((Area::new(0, oy + card_h, w, h - (oy + card_h)), Action::Close));
        }
        if ox > 0 {
            hits.push((Area::new(0, oy, ox, card_h), Action::Close));
            hits.push((Area::new(ox + card_w, oy, w - (ox + card_w), card_h), Action::Close));
        }

        // Card surface + crisp 1px outer frame.
        fill_rect(&mut pix, card, [17, 22, 29, 255]);
        let nav_w = px(152.).min((card_w / 3).max(px(110.)));
        fill_rect(&mut pix, Area::new(ox, oy, nav_w, card_h), [21, 27, 35, 255]);
        fill_rect(&mut pix, Area::new(ox + nav_w, oy, 1, card_h), [42, 52, 64, 255]);
        stroke_rect(&mut pix, card, [54, 67, 82, 255]);

        let (section, scroll, hover, status_msg) = {
            let ns = self.native_settings.borrow();
            (ns.section, ns.scroll, ns.hover, ns.status.clone())
        };

        // Sidebar title + compact section items.
        draw_text(
            &mut pix,
            font,
            Area::new(ox + px(14.), oy + px(12.), nav_w - px(20.), px(22.)),
            "SETTINGS",
            150,
        );
        let mut sy = oy + px(40.);
        let item_h = px(26.);
        for &(key, label) in SECTIONS {
            let a = Area::new(ox + px(6.), sy, nav_w - px(12.), item_h);
            let idx = hits.len();
            let active = key == section;
            let hot = hover == Some(idx);
            if active {
                fill_rect(&mut pix, a, [40, 54, 70, 255]);
                fill_rect(&mut pix, Area::new(a.x, a.y, px(2.), a.h), [175, 214, 244, 255]);
            } else if hot {
                fill_rect(&mut pix, a, [30, 39, 50, 255]);
            }
            draw_text(
                &mut pix,
                font,
                Area::new(a.x + px(12.), a.y, a.w - px(14.), a.h),
                label,
                if active { 255 } else { 195 },
            );
            hits.push((a, Action::Section(key)));
            sy += item_h + px(1.);
        }

        // Bottom Close button in sidebar.
        let close_side = Area::new(ox + px(6.), oy + card_h - px(34.), nav_w - px(12.), px(26.));
        let close_idx = hits.len();
        fill_rect(
            &mut pix,
            close_side,
            if hover == Some(close_idx) {
                [66, 38, 44, 255]
            } else {
                [28, 35, 44, 255]
            },
        );
        stroke_rect(&mut pix, close_side, [48, 60, 74, 255]);
        draw_text(
            &mut pix,
            font,
            Area::new(close_side.x + px(12.), close_side.y, close_side.w - px(14.), close_side.h),
            "Close (Esc)",
            220,
        );
        hits.push((close_side, Action::Close));

        // Compact content header inside card.
        let cx = ox + nav_w + px(20.);
        let cw = (ox + card_w - cx - px(20.)).max(px(160.));
        let title = SECTIONS
            .iter()
            .find(|(k, _)| *k == section)
            .map_or("Settings", |(_, l)| *l);
        draw_text(
            &mut pix,
            font,
            Area::new(cx, oy + px(12.), cw - px(36.), px(24.)),
            title,
            250,
        );
        // Top-right compact Close X button.
        let xbtn = Area::new(ox + card_w - px(36.), oy + px(12.), px(24.), px(22.));
        let xidx = hits.len();
        if hover == Some(xidx) {
            fill_rect(&mut pix, xbtn, [145, 50, 56, 255]);
        } else {
            fill_rect(&mut pix, xbtn, [26, 33, 42, 255]);
            stroke_rect(&mut pix, xbtn, [44, 54, 66, 255]);
        }
        draw_text(&mut pix, font, Area::new(xbtn.x + px(8.), xbtn.y - px(1.), xbtn.w, xbtn.h), "×", 235);
        hits.push((xbtn, Action::Close));

        fill_rect(&mut pix, Area::new(cx, oy + px(40.), cw, 1), [38, 48, 60, 255]);

        let mut y = oy + px(50.) - scroll;
        let row_h = px(32.);
        let row_gap = px(5.);
        let clip_top = oy + px(44.);
        let clip_bottom = oy + card_h - px(10.);

        let add_row = |pix: &mut PixmapMut<'_>,
                       hits: &mut Vec<(Area, Action)>,
                       y: &mut i32,
                       label: &str,
                       value: &str,
                       action: Option<Action>,
                       highlight: bool| {
            let a = Area::new(cx, *y, cw, row_h);
            if a.y + a.h >= clip_top && a.y < clip_bottom {
                let idx = hits.len();
                let hot = action.is_some() && hover == Some(idx);
                fill_rect(
                    pix,
                    a,
                    if hot {
                        [34, 44, 56, 255]
                    } else {
                        [22, 28, 36, 255]
                    },
                );
                stroke_rect(
                    pix,
                    a,
                    if highlight {
                        [95, 140, 178, 255]
                    } else {
                        [38, 48, 60, 255]
                    },
                );
                let vw = if value.is_empty() {
                    0
                } else {
                    (a.w / 3).max(px(90.)).min(px(220.))
                };
                draw_text(
                    pix,
                    font,
                    Area::new(a.x + px(12.), a.y, (a.w - vw - px(24.)).max(px(40.)), a.h),
                    label,
                    236,
                );
                if vw > 0 {
                    draw_text(
                        pix,
                        font,
                        Area::new(a.x + a.w - vw - px(8.), a.y, vw, a.h),
                        value,
                        if highlight { 255 } else { 188 },
                    );
                }
                if let Some(act) = action {
                    hits.push((a, act));
                }
            }
            *y += row_h + row_gap;
        };

        let (settings, bookmarks, history, exceptions, permissions) = {
            let d = self.store.data.borrow();
            (
                d.settings.clone(),
                d.bookmarks.clone(),
                d.history.clone(),
                d.exceptions.clone(),
                d.permissions.clone(),
            )
        };

        if let Some(msg) = status_msg {
            add_row(&mut pix, &mut hits, &mut y, &msg, "", None, true);
        }

        match section {
            "general" => {
                for (key, label, cur, allow_off) in [
                    ("search", "Address bar search", settings.search.as_str(), false),
                    ("home_search", "Home search engine", settings.home_search.as_str(), true),
                ] {
                    let next = match (cur, allow_off) {
                        ("google", _) => "duckduckgo",
                        ("duckduckgo", _) => "bing",
                        ("bing", true) => "off",
                        _ => "google",
                    };
                    let display = match cur {
                        "google" => "Google",
                        "duckduckgo" => "DuckDuckGo",
                        "bing" => "Bing",
                        "off" => "Off",
                        other => other,
                    };
                    add_row(
                        &mut pix,
                        &mut hits,
                        &mut y,
                        label,
                        display,
                        Some(Action::SetStr(key, next.into())),
                        false,
                    );
                }
                let next_sleep = match settings.sleep_minutes {
                    0 => 5,
                    5 => 15,
                    15 => 30,
                    _ => 0,
                };
                let sleep_txt = if settings.sleep_minutes == 0 {
                    "Off".into()
                } else {
                    format!("{} min", settings.sleep_minutes)
                };
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Auto-sleep inactive tabs",
                    &sleep_txt,
                    Some(Action::SetNum("sleep_minutes", next_sleep)),
                    settings.sleep_minutes > 0,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Translate foreign pages",
                    if settings.translate { "On" } else { "Off" },
                    Some(Action::ToggleBool("translate")),
                    settings.translate,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Auto-group Home tiles",
                    if settings.auto_group { "On" } else { "Off" },
                    Some(Action::ToggleBool("auto_group")),
                    settings.auto_group,
                );
            }
            "appearance" => {
                let next_mode = match settings.mode.as_str() {
                    "clear" => "frosted",
                    "frosted" => "solid",
                    _ => "clear",
                };
                let mode_label = match settings.mode.as_str() {
                    "clear" => "Clear",
                    "frosted" => "Frosted",
                    "solid" => "Solid",
                    other => other,
                };
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Window glass mode",
                    mode_label,
                    Some(Action::SetStr("mode", next_mode.into())),
                    true,
                );
                let next_tb = match settings.toolbar_opacity {
                    0..=75 => 86,
                    76..=90 => 95,
                    _ => 70,
                };
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Toolbar opacity",
                    &format!("{}%", settings.toolbar_opacity),
                    Some(Action::SetNum("toolbar_opacity", next_tb)),
                    false,
                );
                let next_home = match settings.home_opacity {
                    0..=75 => 89,
                    76..=93 => 100,
                    _ => 70,
                };
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Home tint opacity",
                    &format!("{}%", settings.home_opacity),
                    Some(Action::SetNum("home_opacity", next_home)),
                    false,
                );
                let next_tint = match settings.tint.as_str() {
                    "#0b0e14" => "#11161d",
                    "#11161d" => "#1a1f28",
                    "#1a1f28" => "#242933",
                    _ => "#0b0e14",
                };
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Glass tint color",
                    &settings.tint,
                    Some(Action::SetStr("tint", next_tint.into())),
                    false,
                );
            }
            "privacy" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Block ads & popunders (3,600+ rules)",
                    if settings.ads { "On" } else { "Off" },
                    Some(Action::ToggleBool("ads")),
                    settings.ads,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Block trackers",
                    if settings.trackers { "On" } else { "Off" },
                    Some(Action::ToggleBool("trackers")),
                    settings.trackers,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Record browsing history",
                    if settings.record_history { "On" } else { "Off" },
                    Some(Action::ToggleBool("record_history")),
                    settings.record_history,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Clear browsing history",
                    "Click to clear",
                    Some(Action::ClearHistory),
                    false,
                );
                for host in exceptions {
                    add_row(
                        &mut pix,
                        &mut hits,
                        &mut y,
                        &format!("Paused on: {host}"),
                        "Remove",
                        Some(Action::RemoveException(host)),
                        false,
                    );
                }
            }
            "passwords" => {
                let sv_err = crate::vault::subvault_status();
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "SubVault companion app",
                    sv_err.unwrap_or("Open SubVault"),
                    if sv_err.is_none() {
                        Some(Action::OpenSubVault)
                    } else {
                        None
                    },
                    sv_err.is_none(),
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Bitwarden desktop app",
                    "Open Bitwarden",
                    Some(Action::OpenBitwarden),
                    false,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Native autofill bridge",
                    "Active (HTTPS exact origin)",
                    None,
                    true,
                );
            }
            "permissions" => {
                if permissions.is_empty() {
                    add_row(&mut pix, &mut hits, &mut y, "No custom site rules saved.", "", None, false);
                } else {
                    for p in permissions {
                        add_row(
                            &mut pix,
                            &mut hits,
                            &mut y,
                            &format!("{}  —  {}", p.origin, p.kind),
                            &format!("{}  (Remove)", p.state),
                            Some(Action::RemovePermission(p.origin, p.kind)),
                            false,
                        );
                    }
                }
            }
            "network" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Windows network & proxy settings",
                    "Open Settings",
                    Some(Action::OpenWindowsProxy),
                    false,
                );
            }
            "webapps" => {
                match crate::webapps::list() {
                    Ok(apps) if !apps.is_empty() => {
                        for app in apps {
                            let row = Area::new(cx, y, cw, row_h);
                            let rm_w = px(68.);
                            let main = Area::new(row.x, row.y, (row.w - rm_w - px(4.)).max(px(60.)), row.h);
                            let rm = Area::new(row.x + row.w - rm_w, row.y, rm_w, row.h);
                            if row.y + row.h >= clip_top && row.y < clip_bottom {
                                let midx = hits.len();
                                let mhot = hover == Some(midx);
                                fill_rect(&mut pix, main, if mhot { [34, 44, 56, 255] } else { [22, 28, 36, 255] });
                                stroke_rect(&mut pix, main, [95, 140, 178, 255]);
                                draw_text(&mut pix, font, Area::new(main.x + px(12.), main.y, (main.w - px(74.)).max(px(40.)), main.h), &format!("{}  —  {}", app.name, app.url), 236);
                                draw_text(&mut pix, font, Area::new(main.x + main.w - px(60.), main.y, px(54.), main.h), "Launch", 255);
                                hits.push((main, Action::LaunchWebApp(app.id.clone())));

                                let ridx = hits.len();
                                let rhot = hover == Some(ridx);
                                fill_rect(&mut pix, rm, if rhot { [90, 38, 44, 255] } else { [28, 30, 36, 255] });
                                stroke_rect(&mut pix, rm, [68, 52, 58, 255]);
                                draw_text(&mut pix, font, Area::new(rm.x + px(10.), rm.y, rm.w - px(12.), rm.h), "Remove", 225);
                                hits.push((rm, Action::RemoveWebApp(app.id)));
                            }
                            y += row_h + row_gap;
                        }
                    }
                    _ => {
                        add_row(
                            &mut pix,
                            &mut hits,
                            &mut y,
                            "No packaged web apps yet.",
                            "Use ⋯ menu → Turn Webpage into App",
                            None,
                            false,
                        );
                    }
                }
            }
            "updates" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Sub Search version",
                    env!("CARGO_PKG_VERSION"),
                    None,
                    true,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Auto-updater status",
                    "Signed updates active",
                    None,
                    false,
                );
            }
            "bookmarks" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Bookmark current page",
                    "Save",
                    Some(Action::BookmarkCurrent),
                    true,
                );
                for bm in bookmarks.iter().take(40) {
                    let label = if bm.title.is_empty() {
                        bm.url.clone()
                    } else {
                        format!("{}  —  {}", bm.title, bm.url)
                    };
                    let row = Area::new(cx, y, cw, row_h);
                    let rm_w = px(68.);
                    let main = Area::new(row.x, row.y, (row.w - rm_w - px(4.)).max(px(60.)), row.h);
                    let rm = Area::new(row.x + row.w - rm_w, row.y, rm_w, row.h);
                    if row.y + row.h >= clip_top && row.y < clip_bottom {
                        let midx = hits.len();
                        let mhot = hover == Some(midx);
                        fill_rect(&mut pix, main, if mhot { [34, 44, 56, 255] } else { [22, 28, 36, 255] });
                        stroke_rect(&mut pix, main, [38, 48, 60, 255]);
                        draw_text(&mut pix, font, Area::new(main.x + px(12.), main.y, (main.w - px(62.)).max(px(40.)), main.h), &label, 236);
                        draw_text(&mut pix, font, Area::new(main.x + main.w - px(48.), main.y, px(42.), main.h), "Open", 188);
                        hits.push((main, Action::OpenUrl(bm.url.clone())));

                        let ridx = hits.len();
                        let rhot = hover == Some(ridx);
                        fill_rect(&mut pix, rm, if rhot { [90, 38, 44, 255] } else { [28, 30, 36, 255] });
                        stroke_rect(&mut pix, rm, [68, 52, 58, 255]);
                        draw_text(&mut pix, font, Area::new(rm.x + px(10.), rm.y, rm.w - px(12.), rm.h), "Remove", 225);
                        hits.push((rm, Action::RemoveBookmark(bm.url.clone())));
                    }
                    y += row_h + row_gap;
                }
            }
            "history" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Clear browsing history",
                    "Clear all",
                    Some(Action::ClearHistory),
                    false,
                );
                for item in history.iter().take(50) {
                    add_row(
                        &mut pix,
                        &mut hits,
                        &mut y,
                        if item.title.is_empty() { &item.url } else { &item.title },
                        "Open",
                        Some(Action::OpenUrl(item.url.clone())),
                        false,
                    );
                }
            }
            "downloads" => {
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Open Downloads folder",
                    "Open in Explorer",
                    Some(Action::OpenDownloads),
                    true,
                );
                add_row(
                    &mut pix,
                    &mut hits,
                    &mut y,
                    "Drive-by download guard",
                    "Active (Always ask before saving)",
                    None,
                    true,
                );
            }
            _ => {}
        }

        drop(pix);
        // Convert RGBA -> BGRA for GDI SetDIBitsToDevice.
        for px_bytes in bits.chunks_exact_mut(4) {
            px_bytes.swap(0, 2);
        }
        let info = desktop::bitmap(w, h);
        // SAFETY: top-down 32-bit DIB blitted into the client area below header.
        unsafe {
            SetDIBitsToDevice(
                dc,
                bounds.left,
                bounds.top,
                w as u32,
                h as u32,
                0,
                0,
                0,
                h as u32,
                bits.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
        let mut ns = self.native_settings.borrow_mut();
        ns.hits = hits;
        ns.scratch = bits;
    }

    pub(super) fn mouse_native_settings(&self, msg: u32, x: i32, y: i32) -> bool {
        if !self.native_settings_open() {
            return false;
        }
        let top = if self.saved.get().is_none() {
            self.layout.get().height
        } else {
            0
        };
        if y < top {
            return false;
        }
        let ly = y - top;
        let hit_idx = {
            let ns = self.native_settings.borrow();
            ns.hits
                .iter()
                .position(|(a, _)| x >= a.x && x < a.x + a.w && ly >= a.y && ly < a.y + a.h)
        };
        match msg {
            WM_MOUSEMOVE => {
                let mut ns = self.native_settings.borrow_mut();
                if ns.hover != hit_idx {
                    ns.hover = hit_idx;
                    drop(ns);
                    self.redraw_body();
                }
                true
            }
            WM_LBUTTONUP => {
                let action = hit_idx.and_then(|i| {
                    self.native_settings
                        .borrow()
                        .hits
                        .get(i)
                        .map(|(_, a)| a.clone())
                });
                if let Some(act) = action {
                    self.run_native_setting(act);
                }
                true
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => true,
            _ => false,
        }
    }

    fn run_native_setting(&self, action: Action) {
        let mut status: Option<String> = None;
        match action {
            Action::Close => {
                self.close_native_settings();
                return;
            }
            Action::Section(sec) => {
                let mut ns = self.native_settings.borrow_mut();
                ns.section = sec;
                ns.scroll = 0;
                ns.hover = None;
                ns.status = None;
                drop(ns);
                self.redraw_body();
                return;
            }
            Action::ToggleBool(key) => {
                let cur = self.store.data.borrow().settings.snapshot_bool(key);
                if let Err(e) = self
                    .store
                    .action(&json!({ "action": "set", "key": key, "value": !cur }))
                {
                    status = Some(e);
                }
            }
            Action::SetStr(key, val) => {
                if let Err(e) = self
                    .store
                    .action(&json!({ "action": "set", "key": key, "value": val }))
                {
                    status = Some(e);
                } else if key == "mode" {
                    let _ = self.sync_appearance();
                }
            }
            Action::SetNum(key, val) => {
                if let Err(e) = self
                    .store
                    .action(&json!({ "action": "set", "key": key, "value": val }))
                {
                    status = Some(e);
                } else {
                    let _ = self.sync_appearance();
                }
            }
            Action::ClearHistory => {
                let _ = self.store.action(&json!({ "action": "clearHistory" }));
                status = Some("History cleared.".into());
            }
            Action::RemoveException(host) => {
                let _ = self
                    .store
                    .action(&json!({ "action": "exception", "host": host, "enabled": false }));
            }
            Action::RemovePermission(origin, kind) => {
                let _ = self.store.action(&json!({
                    "action": "permission",
                    "origin": origin,
                    "kind": kind,
                    "state": "ask"
                }));
            }
            Action::OpenUrl(url) => {
                self.close_native_settings();
                self.new_tab(&url, None);
                return;
            }
            Action::RemoveBookmark(url) => {
                let _ = self
                    .store
                    .action(&json!({ "action": "removeBookmark", "url": url }));
            }
            Action::BookmarkCurrent => {
                self.bookmark();
                status = Some("Bookmarked current page.".into());
            }
            Action::OpenSubVault => {
                if let Err(e) = crate::vault::open_subvault() {
                    status = Some(e);
                }
            }
            Action::OpenBitwarden => {
                if let Err(e) = crate::vault::open_desktop() {
                    status = Some(e);
                }
            }
            Action::OpenDownloads => {
                if let Some(home) = std::env::var_os("USERPROFILE") {
                    let dl = PathBuf::from(home).join("Downloads");
                    let _ = std::process::Command::new("explorer.exe").arg(dl).spawn();
                }
            }
            Action::OpenWindowsProxy => {
                let _ = std::process::Command::new("explorer.exe")
                    .arg("ms-settings:network-proxy")
                    .spawn();
            }
            Action::LaunchWebApp(id) => {
                if let Err(e) = crate::webapps::launch(&id) {
                    status = Some(e);
                }
            }
            Action::RemoveWebApp(id) => {
                if let Err(e) = crate::webapps::remove(&id) {
                    status = Some(e);
                }
            }
        }
        self.native_settings.borrow_mut().status = status;
        self.redraw_body();
    }
}
