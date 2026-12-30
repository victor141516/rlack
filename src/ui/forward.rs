//! Slack's "Forward this message" dialog, and "Share this file": pick a
//! conversation or a person from the suggestions, add a note if you like,
//! check the message or file in its preview card, then forward it
//! (`chat.shareMessage`, `files.share`) or copy its link.

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Modifiers, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::message::{self, Card};
use super::view::{ForwardForm, Forwarding, ViewState};
use super::{Action, filemenu, widgets};
use crate::backend::Recipient;
use crate::fold::fold;
use crate::model::{ConvKind, Conversation, Message};
use crate::posting::Access;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const MAX_SUGGESTIONS: usize = 8;
const WIDTH: f32 = 472.0;
const ROW: f32 = 32.0;

/// A place to forward to, as the suggestions list it.
enum Suggestion<'a> {
    Person(&'a str),
    Conversation(&'a Conversation),
}

impl Suggestion<'_> {
    fn recipient(&self) -> Recipient {
        match self {
            Suggestion::Person(user) => Recipient::Person((*user).to_owned()),
            Suggestion::Conversation(conversation) => Recipient::Conversation(conversation.id.clone()),
        }
    }
}

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(form) = &mut view.forward else { return };
    let (title, link) = match &form.what {
        Forwarding::Message { channel, ts } => {
            let Some(message) = find_message(ws, channel, ts) else {
                // The message is gone (deleted, or its history unloaded).
                view.forward = None;
                return;
            };
            let public = ws.conversation(channel).is_some_and(|c| c.kind == ConvKind::Channel { private: false });
            let title = if public { "Forward this message" } else { "Forward this private message" };
            (title, Some(message::permalink(ws, channel, message)))
        }
        Forwarding::File(file) => ("Share this file", file.permalink.clone()),
    };
    let modal = egui::Modal::new(Id::unique("forward-message"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            let close = widgets::dialog_title(ui, title, |_| {});
            ui.add_space(20.0);
            destination(ui, ws, form);
            ui.add_space(12.0);
            note(ui, form);
            ui.add_space(16.0);
            preview(ui, ws, &form.what, actions);
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                if let Some(link) = link
                    && widgets::outline_button(ui, "Copy Link").clicked()
                {
                    ui.ctx().copy_text(link);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = form.to.is_some() && !form.sending;
                    if widgets::primary_button(ui, "Forward", theme::SEND, ready).clicked()
                        && let Some(to) = form.to.clone()
                    {
                        form.sending = true;
                        actions.push(Action::Forward { what: form.what.clone(), to, text: form.text.clone() });
                    }
                });
            });
            close
        });
    if modal.inner || modal.should_close() {
        view.forward = None;
    }
}

/// What is passed on, as it will show.
fn preview(ui: &mut Ui, ws: &Workspace, what: &Forwarding, actions: &mut Vec<Action>) {
    match what {
        Forwarding::Message { channel, ts } => {
            let Some(message) = find_message(ws, channel, ts) else { return };
            let (name, avatar, _) = ws.author(message);
            let card = Card {
                author: message.author_key(),
                name: &name,
                avatar: avatar.as_deref(),
                ts: &message.ts,
                place: message::place_label(ws, channel, message.reply_count > 0 || message.is_reply()),
                blocks: &message.blocks,
            };
            message::message_card(ui, ws, &card, actions);
        }
        Forwarding::File(file) => filemenu::card(ui, ws, file),
    }
}

fn find_message<'a>(ws: &'a Workspace, channel: &str, ts: &str) -> Option<&'a Message> {
    ws.histories
        .get(channel)
        .and_then(|history| history.messages.iter().find(|m| m.ts == ts))
        .or_else(|| {
            ws.threads
                .iter()
                .filter(|((thread_channel, _), _)| thread_channel == channel)
                .find_map(|(_, thread)| thread.messages.iter().find(|m| m.ts == ts))
        })
}

