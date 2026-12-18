//! Standalone web apps: turn a website into its own lightweight Sub Search
//! window. Each app runs the existing WebView2 viewer engine with a dedicated
//! profile folder and is listed in a new local file, never in the browser
//! profile. Shortcuts and the Settings launch action start the original
//! launcher executable, which forwards the app id to the active signed build.
use crate::store::library_url;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(windows)]
mod window;
#[cfg(windows)]
pub use window::{popup, run};

/// Dedicated app-mode argument: `--sub-search-app <id>` or `--sub-search-app=<id>`.
pub const MODE_ARG: &str = "--sub-search-app";
/// Shared Sub Search profile folder under LocalAppData.
pub const PROFILE_DIR: &str = "SubSearchPreview08";
/// New local registry file. The browser profile files are never used for apps.
pub const REGISTRY_FILE: &str = "webapps.json";
/// Isolated app profiles (and their WebView2 folders) live below this folder.
pub const APPS_DIR: &str = "webapps";
pub const MAX_APPS: usize = 64;
const MAX_REGISTRY_BYTES: usize = 256 * 1024;
const MAX_NAME: usize = 64;
const MAX_ICON: usize = 8;
const MAX_ICON_BYTES: usize = 64;
const MAX_URL: usize = 4096;

/// One packaged web app. `icon` is a short glyph shown in Settings; the
/// shortcut and the window use the Sub Search icon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebApp {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub url: String,
}

/// Contents of `webapps.json` in the Sub Search profile folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub apps: Vec<WebApp>,
}

/// App-mode launch selected by the dedicated argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
}

/// Read the dedicated app-mode argument without touching normal browser flags.
/// A bare `--sub-search-app` is still app mode with an invalid empty id, so a
/// damaged shortcut reports an error instead of opening the normal browser.
pub fn parse_launch(args: impl IntoIterator<Item = OsString>) -> Option<App> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else { continue };
        let id = if text == MODE_ARG {
            args.next()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else if let Some(id) = text
            .strip_prefix(MODE_ARG)
            .and_then(|rest| rest.strip_prefix('='))
        {
            id.to_owned()
        } else {
            continue;
        };
        return Some(App { id });
    }
    None
}

/// Arguments the updater's build handoff must carry to the active build.
/// Only app mode survives the handoff; ordinary launch flags are not copied.
pub fn updater_args(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args = args.into_iter();
    let mut forwarded = Vec::new();
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else { continue };
        if text == MODE_ARG {
            if let Some(id) = args.next() {
                forwarded.push(arg);
                forwarded.push(id);
            }
            break;
        }
        if text
            .strip_prefix(MODE_ARG)
            .and_then(|rest| rest.strip_prefix('='))
            .is_some()
        {
            forwarded.push(arg);
            break;
        }
    }
    forwarded
}

/// App ids become folder names, so only lowercase ASCII, digits and inner
/// dashes are accepted.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub fn valid_name(name: &str) -> bool {
    let count = name.chars().count();
    (1..=MAX_NAME).contains(&count)
        && name == name.trim()
        && !name.ends_with('.')
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
}

fn valid_icon(icon: &str) -> bool {
    let count = icon.chars().count();
    (1..=MAX_ICON).contains(&count)
        && icon.len() <= MAX_ICON_BYTES
        && icon == icon.trim()
        && !icon.chars().any(char::is_control)
}

pub fn normalize_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    valid_name(name).then(|| name.to_owned()).ok_or_else(|| {
        "Enter a name of 1–64 characters without \\ / : * ? \" < > | or a trailing dot.".into()
    })
}

/// Icon is a short letter or emoji. Empty selects the first letter of the name.
pub fn normalize_icon(raw: &str, name: &str) -> Result<String, String> {
    let raw = raw.trim();
    let icon = if raw.is_empty() {
        name.chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "●".into())
    } else {
        raw.to_owned()
    };
    valid_icon(&icon)
        .then_some(icon)
        .ok_or_else(|| "Use a short icon of 1–8 characters.".into())
}

