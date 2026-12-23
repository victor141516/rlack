//! One message row: avatar, name and time (or just the text when it
//! continues the previous author's run), body, files, attachments,
//! reactions and the thread summary, with Slack's hover toolbar.

use chrono::{Datelike, Local, TimeZone};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Id, Key, Layout, Modifiers, Popup, Rect, RectAlign, Sense,
    Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::Action;
use super::text::{self, Base, Link, Target};
use super::view::{ForwardForm, PickerTarget, ViewState};
use super::{attachments, format, player, profile, widgets};
use crate::blockkit::{self, Origin, Service};
use crate::model::{Attachment, FileInfo, Message, SharedMessage, Shortcut};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const GUTTER: f32 = 20.0;
const AVATAR: f32 = 36.0;
const GAP: f32 = 8.0;

pub struct Row<'a> {
    pub pane: &'static str,
    pub channel: &'a str,
    pub message: &'a Message,
    pub compact: bool,
    pub in_thread: bool,
    pub highlighted: bool,
}

/// Draws the row at the cursor and returns its height.
pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, row: Row<'_>, actions: &mut Vec<Action>) -> f32 {
    let message = row.message;
    if message.is_system() {
        return system_row(ui, ws, &row, actions);
    }
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let top = ui.cursor().top();
    let background = ui.painter().add(Shape::Noop);
    let system = false;
    let saved = ws.saved_due(row.channel, &message.ts);
    // A saved message stands on its own, under its marker, as does a pinned
    // one and one only you see.
    let compact = row.compact && saved.is_none() && !message.ephemeral && message.pinned_by.is_none();
    let pad_top = if compact { 4.0 } else { 8.0 };
    let pad_bottom = if compact { 4.0 } else { 8.0 };

    let content_left = left + GUTTER + AVATAR + GAP;
    let content_width = (width - (GUTTER + AVATAR + GAP) - GUTTER).max(80.0);
    let content_rect = Rect::from_min_size(pos2(content_left, top + pad_top), vec2(content_width, 100_000.0));
    let mut content = ui.new_child(
        UiBuilder::new()
            .max_rect(content_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    content.spacing_mut().item_spacing = vec2(4.0, 0.0);
    if let Some(due) = saved {
        saved_line(&mut content, left + GUTTER + AVATAR, due, actions);
    }
    if message.ephemeral {
        ephemeral_line(&mut content, left + GUTTER + AVATAR, row.channel, message, actions);
    }
    if let Some(by) = &message.pinned_by {
        let (line, _) = content.allocate_exact_size(vec2(content.available_width(), 20.0), Sense::hover());
        let icon = pos2(left + GUTTER + AVATAR - 7.0, line.center().y);
        widgets::paint_icon(&content, Icon::Pin, icon, 13.0, theme::MUTED);
        content.painter().text(
            line.left_center(),
            Align2::LEFT_CENTER,
            super::shelf::pinned_by(ws, by),
            theme::regular(13.0),
            theme::MUTED,
        );
    }
    let header_top = content.cursor().top();

    let (name, avatar_url, is_bot) = ws.author(message);
    if !compact {
        header(&mut content, ws, view, &row, &name, is_bot, actions);
    }

    let editing = view
        .editing
        .as_ref()
        .is_some_and(|editing| editing.channel == row.channel && editing.ts == message.ts);
    if editing {
        editor(&mut content, view, row.channel, &message.ts, actions);
    } else {
        body(&mut content, ws, row.channel, message, system, actions);
        if !row.in_thread {
            thread_bar(&mut content, ws, row.channel, message, row.highlighted, actions);
        }
    }

    let content_bottom = content.min_rect().bottom();
    let avatar_rect = Rect::from_min_size(pos2(left + GUTTER, header_top + 2.0), Vec2::splat(AVATAR));
    let bottom = if compact {
        content_bottom
    } else {
        content_bottom.max(avatar_rect.bottom())
    } + pad_bottom;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom));

    if !compact {
        let key = message.author_key();
        widgets::paint_avatar(ui, avatar_rect, avatar_url.as_deref(), key, &name, 8.0);
        let avatar_response = ui.interact(avatar_rect, Id::unique(("avatar", row.pane, &message.ts)), Sense::click());
        if let Some(user) = &message.user {
            if avatar_response.hovered() {
                profile::hovering(ui, view, user, avatar_rect);
            }
            if avatar_response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                actions.push(Action::ShowProfile(user.clone()));
            }
        }
    }

    // The hover toolbar, and the row's highlight.
    let own = message.user.as_deref() == Some(ws.self_id.as_str());
    // Reactions, add reaction, reply, forward, save, more.
    let buttons = 3 + 1 + usize::from(!row.in_thread) + 3;
    let toolbar_width = buttons as f32 * 32.0 + 8.0;
    let toolbar_top = (rect.top() - 18.0).max(ui.clip_rect().top() + 2.0);
    let toolbar = Rect::from_min_size(
        pos2(rect.right() - 16.0 - toolbar_width, toolbar_top),
        vec2(toolbar_width, 40.0),
    );
    let more_id = more_menu_id(row.pane, &message.ts);
    // A right click on the message opens its More actions, as in Slack;
    // on its time, the link's menu instead.
    if !editing
        && !message.pending
        && ui.rect_contains_pointer(rect)
        && ui.input(|input| input.pointer.secondary_clicked())
        && !Popup::is_id_open(ui.ctx(), link_menu_id(row.pane, &message.ts))
    {
        Popup::open_id(ui.ctx(), more_id);
    }
    let picker_open = matches!(&view.picker, Some((PickerTarget::Reaction { ts, .. }, _)) if *ts == message.ts);
    let hovered = !editing
        && !message.pending
        && (ui.rect_contains_pointer(rect)
            || ui.rect_contains_pointer(toolbar)
            || Popup::is_id_open(ui.ctx(), more_id)
            || picker_open
            || view.hover.as_deref() == Some(message.ts.as_str()));

    let fill = if editing || row.highlighted {
        Some(theme::MESSAGE_HIGHLIGHT)
    } else if saved.is_some() {
        Some(theme::SAVED_BG)
    } else if message.pinned_by.is_some() {
        Some(theme::PINNED_BG)
    } else if hovered {
        Some(theme::MESSAGE_HOVER)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().set(background, Shape::rect_filled(rect, 0.0, fill));
    }
    if compact && hovered {
        let font = theme::regular(11.0);
        let galley = ui
            .painter()
            .layout_no_wrap(widgets::time_label(message.time()), font.clone(), theme::MUTED);
        let time = Align2::RIGHT_CENTER.anchor_size(pos2(left + GUTTER + AVATAR, top + pad_top + 11.0), galley.size());
        ui.painter().galley(time.min, galley, theme::MUTED);
        let response = ui.interact(time, Id::unique(("time", row.pane, &message.ts)), Sense::click());
        time_link(ui, ws, &row, response, &font, actions);
    }
    ui.advance_cursor_after_rect(rect);

    // Slack has no copy of one only you see to act on.
    if hovered && !message.failed && !message.ephemeral {
        if let Some(act) = shortcut(ui, &row, own, saved.is_some()) {
            Popup::close_id(ui.ctx(), more_id);
            run(ui, ws, view, &row, act, actions);
        }
        toolbar_ui(ui, ws, view, &row, toolbar, more_id, own, saved.is_some(), actions);
    }
    rect.height()
}

