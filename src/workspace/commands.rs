//! Slash commands and apps' shortcuts. Slack runs most commands, its own
//! too; those that only move around the window, or that need to know whom
//! or where a name means, are done here.

use super::{FirstMessage, Workspace, insert};
use crate::backend::Command;
use crate::model::{Conversation, Message, Shortcut};

/// What Slack says of a command it ran.
#[derive(Debug, Default)]
pub struct Reply {
    /// An answer only you see.
    pub text: Option<String>,
    /// The command wasn't right: it goes back in the message box.
    pub keep: bool,
}

/// The command `text` is, with what follows it: `/name rest`. A path
/// (`/usr/bin`) isn't one, nor a text that starts with a space.
pub fn split(text: &str) -> Option<(&str, &str)> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let name = &text[..end];
    let is_name = name.len() > 1 && name.starts_with('/') && !name[1..].contains('/');
    is_name.then(|| (name, text[end..].trim()))
}

impl Workspace {
    /// Runs what was typed as a command in a conversation's message box.
    pub fn run_command(
        &mut self,
        channel: &str,
        thread_ts: Option<String>,
        text: &str,
        mentions: &[(String, String)],
        ctx: &egui::Context,
    ) {
        let Some((name, rest)) = split(text) else { return };
        let key = thread_ts.as_ref().map_or_else(|| channel.to_owned(), |ts| format!("{channel}/{ts}"));
        self.end_draft(&key);
        // An app may have a command of the same name, which wins.
        let own = !self.commands.iter().any(|command| command.name == name && command.app.is_some());
        if own && self.run_here(name, channel, rest, mentions, ctx) {
            return;
        }
        let command = self.slash(channel, thread_ts, text, mentions);
        self.backend.send(command);
    }

    /// What has Slack run the command `text` starts with.
    pub fn slash(
        &mut self,
        channel: &str,
        thread_ts: Option<String>,
        text: &str,
        mentions: &[(String, String)],
    ) -> Command {
        let (name, rest) = split(text).unwrap_or((text, ""));
        let is_custom = |name: &str| self.emoji.contains_key(name);
        let blocks = (!rest.is_empty()).then(|| crate::richtext::to_blocks(rest, mentions, &is_custom));
        Command::Slash {
            channel: channel.to_owned(),
            thread_ts,
            text: text.to_owned(),
            name: name.to_owned(),
            blocks,
            token: self.apps.token(),
        }
    }

    /// The commands rlack does itself; false for the rest.
    fn run_here(
        &mut self,
        name: &str,
        channel: &str,
        rest: &str,
        mentions: &[(String, String)],
        ctx: &egui::Context,
    ) -> bool {
        match name {
            "/open" | "/join" => {
                let Some(id) = self.channel_named(rest, mentions) else { return false };
                if self.conversation(&id).is_none_or(|conversation| !conversation.is_member) {
                    self.set_membership(&id, true);
                }
                self.open(&id);
                self.view.focus = Some(id);
            }
            "/leave" | "/part" if self.conversation(channel).is_some_and(Conversation::is_channel) => {
                self.set_membership(channel, false);
            }
            "/dm" | "/msg" => {
                let Some((user, message)) = self.person_at_start(rest, mentions) else { return false };
                if message.is_empty() {
                    self.message_people(&[user]);
                    return true;
                }
                let first = FirstMessage {
                    users: vec![user],
                    text: message,
                    mentions: mentions.to_vec(),
                    files: Vec::new(),
                };
                self.start_conversation(first);
            }
            "/mute" if rest.is_empty() => {
                let muted = !self.notify.muted(channel);
                self.set_muted(channel, muted);
                let place = self.channel_label(channel);
                self.toast(format!("{place} is {}", if muted { "muted" } else { "no longer muted" }), ctx);
            }
            "/search" if !rest.is_empty() => self.search_messages(rest),
            _ => return false,
        }
        true
    }

    /// The channel `#name` means: one picked from the suggestions, or one
    /// of yours by name.
    fn channel_named(&self, text: &str, mentions: &[(String, String)]) -> Option<String> {
        let name = text.trim().trim_start_matches('#');
        let picked = mentions.iter().find(|(label, id)| label == name && !id.starts_with('U') && !id.starts_with('W'));
        let known = || self.conversations.iter().find(|c| c.is_channel() && c.name == name).map(|c| c.id.clone());
        picked.map(|(_, id)| id.clone()).or_else(known)
    }

