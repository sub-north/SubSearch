use crate::store::Store;
use adblock::{Engine, lists::FilterSet, request::Request};
use std::rc::Rc;
use url::Url;

pub const HOME: &str = "https://start.glass.invalid/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    TypedQuery,
    Bookmark,
    History,
    Url,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub value: String,
    pub label: String,
    pub subtitle: String,
    pub kind: SuggestionKind,
    pub inline_suffix: Option<String>,
    pub score: i64,
}

fn strip_scheme_and_www(raw: &str) -> &str {
    let s = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    s.strip_prefix("www.").unwrap_or(s)
}

fn suffix_for(query: &str, candidate: &str) -> Option<String> {
    let q_lower = query.to_lowercase();
    let c_lower = candidate.to_lowercase();
    if c_lower.starts_with(&q_lower) && candidate.len() > query.len() {
        let mut chars = candidate.chars();
        for _ in query.chars() {
            chars.next();
        }
        let rest = chars.as_str();
        if !rest.is_empty() {
            return Some(rest.to_owned());
        }
    }
    None
}

fn dedupe_key(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .trim_end_matches('/')
        .to_owned()
}

pub fn looks_like_url(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.contains(char::is_whitespace) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return true;
    }
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    authority.eq_ignore_ascii_case("localhost")
        || lower.starts_with("localhost:")
        || authority.contains('.')
        || authority.starts_with('[')
}