/// The id of a message's More actions menu in `pane`.
pub fn more_menu_id(pane: &str, ts: &str) -> Id {
    Id::unique(("more", pane, ts))
}

/// The right-click menu of a message's time.
fn link_menu_id(pane: &str, ts: &str) -> Id {
    Id::unique(("time-link", pane, ts))
}

/// A message's time, a link to it as in Slack: the hand and an underline
/// on hover, the full date in a tooltip, a right-click menu that copies the
/// link, and Ctrl+click (Cmd on a Mac) on a thread's first message opening
/// the thread in a window of its own. `font` is the time's, for the
/// underline to sit under its line, centred in the response.
fn time_link(
    ui: &Ui,
    ws: &Workspace,
    row: &Row<'_>,
    response: egui::Response,
    font: &egui::FontId,
    actions: &mut Vec<Action>,
) {
    let message = row.message;
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(widgets::full_label(message.time()));
    if response.hovered() {
        let rect = response.rect;
        let line = ui.fonts_mut(|fonts| fonts.row_height(font));
        ui.painter()
            .hline(rect.x_range(), rect.center().y + line / 2.0 - 1.5, Stroke::new(1.0, theme::MUTED));
    }
    if message.reply_count > 0 && response.clicked() && ui.input(|input| input.modifiers.command) {
        actions.push(Action::OpenThreadWindow {
            channel: row.channel.to_owned(),
            ts: message.ts.clone(),
        });
    }
    Popup::context_menu(&response)
        .id(link_menu_id(row.pane, &message.ts))
        .show(|ui| {
            if widgets::icon_menu_item(ui, Some(Icon::Link), "Copy link", "", theme::TEXT).clicked() {
                ui.ctx().copy_text(permalink(ws, row.channel, message));
                ui.close();
            }
        });
}

/// Slack's line above a message you saved: a bookmark at the right of the
/// avatar column, "Saved for later", when its reminder is due, and a "View
/// Saved" link to the Saved view.
fn saved_line(ui: &mut Ui, icon_right: f32, due: i64, actions: &mut Vec<Action>) {
    let mut text = "Saved for later".to_owned();
    if due > 0 {
        text.push_str(" • ");
        text.push_str(&due_label(due, chrono::Utc::now().timestamp()));
    }
    text.push_str(" · ");
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    widgets::paint_icon(ui, Icon::BookmarkFilled, pos2(icon_right - 7.0, rect.center().y), 13.0, theme::LINK);
    let font = theme::bold(13.0);
    let said = ui
        .painter()
        .text(rect.left_center(), Align2::LEFT_CENTER, text, font.clone(), theme::LINK);
    let link = ui.painter().text(
        pos2(said.right(), rect.center().y),
        Align2::LEFT_CENTER,
        "View Saved",
        font,
        theme::LINK,
    );
    let response = ui
        .interact(link, ui.scope_id().with("view-saved"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter()
            .hline(link.x_range(), link.bottom() - 1.0, Stroke::new(1.0, theme::LINK));
    }
    if widgets::named(response, "View Saved").clicked() {
        actions.push(Action::ShowSaved);
    }
}

/// Slack's line above a message nobody else sees: an eye at the right of
/// the avatar column, "Only visible to you", and a link to take it away.
fn ephemeral_line(ui: &mut Ui, icon_right: f32, channel: &str, message: &Message, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    widgets::paint_icon(ui, Icon::Eye, pos2(icon_right - 7.0, rect.center().y), 13.0, theme::MUTED);
    let font = theme::regular(13.0);
    let said = ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        "Only visible to you · ",
        font.clone(),
        theme::MUTED,
    );
    let at = pos2(said.right(), rect.center().y);
    let link = ui.painter().text(at, Align2::LEFT_CENTER, "Dismiss", font, theme::LINK);
    let response = ui.interact(link, ui.scope_id().with("dismiss"), Sense::click());
    if response.hovered() {
        ui.painter().hline(link.x_range(), link.bottom() - 1.0, Stroke::new(1.0, theme::LINK));
    }
    if widgets::named(response, "Dismiss").on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Dismiss {
            channel: channel.to_owned(),
            ts: message.ts.clone(),
        });
    }
}

/// `Due in 8 minutes`, `Due in 3 hours`, `Due Dec 22nd at 9:00 AM`, or
/// `Overdue` once the time has passed.
fn due_label(due: i64, now: i64) -> String {
    let left = due - now;
    if left <= 0 {
        return "Overdue".to_owned();
    }
    let minutes = (left + 59) / 60;
    let hours = (left + 1799) / 3600;
    match () {
        _ if minutes == 1 => "Due in 1 minute".to_owned(),
        _ if minutes < 60 => format!("Due in {minutes} minutes"),
        _ if hours == 1 => "Due in 1 hour".to_owned(),
        _ if hours < 24 => format!("Due in {hours} hours"),
        _ => format!("Due {}", widgets::when_label(due as f64)),
    }
}

/// What the toolbar, the More actions menu and their shortcuts do to a
/// message.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Edit,
    MarkUnread,
    Save(bool),
    Pin(bool),
    /// A reminder at this Unix time.
    Remind(i64),
    /// Notifications for the thread's replies on or off.
    Replies(bool),
    CopyLink,
    CopyText,
    Forward,
    /// An app's shortcut, by its place in the workspace's.
    Shortcut(usize),
    Delete,
}

fn run(ui: &Ui, ws: &Workspace, view: &mut ViewState, row: &Row<'_>, act: Act, actions: &mut Vec<Action>) {
    let message = row.message;
    let channel = row.channel.to_owned();
    let ts = message.ts.clone();
    match act {
        Act::Edit => {
            view.editing = Some(super::view::Editing {
                channel,
                ts,
                text: editable_text(ws, message),
                mentions: editable_mentions(ws, message),
            });
        }
        Act::MarkUnread => actions.push(Action::MarkUnread { channel, ts }),
        Act::Save(on) => actions.push(Action::Save { channel, ts, on }),
        Act::Pin(on) => actions.push(Action::Pin { channel, ts, on }),
        Act::Remind(due) => actions.push(Action::Remind { channel, ts, due }),
        Act::Replies(on) => {
            if let Some(thread_ts) = message.thread_ts.clone() {
                actions.push(Action::SubscribeThread { channel, thread_ts, on });
            }
        }
        Act::CopyLink => ui.ctx().copy_text(permalink(ws, row.channel, message)),
        Act::CopyText => ui.ctx().copy_text(editable_text(ws, message)),
        Act::Forward => view.forward = Some(ForwardForm::new(&channel, &ts)),
        Act::Shortcut(index) => {
            let shortcut = ws.shortcuts.get(index).cloned();
            actions.extend(shortcut.map(|shortcut| Action::RunShortcut(Box::new(shortcut), Some((channel, ts)))));
        }
        Act::Delete => view.confirm_delete = Some((channel, ts)),
    }
}

