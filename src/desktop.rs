//! Windows owns the desktop backdrop. No screen capture or blur loop.
use crate::glass::Backdrop;
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::MARGINS,
            WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
        },
    },
    core::w,
};

fn attribute(hwnd: HWND, name: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    // SAFETY: each attribute used here takes a single 32-bit value.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            name as u32,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    }
}

fn effects_allowed() -> bool {
    #[cfg(test)]
    if std::env::var_os("GLASS_TEST_OPAQUE").is_some() {
        return false;
    }
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut enabled = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the buffers are live for both calls. Only the Windows visual
    // effects preference is queried. A missing preference uses the OS default.
    unsafe {
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        ) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
        {
            return false;
        }
        let result = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut enabled).cast(),
            &mut size,
        );
        result != ERROR_SUCCESS || enabled != 0
    }
}

pub fn configure(hwnd: HWND, previous: Backdrop, requested: Backdrop) -> Backdrop {
    attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    // SAFETY: all DWM calls use this thread's live HWND. DWM copies the
    // margins and blur region before returning.
    unsafe {
        if previous == Backdrop::Transparent {
            let reset = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                ..Default::default()
            };
            DwmEnableBlurBehindWindow(hwnd, &reset);
        }
        // Clear old margins and material before switching between compositor
        // modes. Leaving Acrylic active here obscures per-pixel transparency.
        attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
        DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
        if requested != Backdrop::Solid && effects_allowed() {
            // Windows 11 22H2 and newer. TRANSIENTWINDOW selects desktop Acrylic,
            // which samples the windows behind this one, including on the title row.
            let frame = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            if requested == Backdrop::Acrylic
                && attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW)
            {
                if DwmExtendFrameIntoClientArea(hwnd, &frame) >= 0 {
                    return Backdrop::Acrylic;
                }
                attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
            }
            // Earlier compositors support per-pixel alpha without the Acrylic
            // material. Restrict the legacy blur region to outside the client.
            // The API call itself determines support. DwmIsCompositionEnabled
            // may report false to a desktop executable without a Windows 8 manifest.
            let region = CreateRectRgn(-1, -1, 0, 0);
            if !region.is_null() {
                let blur = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                    fEnable: 1,
                    hRgnBlur: region,
                    ..Default::default()
                };
                let ok = DwmEnableBlurBehindWindow(hwnd, &blur) >= 0;
                DeleteObject(region);
                if ok {
                    return Backdrop::Transparent;
                }
            }
        }
    }
    Backdrop::Solid
}

pub fn native_corners(hwnd: HWND, rounded: bool) -> bool {
    #[cfg(test)]
    if std::env::var_os("GLASS_TEST_OPAQUE").is_some() {
        return false;
    }
    attribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        },
    )
}

pub fn bitmap(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(test)]
pub fn paint_background(dc: HDC, rect: RECT, mode: Backdrop) {
    let pixel = mode.background();
    // SAFETY: stretch one complete premultiplied BGRA pixel over the invalid
    // client area. GDI FillRect would clear the alpha channel.
    unsafe {
        StretchDIBits(
            dc,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            0,
            1,
            1,
            pixel.as_ptr().cast(),
            &bitmap(1, 1),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

/// The GDI text functions discard alpha. Draw a monochrome coverage mask
/// separately, then composite it into the same premultiplied bitmap as the icons.
pub fn label_mask(font: HFONT, w: i32, h: i32, label: &str) -> Vec<u8> {
    let mut text: Vec<u16> = label.encode_utf16().chain([0]).collect();
    let mut ptr = null_mut();
    let mut coverage = Vec::new();
    // SAFETY: private memory DC. Restore its previous objects before freeing
    // the top-down 32-bit DIB. Flush GDI before reading the mapped pixels.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return coverage;
        }
        let dib = CreateDIBSection(dc, &bitmap(w, h), DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        if !dib.is_null() && !ptr.is_null() {
            let old = SelectObject(dc, dib);
            let old_font = SelectObject(dc, font);
            let mut r = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            FillRect(dc, &r, GetStockObject(BLACK_BRUSH));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            DrawTextW(
                dc,
                text.as_mut_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            GdiFlush();
            let pixels = std::slice::from_raw_parts(ptr.cast::<[u8; 4]>(), w as usize * h as usize);
            coverage = pixels.iter().map(|p| p[1]).collect();
            SelectObject(dc, old_font);
            SelectObject(dc, old);
        }
        if !dib.is_null() {
            DeleteObject(dib);
        }
        DeleteDC(dc);
    }
    coverage
}

#[test]
fn background_preserves_bgra() {
    // SAFETY: use a private 32-bit DIB so this checks the exact GDI transfer
    // without reading any desktop or window contents.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let mut ptr = null_mut();
        let dib = CreateDIBSection(dc, &bitmap(8, 8), DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        assert!(!dib.is_null() && !ptr.is_null());
        let old = SelectObject(dc, dib);
        let r = RECT {
            left: 0,
            top: 0,
            right: 8,
            bottom: 8,
        };
        for mode in [Backdrop::Solid, Backdrop::Transparent, Backdrop::Acrylic] {
            paint_background(dc, r, mode);
            GdiFlush();
            let pixels = std::slice::from_raw_parts(ptr.cast::<[u8; 4]>(), 64);
            assert_eq!(pixels[0], mode.background());
            assert_eq!(pixels[63], mode.background());
        }
        SelectObject(dc, old);
        DeleteObject(dib);
        DeleteDC(dc);
    }
}
