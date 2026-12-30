//! The open conversation: its header and tabs, the message list (with day
//! dividers and runs by the same author), and the composer.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Popup, Rect, RectAlign, Sense, Stroke, StrokeKind, Ui, Vec2, pos2,
    vec2,
};

use super::composer::{self, Spec};
use super::message::{self, Row};
use super::view::{Tab, ViewState};
use super::{Action, posting, shelf, widgets};
use crate::backend::ConnState;
use crate::model::{ConvKind, Conversation, Message, Notify};
use crate::posting::Access;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(channel) = ws.current.clone() else {
        let rect = ui.max_rect();
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Pick a conversation from the sidebar",
            theme::regular(15.0),
            theme::MUTED,
        );
        return;
    };
    conversation(ui, ws, view, &channel, false, actions);
}

/// A conversation: its header, messages and composer; `split` when it
/// sits beside the Saved list, as Slack's split view, with a close button.
pub fn conversation(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    channel: &str,
    split: bool,
    actions: &mut Vec<Action>,
) {
    let conversation = ws.conversation(channel);
    header(ui, ws, view, conversation, channel, split, actions);
    jump_picker(ui.ctx(), view);
    if ws.conn != ConnState::Connected {
        banner(ui, ws.conn);
    }
    match shelf::open_tab(ws, view, channel).filter(|_| !split) {
        Some(Tab::Pins) => return shelf::pins(ui, ws, channel, actions),
        Some(Tab::Home) => return shelf::home(ui, ws, channel, actions),
        None => {}
    }

    let placeholder = match conversation {
        Some(conversation) if conversation.is_channel() => format!("Message #{}", conversation.name),
        Some(conversation) if conversation.im_user() == Some(ws.self_id.as_str()) => "Jot something down".to_owned(),
        Some(conversation) => format!("Message {}", ws.title(conversation)),
        None => "Message".to_owned(),
    };
    egui::Panel::bottom("composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| {
            if let Some(conversation) = conversation.filter(|c| c.is_channel() && c.is_archived) {
                archived_bar(ui, conversation, actions);
                return;
            }
            // A channel opened from the browser without joining: a preview.
            if let Some(conversation) = conversation.filter(|c| c.is_channel() && !c.is_member) {
                join_bar(ui, conversation, actions);
                return;
            }
            if ws.homes.get(channel).is_some_and(|home| !home.writable) {
                bar(ui, |ui| {
                    let text = "This app doesn't take messages.";
                    ui.label(egui::RichText::new(text).font(theme::regular(15.0)).color(theme::MUTED));
                });
                return;
            }
            if ws.access(channel) != Access::Anywhere {
                posting::bar(ui, ws, channel, false, 20, actions);
                return;
            }
            composer::show(
                ui,
                ws,
                view,
                Spec {
                    key: channel.to_owned(),
                    channel: channel.to_owned(),
                    thread_ts: None,
                    placeholder,
                    broadcast_to: None,
                    margin: 20.0,
                },
                actions,
            );
        });
    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show(ui, |ui| messages(ui, ws, view, channel, conversation, actions));
}

