//! Signing in and the saved sessions.
//!
//! rlack signs in the way Slack's desktop app does: the browser opens
//! `https://<workspace>.slack.com/ssb/signin_redirect`, the person signs in
//! there however their workspace allows (Google, SSO, email code,
//! password, 2FA), and Slack's page hands back
//! `slack://<team>/magic-login/<code>` (see `protocol`). The code is
//! exchanged with `auth.loginMagicBulk`, which vends the session cookies;
//! the web client's boot page then gives the `xoxc-` token. Sessions are
//! saved in a JSON file in the user's config folder.

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::slack::api::USER_AGENT;

/// One workspace's session, exactly as the Slack web client holds it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Credentials {
    pub team_id: String,
    pub team_name: String,
    pub domain: String,
    /// `https://<domain>.slack.com/`, with the trailing slash.
    pub url: String,
    pub token: String,
    pub cookie_d: String,
    #[serde(default)]
    pub cookie_ds: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    workspaces: Vec<Credentials>,
}

pub fn config_dir() -> PathBuf {
    directories::ProjectDirs::from("com", "victor141516", "rlack")
        .map(|dirs| dirs.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn store_path() -> PathBuf {
    config_dir().join("workspaces.json")
}

fn read_store() -> Store {
    std::fs::read(store_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_store(store: &Store) -> Result<()> {
    let path = store_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Written beside and renamed over, so a crash never leaves half a file.
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(store)?)?;
    std::fs::rename(&temp, &path)?;
    Ok(())
}

pub fn load() -> Vec<Credentials> {
    read_store().workspaces
}

/// Adds or replaces workspaces by team id, keeping the order of the rest.
pub fn upsert(new: &[Credentials]) -> Result<()> {
    let mut store = read_store();
    for creds in new {
        match store
            .workspaces
            .iter_mut()
            .find(|existing| existing.team_id == creds.team_id)
        {
            Some(existing) => *existing = creds.clone(),
            None => store.workspaces.push(creds.clone()),
        }
    }
    write_store(&store)
}

pub fn remove(team_id: &str) -> Result<()> {
    let mut store = read_store();
    store.workspaces.retain(|creds| creds.team_id != team_id);
    write_store(&store)
}

/// The workspace's host from whatever a person types: `acme`,
/// `acme.slack.com`, `https://acme.slack.com/messages`,
/// `acme.enterprise.slack.com`.
pub fn workspace_host(input: &str) -> Option<String> {
    let input = input.trim().trim_start_matches("https://").trim_start_matches("http://");
    let host = input.split(['/', '?', '#']).next()?.trim().to_lowercase();
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
        return None;
    }
    Some(if host.ends_with(".slack.com") {
        host
    } else {
        format!("{host}.slack.com")
    })
}

/// The page that signs the browser in and hands the session to an app.
/// Going straight to the workspace keeps the browser's own session: the
/// `slack.com/ssb/signin_redirect` entry adds `revoke_parent_session_if_ssb`,
/// which signs the browser out once the app has its session.
pub fn browser_signin_url(host: &str) -> String {
    format!("https://{host}/ssb/signin_redirect")
}

/// The team id and code in `slack://T…/magic-login/<code>`.
fn parse_magic_link(link: &str) -> Option<(String, String)> {
    let rest = link.trim().strip_prefix("slack://")?;
    let (team, rest) = rest.split_once("/magic-login/")?;
    let code: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let team = team.trim_matches('/').to_uppercase();
    (!code.is_empty() && (team.starts_with('T') || team.starts_with('E'))).then_some((team, code))
}

/// The value of cookie `name` among a response's `Set-Cookie` headers.
fn set_cookie(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|cookie| cookie.split(';').next()?.split_once('='))
        .find(|(key, value)| *key == name && !value.is_empty())
        .map(|(_, value)| value.to_owned())
}

/// Turns the browser's `slack://…/magic-login/…` link into a session of
/// rlack's own: `auth.loginMagicBulk` (with `ssb=1`, as the desktop
/// app asks, so Slack vends the cookies) and the token from the client's
/// boot page.
pub async fn exchange_magic_link(link: &str) -> Result<Credentials> {
    let (team, code) = parse_magic_link(link).ok_or_else(|| anyhow!("That is not a Slack sign-in link"))?;
    let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
    // Both parts are letters, digits and dashes (see `parse_magic_link`).
    let response = http
        .get(format!(
            "https://slack.com/api/auth.loginMagicBulk?magic_tokens=z-app-{team}-{code}&ssb=1"
        ))
        .send()
        .await
        .context("Couldn't reach Slack")?;
    let cookie_d = set_cookie(&response, "d");
    let cookie_ds = set_cookie(&response, "d-s");
    let value: Value = response.json().await.context("Slack sent an unreadable answer")?;
    if value["ok"].as_bool() != Some(true) {
        bail!("Slack refused the sign-in: {}", value["error"].as_str().unwrap_or("unknown error"));
    }
    let result = value["token_results"]
        .as_object()
        .and_then(|results| results.values().next())
        .ok_or_else(|| anyhow!("Slack sent no sign-in result"))?;
    if result["ok"].as_bool() != Some(true) {
        bail!(
            "This sign-in link has expired or was already used ({}). Sign in again.",
            result["error"].as_str().unwrap_or("unknown error")
        );
    }
    if result["auth_redir"].is_string() {
        bail!("Your workspace asks to finish signing in in the browser first. Sign in there, then try again.");
    }
    let cookie_d = cookie_d.ok_or_else(|| anyhow!("Slack sent no session cookie"))?;
    let team = &result["team"];
    let url = team["url"]
        .as_str()
        .ok_or_else(|| anyhow!("Slack sent no workspace address"))?
        .to_owned();

    let mut cookie = format!("d={cookie_d}");
    if let Some(ds) = &cookie_ds {
        cookie.push_str("; d-s=");
        cookie.push_str(ds);
    }
    let boot = http
        .get(format!("{url}ssb/redirect"))
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .await
        .context("Couldn't load the workspace")?
        .text()
        .await?;
    let token = api_token(&boot).ok_or_else(|| anyhow!("Slack didn't hand out a token for this session"))?;

    let icon = team["icon"]
        .as_object()
        .filter(|icon| icon.get("image_default").and_then(Value::as_bool) != Some(true))
        .and_then(|icon| icon.get("image_88").or_else(|| icon.get("image_68")))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(Credentials {
        team_id: team["id"].as_str().unwrap_or_default().to_owned(),
        team_name: team["name"].as_str().unwrap_or_default().to_owned(),
        domain: team["domain"].as_str().unwrap_or_default().to_owned(),
        url: if url.ends_with('/') { url } else { format!("{url}/") },
        token,
        cookie_d,
        cookie_ds,
        user_id: result["user"].as_str().map(str::to_owned),
        icon,
    })
}

/// The `xoxc-` token in the web client's boot page.
fn api_token(html: &str) -> Option<String> {
    let start = html.find("\"api_token\":\"")? + "\"api_token\":\"".len();
    let token: String = html[start..].chars().take_while(|c| *c != '"').collect();
    token.starts_with("xoxc-").then_some(token)
}

/// Builds credentials from what a person pastes: the workspace address,
/// the token and the `d` cookie. The team id and name come from the boot.
pub fn manual(url: &str, token: &str, cookie: &str) -> Result<Credentials> {
    let token = token.trim();
    if !token.starts_with("xox") {
        bail!("The token should start with xoxc-");
    }
    let cookie = cookie.trim().trim_start_matches("d=").trim();
    if cookie.is_empty() {
        bail!("The d cookie is missing");
    }
    let host = workspace_host(url).ok_or_else(|| anyhow!("That doesn't look like a workspace address"))?;
    let domain = host.trim_end_matches(".slack.com").to_owned();
    Ok(Credentials {
        team_id: String::new(),
        team_name: domain.clone(),
        domain,
        url: format!("https://{host}/"),
        token: token.to_owned(),
        cookie_d: cookie.to_owned(),
        cookie_ds: None,
        user_id: None,
        icon: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_hosts() {
        assert_eq!(workspace_host("acme").as_deref(), Some("acme.slack.com"));
        assert_eq!(workspace_host(" https://Acme.slack.com/messages ").as_deref(), Some("acme.slack.com"));
        assert_eq!(
            workspace_host("acme.enterprise.slack.com").as_deref(),
            Some("acme.enterprise.slack.com")
        );
        assert_eq!(workspace_host("not a url"), None);
    }

    #[test]
    fn magic_links() {
        assert_eq!(
            parse_magic_link("slack://T0CUUBJE9JL/magic-login/123-abcDEF?id=1"),
            Some(("T0CUUBJE9JL".into(), "123-abcDEF".into()))
        );
        assert_eq!(parse_magic_link("https://slack.com/"), None);
    }

    #[test]
    fn boot_page_token() {
        assert_eq!(
            api_token(r#"..."api_token":"xoxc-1-2-3","x":1"#).as_deref(),
            Some("xoxc-1-2-3")
        );
        assert_eq!(api_token(r#""api_token":"""#), None);
    }
}
