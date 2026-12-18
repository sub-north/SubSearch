//! Indices are for layout. Asynchronous callbacks use an identity which never
//! moves to a different page when tabs are dragged, closed or reopened.
use crate::navigation::HOME;
use std::time::{Duration, Instant};

pub struct Tab<T> {
    pub id: usize,
    pub url: String,
    pub title: String,
    pub section: Option<&'static str>,
    pub web: Option<T>,
    pub loading: bool,
    pub rooted: bool,
    pub overlay: bool,
    pub popup_parent: Option<usize>,
    pub idle: Option<Instant>,
    pub snoozed: bool,
}
impl<T> Tab<T> {
    pub fn restore_home(&mut self) {
        self.url = HOME.into();
        self.title = "Home".into();
        self.rooted = true;
        self.overlay = false;
        self.loading = false;
        self.section = None;
    }
    pub fn return_to_home(&mut self) -> bool {
        if !self.rooted || self.overlay || self.loading || self.url == HOME || self.web.is_none() {
            return false;
        }
        self.overlay = true;
        self.url = HOME.into();
        self.title = "Home".into();
        true
    }
    pub fn can_save(&self) -> bool {
        self.section.is_none()
            && !self.loading
            && self.web.is_some()
            && crate::store::library_url(&self.url).is_ok()
    }
    pub fn matches_save(&self, id: usize, url: &str) -> bool {
        self.id == id && self.url == url && self.can_save()
    }
    pub fn eligible(&self, minutes: u16, now: Instant) -> bool {
        minutes > 0
            && self.web.is_some()
            && !self.loading
            && self.idle.is_some_and(|at| {
                now.duration_since(at) >= Duration::from_secs(u64::from(minutes) * 60)
            })
    }
}

const MAX_SAVED_TABS: usize = 128;
const MAX_SESSION_BYTES: usize = MAX_SAVED_TABS * 8192 + 4096;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    active: usize,
    urls: Vec<String>,
}

#[cfg(windows)]
impl Session {
    pub fn has_web_pages(&self) -> bool {
        self.urls.iter().any(|url| url != HOME)
    }
    pub fn restore_with_prior(mut self, prior: Vec<Self>) -> Self {
        let mut urls = prior.into_iter().flat_map(|s| s.urls).collect::<Vec<_>>();
        self.active += urls.len();
        urls.extend(self.urls);
        let first = self.active.saturating_sub(MAX_SAVED_TABS - 1);
        let end = urls.len().min(first + MAX_SAVED_TABS);
        self.active -= first;
        self.urls = urls.drain(first..end).collect();
        self
    }
}

fn session_url(raw: &str) -> Option<String> {
    if raw == HOME {
        return Some(HOME.to_owned());
    }
    let url = crate::store::library_url(raw).ok()?;
    let secret_key = |key: &str| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "code"
                | "access_token"
                | "id_token"
                | "refresh_token"
                | "token"
                | "password"
                | "client_secret"
                | "samlresponse"
                | "samlrequest"
                | "ticket"
        )
    };
    if url.query_pairs().any(|(key, _)| secret_key(&key))
        || url.fragment().is_some_and(|f| {
            url::form_urlencoded::parse(f.as_bytes()).any(|(key, _)| secret_key(&key))
        })
    {
        return None;
    }
    Some(url.into())
}

#[cfg(windows)]
pub fn load_session<T>(root: &std::path::Path) -> Option<Deck<T>> {
    use std::io::Read;
    let file = std::fs::File::open(root.join("tabs.json")).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_SESSION_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Deck::restored(&bytes)
}

pub struct Deck<T> {
    pub items: Vec<Tab<T>>,
    pub active: usize,
    next: usize,
    closed: Vec<(String, Option<&'static str>)>,
}
impl<T> Default for Deck<T> {
    fn default() -> Self {
        let mut d = Self {
            items: Vec::new(),
            active: 0,
            next: 1,
            closed: Vec::new(),
        };
        d.add(HOME, None);
        d
    }
}
impl<T> Deck<T> {
    pub fn snapshot(&self) -> Session {
        let mut saved = Session {
            active: 0,
            urls: Vec::new(),
        };
        for (index, tab) in self.items.iter().enumerate() {
            if tab.section.is_none()
                && tab.popup_parent.is_none()
                && let Some(url) = session_url(&tab.url)
            {
                if index <= self.active {
                    saved.active = saved.urls.len();
                }
                saved.urls.push(url);
            }
        }
        if saved.urls.len() > MAX_SAVED_TABS {
            let first = saved.active.saturating_sub(MAX_SAVED_TABS - 1);
            saved.urls = saved.urls.drain(first..first + MAX_SAVED_TABS).collect();
            saved.active -= first;
        }
        saved
    }
    fn restored(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_SESSION_BYTES {
            return None;
        }
        let saved: Session = serde_json::from_slice(bytes).ok()?;
        if saved.urls.len() > MAX_SAVED_TABS {
            return None;
        }
        let mut deck = Self {
            items: Vec::new(),
            active: 0,
            next: 1,
            closed: Vec::new(),
        };
        let mut active = 0;
        for (index, raw) in saved.urls.iter().enumerate() {
            if let Some(url) = session_url(raw) {
                if index <= saved.active {
                    active = deck.items.len();
                }
                deck.add(&url, None);
            }
        }
        if deck.items.is_empty() {
            return Some(Self::default());
        }
        deck.select(active);
        Some(deck)
    }