fn header(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    conversation: Option<&Conversation>,
    channel: &str,
    split: bool,
    actions: &mut Vec<Action>,
) {
    let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    // The split view's close button takes the right end.
    let rect = if split {
        let close = Rect::from_center_size(pos2(full.right() - 24.0, full.center().y + 2.0), Vec2::splat(28.0));
        let response = ui.interact(close, ui.scope_id().with(("close-split", channel)), Sense::click());
        widgets::paint_icon_button(ui, close, &response, Icon::Close, 18.0, theme::MUTED);
        if widgets::named(response, "Close")
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Close")
            .clicked()
        {
            actions.push(Action::CloseSplit);
        }
        full.with_max_x(full.right() - 32.0)
    } else {
        full
    };
    let painter = ui.painter();
    let mut x = rect.left() + 23.0;
    let y = rect.center().y + 2.0;
    star_button(ui, ws, channel, pos2(x + 9.0, y), actions);
    x += 28.0;
    match conversation {
        Some(conversation) => match &conversation.kind {
            ConvKind::Channel { private } => {
                let right = if ws.takes_huddles(conversation) { 146.0 } else { 112.0 };
                member_stack(ui, ws, conversation, pos2(rect.right() - right, y), actions);
                // The name opens the channel's details.
                let galley = painter.layout_no_wrap(conversation.name.clone(), theme::black(18.0), theme::TEXT_STRONG);
                let button = Rect::from_min_size(pos2(x - 4.0, y - 15.0), vec2(galley.size().x + 32.0, 30.0));
                let response = ui.interact(button, ui.scope_id().with(("channel-details", channel)), Sense::click());
                if response.hovered() {
                    painter.rect_filled(button, CornerRadius::same(6), theme::MESSAGE_HOVER);
                }
                let icon = if *private { Icon::Lock } else { Icon::Hash };
                widgets::paint_icon(ui, icon, pos2(x + 8.0, y), 17.0, theme::TEXT_STRONG);
                x += 20.0;
                painter.galley(pos2(x, y - galley.size().y / 2.0), galley, theme::TEXT_STRONG);
                if widgets::named(response, &format!("Channel details for {}", conversation.name))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::ChannelDetails {
                        channel: channel.to_owned(),
                        members: false,
                    });
                }
            }
            ConvKind::Im { .. } | ConvKind::Mpim => {
                // The picture (or group icon) and name open the
                // conversation's details.
                let title = ws.title(conversation);
                let galley = painter.layout_no_wrap(title.clone(), theme::black(18.0), theme::TEXT_STRONG);
                let lead = if conversation.im_user().is_some() { 34.0 } else { 26.0 };
                let button = Rect::from_min_size(pos2(x - 4.0, y - 15.0), vec2(lead + galley.size().x + 12.0, 30.0));
                let response = ui.interact(button, ui.scope_id().with(("dm-details", channel)), Sense::click());
                if response.hovered() {
                    painter.rect_filled(button, CornerRadius::same(6), theme::MESSAGE_HOVER);
                }
                match conversation.im_user() {
                    Some(user) => {
                        let found = ws.user(user);
                        let avatar = Rect::from_center_size(pos2(x + 12.0, y), Vec2::splat(24.0));
                        widgets::paint_avatar(
                            ui,
                            avatar,
                            found.and_then(|u| u.avatar.as_deref()),
                            user,
                            found.map_or("?", |u| u.label()),
                            6.0,
                        );
                        let ring = if response.hovered() { theme::MESSAGE_HOVER } else { theme::MAIN_BG };
                        widgets::presence_dot(ui, avatar.right_bottom() - vec2(1.0, 1.0), 4.0, ws.is_active(user), ring);
                    }
                    None => widgets::paint_icon(ui, Icon::Users, pos2(x + 9.0, y), 18.0, theme::TEXT_STRONG),
                }
                painter.galley(pos2(x + lead, y - galley.size().y / 2.0), galley, theme::TEXT_STRONG);
                if widgets::named(response, &format!("Conversation details for {title}"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::ChannelDetails {
                        channel: channel.to_owned(),
                        members: false,
                    });
                }
            }
        },
        None => {
            painter.text(pos2(x, y), Align2::LEFT_CENTER, channel, theme::black(18.0), theme::TEXT_STRONG);
        }
    }
    if conversation.is_some_and(|conversation| ws.takes_huddles(conversation)) {
        huddle_button(ui, ws, channel, pos2(rect.right() - 126.0, y), actions);
    }
    notify_button(ui, ws, channel, pos2(rect.right() - 92.0, y), rect.right() - 12.0, actions);
    search_button(ui, conversation, channel, pos2(rect.right() - 58.0, y), actions);
    more_menu(ui, ws, conversation, channel, pos2(rect.right() - 24.0, y), actions);
    if split {
        widgets::hline(ui, theme::DIVIDER);
        return;
    }

    shelf::tabs(ui, ws, view, channel, actions);
    widgets::hline(ui, theme::DIVIDER);
}

/// In place of the composer: nobody writes in an archived channel.
fn archived_bar(ui: &mut Ui, conversation: &Conversation, actions: &mut Vec<Action>) {
    bar(ui, |ui| {
        let title = format!("#{} is archived", conversation.name);
        ui.label(egui::RichText::new(title).font(theme::black(17.0)).color(theme::TEXT_STRONG));
        ui.add_space(8.0);
        if widgets::outline_button(ui, "Unarchive Channel").clicked() {
            actions.push(Action::Archive { channel: conversation.id.clone(), on: false });
        }
    });
}

/// The box a channel shows in place of the composer.
fn bar(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(theme::COMPOSER_BG)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(16))
        .outer_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 4,
            bottom: 20,
        })
        .show(ui, |ui| ui.vertical_centered(contents));
}

/// Slack's bar in place of the composer while previewing a channel.
fn join_bar(ui: &mut Ui, conversation: &Conversation, actions: &mut Vec<Action>) {
    bar(ui, |ui| {
        ui.label(
            egui::RichText::new(format!("You are viewing #{}", conversation.name))
                .font(theme::black(17.0))
                .color(theme::TEXT_STRONG),
        );
        if !conversation.purpose.is_empty() {
            ui.label(
                egui::RichText::new(crate::richtext::decode_entities(&conversation.purpose))
                    .font(theme::regular(14.0))
                    .color(theme::MUTED),
            );
        }
        ui.add_space(8.0);
        if widgets::primary_button(ui, "Join channel", theme::SEND, true).clicked() {
            actions.push(Action::Membership {
                channel: conversation.id.clone(),
                join: true,
            });
        }
    });
}

