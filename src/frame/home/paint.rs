//! Render the wallpaper and sprites to a single 32-bit surface. Compositing
//! premultiplied pixels here keeps both alpha and the desktop material intact.
use super::*;
use std::collections::HashMap;
pub(super) type Cache = HashMap<usize, Sprite>;
pub(super) struct SearchSprite {
    image: Pixmap,
    provider: String,
    focused: bool,
    hot: bool,
    font: HFONT,
}
pub(super) struct Sprite {
    image: Pixmap,
    flags: usize,
}
struct Surface<'a> {
    area: Area,
    bits: &'a mut [[u8; 4]],
}
impl Surface<'_> {
    fn visible(&self, r: Area) -> bool {
        let a = self.area;
        r.x < a.x + a.w && r.x + r.w > a.x && r.y < a.y + a.h && r.y + r.h > a.y
    }
    fn blend(dst: &mut [u8; 4], src: &[u8; 4]) {
        let a = 255 - src[3] as u16;
        for (i, j) in [(0, 2), (1, 1), (2, 0), (3, 3)] {
            dst[i] = src[j].saturating_add(((dst[i] as u16 * a + 127) / 255) as u8);
        }
    }
    fn draw(&mut self, r: Area, map: &Pixmap) {
        let a = self.area;
        let x = r.x.max(a.x);
        let end = (r.x + r.w).min(a.x + a.w);
        if x >= end {
            return;
        }
        let rows = map.data().as_chunks::<4>().0;
        for y in r.y.max(a.y)..(r.y + r.h).min(a.y + a.h) {
            let s = ((y - r.y) * r.w + (x - r.x)) as usize;
            let d = ((y - a.y) * a.w + (x - a.x)) as usize;
            let n = (end - x) as usize;
            for (dst, src) in self.bits[d..d + n].iter_mut().zip(&rows[s..s + n]) {
                Self::blend(dst, src)
            }
        }
    }
    fn selection(&mut self, r: Area) {
        let a = self.area;
        for y in r.y.max(a.y)..(r.y + r.h).min(a.y + a.h) {
            for x in r.x.max(a.x)..(r.x + r.w).min(a.x + a.w) {
                let i = ((y - a.y) * a.w + x - a.x) as usize;
                let edge = y == r.y || y == r.y + r.h - 1 || x == r.x || x == r.x + r.w - 1;
                Self::blend(
                    &mut self.bits[i],
                    if edge {
                        &[90, 144, 185, 190]
                    } else {
                        &[9, 19, 28, 32]
                    },
                );
            }
        }
    }
}
fn host(raw: &str) -> String {
    web_url(raw)
        .and_then(|u| {
            u.host_str()
                .map(|s| s.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_default()
}
impl Home {
    fn draw(
        &mut self,
        out: &mut Surface<'_>,
        stage: Stage,
        provider: &str,
        edit: Editor,
        font: HFONT,
    ) {
        let cam = self.camera(stage);
        let skip = self
            .drag
            .as_ref()
            .filter(|d| d.dragged)
            .map(|d| d.ids.as_slice())
            .unwrap_or_default();
        let target = self
            .drag
            .as_ref()
            .filter(|_| !skip.is_empty())
            .map_or(self.hover, |d| {
                self.hit(stage, d.to, provider != "off", skip)
            });
        let mut tip = None;
        for i in (0..self.board.items.len())
            .filter(|i| !skip.contains(i))
            .chain(skip.iter().copied())
        {
            if !self.board.visible(i) {
                continue;
            }
            let area = stage.tile(cam, self.at(stage, i));
            if !out.visible(area) {
                continue;
            }
            let item = &self.board.items[i];
            let hot = target == Target::Tile(i);
            let closed = self.group_for(i).filter(|g| g.closed);
            let count = closed.map_or(1, |g| self.board.members(g.id).len());
            let selected = self.selected.contains(&i) || skip.contains(&i);
            if hot && self.drag.is_none() {
                tip = Some((
                    area,
                    if let Some(g) = closed {
                        (g.name.clone(), format!("{count} saved sites"))
                    } else {
                        let domain = host(&item.url);
                        (
                            if item.title.is_empty() {
                                domain.clone()
                            } else {
                                item.title.clone()
                            },
                            domain,
                        )
                    },
                ));
            }
            let flags = tiles::Flags {
                hovered: hot,
                pinned: item.pinned,
                selected,
                count,
            };
            let mark = usize::from(hot)
                + 2 * usize::from(selected)
                + 4 * usize::from(item.pinned)
                + 8 * count;
            if self.sprites.get(&i).is_none_or(|sprite| {
                sprite.flags != mark
                    || sprite.image.width() != area.w as u32
                    || sprite.image.height() != area.h as u32
            }) {
                if self.sprites.len() >= 512 {
                    self.sprites.clear();
                }
                let image = tiles::tile(area.w, area.h, &host(&item.url), &item.icon, flags, font);
                self.sprites.insert(i, Sprite { image, flags: mark });
            }
            out.draw(area, &self.sprites[&i].image);
        }
        for group in &self.board.groups {
            if let Some(r) = self.group_area(stage, group.id)
                && out.visible(r)
            {
                let name = if group.closed {
                    format!("{}  ·  {}", group.name, self.board.members(group.id).len())
                } else {
                    group.name.clone()
                };
                out.draw(
                    r,
                    &tiles::group(
                        r.w,
                        r.h,
                        &name,
                        target == Target::Group(group.id),
                        group.closed,
                        font,
                    ),
                );
            }
        }
        if let Some(d) = &self.drag
            && d.box_select
        {
            out.selection(box_area(d.from, d.to));
        }
        if provider != "off" || matches!(edit, Editor::Rename(_)) {
            let r = stage.search();
            if out.visible(r) {
                let provider = if matches!(edit, Editor::Rename(_)) {
                    "rename"
                } else {
                    provider
                };
                let focused = edit != Editor::Address;
                let hot = target == Target::Search && !focused;
                if self.search_sprite.as_ref().is_none_or(|s| {
                    s.provider != provider
                        || s.focused != focused
                        || s.hot != hot
                        || s.font != font
                        || s.image.width() != r.w as u32
                        || s.image.height() != r.h as u32
                }) {
                    self.search_sprite = Some(SearchSprite {
                        image: tiles::search(r.w, r.h, provider, hot, focused, font),
                        provider: provider.to_owned(),
                        focused,
                        hot,
                        font,
                    });
                }
                if let Some(s) = &self.search_sprite {
                    out.draw(r, &s.image);
                }
            }
        }
        if provider == "google" && !matches!(edit, Editor::Rename(_)) {
            let r = stage.ai_mode();
            if out.visible(r) {
                out.draw(r, &tiles::ai_mode(r.w, r.h, target == Target::AiMode, font));
            }
        }
        if let Some((a, (title, subtitle))) = tip {
            let mut r = stage.area(Point::default(), 224., 54.);
            r.x = (a.x + (a.w - r.w) / 2).clamp(4, (stage.w - r.w - 4).max(4));
            r.y = if a.y - r.h - 7 > stage.top {
                a.y - r.h - 7
            } else {
                a.y + a.h + 7
            };
            out.draw(r, &tiles::bubble(r.w, r.h, &title, &subtitle, font));
        }
        if let Some(s) = &self.notice {
            let mut r = stage.area(Point::default(), 174., 48.);
            r.y = stage.bottom - r.h - (20. * stage.scale) as i32;
            out.draw(
                r,
                &tiles::bubble(r.w, r.h, s, "Click the tile to reopen", font),
            );
        }
    }
}
impl Frame {
    pub(in crate::frame) fn paint_body(&self, dc: HDC, dirty: RECT, body: RECT) {
        let home = self.on_home();
        let settings = self.tabs.borrow().current().section.is_some();
        let mode = self.backdrop.get();
        let fallback = || self.appearance.borrow().paint(dc, dirty, body, mode);
        if !home && (!settings || unsafe { IsWindowVisible(self.site) != 0 }) {
            fallback();
            return;
        }
        let (w, h) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
        if w <= 0 || h <= 0 || w as i64 * h as i64 > 50_000_000 {
            fallback();
            return;
        }
        // SAFETY: DIB and memory DC live only in this call. Finish all GDI
        // writes before borrowing the pixels and drop that borrow before blit.
        unsafe {
            let mem = CreateCompatibleDC(dc);
            let mut bits = null_mut();
            if mem.is_null() {
                fallback();
                return;
            }
            let dib = CreateDIBSection(
                mem,
                &desktop::bitmap(w, h),
                DIB_RGB_COLORS,
                &mut bits,
                null_mut(),
                0,
            );
            if dib.is_null() || bits.is_null() {
                DeleteDC(mem);
                fallback();
                return;
            }
            let old = SelectObject(mem, dib);
            let local = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let translate = RECT {
                left: body.left - dirty.left,
                top: body.top - dirty.top,
                right: body.right - dirty.left,
                bottom: body.bottom - dirty.top,
            };
            if let Some(pixel) = self.appearance.borrow().flat_fill(mode) {
                // A 32-bit DIB has DWORD-aligned, tightly packed rows.
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize)
                    .fill(u32::from_ne_bytes(pixel));
            } else {
                self.appearance.borrow().paint(mem, local, translate, mode);
                GdiFlush();
            }
            let stage = self.stage();
            let mut layer = Surface {
                area: Area::new(dirty.left, dirty.top, w, h),
                bits: std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (w * h) as usize),
            };
            if home {
                let data = self.store.data.borrow();
                self.home.borrow_mut().draw(
                    &mut layer,
                    stage,
                    &data.settings.home_search,
                    self.editor.get(),
                    self.font.get(),
                );
            } else {
                let r = stage.area(Point::default(), 238., 56.);
                layer.draw(
                    r,
                    &tiles::bubble(
                        r.w,
                        r.h,
                        "Opening Settings…",
                        "Starting the local view",
                        self.font.get(),
                    ),
                );
            }
            BitBlt(dc, dirty.left, dirty.top, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(dib);
            DeleteDC(mem);
        }
    }
}
