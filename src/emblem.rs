//! A favicon belongs to one committed document in one controller. Only
//! WebView2's in-memory PNG is used. No favicon address is looked up or stored.
use crate::{board::IconSite, frame, store::library_url};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    cell::{Cell, RefCell},
    ptr::null_mut,
    rc::Rc,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
};
use webview2_com::{GetFaviconCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    Win32::{
        System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET},
        UI::Shell::SHCreateMemStream,
    },
    core::Interface,
};
use windows_sys::Win32::Graphics::GdiPlus as gp;

const MAX_BYTES: usize = 256 * 1024;
type Slot = OnceLock<String>;

struct Page {
    source: String,
    ticket: Rc<Ticket>,
}

/// Saving may outlive a tab. Only the output slot and the origin follow
/// the save, never the WebView, document URL or a COM object.
pub struct Ticket {
    pub site: IconSite,
    pub order: u64,
    pixels: Arc<Slot>,
    delivered: Cell<bool>,
}

impl Ticket {
    pub fn delivered_pixels(&self) -> Option<&str> {
        self.delivered
            .get()
            .then(|| self.pixels.get().map(String::as_str))
            .flatten()
    }

    pub fn take(&self) -> Option<&str> {
        let pixels = self.pixels.get()?;
        (!self.delivered.replace(true)).then_some(pixels.as_str())
    }

    pub fn pending(&self) -> bool {
        !self.delivered.get() && (Arc::weak_count(&self.pixels) > 0 || self.pixels.get().is_some())
    }
}

#[derive(Default)]
pub struct Emblem {
    page: RefCell<Option<Page>>,
    hwnd: usize,
}

impl Emblem {
    pub fn new(hwnd: windows_sys::Win32::Foundation::HWND) -> Self {
        Self {
            hwnd: hwnd as usize,
            ..Default::default()
        }
    }

    pub fn clear(&self) -> bool {
        self.page.take().is_some()
    }

    pub fn current(&self) -> Option<Rc<Ticket>> {
        self.page.borrow().as_ref().map(|page| page.ticket.clone())
    }

    pub fn for_save(&self, source: &str) -> Option<Rc<Ticket>> {
        self.page
            .borrow()
            .as_ref()
            .filter(|page| page.source == source)
            .map(|page| page.ticket.clone())
    }

    #[cfg(test)]
    fn read(&self, source: &str) -> String {
        self.for_save(source)
            .and_then(|ticket| ticket.pixels.get().cloned())
            .unwrap_or_default()
    }

    // FaviconChanged can precede NavigationCompleted or fire repeatedly.
    // Replacing the slot invalidates earlier callbacks, even on same-URL reloads.
    fn begin(&self, source: &str, committed: bool) -> Option<Weak<Slot>> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut current = self.page.borrow_mut();
        if !committed && current.as_ref().is_none_or(|page| page.source != source) {
            return None;
        }
        let pixels = Arc::new(Slot::new());
        let weak = Arc::downgrade(&pixels);
        *current = Some(Page {
            source: source.into(),
            ticket: Rc::new(Ticket {
                site: IconSite::new(&library_url(source).ok()?),
                order: NEXT.fetch_add(1, Ordering::Relaxed),
                pixels,
                delivered: Cell::new(false),
            }),
        });
        Some(weak)
    }

    pub fn request(&self, view: &ICoreWebView2, source: &str, committed: bool) {
        let Ok(api) = view.cast::<ICoreWebView2_15>() else {
            return;
        };
        let Some(slot) = self.begin(source, committed) else {
            return;
        };
        let hwnd = self.hwnd;
        let done = GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
            if result.is_ok()
                && slot.strong_count() != 0
                && let Some(stream) = stream
                && let Some(png) = read_png(&stream)
            {
                enqueue(hwnd, slot, png);
            }
            Ok(())
        }));
        // SAFETY: asynchronous request on the owning STA. No controller is
        // retained by the callback, and the COM stream stays on this thread.
        unsafe {
            let _ = api.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done);
        }
    }
}