/// Stars the conversation (Slack's "Starred" sidebar section); filled
/// yellow while starred.
fn star_button(ui: &Ui, ws: &Workspace, channel: &str, center: egui::Pos2, actions: &mut Vec<Action>) {
    let starred = ws.starred.iter().any(|id| id == channel);
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with(("channel-star", channel)), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(button, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    if starred {
        widgets::paint_icon(ui, Icon::StarFilled, center, 17.0, theme::STAR);
    } else {
        widgets::paint_icon(ui, Icon::Star, center, 17.0, theme::MUTED);
    }
    let label = if starred { "Unstar conversation" } else { "Star conversation" };
    if widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
    {
        actions.push(Action::Star(channel.to_owned()));
    }
}

/// The popup of the header's bell, which `RLACK_SHOW=notifications`
/// opens.
pub fn notify_popup_id(channel: &str) -> Id {
    Id::unique(("channel-notify", channel))
}

/// The header's bell (crossed out while muted) and its popup choosing what
/// the conversation notifies about. The popup ends at `popup_right`.
fn notify_button(
    ui: &mut Ui,
    ws: &Workspace,
    channel: &str,
    center: egui::Pos2,
    popup_right: f32,
    actions: &mut Vec<Action>,
) {
    let current = ws.notify.get(channel);
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with(("channel-notify", channel)), Sense::click());
    let icon = if current == Some(Notify::Muted) { Icon::BellOff } else { Icon::Bell };
    widgets::paint_icon_button(ui, button, &response, icon, 18.0, theme::MUTED);
    let response = widgets::named(response, "Edit notifications")
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Edit notifications");
    let options = [
        (Notify::Everything, Icon::BellRing, "All new posts", "Messages and threads you follow"),
        (Notify::Mentions, Icon::Bell, "Just mentions", "@you, @channel, @here"),
        (
            Notify::Muted,
            Icon::BellOff,
            "Mute and hide",
            "Only badge the channel when someone @mentions you",
        ),
    ];
    let frame = Frame::menu(ui.style()).inner_margin(egui::Margin::symmetric(0, 12));
    Popup::menu(&response)
        .id(notify_popup_id(channel))
        .anchor(Rect::from_min_max(button.min, pos2(popup_right, button.bottom())))
        .align(RectAlign::BOTTOM_END)
        .gap(0.0)
        .width(300.0)
        .frame(frame)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (heading, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(
                pos2(heading.left() + 24.0, heading.center().y),
                Align2::LEFT_CENTER,
                "Notify you about…",
                theme::regular(13.0),
                theme::MUTED,
            );
            for (notify, icon, title, detail) in options {
                if notify_option(ui, icon, title, detail, current == Some(notify)).clicked() {
                    actions.push(Action::SetNotify {
                        channel: channel.to_owned(),
                        notify,
                    });
                    ui.close();
                }
            }
        });
}

