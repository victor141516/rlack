//! Slack's New message view in the main pane: a "To:" field that finds
//! people (and channels), then the first message. Sending opens the DM or
//! group DM with them (creating it when needed) and posts there.

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Modifiers, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::view::ViewState;
use super::{Action, widgets};
use crate::model::{ConvKind, Conversation};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const MAX_SUGGESTIONS: usize = 8;

enum Suggestion<'a> {
    Person(String),
    Channel(&'a Conversation),
}

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 20.0, rect.center().y + 2.0),
        Align2::LEFT_CENTER,
        "New message",
        theme::black(18.0),
        theme::TEXT_STRONG,
    );
    widgets::hline(ui, theme::DIVIDER);

    let to_id = Id::unique("new-message-to");
    let text_id = Id::unique("new-message-text");
    let suggestions = suggestions(ws, view);
    let form = &mut view.new_message;
    let to_focused = ui.memory(|memory| memory.has_focus(to_id));
    let mut picked: Option<usize> = None;
    let mut open_now = false;
    if to_focused {
        ui.input_mut(|input| {
            if !suggestions.is_empty() {
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    form.suggestion = (form.suggestion + 1) % suggestions.len();
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    form.suggestion = (form.suggestion + suggestions.len() - 1) % suggestions.len();
                }
            }
            if input.consume_key(Modifiers::NONE, Key::Enter) {
                if suggestions.is_empty() {
                    open_now = !form.recipients.is_empty();
                } else {
                    picked = Some(form.suggestion.min(suggestions.len() - 1));
                }
            }
            if form.query.is_empty() && input.consume_key(Modifiers::NONE, Key::Backspace) {
                form.recipients.pop();
            }
        });
    }

    // The "To:" row: the people chosen, then the search.
    let mut removed = None;
    Frame::NONE.inner_margin(egui::Margin::symmetric(20, 10)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let (label, _) = ui.allocate_exact_size(vec2(22.0, 26.0), Sense::hover());
            ui.painter().text(
                label.left_center(),
                Align2::LEFT_CENTER,
                "To:",
                theme::regular(15.0),
                theme::TEXT,
            );
            for (index, user) in form.recipients.iter().enumerate() {
                if chip(ui, ws, user) {
                    removed = Some(index);
                }
            }
            let hint = if form.recipients.is_empty() { "@somebody or #channel" } else { "" };
            let field = ui.add(
                egui::TextEdit::singleline(&mut form.query)
                    .id(to_id)
                    .frame(Frame::NONE)
                    .hint_text(egui::RichText::new(hint).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    // Centred in the row, level with "To:" and the chips.
                    .margin(vec2(2.0, 0.0))
                    .align(Align2::LEFT_CENTER)
                    // Room for the field's own margins keeps it on the line.
                    .desired_width((ui.available_size_before_wrap().x - 12.0).max(120.0)),
            );
            if field.changed() {
                form.suggestion = 0;
                actions.push(Action::SearchPeople(query_text(&form.query).to_owned()));
            }
            if ui.memory(|memory| memory.focused().is_none()) && form.text.is_empty() {
                field.request_focus();
            }
        });
    });
    widgets::hline(ui, theme::DIVIDER);
    if let Some(index) = removed {
        form.recipients.remove(index);
    }

    // The composer for the first message, at the bottom.
    let ready = !form.recipients.is_empty();
    let mut send = false;
    egui::Panel::bottom("new-message-composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE.inner_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 4,
            bottom: 20,
        }))
        .show(ui, |ui| {
            if ui.memory(|memory| memory.has_focus(text_id))
                && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter))
            {
                send = true;
            }
            Frame::new()
                .fill(theme::COMPOSER_BG)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let hint = if ready {
                            format!("Message {}", names(ws, &form.recipients))
                        } else {
                            "Start a new message".to_owned()
                        };
                        ui.add_enabled(
                            ready,
                            egui::TextEdit::multiline(&mut form.text)
                                .id(text_id)
                                .frame(Frame::NONE)
                                .hint_text(egui::RichText::new(hint).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
                                .font(theme::regular(15.0))
                                .text_color(theme::TEXT_STRONG)
                                .desired_rows(2)
                                .desired_width(ui.available_width() - 44.0),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                            let can_send = ready && !form.text.trim().is_empty();
                            let (rect, response) = ui.allocate_exact_size(vec2(36.0, 30.0), Sense::click());
                            let fill = if can_send { theme::SEND } else { Color32::TRANSPARENT };
                            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
                            let tint = if can_send { Color32::WHITE } else { theme::MUTED };
                            widgets::paint_icon(ui, Icon::ArrowUp, rect.center(), 16.0, tint);
                            if widgets::named(response, "Send now")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                send = true;
                            }
                        });
                    });
                });
        });
    if send && ready && !form.text.trim().is_empty() {
        actions.push(Action::MessagePeople {
            users: form.recipients.clone(),
            text: Some(std::mem::take(&mut form.text).trim_end().to_owned()),
        });
    }
    if open_now {
        actions.push(Action::MessagePeople {
            users: form.recipients.clone(),
            text: None,
        });
    }

    // The suggestions while searching; otherwise who it goes to.
    egui::CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
        if !suggestions.is_empty() {
            let selected = form.suggestion.min(suggestions.len() - 1);
            Frame::NONE.inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, suggestion) in suggestions.iter().enumerate() {
                    if suggestion_row(ui, ws, suggestion, index == selected) {
                        picked = Some(index);
                    }
                }
            });
        } else if !form.query.trim().is_empty() {
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(
                    egui::RichText::new(format!("No matches for “{}”", form.query.trim()))
                        .font(theme::regular(15.0))
                        .color(theme::MUTED),
                );
            });
        } else if ready {
            intro(ui, ws, &form.recipients);
        }
    });

    if let Some(index) = picked
        && let Some(suggestion) = suggestions.get(index)
    {
        match suggestion {
            Suggestion::Person(id) => {
                if !form.recipients.contains(id) {
                    form.recipients.push(id.clone());
                }
                form.query.clear();
                form.suggestion = 0;
                ui.memory_mut(|memory| memory.request_focus(to_id));
            }
            Suggestion::Channel(conversation) => actions.push(Action::Open(conversation.id.clone())),
        }
    }
}