/// Deterministic, local-first suggestion engine combining typed queries,
/// bookmarks, and browsing history with recency and frequency ranking.
pub fn suggest(
    prefix: &str,
    typed: &[crate::store::TypedEntry],
    bookmarks: &[crate::store::Entry],
    history: &[crate::store::Entry],
    visit_counts: &std::collections::BTreeMap<String, u32>,
    limit: usize,
) -> Vec<Suggestion> {
    let q = prefix.trim();
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    let q_lower = q.to_lowercase();
    let mut best: std::collections::HashMap<String, Suggestion> = std::collections::HashMap::new();

    let mut push = |item: Suggestion| {
        let key = dedupe_key(&item.value);
        match best.get(&key) {
            Some(existing) if existing.score >= item.score => {}
            _ => {
                best.insert(key, item);
            }
        }
    };

    // 1. Typed queries & previously typed URLs
    let typed_len = typed.len() as i64;
    for (idx, entry) in typed.iter().enumerate() {
        let text = entry.text.trim();
        if text.is_empty() {
            continue;
        }
        let t_lower = text.to_lowercase();
        let match_bonus = if t_lower == q_lower {
            1000
        } else if t_lower.starts_with(&q_lower) {
            650
        } else if t_lower.contains(&q_lower) {
            260
        } else {
            continue;
        };
        let recency = (typed_len - idx as i64).clamp(0, 200);
        let freq = (entry.count as i64).min(50) * 40;
        let inline_suffix = suffix_for(q, text);
        let kind = if entry.is_url || looks_like_url(text) {
            SuggestionKind::Url
        } else {
            SuggestionKind::TypedQuery
        };
        let subtitle = match kind {
            SuggestionKind::Url => "Typed URL",
            _ => "Typed search",
        }
        .to_owned();
        push(Suggestion {
            value: text.to_owned(),
            label: text.to_owned(),
            subtitle,
            kind,
            inline_suffix,
            score: match_bonus + recency + freq + 120,
        });
    }

    // 2. Bookmarks
    let bm_len = bookmarks.len() as i64;
    for (idx, entry) in bookmarks.iter().enumerate() {
        let clean_url = strip_scheme_and_www(&entry.url);
        let host = web_url(&entry.url)
            .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned()))
            .unwrap_or_default();
        let url_lower = clean_url.to_lowercase();
        let host_lower = host.to_lowercase();
        let title_lower = entry.title.to_lowercase();

        let match_bonus = if host_lower == q_lower || url_lower == q_lower {
            950
        } else if host_lower.starts_with(&q_lower) || url_lower.starts_with(&q_lower) {
            620
        } else if title_lower.starts_with(&q_lower) {
            540
        } else if host_lower.contains(&q_lower)
            || url_lower.contains(&q_lower)
            || title_lower.contains(&q_lower)
        {
            240
        } else {
            continue;
        };

        let inline_suffix = if q_lower.starts_with("http://") || q_lower.starts_with("https://") {
            suffix_for(q, &entry.url)
        } else {
            suffix_for(q, &host).or_else(|| suffix_for(q, clean_url))
        };
        let recency = (bm_len - idx as i64).clamp(0, 100);
        let label = if entry.title.is_empty() {
            clean_url.trim_end_matches('/').to_owned()
        } else {
            entry.title.clone()
        };
        push(Suggestion {
            value: entry.url.clone(),
            label,
            subtitle: if host.is_empty() {
                "Bookmark".to_owned()
            } else {
                format!("{host} · Bookmark")
            },
            kind: SuggestionKind::Bookmark,
            inline_suffix,
            score: match_bonus + recency + 350,
        });
    }

    // 3. Visited URLs (History)
    let hist_len = history.len() as i64;
    for (idx, entry) in history.iter().enumerate() {
        let clean_url = strip_scheme_and_www(&entry.url);
        let host = web_url(&entry.url)
            .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned()))
            .unwrap_or_default();
        let url_lower = clean_url.to_lowercase();
        let host_lower = host.to_lowercase();
        let title_lower = entry.title.to_lowercase();

        let match_bonus = if host_lower == q_lower || url_lower == q_lower {
            900
        } else if host_lower.starts_with(&q_lower) || url_lower.starts_with(&q_lower) {
            580
        } else if title_lower.starts_with(&q_lower) {
            480
        } else if host_lower.contains(&q_lower)
            || url_lower.contains(&q_lower)
            || title_lower.contains(&q_lower)
        {
            200
        } else {
            continue;
        };

        let inline_suffix = if q_lower.starts_with("http://") || q_lower.starts_with("https://") {
            suffix_for(q, &entry.url)
        } else {
            suffix_for(q, &host).or_else(|| suffix_for(q, clean_url))
        };
        let visits = visit_counts.get(&entry.url).copied().unwrap_or(1) as i64;
        let freq = visits.min(50) * 35;
        let recency = (hist_len - idx as i64).clamp(0, 200);
        let label = if entry.title.is_empty() {
            clean_url.trim_end_matches('/').to_owned()
        } else {
            entry.title.clone()
        };
        push(Suggestion {
            value: entry.url.clone(),
            label,
            subtitle: if host.is_empty() {
                "History".to_owned()
            } else {
                format!("{host} · History")
            },
            kind: SuggestionKind::History,
            inline_suffix,
            score: match_bonus + recency + freq + 200,
        });
    }

    let mut out: Vec<Suggestion> = best.into_values().collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
    out.truncate(limit);
    out
}

/// Only HTTP(S) can be launched by the omnibox or a popup. Never turn a
/// rejected URI, filesystem path or embedded credential into a search.
pub fn web_url(raw: &str) -> Option<Url> {
    let u = Url::parse(raw).ok()?;
    (matches!(u.scheme(), "https" | "http")
        && u.has_host()
        && u.username().is_empty()
        && u.password().is_none())
    .then_some(u)
}

#[cfg(test)]
fn destination(raw: &str) -> Option<Url> {
    destination_for(raw, &crate::store::Settings::default().search)
}