/// One choice of the bell's popup: icon, title and what it means; in the
/// link colour with a check mark when chosen.
fn notify_option(ui: &mut Ui, icon: Icon, title: &str, detail: &str, chosen: bool) -> egui::Response {
    let width = ui.available_width();
    let (title_color, detail_color) = if chosen { (theme::LINK, theme::LINK) } else { (theme::TEXT_STRONG, theme::MUTED) };
    let title_galley = ui.painter().layout_no_wrap(title.to_owned(), theme::regular(15.0), title_color);
    let detail_galley = ui
        .painter()
        .layout(detail.to_owned(), theme::regular(13.0), detail_color, width - 84.0);
    // Slack leaves 3 points between title and detail.
    let text_height = title_galley.size().y + 3.0 + detail_galley.size().y;
    let (rect, response) = ui.allocate_exact_size(vec2(width, text_height + 10.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let top = rect.top() + 3.0;
    let middle = top + text_height / 2.0;
    if chosen {
        widgets::paint_icon(ui, Icon::Check, pos2(rect.left() + 14.0, middle), 14.0, theme::LINK);
    }
    widgets::paint_icon(ui, icon, pos2(rect.left() + 34.0, middle), 18.0, title_color);
    let title_height = title_galley.size().y;
    ui.painter().galley(pos2(rect.left() + 60.0, top), title_galley, title_color);
    ui.painter()
        .galley(pos2(rect.left() + 60.0, top + title_height + 3.0), detail_galley, detail_color);
    widgets::named(response, title).on_hover_cursor(CursorIcon::PointingHand)
}

/// Starts a huddle, or goes into the one there is, or out of it: green while
/// someone is in one. Its menu has Slack's own page.
fn huddle_button(ui: &Ui, ws: &Workspace, channel: &str, center: egui::Pos2, actions: &mut Vec<Action>) {
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with(("channel-huddle", channel)), Sense::click());
    let going = ws.huddle(channel);
    let inside = ws.in_huddle() == Some(channel);
    let label = match going {
        _ if inside => {
            ui.painter().rect_filled(button, CornerRadius::same(6), theme::SEND);
            widgets::paint_icon(ui, Icon::Headphones, center, 17.0, Color32::WHITE);
            "Leave the huddle".to_owned()
        }
        Some(huddle) => {
            ui.painter().rect_filled(button, CornerRadius::same(6), theme::SEND);
            widgets::paint_icon(ui, Icon::Headphones, center, 17.0, Color32::WHITE);
            let people: Vec<String> = huddle.participants.iter().map(|user| ws.user_label(user)).collect();
            format!("Join the huddle: {}", people.join(", "))
        }
        None => {
            widgets::paint_icon_button(ui, button, &response, Icon::Headphones, 17.0, theme::MUTED);
            "Start a huddle".to_owned()
        }
    };
    let response = widgets::named(response, &label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label);
    if response.clicked() {
        actions.push(if inside { Action::LeaveHuddle } else { Action::JoinHuddle(channel.to_owned()) });
    }
    widgets::by_pointer(egui::Popup::context_menu(&response)).width(240.0).show(|ui| {
        if widgets::icon_menu_item(ui, Some(Icon::ExternalLink), "Huddle in the browser", "", theme::TEXT).clicked() {
            actions.push(Action::OpenUrl(ws.huddle_link(channel)));
        }
    });
}

/// Starts a search of this conversation in the top bar's search box.
fn search_button(
    ui: &mut Ui,
    conversation: Option<&Conversation>,
    channel: &str,
    center: egui::Pos2,
    actions: &mut Vec<Action>,
) {
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with(("channel-search", channel)), Sense::click());
    widgets::paint_icon_button(ui, button, &response, Icon::Search, 18.0, theme::MUTED);
    let label = if conversation.is_some_and(Conversation::is_channel) {
        "Search in channel"
    } else {
        "Search in conversation"
    };
    if widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
    {
        actions.push(Action::SearchIn(channel.to_owned()));
    }
}

/// The header's "More actions" menu: details, the link, leaving.
fn more_menu(
    ui: &mut Ui,
    ws: &Workspace,
    conversation: Option<&Conversation>,
    channel: &str,
    center: egui::Pos2,
    actions: &mut Vec<Action>,
) {
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with(("channel-more", channel)), Sense::click());
    widgets::paint_icon_button(ui, button, &response, Icon::EllipsisVertical, 18.0, theme::MUTED);
    let label = if conversation.is_some_and(Conversation::is_channel) {
        "More channel actions"
    } else {
        "More conversation actions"
    };
    let response = widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label);
    Popup::menu(&response).width(240.0).show(|ui| {
        let details = if conversation.is_some_and(Conversation::is_dm) {
            "Open conversation details"
        } else {
            "Open channel details"
        };
        if ui.button(details).clicked() {
            actions.push(Action::ChannelDetails {
                channel: channel.to_owned(),
                members: false,
            });
            ui.close();
        }
        if let Some(user) = conversation.and_then(Conversation::im_user)
            && ui.button("View full profile").clicked()
        {
            actions.push(Action::ShowProfile(user.to_owned()));
            ui.close();
        }
        if conversation.is_some_and(|c| c.is_channel() && c.is_member && !c.is_archived)
            && ui.button("Add people to channel").clicked()
        {
            actions.push(Action::AddPeople(channel.to_owned()));
            ui.close();
        }
        if ui.button("Copy link").clicked() {
            ui.ctx()
                .copy_text(format!("https://{}.slack.com/archives/{channel}", ws.team.domain));
            ui.close();
        }
        if let Some(conversation) = conversation
            && conversation.is_channel()
            && !conversation.is_general
        {
            ui.separator();
            let leave = egui::RichText::new(format!("Leave #{}", conversation.name)).color(theme::DANGER);
            if ui.button(leave).clicked() {
                actions.push(Action::Membership {
                    channel: channel.to_owned(),
                    join: false,
                });
                ui.close();
            }
        }
    });
}

