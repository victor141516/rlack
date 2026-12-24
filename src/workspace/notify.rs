//! Which new messages notify you on the desktop, and what their
//! notifications say; and the choices Preferences keeps on Slack.

use super::{Pane, Workspace};
use crate::backend::Command;
use crate::model::{Arrival, ConvKind, Message, Venue};
use crate::notifications::{Notice, Target};

/// The longest a notification's text runs before it is cut.
const PREVIEW: usize = 180;

impl Workspace {
    /// A message that just arrived over the socket: a notification when
    /// your settings ask for one and you are not reading it already.
    pub(super) fn consider_notifying(&mut self, channel: &str, message: &Message, focused: bool) {
        // People's messages, bots' and Slackbot's, files and thread
        // broadcasts; not joins, topic changes and the like.
        let kind_notifies = matches!(
            message.subtype.as_deref(),
            None | Some("bot_message" | "slackbot_response" | "thread_broadcast" | "file_share" | "me_message")
        );
        if !kind_notifies || message.user.as_deref() == Some(self.self_id.as_str()) {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        if self.dnd.paused_until(now).is_some() {
            return;
        }
        let conversation = self.conversation(channel);
        let venue = match conversation.map(|c| &c.kind) {
            Some(ConvKind::Im { .. }) => Venue::Dm,
            Some(ConvKind::Mpim) => Venue::GroupDm,
            Some(ConvKind::Channel { .. }) => Venue::Channel,
            // A first DM from someone arrives before its conversation.
            None if channel.starts_with('D') => Venue::Dm,
            None => return,
        };
        let broadcast = message.subtype.as_deref() == Some("thread_broadcast");
        let reply = message.is_reply() && !broadcast;
        let thread_ts = message.thread_ts.clone().filter(|_| reply);
        // Already in front of you: the conversation, or the reply's thread.
        let reading = self.foreground
            && focused
            && match &thread_ts {
                Some(ts) => self.thread.as_ref().is_some_and(|(c, t)| c == channel && t == ts),
                None => self.pane == Pane::Conversation && self.current.as_deref() == Some(channel),
            };
        if reading {
            return;
        }
        let text = crate::richtext::readable(&crate::ui::message::editable_text(self, message));
        let followed = thread_ts.as_deref().is_some_and(|ts| self.follows(channel, ts));
        let arrival = Arrival {
            channel,
            venue,
            mentioned: self.mentions_me(message) || self.notify.has_keyword(&text),
            reply,
            followed,
        };
        if !self.notify.notifies(&arrival) {
            return;
        }
        let (author, _, _) = self.author(message);
        let place = match conversation {
            Some(c) if venue == Venue::Channel => format!("#{}", c.name),
            Some(c) => self.title(c),
            None => author.clone(),
        };
        let title = match (&thread_ts, venue) {
            (Some(_), _) => format!("Thread in {place}"),
            (None, Venue::Dm) => author.clone(),
            (None, Venue::GroupDm | Venue::Channel) => place,
        };
        let words = if self.notify.no_text {
            "New message".to_owned()
        } else {
            preview(&text, message)
        };
        let body = if venue == Venue::Dm && thread_ts.is_none() {
            words
        } else {
            format!("{author}: {words}")
        };
        self.notices.push(Notice {
            title,
            body,
            sound: !self.mute_sounds,
            target: Target {
                team: self.team.id.clone(),
                channel: channel.to_owned(),
                thread_ts,
            },
        });
    }

    /// Whether you follow the thread at `thread_ts`: it is in your
    /// Threads, its parent says so, or the parent is yours.
    fn follows(&self, channel: &str, thread_ts: &str) -> bool {
        self.followed.items.iter().any(|item| item.channel == channel && item.ts == thread_ts)
            || self.thread_subscribed(channel, thread_ts)
            || self
                .histories
                .get(channel)
                .and_then(|history| history.messages.iter().find(|m| m.ts == thread_ts))
                .is_some_and(|parent| parent.user.as_deref() == Some(self.self_id.as_str()))
    }

    /// One of Preferences' Notifications choices for every conversation;
    /// shown at once.
    pub fn set_global_notify(&mut self, name: &'static str, value: String) {
        self.notify.set_global(name, &value);
        self.backend.send(Command::SetGlobalNotify { name, value });
    }

    /// The workspace's theme, by its preset's id; shown at once and kept
    /// on Slack.
    pub fn set_theme(&mut self, id: &str) {
        let Some(preset) = crate::theme::PRESETS.iter().find(|preset| preset.id == id) else { return };
        preset.value.clone_into(&mut self.theme);
        self.backend.send(Command::SetPref {
            name: "ia_theme",
            value: preset.value.to_owned(),
        });
    }

    /// "Mute all messaging sounds from Slack"; shown at once.
    pub fn set_mute_sounds(&mut self, mute: bool) {
        self.mute_sounds = mute;
        self.backend.send(Command::SetPref {
            name: "mute_sounds",
            value: mute.to_string(),
        });
    }
}

/// A message's words on one line, cut to a notification's length; its
/// files' names when it has no words.
fn preview(text: &str, message: &Message) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = if line.is_empty() {
        message.files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join(", ")
    } else {
        line
    };
    if line.chars().count() > PREVIEW {
        let cut: String = line.chars().take(PREVIEW).collect();
        format!("{}…", cut.trim_end())
    } else {
        line
    }
}