/// The keys the More actions menu shows, while the pointer is on the
/// message and no field takes the keyboard; Ctrl+C copies the message only
/// when no text is selected.
fn shortcut(ui: &Ui, row: &Row<'_>, own: bool, saved: bool) -> Option<Act> {
    let ctx = ui.ctx();
    if ctx.egui_wants_keyboard_input() {
        return None;
    }
    let selecting = ctx
        .with_plugin(|selection: &mut egui::text_selection::LabelSelectionState| selection.has_selection())
        .unwrap_or(false);
    let message = row.message;
    ui.input_mut(|input| {
        if !selecting && input.events.iter().any(|event| matches!(event, egui::Event::Copy)) {
            return Some(Act::CopyText);
        }
        if input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::S) {
            return Some(Act::Save(!saved));
        }
        if input.consume_key(Modifiers::NONE, Key::P) {
            return Some(Act::Pin(message.pinned_by.is_none()));
        }
        if own && input.consume_key(Modifiers::NONE, Key::E) {
            return Some(Act::Edit);
        }
        if !message.is_reply() && input.consume_key(Modifiers::NONE, Key::U) {
            return Some(Act::MarkUnread);
        }
        if input.consume_key(Modifiers::NONE, Key::L) {
            return Some(Act::CopyLink);
        }
        if own && (input.consume_key(Modifiers::NONE, Key::Delete) || input.consume_key(Modifiers::NONE, Key::Backspace)) {
            return Some(Act::Delete);
        }
        None
    })
}

/// The message's address on Slack; a reply's names its thread.
pub fn permalink(ws: &Workspace, channel: &str, message: &Message) -> String {
    let base = format!(
        "https://{}.slack.com/archives/{channel}/p{}",
        ws.team.domain,
        message.ts.replace('.', "")
    );
    match message.thread_ts.as_deref() {
        Some(thread) if message.is_reply() => format!("{base}?thread_ts={thread}&cid={channel}"),
        _ => base,
    }
}

/// The More actions menu's reminder times from `now`: Unix seconds.
pub fn reminder_times(now: chrono::DateTime<Local>) -> [(&'static str, i64); 5] {
    let at_nine = |days: u64| {
        let day = now.date_naive() + chrono::Days::new(days);
        day.and_hms_opt(9, 0, 0)
            .and_then(|time| Local.from_local_datetime(&time).earliest())
            .map_or(now.timestamp() + days as i64 * 86_400, |time| time.timestamp())
    };
    let seconds = now.timestamp();
    // The next Monday: a week on when today is one.
    let monday = 7 - u64::from(now.weekday().num_days_from_monday());
    [
        ("In 30 mins", seconds + 30 * 60),
        ("In 1 hour", seconds + 3600),
        ("In 3 hours", seconds + 3 * 3600),
        ("Tomorrow at 9:00 AM", at_nine(1)),
        ("Monday at 9:00 AM", at_nine(monday)),
    ]
}

/// Under a huddle's line: who is in it, or was, and the way in.
fn huddle_line(ui: &mut Ui, ws: &Workspace, channel: &str, huddle: &crate::model::Huddle, actions: &mut Vec<Action>) {
    const SHOWN: usize = 8;
    let people = if huddle.over { &huddle.came } else { &huddle.participants };
    if people.is_empty() && huddle.over {
        return;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for id in people.iter().take(SHOWN) {
            let user = ws.user(id);
            let label = user.map_or(id.as_str(), |user| user.label());
            widgets::avatar(ui, user.and_then(|user| user.avatar.as_deref()), id, label, 24.0, 6.0).on_hover_text(label);
        }
        if people.len() > SHOWN {
            let more = format!("+{}", people.len() - SHOWN);
            ui.label(egui::RichText::new(more).font(theme::regular(13.0)).color(theme::MUTED));
        }
        if !huddle.over {
            ui.add_space(4.0);
            if widgets::outline_button(ui, "Join in the Browser").clicked() {
                actions.push(Action::OpenUrl(ws.huddle_link(channel)));
            }
        }
    });
    ui.add_space(2.0);
}

/// A join, leave or topic change: one muted line with an icon in the
/// avatar column, as Slack shows them.
fn system_row(ui: &mut Ui, ws: &Workspace, row: &Row<'_>, actions: &mut Vec<Action>) -> f32 {
    let message = row.message;
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let top = ui.cursor().top();
    let background = ui.painter().add(Shape::Noop);
    let content_left = left + GUTTER + AVATAR + GAP;
    let content_rect = Rect::from_min_size(
        pos2(content_left, top + 6.0),
        vec2((width - (GUTTER + AVATAR + GAP) - GUTTER).max(80.0), 100_000.0),
    );
    let mut content = ui.new_child(UiBuilder::new().max_rect(content_rect).layout(Layout::top_down(Align::Min)));
    let (name, _, _) = ws.author(message);
    let place = format!("#{}", ws.channel_label(row.channel));
    let sentence = match message.subtype.as_deref() {
        Some("channel_join" | "group_join") => Some(format!("{name} joined {place}.")),
        Some("channel_leave" | "group_leave") => Some(format!("{name} left {place}.")),
        Some("channel_archive" | "group_archive") => Some(format!("{name} archived {place}.")),
        Some("channel_unarchive" | "group_unarchive") => Some(format!("{name} unarchived {place}.")),
        _ => message.huddle.as_ref().map(|huddle| huddle.says()),
    };
    content.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        match &sentence {
            Some(sentence) => {
                ui.label(egui::RichText::new(sentence).font(theme::regular(15.0)).color(theme::TEXT));
            }
            None => {
                if let Some(target) = text::blocks(ui, ws, &message.blocks, Base::BODY) {
                    actions.push(target_action(target));
                }
            }
        }
        let font = theme::regular(12.0);
        let time = ui.add(
            egui::Label::new(
                egui::RichText::new(widgets::time_label(message.time()))
                    .font(font.clone())
                    .color(theme::MUTED),
            )
            .sense(Sense::click()),
        );
        time_link(ui, ws, row, time, &font, actions);
    });
    if let Some(huddle) = &message.huddle {
        huddle_line(&mut content, ws, row.channel, huddle, actions);
        if !row.in_thread {
            thread_bar(&mut content, ws, row.channel, message, row.highlighted, actions);
        }
    }
    let bottom = content.min_rect().bottom() + 6.0;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom));
    let icon = match message.subtype.as_deref() {
        Some("channel_join" | "group_join") => Icon::UserPlus,
        _ if message.huddle.is_some() => Icon::Headphones,
        _ => Icon::Hash,
    };
    widgets::paint_icon(ui, icon, pos2(left + GUTTER + AVATAR / 2.0, top + 6.0 + 11.0), 18.0, theme::MUTED);
    if ui.rect_contains_pointer(rect) {
        ui.painter().set(background, Shape::rect_filled(rect, 0.0, theme::MESSAGE_HOVER));
    }
    ui.advance_cursor_after_rect(rect);
    rect.height()
}

fn header(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    row: &Row<'_>,
    name: &str,
    is_bot: bool,
    actions: &mut Vec<Action>,
) {
    let message = row.message;
    // The Threads view says how long ago, as Slack's does.
    let time = if row.pane == "threads" {
        widgets::ago_label(message.time())
    } else {
        widgets::time_label(message.time())
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let name_response = ui.add(
            egui::Label::new(egui::RichText::new(name).font(theme::black(15.0)).color(theme::TEXT_STRONG))
                .sense(Sense::click()),
        );
        if name_response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some(user) = &message.user {
            if name_response.hovered() {
                profile::hovering(ui, view, user, name_response.rect);
            }
            if name_response.clicked() {
                actions.push(Action::ShowProfile(user.clone()));
            }
        }
        if let Some(user) = message.user.as_deref().and_then(|id| ws.users.get(id))
            && !user.status_emoji.is_empty()
            && let Some(emoji) = ws.emoji_text(user.status_emoji.trim_matches(':'))
        {
            ui.label(egui::RichText::new(emoji).font(theme::regular(14.0)))
                .on_hover_text(user.status_text.as_str());
        }
        if is_bot {
            let galley = ui
                .painter()
                .layout_no_wrap("APP".into(), theme::bold(10.0), theme::MUTED);
            let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 8.0, 16.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, CornerRadius::same(3), Color32::from_white_alpha(20));
            ui.painter()
                .galley(rect.center() - galley.size() / 2.0, galley, theme::MUTED);
        }
        let font = theme::regular(12.0);
        let time = ui.add(
            egui::Label::new(egui::RichText::new(time).font(font.clone()).color(theme::MUTED))
                .sense(Sense::click()),
        );
        time_link(ui, ws, row, time, &font, actions);
    });
}

