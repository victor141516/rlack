//! Slack's web API as the browser client speaks it: `POST /api/<method>`
//! on the workspace's domain with a multipart form carrying the `xoxc-`
//! token, authenticated by the `d` cookie; and the edge cache
//! (`edgeapi.slack.com/cache/<team>/...`) with JSON bodies.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::auth::Credentials;

/// The browser Slack checks requests against; matching it keeps the
/// session's requests indistinguishable from the tab they came from.
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36";

/// An error Slack answered with (`{"ok": false, "error": ...}`).
#[derive(Debug)]
pub struct SlackError(pub String);

impl std::fmt::Display for SlackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Slack: {}", self.0)
    }
}

impl std::error::Error for SlackError {}

impl SlackError {
    /// Whether the session is gone and the user must sign in again.
    pub fn is_auth(&self) -> bool {
        matches!(
            self.0.as_str(),
            "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive" | "token_expired"
        )
    }
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    pub creds: Credentials,
    /// The session's `_x_id` prefix, as the web client stamps every call.
    session: String,
}

impl Client {
    pub fn new(creds: Credentials) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .gzip(true)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()?;
        let session = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        Ok(Self { http, creds, session })
    }

    pub fn cookie_header(&self) -> String {
        cookie_header(&self.creds)
    }

    /// Calls `method` with `params`; an answer of Slack's that isn't ok is
    /// an error.
    pub async fn call(&self, method: &str, params: &[(&str, &str)]) -> Result<Value> {
        check(self.answer(method, params).await?)
    }

    /// Slack's answer to `method`, ok or not, retrying after a rate limit.
    pub async fn answer(&self, method: &str, params: &[(&str, &str)]) -> Result<Value> {
        // The method and its conversation, never the token.
        let channel = params.iter().find(|(key, _)| *key == "channel").map_or("", |(_, value)| *value);
        log::debug!("api {method} {channel}");
        for attempt in 0..3 {
            let mut form = reqwest::multipart::Form::new().text("token", self.creds.token.clone());
            for (key, value) in params {
                form = form.text((*key).to_owned(), (*value).to_owned());
            }
            form = form
                .text("_x_reason", reason(method))
                .text("_x_mode", "online")
                .text("_x_sonic", "true")
                .text("_x_app_name", "client");
            let now = chrono::Utc::now();
            let url = format!(
                "{}api/{method}?_x_id={}-{}.{:03}&slack_route={}&_x_gantry=true",
                self.creds.url,
                self.session,
                now.timestamp(),
                now.timestamp_subsec_millis(),
                self.creds.team_id,
            );
            let response = self
                .http
                .post(&url)
                .header(reqwest::header::COOKIE, self.cookie_header())
                .header(reqwest::header::ORIGIN, "https://app.slack.com")
                .multipart(form)
                .send()
                .await
                .with_context(|| format!("{method}: request failed"))?;
            if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt < 2 {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(2);
                log::warn!("{method}: rate limited, retrying in {wait}s");
                tokio::time::sleep(Duration::from_secs(wait.min(30))).await;
                continue;
            }
            let value: Value = response
                .json()
                .await
                .with_context(|| format!("{method}: unreadable response"))?;
            return Ok(value);
        }
        bail!("{method}: rate limited")
    }

    /// Posts a file's bytes to the `upload_url` `files.getUploadURLExternal`
    /// handed out. Big files take long, so the 60 s call timeout is lifted.
    pub async fn upload(&self, url: &str, length: u64, body: reqwest::Body) -> Result<()> {
        self.http
            .post(url)
            .header(reqwest::header::COOKIE, self.cookie_header())
            .header(reqwest::header::ORIGIN, "https://app.slack.com")
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .header(reqwest::header::CONTENT_LENGTH, length)
            .timeout(Duration::from_secs(3600))
            .body(body)
            .send()
            .await
            .context("upload: request failed")?
            .error_for_status()
            .context("upload")?;
        Ok(())
    }

    /// Fetches a private file's bytes from its `url_private`.
    pub async fn download(&self, url: &str) -> Result<Vec<u8>> {
        Ok(self.fetch(url).await?.bytes().await.context("download")?.to_vec())
    }

    /// Fetches a private file into `into`, however large.
    pub async fn download_to(&self, url: &str, into: &mut tokio::fs::File) -> Result<()> {
        use tokio::io::AsyncWriteExt as _;
        let mut response = self.fetch(url).await?;
        while let Some(piece) = response.chunk().await.context("download")? {
            into.write_all(&piece).await?;
        }
        Ok(into.flush().await?)
    }

    async fn fetch(&self, url: &str) -> Result<reqwest::Response> {
        let url = reqwest::Url::parse(url).context("download: bad address")?;
        // Only Slack's own hosts get the session, never a third party's.
        let slack = url.host_str().is_some_and(|host| host == "slack.com" || host.ends_with(".slack.com"));
        if url.scheme() != "https" || !slack {
            bail!("the file is kept outside Slack, at {url}");
        }
        self.http
            .get(url)
            .header(reqwest::header::COOKIE, self.cookie_header())
            .timeout(Duration::from_secs(3600))
            .send()
            .await
            .context("download: request failed")?
            .error_for_status()
            .context("download")
    }

    /// Calls an edge cache endpoint (`users/info`, `users/list`, ...).
    pub async fn edge(&self, path: &str, mut body: Value) -> Result<Value> {
        body["token"] = Value::String(self.creds.token.clone());
        let url = format!(
            "https://edgeapi.slack.com/cache/{}/{path}?_x_app_name=client&fp=9c&_x_num_retries=0",
            self.creds.team_id
        );
        let value: Value = self
            .http
            .post(&url)
            .header(reqwest::header::COOKIE, self.cookie_header())
            .header(reqwest::header::ORIGIN, "https://app.slack.com")
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .with_context(|| format!("edge {path}: request failed"))?
            .json()
            .await
            .with_context(|| format!("edge {path}: unreadable response"))?;
        if value.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err(anyhow!(SlackError(
                value["error"].as_str().unwrap_or("unknown_error").to_owned()
            )));
        }
        Ok(value)
    }
}