/// The "Search for channel or person" field with its suggestions below
/// it, or the place chosen.
fn destination(ui: &mut Ui, ws: &Workspace, form: &mut ForwardForm) {
    let field_id = Id::unique("forward-to");
    let note_id = Id::unique("forward-note");
    if let Some(to) = &form.to {
        let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, 38.0), Sense::hover());
        ui.painter().rect(
            rect,
            CornerRadius::same(8),
            theme::COMPOSER_BG,
            Stroke::new(1.0, theme::BORDER),
            StrokeKind::Inside,
        );
        if chip(ui, ws, to, rect) {
            form.to = None;
            ui.memory_mut(|memory| memory.request_focus(field_id));
        }
        return;
    }
    let suggestions = suggestions(ws, &form.query);
    let focused = ui.memory(|memory| memory.has_focus(field_id));
    let mut picked = None;
    if focused && !suggestions.is_empty() {
        ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                form.suggestion = (form.suggestion + 1) % suggestions.len();
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                form.suggestion = (form.suggestion + suggestions.len() - 1) % suggestions.len();
            }
            if input.consume_key(Modifiers::NONE, Key::Enter) {
                picked = Some(form.suggestion.min(suggestions.len() - 1));
            }
        });
    }
    let field = ui.add(
        egui::TextEdit::singleline(&mut form.query)
            .id(field_id)
            .hint_text(
                egui::RichText::new("Search for channel or person")
                    .font(theme::regular(15.0))
                    .color(theme::PLACEHOLDER),
            )
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(12, 9)),
    );
    super::textmenu::field(&field);
    if field.changed() {
        form.suggestion = 0;
    }
    // The dialog takes the keyboard from the composer behind it.
    if ui.memory(|memory| memory.focused().is_none_or(|id| id != field_id && id != note_id)) {
        field.request_focus();
    }

    // Over the dialog, under the field, until a place is chosen; the field
    // holds the keyboard meanwhile unless the note takes it.
    let list_id = Id::unique("forward-suggestions");
    if !ui.memory(|memory| memory.has_focus(note_id)) && !suggestions.is_empty() {
        let selected = form.suggestion.min(suggestions.len() - 1);
        egui::Area::new(list_id)
            .order(egui::Order::Tooltip)
            .fixed_pos(field.rect.left_bottom() + vec2(-12.0, 0.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(theme::POPUP_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 12))
                    .show(ui, |ui| {
                        ui.set_width(field.rect.width());
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (index, suggestion) in suggestions.iter().enumerate() {
                            if suggestion_row(ui, ws, suggestion, index == selected) {
                                picked = Some(index);
                            }
                        }
                    });
            });
    }
    if let Some(suggestion) = picked.and_then(|index| suggestions.get(index)) {
        form.to = Some(suggestion.recipient());
        form.query.clear();
        form.suggestion = 0;
        ui.memory_mut(|memory| memory.request_focus(note_id));
    }
}

/// The "Add a message, if you'd like." field.
fn note(ui: &mut Ui, form: &mut ForwardForm) {
    let response = ui.add(
        egui::TextEdit::multiline(&mut form.text)
            .id(Id::unique("forward-note"))
            .hint_text(
                egui::RichText::new("Add a message, if you'd like.")
                    .font(theme::regular(15.0))
                    .color(theme::PLACEHOLDER),
            )
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(12, 9)),
    );
    super::textmenu::field(&response);
}

/// With an empty search: you, then your channels and the people you have
/// DMs open with. Otherwise the people and conversations whose names
/// match, those starting with the search first.
fn suggestions<'a>(ws: &'a Workspace, query: &str) -> Vec<Suggestion<'a>> {
    let query = fold(query.trim().trim_start_matches(['@', '#']));
    let channels = ws
        .conversations
        .iter()
        .filter(|c| c.is_channel() && c.is_member && !c.is_archived && ws.access(&c.id) == Access::Anywhere);
    if query.is_empty() {
        let mut out = vec![Suggestion::Person(ws.self_id.as_str())];
        out.extend(channels.map(Suggestion::Conversation));
        out.extend(
            ws.conversations
                .iter()
                .filter(|c| c.is_open && !c.is_archived)
                .filter_map(|c| match &c.kind {
                    ConvKind::Im { user } if *user != ws.self_id => Some(Suggestion::Person(user.as_str())),
                    ConvKind::Mpim => Some(Suggestion::Conversation(c)),
                    _ => None,
                }),
        );
        out.truncate(MAX_SUGGESTIONS);
        return out;
    }
    let mut found: Vec<(bool, Suggestion<'a>)> = Vec::new();
    for user in ws.users.values().filter(|user| !user.deleted) {
        let names = [user.label(), user.real_name.as_str(), user.name.as_str()].map(fold);
        if names.iter().any(|name| name.contains(&query)) {
            found.push((names[0].starts_with(&query), Suggestion::Person(user.id.as_str())));
        }
    }
    for conversation in channels.chain(ws.conversations.iter().filter(|c| c.kind == ConvKind::Mpim && !c.is_archived)) {
        let name = fold(&ws.title(conversation));
        if name.contains(&query) {
            found.push((name.starts_with(&query), Suggestion::Conversation(conversation)));
        }
    }
    found.sort_by_key(|(prefix, _)| !*prefix);
    found.into_iter().map(|(_, suggestion)| suggestion).take(MAX_SUGGESTIONS).collect()
}