/// The search text without the `@` or `#` Slack lets people type first.
fn query_text(query: &str) -> &str {
    query.trim().trim_start_matches(['@', '#'])
}

/// People (from the workspace and Slack's people search) and, before
/// anyone is chosen, channels, whose names match the query.
fn suggestions<'a>(ws: &'a Workspace, view: &ViewState) -> Vec<Suggestion<'a>> {
    let form = &view.new_message;
    let raw = form.query.trim();
    let query = query_text(raw).to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let matches = |user: &crate::model::User| {
        [user.label(), user.real_name.as_str(), user.name.as_str()]
            .iter()
            .any(|name| name.to_lowercase().contains(&query))
    };
    let mut people: Vec<(bool, String)> = Vec::new();
    if !raw.starts_with('#') {
        let found = ws.people.1.iter().filter(|_| ws.people.0 == query_text(raw));
        let local = ws.users.values().filter(|user| !user.deleted && matches(user)).map(|user| &user.id);
        for id in found.chain(local) {
            if form.recipients.contains(id) || people.iter().any(|(_, known)| known == id) {
                continue;
            }
            let prefix = ws.users.get(id).is_some_and(|user| user.label().to_lowercase().starts_with(&query));
            people.push((prefix, id.clone()));
        }
    }
    people.sort_by_key(|(prefix, _)| !*prefix);
    let mut out: Vec<Suggestion<'a>> = people
        .into_iter()
        .map(|(_, id)| Suggestion::Person(id))
        .take(MAX_SUGGESTIONS)
        .collect();
    if form.recipients.is_empty() && !raw.starts_with('@') {
        let room = MAX_SUGGESTIONS.saturating_sub(out.len()).max(3);
        out.extend(
            ws.conversations
                .iter()
                .filter(|c| c.is_channel() && c.is_member && !c.is_archived && c.name.contains(&query))
                .take(room)
                .map(Suggestion::Channel),
        );
    }
    out
}

/// A chosen person: picture, name, and a cross to take them off. True
/// when the cross was clicked.
fn chip(ui: &mut Ui, ws: &Workspace, id: &str) -> bool {
    let user = ws.user(id);
    let label = user.map_or(id, |u| u.label());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::bold(14.0), theme::REACTION_MINE_TEXT);
    let size = vec2(galley.size().x + 56.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::REACTION_MINE_BG);
    let avatar = Rect::from_min_size(rect.min + vec2(3.0, 3.0), Vec2::splat(20.0));
    widgets::paint_avatar(ui, avatar, user.and_then(|u| u.avatar.as_deref()), id, label, 4.0);
    ui.painter().galley(
        pos2(avatar.right() + 6.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::REACTION_MINE_TEXT,
    );
    let cross = Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), Vec2::splat(20.0));
    let response = ui.interact(cross, Id::unique(("recipient-remove", id)), Sense::click());
    widgets::paint_icon_button(ui, cross, &response, Icon::Close, 12.0, theme::REACTION_MINE_TEXT);
    widgets::named(response, &format!("Remove {label}"))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// One suggestion; true when clicked.
