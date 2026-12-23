//! A conversation's details, as Slack's dialog shows them. A channel's:
//! the About tab (name, topic and description, editable; who created it;
//! leaving; the channel's ID) and the Members tab. A DM's: the person's
//! picture and name, muting, and the About tab (topic; local time, how to
//! reach them and their full profile). A group DM's: muting, its topic and
//! its members.

use egui::{Align2, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::view::{ChannelChange, Modal, ViewState};
use super::{Action, browse, profile, widgets};
use crate::backend::ChannelField;
use crate::model::{ConvKind, Conversation, User};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// Slack's dialog sits this far below the window's top, and as far above
/// its bottom.
const MARGIN: f32 = 108.0;

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(Modal::ChannelDetails { channel, members, editing }) = &mut view.modal else { return };
    let Some(conversation) = ws.conversation(channel) else {
        view.modal = None;
        return;
    };
    let mut close = false;
    let mut change = None;
    // Escape while editing cancels the edit, not the dialog.
    let was_editing = editing.is_some();
    let id = Id::unique("channel-details");
    let height = (ctx.content_rect().height() - 2.0 * MARGIN).max(420.0);
    let modal = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, MARGIN)))
        .frame(widgets::dialog_frame().inner_margin(egui::Margin {
            left: 0,
            right: 0,
            top: 20,
            bottom: 0,
        }))
        .show(ctx, |ui| {
            ui.set_width(582.0);
            let top = ui.min_rect().top();
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(28, 0)).show(ui, |ui| {
                let closed = match &conversation.kind {
                    ConvKind::Channel { private } => {
                        let icon = if *private { "🔒" } else { "#" };
                        widgets::dialog_title(ui, &format!("{icon} {}", conversation.name), |_| {})
                    }
                    ConvKind::Im { user } => person_title(ui, ws, user, ws.notify.muted(&conversation.id)),
                    ConvKind::Mpim => widgets::dialog_title(ui, &ws.title(conversation), |_| {}),
                };
                close |= closed;
                // Slack leaves more room under a DM's picture.
                ui.add_space(if conversation.im_user().is_some() { 18.0 } else { 6.0 });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    star_button(ui, ws, conversation, actions);
                    if conversation.is_dm() {
                        mute_button(ui, ws, &conversation.id, actions);
                    }
                });
            });
            ui.add_space(4.0);
            // A DM has no members to list.
            let count = match conversation.kind {
                ConvKind::Im { .. } => None,
                _ => Some(ws.members(&conversation.id).map(|m| m.count)),
            };
            tabs(ui, members, count);
            widgets::hline(ui, theme::DIVIDER);
            egui::Frame::NONE
                .fill(theme::MAIN_BG)
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 10,
                    se: 10,
                })
                .inner_margin(egui::Margin::symmetric(28, 16))
                .show(ui, |ui| {
                    ui.set_min_height(height - (ui.min_rect().top() - top) - 32.0);
                    if *members && count.is_some() {
                        member_list(ui, ws, conversation, actions, &mut close, &mut change);
                    } else if conversation.is_channel() {
                        about(ui, ws, conversation, editing, actions, &mut close, &mut change);
                    } else {
                        dm_about(ui, ws, conversation, editing, actions, &mut close);
                    }
                });
        });
    if let Some(change) = change {
        view.modal = Some(Modal::Change { channel: conversation.id.clone(), change });
    } else if close || (modal.should_close() && !was_editing) {
        view.modal = None;
    }
}

