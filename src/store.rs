//! Local profile. Publish a mutation only after committing its replacement file.
use crate::navigation::web_url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::RefCell,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use url::{Host, Url};

const MAX_HISTORY: usize = 500;
const MAX_BOOKMARKS: usize = 1000;
const MAX_RULES: usize = 512;
const MAX_TYPED: usize = 250;
const MAX_BYTES: usize = 16 * 1024 * 1024;
// The 0.6 reader rejects unknown JSON fields. Keep the one bit that distinguishes
// an explicit return to the old defaults outside its profile schema.
const SEARCH_OVERRIDE: &str = "search-pair-chosen";

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub mode: String,
    pub toolbar_opacity: u8,
    pub home_opacity: u8,
    pub tint: String,
    pub image: String,
    pub image_opacity: u8,
    pub ads: bool,
    pub trackers: bool,
    pub record_history: bool,
    pub translate: bool,
    pub sleep_minutes: u16,
    pub search: String,
    pub home_search: String,
    pub auto_group: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: "clear".into(),
            toolbar_opacity: 86,
            home_opacity: 89,
            tint: "#0b0e14".into(),
            image: String::new(),
            image_opacity: 65,
            ads: true,
            trackers: true,
            record_history: true,
            translate: false,
            sleep_minutes: 5,
            search: "google".into(),
            home_search: "google".into(),
            auto_group: false,
        }
    }
}

impl Settings {
    pub fn snapshot_bool(&self, key: &str) -> bool {
        match key {
            "ads" => self.ads,
            "trackers" => self.trackers,
            "record_history" => self.record_history,
            "translate" => self.translate,
            "auto_group" => self.auto_group,
            _ => false,
        }
    }
    fn legacy_search_pair(&self) -> bool {
        self.search == "duckduckgo" && self.home_search == "google"
    }

    fn valid(&self) -> bool {
        matches!(self.mode.as_str(), "clear" | "frosted" | "solid")
            && (25..=100).contains(&self.toolbar_opacity)
            && self.home_opacity <= 100
            && self.image_opacity <= 100
            && self.tint.len() == 7
            && self.tint.starts_with('#')
            && self.tint[1..].bytes().all(|c| c.is_ascii_hexdigit())
            && (self.image.is_empty() || local_path(&self.image))
            && self.sleep_minutes <= 1440
            && matches!(self.search.as_str(), "duckduckgo" | "google" | "bing")
            && matches!(
                self.home_search.as_str(),
                "google" | "duckduckgo" | "bing" | "off"
            )
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        if key == "image" && value.as_str() != Some("") {
            return Err("Select a local image using the file picker.".into());
        }
        let mut settings = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        *settings.get_mut(key).ok_or("Unknown setting.")? = value.clone();
        *self = serde_json::from_value(settings).map_err(|_| "Invalid setting.")?;
        if !self.valid() {
            return Err("Setting outside the supported range.".into());
        }
        Ok(())
    }
}

fn local_path(path: &str) -> bool {
    // Windows drive-absolute paths only. Never open UNC or device paths on startup.
    matches!(path.as_bytes(), [drive,b':',b'/'|b'\\',_,..] if drive.is_ascii_alphabetic())
        && path.len() <= 32768
        && !path[2..].contains(':')
        && !path.chars().any(char::is_control)
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub time: u64,
}

