//! Zero-latency floating native omnibox recommendations popup (sharp 0px style).
use super::*;
use crate::{
    glass::{Area, paint_label_mut},
    navigation::{Suggestion, SuggestionKind},
};
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Transform};

const ROW_H: f32 = 30.;

#[derive(Default)]
pub(super) struct OmniboxPopup {
    pub hwnd: HWND,
    pub items: Vec<Suggestion>,
    pub selected: Option<usize>,
    pub hover: Option<usize>,
    pub visible: bool,
    pub suppress_change: bool,
    scratch: Vec<u8>,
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
    fill_rect(pix, Area::new(a.x, a.y, a.w, 1), rgba);
    fill_rect(pix, Area::new(a.x, a.y + a.h - 1, a.w, 1), rgba);
    fill_rect(pix, Area::new(a.x, a.y, 1, a.h), rgba);
    fill_rect(pix, Area::new(a.x + a.w - 1, a.y, 1, a.h), rgba);
}

fn kind_tag(kind: SuggestionKind) -> &'static str {
    match kind {
        SuggestionKind::TypedQuery => "Search",
        SuggestionKind::Bookmark => "Bookmark",
        SuggestionKind::History => "History",
        SuggestionKind::Url => "Site",
    }
}

impl Frame {
    fn ensure_omnibox_hwnd(&self) -> HWND {
        let existing = self.omnibox.borrow().hwnd;
        if !existing.is_null() {
            return existing;
        }
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(omnibox_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: w!("SubSearchOmniboxPopup"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                w!("SubSearchOmniboxPopup"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                self.hwnd,
                null_mut(),
                instance,
                null(),
            );
            if !hwnd.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.hwnd as isize);
                self.omnibox.borrow_mut().hwnd = hwnd;
            }
            hwnd
        }
    }

    pub(super) fn hide_omnibox(&self) {
        let hwnd = {
            let mut ob = self.omnibox.borrow_mut();
            ob.visible = false;
            ob.selected = None;
            ob.hover = None;
            ob.items.clear();
            ob.scratch.clear();
            ob.scratch.shrink_to_fit();
            ob.hwnd
        };
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    pub(super) fn refresh_omnibox(&self) {
        if self.editor.get() != Editor::Address || self.omnibox.borrow().suppress_change {
            return;
        }
        let mut buffer = vec![0u16; 512];
        let len = unsafe { GetWindowTextW(self.edit, buffer.as_mut_ptr(), buffer.len() as i32) };
        let query = String::from_utf16_lossy(&buffer[..len.max(0) as usize]);
        let trimmed = query.trim();
        let items = if trimmed.is_empty() {
            Vec::new()
        } else {
            self.store.suggestions(trimmed, 7)
        };
        if items.is_empty() {
            self.hide_omnibox();
            return;
        }
        let hwnd = self.ensure_omnibox_hwnd();
        if hwnd.is_null() {
            return;
        }
        let l = self.layout.get();
        let px = |n: f32| (n * l.scale).round() as i32;
        let row_h = px(ROW_H).max(24);
        let pad_y = px(4.);
        let w = l.address.w.max(px(280.));
        let h = items.len() as i32 * row_h + 2 * pad_y;
        let mut pt = POINT {
            x: l.address.x,
            y: l.address.y + l.address.h,
        };
        unsafe {
            ClientToScreen(self.hwnd, &mut pt);
        }
        {
            let mut ob = self.omnibox.borrow_mut();
            ob.items = items;
            ob.selected = None;
            ob.hover = None;
            ob.visible = true;
        }
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                pt.x,
                pt.y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(hwnd, null(), 0);
        }
    }

    pub(super) fn omnibox_move_selection(&self, down: bool) -> bool {
        let count = {
            let ob = self.omnibox.borrow();
            if !ob.visible || ob.items.is_empty() {
                return false;
            }
            ob.items.len()
        };
        let next_value = {
            let mut ob = self.omnibox.borrow_mut();
            let next = match (ob.selected, down) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(i), true) => (i + 1) % count,
                (Some(i), false) => (i + count - 1) % count,
            };
            ob.selected = Some(next);
            ob.suppress_change = true;
            ob.items[next].value.clone()
        };
        unsafe {
            SetWindowTextW(self.edit, wide(&next_value).as_ptr());
            SendMessageW(self.edit, EM_SETSEL, usize::MAX, -1);
            let hwnd = self.omnibox.borrow().hwnd;
            if !hwnd.is_null() {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        self.omnibox.borrow_mut().suppress_change = false;
        true
    }

    pub(super) fn omnibox_pick(&self, index: usize) {
        let val = {
            let ob = self.omnibox.borrow();
            ob.items.get(index).map(|s| s.value.clone())
        };
        let Some(value) = val else {
            return;
        };
        self.hide_omnibox();
        self.omnibox.borrow_mut().suppress_change = true;
        unsafe {
            SetWindowTextW(self.edit, wide(&value).as_ptr());
        }
        self.omnibox.borrow_mut().suppress_change = false;
        self.submit();
    }

    fn paint_omnibox(&self, hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            let (w, h) = (r.right.max(1), r.bottom.max(1));
            let need = w as usize * h as usize * 4;
            let mut bits = std::mem::take(&mut self.omnibox.borrow_mut().scratch);
            if bits.len() != need {
                bits.resize(need, 0);
            }
            if let Some(mut pix) = PixmapMut::from_bytes(&mut bits, w as u32, h as u32) {
                let scale = self.layout.get().scale.max(1.);
                let px = |n: f32| (n * scale).round() as i32;
                let row_h = px(ROW_H).max(24);
                let pad_y = px(4.);
                let font = self.font.get();
                fill_rect(&mut pix, Area::new(0, 0, w, h), [20, 25, 33, 255]);
                stroke_rect(&mut pix, Area::new(0, 0, w, h), [54, 67, 82, 255]);

                let (items, selected, hover) = {
                    let ob = self.omnibox.borrow();
                    (ob.items.clone(), ob.selected, ob.hover)
                };
                for (i, item) in items.iter().enumerate() {
                    let y = pad_y + i as i32 * row_h;
                    let a = Area::new(1, y, (w - 2).max(1), row_h);
                    let active = selected == Some(i) || hover == Some(i);
                    if active {
                        fill_rect(&mut pix, a, [38, 52, 69, 255]);
                        fill_rect(&mut pix, Area::new(a.x, a.y, px(2.), a.h), [175, 214, 244, 255]);
                    }
                    let tag = kind_tag(item.kind.clone());
                    let tag_w = px(68.);
                    let text_w = (a.w - tag_w - px(24.)).max(px(60.));
                    let display = if !item.label.is_empty() && item.label != item.value {
                        format!("{}  —  {}", item.label, item.value)
                    } else {
                        item.value.clone()
                    };
                    let bounded = &display[..display.floor_char_boundary(200)];
                    let cov = crate::desktop::label_mask(font, text_w, row_h, bounded);
                    paint_label_mut(
                        &mut pix,
                        Area::new(a.x + px(12.), a.y, text_w, row_h),
                        &cov,
                        if active { 255 } else { 225 },
                    );
                    let tcov = crate::desktop::label_mask(font, tag_w, row_h, tag);
                    paint_label_mut(
                        &mut pix,
                        Area::new(a.x + a.w - tag_w - px(6.), a.y, tag_w, row_h),
                        &tcov,
                        if active { 220 } else { 145 },
                    );
                }

                drop(pix);
                for px_bytes in bits.chunks_exact_mut(4) {
                    px_bytes.swap(0, 2);
                }
                let info = desktop::bitmap(w, h);
                SetDIBitsToDevice(
                    dc,
                    0,
                    0,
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
            self.omnibox.borrow_mut().scratch = bits;
            EndPaint(hwnd, &mut ps);
        }
    }
}

unsafe extern "system" fn omnibox_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
        if let Some(f) = (!owner.is_null()).then(|| window_frame(owner)).flatten() {
            match msg {
                WM_PAINT => {
                    f.paint_omnibox(hwnd);
                    return 0;
                }
                WM_MOUSEMOVE => {
                    let y = (lp >> 16) as i16 as i32;
                    let scale = f.layout.get().scale.max(1.);
                    let row_h = ((ROW_H * scale).round() as i32).max(24);
                    let pad_y = (4. * scale).round() as i32;
                    let idx = if y >= pad_y {
                        let i = ((y - pad_y) / row_h) as usize;
                        (i < f.omnibox.borrow().items.len()).then_some(i)
                    } else {
                        None
                    };
                    if f.omnibox.borrow().hover != idx {
                        f.omnibox.borrow_mut().hover = idx;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                WM_LBUTTONUP => {
                    let y = (lp >> 16) as i16 as i32;
                    let scale = f.layout.get().scale.max(1.);
                    let row_h = ((ROW_H * scale).round() as i32).max(24);
                    let pad_y = (4. * scale).round() as i32;
                    if y >= pad_y {
                        let i = ((y - pad_y) / row_h) as usize;
                        f.omnibox_pick(i);
                    }
                    return 0;
                }
                WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