/// A DM's title: the person's picture and name, a crossed-out bell under
/// the name while muted, and the close button; true when it was clicked.
fn person_title(ui: &mut Ui, ws: &Workspace, user: &str, muted: bool) -> bool {
    let found = ws.user(user);
    let label = found.map_or(user, User::label);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0), Sense::hover());
    let avatar = Rect::from_min_size(row.min, Vec2::splat(78.0));
    widgets::paint_avatar(ui, avatar, profile::picture_url(found).as_deref(), user, label, 12.0);
    let x = avatar.right() + 18.0;
    let name_y = if muted { avatar.top() + 8.0 } else { avatar.center().y };
    let close = Rect::from_center_size(pos2(row.right() - 16.0, row.top() + 12.0), Vec2::splat(32.0));
    let name = ui.painter().layout(
        label.to_owned(),
        theme::black(22.0),
        theme::TEXT_STRONG,
        close.left() - 8.0 - x,
    );
    let name_top = if muted { name_y } else { name_y - name.size().y / 2.0 };
    let name_height = name.size().y;
    ui.painter().galley(pos2(x, name_top), name, theme::TEXT_STRONG);
    if muted {
        widgets::paint_icon(ui, Icon::BellOff, pos2(x + 9.0, name_top + name_height + 18.0), 16.0, theme::TEXT);
    }
    let response = ui.interact(close, ui.scope_id().with("details-close"), Sense::click());
    widgets::paint_icon_button(ui, close, &response, Icon::Close, 18.0, theme::MUTED);
    widgets::named(response, "Close")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// The outlined star under the title, like Slack's.
fn star_button(ui: &mut Ui, ws: &Workspace, conversation: &Conversation, actions: &mut Vec<Action>) {
    let starred = ws.starred.contains(&conversation.id);
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 30.0), Sense::click());
    outline(ui, rect, &response);
    if starred {
        widgets::paint_icon(ui, Icon::StarFilled, rect.center(), 16.0, theme::STAR);
    } else {
        widgets::paint_icon(ui, Icon::Star, rect.center(), 16.0, theme::TEXT_STRONG);
    }
    let label = match (starred, conversation.is_channel()) {
        (true, true) => "Unstar channel",
        (false, true) => "Star channel",
        (true, false) => "Unstar conversation",
        (false, false) => "Star conversation",
    };
    if widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
    {
        actions.push(Action::Star(conversation.id.clone()));
    }
}

/// The outlined "Mute" button beside the star, "Muted" while muted.
fn mute_button(ui: &mut Ui, ws: &Workspace, channel: &str, actions: &mut Vec<Action>) {
    let muted = ws.notify.muted(channel);
    let (icon, text) = if muted { (Icon::BellOff, "Muted") } else { (Icon::Bell, "Mute") };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::bold(14.0), theme::TEXT_STRONG);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 44.0, 30.0), Sense::click());
    outline(ui, rect, &response);
    widgets::paint_icon(ui, icon, pos2(rect.left() + 20.0, rect.center().y), 15.0, theme::TEXT_STRONG);
    ui.painter().galley(
        pos2(rect.left() + 32.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::TEXT_STRONG,
    );
    let label = if muted { "Unmute conversation" } else { "Mute conversation" };
    if widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
    {
        actions.push(Action::Mute {
            channel: channel.to_owned(),
            on: !muted,
        });
    }
}

/// The rounded outline of the buttons under the title.
fn outline(ui: &Ui, rect: Rect, response: &egui::Response) {
    let fill = if response.hovered() { theme::MESSAGE_HOVER } else { theme::POPUP_BG };
    ui.painter()
        .rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, theme::BUTTON_BORDER), StrokeKind::Inside);
}

/// About, then Members with their count once known; only About when
/// `count` is `None` (a DM).
fn tabs(ui: &mut Ui, members: &mut bool, count: Option<Option<u32>>) {
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.spacing_mut().item_spacing.x = 20.0;
        let mut shown = vec![("About".to_owned(), false)];
        match count {
            Some(Some(count)) => shown.push((format!("Members {count}"), true)),
            Some(None) => shown.push(("Members".to_owned(), true)),
            None => {}
        }
        for (label, is_members) in shown {
            let selected = *members == is_members || count.is_none();
            let galley = ui.painter().layout_no_wrap(
                label.clone(),
                theme::bold(14.0),
                if selected { theme::TEXT_STRONG } else { theme::MUTED },
            );
            let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x, 36.0), Sense::click());
            ui.painter()
                .galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, theme::TEXT_STRONG);
            if selected {
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(rect.left() - 2.0, rect.bottom() - 2.0), pos2(rect.right() + 2.0, rect.bottom())),
                    CornerRadius::same(1),
                    theme::TEXT_STRONG,
                );
            }
            if widgets::named(response, &label).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *members = is_members;
            }
        }
    });
}

