//! Optional --time-search diagnostic. No URLs, search terms or page text are
//! collected. Normal launches do not run probes, set timers or write reports.
use super::*;
use std::{
    fs::OpenOptions,
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use webview2_com::ExecuteScriptCompletedHandler;
use windows::core::HSTRING;

#[derive(Clone, Copy)]
struct Trial {
    id: usize,
    start: Instant,
    epoch_ms: u128,
    fresh: bool,
    dispatch: Option<u128>,
    outstanding: bool,
}
#[derive(Default)]
pub(super) struct Timing {
    enabled: bool,
    trial: Cell<Option<Trial>>,
}
impl Timing {
    pub(super) fn new() -> Self {
        Self {
            enabled: std::env::args_os().any(|arg| arg == "--time-search"),
            ..Self::default()
        }
    }
}
fn results_page(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("www.google.com")
        && url.path() == "/search"
        && url.port().is_none()
}
impl Frame {
    pub(super) fn begin_trial(&self, url: &url::Url, start: Instant) {
        if !self.timing.enabled {
            return;
        }
        self.cancel_trial();
        if !results_page(url) || self.tabs.borrow().current().section.is_some() {
            return;
        }
        let fresh = self.browser().is_none() || self.tabs.borrow().current().overlay;
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        self.timing.trial.set(Some(Trial {
            id: self.active_id(),
            start,
            epoch_ms,
            fresh,
            dispatch: None,
            outstanding: false,
        }));
        unsafe {
            SetTimer(self.hwnd, MEASURE_TIMER, 40, None);
        }
    }
    pub(super) fn trial_dispatched(&self, id: usize) {
        if let Some(mut t) = self.timing.trial.get()
            && t.id == id
            && t.dispatch.is_none()
        {
            t.dispatch = Some(t.start.elapsed().as_millis());
            self.timing.trial.set(Some(t));
        }
    }
    pub(super) fn cancel_trial(&self) {
        if self.timing.trial.take().is_some() {
            unsafe {
                KillTimer(self.hwnd, MEASURE_TIMER);
            }
        }
    }
    pub(super) fn poll_trial(&self) {
        let Some(mut t) = self.timing.trial.get() else {
            return;
        };
        if t.id != self.active_id()
            || self.minimised.get()
            || t.start.elapsed() > Duration::from_secs(15)
        {
            self.cancel_trial();
            return;
        }
        if t.outstanding || t.dispatch.is_none() || unsafe { IsWindowVisible(self.site) == 0 } {
            return;
        }
        let Some(web) = self.browser() else { return };
        if !web.site().is_some_and(|u| results_page(&u)) {
            return;
        }
        t.outstanding = true;
        self.timing.trial.set(Some(t));
        let hwnd = self.hwnd;
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |status, data| {
            if let Some(f) = window_frame(hwnd)
                && let Some(mut active) = f.timing.trial.get()
                && active.start == t.start
            {
                active.outstanding = false;
                f.timing.trial.set(Some(active));
                // The previous Google document may still be visible. Require
                // a new time origin before reporting the second submission.
                if status.is_ok()
                    && data
                        .parse::<f64>()
                        .is_ok_and(|v| v.is_finite() && v >= t.epoch_ms as f64)
                {
                    let ms = t.start.elapsed().as_millis();
                    f.cancel_trial();
                    if let Some(dir) = f.profile.as_deref()
                        && let Ok(mut file) = OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(dir.join("search-timings.csv"))
                    {
                        let _ = writeln!(
                            file,
                            "{},{},{}",
                            if t.fresh { "fresh" } else { "repeat" },
                            t.dispatch.unwrap_or_default(),
                            ms
                        );
                    }
                }
            }
            Ok(())
        }));
        // Return only a document time origin when a linked result is visible.
        let js = HSTRING::from(include_str!("../../assets/timing.js"));
        if unsafe { web.view.ExecuteScript(&js, &handler) }.is_err() {
            self.cancel_trial();
        }
    }
}

#[test]
fn timing_is_restricted_to_google_results() {
    let accepts = |url: &str| results_page(&url::Url::parse(url).unwrap());
    assert!(accepts("https://www.google.com/search?q=test"));
    for other in [
        "https://www.google.com/",
        "http://www.google.com/search",
        "https://www.google.com.example.org/search",
        "https://www.google.com:3000/search",
    ] {
        assert!(!accepts(other));
    }
}