/// Validate and canonicalize an HTTP(S) address for an app. Internal pages,
/// embedded credentials and non-web schemes are rejected.
pub fn normalize_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.len() > MAX_URL || raw.chars().any(char::is_control) {
        return Err("Enter a valid HTTP or HTTPS address.".into());
    }
    let url = library_url(raw)?;
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if host == "glass.invalid" || host.ends_with(".glass.invalid") {
        return Err("Internal Sub Search pages cannot be packaged as apps.".into());
    }
    Ok(url.as_str().to_owned())
}

fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 24 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "app".into()
    } else {
        slug.into()
    }
}

fn app_id(name: &str, url: &str, salt: u32) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in name
        .bytes()
        .chain([0])
        .chain(url.bytes())
        .chain(salt.to_le_bytes())
    {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
    }
    format!("{}-{:08x}", slug(name), (hash ^ (hash >> 32)) as u32)
}

impl Registry {
    fn valid(&self) -> bool {
        self.apps.len() <= MAX_APPS
            && self.apps.iter().all(|app| {
                valid_id(&app.id)
                    && valid_name(&app.name)
                    && valid_icon(&app.icon)
                    && normalize_url(&app.url).as_deref() == Ok(app.url.as_str())
            })
            && self.apps.iter().enumerate().all(|(i, app)| {
                self.apps[..i].iter().all(|other| {
                    other.id != app.id && other.name.to_lowercase() != app.name.to_lowercase()
                })
            })
    }

    /// Read the registry. A missing file is an empty list; a damaged file is
    /// reported and left untouched so the next save never overwrites it.
    pub fn load(root: &Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        let file = match File::open(root.join(REGISTRY_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("Could not read {REGISTRY_FILE}. {error}")),
        };
        file.take(MAX_REGISTRY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Could not read {REGISTRY_FILE}. {error}"))?;
        if bytes.len() > MAX_REGISTRY_BYTES {
            return Err(format!(
                "{REGISTRY_FILE} is too large. The original file was preserved."
            ));
        }
        let registry: Self = serde_json::from_slice(&bytes).map_err(|error| {
            format!("{REGISTRY_FILE} is not valid. The original file was preserved. {error}")
        })?;
        if !registry.valid() {
            return Err(format!(
                "{REGISTRY_FILE} contains an invalid entry. The original file was preserved."
            ));
        }
        Ok(registry)
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        if !self.valid() {
            return Err("The web app list is invalid.".into());
        }
        crate::store::write_data(&root.join(REGISTRY_FILE), self)
            .map_err(|error| format!("Could not save {REGISTRY_FILE}. {error}"))
    }

    pub fn find(&self, id: &str) -> Option<&WebApp> {
        self.apps.iter().find(|app| app.id == id)
    }

    fn new_id(&self, name: &str, url: &str) -> String {
        let mut salt = 0u32;
        loop {
            let id = app_id(name, url, salt);
            if self.find(&id).is_none() {
                return id;
            }
            salt = salt.wrapping_add(1);
        }
    }

    pub fn insert(&mut self, name: &str, icon: &str, url: &str) -> Result<WebApp, String> {
        let name = normalize_name(name)?;
        let icon = normalize_icon(icon, &name)?;
        let url = normalize_url(url)?;
        if self
            .apps
            .iter()
            .any(|app| app.name.to_lowercase() == name.to_lowercase())
        {
            return Err("A web app with this name already exists.".into());
        }
        if self.apps.len() >= MAX_APPS {
            return Err(format!("The web app limit of {MAX_APPS} is reached."));
        }
        let id = self.new_id(&name, &url);
        let app = WebApp {
            id,
            name,
            icon,
            url,
        };
        self.apps.push(app.clone());
        Ok(app)
    }

    pub fn remove(&mut self, id: &str) -> Result<WebApp, String> {
        let index = self
            .apps
            .iter()
            .position(|app| app.id == id)
            .ok_or("That web app is no longer in the list.")?;
        Ok(self.apps.remove(index))
    }
}

/// `%LOCALAPPDATA%\SubSearchPreview08`, shared with the browser profile.
pub fn profile_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join(PROFILE_DIR))
}