pub fn cookie_header(creds: &Credentials) -> String {
    let mut cookie = format!("d={}", creds.cookie_d);
    if let Some(ds) = creds.cookie_ds.as_deref().filter(|value| !value.is_empty()) {
        cookie.push_str("; d-s=");
        cookie.push_str(ds);
    }
    cookie
}

fn check(value: Value) -> Result<Value> {
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(value)
    } else {
        let error = value["error"].as_str().unwrap_or("unknown_error").to_owned();
        Err(anyhow!(SlackError(error)))
    }
}

/// The `_x_reason` the web client sends with each method.
fn reason(method: &str) -> &'static str {
    match method {
        "client.userBoot" => "initial-data",
        "client.counts" => "fetch-client-counts-data",
        "conversations.history" => "message-pane/requestHistory",
        "conversations.replies" => "history-api/fetchReplies",
        "chat.postMessage" => "webapp_message_send",
        "chat.update" => "webapp_message_edit",
        "chat.delete" => "webapp_message_delete",
        "reactions.add" | "reactions.remove" => "changeReactionFromUserAction",
        "conversations.mark" => "viewed",
        "emoji.list" => "initial-data",
        "users.channelSections.list" => "fetchChannelSections",
        "activity.feed" => "fetchActivityFeed",
        "drafts.create" | "drafts.update" | "drafts.delete" => "MessageInput:updateDraft",
        "blocks.actions" => "dispatch_action_to_developer",
        "blocks.suggestions" => "get_external_select_options",
        "chat.attachmentAction" => "user_attachment_action_dispatch",
        "views.get" => "fetchView",
        "views.submit" => "submit-view",
        "views.close" => "close-view",
        _ => "api",
    }
}

/// Whether `error` is Slack refusing the session.
pub fn is_auth_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<SlackError>()
        .is_some_and(SlackError::is_auth)
}
