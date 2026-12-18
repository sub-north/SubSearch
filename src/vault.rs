//! The normal profile never gets the extension. Only the explicit check
//! process can enable WebView2 extensions, and it uses a new temporary folder.
use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod runner;
#[cfg(windows)]
pub use runner::{check_process, launch, open_desktop, open_subvault, subvault_status};

pub fn guide(action: &str) -> Option<&'static str> {
    match action {
        "vaultDownload" => Some("https://bitwarden.com/download/"),
        "vaultMobile" => Some("https://bitwarden.com/help/getting-started-mobile/"),
        "vaultGenerator" => Some("https://bitwarden.com/help/generator/"),
        "vaultHello" => Some("https://bitwarden.com/help/biometrics/"),
        "vaultImport" => Some("https://bitwarden.com/help/import-from-chrome/"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Bitwarden,
}

const FORM_URL: &str = "https://form.subsearch.invalid/";
fn popup_url(id: &str) -> Option<String> {
    (id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)))
        .then(|| format!("chrome-extension://{id}/popup/index.html"))
}
fn allowed(uri: &str, popup: &str) -> bool {
    uri == FORM_URL || (!popup.is_empty() && uri == popup)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Issue {
    Download,
    Hash,
    Extract,
    Folder,
    Runtime,
    Isolation,
    Extension,
    Form,
    Styles,
    Popup,
    Timeout,
    Helper,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Check {
    Verified,
    Isolated,
    Enabled,
    Styles,
    Popup,
}
impl Check {
    const ALL: [Self; 5] = [
        Self::Verified,
        Self::Isolated,
        Self::Enabled,
        Self::Styles,
        Self::Popup,
    ];
}
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    #[default]
    Idle,
    Running,
    Failed,
    Partial,
    Passed,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    state: State,
    checks: Vec<Check>,
    issue: Option<Issue>,
    cleanup: Option<bool>,
}
impl Report {
    #[cfg(windows)]
    pub fn running(&self) -> bool {
        self.state == State::Running
    }
    fn complete_for(&self, _provider: Provider) -> bool {
        self.issue.is_none() && self.checks == Check::ALL
    }
    fn failed(issue: Issue) -> Self {
        Self {
            state: State::Failed,
            issue: Some(issue),
            ..Self::default()
        }
    }
    #[cfg(windows)]
    pub fn start(&mut self) -> bool {
        if self.state == State::Running {
            return false;
        }
        *self = Self {
            state: State::Running,
            ..Default::default()
        };
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_links_are_an_exact_allowlist() {
        for key in [
            "vaultMobile",
            "vaultDownload",
            "vaultHello",
            "vaultGenerator",
            "vaultImport",
        ] {
            let url = url::Url::parse(guide(key).unwrap()).unwrap();
            assert_eq!(url.origin().ascii_serialization(), "https://bitwarden.com");
            assert!(url.query().is_none());
        }
        for other in [
            "vaultCheck",
            "vaultOpen",
            "vaultImport?file=x",
            "https://other.example/",
            "",
        ] {
            assert!(guide(other).is_none());
        }
    }

    #[test]
    fn no_success_from_incomplete_or_failed_checks() {
        let mut r = Report::default();
        for step in Check::ALL {
            assert!(!r.complete_for(Provider::Bitwarden));
            r.checks.push(step);
        }
        assert!(r.complete_for(Provider::Bitwarden));
        r.issue = Some(Issue::Timeout);
        assert!(!r.complete_for(Provider::Bitwarden));
        r.issue = None;
        r.checks[4] = Check::Styles;
        assert!(!r.complete_for(Provider::Bitwarden));
        let fail = Report::failed(Issue::Hash);
        assert_eq!(serde_json::to_value(fail).unwrap()["state"], "failed");
        assert!(
            serde_json::from_str::<Report>(
                r#"{"state":"passed","checks":[],"issue":null,"cleanup":true,"url":"unexpected"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn test_page_and_popup_only_match_expected_origins() {
        let id = "abcdefghijklmnopabcdefghijklmnop";
        let address = popup_url(id).unwrap();
        assert_eq!(address, format!("chrome-extension://{id}/popup/index.html"));
        assert!(popup_url("not-valid").is_none());
        assert!(popup_url(&"z".repeat(32)).is_none());
        assert!(popup_url(&format!("{id}/..")).is_none());
        assert!(allowed(FORM_URL, &address));
        assert!(allowed(&address, &address));
        for bad in [
            "https://form.subsearch.invalid/?test",
            "https://settings.glass.invalid/",
            "https://vault.bitwarden.com/",
            "file:///C:/",
            "https://example.org/",
        ] {
            assert!(!allowed(bad, &address));
        }
    }
}
