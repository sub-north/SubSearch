//! Session cache and delivery of browser icons to tabs and saved Home cards.
use super::*;
use crate::{board::IconSite, emblem::Ticket, store::library_url, tiles::favicon};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::VecDeque;
use tiny_skia::Pixmap;

// At most 512 KiB of decoded pixels. Only explicit saves survive a restart.
const CAPACITY: usize = 128;
struct Entry {
    site: IconSite,
    order: u64,
    image: Rc<Pixmap>,
}

#[derive(Default)]
pub(super) struct Icons {
    recent: RefCell<VecDeque<Entry>>,
    saved: RefCell<VecDeque<Rc<Ticket>>>,
}

impl Icons {
    fn get(&self, site: &IconSite) -> Option<Rc<Pixmap>> {
        let mut recent = self.recent.borrow_mut();
        let index = recent.iter().position(|entry| entry.site == *site)?;
        let entry = recent.remove(index)?;
        let image = entry.image.clone();
        recent.push_back(entry);
        Some(image)
    }

    #[cfg(test)]
    fn encoded(&self, url: &str) -> String {
        library_url(url)
            .ok()
            .and_then(|url| self.get(&IconSite::new(&url)))
            .map(|image| STANDARD.encode(image.data()))
            .unwrap_or_default()
    }

    fn update(&self, site: &IconSite, order: u64, encoded: &str) -> bool {
        let Some(image) = favicon(encoded) else {
            return false;
        };
        let mut recent = self.recent.borrow_mut();
        if let Some(index) = recent.iter().position(|entry| entry.site == *site) {
            let entry = &mut recent[index];
            if entry.order >= order {
                return false;
            }
            // An identical refresh still supersedes any older pending job.
            // Order zero marks a disk fallback, which may be missing on
            // other cards until the first browser refresh.
            if entry.order != 0 && *entry.image == image {
                entry.order = order;
                return false;
            }
            recent.remove(index);
        } else if recent.len() == CAPACITY {
            recent.pop_front();
        }
        recent.push_back(Entry {
            site: site.clone(),
            order,
            image: Rc::new(image),
        });
        true
    }

    // COM can fail or abandon a request on close. Prune abandoned slots
    // on subsequent activity and bound even requests that never finish.
    pub(super) fn hold(&self, ticket: Rc<Ticket>) {
        if ticket.pending() {
            let mut saved = self.saved.borrow_mut();
            saved.retain(|item| item.pending());
            if saved.len() == CAPACITY {
                saved.pop_front();
            }
            saved.push_back(ticket);
        }
    }
}

impl Frame {
    pub(super) fn lookup_icon(&self, url: &str) -> Option<Rc<Pixmap>> {
        let site = IconSite::new(&library_url(url).ok()?);
        self.icons.get(&site).or_else(|| {
            // A live tab may outlast its entry in the decoded image cache.
            // Leave undelivered results to icons_ready, which updates Home too.
            let latest = self
                .tabs
                .borrow()
                .items
                .iter()
                .filter_map(|tab| tab.web.as_ref()?.emblem().current())
                .filter(|ticket| ticket.site == site && ticket.delivered_pixels().is_some())
                .max_by_key(|ticket| ticket.order);
            if let Some(ticket) = latest
                && let Some(pixels) = ticket.delivered_pixels()
                && self.icons.update(&site, ticket.order, pixels)
            {
                return self.icons.get(&site);
            }
            let home = self.home.borrow();
            self.icons.update(&site, 0, home.saved_icon(&site)?);
            self.icons.get(&site)
        })
    }

    pub(super) fn encoded_icon(&self, url: &str) -> String {
        self.lookup_icon(url)
            .map(|image| STANDARD.encode(image.data()))
            .unwrap_or_default()
    }

    pub(super) fn icons_ready(&self) {
        let mut changed = false;
        let mut redraw = false;
        {
            let tabs = self.tabs.borrow();
            let mut saved = self.icons.saved.borrow_mut();
            let live = tabs
                .items
                .iter()
                .filter_map(|t| t.web.as_ref()?.emblem().current());
            for ticket in live.chain(saved.iter().cloned()) {
                if let Some(encoded) = ticket.take()
                    && self.icons.update(&ticket.site, ticket.order, encoded)
                {
                    redraw = true;
                    changed |= self.home.borrow_mut().refresh_icon(&ticket.site, encoded);
                }
            }
            saved.retain(|ticket| ticket.pending());
        }
        if redraw {
            self.render();
        }
        if changed {
            if self.on_home() {
                self.redraw_body();
            }
            // Coalesce bursts (including animated favicons) with subsequent
            // Home changes. A successful ordinary commit clears this dirty bit.
            unsafe {
                SetTimer(self.hwnd, ICON_TIMER, 750, None);
            }
        }
    }

    pub(super) fn flush_icons(&self) {
        unsafe {
            KillTimer(self.hwnd, ICON_TIMER);
        }
        if let Some(profile) = self.profile.as_deref() {
            self.home.borrow_mut().flush_icons(profile);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_and_invalid_refreshes_keep_the_last_valid_image() {
        let icons = Icons::default();
        let url = "https://example.org/one";
        let site = IconSite::new(&library_url(url).unwrap());
        let good = STANDARD.encode([20, 40, 0, 255].repeat(1024));
        let stale = STANDARD.encode([0, 0, 0, 255].repeat(1024));
        assert!(icons.update(&site, 2, &good));
        assert!(!icons.update(&site, 1, &stale));
        assert!(!icons.update(&site, 3, "broken"));
        assert!(!icons.update(&site, 4, &STANDARD.encode([0; 4096])));
        assert!(!icons.update(&site, 5, &good));
        assert!(!icons.update(&site, 4, &stale));
        assert_eq!(icons.encoded("https://example.org/two"), good);
        assert!(icons.encoded("http://example.org/").is_empty());
        assert!(icons.encoded("https://example.org:9000/").is_empty());
    }

    #[test]
    fn session_cache_evicts_old_icons_and_excludes_internal_pages() {
        let icons = Icons::default();
        let good = STANDARD.encode([20, 40, 0, 255].repeat(1024));
        for i in 0..=CAPACITY {
            let url = library_url(&format!("https://s{i}.example.org/")).unwrap();
            assert!(icons.update(&IconSite::new(&url), 1, &good));
        }
        assert!(icons.encoded("https://s0.example.org/").is_empty());
        assert_eq!(icons.encoded("https://s1.example.org/"), good);
        assert!(icons.encoded(HOME).is_empty());
        assert!(icons.encoded(PANEL).is_empty());
    }
}