    /// The person `text` starts by naming (`@label`), and what follows.
    fn person_at_start(&self, text: &str, mentions: &[(String, String)]) -> Option<(String, String)> {
        let text = text.trim().strip_prefix('@')?;
        let after = |label: &str| {
            let rest = text.strip_prefix(label)?;
            (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim().to_owned())
        };
        let picked = mentions.iter().filter(|(_, id)| id.starts_with(['U', 'W']));
        if let Some(found) = picked.filter_map(|(label, id)| Some((id.clone(), after(label)?))).next() {
            return Some(found);
        }
        self.users.values().filter(|user| !user.deleted).find_map(|user| {
            let rest = after(&user.name).or_else(|| after(user.label()))?;
            Some((user.id.clone(), rest))
        })
    }

    /// Slack ran a command, or wouldn't.
    pub(super) fn command_ran(
        &mut self,
        channel: &str,
        thread_ts: Option<&str>,
        text: &str,
        reply: Result<Reply, String>,
        ctx: &egui::Context,
    ) {
        let keep = match reply {
            Ok(reply) => {
                if let Some(answer) = reply.text {
                    self.show_answer(channel, thread_ts, &answer);
                }
                reply.keep
            }
            Err(error) => {
                self.toast(error, ctx);
                true
            }
        };
        if keep {
            let key = thread_ts.map_or_else(|| channel.to_owned(), |ts| format!("{channel}/{ts}"));
            let draft = self.view.draft(&key);
            if draft.text.is_empty() {
                text.clone_into(&mut draft.text);
                draft.dismissed = Some(text.to_owned());
            }
        }
    }

    /// Shows a command's answer where it was typed, from Slackbot, as Slack
    /// does: only here, and until the conversation is loaded again.
    fn show_answer(&mut self, channel: &str, thread_ts: Option<&str>, text: &str) {
        let now = chrono::Utc::now();
        let message = Message::from_json(&serde_json::json!({
            "ts": format!("{}.{:06}", now.timestamp(), now.timestamp_subsec_micros()),
            "user": "USLACKBOT",
            "text": text,
            "thread_ts": thread_ts,
            "is_ephemeral": true,
        }))
        .expect("local message");
        self.show_ephemeral(channel, message);
    }

    /// A message only you see: it marks nothing unread, and isn't kept.
    pub(super) fn show_ephemeral(&mut self, channel: &str, message: Message) {
        if let Some(user) = message.user.as_deref() {
            self.user(user);
        }
        let thread = message.thread_ts.clone().filter(|ts| *ts != message.ts);
        let messages = match thread {
            Some(ts) => self.threads.get_mut(&(channel.to_owned(), ts)).map(|thread| &mut thread.messages),
            None => self.histories.get_mut(channel).filter(|history| history.loaded).map(|history| &mut history.messages),
        };
        if let Some(messages) = messages {
            insert(messages, message);
        }
    }

    /// Takes a message only you see off the conversation.
    pub fn dismiss(&mut self, channel: &str, ts: &str) {
        if let Some(history) = self.histories.get_mut(channel) {
            history.messages.retain(|message| message.ts != ts);
        }
        for ((thread_channel, _), thread) in &mut self.threads {
            if thread_channel == channel {
                thread.messages.retain(|message| message.ts != ts);
            }
        }
    }

    /// Runs an app's shortcut, on a message or from the message box.
    pub fn run_shortcut(&mut self, shortcut: &Shortcut, message: Option<(&str, &str)>) {
        let token = self.apps.token();
        self.backend.send(Command::RunShortcut {
            app: shortcut.app.id.clone(),
            action: shortcut.id.clone(),
            team: self.team.id.clone(),
            message: message.map(|(channel, ts)| (channel.to_owned(), ts.to_owned())),
            token,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn commands_and_what_only_looks_like_one() {
        assert_eq!(split("/who"), Some(("/who", "")));
        assert_eq!(split("/jira create  a thing "), Some(("/jira", "create  a thing")));
        assert_eq!(split("/remind\nme"), Some(("/remind", "me")));
        for text in ["/", "/usr/bin is a path", " /who", "who", "", "/ who"] {
            assert_eq!(split(text), None, "{text}");
        }
    }
}