fn read_png(stream: &IStream) -> Option<Vec<u8>> {
    let mut info = STATSTG::default();
    let mut read = 0;
    // SAFETY: this is WebView2's completed memory stream. Bound the copy
    // before allocating and reject incomplete, unsupported or empty streams.
    unsafe {
        stream.Stat(&mut info, STATFLAG_NONAME).ok()?;
        if !(45..=MAX_BYTES as u64).contains(&info.cbSize) {
            return None;
        }
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut png = vec![0; info.cbSize as usize];
        stream
            .Read(png.as_mut_ptr().cast(), png.len() as u32, Some(&mut read))
            .ok()
            .ok()?;
        (read as usize == png.len()).then_some(png)
    }
}

fn plausible(png: &[u8]) -> bool {
    (45..=MAX_BYTES).contains(&png.len())
        && png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && png[16..24]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|n| (1..=512).contains(&u32::from_be_bytes(*n)))
}

fn enqueue(hwnd: usize, slot: Weak<Slot>, png: Vec<u8>) {
    // One bounded worker across all tabs. Rapid icon animation cannot queue
    // unlimited images, create more threads or block the window on a decode.
    type Job = (usize, Weak<Slot>, Vec<u8>);
    static QUEUE: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = sync_channel::<Job>(8);
        std::thread::Builder::new()
            .name("favicon".into())
            .spawn(move || {
                for (hwnd, slot, png) in rx {
                    if let Some(target) = slot.upgrade()
                        && let Some(icon) = decode(&png)
                        && target.set(icon).is_ok()
                        && hwnd != 0
                    {
                        // A wake-up only. The owning STA checks its current
                        // document and saved tickets before reading any data.
                        frame::command(hwnd as _, frame::ICON_READY);
                    }
                }
            })
            .ok()?;
        Some(tx)
    });
    if let Some(tx) = queue {
        let _ = tx.try_send((hwnd, slot, png));
    }
}

fn decode(png: &[u8]) -> Option<String> {
    if !plausible(png) {
        return None;
    }
    let input = gp::GdiplusStartupInput {
        GdiplusVersion: 1,
        SuppressExternalCodecs: 1,
        ..Default::default()
    };
    let mut token = 0;
    let mut source = null_mut();
    // SAFETY: the worker creates its own stream and GDI+ objects. Dispose
    // both bitmaps before releasing the stream or shutting down GDI+.
    unsafe {
        let stream = SHCreateMemStream(Some(png))?;
        if gp::GdiplusStartup(&mut token, &input, null_mut()) != gp::Ok {
            return None;
        }
        let icon = if gp::GdipCreateBitmapFromStream(stream.as_raw(), &mut source) == gp::Ok {
            let result = render(source.cast());
            gp::GdipDisposeImage(source.cast());
            result
        } else {
            None
        };
        gp::GdiplusShutdown(token);
        icon
    }
}