fn body(ui: &mut Ui, ws: &Workspace, channel: &str, message: &Message, system: bool, actions: &mut Vec<Action>) {
    let origin = origin(channel, message, None);
    let base = Base {
        color: if message.pending || system { theme::MUTED } else { theme::TEXT },
        origin: origin.as_ref(),
        ..Base::BODY
    };
    if let Some(target) = text::blocks_edited(ui, ws, &message.blocks, base, message.edited) {
        actions.push(target_action(target));
    }
    if message.failed {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Message not sent.")
                    .font(theme::regular(13.0))
                    .color(theme::DANGER),
            );
            let retry = ui.add(
                egui::Label::new(egui::RichText::new("Try again").font(theme::bold(13.0)).color(theme::LINK))
                    .sense(Sense::click()),
            );
            if retry.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                actions.push(Action::Resend {
                    channel: channel.to_owned(),
                    ts: message.ts.clone(),
                });
            }
        });
    }
    for file in &message.files {
        ui.add_space(6.0);
        file_ui(ui, ws, message, file, actions);
    }
    for attachment in &message.attachments {
        ui.add_space(8.0);
        let origin = self::origin(channel, message, Some(attachment));
        attachment_ui(ui, ws, attachment, Base { origin: origin.as_ref(), ..base }, actions);
    }
    if !message.reactions.is_empty() {
        ui.add_space(6.0);
        reactions(ui, ws, channel, message, actions);
    }
}

/// Where the elements of a message (or of one of its attachments) are, for
/// their app: only apps' messages have elements that work.
fn origin(channel: &str, message: &Message, attachment: Option<&Attachment>) -> Option<Origin> {
    let blocks = attachment.map_or(&message.blocks, |attachment| &attachment.body);
    if blockkit::elements(blocks).is_empty() {
        return None;
    }
    Some(Origin::Message {
        channel: channel.to_owned(),
        ts: message.ts.clone(),
        thread_ts: message.thread_ts.clone(),
        ephemeral: message.ephemeral,
        attachment: attachment.map(|attachment| (attachment.id.clone(), attachment.callback_id.clone())),
        function: message.function.clone(),
        service: Service {
            bot: message.bot_id.clone()?,
            team: message.app_team.clone(),
            app: message.app_id.clone().unwrap_or_default(),
            bot_user: message.user.clone().unwrap_or_default(),
        },
    })
}

pub fn target_action(target: Target) -> Action {
    match target {
        Target::Use(interaction) => Action::Use(interaction),
        Target::Suggest(interaction) => Action::Suggest(interaction),
        Target::SearchPeople(query) => Action::SearchPeople(query),
        Target::SearchChannels(query) => Action::BrowseChannels(query),
        Target::Do(action) => *action,
        Target::Link(Link::Url(url)) => Action::OpenUrl(url),
        Target::Link(Link::User(user)) => Action::OpenDm(user),
        Target::Link(Link::Channel(channel)) => Action::Open(channel),
    }
}

/// The thread summary under a parent: who replied and how many; hovered,
/// "View thread"; while the thread is open, when the last reply came.
pub fn thread_bar(ui: &mut Ui, ws: &Workspace, channel: &str, message: &Message, open: bool, actions: &mut Vec<Action>) {
    if message.reply_count == 0 {
        return;
    }
    let width = ui.available_width().min(600.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    let hovered = response.hovered();
    if hovered || open {
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            theme::MAIN_BG,
            Stroke::new(1.0, theme::BORDER_SOFT),
            StrokeKind::Inside,
        );
    }
    let mut x = rect.left() + 5.0;
    for user in message.reply_users.iter().take(5) {
        let avatar = Rect::from_min_size(pos2(x, rect.center().y - 12.0), Vec2::splat(24.0));
        let found = ws.user(user);
        widgets::paint_avatar(
            ui,
            avatar,
            found.and_then(|u| u.avatar.as_deref()),
            user,
            found.map_or("?", |u| u.label()),
            5.0,
        );
        x += 28.0;
    }
    x += 4.0;
    let count = if message.reply_count == 1 {
        "1 reply".to_owned()
    } else {
        format!("{} replies", message.reply_count)
    };
    let galley = ui.painter().layout_no_wrap(count, theme::bold(13.0), theme::LINK);
    let count_width = galley.size().x;
    ui.painter()
        .galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, theme::LINK);
    x += count_width + 8.0;
    let detail = if hovered {
        "View thread".to_owned()
    } else if open {
        message
            .latest_reply
            .as_deref()
            .map(|ts| widgets::when_label(crate::model::ts_seconds(ts)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    ui.painter().text(
        pos2(x, rect.center().y),
        Align2::LEFT_CENTER,
        detail,
        theme::regular(13.0),
        theme::MUTED,
    );
    if hovered {
        widgets::paint_icon(ui, Icon::ChevronRight, pos2(rect.right() - 16.0, rect.center().y), 16.0, theme::MUTED);
    }
    let label = if message.reply_count == 1 {
        "1 reply".to_owned()
    } else {
        format!("{} replies", message.reply_count)
    };
    if widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenThread {
            channel: channel.to_owned(),
            ts: message.ts.clone(),
        });
    }
}

fn reactions(ui: &mut Ui, ws: &Workspace, channel: &str, message: &Message, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for reaction in &message.reactions {
            let mine = reaction.users.contains(&ws.self_id);
            let count = reaction.count.to_string();
            let text_color = if mine { theme::REACTION_MINE_TEXT } else { theme::TEXT };
            let count_galley = ui.painter().layout_no_wrap(count, theme::bold(12.0), text_color);
            let width = 8.0 + 16.0 + 5.0 + count_galley.size().x + 8.0;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
            let (fill, stroke) = if mine {
                (theme::REACTION_MINE_BG, Stroke::new(1.0, theme::LINK))
            } else if response.hovered() {
                (theme::REACTION_BG, Stroke::new(1.0, theme::MUTED))
            } else {
                (theme::REACTION_BG, Stroke::new(1.0, Color32::TRANSPARENT))
            };
            ui.painter()
                .rect(rect, CornerRadius::same(12), fill, stroke, StrokeKind::Inside);
            let emoji_rect = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(16.0));
            paint_emoji(ui, ws, &reaction.name, emoji_rect);
            ui.painter().galley(
                pos2(emoji_rect.right() + 5.0, rect.center().y - count_galley.size().y / 2.0),
                count_galley,
                text_color,
            );
            let names: Vec<String> = reaction.users.iter().take(12).map(|user| ws.user_label(user)).collect();
            let response = widgets::named(
                response,
                &format!(":{}: {}", reaction.name, reaction.count),
            )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{} reacted with :{}:", names.join(", "), reaction.name));
            if response.clicked() {
                actions.push(Action::React {
                    channel: channel.to_owned(),
                    ts: message.ts.clone(),
                    name: reaction.name.clone(),
                });
            }
        }
        let (rect, response) = ui.allocate_exact_size(vec2(32.0, 24.0), Sense::click());
        let fill = if response.hovered() {
            Color32::from_rgb(0x30, 0x33, 0x37)
        } else {
            theme::REACTION_BG
        };
        ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
        widgets::paint_icon(ui, Icon::AddReaction, rect.center(), 15.0, theme::MUTED);
        if widgets::named(response, "Add reaction")
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Add reaction")
            .clicked()
        {
            actions.push(Action::Picker(
                PickerTarget::Reaction {
                    channel: channel.to_owned(),
                    ts: message.ts.clone(),
                },
                rect.left_bottom(),
            ));
        }
    });
}