/// The header's member button: a few members' pictures and the count,
/// ending at `right_center`. Returns its left edge.
fn member_stack(ui: &Ui, ws: &Workspace, conversation: &Conversation, right_center: egui::Pos2, actions: &mut Vec<Action>) -> f32 {
    let Some(members) = ws.members(&conversation.id) else { return right_center.x };
    let shown: Vec<&String> = members.ids.iter().take(3).collect();
    let count = ui
        .painter()
        .layout_no_wrap(members.count.to_string(), theme::bold(13.0), theme::TEXT);
    // Pictures overlap by 8 points; 8 points of room after the last.
    let pictures = if shown.is_empty() { 0.0 } else { 22.0 + (shown.len() - 1) as f32 * 14.0 + 8.0 };
    let width = 8.0 + pictures + count.size().x + 10.0;
    let rect = Rect::from_min_max(
        pos2(right_center.x - width, right_center.y - 15.0),
        pos2(right_center.x, right_center.y + 15.0),
    );
    let response = ui.interact(rect, ui.scope_id().with(("channel-members", &conversation.id)), Sense::click());
    let fill = if response.hovered() { theme::MESSAGE_HOVER } else { theme::MAIN_BG };
    ui.painter()
        .rect(rect, CornerRadius::same(6), fill, Stroke::new(1.0, theme::BORDER_SOFT), StrokeKind::Inside);
    let mut x = rect.left() + 8.0;
    let count_left = x + pictures;
    for id in &shown {
        let user = ws.user(id);
        let avatar = Rect::from_min_size(pos2(x, right_center.y - 11.0), Vec2::splat(22.0));
        ui.painter().rect_filled(avatar.expand(1.5), CornerRadius::same(6), fill);
        widgets::paint_avatar(ui, avatar, user.and_then(|u| u.avatar.as_deref()), id, user.map_or("?", |u| u.label()), 5.0);
        x += 14.0;
    }
    ui.painter()
        .galley(pos2(count_left, right_center.y - count.size().y / 2.0), count, theme::TEXT);
    let label = format!("View all {} members", members.count);
    if widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
    {
        actions.push(Action::ChannelDetails {
            channel: conversation.id.clone(),
            members: true,
        });
    }
    rect.left()
}

fn banner(ui: &mut Ui, state: ConnState) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, egui::Color32::from_rgb(0x3a, 0x33, 0x1a));
    let text = match state {
        ConnState::Connecting => "Connecting…",
        _ => "Trying to reconnect…",
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        theme::bold(13.0),
        theme::MENTION_SELF,
    );
}

/// Whether `message` continues `previous`'s run: same author, same day,
/// within five minutes, neither a system line nor a thread's parent (Slack
/// gives a message with replies its own header, and starts afresh after).
pub fn continues(previous: Option<&Message>, message: &Message) -> bool {
    let Some(previous) = previous else { return false };
    previous.author_key() == message.author_key()
        && !message.author_key().is_empty()
        && !previous.is_system()
        && !message.is_system()
        && previous.reply_count == 0
        && message.reply_count == 0
        && message.time() - previous.time() < 300.0
        && widgets::same_day(previous.time(), message.time())
        && previous.bot.as_ref().map(|b| &b.name) == message.bot.as_ref().map(|b| &b.name)
}