/// A rounded card of the About tab holding rows split by dividers.
fn card(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::POPUP_BG)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui);
        });
    ui.add_space(16.0);
}

/// What the About tab's rows share: the channel, the edit under way, and
/// the actions to push.
struct About<'a> {
    channel: &'a str,
    editing: &'a mut Option<(ChannelField, String)>,
    actions: &'a mut Vec<Action>,
}

/// One row of a card: a bold title over its value, with an "Edit" link when
/// `field` can be changed; while editing, a field with Save and Cancel.
fn row(ui: &mut Ui, about: &mut About<'_>, title: &str, body: &str, placeholder: &str, field: Option<ChannelField>) {
    let channel = about.channel;
    let editing = &mut *about.editing;
    let actions = &mut *about.actions;
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let this = field.filter(|field| editing.as_ref().is_some_and(|(open, _)| open == field));
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
            if let Some(field) = field
                && this.is_none()
            {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let edit = ui.add(
                        egui::Label::new(egui::RichText::new("Edit").font(theme::bold(13.0)).color(theme::LINK))
                            .sense(Sense::click()),
                    );
                    if edit.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        let current = match field {
                            ChannelField::Name => body.trim_start_matches("# ").to_owned(),
                            _ => crate::richtext::decode_entities(body),
                        };
                        *editing = Some((field, current));
                    }
                });
            }
        });
        ui.add_space(4.0);
        if let Some(field) = this {
            edit_field(ui, channel, field, editing, actions);
            return;
        }
        let (text, color) = if body.is_empty() {
            (placeholder.to_owned(), theme::MUTED)
        } else {
            (crate::richtext::decode_entities(body), theme::TEXT)
        };
        ui.label(egui::RichText::new(text).font(theme::regular(15.0)).color(color));
    });
}

/// The field editing a name, topic or description in place.
fn edit_field(
    ui: &mut Ui,
    channel: &str,
    field: ChannelField,
    editing: &mut Option<(ChannelField, String)>,
    actions: &mut Vec<Action>,
) {
    let Some((_, text)) = editing.as_mut() else { return };
    let input = match field {
        ChannelField::Purpose => egui::TextEdit::multiline(text).desired_rows(3),
        ChannelField::Name | ChannelField::Topic => egui::TextEdit::singleline(text),
    };
    let response = ui.add(
        input
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(10, 8)),
    );
    super::textmenu::field(&response);
    if field == ChannelField::Name {
        *text = browse::normalize(text);
    }
    let valid = match field {
        ChannelField::Name => !text.is_empty() && browse::valid(text),
        ChannelField::Topic | ChannelField::Purpose => true,
    };
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    let entered = response.lost_focus()
        && field != ChannelField::Purpose
        && ui.input(|input| input.key_pressed(egui::Key::Enter));
    ui.add_space(10.0);
    let mut save = entered && valid;
    let mut cancel = ui.input(|input| input.key_pressed(egui::Key::Escape));
    ui.horizontal(|ui| {
        save |= widgets::primary_button(ui, "Save", theme::SEND, valid).clicked();
        cancel |= widgets::outline_button(ui, "Cancel").clicked();
    });
    if save {
        actions.push(Action::SetChannelInfo {
            channel: channel.to_owned(),
            field,
            value: text.trim().to_owned(),
        });
        *editing = None;
    } else if cancel {
        *editing = None;
    }
}

