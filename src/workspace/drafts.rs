//! Composers kept on Slack as drafts, as the web client keeps them: once
//! the typing rests, the text is saved (a new draft, or the composer's own
//! draft changed), emptying the composer deletes its draft, and sending
//! the message ends it. Drafts written in another client fill composers
//! that hold nothing of their own, and follow its changes while the text
//! here is untouched.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{NEW_MESSAGE, Status, Workspace};
use crate::backend::Command;
use crate::model::{Message, ServerDraft};
use crate::richtext::{Block, Inline};

/// How long the text rests before Slack hears of it.
const QUIET: Duration = Duration::from_millis(1500);

/// A draft missing from Slack's list is gone only if it was saved this
/// long before (seconds); a newer one may postdate the list.
const LIST_LAG: f64 = 30.0;

#[derive(Default)]
pub struct DraftSync {
    /// By composer key: the draft Slack holds for it.
    kept: HashMap<String, Kept>,
    /// By composer key: text Slack hasn't got yet, and when it last changed.
    changing: HashMap<String, (String, Instant)>,
}

struct Kept {
    /// `None` until Slack has created it.
    id: Option<String>,
    /// The text Slack holds, trimmed, as a composer shows it.
    text: String,
    /// The draft's `last_updated_ts`: news of it no newer is an echo.
    updated: f64,
    /// A save is on its way; its answer settles `id` and `updated`.
    saving: bool,
}

/// A composer's key: the channel, or `channel/thread_ts`.
fn key_of(channel: &str, thread_ts: Option<&str>) -> String {
    match thread_ts {
        Some(ts) => format!("{channel}/{ts}"),
        None => channel.to_owned(),
    }
}

/// Notes `text` as the composer `key`'s latest, and whether it has rested
/// long enough to go to Slack.
fn note(sync: &mut DraftSync, key: &str, text: &str, now: Instant) -> bool {
    let kept = sync.kept.get(key);
    if text == kept.map_or("", |kept| kept.text.as_str()) {
        sync.changing.remove(key);
        return false;
    }
    match sync.changing.get_mut(key) {
        Some((pending, since)) if pending == text => {
            now.duration_since(*since) >= QUIET && !kept.is_some_and(|kept| kept.saving)
        }
        Some((pending, since)) => {
            text.clone_into(pending);
            *since = now;
            false
        }
        None => {
            sync.changing.insert(key.to_owned(), (text.to_owned(), now));
            false
        }
    }
}

impl Workspace {
    /// Once per frame: saves the composers whose text has rested, deletes
    /// the drafts of those emptied. Returns when to look again for text
    /// still resting.
    pub fn sync_drafts(&mut self) -> Option<Duration> {
        if self.status != Status::Ready {
            return None;
        }
        let now = Instant::now();
        let mut due = Vec::new();
        for (key, draft) in &self.view.drafts {
            if key != NEW_MESSAGE && note(&mut self.draft_sync, key, draft.text.trim(), now) {
                due.push(key.clone());
            }
        }
        // Composers forgotten (deleted from Drafts & sent) hold nothing.
        let forgotten: Vec<String> = self
            .draft_sync
            .kept
            .keys()
            .filter(|key| !self.view.drafts.contains_key(*key))
            .cloned()
            .collect();
        for key in forgotten {
            if note(&mut self.draft_sync, &key, "", now) {
                due.push(key);
            }
        }
        for key in due {
            self.save_draft(key);
        }
        self.draft_sync
            .changing
            .values()
            .map(|(_, since)| QUIET.saturating_sub(now.duration_since(*since)))
            .min()
    }

    /// Hands the composer `key`'s text to Slack: a new draft or a change
    /// to its own, or, empty, the end of its draft.
    fn save_draft(&mut self, key: String) {
        let Some((text, _)) = self.draft_sync.changing.remove(&key) else { return };
        if text.is_empty() {
            self.end_draft(&key);
            return;
        }
        let mentions = self.view.drafts.get(&key).map(|draft| draft.mentions.clone()).unwrap_or_default();
        let emoji = &self.emoji;
        let blocks = crate::richtext::to_blocks(&text, &mentions, &|name: &str| emoji.contains_key(name));
        let (channel, thread_ts) = match key.split_once('/') {
            Some((channel, ts)) => (channel.to_owned(), Some(ts.to_owned())),
            None => (key.clone(), None),
        };
        let kept = self.draft_sync.kept.entry(key.clone()).or_insert(Kept {
            id: None,
            text: String::new(),
            updated: 0.0,
            saving: false,
        });
        kept.text = text;
        kept.saving = true;
        let id = kept.id.clone();
        self.backend.send(Command::SaveDraft {
            key,
            id,
            channel,
            thread_ts,
            blocks,
        });
    }

    /// The text in a conversation's composer (or a thread's).
    pub fn composer_text(&self, channel: &str, thread_ts: Option<&str>) -> &str {
        self.view.drafts.get(&key_of(channel, thread_ts)).map_or("", |draft| draft.text.trim())
    }

    /// Whether a composer's draft is on its way to Slack.
    pub fn draft_saving(&self, channel: &str, thread_ts: Option<&str>) -> bool {
        self.draft_sync.kept.get(&key_of(channel, thread_ts)).is_some_and(|kept| kept.saving)
    }

    /// Writes `text` in a composer and keeps it on Slack as its draft at
    /// once.
    pub fn write_draft(&mut self, channel: &str, thread_ts: Option<&str>, text: &str, mentions: Vec<(String, String)>) {
        let key = key_of(channel, thread_ts);
        let composer = self.view.draft(&key);
        text.clone_into(&mut composer.text);
        composer.mentions = mentions;
        self.draft_sync.changing.insert(key.clone(), (text.trim().to_owned(), Instant::now()));
        self.save_draft(key);
    }

