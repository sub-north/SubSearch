use crate::store::Store;
use adblock::{Engine, lists::FilterSet, request::Request};
use std::rc::Rc;
use url::Url;

pub const HOME: &str = "https://start.glass.invalid/";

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
}