fn about(
    ui: &mut Ui,
    ws: &Workspace,
    conversation: &Conversation,
    editing: &mut Option<(ChannelField, String)>,
    actions: &mut Vec<Action>,
    close: &mut bool,
    change: &mut Option<ChannelChange>,
) {
    let channel = conversation.id.as_str();
    let mut rows = About { channel, editing, actions };
    card(ui, |ui| {
        let name = format!("# {}", conversation.name);
        let field = (!conversation.is_general).then_some(ChannelField::Name);
        row(ui, &mut rows, "Channel name", &name, "", field);
    });
    card(ui, |ui| {
        row(ui, &mut rows, "Topic", &conversation.topic, "Add a topic", Some(ChannelField::Topic));
        widgets::hline(ui, theme::BORDER_SOFT);
        let field = Some(ChannelField::Purpose);
        row(ui, &mut rows, "Description", &conversation.purpose, "Add a description", field);
        if !conversation.creator.is_empty() && conversation.created > 0 {
            widgets::hline(ui, theme::BORDER_SOFT);
            let created = format!(
                "{} on {}",
                ws.user_label(&conversation.creator),
                widgets::local(conversation.created as f64).format("%B %-d, %Y")
            );
            row(ui, &mut rows, "Created by", &created, "", None);
        }
        // Nobody leaves or archives the channel everyone is in.
        if conversation.is_member && !conversation.is_general && !conversation.is_archived {
            if danger_row(ui, "Leave channel", false) {
                rows.actions.push(Action::Membership {
                    channel: conversation.id.clone(),
                    join: false,
                });
                *close = true;
            }
            if danger_row(ui, "Archive channel for everyone", true) {
                *change = Some(ChannelChange::Archive);
            }
        }
    });
    channel_id(ui, channel);
}

/// A row of the About tab that ends something, in red; true when clicked.
fn danger_row(ui: &mut Ui, label: &str, last: bool) -> bool {
    widgets::hline(ui, theme::BORDER_SOFT);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    if response.hovered() {
        let round = if last { 8 } else { 0 };
        let corners = CornerRadius { nw: 0, ne: 0, sw: round, se: round };
        ui.painter().rect_filled(rect.shrink(1.0), corners, theme::MESSAGE_HOVER);
    }
    let at = pos2(rect.left() + 20.0, rect.center().y);
    ui.painter().text(at, Align2::LEFT_CENTER, label, theme::bold(15.0), theme::DANGER);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A DM's or group DM's About tab: the topic; for a DM, the person's local
/// time, how to reach them and a link to their full profile; the ID.
fn dm_about(
    ui: &mut Ui,
    ws: &Workspace,
    conversation: &Conversation,
    editing: &mut Option<(ChannelField, String)>,
    actions: &mut Vec<Action>,
    close: &mut bool,
) {
    let channel = conversation.id.as_str();
    let mut rows = About { channel, editing, actions };
    card(ui, |ui| {
        row(ui, &mut rows, "Topic", &conversation.topic, "Add a topic", Some(ChannelField::Topic));
    });
    if let Some(user) = conversation.im_user() {
        card(ui, |ui| person(ui, ws, user, rows.actions, close));
    }
    channel_id(ui, channel);
}

/// The DM card about the person: local time, email and phone, and "View
/// full profile".
fn person(ui: &mut Ui, ws: &Workspace, user: &str, actions: &mut Vec<Action>, close: &mut bool) {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        if let Some(time) = ws.user(user).and_then(profile::local_time) {
            icon_line(ui, Icon::Clock, |ui| {
                ui.label(egui::RichText::new(time).font(theme::regular(15.0)).color(theme::TEXT));
            });
        }
        if let Some(found) = ws.profiles.get(user) {
            for (icon, value, scheme) in [(Icon::Mail, &found.email, "mailto:"), (Icon::Phone, &found.phone, "tel:")] {
                if value.is_empty() {
                    continue;
                }
                icon_line(ui, icon, |ui| {
                    let link = ui.add(
                        egui::Label::new(egui::RichText::new(value).font(theme::regular(15.0)).color(theme::LINK))
                            .sense(Sense::click()),
                    );
                    if widgets::named(link, value).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        actions.push(Action::OpenUrl(format!("{scheme}{}", value.replace(' ', ""))));
                    }
                });
            }
        }
        let full = ui.add(
            egui::Label::new(egui::RichText::new("View full profile").font(theme::bold(15.0)).color(theme::LINK))
                .sense(Sense::click()),
        );
        if widgets::named(full, "View full profile")
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(Action::ShowProfile(user.to_owned()));
            *close = true;
        }
    });
}

