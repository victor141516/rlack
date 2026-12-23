//! The sidebar's sections, kept on Slack: making, renaming, ordering and
//! deleting them, which conversations each holds, and marking what they
//! hold read. Changes show at once; Slack's list then has the last word.

use super::Workspace;
use crate::backend::{Command, SectionChange};
use crate::model::Section;

impl Workspace {
    fn section_of(&self, channel: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.is_own() && section.channel_ids.iter().any(|id| id == channel))
    }

    /// The section of your own a conversation is in, by id.
    pub fn own_section(&self, channel: &str) -> Option<&str> {
        self.section_of(channel).map(|section| section.id.as_str())
    }

    /// Moves a conversation to one of your sections, or (`None`) back to
    /// where Slack lists it.
    pub fn move_to_section(&mut self, channel: &str, to: Option<String>) {
        let from = self.own_section(channel).map(str::to_owned);
        if from == to {
            return;
        }
        // A starred one shows only under Starred.
        if to.is_some() && self.starred.iter().any(|id| id == channel) {
            self.set_starred(channel, false);
        }
        for section in &mut self.sections {
            if Some(&section.id) == from.as_ref() {
                section.channel_ids.retain(|id| id != channel);
            }
            if Some(&section.id) == to.as_ref() {
                section.channel_ids.push(channel.to_owned());
            }
        }
        self.backend.send(Command::ChangeSections(SectionChange::Move { channel: channel.to_owned(), from, to }));
    }

    /// Makes a section, `channel` in it if given, or renames the one `id`
    /// names. New ones go right above Channels.
    pub fn save_section(&mut self, id: Option<String>, name: &str, emoji: &str, channel: Option<String>) {
        let (name, emoji) = (name.trim().to_owned(), emoji.trim_matches(':').to_owned());
        if let Some(id) = id {
            let Some(at) = self.sections.iter().position(|section| section.id == id) else { return };
            self.sections[at].name.clone_from(&name);
            self.sections[at].emoji.clone_from(&emoji);
            let above = self.sections.get(at + 1).map(|next| next.id.clone());
            self.backend.send(Command::ChangeSections(SectionChange::Rename { id, name, emoji, above }));
            return;
        }
        if let Some(channel) = &channel
            && self.starred.contains(channel)
        {
            self.set_starred(channel, false);
        }
        let from = channel.as_ref().and_then(|channel| self.own_section(channel)).map(str::to_owned);
        let above = self.sections.iter().find(|section| section.kind == "channels").map(|section| section.id.clone());
        self.backend.send(Command::ChangeSections(SectionChange::Make {
            name,
            emoji,
            above,
            channel: channel.map(|channel| (channel, from)),
        }));
    }

    /// Puts the section `id` right above the section `above`.
    pub fn raise_section(&mut self, id: String, above: String) {
        if let Some(at) = self.sections.iter().position(|section| section.id == id) {
            let section = self.sections.remove(at);
            let to = self.sections.iter().position(|section| section.id == above).unwrap_or(at);
            self.sections.insert(to, section);
        }
        self.backend.send(Command::ChangeSections(SectionChange::Raise { id, above }));
    }

    /// Deletes a section; what it held goes back to where Slack lists it.
    pub fn delete_section(&mut self, id: String) {
        self.sections.retain(|section| section.id != id);
        self.backend.send(Command::ChangeSections(SectionChange::Delete(id)));
    }

    /// Marks these conversations read up to their latest message.
    pub fn mark_all_read(&mut self, channels: &[String]) {
        for channel in channels {
            let latest = self
                .conversation(channel)
                .filter(|conversation| conversation.has_unreads || conversation.mentions > 0)
                .map(|conversation| conversation.latest.clone());
            if let Some(latest) = latest.filter(|latest| !latest.is_empty()) {
                self.mark_read(channel, &latest);
            }
        }
    }

    /// Marks every conversation read.
    pub fn mark_everything_read(&mut self, ctx: &egui::Context) {
        self.held_unread = None;
        for conversation in &mut self.conversations {
            if conversation.latest > conversation.last_read {
                conversation.last_read.clone_from(&conversation.latest);
            }
            conversation.has_unreads = false;
            conversation.mentions = 0;
        }
        self.backend.send(Command::MarkAllRead);
        self.toast("Everything is marked as read".to_owned(), ctx);
    }
}