fn render(source: *mut gp::GpImage) -> Option<String> {
    const PARGB: i32 =
        (11 | 32 << 8 | gp::PixelFormatGDI | gp::PixelFormatAlpha | gp::PixelFormatPAlpha) as i32;
    let mut pixels = [0u8; 32 * 32 * 4];
    let mut target = null_mut();
    let mut graphics = null_mut();
    // SAFETY: the destination buffer has the exact stride and lifetime the
    // bitmap requires. GDI+ is finished with it before we swap BGRA to RGBA.
    unsafe {
        if gp::GdipCreateBitmapFromScan0(32, 32, 128, PARGB, pixels.as_mut_ptr(), &mut target)
            != gp::Ok
        {
            return None;
        }
        let drawn = if gp::GdipGetImageGraphicsContext(target.cast(), &mut graphics) == gp::Ok {
            gp::GdipSetCompositingMode(graphics, gp::CompositingModeSourceCopy);
            let mut width = 0;
            let mode = if gp::GdipGetImageWidth(source, &mut width) == gp::Ok && width < 32 {
                // Preserve sharp pixel art and avoid translucent outer edges.
                gp::InterpolationModeNearestNeighbor
            } else {
                gp::InterpolationModeHighQualityBicubic
            };
            gp::GdipSetInterpolationMode(graphics, mode);
            gp::GdipSetPixelOffsetMode(graphics, gp::PixelOffsetModeHalf);
            let ok = gp::GdipDrawImageRectI(graphics, source, 0, 0, 32, 32) == gp::Ok;
            gp::GdipDeleteGraphics(graphics);
            ok
        } else {
            false
        };
        gp::GdipDisposeImage(target.cast());
        if !drawn {
            return None;
        }
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(STANDARD.encode(pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A synthetic, single red pixel at half opacity.
    const RED: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 208,
        0, 0, 4, 129, 1, 128, 44, 85, 206, 176, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn webview_png_becomes_only_premultiplied_rgba() {
        let stream = unsafe { SHCreateMemStream(Some(RED)) }.unwrap();
        let png = read_png(&stream).unwrap();
        let pixels = STANDARD.decode(decode(&png).unwrap()).unwrap();
        assert_eq!(pixels.len(), 32 * 32 * 4);
        assert_eq!(&pixels[2112..2116], &[128, 0, 0, 128]);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] <= p[3] && p[1..3] == [0, 0])
        );
    }

    #[test]
    fn save_keeps_only_the_requested_icon_alive_after_tab_close() {
        let cache = Emblem::default();
        let url = "https://example.org/private?q=value";
        let weak = cache.begin(url, true).unwrap();
        assert!(cache.for_save("https://example.org/other").is_none());
        let saved = cache.for_save(url).unwrap();
        drop(cache);
        let job = weak.upgrade().expect("the saved icon must survive close");
        job.set("pixels".into()).unwrap();
        assert_eq!(saved.delivered_pixels(), None);
        assert_eq!(saved.take(), Some("pixels"));
        assert_eq!(saved.take(), None);
        assert_eq!(saved.delivered_pixels(), Some("pixels"));
        drop(job);
        drop(saved);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn late_worker_result_cannot_overwrite_a_reload() {
        let cache = Emblem::default();
        let url = "https://example.org/";
        let stale = cache.begin(url, true).unwrap().upgrade().unwrap();
        let pending = cache.begin(url, true).unwrap();
        enqueue(0, pending, RED.to_vec());
        let start = std::time::Instant::now();
        while cache.read(url).is_empty() {
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        stale.set("previous".into()).unwrap();
        assert_eq!(STANDARD.decode(cache.read(url)).unwrap().len(), 4096);
    }

    #[test]
    fn bound_stream_and_dimensions_before_decoding() {
        let stream = unsafe { SHCreateMemStream(Some(&vec![0; MAX_BYTES + 1])) }.unwrap();
        assert!(read_png(&stream).is_none());
        assert!(!plausible(&RED[..24]));
        for n in [0u32, 513, u32::MAX] {
            for pos in [16, 20] {
                let mut forged = RED.to_vec();
                forged[pos..pos + 4].copy_from_slice(&n.to_be_bytes());
                assert!(!plausible(&forged));
            }
        }
    }

    #[test]
    fn only_the_latest_icon_for_the_committed_document_can_be_saved() {
        let cache = Emblem::default();
        let url = "https://example.org/";
        assert!(cache.begin(url, false).is_none());
        let stale = cache.begin(url, true).unwrap();
        let current = cache.begin(url, false).unwrap();
        assert!(stale.upgrade().is_none());
        current.upgrade().unwrap().set("pixels".into()).unwrap();
        assert_eq!(cache.read(url), "pixels");
        assert_eq!(cache.read("https://example.org/other"), "");
        cache.clear();
        assert!(current.upgrade().is_none());
        assert_eq!(cache.read(url), "");
        assert!(cache.begin(url, false).is_none());
    }
}