pub fn destination_for(raw: &str, search: &str) -> Option<Url> {
    let s = raw.trim();
    if s.is_empty()
        || s.contains(['\\', '\0'])
        || s.starts_with('/')
        || s.chars().any(char::is_control)
    {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return web_url(s);
    }
    let authority = s.split(['/', '?', '#']).next()?;
    // A URI or userinfo with a space in it must not leak into a search.
    if let Some((prefix, _)) = authority.split_once(':')
        && !prefix.contains(char::is_whitespace)
        && !prefix.contains('.')
        && !prefix.eq_ignore_ascii_case("localhost")
        && !prefix.starts_with('[')
    {
        return None;
    }
    if authority.starts_with('@') {
        return None;
    }
    if !authority.contains(char::is_whitespace) {
        let local = lower.starts_with("localhost:")
            || authority.eq_ignore_ascii_case("localhost")
            || authority.starts_with("127.")
            || authority.starts_with("[::1]");
        if local || authority.contains('.') || authority.starts_with('[') {
            let scheme = if local { "http" } else { "https" };
            let u = web_url(&format!("{scheme}://{s}"))?;
            if local
                && !matches!(u.host_str(), Some("localhost" | "[::1]"))
                && !matches!(u.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            {
                return None;
            }
            return Some(u);
        }
        if authority.contains([':', '@']) {
            return None;
        }
    }
    let base = match search {
        "google" => "https://www.google.com/search",
        "bing" => "https://www.bing.com/search",
        "duckduckgo" => "https://duckduckgo.com/",
        _ => return None,
    };
    let mut search = Url::parse(base).ok()?;
    search.query_pairs_mut().append_pair("q", s);
    Some(search)
}

pub fn home_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path.split(['?', '#']).next()? {
        "" | "index.html" => Some((
            "text/html; charset=utf-8",
            include_bytes!("../assets/index.html"),
        )),
        _ => None,
    }
}

const FILTERS: &str = include_str!("../assets/filters.txt");

#[cfg(test)]
pub fn resource_patterns() -> Vec<String> {
    let mut list = vec![format!("{HOME}*")];
    for rule in FILTERS.lines().filter_map(|r| r.strip_prefix("||")) {
        let host = rule.split(['^', '/']).next().unwrap_or_default();
        let pattern = format!("*://*{host}/*");
        if !list.contains(&pattern) {
            list.push(pattern);
        }
    }
    list
}

pub struct Shield {
    ads: Engine,
    trackers: Engine,
    store: Rc<Store>,
}

