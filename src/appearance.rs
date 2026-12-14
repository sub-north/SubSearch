//! User-selected tint and local start-surface image.
use crate::{glass::Backdrop, store::Settings};

pub struct Appearance {
    tint: [u8; 3],
    toolbar: u8,
    home: u8,
    strength: u8,
    #[cfg(windows)]
    path: String,
    #[cfg(windows)]
    photo: Option<Result<native::Photo, String>>,
}

const DEFAULT_TINT: [u8; 3] = [11, 14, 20];

impl Default for Appearance {
    fn default() -> Self {
        Self {
            tint: DEFAULT_TINT,
            toolbar: alpha(86),
            home: alpha(89),
            strength: 0,
            #[cfg(windows)]
            path: String::new(),
            #[cfg(windows)]
            photo: None,
        }
    }
}

fn alpha(percent: u8) -> u8 {
    ((percent.min(100) as u16 * 255 + 50) / 100) as u8
}

fn scale(channel: u8, alpha: u8) -> u8 {
    ((channel as u16 * alpha as u16 + 127) / 255) as u8
}

impl Appearance {
    /// Straight RGBA for the caption, navigation row and bottom highlight.
    /// Cap the brightness of light tints behind white icons without changing hue.
    pub fn palette(&self, mode: Backdrop) -> [[u8; 4]; 3] {
        // Clear glass stays on the Home surface, not behind navigation.
        let a = if mode != Backdrop::Acrylic {
            255
        } else {
            self.toolbar
        };
        let peak = self.tint.iter().copied().max().unwrap_or_default().max(90) as u16;
        let [r, g, b] = self.tint.map(|v| (v as u16 * 90 / peak) as u8);
        [
            [r + 12, g + 12, b + 12, a],
            [r, g, b, a],
            [r + 36, g + 36, b + 36, a],
        ]
    }

    pub fn sync(&mut self, settings: &Settings) -> Result<(), String> {
        self.toolbar = alpha(settings.toolbar_opacity.max(25));
        self.home = alpha(settings.home_opacity);
        self.strength = alpha(settings.image_opacity);
        self.tint = settings
            .tint
            .strip_prefix('#')
            .filter(|s| s.len() == 6)
            .and_then(|s| u32::from_str_radix(s, 16).ok())
            .map(|color| {
                let [_, r, g, b] = color.to_be_bytes();
                [r, g, b]
            })
            .unwrap_or(DEFAULT_TINT);
        #[cfg(windows)]
        if settings.image != self.path {
            self.photo = None;
            self.path.clone_from(&settings.image);
            if !self.path.is_empty() {
                self.photo = Some(native::Photo::open(&self.path));
            }
        }
        #[cfg(windows)]
        if let Some(Err(message)) = &self.photo {
            return Err(message.clone());
        }
        Ok(())
    }

    #[cfg(windows)]
    pub fn flat_fill(&self, mode: Backdrop) -> Option<[u8; 4]> {
        (self.strength == 0 || !matches!(self.photo, Some(Ok(_)))).then(|| self.background(mode))
    }

    fn background(&self, mode: Backdrop) -> [u8; 4] {
        let a = if mode == Backdrop::Solid {
            255
        } else {
            self.home
        };
        let [r, g, b] = self.tint.map(|v| scale(v, a));
        [b, g, r, a]
    }
}

// Both surfaces are premultiplied BGRA, including transparent PNG pixels.
fn over(base: [u8; 4], photo: [u8; 4], strength: u8) -> [u8; 4] {
    let remain = 255 - scale(photo[3], strength);
    std::array::from_fn(|i| scale(photo[i], strength).saturating_add(scale(base[i], remain)))
}

fn cover(w: i32, h: i32, dw: i32, dh: i32) -> [i32; 4] {
    let (dw, dh) = (dw as i64, dh as i64);
    let crop_w = ((h as i64 * dw + dh / 2) / dh).clamp(1, w as i64) as i32;
    let crop_h = ((w as i64 * dh + dw / 2) / dw).clamp(1, h as i64) as i32;
    [(w - crop_w) / 2, (h - crop_h) / 2, crop_w, crop_h]
}

