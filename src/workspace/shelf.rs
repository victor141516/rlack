//! What a conversation keeps at hand: its pinned messages and its
//! bookmarks.

use super::Workspace;
use crate::backend::Command;
use crate::model::{Bookmark, Pin};

impl Workspace {
    /// Fetches a conversation's pins and bookmarks, unless they are here:
    /// Slack tells of their changes.
    pub(super) fn load_shelf(&mut self, channel: &str) {
        if !self.pins.contains_key(channel) {
            self.backend.send(Command::LoadPins(channel.to_owned()));
        }
        if !self.bookmarks.contains_key(channel) {
            self.backend.send(Command::LoadBookmarks(channel.to_owned()));
        }
    }

    /// After time offline: what came and went meanwhile is unknown.
    pub(super) fn reload_shelves(&mut self) {
        let current = self.current.clone();
        self.pins.retain(|channel, _| Some(channel) == current.as_ref());
        self.bookmarks.retain(|channel, _| Some(channel) == current.as_ref());
        if let Some(channel) = current {
            self.backend.send(Command::LoadPins(channel.clone()));
            self.backend.send(Command::LoadBookmarks(channel));
        }
    }

    pub fn pins(&self, channel: &str) -> &[Pin] {
        self.pins.get(channel).map_or(&[], Vec::as_slice)
    }

    pub fn bookmarks(&self, channel: &str) -> &[Bookmark] {
        self.bookmarks.get(channel).map_or(&[], Vec::as_slice)
    }

    pub fn pin(&mut self, channel: &str, ts: &str, on: bool) {
        self.backend.send(Command::Pin {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
            by: on.then(|| self.self_id.clone()),
        });
    }

    /// A message was pinned by someone, or let go.
    pub(super) fn pin_changed(&mut self, channel: &str, ts: &str, by: Option<String>) {
        if let Some(pins) = self.pins.get_mut(channel) {
            if by.is_none() {
                pins.retain(|pin| pin.message.ts != ts);
            } else if pins.iter().all(|pin| pin.message.ts != ts) {
                self.backend.send(Command::LoadPins(channel.to_owned()));
            }
        }
        self.for_message(channel, ts, |message| {
            if message.pinned_by != by {
                message.pinned_by.clone_from(&by);
                message.touch();
            }
        });
    }

    pub(super) fn bookmarks_changed(&mut self, channel: String) {
        if self.bookmarks.contains_key(&channel) {
            self.backend.send(Command::LoadBookmarks(channel));
        }
    }

    /// Where a link to this workspace's own messages goes: the
    /// conversation, and the message and its thread if it names them.
    pub fn own_link(&self, url: &str) -> Option<(String, Option<String>, Option<String>)> {
        permalink(&self.team.domain, url).filter(|(channel, ..)| self.conversation(channel).is_some())
    }
}

/// `https://team.slack.com/archives/C1/p1797621795610849?thread_ts=…` as
/// its channel, message and thread.
fn permalink(domain: &str, url: &str) -> Option<(String, Option<String>, Option<String>)> {
    let path = url.strip_prefix("https://")?.strip_prefix(domain)?.strip_prefix(".slack.com/archives/")?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut parts = path.trim_end_matches('/').split('/');
    let channel = parts.next().filter(|channel| !channel.is_empty())?.to_owned();
    let ts = match parts.next() {
        Some(part) => {
            let digits = part.strip_prefix('p').filter(|d| d.len() > 6 && d.bytes().all(|b| b.is_ascii_digit()))?;
            let (seconds, rest) = digits.split_at(digits.len() - 6);
            Some(format!("{seconds}.{rest}"))
        }
        None => None,
    };
    let thread = query.split('&').find_map(|pair| pair.strip_prefix("thread_ts=")).map(str::to_owned);
    Some((channel, ts, thread))
}

#[cfg(test)]
mod tests {
    use super::permalink;

    #[test]
    fn links_to_own_messages() {
        let to = |url: &str| permalink("acme", url).map(|(c, ts, thread)| format!("{c} {ts:?} {thread:?}"));
        let cases = [
            ("https://acme.slack.com/archives/C1", Some("C1 None None")),
            ("https://acme.slack.com/archives/C1/p1797621795610849", Some("C1 Some(\"1797621795.610849\") None")),
            (
                "https://acme.slack.com/archives/C1/p1797621795610849?thread_ts=1797621794.848049&cid=C1",
                Some("C1 Some(\"1797621795.610849\") Some(\"1797621794.848049\")"),
            ),
            ("https://other.slack.com/archives/C1/p1797621795610849", None),
            ("https://acme.slack.com/archives/C1/p12", None),
            ("https://acme.slack.com/files/U1/F1", None),
        ];
        for (url, expected) in cases {
            assert_eq!(to(url).as_deref(), expected, "{url}");
        }
    }
}
