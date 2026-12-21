//! Finding out about newer rlack releases: GitHub's latest release, the
//! download built for this platform, and the versions the person put off
//! for now or chose to skip for good.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use serde_json::Value;

/// How often a running rlack looks for a newer release.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// A release newer than the running rlack.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// `0.5.0`, without the tag's `v`.
    pub version: String,
    /// The download for this platform, else the release's page.
    pub url: String,
}

/// The release offered in the update dialog.
pub struct Offer {
    pub release: Release,
    /// The link went to the browser (`true`) or no browser would take it.
    pub opened: Option<bool>,
    /// The link was copied.
    pub copied: bool,
}

pub struct Updates {
    /// The version running, `RLACK_VERSION` in place of it for a snapshot.
    current: String,
    /// Off for snapshots, unless `RLACK_VERSION` asks for a check.
    enabled: bool,
    checking: Option<mpsc::Receiver<Result<Option<Release>>>>,
    next_check: Instant,
    /// Versions put off with "Not now", offered again on the next launch.
    put_off: Vec<String>,
    pub offer: Option<Offer>,
}

impl Updates {
    pub fn new() -> Self {
        let pretend = std::env::var("RLACK_VERSION").ok();
        Self {
            enabled: !crate::snapshot::enabled() || pretend.is_some(),
            current: pretend.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned()),
            checking: None,
            next_check: Instant::now(),
            put_off: Vec::new(),
            offer: None,
        }
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    /// A check is under way.
    pub fn checking(&self) -> bool {
        self.checking.is_some()
    }

    /// Starts a check when one is due, and offers what one found.
    pub fn poll(&mut self, runtime: &tokio::runtime::Handle, ctx: &egui::Context) {
        if !self.enabled {
            return;
        }
        if let Some(receiver) = &self.checking {
            match receiver.try_recv() {
                Ok(Ok(Some(release))) => {
                    self.checking = None;
                    self.consider(release);
                }
                Ok(Ok(None)) => self.checking = None,
                Ok(Err(error)) => {
                    self.checking = None;
                    log::warn!("checking for updates: {error:#}");
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.checking = None,
            }
        }
        let now = Instant::now();
        if self.checking.is_none() && now >= self.next_check {
            self.next_check = now + CHECK_EVERY;
            let (tx, rx) = mpsc::channel();
            self.checking = Some(rx);
            let current = self.current.clone();
            let ctx = ctx.clone();
            runtime.spawn(async move {
                let _ = tx.send(latest(&current).await);
                ctx.request_repaint();
            });
        }
        // A check under way wakes the window with its answer.
        if self.checking.is_none() {
            ctx.request_repaint_after(self.next_check.saturating_duration_since(now));
        }
    }

    /// Offers `release` unless it was skipped for good or put off.
    fn consider(&mut self, release: Release) {
        let skipped = crate::settings::load().skipped_version;
        if offered(&release.version, skipped.as_deref(), &self.put_off) {
            self.offer = Some(Offer {
                release,
                opened: None,
                copied: false,
            });
        }
    }

    /// "Not now": closes the dialog until rlack starts again or a newer
    /// release comes out.
    pub fn put_off(&mut self) {
        if let Some(offer) = self.offer.take() {
            self.put_off.push(offer.release.version);
        }
    }

    /// "Skip this version": never offers it again, only newer ones.
    pub fn skip(&mut self) {
        let Some(offer) = self.offer.take() else { return };
        let mut settings = crate::settings::load();
        settings.skipped_version = Some(offer.release.version);
        if let Err(error) = crate::settings::save(&settings) {
            log::error!("saving settings: {error:#}");
        }
    }
}

/// Whether to offer `version`: not the one skipped, nor one put off.
fn offered(version: &str, skipped: Option<&str>, put_off: &[String]) -> bool {
    skipped != Some(version) && !put_off.iter().any(|v| v == version)
}

/// The latest release when it is newer than `current`.
async fn latest(current: &str) -> Result<Option<Release>> {
    let repository = env!("CARGO_PKG_REPOSITORY");
    let api = repository.replacen("https://github.com/", "https://api.github.com/repos/", 1);
    let answer: Value = reqwest::Client::new()
        .get(format!("{api}/releases/latest"))
        .header("user-agent", concat!("rlack/", env!("CARGO_PKG_VERSION")))
        .header("accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    release(&answer, current)
}

/// The release GitHub describes, when it is newer than `current`.
fn release(answer: &Value, current: &str) -> Result<Option<Release>> {
    let tag = answer["tag_name"].as_str().context("release without a tag")?;
    let version = tag.trim_start_matches('v');
    if !newer(version, current) {
        return Ok(None);
    }
    let page = answer["html_url"].as_str().context("release without a page")?;
    let url = asset_name(tag)
        .and_then(|name| {
            answer["assets"]
                .as_array()?
                .iter()
                .find(|asset| asset["name"].as_str() == Some(name.as_str()))?["browser_download_url"]
                .as_str()
        })
        .unwrap_or(page);
    Ok(Some(Release {
        version: version.to_owned(),
        url: url.to_owned(),
    }))
}

/// `0.10.0` is newer than `0.9.2`: compared number by number.
fn newer(version: &str, current: &str) -> bool {
    let numbers = |text: &str| -> Vec<u64> { text.split('.').map(|part| part.parse().unwrap_or(0)).collect() };
    numbers(version) > numbers(current)
}

/// The release workflow's archive for this platform.
fn asset_name(tag: &str) -> Option<String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x86_64.zip",
        ("linux", "x86_64") => "linux-x86_64.tar.gz",
        ("macos", "aarch64") => "macos-arm64.zip",
        ("macos", "x86_64") => "macos-x86_64.zip",
        _ => return None,
    };
    Some(format!("rlack-{tag}-{platform}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{asset_name, newer, offered, release};

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.10.0", "0.9.2"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(newer("0.4.1", "0.4.0"));
        assert!(!newer("0.4.0", "0.4.0"));
        assert!(!newer("0.3.9", "0.4.0"));
    }

    #[test]
    fn skipped_and_put_off_versions_wait_for_a_newer_one() {
        let put_off = vec!["0.5.0".to_owned()];
        assert!(!offered("0.5.0", None, &put_off));
        assert!(!offered("0.6.0", Some("0.6.0"), &[]));
        assert!(offered("0.7.0", Some("0.6.0"), &put_off));
    }

    #[test]
    fn offers_this_platforms_download_or_the_page() {
        let tag = "v0.5.0";
        let mut assets = vec![json!({"name": "rlack-v0.5.0-other.zip", "browser_download_url": "https://x/other"})];
        if let Some(name) = asset_name(tag) {
            assets.push(json!({"name": name, "browser_download_url": "https://x/mine"}));
        }
        let answer = json!({"tag_name": tag, "html_url": "https://x/page", "assets": assets});
        let found = release(&answer, "0.4.0").unwrap().unwrap();
        assert_eq!(found.version, "0.5.0");
        let expected = if asset_name(tag).is_some() { "https://x/mine" } else { "https://x/page" };
        assert_eq!(found.url, expected);
        assert_eq!(release(&answer, "0.5.0").unwrap(), None);
    }
}