impl Shield {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_store(Rc::default())
    }

    pub fn with_store(store: Rc<Store>) -> Self {
        fn engine(source: &str) -> Engine {
            let mut rules = FilterSet::new(false);
            rules.add_filter_list(source.to_owned(), Default::default());
            Engine::new_with_filter_set(rules)
        }
        let (ads, trackers) = FILTERS
            .split_once("! Trackers")
            .expect("embedded filter sections");
        Self {
            ads: engine(ads),
            trackers: engine(trackers),
            store,
        }
    }

    fn filters(&self, page: &Url) -> (bool, bool) {
        let data = self.store.data.borrow();
        if page
            .host_str()
            .is_some_and(|host| data.exceptions.iter().any(|h| h == host))
        {
            (false, false)
        } else {
            (data.settings.ads, data.settings.trackers)
        }
    }

    pub fn enabled(&self, page: &Url) -> bool {
        self.filters(page) != (false, false)
    }

    pub fn configured(&self) -> bool {
        let data = self.store.data.borrow();
        data.settings.ads || data.settings.trackers
    }

    pub fn toggle(&self, page: &Url) -> Result<(), String> {
        if !self.configured() {
            return Err("Enable ad or tracker blocking in Privacy first.".into());
        }
        if let Some(host) = page.host_str() {
            let paused = self
                .store
                .data
                .borrow()
                .exceptions
                .iter()
                .any(|h| h == host);
            self.store
                .action(&serde_json::json!({"action":"exception","host":host,"enabled":!paused}))?;
        }
        Ok(())
    }

    pub fn blocks(&self, page: &Url, target: &str, kind: &str, method: &str) -> bool {
        let (ads, trackers) = self.filters(page);
        (ads || trackers)
            && Request::new(target, page.as_str(), kind, method).is_ok_and(|r| {
                (ads && self.ads.check_network_request(&r).should_block())
                    || (trackers && self.trackers.check_network_request(&r).should_block())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_provider_only_applies_to_searches() {
        assert!(destination_for("a & b", "off").is_none());
        for (provider, search) in [
            ("google", "https://www.google.com/search?q=a+%26+b"),
            ("duckduckgo", "https://duckduckgo.com/?q=a+%26+b"),
            ("bing", "https://www.bing.com/search?q=a+%26+b"),
        ] {
            assert_eq!(destination_for("a & b", provider).unwrap().as_str(), search);
            assert_eq!(
                destination_for("localhost:3000", provider)
                    .unwrap()
                    .as_str(),
                "http://localhost:3000/"
            );
            assert!(destination_for("https://a:b@example.com", provider).is_none());
            assert!(destination_for("file:///private", provider).is_none());
        }
    }

    #[test]
    fn both_default_boxes_search_google_and_keep_urls_direct() {
        let settings = crate::store::Settings::default();
        for provider in [&settings.home_search, &settings.search] {
            for query in ["nicheloom", "youtube"] {
                assert_eq!(
                    destination_for(query, provider).unwrap().as_str(),
                    format!("https://www.google.com/search?q={query}")
                );
            }
            assert_eq!(
                destination_for("youtube.com", provider).unwrap().as_str(),
                "https://youtube.com/"
            );
        }
    }

    #[test]
    fn live_filter_switches_and_shared_exceptions() {
        let store = Rc::new(Store::default());
        let shield = Shield::with_store(store.clone());
        let page = destination("news.example").unwrap();
        let blocks = |url| shield.blocks(&page, url, "script", "GET");
        let switch = |key: &str, value: bool| {
            store
                .action(&serde_json::json!({"action":"set","key":key,"value":value}))
                .unwrap()
        };
        let ad = "https://ad.doubleclick.net/banner.js";
        let tracker = "https://www.google-analytics.com/collect";
        switch("ads", false);
        assert!(!blocks(ad));
        assert!(blocks(tracker));
        switch("trackers", false);
        assert!(!shield.enabled(&page));
        assert!(!blocks(tracker));
        assert!(shield.toggle(&page).is_err());
        assert!(store.data.borrow().exceptions.is_empty());
        switch("ads", true);
        assert!(blocks(ad));
        assert!(!blocks(tracker));
        switch("trackers", true);
        shield.toggle(&page).unwrap();
        assert!(!blocks(ad) && !blocks(tracker));
        assert_eq!(
            store.snapshot()["exceptions"],
            serde_json::json!(["news.example"])
        );
        store
            .action(
                &serde_json::json!({"action":"exception","host":"news.example","enabled":false}),
            )
            .unwrap();
        assert!(blocks(ad) && blocks(tracker));
    }

    #[test]
    fn route_input() {
        assert_eq!(
            destination(" example.org/news ").unwrap().as_str(),
            "https://example.org/news"
        );
        assert_eq!(destination("localhost:3000/").unwrap().scheme(), "http");
        assert_eq!(destination("[::1]:8080").unwrap().scheme(), "http");
        assert_eq!(
            destination("https://bücher.example").unwrap().host_str(),
            Some("xn--bcher-kva.example")
        );
        assert_eq!(
            destination("rust & glass?").unwrap().as_str(),
            "https://www.google.com/search?q=rust+%26+glass%3F"
        );
        assert_eq!(destination("example.org:8443").unwrap().port(), Some(8443));
        assert_eq!(destination("http://example.com").unwrap().scheme(), "http");
        for bad in [
            "javascript:alert(1)",
            "javascript:alert('my notes')",
            "data:text/plain,private data",
            "me:private words@site.test",
            "file:///C:/",
            "data:text/html,hello",
            "https://",
            "ftp://test.org",
            "https://me:pass@site.test",
            "C:\\file.txt",
            "127.example.org",
            "",
            "  ",
        ] {
            assert!(
                destination(bad).is_none(),
                "unexpected navigation for {bad}"
            );
        }
    }
    #[test]
    fn local_pages_and_resource_filters() {
        for name in ["", "index.html", "index.html?version=2"] {
            assert!(!home_asset(name).unwrap().1.is_empty());
        }
        assert!(home_asset("../Cargo.lock").is_none());
        assert!(home_asset("home.js").is_none());
        assert!(home_asset("home.css").is_none());
        let patterns = resource_patterns();
        assert_eq!(patterns[0], format!("{HOME}*"));
        assert!(patterns.iter().any(|p| p == "*://*doubleclick.net/*"));
        assert!(patterns.iter().all(|p| p != "*"));
        let site = destination("news.example").unwrap();
        let shield = Shield::new();
        assert!(shield.blocks(
            &site,
            "https://www.facebook.com/tr/?event=test",
            "xmlhttprequest",
            "POST"
        ));
        assert!(!shield.blocks(
            &site,
            "https://www.facebook.com/about",
            "xmlhttprequest",
            "GET"
        ));
    }
    #[test]
    fn per_host_rules() {
        let a = destination("news.example").unwrap();
        let b = destination("other.example").unwrap();
        let filter = Shield::new();
        let ad = "https://ad.doubleclick.net/banner.js";
        assert!(filter.blocks(&a, ad, "script", "GET"));
        assert!(!filter.blocks(&a, "https://news.example/script.js", "script", "GET"));
        assert!(!filter.blocks(&a, "https://images.other.example/car.jpg", "image", "GET"));
        filter.toggle(&a).unwrap();
        assert!(!filter.blocks(&a, ad, "script", "GET"));
        assert!(filter.blocks(&b, ad, "script", "GET"));
        filter.toggle(&a).unwrap();
        assert!(filter.blocks(&a, ad, "script", "GET"));
        assert!(!filter.blocks(
            &destination("doubleclick.net").unwrap(),
            ad,
            "script",
            "GET"
        ));
    }

    #[test]
    fn suggest_handles_empty_whitespace_and_zero_limit() {
        let store = Store::default();
        store.record_typed("rust programming");
        assert!(store.suggestions("", 5).is_empty());
        assert!(store.suggestions("   \t  ", 5).is_empty());
        assert!(store.suggestions("rust", 0).is_empty());
    }

    #[test]
    fn suggest_ranks_prefix_recency_and_frequency() {
        let store = Store::default();
        store.record_typed("rust async");
        store.record_typed("rust book");
        store.record_typed("rust book");
        store.record_typed("rust book");
        store.record_typed("learn rust");
        let results = store.suggestions("rust", 5);
        assert_eq!(results.len(), 3);
        // Most frequent + prefix match beats less frequent and non-prefix match.
        assert_eq!(results[0].value, "rust book");
        assert_eq!(results[0].inline_suffix.as_deref(), Some(" book"));
        assert_eq!(results[1].value, "rust async");
        assert_eq!(results[2].value, "learn rust");
        assert!(results[2].inline_suffix.is_none());
    }

    #[test]
    fn suggest_dedupes_bookmarks_and_history_and_classifies_url_vs_query() {
        let store = Store::default();
        store.visit("https://github.com/rust-lang/rust", "Rust GitHub");
        store
            .toggle_bookmark("https://github.com/rust-lang/rust", "Rust Repo")
            .unwrap();
        store.record_typed("github.com");
        store.record_typed("github actions guide");
        let results = store.suggestions("github", 10);
        // Bookmark and history for same URL should be deduped into one entry.
        let repo_count = results
            .iter()
            .filter(|s| s.value == "https://github.com/rust-lang/rust")
            .count();
        assert_eq!(repo_count, 1);
        let repo = results
            .iter()
            .find(|s| s.value == "https://github.com/rust-lang/rust")
            .unwrap();
        assert_eq!(repo.kind, SuggestionKind::Bookmark);
        assert_eq!(
            results
                .iter()
                .find(|s| s.value == "github.com")
                .unwrap()
                .kind,
            SuggestionKind::Url
        );
        assert_eq!(
            results
                .iter()
                .find(|s| s.value == "github actions guide")
                .unwrap()
                .kind,
            SuggestionKind::TypedQuery
        );
        assert!(store.inline_completion("github").is_some());
    }

    #[test]
    fn suggest_remove_and_clear_typed_respects_record_history() {
        let store = Store::default();
        store.record_typed("weather today");
        store.record_typed("weather tomorrow");
        assert_eq!(store.suggestions("weather", 5).len(), 2);
        store.remove_typed("weather today");
        assert_eq!(store.suggestions("weather", 5).len(), 1);
        store.clear_typed();
        assert!(store.suggestions("weather", 5).is_empty());
        store
            .action(&serde_json::json!({"action":"set","key":"record_history","value":false}))
            .unwrap();
        store.record_typed("private query");
        assert!(store.suggestions("private", 5).is_empty());
    }
}