    pub fn current(&self) -> &Tab<T> {
        &self.items[self.active]
    }
    pub fn current_mut(&mut self) -> &mut Tab<T> {
        &mut self.items[self.active]
    }
    pub fn by_id_mut(&mut self, id: usize) -> Option<&mut Tab<T>> {
        self.items.iter_mut().find(|t| t.id == id)
    }
    pub fn add(&mut self, url: &str, section: Option<&'static str>) {
        let id = self.next;
        self.next += 1;
        let title = if section == Some("passwords") {
            "Passwords"
        } else if section.is_some() {
            "Settings"
        } else if url == HOME {
            "Home"
        } else {
            "Loading…"
        };
        self.items.push(Tab {
            id,
            url: url.into(),
            title: if title == "Loading." {
                crate::navigation::web_url(url)
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| title.into())
            } else {
                title.into()
            },
            section,
            web: None,
            loading: false,
            rooted: url == HOME && section.is_none(),
            overlay: false,
            popup_parent: None,
            idle: None,
            snoozed: false,
        });
        self.select(self.items.len() - 1);
    }
    pub fn select(&mut self, index: usize) {
        if index >= self.items.len() {
            return;
        }
        if let Some(current) = self.items.get_mut(self.active) {
            current.idle = Some(Instant::now());
        }
        self.active = index;
        self.current_mut().idle = None;
    }
    pub fn close(&mut self, index: usize) -> Tab<T> {
        let tab = self.items.remove(index);
        if tab.popup_parent.is_none() && tab.url != "about:blank" && tab.section.is_none() {
            if self.closed.len() == 20 {
                self.closed.remove(0);
            }
            self.closed.push((tab.url.clone(), tab.section));
        }
        if self.items.is_empty() {
            self.active = 0;
            self.add(HOME, None);
        } else {
            if self.active > index || self.active == self.items.len() {
                self.active -= 1;
            }
            self.current_mut().idle = None;
        }
        tab
    }
    pub fn reopen(&mut self) -> bool {
        if let Some((url, section)) = self.closed.pop() {
            self.add(&url, section);
            true
        } else {
            false
        }
    }
    #[cfg(windows)]
    pub fn forget_closed(&mut self, url: Option<&str>) {
        self.closed
            .retain(|(u, _)| url.is_some_and(|target| target != u));
    }
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from == to || from >= self.items.len() || to >= self.items.len() {
            return;
        }
        let id = self.current().id;
        let moving = self.items.remove(from);
        self.items.insert(to, moving);
        self.active = self
            .items
            .iter()
            .position(|t| t.id == id)
            .expect("moved tab is still present");
    }
    /// Indices the Snooze button may suspend: any tab other than the active
    /// one that has a live web surface and is not mid-navigation.
    pub fn snoozable(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && !t.loading && t.web.is_some())
            .map(|(i, _)| i)
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_events_never_change_the_active_tab() {
        let mut d = Deck::<usize>::default();
        let first = d.current().id;
        d.current_mut().web = Some(8);
        d.add(HOME, None);
        let second = d.current().id;
        d.by_id_mut(first).unwrap().url = "https://example.org/".into();
        assert_eq!(d.current().url, HOME);
        assert!(d.current().web.is_none());
        assert_eq!(d.close(0).web, Some(8));
        assert_eq!(d.current().id, second);
        assert!(d.by_id_mut(first).is_none());
        assert!(d.reopen());
        assert_ne!(d.current().id, first);
        assert_eq!(d.current().url, "https://example.org/");
        assert!(d.current().web.is_none());
        assert!(!d.reopen());
    }
    #[test]
    fn drag_preserves_identity_and_close_chooses_a_neighbour() {
        let mut d = Deck::<usize>::default();
        let first = d.current().id;
        d.add(HOME, Some("privacy"));
        let panel = d.current().id;
        d.add(HOME, None);
        let last = d.current().id;
        d.reorder(2, 0);
        assert_eq!(d.active, 0);
        assert_eq!(d.current().id, last);
        d.reorder(2, 1);
        assert_eq!(d.current().id, last);
        d.close(0);
        assert_eq!(d.current().id, panel);
        d.close(0);
        assert_eq!(d.current().id, first);
        d.close(0);
        assert_eq!(d.items.len(), 1);
        assert_ne!(d.current().id, first);
        assert_eq!(d.current().url, HOME);
        assert_eq!(d.current().title, "Home");
    }
    #[test]
    fn only_ready_inactive_tabs_can_sleep() {
        let mut d = Deck::<usize>::default();
        d.current_mut().web = Some(4);
        d.add(HOME, None);
        let now = Instant::now() + Duration::from_secs(61);
        assert!(!d.items[0].eligible(0, now));
        assert!(d.items[0].eligible(1, now));
        assert!(!d.current().eligible(1, now));
        d.items[0].loading = true;
        assert!(!d.items[0].eligible(1, now));
        d.select(0);
        assert!(d.current().idle.is_none());
    }
    #[test]
    fn snooze_candidates_exclude_active_loading_and_webless_tabs() {
        let mut d = Deck::<usize>::default();
        assert!(d.snoozable().is_empty());
        d.items[0].web = Some(1);
        assert!(d.snoozable().is_empty(), "active tab stays awake");
        d.add("https://example.org/", None);
        d.current_mut().web = Some(2);
        assert_eq!(d.snoozable(), vec![0]);
        d.items[0].loading = true;
        assert!(d.snoozable().is_empty(), "navigating tab stays awake");
        d.items[0].loading = false;
        d.add(HOME, None);
        assert_eq!(d.snoozable(), vec![0, 1]);
        d.items[2].web = Some(3);
        assert_eq!(d.snoozable(), vec![0, 1]);
    }
}

