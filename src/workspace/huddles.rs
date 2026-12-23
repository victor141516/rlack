//! Huddles going on: who is in the one of each conversation. rlack shows
//! them and takes you to them; the call itself is Slack's page.

use super::Workspace;
use crate::model::{Conversation, Huddle, Message};
use crate::notifications::{Notice, Target};

impl Workspace {
    /// The huddle going on in a conversation, with someone in it.
    pub fn huddle(&self, channel: &str) -> Option<&Huddle> {
        self.huddles.get(channel)
    }

    /// Whether this conversation can have one: the workspace allows them,
    /// and there is someone else to talk to.
    pub fn takes_huddles(&self, conversation: &Conversation) -> bool {
        let app = |user: &str| user == self.self_id || self.users.get(user).is_some_and(|user| user.is_app());
        self.team.huddles && !conversation.is_archived && conversation.is_member && !conversation.im_user().is_some_and(app)
    }

    /// Slack's page for a conversation, asking to join its huddle or to
    /// start one. The link Slack shares, `/huddle/…`, stops first at a page
    /// that looks for Slack's desktop app.
    pub fn huddle_link(&self, channel: &str) -> String {
        format!("https://app.slack.com/client/{}/{channel}?open=start_huddle", self.team.id)
    }

    /// Someone came into a huddle or left it, or it ended.
    pub(super) fn huddle_changed(&mut self, channel: &str, huddle: Huddle) {
        let same = self.huddles.get(channel).is_none_or(|known| known.id == huddle.id);
        if !huddle.over && !huddle.participants.is_empty() {
            self.huddles.insert(channel.to_owned(), huddle.clone());
        } else if same {
            self.huddles.remove(channel);
        }
        let Some(history) = self.histories.get_mut(channel) else { return };
        let ours = |message: &&mut Message| message.huddle.as_ref().is_some_and(|known| known.id == huddle.id);
        if let Some(message) = history.messages.iter_mut().rev().find(ours) {
            message.huddle = Some(Box::new(huddle));
            message.touch();
        }
    }

    /// A conversation's messages are here: its last huddle may be going on.
    pub(super) fn note_huddle(&mut self, channel: &str) {
        let last = self
            .histories
            .get(channel)
            .and_then(|history| history.messages.iter().rev().find_map(|message| message.huddle.as_deref()));
        if let Some(huddle) = last.cloned() {
            self.huddle_changed(channel, huddle);
        }
    }

    /// Someone calls you to a huddle: a notification, unless you paused or
    /// muted them.
    pub(super) fn huddle_invite(&mut self, channel: &str, from: &str) {
        let now = chrono::Utc::now().timestamp();
        if self.dnd.paused_until(now).is_some() || self.notify.muted(channel) {
            return;
        }
        let person = self.user_label(from);
        let place = match self.conversation(channel) {
            Some(conversation) if conversation.is_channel() => format!("a huddle in #{}", conversation.name),
            _ => "a huddle".to_owned(),
        };
        self.notices.push(Notice {
            title: person.clone(),
            body: format!("{person} is inviting you to {place}"),
            sound: !self.mute_sounds,
            target: Target {
                team: self.team.id.clone(),
                channel: channel.to_owned(),
                thread_ts: None,
            },
        });
    }
}
