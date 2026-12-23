//! Messages Slack sends later: scheduled from a composer, then moved to
//! another time, sent at once or taken back to the composer.

use super::Workspace;
use crate::backend::{Command, Schedule};
use crate::model::ServerDraft;
use crate::ui::widgets;

/// The soonest and latest Slack takes a scheduled message, in seconds from
/// now.
const SOONEST: i64 = 120;
const LATEST: i64 = 120 * 86_400;

/// Why Slack wouldn't take a message for `at`.
pub fn refusal(at: i64) -> Option<&'static str> {
    match at - chrono::Utc::now().timestamp() {
        ..SOONEST => Some("Pick a time at least two minutes from now."),
        LATEST.. => Some("Pick a time within the next 120 days."),
        _ => None,
    }
}

impl Workspace {
    /// Schedules what a conversation's (or a thread's) composer holds, its
    /// files too, for `at` (Unix seconds).
    pub fn schedule(&mut self, channel: &str, thread_ts: Option<&str>, at: i64) {
        let key = super::drafts::key_of(channel, thread_ts);
        let files = self.staged.remove(&key).unwrap_or_default();
        let composer = self.view.draft(&key);
        let text = std::mem::take(&mut composer.text).trim().to_owned();
        let mentions = std::mem::take(&mut composer.mentions);
        // Files can't go to the channel from a thread.
        let broadcast = std::mem::take(&mut composer.broadcast) && thread_ts.is_some() && files.is_empty();
        self.end_draft(&key);
        let emoji = &self.emoji;
        self.backend.send(Command::Schedule(Box::new(Schedule {
            id: None,
            channel: channel.to_owned(),
            thread_ts: thread_ts.map(str::to_owned),
            broadcast,
            blocks: crate::richtext::to_blocks(&text, &mentions, &|name: &str| emoji.contains_key(name)),
            file_ids: Vec::new(),
            files,
            at,
            typed: Some((text, mentions)),
        })));
    }

    fn scheduled(&self, id: &str) -> Option<&ServerDraft> {
        self.outbox.drafts.iter().find(|draft| draft.id == id)
    }

    /// Moves a scheduled message to another time.
    pub fn reschedule(&mut self, id: &str, at: i64) {
        let Some(draft) = self.scheduled(id) else { return };
        self.backend.send(Command::Schedule(Box::new(Schedule {
            id: Some(draft.id.clone()),
            channel: draft.channel.clone(),
            thread_ts: draft.thread_ts.clone(),
            broadcast: draft.broadcast,
            blocks: draft.blocks.clone(),
            file_ids: draft.files.clone(),
            files: Vec::new(),
            at,
            typed: None,
        })));
    }

    /// Slack has a scheduled message, or its new time.
    pub(super) fn message_scheduled(&mut self, draft: ServerDraft, ctx: &egui::Context) {
        let when = widgets::when_label(draft.scheduled.unwrap_or_default());
        self.keep_listed(draft);
        self.toast(format!("Message scheduled: {when}"), ctx);
    }

    /// Slack didn't take it: what was typed goes back to its composer.
    pub(super) fn not_scheduled(&mut self, request: Schedule, error: &str, ctx: &egui::Context) {
        if let Some((text, mentions)) = request.typed {
            let key = super::drafts::key_of(&request.channel, request.thread_ts.as_deref());
            let composer = self.view.draft(&key);
            if composer.text.trim().is_empty() {
                composer.text = text;
                composer.mentions = mentions;
                composer.broadcast = request.broadcast;
            }
            if !request.files.is_empty() {
                self.staged.entry(key).or_default().splice(0..0, request.files);
            }
        }
        self.toast(format!("Couldn't schedule the message: {error}"), ctx);
    }

    /// Sends a scheduled message now.
    pub fn send_scheduled(&mut self, id: &str) {
        let Some(draft) = self.scheduled(id).cloned() else { return };
        let text = crate::ui::message::editable_text(self, &draft.message);
        self.delete_draft(id);
        self.send_blocks(&draft.channel, draft.thread_ts, &text, draft.blocks, draft.broadcast);
    }

    /// Takes a scheduled message back to its composer, to change it; one
    /// that holds something keeps it.
    pub fn unschedule(&mut self, id: &str, ctx: &egui::Context) {
        let Some(draft) = self.scheduled(id).cloned() else { return };
        let (channel, thread_ts) = (draft.channel.as_str(), draft.thread_ts.as_deref());
        if !self.composer_text(channel, thread_ts).is_empty() {
            self.toast("There's another message in this box. Send it or clear it first.".to_owned(), ctx);
            return;
        }
        let text = crate::ui::message::editable_text(self, &draft.message).trim().to_owned();
        let mentions = crate::ui::message::editable_mentions(self, &draft.message);
        self.write_draft(channel, thread_ts, &text, mentions);
        self.view.draft(&super::drafts::key_of(channel, thread_ts)).broadcast = draft.broadcast;
        self.delete_draft(id);
        self.toast("This message is no longer scheduled.".to_owned(), ctx);
    }

    /// How many messages wait to go to a conversation, or to a thread.
    pub fn scheduled_for(&self, channel: &str, thread_ts: Option<&str>) -> usize {
        let here = |draft: &&ServerDraft| {
            draft.scheduled.is_some() && draft.channel == channel && draft.thread_ts.as_deref() == thread_ts
        };
        self.outbox.drafts.iter().filter(here).count()
    }
}