/// An emoji by name inside `rect`: standard ones as text (coloured by the
/// emoji plugin), custom ones as pictures.
pub fn paint_emoji(ui: &Ui, ws: &Workspace, name: &str, rect: Rect) {
    if let Some(text) = ws.emoji_text(name) {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            theme::regular(rect.height() * 0.95),
            theme::TEXT_STRONG,
        );
    } else if let Some(url) = ws.custom_emoji_url(name) {
        egui::Image::new(url).show_loading_spinner(false).paint_at(ui, rect);
    } else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!(":{name}:"),
            theme::regular(11.0),
            theme::MUTED,
        );
    }
}

/// A shared file as Slack draws it: a picture (named above it) or a
/// video's still that opens the viewer, sound to play, or a card with the
/// file's kind, name, type and size that opens the file in Slack. Files
/// still uploading show their progress.
fn file_ui(ui: &mut Ui, ws: &Workspace, message: &Message, file: &FileInfo, actions: &mut Vec<Action>) {
    let progress = message
        .client_msg_id
        .as_ref()
        .filter(|_| message.pending)
        .and_then(|id| ws.uploads.get(id))
        .map(|sending| attachments::progress(sending, &file.id));
    let name = if file.title.is_empty() { &file.name } else { &file.title };
    if file.is_image()
        && let Some((url, width, height)) = &file.thumb
    {
        ui.label(egui::RichText::new(name).font(theme::regular(13.0)).color(theme::MUTED));
        ui.add_space(4.0);
        let scale = (360.0 / width).min(360.0 / height).min(1.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width * scale, height * scale), Sense::click());
        egui::Image::new(url.as_str()).corner_radius(8).paint_at(ui, rect);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, Color32::from_white_alpha(if response.hovered() { 40 } else { 18 })),
            StrokeKind::Inside,
        );
        if let Some(fraction) = progress {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), Color32::from_black_alpha(110));
            attachments::paint_progress(ui, rect, fraction);
        }
        if widgets::named(response, name)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(Action::Files(attachments::FileAction::View(Box::new(file.clone()))));
        }
        return;
    }
    if file.playback.is_some() {
        if file.is_video() {
            player::video_still(ui, file, name, actions);
        } else {
            player::audio_card(ui, ws, file, name, actions);
        }
        return;
    }
    let kind = attachments::kind(&file.filetype, &file.mimetype);
    let pretty = if file.pretty_type.is_empty() { kind.label } else { file.pretty_type.as_str() };
    let detail = match progress {
        Some(fraction) => format!("Uploading… {:.0}%", fraction * 100.0),
        None if file.size > 0 => format!("{pretty} · {}", attachments::pretty_size(file.size)),
        None => pretty.to_owned(),
    };
    let width = ui.available_width().min(420.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 62.0), Sense::click());
    attachments::paint_card(ui, rect, name, &detail, &kind, response.hovered());
    if let Some(fraction) = progress {
        attachments::paint_progress(ui, rect, fraction);
    }
    let response = widgets::named(response, name);
    if (file.permalink.is_some() || file.url_private.is_some())
        && response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    {
        actions.push(Action::Files(attachments::FileAction::View(Box::new(file.clone()))));
    }
}

/// Text inside attachments: Slack's quieter 13px.
const ATTACHMENT_TEXT: Base<'static> = Base {
    size: 13.0,
    color: theme::TEXT_SECONDARY,
    line_height: 18.0,
    heavy: false,
    origin: None,
};

/// Paints `url` filling `rect` without stretching (CSS `object-fit: cover`).
fn paint_cover(ui: &Ui, url: &str, rect: Rect, corners: CornerRadius) {
    let image = egui::Image::new(url).show_loading_spinner(false).corner_radius(corners);
    if let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), rect.size()) {
        let (tw, th) = (texture.size.x.max(1.0), texture.size.y.max(1.0));
        let scale = (rect.width() / tw).max(rect.height() / th);
        let (vw, vh) = (rect.width() / (tw * scale), rect.height() / (th * scale));
        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(vw, vh));
        image.uv(uv).paint_at(ui, rect);
    } else {
        ui.painter().rect_filled(rect, corners, theme::REACTION_BG);
    }
}

/// A link preview as Slack draws it: a bordered card with the title, the
/// description, the site, and the picture on the right.
fn unfurl_card(ui: &mut Ui, ws: &Workspace, attachment: &Attachment, actions: &mut Vec<Action>) {
    const THUMB: f32 = 98.0;
    let picture = attachment
        .thumb
        .clone()
        .or_else(|| attachment.image.as_ref().map(|(url, _, _)| url.clone()));
    let width = ui.available_width().min(700.0);
    let text_width = width - if picture.is_some() { THUMB } else { 0.0 } - 24.0;
    let top_left = ui.cursor().min;
    let mut content = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(top_left + vec2(12.0, 12.0), vec2(text_width, 10_000.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    content.spacing_mut().item_spacing.y = 2.0;
    if !attachment.title.is_empty() {
        let mut job = egui::text::LayoutJob::single_section(
            attachment.title.clone(),
            egui::TextFormat::simple(theme::bold(15.0), theme::TEXT_STRONG),
        );
        job.wrap.max_width = text_width;
        let galley = content.painter().layout_job(job);
        let title = content.add(egui::Label::new(galley).sense(Sense::click()));
        if let Some(link) = &attachment.title_link
            && title.on_hover_cursor(CursorIcon::PointingHand).clicked()
        {
            actions.push(Action::OpenUrl(link.clone()));
        }
    }
    if let Some(target) = text::blocks(&mut content, ws, &attachment.body, ATTACHMENT_TEXT) {
        actions.push(target_action(target));
    }
    let source = if attachment.service_name.is_empty() {
        &attachment.author
    } else {
        &attachment.service_name
    };
    if !source.is_empty() {
        content.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(icon) = &attachment.service_icon {
                ui.add(egui::Image::new(icon.as_str()).fit_to_exact_size(Vec2::splat(16.0)).corner_radius(3));
            }
            ui.label(egui::RichText::new(source).font(theme::regular(13.0)).color(theme::TEXT_SECONDARY));
        });
    }
    let height = (content.min_rect().height() + 24.0).max(if picture.is_some() { THUMB } else { 0.0 });
    let card = Rect::from_min_size(top_left, vec2(width, height));
    if let Some(url) = &picture {
        let thumb = Rect::from_min_max(pos2(card.right() - THUMB, card.top()), card.max);
        paint_cover(ui, url, thumb, CornerRadius { nw: 0, sw: 0, ne: 8, se: 8 });
    }
    ui.painter().rect_stroke(
        card,
        CornerRadius::same(8),
        Stroke::new(1.0, theme::CODE_BORDER),
        StrokeKind::Inside,
    );
    ui.advance_cursor_after_rect(card);
}