/// One suggestion: a person's picture, name and presence, or a
/// conversation's icon and name; "Enter" on the selected one. True when
/// clicked.
fn suggestion_row(ui: &mut Ui, ws: &Workspace, suggestion: &Suggestion<'_>, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let fill = if selected || response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    let label = place_mark(ui, ws, suggestion, rect, fill);
    if selected {
        ui.painter().text(
            pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "Enter",
            theme::regular(13.0),
            theme::TEXT,
        );
    }
    widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// Paints a suggestion's picture or icon and its name in `rect` (`fill`
/// behind it, for the presence ring); returns the name.
fn place_mark(ui: &Ui, ws: &Workspace, suggestion: &Suggestion<'_>, rect: Rect, fill: Color32) -> String {
    let left = rect.left() + 12.0;
    let middle = rect.center().y;
    match suggestion {
        Suggestion::Person(id) => {
            let user = ws.user(id);
            let mut label = user.map_or(*id, |u| u.label()).to_owned();
            let avatar = Rect::from_min_size(pos2(left, middle - 10.0), Vec2::splat(20.0));
            widgets::paint_avatar(ui, avatar, user.and_then(|u| u.avatar.as_deref()), id, &label, 4.0);
            if *id == ws.self_id {
                label.push_str(" (you)");
            }
            let name = ui.painter().text(
                pos2(avatar.right() + 8.0, middle),
                Align2::LEFT_CENTER,
                &label,
                theme::bold(15.0),
                theme::TEXT_STRONG,
            );
            let mut x = name.right() + 8.0;
            if user.is_none_or(|u| !u.is_app()) {
                widgets::presence_dot(ui, pos2(x + 4.0, middle), 4.0, ws.is_active(id), fill);
                x += 16.0;
            }
            if let Some(user) = user
                && *id != ws.self_id
                && !user.real_name.is_empty()
                && user.real_name != user.label()
            {
                ui.painter().text(
                    pos2(x, middle),
                    Align2::LEFT_CENTER,
                    &user.real_name,
                    theme::regular(15.0),
                    theme::MUTED,
                );
            }
            label
        }
        Suggestion::Conversation(conversation) => {
            let icon = match conversation.kind {
                ConvKind::Channel { private: true } => Icon::Lock,
                ConvKind::Channel { private: false } => Icon::Hash,
                _ => Icon::Users,
            };
            widgets::paint_icon(ui, icon, pos2(left + 10.0, middle), 16.0, theme::TEXT);
            let label = ws.title(conversation);
            ui.painter().text(
                pos2(left + 28.0, middle),
                Align2::LEFT_CENTER,
                &label,
                theme::bold(15.0),
                theme::TEXT_STRONG,
            );
            label
        }
    }
}

/// The chosen place inside the field, with a cross to choose again. True
/// when the cross was clicked.
fn chip(ui: &mut Ui, ws: &Workspace, to: &Recipient, field: Rect) -> bool {
    let suggestion = match to {
        Recipient::Person(user) => Suggestion::Person(user.as_str()),
        Recipient::Conversation(id) => match ws.conversation(id) {
            Some(conversation) => Suggestion::Conversation(conversation),
            None => return false,
        },
    };
    let row = Rect::from_min_max(field.min + vec2(4.0, 3.0), field.max - vec2(4.0, 3.0));
    let label = place_mark(ui, ws, &suggestion, row, theme::COMPOSER_BG);
    let cross = Rect::from_center_size(pos2(field.right() - 20.0, field.center().y), Vec2::splat(24.0));
    let response = ui.interact(cross, Id::unique("forward-to-clear"), Sense::click());
    widgets::paint_icon_button(ui, cross, &response, Icon::Close, 14.0, theme::MUTED);
    widgets::named(response, &format!("Remove {label}"))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}
