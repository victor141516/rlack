//! Where you may write, and the workflows of the channels where you can't.

use std::collections::HashMap;

use super::Workspace;
use crate::backend::Command;
use crate::posting::{Access, Posting, Trigger};

impl Workspace {
    pub fn access(&self, channel: &str) -> Access {
        self.conversation(channel).map_or(Access::Anywhere, |c| c.posting.access(&self.self_id, self.standing))
    }

    /// A conversation came on screen: asks Slack what its rules come to for
    /// you, and for its workflows.
    pub(super) fn load_posting(&mut self, channel: &str) {
        if self.conversation(channel).is_some_and(|c| c.posting.unsure()) {
            self.backend.send(Command::FetchConversation(channel.to_owned()));
        }
        self.load_workflows(channel);
    }

    fn load_workflows(&mut self, channel: &str) {
        if self.access(channel) == Access::Anywhere {
            return;
        }
        let Some(conversation) = self.conversation(channel) else { return };
        let missing: Vec<String> = conversation
            .posting
            .workflows
            .iter()
            .map(|workflow| workflow.trigger.clone())
            .filter(|trigger| !self.triggers.contains_key(trigger))
            .collect();
        if !missing.is_empty() {
            self.triggers.extend(missing.iter().map(|trigger| (trigger.clone(), Trigger::Loading)));
            self.backend.send(Command::LoadTriggers(missing));
        }
    }

    /// The triggers asked for arrived; those Slack left out are asked for
    /// again the next time.
    pub(super) fn triggers_loaded(&mut self, asked: &[String], found: HashMap<String, Trigger>) {
        self.triggers.extend(found);
        self.triggers.retain(|trigger, state| *state != Trigger::Loading || !asked.contains(trigger));
    }

    /// Slack told a channel's rules on its own.
    pub(super) fn posting_told(&mut self, channel: &str, posting: Posting) {
        if let Some(conversation) = self.conversation_mut(channel) {
            conversation.posting = posting;
            if self.on_screen(channel) {
                self.load_workflows(channel);
            }
        }
    }

    /// Someone changed a channel: its rules may be others now.
    pub(super) fn posting_changed(&mut self, channel: &str, posting: Posting) {
        let Some(conversation) = self.conversation_mut(channel) else { return };
        if conversation.posting.same_rules(&posting) {
            return;
        }
        conversation.posting = posting;
        if self.on_screen(channel) {
            self.load_posting(channel);
        }
    }

    fn on_screen(&self, channel: &str) -> bool {
        self.current.as_deref() == Some(channel)
            || self.thread.iter().chain(&self.thread_windows).any(|(open, _)| open == channel)
    }
}