/// A forwarded message (or a message link's preview) as Slack draws it:
/// a card with its author, where it was posted and its text; clicking it
/// opens the message where it is.
fn shared_card(ui: &mut Ui, ws: &Workspace, shared: &SharedMessage, body: &[crate::richtext::Block], actions: &mut Vec<Action>) {
    let user = ws.user(&shared.author);
    let name = user.map_or(shared.author_name.as_str(), |user| user.label());
    let avatar = user.and_then(|user| user.avatar.as_deref()).or(shared.author_icon.as_deref());
    let card = Card {
        author: &shared.author,
        name,
        avatar,
        ts: &shared.ts,
        place: place_label(ws, &shared.channel, shared.thread_ts.is_some()),
        blocks: body,
    };
    let response = message_card(ui, ws, &card, actions);
    if widgets::named(response, &format!("Message from {name}"))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenResult {
            channel: shared.channel.clone(),
            ts: shared.ts.clone(),
            thread_ts: shared.thread_ts.clone(),
        });
    }
}

/// A message shown inside another view: a forward, or the Forward
/// dialog's preview.
pub struct Card<'a> {
    pub author: &'a str,
    pub name: &'a str,
    pub avatar: Option<&'a str>,
    pub ts: &'a str,
    /// "Thread in # general", "Posted in # general", "Direct Message".
    pub place: String,
    pub blocks: &'a [crate::richtext::Block],
}

/// Where a message was posted, as Slack's shared-message cards say it.
pub fn place_label(ws: &Workspace, channel: &str, thread: bool) -> String {
    let lead = if thread { "Thread in" } else { "Posted in" };
    match ws.conversation(channel) {
        Some(conversation) if conversation.is_channel() => format!("{lead} # {}", conversation.name),
        Some(_) => "Direct Message".to_owned(),
        None if channel.starts_with('D') => "Direct Message".to_owned(),
        None => format!("{lead} a channel"),
    }
}

/// Draws `card` up to Slack's 600 points wide (a bordered box: the
/// author's picture, name and time over where it was posted, then the
/// text) and returns its response.
pub fn message_card(ui: &mut Ui, ws: &Workspace, card: &Card<'_>, actions: &mut Vec<Action>) -> egui::Response {
    const PAD: f32 = 12.0;
    let width = ui.available_width().min(600.0);
    let top_left = ui.cursor().min;
    let mut content = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(top_left + Vec2::splat(PAD), vec2(width - 2.0 * PAD, 10_000.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    content.spacing_mut().item_spacing = vec2(4.0, 0.0);
    let (header, _) = content.allocate_exact_size(vec2(width - 2.0 * PAD, AVATAR), Sense::hover());
    let avatar = Rect::from_min_size(header.min, Vec2::splat(AVATAR));
    widgets::paint_avatar(&content, avatar, card.avatar, card.author, card.name, 8.0);
    let painter = content.painter();
    let name = painter.layout_no_wrap(card.name.to_owned(), theme::black(15.0), theme::TEXT_STRONG);
    let name_rect = Rect::from_min_size(pos2(avatar.right() + GAP, header.top() - 1.0), name.size());
    painter.galley(name_rect.min, name, theme::TEXT_STRONG);
    painter.text(
        pos2(name_rect.right() + 8.0, name_rect.center().y + 1.0),
        Align2::LEFT_CENTER,
        widgets::time_label(crate::model::ts_seconds(card.ts)),
        theme::regular(12.0),
        theme::MUTED,
    );
    painter.text(
        pos2(name_rect.left(), header.bottom()),
        Align2::LEFT_BOTTOM,
        &card.place,
        theme::regular(13.0),
        theme::MUTED,
    );
    content.add_space(8.0);
    if let Some(target) = text::blocks(&mut content, ws, card.blocks, Base::BODY) {
        actions.push(target_action(target));
    }
    let rect = Rect::from_min_size(top_left, vec2(width, content.min_rect().bottom() + PAD - top_left.y));
    let response = ui.allocate_rect(rect, Sense::click());
    let border = if response.hovered() { theme::BORDER } else { theme::CODE_BORDER };
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, border), StrokeKind::Inside);
    response
}

fn attachment_ui(ui: &mut Ui, ws: &Workspace, attachment: &Attachment, base: Base, actions: &mut Vec<Action>) {
    if !attachment.pretext.is_empty()
        && let Some(target) = text::blocks(ui, ws, &attachment.pretext, Base::BODY)
    {
        actions.push(target_action(target));
    }
    if let Some(shared) = &attachment.shared {
        shared_card(ui, ws, shared, &attachment.body, actions);
        return;
    }
    if attachment.unfurl {
        unfurl_card(ui, ws, attachment, actions);
        return;
    }
    // An attachment that is only buttons stands alone, without the bar.
    let bare = attachment.color.is_none()
        && attachment.title.is_empty()
        && attachment.service_name.is_empty()
        && attachment.author.is_empty()
        && attachment.body.iter().all(|block| matches!(block, crate::richtext::Block::Actions(_)));
    let top = ui.cursor().top();
    let left = ui.cursor().left();
    ui.horizontal_top(|ui| {
        if !bare {
            ui.add_space(16.0);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let source = if attachment.service_name.is_empty() {
                &attachment.author
            } else {
                &attachment.service_name
            };
            if !source.is_empty() {
                ui.horizontal(|ui| {
                    if let Some(icon) = &attachment.service_icon {
                        ui.add(egui::Image::new(icon.as_str()).fit_to_exact_size(Vec2::splat(16.0)).corner_radius(3));
                    }
                    ui.label(egui::RichText::new(source).font(theme::black(15.0)).color(theme::TEXT_STRONG));
                });
            }
            if !attachment.title.is_empty() {
                let color = if attachment.title_link.is_some() {
                    theme::LINK
                } else {
                    theme::TEXT_STRONG
                };
                let title = ui.add(
                    egui::Label::new(egui::RichText::new(&attachment.title).font(theme::bold(15.0)).color(color))
                        .sense(Sense::click()),
                );
                if let Some(link) = &attachment.title_link
                    && title.on_hover_cursor(CursorIcon::PointingHand).clicked()
                {
                    actions.push(Action::OpenUrl(link.clone()));
                }
            }
            if let Some(target) = text::blocks(ui, ws, &attachment.body, base) {
                actions.push(target_action(target));
            }
            attachment_fields(ui, ws, &attachment.fields, actions);
            if let Some((url, width, height)) = &attachment.image {
                let scale = (360.0 / width).min(300.0 / height).min(1.0);
                ui.add_space(4.0);
                ui.add(
                    egui::Image::new(url.as_str())
                        .fit_to_exact_size(vec2(width * scale, height * scale))
                        .corner_radius(8),
                );
            }
            if !attachment.footer.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(icon) = &attachment.footer_icon {
                        ui.add(egui::Image::new(icon.as_str()).fit_to_exact_size(Vec2::splat(16.0)).corner_radius(3));
                    }
                    ui.label(
                        egui::RichText::new(&attachment.footer)
                            .font(theme::regular(12.0))
                            .color(theme::TEXT_SECONDARY),
                    );
                });
            }
        });
    });
    if bare {
        return;
    }
    let bottom = ui.min_rect().bottom();
    let color = attachment
        .color
        .as_deref()
        .and_then(|hex| Color32::from_hex(&format!("#{}", hex.trim_start_matches('#'))).ok())
        .unwrap_or(theme::QUOTE_BAR);
    ui.painter().rect_filled(
        Rect::from_min_max(pos2(left, top), pos2(left + 4.0, bottom)),
        CornerRadius::same(8),
        color,
    );
}