fn suggestion_row(ui: &mut Ui, ws: &Workspace, suggestion: &Suggestion<'_>, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let fill = if selected {
        theme::LINK.gamma_multiply(0.85)
    } else if response.hovered() {
        theme::MESSAGE_HOVER
    } else {
        theme::MAIN_BG
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    let color = if selected { Color32::WHITE } else { theme::TEXT_STRONG };
    let icon_center = pos2(rect.left() + 22.0, rect.center().y);
    let label = match suggestion {
        Suggestion::Person(id) => {
            let user = ws.user(id);
            let label = user.map_or(id.as_str(), |u| u.label()).to_owned();
            let avatar = Rect::from_center_size(icon_center, Vec2::splat(24.0));
            widgets::paint_avatar(ui, avatar, user.and_then(|u| u.avatar.as_deref()), id, &label, 5.0);
            let name = ui.painter().text(
                pos2(rect.left() + 44.0, rect.center().y),
                Align2::LEFT_CENTER,
                &label,
                theme::bold(15.0),
                color,
            );
            let mut x = name.right() + 8.0;
            if user.is_none_or(|u| !u.is_app()) {
                widgets::presence_dot(ui, pos2(x + 4.0, rect.center().y), 4.0, ws.is_active(id), fill);
                x += 16.0;
            }
            let secondary = match user {
                Some(_) if *id == ws.self_id => "(you)".to_owned(),
                Some(user) if !user.real_name.is_empty() && user.real_name != label => user.real_name.clone(),
                _ => String::new(),
            };
            if !secondary.is_empty() {
                let muted = if selected { Color32::from_white_alpha(200) } else { theme::MUTED };
                ui.painter()
                    .text(pos2(x, rect.center().y), Align2::LEFT_CENTER, secondary, theme::regular(15.0), muted);
            }
            label
        }
        Suggestion::Channel(conversation) => {
            let icon = match conversation.kind {
                ConvKind::Channel { private: true } => Icon::Lock,
                _ => Icon::Hash,
            };
            widgets::paint_icon(ui, icon, icon_center, 16.0, color);
            ui.painter().text(
                pos2(rect.left() + 44.0, rect.center().y),
                Align2::LEFT_CENTER,
                &conversation.name,
                theme::bold(15.0),
                color,
            );
            conversation.name.clone()
        }
    };
    widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// Who the message goes to, as Slack shows above an empty conversation.
fn intro(ui: &mut Ui, ws: &Workspace, recipients: &[String]) {
    Frame::NONE.inner_margin(egui::Margin::symmetric(20, 24)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = -12.0;
            for id in recipients.iter().take(4) {
                let user = ws.user(id);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
                ui.painter().rect(
                    rect.expand(2.0),
                    CornerRadius::same(12),
                    theme::MAIN_BG,
                    Stroke::NONE,
                    StrokeKind::Outside,
                );
                widgets::paint_avatar(
                    ui,
                    rect,
                    user.and_then(|u| u.avatar_large.as_deref().or(u.avatar.as_deref())),
                    id,
                    user.map_or(id.as_str(), |u| u.label()),
                    10.0,
                );
            }
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(names(ws, recipients))
                .font(theme::black(22.0))
                .color(theme::TEXT_STRONG),
        );
        ui.add_space(4.0);
        let line = match ws.conversation_with(recipients) {
            Some(_) => "Your earlier conversation opens when you send, or press Enter in the To: field.",
            None if recipients.len() == 1 => "This is the very beginning of your direct message history.",
            None => "This is the very beginning of your direct message history with these people.",
        };
        ui.label(egui::RichText::new(line).font(theme::regular(15.0)).color(theme::TEXT));
    });
}

/// `Ana, Bea and Carl`.
fn names(ws: &Workspace, users: &[String]) -> String {
    let labels: Vec<String> = users.iter().map(|id| ws.user_label(id)).collect();
    match labels.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