#[test]
fn save_is_bound_to_the_original_document() {
    let mut deck = Deck::<()>::default();
    assert!(!deck.current().can_save());
    let url = "https://example.org/";
    deck.add(url, None);
    deck.current_mut().web = Some(());
    let id = deck.current().id;
    assert!(deck.current().matches_save(id, url));
    deck.add(url, None);
    deck.current_mut().web = Some(());
    deck.close(0);
    assert!(!deck.items[1].matches_save(id, url));
    deck.items[0].loading = true;
    assert!(!deck.items[0].matches_save(id, url));
    deck.items[0].loading = false;
    deck.items[0].url.push_str("new");
    assert!(!deck.items[0].matches_save(id, url));
}

#[test]
fn native_home_history_does_not_seed_a_document_or_cross_tabs() {
    let mut d = Deck::<usize>::default();
    let home = d.current_mut();
    home.web = Some(7);
    home.url = "https://example.com/".into();
    home.loading = true;
    assert!(!home.return_to_home());
    home.loading = false;
    assert!(home.return_to_home());
    assert_eq!(home.url, HOME);
    assert_eq!(home.web, Some(7));
    assert!(!home.can_save());
    assert!(!home.return_to_home());
    d.add("https://example.net/", None);
    d.current_mut().web = Some(8);
    assert!(!d.current_mut().return_to_home());
    assert!(d.items[0].overlay);
}

#[test]
fn cancel_startup_never_replays_the_address_on_tab_switch() {
    let mut tabs = Deck::<usize>::default();
    for section in [None, Some("general")] {
        tabs.add("https://example.org/", section);
        let t = tabs.current_mut();
        t.loading = true;
        t.restore_home();
        assert_eq!(t.url, HOME);
        assert_eq!(t.title, "Home");
        assert!(t.section.is_none() && !t.loading && t.rooted);
        assert!(!t.can_save());
    }
}

#[test]
fn close_and_reopen_restores_web_tabs_order_and_selection_without_loading_background_tabs() {
    let mut d = Deck::<usize>::default();
    d.add("https://example.org/first", None);
    d.add("https://prefs.glass.invalid/", Some("general"));
    d.add("https://example.org/last?q=work", None);
    d.select(1);
    let data = serde_json::to_vec(&d.snapshot()).unwrap();
    let reopened = Deck::<usize>::restored(&data).unwrap();
    assert_eq!(
        reopened
            .items
            .iter()
            .map(|t| t.url.as_str())
            .collect::<Vec<_>>(),
        [
            HOME,
            "https://example.org/first",
            "https://example.org/last?q=work"
        ]
    );
    assert_eq!(reopened.active, 1);
    assert!(reopened.items.iter().all(|t| t.web.is_none()));
}

#[test]
fn session_does_not_replay_passwords_internal_tabs_or_oauth_callbacks() {
    let mut d = Deck::<()>::default();
    for url in [
        "https://user:pass@example.org/",
        "file:///C:/private",
        "https://site.example/callback?code=fake",
        "https://site.example/#access_token=fake",
        "https://other.glass.invalid/",
    ] {
        d.add(url, None);
    }
    let data = serde_json::to_vec(&d.snapshot()).unwrap();
    assert_eq!(Deck::<()>::restored(&data).unwrap().items.len(), 1);
    assert!(Deck::<()>::restored(b"{unfinished").is_none());
}