/// Isolated profile folder (and WebView2 directory) for one app.
pub fn app_profile(root: &Path, id: &str) -> PathBuf {
    root.join(APPS_DIR).join(id)
}

fn launcher_path() -> Result<PathBuf, String> {
    #[cfg(windows)]
    if let Some(launcher) = crate::updates::launcher().filter(|path| path.is_file()) {
        return Ok(launcher);
    }
    std::env::current_exe().map_err(|_| "Could not find the Sub Search launcher.".into())
}

fn shortcut_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        window::shortcut_dirs()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Package one page. The registry entry, isolated profile placeholder and
/// shortcuts are created together; a shortcut failure rolls the entry back.
pub fn create(name: &str, icon: &str, url: &str) -> Result<WebApp, String> {
    let root = profile_root().ok_or("Sub Search cannot find its local app data folder.")?;
    create_in(&root, name, icon, url, &launcher_path()?, &shortcut_dirs())
}

fn create_in(
    root: &Path,
    name: &str,
    icon: &str,
    url: &str,
    launcher: &Path,
    dirs: &[PathBuf],
) -> Result<WebApp, String> {
    let mut registry = Registry::load(root)?;
    let app = registry.insert(name, icon, url)?;
    registry.save(root)?;
    #[cfg(windows)]
    if let Err(error) = window::publish_shortcuts(&app, launcher, dirs) {
        registry.apps.retain(|entry| entry.id != app.id);
        let _ = registry.save(root);
        let _ = window::remove_shortcuts(&app, dirs);
        return Err(error);
    }
    #[cfg(not(windows))]
    let _ = (launcher, dirs);
    Ok(app)
}

/// Remove the registry entry, its shortcuts and its own isolated profile
/// folder. The browser profile files are not touched.
pub fn remove(id: &str) -> Result<(), String> {
    let root = profile_root().ok_or("Sub Search cannot find its local app data folder.")?;
    remove_in(&root, id, &shortcut_dirs())
}

fn remove_in(root: &Path, id: &str, dirs: &[PathBuf]) -> Result<(), String> {
    if !valid_id(id) {
        return Err("This web app is not valid.".into());
    }
    let mut registry = Registry::load(root)?;
    let app = registry.remove(id)?;
    registry.save(root)?;
    #[cfg(windows)]
    let cleanup = window::remove_shortcuts(&app, dirs);
    #[cfg(not(windows))]
    let cleanup = {
        let _ = dirs;
        Ok(())
    };
    // Only this app's own folder is deleted. A running app may still hold its
    // WebView2 files; leftovers stay private to this id.
    let _ = fs::remove_dir_all(app_profile(root, &app.id));
    cleanup
}

pub fn list() -> Result<Vec<WebApp>, String> {
    let root = profile_root().ok_or("Sub Search cannot find its local app data folder.")?;
    Ok(Registry::load(&root)?.apps)
}

fn launch_command(launcher: &Path, id: &str) -> Command {
    let mut command = Command::new(launcher);
    command.arg(MODE_ARG).arg(id);
    if let Some(dir) = launcher.parent() {
        command.current_dir(dir);
    }
    command
}