fn messages(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    channel: &str,
    conversation: Option<&Conversation>,
    actions: &mut Vec<Action>,
) {
    let Some(history) = ws.histories.get(channel) else { return };
    if !history.loaded {
        let rect = ui.max_rect();
        if let Some(error) = &history.error {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!("Couldn't load messages: {error}"),
                theme::regular(14.0),
                theme::MUTED,
            );
        } else {
            ui.put(
                Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
                egui::Spinner::new().size(24.0).color(theme::MUTED),
            );
        }
        return;
    }

    let prepended = view.prepended.remove(channel);
    // Slack keeps a short conversation against the composer: the room it
    // doesn't fill goes above it (measured on the previous frame).
    let spacer = view
        .last_content_height
        .get(channel)
        .map_or(0.0, |height| (ui.available_height() - height).max(0.0));
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("messages", channel))
        .auto_shrink(false)
        .stick_to_bottom(true);
    if let Some(offset) = view.forced_offset.remove(channel) {
        // Not stuck to the end this frame, or egui would put it back there.
        area = area.stick_to_bottom(false).vertical_scroll_offset(offset);
    }
    let highlighted = ws.thread.as_ref().filter(|(c, _)| c == channel).map(|(_, ts)| ts.clone());
    let output = area.show_viewport(ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        ui.set_width(width);
        let content_top = ui.min_rect().top();
        ui.add_space(spacer);

        if history.has_more {
            if viewport.top() < 400.0 && !history.loading {
                actions.push(Action::LoadOlder(channel.to_owned()));
            }
            let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
            if history.loading {
                ui.put(
                    Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                    egui::Spinner::new().size(18.0).color(theme::MUTED),
                );
            }
        } else if let Some(conversation) = conversation {
            intro(ui, ws, conversation, actions);
        }

        let unread_from = view
            .unread_from
            .get(channel)
            .map(|ts| crate::model::ts_seconds(ts));
        // A jump to a date older than what's loaded fetches older pages
        // until the history reaches it.
        let jump = view.jump.get(channel).copied();
        if let Some(target) = jump
            && history.has_more
            && history.messages.first().is_some_and(|first| first.time() > target)
            && !history.loading
        {
            actions.push(Action::LoadOlder(channel.to_owned()));
        }
        let mut jump_y = None;
        let mut top_day = None;
        let mut marked = false;
        let mut unread = 0;
        let mut new_y = None;
        let mut previous: Option<&Message> = None;
        for message in &history.messages {
            let start_y = ui.cursor().top() - content_top;
            if start_y <= viewport.top() {
                top_day = Some(message.time());
            }
            if jump_y.is_none() && jump.is_some_and(|target| message.time() >= target) {
                jump_y = Some(start_y);
            }
            if previous.is_none_or(|p| !widgets::same_day(p.time(), message.time())) {
                day_divider(ui, message.time(), channel, view);
                previous = None;
            }
            if unread_from.is_some_and(|read| message.time() > read) {
                unread += 1;
            }
            if !marked && unread_from.is_some_and(|read| message.time() > read) {
                marked = true;
                new_y = Some(start_y);
                new_divider(ui);
                previous = None;
            }
            let compact = continues(previous, message);
            previous = Some(message);

            let key = format!("m:{}", message.ts);
            let y = ui.cursor().top() - content_top;
            if let Some((version, measured_width, height)) = view.heights.get(&key).copied()
                && version == message.version
                && (measured_width - width).abs() < 0.5
                && (y + height < viewport.top() - 600.0 || y > viewport.bottom() + 600.0)
            {
                ui.add_space(height);
                continue;
            }
            let height = message::show(
                ui,
                ws,
                view,
                Row {
                    pane: "main",
                    channel,
                    message,
                    compact,
                    in_thread: false,
                    highlighted: highlighted.as_deref() == Some(message.ts.as_str()),
                },
                actions,
            );
            view.heights.insert(key, (message.version, width, height));
        }
        ui.add_space(12.0);
        // The day being read stays pinned at the top, as Slack's pill does.
        if let Some(day) = top_day
            && viewport.top() > 44.0
        {
            let center = pos2(ui.max_rect().center().x, content_top + viewport.top() + 22.0);
            day_pill(ui, center, day, ui.scope_id().with("day-sticky"), channel, view);
        }
        // Got there, or nothing older is left: show it.
        if jump.is_some() && (jump_y.is_some() || !history.has_more) {
            let y = jump_y.unwrap_or(0.0);
            view.forced_offset.insert(channel.to_owned(), (y - 4.0).max(0.0));
            view.jump.remove(channel);
        }
        (new_y, unread)
    });
    let (new_y, unread) = output.inner;
    if let (Some(y), Some(read)) = (new_y, view.unread_from.get(channel))
        && y < output.state.clamped_offset().y
    {
        let since = widgets::time_label(crate::model::ts_seconds(read));
        let target = (y - 4.0).max(0.0);
        unread_banner(ui, output.inner_rect, channel, unread, &since, target, view);
    }

    let content_height = output.content_size.y - spacer;
    if prepended
        && let (Some(old_height), Some(old_offset)) = (
            view.last_content_height.get(channel).copied(),
            view.last_offset.get(channel).copied(),
        )
    {
        view.forced_offset
            .insert(channel.to_owned(), old_offset + (content_height - old_height));
        ui.ctx().request_discard("older messages above");
    }
    view.last_content_height.insert(channel.to_owned(), content_height);
    view.last_offset.insert(channel.to_owned(), output.state.clamped_offset().y);
}

/// Slack's blue bar over the messages while the "New" line is above
/// them: how many arrived since when (a click scrolls up to them), and
/// "Mark as read", which lets the line go.
fn unread_banner(
    ui: &mut Ui,
    area: Rect,
    channel: &str,
    count: usize,
    since: &str,
    target: f32,
    view: &mut ViewState,
) {
    let bar = Rect::from_min_size(area.left_top(), vec2(area.width(), 32.0));
    ui.painter().rect_filled(bar, 0.0, theme::NEW_MESSAGES);
    let plural = if count == 1 { "" } else { "s" };
    let jump = ui.interact(bar, ui.scope_id().with(("unread-banner", channel)), Sense::click());
    ui.painter().text(
        pos2(bar.left() + 20.0, bar.center().y),
        Align2::LEFT_CENTER,
        format!("{count} new message{plural} since {since}"),
        theme::bold(14.0),
        Color32::WHITE,
    );
    let mark = ui
        .painter()
        .layout_no_wrap("Mark as read".to_owned(), theme::bold(14.0), Color32::WHITE);
    let mark_rect = Rect::from_min_max(
        pos2(bar.right() - 20.0 - mark.size().x - 8.0, bar.top()),
        pos2(bar.right() - 12.0, bar.bottom()),
    );
    let mark_response = ui.interact(mark_rect, ui.scope_id().with(("mark-read", channel)), Sense::click());
    ui.painter()
        .galley(pos2(mark_rect.left(), bar.center().y - mark.size().y / 2.0), mark, Color32::WHITE);
    if widgets::named(mark_response, "Mark as read")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        view.unread_from.remove(channel);
    } else if widgets::named(jump, "Jump to new messages")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        view.forced_offset.insert(channel.to_owned(), target);
    }
}