impl Entry {
    fn new(url: Url, title: &str) -> Self {
        Self {
            url: url.into(),
            title: title
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect(),
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Permission {
    pub origin: String,
    pub kind: String,
    pub state: String,
}

fn valid_kind(kind: &str) -> bool {
    matches!(
        kind,
        "camera" | "microphone" | "location" | "notifications" | "clipboard"
    )
}

pub fn library_url(raw: &str) -> Result<Url, String> {
    if raw.len() <= 4096
        && !raw.chars().any(char::is_control)
        && let Some(url) = web_url(raw)
        && url.as_str().len() <= 4096
        && let Some(host) = url.host_str()
        && !host.trim_end_matches('.').ends_with(".glass.invalid")
    {
        return Ok(url);
    }
    Err("Enter a valid HTTP or HTTPS web address.".into())
}

fn origin(raw: &str) -> Result<String, String> {
    let url = library_url(raw)?;
    // Reject paths before URL normalization can turn a dot segment into "/".
    let authority = raw.strip_suffix('/').unwrap_or(raw).split_once("://");
    if !matches!(authority,Some((scheme, host)) if scheme.eq_ignore_ascii_case(url.scheme())
        && !host.is_empty() && !host.contains(['/', '\\', '?', '#', '@']) && !host.contains(char::is_whitespace))
    {
        return Err("Enter an origin without a path, query or fragment.".into());
    }
    Ok(url.origin().ascii_serialization())
}

fn hostname(raw: &str) -> Result<String, String> {
    fn valid_domain(name: &str) -> bool {
        name.len() <= 253
            && name
                .strip_suffix('.')
                .unwrap_or(name)
                .split('.')
                .all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
    }
    if raw.len() <= 1024
        && let Ok(host) = Host::parse(raw)
        && !matches!(&host,Host::Domain(name) if !valid_domain(name))
    {
        return Ok(host.to_string());
    }
    Err("Enter a hostname without a port or path.".into())
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Data {
    pub settings: Settings,
    pub bookmarks: Vec<Entry>,
    pub history: Vec<Entry>,
    pub exceptions: Vec<String>,
    pub permissions: Vec<Permission>,
}

impl Data {
    fn valid(&self) -> bool {
        self.settings.valid()
            && self.history.len() <= MAX_HISTORY
            && self.bookmarks.len() <= MAX_BOOKMARKS
            && self.exceptions.len() <= MAX_RULES
            && self.permissions.len() <= MAX_RULES
            && self.history.iter().chain(&self.bookmarks).all(|e| {
                e.title.chars().count() <= 256
                    && library_url(&e.url).is_ok_and(|url| url.as_str() == e.url)
            })
            && self
                .exceptions
                .iter()
                .all(|h| hostname(h).as_ref() == Ok(h))
            && self.permissions.iter().all(|p| {
                valid_kind(&p.kind)
                    && matches!(p.state.as_str(), "allow" | "deny")
                    && origin(&p.origin).as_ref() == Ok(&p.origin)
            })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TypedEntry {
    pub text: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub is_url: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SuggestionLog {
    #[serde(default)]
    pub typed: Vec<TypedEntry>,
    #[serde(default)]
    pub visit_counts: std::collections::BTreeMap<String, u32>,
}

#[derive(Default)]
pub struct Store {
    pub data: RefCell<Data>,
    suggestion_log: RefCell<SuggestionLog>,
    path: Option<PathBuf>,
    load_error: Option<String>,
    save_error: RefCell<Option<String>>,
    visit_notice: RefCell<Option<String>>,
    visit_failed: std::cell::Cell<bool>,
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("glass.json");
        let mut store = Self::default();
        match read_data(&path) {
            Ok(mut data) => {
                // Older releases saved defaults even when only history changed.
                // Apply the update in memory until the next normal profile save.
                if data.settings.legacy_search_pair()
                    && matches!(dir.join(SEARCH_OVERRIDE).try_exists(), Ok(false))
                {
                    data.settings.search = "google".into();
                }
                *store.data.get_mut() = data;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => {
                store.load_error = Some(format!(
                    "Could not read glass.json. The original file was preserved. {e}"
                ))
            }
        }
        if let Ok(file) = File::open(dir.join("suggestions.json")) {
            let mut bytes = Vec::new();
            if file
                .take((MAX_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .is_ok()
                && bytes.len() <= MAX_BYTES
                && let Ok(log) = serde_json::from_slice::<SuggestionLog>(&bytes)
            {
                *store.suggestion_log.get_mut() = log;
            }
        }
        store.path = Some(path);
        store
    }

    pub fn error(&self) -> Option<String> {
        self.load_error
            .clone()
            .or_else(|| self.save_error.borrow().clone())
    }

    pub fn snapshot(&self) -> Value {
        let mut state =
            serde_json::to_value(&*self.data.borrow()).expect("profile fields are JSON values");
        if let Some(error) = self.error() {
            state["error"] = Value::String(error);
        }
        state
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let result = write_data(path, &*self.data.borrow())
            .map_err(|e| format!("Could not save glass.json. {e}"));
        *self.save_error.borrow_mut() = result.as_ref().err().cloned();
        result
    }

    fn update(&self, change: impl FnOnce(&mut Data) -> Result<(), String>) -> Result<(), String> {
        let mut next = self.data.borrow().clone();
        change(&mut next)?;
        if next == *self.data.borrow() {
            return Ok(());
        }
        let old = self.data.replace(next);
        if let Err(error) = self.save() {
            self.data.replace(old);
            return Err(error);
        }
        Ok(())
    }

    pub fn set_image(&self, path: &str) -> Result<(), String> {
        if !local_path(path) {
            return Err("Choose an image on a local drive.".into());
        }
        self.update(|data| {
            data.settings.image = path.to_owned();
            Ok(())
        })
    }

    fn save_suggestions(&self) {
        let Some(path) = &self.path else { return };
        let _ = write_data(
            &path.with_file_name("suggestions.json"),
            &*self.suggestion_log.borrow(),
        );
    }

    pub fn record_typed(&self, raw: &str) {
        if !self.data.borrow().settings.record_history {
            return;
        }
        let text: String = raw
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(256)
            .collect();
        if text.is_empty() {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let is_url = crate::navigation::looks_like_url(&text);
        {
            let mut log = self.suggestion_log.borrow_mut();
            let count = if let Some(pos) = log
                .typed
                .iter()
                .position(|e| e.text.eq_ignore_ascii_case(&text))
            {
                let prev = log.typed.remove(pos);
                prev.count.saturating_add(1)
            } else {
                1
            };
            log.typed.insert(
                0,
                TypedEntry {
                    text,
                    count,
                    time: now,
                    is_url,
                },
            );
            log.typed.truncate(MAX_TYPED);
        }
        self.save_suggestions();
    }

    pub fn remove_typed(&self, raw: &str) {
        let target = raw.trim();
        let changed = {
            let mut log = self.suggestion_log.borrow_mut();
            let before = log.typed.len();
            log.typed
                .retain(|e| !e.text.eq_ignore_ascii_case(target));
            log.typed.len() != before
        };
        if changed {
            self.save_suggestions();
        }
    }

    pub fn clear_typed(&self) {
        let changed = {
            let mut log = self.suggestion_log.borrow_mut();
            let had = !log.typed.is_empty();
            log.typed.clear();
            had
        };
        if changed {
            self.save_suggestions();
        }
    }

    pub fn suggestions(&self, prefix: &str, limit: usize) -> Vec<crate::navigation::Suggestion> {
        let data = self.data.borrow();
        let log = self.suggestion_log.borrow();
        crate::navigation::suggest(
            prefix,
            &log.typed,
            &data.bookmarks,
            &data.history,
            &log.visit_counts,
            limit,
        )
    }

    pub fn inline_completion(&self, prefix: &str) -> Option<String> {
        self.suggestions(prefix, 4)
            .into_iter()
            .find_map(|s| s.inline_suffix)
    }

    pub fn visit(&self, url: &str, title: &str) {
        if !self.data.borrow().settings.record_history {
            return;
        }
        let Ok(url) = library_url(url) else { return };
        let entry = Entry::new(url, title);
        if self
            .data
            .borrow()
            .history
            .first()
            .is_some_and(|e| e.url == entry.url && e.title == entry.title)
        {
            return;
        }
        {
            let mut log = self.suggestion_log.borrow_mut();
            let count = log.visit_counts.entry(entry.url.clone()).or_insert(0);
            *count = count.saturating_add(1);
            if log.visit_counts.len() > 512 {
                let mut pairs: Vec<(String, u32)> = log
                    .visit_counts
                    .iter()
                    .map(|(k, v)| (k.clone(), *v))
                    .collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1));
                pairs.truncate(384);
                log.visit_counts = pairs.into_iter().collect();
            }
        }
        // Report the first failure of an episode without interrupting each page.
        let result = self.update(|data| {
            data.history.retain(|e| e.url != entry.url);
            data.history.insert(0, entry);
            data.history.truncate(MAX_HISTORY);
            Ok(())
        });
        if result.is_ok() {
            self.save_suggestions();
        }
        let failed_before = self.visit_failed.replace(result.is_err());
        if let Err(e) = result
            && !failed_before
        {
            self.visit_notice
                .replace(Some(format!("Could not save this visit. {e}")));
        }
    }
    pub fn take_visit_notice(&self) -> Option<String> {
        self.visit_notice.take()
    }

    pub fn toggle_bookmark(&self, url: &str, title: &str) -> Result<bool, String> {
        self.bookmark(url, title, true)
    }

    fn bookmark(&self, url: &str, title: &str, toggle: bool) -> Result<bool, String> {
        let url = library_url(url)?;
        let mut added = false;
        self.update(|data| {
            if let Some(index) = data.bookmarks.iter().position(|e| e.url == url.as_str()) {
                if toggle {
                    data.bookmarks.remove(index);
                    return Ok(());
                }
                let entry = Entry::new(url, title);
                data.bookmarks[index].title = entry.title;
            } else {
                if data.bookmarks.len() >= MAX_BOOKMARKS {
                    return Err("Bookmark limit reached.".into());
                }
                data.bookmarks.insert(0, Entry::new(url, title));
            }
            added = true;
            Ok(())
        })?;
        Ok(added)
    }

    pub fn permission(&self, raw: &str, kind: &str) -> String {
        if let Ok(origin) = origin(raw)
            && let Some(rule) = self
                .data
                .borrow()
                .permissions
                .iter()
                .find(|p| p.origin == origin && p.kind == kind)
        {
            return rule.state.clone();
        }
        "ask".into()
    }

    pub fn action(&self, msg: &Value) -> Result<(), String> {
        let field = |key: &str| msg[key].as_str().ok_or("Missing text field.");
        let action = field("action")?;
        if action == "bookmark" {
            return self
                .bookmark(field("url")?, field("title")?, false)
                .map(|_| ());
        }
        self.update(|data| {
            match action {
                "set" => {
                    let key = field("key")?;
                    data.settings.set(key, &msg["value"])?;
                    if matches!(key, "search" | "home_search")
                        && data.settings.legacy_search_pair()
                        && let Some(path) = &self.path
                        && let Err(e) = File::create_new(path.with_file_name(SEARCH_OVERRIDE))
                        && e.kind() != io::ErrorKind::AlreadyExists
                    {
                        return Err(format!("Could not remember your search choice. {e}"));
                    }
                }
                "removeBookmark" | "removeHistory" => {
                    let url = library_url(field("url")?)?;
                    let entries = if action == "removeHistory" {
                        &mut data.history
                    } else {
                        &mut data.bookmarks
                    };
                    entries.retain(|e| e.url != url.as_str());
                }
                "clearHistory" => data.history.clear(),
                "exception" => {
                    let host = hostname(field("host")?.trim())?;
                    let enabled = msg["enabled"].as_bool().ok_or("Invalid exception.")?;
                    if !enabled {
                        data.exceptions.retain(|h| h != &host);
                    } else if !data.exceptions.contains(&host) {
                        if data.exceptions.len() >= MAX_RULES {
                            return Err("Exception limit reached.".into());
                        }
                        data.exceptions.push(host);
                    }
                }
                "permission" => {
                    let origin = origin(field("origin")?)?;
                    let kind = field("kind")?;
                    let state = field("state")?;
                    if !valid_kind(kind) || !matches!(state, "ask" | "allow" | "deny") {
                        return Err("Invalid permission.".into());
                    }
                    let rules = &mut data.permissions;
                    if let Some(index) = rules
                        .iter()
                        .position(|p| p.origin == origin && p.kind == kind)
                    {
                        if state == "ask" {
                            rules.remove(index);
                        } else {
                            rules[index].state = state.to_owned();
                        }
                    } else if state != "ask" {
                        if rules.len() >= MAX_RULES {
                            return Err("Permission limit reached.".into());
                        }
                        rules.push(Permission {
                            origin,
                            kind: kind.into(),
                            state: state.into(),
                        });
                    }
                }
                _ => return Err("Unknown settings action.".into()),
            }
            Ok(())
        })
    }
}

fn read_data(path: &Path) -> io::Result<Data> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() <= MAX_BYTES {
        let data: Data = serde_json::from_slice(&bytes)?;
        if data.valid() {
            return Ok(data);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid or oversized profile.",
    ))
}

pub fn write_data(path: &Path, data: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    if bytes.len() > MAX_BYTES {
        return Err(io::Error::other("Profile size limit reached."));
    }
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    // A same-directory rename replaces the destination atomically on Windows and Unix.
    // Never unlink a good profile to retry a failed replacement.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = dir.join(format!(".glass-{}-{stamp}.tmp", std::process::id()));
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_dir() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("glass-test-{}-{unique}", std::process::id()));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn old_default_pair_upgrades_and_can_be_chosen_again() {
        let dir = test_dir();
        let path = dir.join("glass.json");
        let legacy = json!({
            "settings":{"search":"duckduckgo","home_search":"google","home_opacity":52},
            "bookmarks":[{"url":"https://example.org/","title":"Example","time":1}]
        });
        write_data(&path, &legacy).unwrap();
        let store = Store::open(&dir);
        let settings = &store.snapshot()["settings"];
        assert_eq!(settings["search"], "google");
        assert_eq!(settings["home_search"], "google");
        assert_eq!(settings["home_opacity"], 52);
        store.visit("https://example.com/", "Example");
        let store = Store::open(&dir);
        assert_eq!(store.snapshot()["settings"]["search"], "google");
        assert_eq!(store.snapshot()["bookmarks"], legacy["bookmarks"]);
        store
            .action(&json!({"action":"set","key":"search","value":"duckduckgo"}))
            .unwrap();
        let reopened = Store::open(&dir);
        assert_eq!(reopened.snapshot()["settings"]["search"], "duckduckgo");
        assert_eq!(reopened.snapshot()["settings"]["home_search"], "google");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn custom_provider_pairs_are_preserved_on_upgrade() {
        let dir = test_dir();
        for (top, home) in [
            ("bing", "google"),
            ("duckduckgo", "off"),
            ("duckduckgo", "bing"),
            ("google", "duckduckgo"),
            ("duckduckgo", "duckduckgo"),
        ] {
            let settings = json!({"search":top, "home_search":home});
            write_data(&dir.join("glass.json"), &json!({"settings":settings})).unwrap();
            let state = Store::open(&dir).snapshot();
            assert_eq!(state["settings"]["search"], top);
            assert_eq!(state["settings"]["home_search"], home);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_validate_and_only_the_native_picker_can_add_images() {
        let store = Store::default();
        let before = store.snapshot();
        assert_eq!(before["settings"]["translate"], false);
        for (key, value) in [
            ("mode", json!("empty")),
            ("ads", json!("yes")),
            ("home_opacity", json!(101)),
            ("toolbar_opacity", json!(24)),
            ("image_opacity", json!(-1)),
            ("tint", json!("#00000z")),
            ("sleep_minutes", json!(1441)),
            ("search", json!("https://untrusted.example/")),
            ("image", json!(r"C:\a.png")),
            ("unknown", json!(true)),
        ] {
            assert!(
                store
                    .action(&json!({"action":"set","key":key,"value":value}))
                    .is_err(),
                "{key}"
            );
        }
        assert!(store.set_image(r"\\server\photo.png").is_err());
        assert_eq!(store.snapshot(), before);
        store.set_image(r"C:\images\photo.jpg").unwrap();
        assert_eq!(
            store.snapshot()["settings"]["image"],
            r"C:\images\photo.jpg"
        );
        store
            .action(&json!({"action":"set","key":"image","value":""}))
            .unwrap();
        assert_eq!(store.snapshot()["settings"]["image"], "");
    }

    #[test]
    fn changes_survive_reopen_and_removals_are_independent() {
        let dir = test_dir();
        let store = Store::open(&dir);
        store.visit("https://news.example", "News");
        assert!(
            store
                .toggle_bookmark("https://news.example", "News")
                .unwrap()
        );
        store
            .action(&json!({"action":"set","key":"toolbar_opacity","value":25}))
            .unwrap();
        store
            .action(&json!({"action":"exception","host":"NEWS.example","enabled":true}))
            .unwrap();
        let store = Store::open(&dir);
        let state = store.snapshot();
        assert_eq!(state["settings"]["toolbar_opacity"], 25);
        assert_eq!(state["exceptions"], json!(["news.example"]));
        assert_eq!(state["history"][0]["title"], "News");
        assert_eq!(state["bookmarks"][0]["url"], "https://news.example/");
        store
            .action(&json!({"action":"removeHistory","url":"https://news.example/"}))
            .unwrap();
        assert_eq!(store.snapshot()["bookmarks"], state["bookmarks"]);
        store
            .action(&json!({"action":"removeBookmark","url":"https://news.example/"}))
            .unwrap();
        let state = Store::open(&dir).snapshot();
        assert_eq!(state["bookmarks"], json!([]));
        assert_eq!(state["history"], json!([]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_profiles_are_never_overwritten_by_a_visit() {
        let dir = test_dir();
        let path = dir.join("glass.json");
        for bytes in [
            "{",
            r#"{"settings":{"tint":"bad"}}"#,
            r#"{"permissions":[{"origin":"file:///","kind":"camera","state":"allow"}]}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            let store = Store::open(&dir);
            store.visit("https://example.org/", "Example");
            assert!(store.snapshot()["error"].is_string());
            assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_write_is_reported_and_leaves_the_saved_profile_intact() {
        let dir = test_dir();
        let store = Store::open(&dir);
        store.visit("https://a.test/", "Earlier");
        let saved = store.snapshot();
        fs::rename(dir.join("glass.json"), dir.join("original")).unwrap();
        fs::create_dir(dir.join("glass.json")).unwrap();
        store.visit("https://failed.test/", "Failed");
        assert!(store.toggle_bookmark("https://a.test/", "A").is_err());
        assert!(store.error().is_some());
        assert_eq!(store.snapshot()["bookmarks"], json!([]));
        fs::remove_dir(dir.join("glass.json")).unwrap();
        fs::rename(dir.join("original"), dir.join("glass.json")).unwrap();
        assert_eq!(Store::open(&dir).snapshot(), saved);
        store.toggle_bookmark("https://a.test/", "A").unwrap();
        assert!(store.error().is_none());
        assert!(store.take_visit_notice().is_some());
        assert!(store.take_visit_notice().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_is_recent_unique_bounded_and_optional() {
        let store = Store::default();
        for i in 0..501 {
            store.visit(&format!("https://example.org/{i}"), "Visit");
        }
        store.visit("https://example.org/1", "Updated");
        let saved = store.snapshot();
        assert_eq!(saved["history"].as_array().unwrap().len(), 500);
        assert_eq!(saved["history"][0]["title"], "Updated");
        assert_eq!(saved["history"][499]["url"], "https://example.org/2");
        store
            .action(&json!({"action":"set","key":"record_history","value":false}))
            .unwrap();
        store.visit("https://example.org/private", "Hidden");
        assert_eq!(store.snapshot()["history"], saved["history"]);
        store.action(&json!({"action":"clearHistory"})).unwrap();
        assert_eq!(store.snapshot()["history"], json!([]));
    }

    #[test]
    fn library_ignores_non_web_internal_and_credential_urls() {
        let store = Store::default();
        for url in [
            "file:///test",
            "https://user:pw@site.test/",
            "https://settings.glass.invalid/",
            "https://start.glass.invalid/",
            "data:,x",
        ] {
            store.visit(url, "Invalid");
            assert!(store.toggle_bookmark(url, "Invalid").is_err());
        }
        assert_eq!(store.snapshot()["history"], json!([]));
        for host in [
            "",
            "https://example.org",
            "user@example.com",
            "*.test",
            "example.org:8000",
        ] {
            assert!(
                store
                    .action(&json!({"action":"exception","host":host,"enabled":true}))
                    .is_err()
            );
        }
    }

    #[test]
    fn saving_an_existing_bookmark_updates_the_title_without_toggling() {
        let store = Store::default();
        let url = "https://site.test/";
        for title in ["Original", "Updated"] {
            store
                .action(&json!({"action":"bookmark","url":url,"title":title}))
                .unwrap();
        }
        let bookmarks = &store.snapshot()["bookmarks"];
        assert_eq!(bookmarks.as_array().unwrap().len(), 1);
        assert_eq!(bookmarks[0]["title"], "Updated");
        assert!(!store.toggle_bookmark(url, "Updated").unwrap());
        assert_eq!(store.snapshot()["bookmarks"], json!([]));
    }

    #[test]
    fn duplicate_events_do_not_touch_the_profile() {
        let dir = test_dir();
        let store = Store::open(&dir);
        let permission = |kind: &str| {
            store.action(&json!({"action":"permission","origin":"https://site.test","kind":kind,"state":"deny"}))
        };
        permission("camera").unwrap();
        permission("location").unwrap();
        store.visit("https://site.test/", "Example");
        // With the destination blocked even a redundant replacement would fail.
        fs::remove_file(dir.join("glass.json")).unwrap();
        fs::create_dir(dir.join("glass.json")).unwrap();
        store.visit("https://site.test/", "Example");
        assert!(store.error().is_none());
        store
            .action(&json!({"action":"set","key":"ads","value":true}))
            .unwrap();
        permission("camera").unwrap();
        assert!(store.error().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn permissions_are_bound_to_exact_origins_and_kinds() {
        let store = Store::default();
        let set = |origin: &str, kind: &str, state: &str| {
            store.action(&json!({"action":"permission","origin":origin,"kind":kind,"state":state}))
        };
        let origin = "https://camera.example";
        for invalid in [
            "https:camera.example",
            "https://camera.example/path/..",
            "https://camera.example/.",
        ] {
            assert!(set(invalid, "camera", "allow").is_err(), "{invalid}");
        }
        assert!(set("https://camera.example/page", "camera", "allow").is_err());
        assert!(set(origin, "other", "allow").is_err());
        assert!(set(origin, "camera", "always").is_err());
        set("https://CAMERA.example:443/", "camera", "allow").unwrap();
        assert_eq!(store.permission(origin, "camera"), "allow");
        assert_eq!(store.permission("http://camera.example", "camera"), "ask");
        assert_eq!(store.permission(origin, "microphone"), "ask");
        set(origin, "camera", "deny").unwrap();
        assert_eq!(store.permission(origin, "camera"), "deny");
        set(origin, "camera", "ask").unwrap();
        assert_eq!(store.snapshot()["permissions"], json!([]));
    }
}

#[test]
fn old_settings_retain_choices_and_gain_home_defaults() {
    let data: Data = serde_json::from_value(serde_json::json!({"settings":{
        "search":"bing", "tint":"#0b2238","home_opacity":65,"toolbar_opacity":75
    }}))
    .unwrap();
    assert!(data.valid());
    assert_eq!(data.settings.search, "bing");
    assert_eq!(data.settings.home_search, "google");
    assert_eq!(data.settings.home_opacity, 65);
    assert!(!data.settings.auto_group);
}