    /// The composer `key` sent its message or emptied: its draft goes.
    pub(super) fn end_draft(&mut self, key: &str) {
        self.draft_sync.changing.remove(key);
        if let Some(Kept { id: Some(id), .. }) = self.draft_sync.kept.remove(key) {
            self.outbox.drafts.retain(|draft| draft.id != id);
            self.backend.send(Command::DeleteDraft(id));
        }
    }

    /// Slack's answer to a save.
    pub(super) fn draft_saved(&mut self, key: &str, draft: ServerDraft) {
        let Some(kept) = self.draft_sync.kept.get_mut(key) else {
            // Sent or emptied meanwhile: the draft just made goes too.
            self.backend.send(Command::DeleteDraft(draft.id));
            return;
        };
        kept.saving = false;
        kept.id = Some(draft.id.clone());
        kept.updated = draft.message.time();
        self.keep_listed(draft);
    }

    pub(super) fn draft_not_saved(&mut self, key: &str, error: &str) {
        log::warn!("saving the draft of {key}: {error}");
        if let Some(kept) = self.draft_sync.kept.get_mut(key) {
            kept.saving = false;
        }
    }

    /// Drafts & sent's copy of `draft`, added or brought up to date.
    pub(super) fn keep_listed(&mut self, draft: ServerDraft) {
        match self.outbox.drafts.iter_mut().find(|listed| listed.id == draft.id) {
            Some(listed) => *listed = draft,
            None => self.outbox.drafts.push(draft),
        }
    }

    /// A draft as Slack has it, from its list or another client: its
    /// composer shows it unless that holds text of its own.
    pub(super) fn take_draft(&mut self, draft: &ServerDraft) {
        if draft.scheduled.is_some() {
            return;
        }
        let key = key_of(&draft.channel, draft.thread_ts.as_deref());
        let updated = draft.message.time();
        let text = crate::ui::message::editable_text(self, &draft.message).trim().to_owned();
        let local = self.view.drafts.get(&key).map_or("", |composer| composer.text.trim());
        let fill = match self.draft_sync.kept.get_mut(&key) {
            Some(kept) => {
                if kept.saving || updated <= kept.updated {
                    return;
                }
                // Text typed here since the last save wins; the next save
                // changes this draft.
                let untouched = local == kept.text;
                kept.id = Some(draft.id.clone());
                kept.updated = updated;
                if untouched {
                    kept.text.clone_from(&text);
                }
                untouched && local != text
            }
            None => {
                let fill = local.is_empty();
                self.draft_sync.kept.insert(
                    key.clone(),
                    Kept {
                        id: Some(draft.id.clone()),
                        text: text.clone(),
                        updated,
                        saving: false,
                    },
                );
                fill
            }
        };
        if fill {
            let mentions = self.mentions_in(&draft.message);
            let composer = self.view.draft(&key);
            composer.text = text;
            composer.mentions = mentions;
            self.draft_sync.changing.remove(&key);
        }
    }

    /// A draft deleted or sent, here or elsewhere: its composer empties if
    /// it still shows just that draft.
    pub(super) fn draft_gone(&mut self, id: &str) {
        self.outbox.drafts.retain(|draft| draft.id != id);
        let Some(key) = self
            .draft_sync
            .kept
            .iter()
            .find(|(_, kept)| kept.id.as_deref() == Some(id) && !kept.saving)
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        let Some(kept) = self.draft_sync.kept.remove(&key) else { return };
        self.draft_sync.changing.remove(&key);
        if let Some(composer) = self.view.drafts.get_mut(&key)
            && composer.text.trim() == kept.text
        {
            composer.text.clear();
            composer.mentions.clear();
        }
    }

    /// Slack's whole list of drafts: each fills its composer, and those
    /// kept here that it no longer has are gone.
    pub(super) fn take_drafts(&mut self, drafts: &[ServerDraft]) {
        for draft in drafts {
            self.take_draft(draft);
        }
        let now = chrono::Utc::now().timestamp() as f64;
        let gone: Vec<String> = self
            .draft_sync
            .kept
            .values()
            .filter(|kept| !kept.saving && kept.updated + LIST_LAG < now)
            .filter_map(|kept| kept.id.clone())
            .filter(|id| !drafts.iter().any(|draft| draft.id == *id))
            .collect();
        for id in gone {
            self.draft_gone(&id);
        }
    }

    /// Opens a Slack draft from Drafts & sent in its composer.
    pub(super) fn adopt_draft(&mut self, id: &str) {
        if let Some(draft) = self.outbox.drafts.iter().find(|draft| draft.id == id).cloned() {
            self.take_draft(&draft);
        }
    }

    /// `(label, id)` of the people and channels a message names, for its
    /// text in a composer to send them as mentions again.
    fn mentions_in(&self, message: &Message) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut take = |inlines: &[Inline]| {
            for inline in inlines {
                match inline {
                    Inline::User { id } => out.push((self.user_label(id), id.clone())),
                    Inline::Channel { id, name } => {
                        out.push((name.clone().unwrap_or_else(|| self.channel_label(id)), id.clone()));
                    }
                    _ => {}
                }
            }
        };
        for block in &message.blocks {
            match block {
                Block::Paragraph(inlines) | Block::Quote(inlines) | Block::Context(inlines) | Block::Header(inlines) => {
                    take(inlines);
                }
                Block::List { items, .. } => items.iter().for_each(|item| take(item)),
                _ => {}
            }
        }
        out
    }
}