/// A legacy attachment's fields: bold titles over their values, short
/// ones two to a row in 300px columns.
fn attachment_fields(ui: &mut Ui, ws: &Workspace, fields: &[(String, Vec<crate::richtext::Block>, bool)], actions: &mut Vec<Action>) {
    let column = (ui.available_width() / 2.0).min(300.0);
    let mut index = 0;
    while index < fields.len() {
        let pair = fields[index].2 && fields.get(index + 1).is_some_and(|next| next.2);
        let count = if pair { 2 } else { 1 };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (title, value, _) in &fields[index..index + count] {
                let width = if pair { column } else { ui.available_width() };
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.set_width(width - 8.0);
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(title).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
                        if let Some(target) = text::blocks(ui, ws, value, Base::BODY) {
                            actions.push(target_action(target));
                        }
                    });
                });
            }
        });
        index += count;
    }
}

fn editor(ui: &mut Ui, view: &mut ViewState, channel: &str, ts: &str, actions: &mut Vec<Action>) {
    let Some(super::view::Editing { text, mentions, .. }) = view.editing.as_mut() else { return };
    let id = egui::Id::unique(("edit-message", channel, ts));
    let request = if ui.memory(|memory| memory.has_focus(id)) { format::shortcut(ui) } else { None };
    let mut save = false;
    let mut cancel = false;
    egui::Frame::new()
        .fill(theme::COMPOSER_BG)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut layouter = format::layouter;
            let output = egui::TextEdit::multiline(text)
                .id(id)
                .layouter(&mut layouter)
                .frame(egui::Frame::NONE)
                .font(theme::regular(15.0))
                .text_color(theme::TEXT)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
                .show(ui);
            super::textmenu::field(&output.response);
            if !output.response.has_focus() && !output.response.lost_focus() && !format::linking(ui.ctx(), id) {
                output.response.request_focus();
            }
            format::after(ui, id, text, request);
            if output.response.has_focus() {
                ui.input(|input| {
                    if input.key_pressed(egui::Key::Enter) && !input.modifiers.shift {
                        save = true;
                    }
                    if input.key_pressed(egui::Key::Escape) {
                        cancel = true;
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::primary_button(ui, "Save", theme::SEND, true).clicked() {
                        save = true;
                    }
                    if widgets::outline_button(ui, "Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        });
    if save {
        let text = text.trim().to_owned();
        if !text.is_empty() {
            actions.push(Action::Edit {
                channel: channel.to_owned(),
                ts: ts.to_owned(),
                text,
                mentions: std::mem::take(mentions),
            });
        }
        view.editing = None;
    } else if cancel {
        view.editing = None;
    }
}

/// Slack's hover toolbar: three quick reactions, then add reaction, reply
/// to thread, forward, save and More actions, 32-point buttons.
#[allow(clippy::too_many_arguments)]
fn toolbar_ui(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    row: &Row<'_>,
    rect: Rect,
    more_id: Id,
    own: bool,
    saved: bool,
    actions: &mut Vec<Action>,
) {
    let message = row.message;
    paint_toolbar(ui, rect);
    let mut bar = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(4.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    bar.spacing_mut().item_spacing.x = 0.0;
    for (name, label) in [("white_check_mark", "✅"), ("eyes", "👀"), ("raised_hands", "🙌")] {
        let (button, response) = bar.allocate_exact_size(Vec2::splat(32.0), Sense::click());
        if response.hovered() {
            bar.painter()
                .rect_filled(button, CornerRadius::same(8), Color32::from_white_alpha(18));
        }
        bar.painter().text(
            button.center(),
            Align2::CENTER_CENTER,
            label,
            theme::regular(17.0),
            theme::TEXT_STRONG,
        );
        let label = format!("React with :{name}:");
        if widgets::named(response, &label)
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(label)
            .clicked()
        {
            actions.push(Action::React {
                channel: row.channel.to_owned(),
                ts: message.ts.clone(),
                name: name.to_owned(),
            });
        }
    }
    let react = tool_button(&mut bar, Icon::AddReaction, "Add reaction…");
    if react.clicked() {
        actions.push(Action::Picker(
            PickerTarget::Reaction {
                channel: row.channel.to_owned(),
                ts: message.ts.clone(),
            },
            react.rect.left_bottom(),
        ));
    }
    if !row.in_thread && tool_button(&mut bar, Icon::Thread, "Reply to thread").clicked() {
        actions.push(Action::OpenThread {
            channel: row.channel.to_owned(),
            ts: message.ts.clone(),
        });
    }
    let mut act = None;
    if tool_button(&mut bar, Icon::Forward, "Forward message…").clicked() {
        act = Some(Act::Forward);
    }
    let (icon, label) = if saved {
        (Icon::BookmarkFilled, "Remove from saved")
    } else {
        (Icon::Bookmark, "Add to saved")
    };
    if tool_button(&mut bar, icon, label).clicked() {
        act = Some(Act::Save(!saved));
    }
    let more = tool_button(&mut bar, Icon::EllipsisVertical, "More actions");
    let frame = egui::Frame::menu(ui.style()).inner_margin(egui::Margin::same(12));
    Popup::menu(&more)
        .id(more_id)
        .align(RectAlign::LEFT_START)
        .gap(4.0)
        .width(300.0)
        .frame(frame)
        .show(|ui| {
            if let Some(chosen) = more_menu(ui, ws, row, own, saved) {
                act = Some(chosen);
                ui.close();
            }
        });
    if let Some(act) = act {
        run(ui, ws, view, row, act, actions);
    }
}

/// The hover toolbar's raised box, shadow and border.
pub(super) fn paint_toolbar(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    painter.add(
        egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(90),
        }
        .as_shape(rect, CornerRadius::same(8)),
    );
    painter.rect(
        rect,
        CornerRadius::same(8),
        theme::MAIN_BG,
        Stroke::new(1.0, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );
}

/// A toolbar button: `icon` on Slack's soft tile when hovered, `label`
/// as its tooltip and name.
pub(super) fn tool_button(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), Color32::from_white_alpha(18));
    }
    let tint = if hovered { theme::TEXT_STRONG } else { theme::TEXT };
    widgets::paint_icon(ui, icon, rect.center(), 18.0, tint);
    widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// The More actions menu as Slack lays it out for this message: editing,
/// then unread / saved / reminder / replies, then copying, then deleting;
/// each with its shortcut on the right.
fn more_menu(ui: &mut Ui, ws: &Workspace, row: &Row<'_>, own: bool, saved: bool) -> Option<Act> {
    let message = row.message;
    ui.spacing_mut().item_spacing.y = 0.0;
    let item = |ui: &mut Ui, icon: Icon, text: &str, hint: &str| {
        widgets::icon_menu_item(ui, Some(icon), text, hint, theme::TEXT).clicked()
    };
    let mut act = None;
    if own {
        if item(ui, Icon::Pencil, "Edit message", "E") {
            act = Some(Act::Edit);
        }
        menu_divider(ui);
    }
    if !message.is_reply() && item(ui, Icon::Unreads, "Mark unread", "U") {
        act = Some(Act::MarkUnread);
    }
    let (icon, label) = if saved {
        (Icon::BookmarkFilled, "Remove from saved")
    } else {
        (Icon::Bookmark, "Add to saved")
    };
    if item(ui, icon, label, "Ctrl+Shift+S") {
        act = Some(Act::Save(!saved));
    }
    let remind = widgets::icon_menu_item(ui, Some(Icon::Reminder), "Add a reminder", "›", theme::TEXT);
    egui::containers::menu::SubMenu::new().show(ui, &remind, |ui| {
        ui.set_width(220.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (label, due) in reminder_times(Local::now()) {
            if widgets::menu_item(ui, label, "", theme::TEXT).clicked() {
                act = Some(Act::Remind(due));
            }
        }
    });
    let thread = message
        .thread_ts
        .as_deref()
        .filter(|_| message.reply_count > 0 || message.is_reply());
    if let Some(thread_ts) = thread {
        let on = ws.thread_subscribed(row.channel, thread_ts);
        let (icon, label) = if on {
            (Icon::BellOff, "Turn off notifications for replies")
        } else {
            (Icon::Bell, "Turn on notifications for replies")
        };
        if item(ui, icon, label, "") {
            act = Some(Act::Replies(!on));
        }
    }
    menu_divider(ui);
    if item(ui, Icon::Link, "Copy link", "L") {
        act = Some(Act::CopyLink);
    }
    if item(ui, Icon::Format, "Copy message", "Ctrl+C") {
        act = Some(Act::CopyText);
    }
    menu_divider(ui);
    let pinned = message.pinned_by.is_some();
    let label = match (pinned, ws.conversation(row.channel).is_some_and(|c| c.is_channel())) {
        (false, true) => "Pin to channel",
        (true, true) => "Un-pin from channel",
        (false, false) => "Pin to this conversation",
        (true, false) => "Un-pin from this conversation",
    };
    if item(ui, Icon::Pin, label, "P") {
        act = Some(Act::Pin(!pinned));
    }
    let shortcuts: Vec<(usize, &Shortcut)> =
        ws.shortcuts.iter().enumerate().filter(|(_, shortcut)| shortcut.on_message).collect();
    if !shortcuts.is_empty() {
        menu_divider(ui);
        let mut shortcut = |ui: &mut Ui, (index, shortcut): (usize, &Shortcut)| {
            if widgets::menu_item(ui, &shortcut.name, &shortcut.app.name, theme::TEXT).clicked() {
                act = Some(Act::Shortcut(index));
            }
        };
        // The first few at hand, the rest a step away.
        const AT_HAND: usize = 4;
        for entry in shortcuts.iter().take(AT_HAND) {
            shortcut(ui, *entry);
        }
        if shortcuts.len() > AT_HAND {
            let more = widgets::menu_item(ui, "More message shortcuts", "›", theme::TEXT);
            egui::containers::menu::SubMenu::new().show(ui, &more, |ui| {
                ui.set_width(300.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    for entry in shortcuts.iter().skip(AT_HAND) {
                        shortcut(ui, *entry);
                    }
                });
            });
        }
    }
    if own {
        menu_divider(ui);
        if widgets::menu_item(ui, "Delete message…", "delete", theme::DANGER).clicked() {
            act = Some(Act::Delete);
        }
    }
    act
}

/// The hairline between a menu's sections, across the whole menu.
fn menu_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
    ui.painter().hline(
        rect.left() - 12.0..=rect.right() + 12.0,
        rect.center().y,
        Stroke::new(1.0, theme::DIVIDER),
    );
}

/// The message as a person would type it, for editing and copying.
pub fn editable_text(ws: &Workspace, message: &Message) -> String {
    use crate::richtext::Inline;
    let out = crate::richtext::composer_text(&message.blocks, &|inline| match inline {
        Inline::User { id } => format!("@{}", ws.user_label(id)),
        Inline::Channel { id, name } => format!("#{}", name.clone().unwrap_or_else(|| ws.channel_label(id))),
        Inline::UserGroup { id, name } => ws.group_label(id, name.as_deref()),
        _ => String::new(),
    });
    if out.is_empty() {
        message.text.clone()
    } else {
        out
    }
}

/// `(label, id)` of the people, user groups and channels a message names,
/// for [`editable_text`] to mention them again when it is sent. Namesakes
/// are left out: the text can't say which is which.
pub fn editable_mentions(ws: &Workspace, message: &Message) -> Vec<(String, String)> {
    use crate::richtext::{Block, Inline};
    let mut out: Vec<(String, String)> = Vec::new();
    let mut take = |inlines: &[Inline]| {
        out.extend(inlines.iter().filter_map(|inline| match inline {
            Inline::User { id } => Some((ws.user_label(id), id.clone())),
            Inline::Channel { id, name } => Some((name.clone().unwrap_or_else(|| ws.channel_label(id)), id.clone())),
            Inline::UserGroup { id, name } => {
                Some((ws.group_label(id, name.as_deref()).trim_start_matches('@').to_owned(), id.clone()))
            }
            _ => None,
        }));
    };
    for block in crate::richtext::text_blocks(&message.blocks) {
        match block {
            Block::Paragraph(inlines) | Block::Quote(inlines) | Block::Context(inlines) | Block::Header(inlines) => {
                take(inlines);
            }
            Block::List { items, .. } => items.iter().for_each(|item| take(item)),
            _ => {}
        }
    }
    let all = out.clone();
    out.retain(|(label, id)| !all.iter().any(|(other, other_id)| other == label && other_id != id));
    out
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone, Timelike};

    use super::{due_label, reminder_times};

    #[test]
    fn monday_reminders_skip_to_next_week_on_a_monday() {
        // Monday 21 December 2026, 10:00 local.
        let monday = Local.with_ymd_and_hms(2026, 12, 21, 10, 0, 0).unwrap();
        let times = reminder_times(monday);
        let next = Local.timestamp_opt(times[4].1, 0).unwrap();
        assert_eq!(next.date_naive(), monday.date_naive() + chrono::Days::new(7));
        assert_eq!((next.hour(), next.minute()), (9, 0));
        let tomorrow = Local.timestamp_opt(times[3].1, 0).unwrap();
        assert_eq!(tomorrow.date_naive(), monday.date_naive() + chrono::Days::new(1));
        // From a Saturday, the Monday after it.
        let saturday = Local.with_ymd_and_hms(2026, 12, 19, 22, 0, 0).unwrap();
        let next = Local.timestamp_opt(reminder_times(saturday)[4].1, 0).unwrap();
        assert_eq!(next.date_naive(), saturday.date_naive() + chrono::Days::new(2));
    }

    #[test]
    fn due_labels_round_up_minutes_and_hours() {
        assert_eq!(due_label(1_000, 1_000), "Overdue");
        assert_eq!(due_label(1_030, 1_000), "Due in 1 minute");
        assert_eq!(due_label(1_000 + 8 * 60 - 20, 1_000), "Due in 8 minutes");
        assert_eq!(due_label(1_000 + 3 * 3600 - 5, 1_000), "Due in 3 hours");
    }
}