/// Relaunch a packaged app through the original launcher so the updater's
/// active build selection applies exactly as it does for the browser.
pub fn launch(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("This web app is not valid.".into());
    }
    let root = profile_root().ok_or("Sub Search cannot find its local app data folder.")?;
    let registry = Registry::load(&root)?;
    if registry.find(id).is_none() {
        return Err("That web app is no longer in the list.".into());
    }
    launch_command(&launcher_path()?, id)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open the web app. {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_root(tag: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "subsearch-webapps-{tag}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn app_mode_parsing_accepts_only_the_dedicated_argument() {
        let app = parse_launch(os(&["--sub-search-app", "youtube-1a2b3c4d"]));
        assert_eq!(
            app,
            Some(App {
                id: "youtube-1a2b3c4d".into()
            })
        );
        assert_eq!(
            parse_launch(os(&["--sub-search-app=notes-0a1b2c3d"])),
            Some(App {
                id: "notes-0a1b2c3d".into()
            })
        );
        assert_eq!(
            parse_launch(os(&["--sub-search-app"])),
            Some(App { id: String::new() })
        );
        for normal in [
            &[][..],
            &["--candidate"][..],
            &["--load-home"][..],
            &["--bitwarden-check"][..],
            &["--sub-search-update-trial"][..],
            &["--other-app", "youtube-1a2b3c4d"][..],
        ] {
            assert_eq!(parse_launch(os(normal)), None, "{normal:?}");
        }
        assert_eq!(
            parse_launch([OsString::from("--sub-search-app"), OsString::from("id")]),
            Some(App { id: "id".into() })
        );
    }

    #[test]
    fn app_ids_are_safe_folder_names() {
        for valid in ["youtube-1a2b3c4d", "a", "my-app-2", "bbc-00000000"] {
            assert!(valid_id(valid), "{valid}");
        }
        for invalid in [
            "",
            "..",
            "a/b",
            "a\\b",
            "UPPER",
            "with space",
            "-lead",
            "trail-",
            "dots.",
            &"a".repeat(65),
        ] {
            assert!(!valid_id(invalid), "{invalid}");
        }
        // The bare argument is app mode but never a valid folder or launch.
        assert!(!valid_id(""));
    }

    #[test]
    fn updater_handoff_forwards_only_the_app_argument() {
        assert_eq!(
            updater_args(os(&["--sub-search-app", "youtube-1a2b3c4d"])),
            os(&["--sub-search-app", "youtube-1a2b3c4d"])
        );
        assert_eq!(
            updater_args(os(&[
                "--candidate",
                "--load-home",
                "--sub-search-app=notes-0a1b2c3d",
                "--unrelated"
            ])),
            os(&["--sub-search-app=notes-0a1b2c3d"])
        );
        for plain in [
            &["--candidate"][..],
            &["--load-home"][..],
            &["--sub-search-update-trial"][..],
            &["--bitwarden-check"][..],
        ] {
            assert!(updater_args(os(plain)).is_empty(), "{plain:?}");
        }
        // A missing id is not forwarded; the launcher reports the bad link.
        assert!(updater_args(os(&["--sub-search-app"])).is_empty());
        // What the handoff forwards parses back to the same app mode.
        let forwarded = updater_args(os(&["--sub-search-app", "youtube-1a2b3c4d"]));
        assert_eq!(
            parse_launch(forwarded),
            Some(App {
                id: "youtube-1a2b3c4d".into()
            })
        );
    }

    #[test]
    fn registry_round_trips_through_only_the_new_file() {
        let root = temp_root("registry");
        assert_eq!(Registry::load(&root).unwrap(), Registry::default());
        let mut registry = Registry::default();
        let app = registry
            .insert("YouTube", "", "https://www.youtube.com")
            .unwrap();
        assert!(valid_id(&app.id));
        assert!(app.id.starts_with("youtube-"));
        assert_eq!(app.icon, "Y");
        assert_eq!(app.url, "https://www.youtube.com/");
        let second = registry
            .insert("Notes 📝", "📝", "https://notes.example.org/home?x=1#top")
            .unwrap();
        assert_ne!(app.id, second.id);
        assert_eq!(second.icon, "📝");
        registry.save(&root).unwrap();

        assert!(root.join(REGISTRY_FILE).is_file());
        assert!(
            !root.join("glass.json").exists(),
            "browser profile untouched"
        );
        assert!(!root.join("home.json").exists(), "browser Home untouched");
        let loaded = Registry::load(&root).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded.find(&app.id), Some(&app));

        // The same name and URL produce the same id for another profile.
        let other = temp_root("registry-other");
        let mut mirror = Registry::default();
        assert_eq!(
            mirror
                .insert("YouTube", "", "https://www.youtube.com")
                .unwrap()
                .id,
            app.id
        );
        fs::remove_dir_all(other).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_icons_urls_and_duplicates_are_validated() {
        let mut registry = Registry::default();
        for (name, icon, url) in [
            ("", "", "https://example.org/"),
            ("   ", "", "https://example.org/"),
            ("a/b", "", "https://example.org/"),
            ("a\\b", "", "https://example.org/"),
            ("bad:name", "", "https://example.org/"),
            ("trailing.", "", "https://example.org/"),
            (&"n".repeat(65), "", "https://example.org/"),
            ("Fine", &"i".repeat(9), "https://example.org/"),
            ("Fine", "", ""),
            ("Fine", "", "file:///local"),
            ("Fine", "", "javascript:alert(1)"),
            ("Fine", "", "about:blank"),
            ("Fine", "", "https://user:pass@example.org/"),
            ("Fine", "", "https://settings.glass.invalid/"),
            ("Fine", "", "https://start.glass.invalid/"),
            ("Fine", "", "https://glass.invalid/"),
            (
                "Fine",
                "",
                &format!("https://example.org/{}", "x".repeat(4096)),
            ),
        ] {
            assert!(
                registry.insert(name, icon, url).is_err(),
                "{name:?} {url:?}"
            );
        }
        assert!(registry.apps.is_empty());
        let app = registry
            .insert("  Video  ", "▶", "  https://video.example/  ")
            .unwrap();
        assert_eq!(app.name, "Video");
        assert_eq!(app.icon, "▶");
        assert_eq!(app.url, "https://video.example/");
        assert!(
            registry
                .insert("video", "V", "https://other.example/")
                .is_err()
        );
        assert!(
            registry
                .insert("Video", "", "https://other.example/")
                .is_err()
        );
        assert_eq!(registry.apps.len(), 1);
        // A dash-only name falls back to a stable slug and default glyph.
        let fallback = registry.insert("—", "", "https://dash.example/").unwrap();
        assert!(fallback.id.starts_with("app-"));
        assert_eq!(fallback.icon, "●");
    }

    #[test]
    fn registry_limit_is_enforced_and_corruption_is_preserved() {
        let mut registry = Registry::default();
        for i in 0..MAX_APPS {
            registry
                .insert(&format!("App {i}"), "", &format!("https://app{i}.example/"))
                .unwrap();
        }
        assert!(
            registry
                .insert("One more", "", "https://extra.example/")
                .is_err()
        );
        assert_eq!(registry.apps.len(), MAX_APPS);

        let root = temp_root("corrupt");
        let path = root.join(REGISTRY_FILE);
        for bytes in [
            "{".to_owned(),
            json!({"apps": [], "extra": 1}).to_string(),
            json!({"apps": [{"id": "BAD ID", "name": "x", "icon": "x", "url": "https://a.example/"}]}).to_string(),
            json!({"apps": [{"id": "ok-00000000", "name": "x", "icon": "x", "url": "https://a.example"}]}).to_string(),
            json!({"apps": [{"id": "ok-00000000", "name": "x", "icon": "", "url": "https://a.example/"}]}).to_string(),
            json!({"apps": [{"id": "ok-00000000", "name": "x", "icon": "x", "url": "https://a.example/", "extra": 1}]}).to_string(),
            json!({"apps": [
                {"id": "a-00000000", "name": "Same", "icon": "x", "url": "https://a.example/"},
                {"id": "b-00000000", "name": "same", "icon": "x", "url": "https://b.example/"}
            ]}).to_string(),
            json!({"apps": [
                {"id": "a-00000000", "name": "One", "icon": "x", "url": "https://a.example/"},
                {"id": "a-00000000", "name": "Two", "icon": "x", "url": "https://b.example/"}
            ]}).to_string(),
        ] {
            fs::write(&path, &bytes).unwrap();
            assert!(Registry::load(&root).is_err(), "{bytes}");
            assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn remove_forgets_only_that_app_and_its_profile_folder() {
        let root = temp_root("remove");
        let mut registry = Registry::default();
        let keep = registry
            .insert("Keep", "K", "https://keep.example/")
            .unwrap();
        let drop = registry
            .insert("Drop", "D", "https://drop.example/")
            .unwrap();
        registry.save(&root).unwrap();
        let drop_profile = app_profile(&root, &drop.id);
        fs::create_dir_all(drop_profile.join("WebView2")).unwrap();
        fs::write(drop_profile.join("WebView2/cookie"), b"x").unwrap();
        let keep_profile = app_profile(&root, &keep.id);
        fs::create_dir_all(&keep_profile).unwrap();

        let dirs: Vec<PathBuf> = Vec::new();
        remove_in(&root, &drop.id, &dirs).unwrap();
        assert!(!drop_profile.exists());
        assert!(keep_profile.exists());
        let loaded = Registry::load(&root).unwrap();
        assert_eq!(loaded.apps, vec![keep.clone()]);
        assert!(remove_in(&root, &drop.id, &dirs).is_err());
        assert!(remove_in(&root, "..", &dirs).is_err());
        let saved = fs::read_to_string(root.join(REGISTRY_FILE)).unwrap();
        assert!(saved.contains("Keep") && !saved.contains("Drop"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn every_app_has_its_own_profile_and_webview_folder() {
        let root = Path::new(r"C:\Users\tester\AppData\Local\SubSearchPreview08");
        let one = app_profile(root, "youtube-1a2b3c4d");
        let two = app_profile(root, "notes-0a1b2c3d");
        assert_ne!(one, two);
        assert_eq!(one, root.join("webapps").join("youtube-1a2b3c4d"));
        assert_ne!(one, root);
        assert!(one.join("WebView2").starts_with(&one));
        assert!(!one.join("WebView2").starts_with(root.join("WebView2")));
        assert_ne!(root.join(REGISTRY_FILE), root.join("glass.json"));
        assert_ne!(root.join(REGISTRY_FILE), root.join("home.json"));
        // An app id is always a single safe path component.
        for id in ["youtube-1a2b3c4d", "a"] {
            assert_eq!(
                app_profile(root, id).components().count(),
                root.components().count() + 2
            );
        }
    }

    #[test]
    fn launch_uses_the_original_launcher_and_the_app_argument() {
        let launcher =
            Path::new(r"C:\Users\tester\AppData\Local\Programs\Sub Search\Sub Search.exe");
        let command = launch_command(launcher, "youtube-1a2b3c4d");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["--sub-search-app", "youtube-1a2b3c4d"]);
        assert_eq!(command.get_program(), launcher.as_os_str());
        assert_eq!(command.get_current_dir(), launcher.parent());
        // The launcher argument is what parse_launch and the updater expect.
        assert_eq!(
            parse_launch(args.into_iter().map(OsString::from)),
            Some(App {
                id: "youtube-1a2b3c4d".into()
            })
        );
    }

    #[cfg(windows)]
    struct ComInit;

    #[cfg(windows)]
    impl ComInit {
        fn new() -> Self {
            use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            unsafe {
                let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            }
            Self
        }
    }

    #[cfg(windows)]
    impl Drop for ComInit {
        fn drop(&mut self) {
            unsafe {
                windows_sys::Win32::System::Com::CoUninitialize();
            }
        }
    }

    #[test]
    fn creating_in_a_profile_writes_a_registry_the_launcher_can_read() {
        #[cfg(windows)]
        let _com = ComInit::new();
        let root = temp_root("create");
        let launcher = root.join("Sub Search.exe");
        fs::write(&launcher, b"").unwrap();
        let desktop = root.join("desktop");
        fs::create_dir_all(&desktop).unwrap();
        let dirs = vec![desktop];
        let app = create_in(
            &root,
            "Docs",
            "D",
            "https://docs.example/",
            &launcher,
            &dirs,
        )
        .unwrap();
        assert_eq!(Registry::load(&root).unwrap().apps, vec![app.clone()]);
        // The isolated profile folder is only created when the app starts.
        assert!(!app_profile(&root, &app.id).exists());
        assert!(
            create_in(
                &root,
                "Docs",
                "D",
                "https://docs.example/",
                &launcher,
                &dirs
            )
            .is_err()
        );
        remove_in(&root, &app.id, &dirs).unwrap();
        assert!(Registry::load(&root).unwrap().apps.is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
