//! Remote pictures (avatars, custom emoji, file thumbnails) as an egui
//! bytes loader: `egui::Image::new("https://...")` fetches on first use.
//! Slack's private file URLs need the workspace's session cookie, so the
//! loader keeps one per team and picks it from the URL.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::load::{BytesLoadResult, BytesLoader, BytesPoll, LoadError};

enum Entry {
    Pending,
    Ready(egui::load::Bytes, Option<String>),
    Failed(String),
}

#[derive(Clone)]
pub struct RemoteImages {
    inner: Arc<Inner>,
}

struct Inner {
    cache: Mutex<HashMap<String, Entry>>,
    cookies: Mutex<Vec<(String, String)>>,
    http: reqwest::Client,
    runtime: tokio::runtime::Handle,
}

impl RemoteImages {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(crate::slack::api::USER_AGENT)
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(Inner {
                cache: Mutex::default(),
                cookies: Mutex::default(),
                http,
                runtime,
            }),
        }
    }

    /// Lets private file URLs of `team_id` load with its session.
    pub fn set_cookie(&self, team_id: &str, cookie: String) {
        let mut cookies = self.inner.cookies.lock().expect("cookies");
        cookies.retain(|(team, _)| team != team_id);
        cookies.push((team_id.to_owned(), cookie));
    }

    pub fn install(&self, ctx: &egui::Context) {
        ctx.add_bytes_loader(Arc::new(self.clone()));
    }

    /// Whether any picture is still on its way.
    pub fn pending(&self) -> bool {
        self.has_pending()
    }

    fn cookie_for(&self, url: &str) -> Option<String> {
        let host = url
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or_default();
        // Only Slack's own hosts get the session, never a third party's.
        if !(host == "slack.com" || host.ends_with(".slack.com")) {
            return None;
        }
        let cookies = self.inner.cookies.lock().expect("cookies");
        cookies
            .iter()
            .find(|(team, _)| !team.is_empty() && url.contains(team.as_str()))
            .or_else(|| cookies.first())
            .map(|(_, cookie)| cookie.clone())
    }
}

impl BytesLoader for RemoteImages {
    fn id(&self) -> &str {
        "rlack::RemoteImages"
    }

    fn load(&self, ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !uri.starts_with("https://") {
            return Err(LoadError::NotSupported);
        }
        let mut cache = self.inner.cache.lock().expect("image cache");
        match cache.get(uri) {
            Some(Entry::Ready(bytes, mime)) => {
                return Ok(BytesPoll::Ready {
                    size: None,
                    bytes: bytes.clone(),
                    mime: mime.clone(),
                });
            }
            Some(Entry::Pending) => return Ok(BytesPoll::Pending { size: None }),
            Some(Entry::Failed(error)) => return Err(LoadError::Loading(error.clone())),
            None => {}
        }
        cache.insert(uri.to_owned(), Entry::Pending);
        drop(cache);

        let this = self.clone();
        let ctx = ctx.clone();
        let url = uri.to_owned();
        let cookie = self.cookie_for(uri);
        self.inner.runtime.spawn(async move {
            let mut request = this.inner.http.get(&url);
            if let Some(cookie) = cookie {
                request = request.header(reqwest::header::COOKIE, cookie);
            }
            let entry = match request.send().await.and_then(|r| r.error_for_status()) {
                Ok(response) => {
                    let mime = response
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|value| value.to_str().ok())
                        .map(|value| value.split(';').next().unwrap_or(value).trim().to_owned())
                        // Slack serves some pictures as octet-stream; let
                        // the decoder sniff them instead.
                        .filter(|mime| mime.starts_with("image/"));
                    match response.bytes().await {
                        Ok(bytes) => Entry::Ready(egui::load::Bytes::Shared(bytes.to_vec().into()), mime),
                        Err(error) => Entry::Failed(error.to_string()),
                    }
                }
                Err(error) => Entry::Failed(error.to_string()),
            };
            this.inner
                .cache
                .lock()
                .expect("image cache")
                .insert(url, entry);
            ctx.request_repaint();
        });
        Ok(BytesPoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        self.inner.cache.lock().expect("image cache").remove(uri);
    }

    fn forget_all(&self) {
        self.inner.cache.lock().expect("image cache").clear();
    }

    fn byte_size(&self) -> usize {
        self.inner
            .cache
            .lock()
            .expect("image cache")
            .values()
            .map(|entry| match entry {
                Entry::Ready(bytes, _) => bytes.len(),
                _ => 0,
            })
            .sum()
    }

    fn has_pending(&self) -> bool {
        self.inner
            .cache
            .lock()
            .expect("image cache")
            .values()
            .any(|entry| matches!(entry, Entry::Pending))
    }
}
