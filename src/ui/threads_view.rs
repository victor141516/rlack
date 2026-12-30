//! The Threads view: each thread the user follows under its conversation
//! and who takes part, then a card with its parent, latest replies and a
//! reply box, as Slack lists them.

use egui::{Align2, CornerRadius, CursorIcon, Frame, Margin, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::composer::{self, Spec};
use super::message::{self, Row};
use super::view::ViewState;
use super::{Action, widgets};
use crate::model::Message;
use crate::posting::Access;
use crate::theme;
use crate::workspace::{Followed, Workspace};

/// How many of a thread's newest replies its card shows.
const LATEST: usize = 3;

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    widgets::page_title(ui, "Threads");
    widgets::hline(ui, theme::DIVIDER);
    let followed = &ws.followed;
    if followed.items.is_empty() {
        let rect = ui.available_rect_before_wrap();
        if followed.loading || !followed.loaded {
            ui.put(
                Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
                egui::Spinner::new().size(24.0).color(theme::MUTED),
            );
        } else {
            empty(ui, rect);
        }
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("threads-view")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for item in &followed.items {
                let Some(thread) = ws.threads.get(&(item.channel.clone(), item.ts.clone())) else { continue };
                let Some(root) = thread.messages.first() else { continue };
                ui.add_space(16.0);
                heading(ui, ws, item, root, actions);
                ui.add_space(8.0);
                card(ui, ws, view, item, &thread.messages, actions);
                ui.add_space(10.0);
            }
            ui.add_space(24.0);
        });
}

fn empty(ui: &mut Ui, rect: Rect) {
    let center = rect.center() - vec2(0.0, 40.0);
    ui.painter()
        .text(center - vec2(0.0, 44.0), Align2::CENTER_CENTER, "🧵", theme::regular(40.0), theme::TEXT_STRONG);
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        "No threads to show",
        theme::black(18.0),
        theme::TEXT_STRONG,
    );
    ui.painter().text(
        center + vec2(0.0, 28.0),
        Align2::CENTER_CENTER,
        "Threads you start, reply to or follow show up here.",
        theme::regular(15.0),
        theme::TEXT,
    );
}

/// The conversation's name (opens it), who takes part, and how many
/// replies are new.
fn heading(ui: &mut Ui, ws: &Workspace, item: &Followed, root: &Message, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let left = rect.left() + 28.0;
    let place = match ws.conversation(&item.channel) {
        Some(c) if c.is_channel() => format!("# {}", c.name),
        Some(c) => ws.title(c),
        None => format!("# {}", ws.channel_label(&item.channel)),
    };
    let galley = ui.painter().layout_no_wrap(place.clone(), theme::black(15.0), theme::TEXT_STRONG);
    let name = Rect::from_min_size(pos2(left, rect.top()), galley.size());
    let response = ui.interact(name, ui.scope_id().with(("thread-place", &item.channel, &item.ts)), Sense::click());
    let color = if response.hovered() { theme::LINK } else { theme::TEXT_STRONG };
    ui.painter().galley(name.min, galley, color);
    if widgets::named(response, &place)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::Open(item.channel.clone()));
    }
    if item.unread > 0 {
        let label = if item.unread == 1 { "1 new reply".to_owned() } else { format!("{} new replies", item.unread) };
        let text = ui.painter().layout_no_wrap(label, theme::bold(12.0), theme::TEXT_STRONG);
        let pill = Rect::from_min_size(
            pos2(name.right() + 10.0, name.center().y - 9.0),
            vec2(text.size().x + 12.0, 18.0),
        );
        ui.painter().rect_filled(pill, CornerRadius::same(9), theme::DANGER);
        ui.painter()
            .galley(pill.center() - text.size() / 2.0, text, theme::TEXT_STRONG);
    }
    ui.painter().text(
        pos2(left, name.bottom() + 2.0),
        Align2::LEFT_TOP,
        participants(ws, root),
        theme::regular(13.0),
        theme::MUTED,
    );
}

/// "Just you", or the others by name (and "you" last when you took part).
fn participants(ws: &Workspace, root: &Message) -> String {
    let mut people: Vec<&str> = Vec::new();
    for user in root.user.iter().chain(&root.reply_users) {
        if !people.contains(&user.as_str()) {
            people.push(user);
        }
    }
    let me = people.contains(&ws.self_id.as_str());
    let mut names: Vec<String> = people
        .iter()
        .filter(|user| **user != ws.self_id)
        .map(|user| ws.user_label(user))
        .collect();
    if names.is_empty() {
        return "Just you".to_owned();
    }
    if me {
        names.push("you".to_owned());
    }
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The parent, its newest replies and the reply box, in a bordered card.
fn card(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, item: &Followed, messages: &[Message], actions: &mut Vec<Action>) {
    let channel = item.channel.as_str();
    let key = format!("{channel}/{}", item.ts);
    Frame::NONE
        .outer_margin(Margin::symmetric(16, 0))
        .inner_margin(Margin { left: 0, right: 0, top: 8, bottom: 2 })
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let (root, replies) = messages.split_first().expect("a followed thread has its parent");
            let row = |message| Row {
                pane: "threads",
                channel,
                message,
                compact: false,
                in_thread: true,
                highlighted: false,
            };
            message::show(ui, ws, view, row(root), actions);
            let shown = &replies[replies.len().saturating_sub(LATEST)..];
            let hidden = (root.reply_count as usize).max(replies.len()).saturating_sub(shown.len());
            if hidden > 0 {
                more_replies(ui, hidden, channel, &item.ts, actions);
            }
            for reply in shown {
                message::show(ui, ws, view, row(reply), actions);
            }
            // The open thread pane has this reply box already.
            let access = ws.access(channel);
            if access != Access::Nowhere && ws.thread.as_ref().is_none_or(|(c, ts)| c != channel || *ts != item.ts) {
                ui.add_space(8.0);
                let broadcast_to = ws.conversation(channel).filter(|_| access == Access::Anywhere).map(|c| {
                    if c.is_channel() {
                        format!("#{}", c.name)
                    } else {
                        ws.title(c)
                    }
                });
                composer::show(
                    ui,
                    ws,
                    view,
                    Spec {
                        key,
                        channel: channel.to_owned(),
                        thread_ts: Some(item.ts.clone()),
                        placeholder: "Reply to thread…".to_owned(),
                        broadcast_to,
                        margin: 20.0,
                    },
                    actions,
                );
            }
        });
}

/// "Show N more replies": opens the whole thread.
fn more_replies(ui: &mut Ui, hidden: usize, channel: &str, ts: &str, actions: &mut Vec<Action>) {
    let label = if hidden == 1 { "Show 1 more reply".to_owned() } else { format!("Show {hidden} more replies") };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let galley = ui.painter().layout_no_wrap(label.clone(), theme::bold(13.0), theme::LINK);
    let link = Rect::from_min_size(pos2(rect.left() + 64.0, rect.center().y - galley.size().y / 2.0), galley.size());
    let response = ui.interact(link, ui.scope_id().with(("more-replies", channel, ts)), Sense::click());
    ui.painter().galley(link.min, galley, theme::LINK);
    if response.hovered() {
        ui.painter()
            .hline(link.x_range(), link.bottom(), Stroke::new(1.0, theme::LINK));
    }
    if widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenThread {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
        });
    }
}