/// Slack's red line above the first message that arrived since the
/// conversation was last read.
fn new_divider(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let label = ui.painter().layout_no_wrap("New".into(), theme::bold(12.0), theme::DANGER);
    let label_rect = Rect::from_min_size(
        pos2(rect.right() - 20.0 - label.size().x - 12.0, rect.center().y - 9.0),
        vec2(label.size().x + 12.0, 18.0),
    );
    ui.painter().hline(
        rect.left()..=label_rect.left(),
        rect.center().y,
        Stroke::new(1.0, theme::DANGER),
    );
    ui.painter()
        .rect_filled(label_rect, CornerRadius::same(9), theme::MAIN_BG);
    ui.painter()
        .galley(label_rect.center() - label.size() / 2.0, label, theme::DANGER);
}

fn day_divider(ui: &mut Ui, ts: f64, channel: &str, view: &mut ViewState) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, theme::DIVIDER),
    );
    let id = ui.scope_id().with(("day", widgets::day_label(ts)));
    day_pill(ui, rect.center(), ts, id, channel, view);
}

/// A day's pill ("Today ⌄"): it opens Slack's menu for jumping back in
/// the conversation.
fn day_pill(ui: &Ui, center: egui::Pos2, ts: f64, id: egui::Id, channel: &str, view: &mut ViewState) {
    let label = ui
        .painter()
        .layout_no_wrap(widgets::day_label(ts), theme::bold(13.0), theme::TEXT_STRONG);
    let pill = Rect::from_center_size(center, vec2(label.size().x + 44.0, 28.0));
    let response = ui.interact(pill, id, Sense::click());
    ui.painter().rect(
        pill,
        CornerRadius::same(14),
        if response.hovered() { theme::MESSAGE_HOVER } else { theme::MAIN_BG },
        Stroke::new(1.0, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(pill.left() + 16.0, pill.center().y - label.size().y / 2.0),
        label,
        theme::TEXT_STRONG,
    );
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(pill.right() - 16.0, pill.center().y), 12.0, theme::TEXT_STRONG);
    let response = widgets::named(response, "Jump to…").on_hover_cursor(CursorIcon::PointingHand);
    Popup::menu(&response).width(220.0).show(|ui| {
        ui.label(egui::RichText::new("Jump to…").font(theme::regular(13.0)).color(theme::TEXT_SECONDARY));
        let today = chrono::Local::now().date_naive();
        for (label, days) in [("Today", 0), ("Last week", 7), ("Last month", 30)] {
            if widgets::menu_item(ui, label, "", theme::TEXT).clicked() {
                jump_to(view, channel, today - chrono::Duration::days(days));
                ui.close();
            }
        }
        ui.separator();
        if widgets::menu_item(ui, "Jump to a specific date", "", theme::TEXT).clicked() {
            use chrono::Datelike;
            let date = jiff::civil::date(today.year() as i16, today.month() as i8, today.day() as i8);
            view.jump_picker = Some((channel.to_owned(), date));
            ui.close();
        }
    });
}

/// Makes `channel` jump to the first message on or after `day`.
pub fn jump_to(view: &mut ViewState, channel: &str, day: chrono::NaiveDate) {
    view.jump.insert(channel.to_owned(), start_of(day));
}

/// Midnight starting `day`, local time, in Unix seconds.
fn start_of(day: chrono::NaiveDate) -> f64 {
    use chrono::TimeZone;
    chrono::Local
        .from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap_or_default())
        .earliest()
        .map_or(0.0, |time| time.timestamp() as f64)
}

/// The "Jump to a specific date" dialog.
fn jump_picker(ctx: &egui::Context, view: &mut ViewState) {
    let Some((channel, date)) = view.jump_picker.as_mut() else { return };
    let mut close = false;
    let mut jump = None;
    let modal = egui::Modal::new(egui::Id::unique("jump-picker"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(360.0);
            if widgets::dialog_title(ui, "Jump to a specific date", |_| {}) {
                close = true;
            }
            ui.add_space(12.0);
            ui.add(egui_extras::DatePickerButton::new(date).id_salt("jump-date"));
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary_button(ui, "Jump", theme::SEND, true).clicked() {
                    jump = chrono::NaiveDate::from_ymd_opt(
                        i32::from(date.year()),
                        u32::try_from(date.month()).unwrap_or(1),
                        u32::try_from(date.day()).unwrap_or(1),
                    );
                }
                if widgets::outline_button(ui, "Cancel").clicked() {
                    close = true;
                }
            });
        });
    if let Some(day) = jump {
        let channel = channel.clone();
        jump_to(view, &channel, day);
        close = true;
    }
    if close || modal.should_close() {
        view.jump_picker = None;
    }
}

