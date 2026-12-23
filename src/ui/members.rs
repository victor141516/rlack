//! Who is in a channel: the dialog that adds people, and the questions
//! before taking someone out or archiving the channel.

use egui::{Align, Frame, Id, Key, Layout, Modifiers, Stroke, vec2};

use super::new_message::{Suggestion, chip, people, query_text, suggestion_row};
use super::view::{AddPeople, ChannelChange, Modal, ViewState};
use super::{Action, widgets};
use crate::theme;
use crate::workspace::Workspace;

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    match &mut view.modal {
        Some(Modal::AddPeople(form)) => {
            let done = add(ctx, ws, form, actions);
            // Back to the list they join.
            if done {
                let channel = form.channel.clone();
                view.modal = Some(Modal::ChannelDetails { channel, members: true, editing: None });
            }
        }
        Some(Modal::Change { channel, change }) if ask(ctx, ws, channel, change, actions) => view.modal = None,
        _ => {}
    }
}

/// The Add people dialog; true once it is done with.
fn add(ctx: &egui::Context, ws: &Workspace, form: &mut AddPeople, actions: &mut Vec<Action>) -> bool {
    let name = ws.channel_label(&form.channel);
    let members = ws.members(&form.channel).map_or(&[][..], |members| members.ids.as_slice());
    let found: Vec<Suggestion<'_>> = people(ws, &form.query, |id| form.people.iter().chain(members).any(|known| known == id))
        .into_iter()
        .map(Suggestion::Person)
        .collect();
    let field_id = Id::unique("add-people");
    let mut picked = None;
    if ctx.memory(|memory| memory.has_focus(field_id)) {
        ctx.input_mut(|input| {
            if !found.is_empty() {
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    form.suggestion = (form.suggestion + 1) % found.len();
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    form.suggestion = (form.suggestion + found.len() - 1) % found.len();
                }
                if input.consume_key(Modifiers::NONE, Key::Enter) {
                    picked = Some(form.suggestion.min(found.len() - 1));
                }
            }
            if form.query.is_empty() && input.consume_key(Modifiers::NONE, Key::Backspace) {
                form.people.pop();
            }
        });
    }
    let modal = egui::Modal::new(Id::unique("add-people-dialog")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(520.0);
        let mut close = widgets::dialog_title(ui, "Add people", |_| {});
        ui.label(egui::RichText::new(format!("#{name}")).font(theme::regular(13.0)).color(theme::MUTED));
        ui.add_space(14.0);
        Frame::new()
            .fill(theme::COMPOSER_BG)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    form.people.retain(|id| !chip(ui, ws, id));
                    let hint = if form.people.is_empty() { "Ex. Nathalie, or james@example.com" } else { "" };
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut form.query)
                            .id(field_id)
                            .frame(Frame::NONE)
                            .hint_text(egui::RichText::new(hint).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
                            .font(theme::regular(15.0))
                            .text_color(theme::TEXT_STRONG)
                            .desired_width((ui.available_size_before_wrap().x - 12.0).max(120.0)),
                    );
                    super::textmenu::field(&field);
                    if field.changed() {
                        form.suggestion = 0;
                        actions.push(Action::SearchPeople(query_text(&form.query).to_owned()));
                    }
                    if ui.memory(|memory| memory.focused().is_none()) {
                        field.request_focus();
                    }
                });
            });
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let selected = form.suggestion.min(found.len().saturating_sub(1));
        if !found.is_empty() {
            Frame::new().fill(theme::MAIN_BG).corner_radius(8).inner_margin(4).show(ui, |ui| {
                for (index, person) in found.iter().enumerate() {
                    if suggestion_row(ui, ws, person, index == selected) {
                        picked = Some(index);
                    }
                }
            });
        }
        if found.is_empty() && !form.query.trim().is_empty() {
            let text = format!("Nobody to add matches “{}”", form.query.trim());
            ui.label(egui::RichText::new(text).font(theme::regular(14.0)).color(theme::MUTED));
        }
        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if widgets::primary_button(ui, "Add", theme::SEND, !form.people.is_empty()).clicked() {
                actions.push(Action::Invite {
                    channel: form.channel.clone(),
                    users: std::mem::take(&mut form.people),
                });
                close = true;
            }
        });
        close
    });
    if let Some(Suggestion::Person(id)) = picked.and_then(|index| found.into_iter().nth(index)) {
        form.people.push(id);
        form.query.clear();
        form.suggestion = 0;
        ctx.memory_mut(|memory| memory.request_focus(field_id));
    }
    modal.inner || modal.should_close()
}

/// Asks before a change everyone in the channel sees; true once answered.
fn ask(ctx: &egui::Context, ws: &Workspace, channel: &str, change: &ChannelChange, actions: &mut Vec<Action>) -> bool {
    let name = ws.channel_label(channel);
    let (title, text, button) = match change {
        ChannelChange::Remove(user) => {
            (
                format!("Remove {}?", ws.user_label(user)),
                format!("They'll no longer see new messages in #{name}. If it's public, they can join again."),
                "Remove",
            )
        }
        ChannelChange::Archive => (
            "Archive this channel?".to_owned(),
            format!(
                "#{name} closes for everyone: nobody can write in it any more. Its messages can still be read and \
                 searched, and it can be unarchived later."
            ),
            "Archive Channel",
        ),
    };
    let modal = egui::Modal::new(Id::unique("channel-change")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(460.0);
        let mut done = widgets::dialog_title(ui, &title, |_| {});
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).font(theme::regular(15.0)).color(theme::TEXT));
        ui.add_space(24.0);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if widgets::primary_button(ui, button, theme::DANGER, true).clicked() {
                let channel = channel.to_owned();
                actions.push(match change {
                    ChannelChange::Remove(user) => Action::Kick { channel, user: user.clone() },
                    ChannelChange::Archive => Action::Archive { channel, on: true },
                });
                done = true;
            }
            ui.add_space(8.0);
            done |= widgets::outline_button(ui, "Cancel").clicked();
        });
        done
    });
    modal.inner || modal.should_close()
}