#[cfg(windows)]
pub use native::pick_image;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::desktop;
    use std::{cell::RefCell, io::Read, ptr::null_mut};
    use windows_sys::{
        Win32::{
            Foundation::{HWND, RECT},
            Graphics::{Gdi::*, GdiPlus as gp},
            Storage::FileSystem::GetDriveTypeW,
            System::WindowsProgramming::{
                DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE,
            },
            UI::Controls::Dialogs::*,
        },
        core::w,
    };

    fn local_path(path: &str) -> bool {
        let [letter, b':', b'\\' | b'/', rest @ ..] = path.as_bytes() else {
            return false;
        };
        if !letter.is_ascii_alphabetic()
            || rest.contains(&0)
            || rest.contains(&b':')
            || !path.rsplit_once('.').is_some_and(|(_, ext)| {
                ["png", "jpg", "jpeg"]
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(ext))
            })
        {
            return false;
        }
        let root = [*letter as u16, 58, 92, 0];
        // SAFETY: root is a NUL-terminated drive root. Exclude mapped network drives.
        matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
        )
    }

    pub fn pick_image(hwnd: HWND) -> Option<String> {
        let mut buf = vec![0u16; 32768];
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: hwnd,
            lpstrFilter: w!("Pictures (*.jpg, *.jpeg, *.png)\0*.jpg;*.jpeg;*.png\0"),
            nFilterIndex: 1,
            lpstrFile: buf.as_mut_ptr(),
            nMaxFile: buf.len() as u32,
            Flags: OFN_EXPLORER
                | OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_HIDEREADONLY
                | OFN_NOCHANGEDIR
                | OFN_DONTADDTORECENT
                | OFN_NONETWORKBUTTON,
            ..Default::default()
        };
        // SAFETY: the dialog owns no buffers. The filter and output live until return.
        if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
            return None;
        }
        let name = String::from_utf16(&buf[..buf.iter().position(|&c| c == 0)?]).ok()?;
        local_path(&name).then_some(name)
    }

    #[derive(Default)]
    struct Composite {
        base: [u8; 4],
        strength: u8,
        pixels: Vec<[u8; 4]>,
    }

    pub(super) struct Photo {
        width: i32,
        height: i32,
        pixels: Vec<[u8; 4]>,
        cache: RefCell<Composite>,
    }

    impl Photo {
        pub(super) fn open(path: &str) -> Result<Self, String> {
            if !local_path(path) {
                return Err("Choose a local JPEG or PNG image.".into());
            }
            let mut signature = [0; 8];
            let mut file =
                std::fs::File::open(path).map_err(|_| "The home image is no longer available.")?;
            if file.metadata().is_ok_and(|m| m.len() > 64 * 1024 * 1024)
                || file.read_exact(&mut signature).is_err()
                || !(signature == *b"\x89PNG\r\n\x1a\n" || signature.starts_with(&[255, 216, 255]))
            {
                return Err("Choose a JPEG or PNG image up to 64 MB.".into());
            }
            let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
            let input = gp::GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..Default::default()
            };
            let mut token = 0;
            let mut bitmap = null_mut();
            // SAFETY: GDI+ is started and shut down on this thread. Release the
            // source bitmap before shutdown so no file lock survives decoding.
            unsafe {
                if gp::GdiplusStartup(&mut token, &input, null_mut()) != gp::Ok {
                    return Err("Windows could not start its image decoder.".into());
                }
                let result = if gp::GdipCreateBitmapFromFile(wide.as_ptr(), &mut bitmap) == gp::Ok {
                    let photo = Self::decode(bitmap.cast());
                    gp::GdipDisposeImage(bitmap.cast());
                    photo
                } else {
                    None
                };
                gp::GdiplusShutdown(token);
                result.ok_or_else(|| {
                    "Could not decode the home image. Use a JPEG or PNG up to 48 megapixels.".into()
                })
            }
        }

        fn decode(source: *mut gp::GpImage) -> Option<Self> {
            // GDI+ PixelFormat32bppPARGB, the same byte layout as the top-down DIB.
            const PARGB: i32 =
                (11 | 32 << 8 | gp::PixelFormatGDI | gp::PixelFormatAlpha | gp::PixelFormatPAlpha)
                    as i32;
            let (mut w, mut h) = (0, 0);
            // SAFETY: source stays live throughout. Bound dimensions and keep
            // pixels allocated until the destination and graphics are disposed.
            unsafe {
                if gp::GdipGetImageWidth(source, &mut w) != gp::Ok
                    || gp::GdipGetImageHeight(source, &mut h) != gp::Ok
                    || !(1..=48_000_000).contains(&(w as u64 * h as u64))
                {
                    return None;
                }
                let factor = 3840.0 / w.max(h).max(3840) as f64;
                let width = (w as f64 * factor).round().max(1.) as i32;
                let height = (h as f64 * factor).round().max(1.) as i32;
                let mut pixels = vec![[0u8; 4]; (width * height) as usize];
                let mut target = null_mut();
                if gp::GdipCreateBitmapFromScan0(
                    width,
                    height,
                    width * 4,
                    PARGB,
                    pixels.as_mut_ptr().cast(),
                    &mut target,
                ) != gp::Ok
                {
                    return None;
                }
                let mut graphics = null_mut();
                let success = if gp::GdipGetImageGraphicsContext(target.cast(), &mut graphics)
                    == gp::Ok
                {
                    gp::GdipSetCompositingMode(graphics, gp::CompositingModeSourceCopy);
                    gp::GdipSetInterpolationMode(graphics, gp::InterpolationModeHighQualityBicubic);
                    let drawn =
                        gp::GdipDrawImageRectI(graphics, source, 0, 0, width, height) == gp::Ok;
                    gp::GdipDeleteGraphics(graphics);
                    drawn
                } else {
                    false
                };
                gp::GdipDisposeImage(target.cast());
                success.then(|| Self {
                    width,
                    height,
                    pixels,
                    cache: RefCell::default(),
                })
            }
        }
    }

    impl Appearance {
        pub fn paint(&self, dc: HDC, dirty: RECT, body: RECT, mode: Backdrop) {
            let (w, h) = (body.right - body.left, body.bottom - body.top);
            let mut clip = RECT::default();
            // SAFETY: both inputs and the intersection live for this call.
            if unsafe { IntersectRect(&mut clip, &dirty, &body) } == 0 {
                return;
            }
            let base = self.background(mode);
            let Some(Ok(photo)) = self.photo.as_ref().filter(|_| self.strength > 0) else {
                // SAFETY: stretch a single premultiplied BGRA pixel, preserving alpha.
                unsafe {
                    StretchDIBits(
                        dc,
                        clip.left,
                        clip.top,
                        clip.right - clip.left,
                        clip.bottom - clip.top,
                        0,
                        0,
                        1,
                        1,
                        base.as_ptr().cast(),
                        &desktop::bitmap(1, 1),
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
                return;
            };
            // Composite at source resolution only when appearance settings change.
            // Resizes reuse the same pixels and transfer them in a single blit.
            let mut cache = photo.cache.borrow_mut();
            if cache.strength != self.strength || cache.base != base {
                cache.base = base;
                cache.strength = self.strength;
                cache.pixels.clear();
                cache
                    .pixels
                    .extend(photo.pixels.iter().map(|&p| over(base, p, self.strength)));
            }
            let [x, y, cw, ch] = cover(photo.width, photo.height, w, h);
            // SAFETY: the DIB describes exactly the live cache. Clipping the
            // destination leaves the crop stable across partial invalidations.
            unsafe {
                let saved = SaveDC(dc);
                if saved == 0 {
                    return;
                }
                IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);
                StretchDIBits(
                    dc,
                    body.left,
                    body.top,
                    w,
                    h,
                    x,
                    y,
                    cw,
                    ch,
                    cache.pixels.as_ptr().cast(),
                    &desktop::bitmap(photo.width, photo.height),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                RestoreDC(dc, saved);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_tint_stays_dark_and_preserves_three_strips() {
        let mut app = Appearance::default();
        let mut settings = Settings {
            toolbar_opacity: 25,
            tint: "#ff0000".into(),
            ..Settings::default()
        };
        app.sync(&settings).unwrap();
        let [title, nav, foot] = app.palette(Backdrop::Transparent);
        assert!(title[0] > nav[0] && foot[0] > title[0] && nav[0] > nav[1]);
        assert_eq!(nav[3], 255);
        assert_eq!(app.palette(Backdrop::Acrylic)[1][3], 64);
        assert!(app.palette(Backdrop::Solid).iter().all(|p| p[3] == 255));
        settings.tint = "#ffffff".into();
        settings.toolbar_opacity = 100;
        app.sync(&settings).unwrap();
        assert!(
            app.palette(Backdrop::Acrylic)
                .iter()
                .all(|p| p[3] == 255 && p[..3].iter().all(|&v| v < 128))
        );
    }

    #[cfg(windows)]
    #[test]
    fn image_failure_stays_visible_until_removed() {
        let mut app = Appearance::default();
        let mut settings = Settings {
            image: r"\\example.invalid\images\photo.jpg".into(),
            ..Settings::default()
        };
        assert!(app.sync(&settings).is_err());
        settings.toolbar_opacity = 75;
        assert!(app.sync(&settings).is_err());
        settings.image.clear();
        app.sync(&settings).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn png_is_decoded_once_and_paints_premultiplied_bgra() {
        use std::ptr::null_mut;
        use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
        let file = std::env::temp_dir().join(format!("glass-{}.png", std::process::id()));
        // 1 x 1 red at 50% alpha.
        std::fs::write(
            &file,
            [
                137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0,
                1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248,
                207, 192, 208, 0, 0, 4, 129, 1, 128, 44, 85, 206, 176, 0, 0, 0, 0, 73, 69, 78, 68,
                174, 66, 96, 130,
            ],
        )
        .unwrap();
        let mut settings = Settings {
            image: file.to_str().unwrap().into(),
            home_opacity: 0,
            image_opacity: 100,
            ..Settings::default()
        };
        let mut app = Appearance::default();
        app.sync(&settings).unwrap();
        std::fs::remove_file(&file).unwrap();
        // SAFETY: all handles belong to this test, and GDI writes are flushed before reads.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut ptr = null_mut();
            let dib = CreateDIBSection(
                dc,
                &crate::desktop::bitmap(4, 4),
                DIB_RGB_COLORS,
                &mut ptr,
                null_mut(),
                0,
            );
            assert!(!dc.is_null() && !dib.is_null() && !ptr.is_null());
            let old = SelectObject(dc, dib);
            let body = RECT {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            };
            for (opacity, pixel) in [(100, [0, 0, 128, 128]), (50, [0, 0, 64, 64]), (0, [0; 4])] {
                settings.image_opacity = opacity;
                app.sync(&settings).unwrap();
                app.paint(dc, body, body, Backdrop::Transparent);
                GdiFlush();
                assert_eq!(*ptr.cast::<[u8; 4]>().add(15), pixel);
            }
            settings.image_opacity = 100;
            app.sync(&settings).unwrap();
            app.paint(dc, RECT { left: 2, ..body }, body, Backdrop::Solid);
            GdiFlush();
            assert_eq!(*ptr.cast::<[u8; 4]>(), [0; 4]);
            assert_eq!(ptr.cast::<[u8; 4]>().add(15).read()[3], 255);
            SelectObject(dc, old);
            DeleteObject(dib);
            DeleteDC(dc);
        }
    }

    #[test]
    fn home_tint_has_independent_opacity_and_opaque_fallback() {
        let mut app = Appearance::default();
        let mut settings = Settings {
            toolbar_opacity: 25,
            home_opacity: 50,
            tint: "#102030".into(),
            ..Settings::default()
        };
        app.sync(&settings).unwrap();
        assert_eq!(app.background(Backdrop::Transparent), [24, 16, 8, 128]);
        assert_eq!(app.background(Backdrop::Solid), [48, 32, 16, 255]);
        settings.home_opacity = 0;
        app.sync(&settings).unwrap();
        assert_eq!(app.background(Backdrop::Acrylic), [0; 4]);
        settings.home_opacity = 100;
        app.sync(&settings).unwrap();
        assert_eq!(app.background(Backdrop::Acrylic), [48, 32, 16, 255]);
    }

    #[test]
    fn premultiplied_photo_respects_its_own_alpha() {
        let base = [48, 32, 16, 128];
        let photo = [0, 128, 0, 128];
        assert_eq!(over(base, photo, 0), base);
        assert_eq!(over(base, photo, 255), [24, 144, 8, 192]);
        assert_eq!(over(base, photo, 128), [36, 88, 12, 160]);
        assert_eq!(over([0, 0, 0, 255], photo, 128), [0, 64, 0, 255]);
    }

    #[test]
    fn wallpaper_crops_the_center_even_for_extreme_sizes() {
        assert_eq!(cover(320, 240, 100, 100), [40, 0, 240, 240]);
        assert_eq!(cover(240, 320, 100, 100), [0, 40, 240, 240]);
        assert_eq!(cover(3840, 2160, 800, 450), [0, 0, 3840, 2160]);
        assert_eq!(cover(10, 10, 1, 100), [4, 0, 1, 10]);
        assert_eq!(cover(400, 300, 16, 9), [0, 37, 400, 225]);
        assert_eq!(cover(5, 3, 3, 2), [0, 0, 5, 3]);
    }
}