/// A DM's introduction, as Slack's: the large picture with the name and
/// presence beside it, a paragraph, and a button to the profile.
fn dm_intro(ui: &mut Ui, ws: &Workspace, user: &str, actions: &mut Vec<Action>) {
    let found = ws.user(user);
    let me = user == ws.self_id;
    ui.horizontal(|ui| {
        let response = widgets::avatar(
            ui,
            found.and_then(|u| u.avatar_large.as_deref().or(u.avatar.as_deref())),
            user,
            found.map_or("?", |u| u.label()),
            100.0,
            12.0,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::ShowProfile(user.to_owned()));
        }
        ui.add_space(12.0);
        let name = if me { format!("{} (you)", ws.user_label(user)) } else { ws.user_label(user) };
        let label = ui.label(egui::RichText::new(name).font(theme::black(18.0)).color(theme::TEXT_STRONG));
        if found.is_none_or(|u| !u.is_app()) {
            widgets::presence_dot(
                ui,
                pos2(label.rect.right() + 10.0, label.rect.center().y),
                4.5,
                ws.is_active(user),
                theme::MAIN_BG,
            );
        }
    });
    ui.add_space(10.0);
    let (lead, rest) = if me {
        (
            "This is your space. ".to_owned(),
            "Draft messages, list your to-dos, or keep links and files handy. You can also talk to yourself here, \
             but please bear in mind you’ll have to supply both sides of the conversation."
                .to_owned(),
        )
    } else {
        (
            String::new(),
            format!(
                "This conversation is just between @{} and you. Check out their profile to learn more about them.",
                ws.user_label(user)
            ),
        )
    };
    let mut job = egui::text::LayoutJob::default();
    let width = ui.available_width().min(640.0);
    let format = |font| egui::text::TextFormat {
        font_id: font,
        color: theme::TEXT,
        line_height: Some(27.0),
        ..Default::default()
    };
    job.append(&lead, 0.0, format(theme::black(18.0)));
    job.append(&rest, 0.0, format(theme::regular(18.0)));
    ui.allocate_ui(vec2(width, 0.0), |ui| ui.label(job));
    ui.add_space(12.0);
    let button = if me { "Edit Profile" } else { "View Profile" };
    if widgets::outline_button(ui, button).clicked() {
        if me {
            // Editing a profile happens on Slack's site.
            actions.push(Action::OpenUrl(format!("https://{}.slack.com/account/profile", ws.team.domain)));
        } else {
            actions.push(Action::ShowProfile(user.to_owned()));
        }
    }
}

/// The top of a conversation's history, as Slack introduces it.
fn intro(ui: &mut Ui, ws: &Workspace, conversation: &Conversation, actions: &mut Vec<Action>) {
    ui.add_space(24.0);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(20, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            match &conversation.kind {
                ConvKind::Channel { .. } => {
                    ui.label(
                        egui::RichText::new(format!("# {}", conversation.name))
                            .font(theme::black(28.0))
                            .color(theme::TEXT_STRONG),
                    );
                    let creator = if conversation.creator.is_empty() {
                        String::new()
                    } else {
                        format!("@{} created this channel", ws.user_label(&conversation.creator))
                    };
                    let when = match widgets::day_label(conversation.created as f64) {
                        _ if conversation.created <= 0 => ".".to_owned(),
                        day if day == "Today" || day == "Yesterday" => format!(" {}.", day.to_lowercase()),
                        day => format!(" on {day}."),
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "{creator}{when} This is the very beginning of the #{} channel.",
                            conversation.name
                        ))
                        .font(theme::regular(15.0))
                        .color(theme::TEXT),
                    );
                    if !conversation.purpose.is_empty() {
                        ui.label(
                            egui::RichText::new(crate::richtext::decode_entities(&conversation.purpose))
                                .font(theme::regular(15.0))
                                .color(theme::MUTED),
                        );
                    }
                }
                ConvKind::Im { user } => dm_intro(ui, ws, user, actions),
                ConvKind::Mpim => {
                    ui.label(
                        egui::RichText::new(ws.title(conversation))
                            .font(theme::black(22.0))
                            .color(theme::TEXT_STRONG),
                    );
                    ui.label(
                        egui::RichText::new("This is the very beginning of your direct message history with these people.")
                            .font(theme::regular(15.0))
                            .color(theme::TEXT),
                    );
                }
            }
        });
    ui.add_space(16.0);
}