/// A line of the person card: its icon, then `content`.
fn icon_line(ui: &mut Ui, icon: Icon, content: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        widgets::paint_icon(ui, icon, rect.center(), 17.0, theme::TEXT);
        content(ui);
    });
}

/// The conversation's ID under the cards, with a button copying it.
fn channel_id(ui: &mut Ui, channel: &str) {
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(
            egui::RichText::new(format!("Channel ID: {channel}"))
                .font(theme::regular(13.0))
                .color(theme::TEXT_SECONDARY),
        );
        if widgets::icon_button(ui, Icon::Copy, 14.0, 22.0, theme::TEXT_SECONDARY, "Copy channel ID").clicked() {
            ui.ctx().copy_text(channel.to_owned());
        }
    });
}

fn member_list(
    ui: &mut Ui,
    ws: &Workspace,
    conversation: &Conversation,
    actions: &mut Vec<Action>,
    close: &mut bool,
    change: &mut Option<ChannelChange>,
) {
    let mine = conversation.is_channel() && conversation.is_member && !conversation.is_archived;
    if mine {
        if widgets::outline_button(ui, "Add People").clicked() {
            actions.push(Action::AddPeople(conversation.id.clone()));
        }
        ui.add_space(10.0);
    }
    let Some(members) = ws.members(&conversation.id) else {
        let rect = ui.available_rect_before_wrap();
        ui.put(
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 60.0), Vec2::splat(22.0)),
            egui::Spinner::new().size(22.0).color(theme::MUTED),
        );
        return;
    };
    egui::ScrollArea::vertical()
        .id_salt("details-members")
        .max_height(340.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for id in &members.ids {
                let user = ws.user(id);
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                let near = ui.rect_contains_pointer(rect);
                if near {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), theme::MESSAGE_HOVER);
                }
                let avatar = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), Vec2::splat(36.0));
                let label = user.map_or(id.as_str(), |u| u.label());
                widgets::paint_avatar(ui, avatar, user.and_then(|u| u.avatar.as_deref()), id, label, 6.0);
                let name = ui.painter().text(
                    pos2(avatar.right() + 12.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    theme::bold(15.0),
                    theme::TEXT_STRONG,
                );
                let mut x = name.right() + 8.0;
                if *id == ws.self_id {
                    x = ui
                        .painter()
                        .text(pos2(x, rect.center().y), Align2::LEFT_CENTER, "(you)", theme::regular(15.0), theme::MUTED)
                        .right()
                        + 8.0;
                }
                if user.is_none_or(|u| !u.is_app()) {
                    widgets::presence_dot(ui, pos2(x + 4.0, rect.center().y), 4.0, ws.is_active(id), theme::MAIN_BG);
                }
                if widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::OpenDm(id.clone()));
                    *close = true;
                }
                if near && mine && !conversation.is_general && *id != ws.self_id {
                    let at = pos2(rect.right() - 16.0, rect.center().y);
                    let galley = ui.painter().layout_no_wrap("Remove".to_owned(), theme::bold(13.0), theme::LINK);
                    let link = Align2::RIGHT_CENTER.anchor_size(at, galley.size());
                    ui.painter().galley(link.min, galley, theme::LINK);
                    let remove = ui.interact(link.expand(6.0), ui.scope_id().with(("remove", id)), Sense::click());
                    if widgets::named(remove, &format!("Remove {label}"))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        *change = Some(ChannelChange::Remove(id.clone()));
                    }
                }
            }
            if members.count as usize > members.ids.len() {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(format!("and {} more", members.count as usize - members.ids.len()))
                        .font(theme::regular(14.0))
                        .color(theme::MUTED),
                );
            }
        });
}
