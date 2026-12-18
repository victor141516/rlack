//! The Activity page, over the sidebar and the main pane as Slack shows
//! it: the All / DMs / Mentions / Threads tabs, the Unreads filter, then
//! each mention, reaction, thread reply, DM or invitation with who did it,
//! where, and the message it is about.

use egui::{Align2, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::text::{self, Base};
use super::view::ViewState;
use super::{Action, widgets};
use crate::model::{ActivityItem, ActivityTab};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// How tall a message preview may grow: three lines.
const PREVIEW_HEIGHT: f32 = 66.0;

pub fn show(ui: &mut Ui, ws: &Workspace, _view: &mut ViewState, actions: &mut Vec<Action>) {
    let activity = &ws.activity;
    ui.spacing_mut().item_spacing.y = 0.0;
    widgets::page_title(ui, "Activity");
    if let Some(tab) = tabs(ui, activity.tab) {
        actions.push(Action::ActivityFilter { tab, unread_only: activity.unread_only });
    }
    widgets::hline(ui, theme::DIVIDER);

    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
    if unreads_chip(ui, pos2(bar.left() + 17.0, bar.top() + 18.0), activity.unread_only).clicked() {
        actions.push(Action::ActivityFilter {
            tab: activity.tab,
            unread_only: !activity.unread_only,
        });
    }

    if activity.items.is_empty() {
        let rect = ui.available_rect_before_wrap();
        if activity.loading {
            ui.put(
                Rect::from_center_size(pos2(rect.center().x, rect.top() + 80.0), Vec2::splat(24.0)),
                egui::Spinner::new().size(24.0).color(theme::MUTED),
            );
        } else {
            empty(ui, rect, activity.error.as_deref());
        }
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt(("activity", activity.tab as u8, activity.unread_only))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for item in &activity.items {
                if row(ui, ws, item) {
                    actions.push(Action::OpenActivity(item.key.clone()));
                }
            }
            ui.add_space(24.0);
        });
}

/// The tabs, each but All with its icon; the one clicked.
fn tabs(ui: &mut Ui, selected: ActivityTab) -> Option<ActivityTab> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
    let mut x = rect.left() + 17.0;
    let mut clicked = None;
    for tab in ActivityTab::ALL {
        let (icon, label) = match tab {
            ActivityTab::All => (None, "All"),
            ActivityTab::Dms => (Some(Icon::Messages), "DMs"),
            ActivityTab::Mentions => (Some(Icon::At), "Mentions"),
            ActivityTab::Threads => (Some(Icon::Thread), "Threads"),
        };
        let on = tab == selected;
        let galley = ui.painter().layout_no_wrap(label.to_owned(), theme::bold(14.0), theme::TEXT_STRONG);
        let icon_width = if icon.is_some() { 19.0 } else { 0.0 };
        let tab_rect = Rect::from_min_max(
            pos2(x, rect.top()),
            pos2(x + 16.0 + icon_width + galley.size().x, rect.bottom()),
        );
        let response = ui.interact(tab_rect, Id::unique(("activity-tab", label)), Sense::click());
        let color = if on || response.hovered() { theme::TEXT_STRONG } else { theme::TEXT };
        let y = rect.top() + 20.0;
        if let Some(icon) = icon {
            widgets::paint_icon(ui, icon, pos2(x + 15.0, y), 14.0, color);
        }
        ui.painter()
            .galley(pos2(x + 8.0 + icon_width, y - galley.size().y / 2.0), galley, color);
        if on {
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(tab_rect.left(), rect.bottom() - 2.0), tab_rect.right_bottom()),
                CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 },
                theme::TEXT_STRONG,
            );
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, label));
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            clicked = Some(tab);
        }
        x = tab_rect.right();
    }
    clicked
}

/// The Unreads filter: outlined, filled in Slack's blue while on.
fn unreads_chip(ui: &mut Ui, at: egui::Pos2, on: bool) -> egui::Response {
    let text = if on { theme::MAIN_BG } else { theme::TEXT_STRONG };
    let galley = ui.painter().layout_no_wrap("Unreads".to_owned(), theme::bold(14.0), text);
    let rect = Rect::from_min_size(at, vec2(galley.size().x + 40.0, 30.0));
    let response = ui.interact(rect, Id::unique("activity-unreads"), Sense::click());
    let (fill, stroke) = if on {
        (theme::LINK, Stroke::NONE)
    } else if response.hovered() {
        (theme::MESSAGE_HOVER, Stroke::new(1.0, theme::BUTTON_BORDER))
    } else {
        (theme::MAIN_BG, Stroke::new(1.0, theme::BUTTON_BORDER))
    };
    ui.painter().rect(rect, CornerRadius::same(8), fill, stroke, StrokeKind::Inside);
    widgets::paint_icon(ui, Icon::Unreads, pos2(rect.left() + 17.0, rect.center().y), 13.0, text);
    ui.painter()
        .galley(pos2(rect.left() + 29.0, rect.center().y - galley.size().y / 2.0), galley, text);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, on, "Unreads"));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Nothing to show: Slack's "All caught up", or why the feed failed.
fn empty(ui: &Ui, rect: Rect, error: Option<&str>) {
    let center = rect.center();
    ui.painter()
        .text(center - vec2(0.0, 35.0), Align2::CENTER_CENTER, "✅", theme::regular(30.0), theme::TEXT_STRONG);
    let (title, body) = match error {
        Some(error) => ("Couldn't load activity", error.to_owned()),
        None => (
            "All caught up",
            "Looks like things are quiet for now. When there’s new activity, it’ll be here.".to_owned(),
        ),
    };
    ui.painter()
        .text(center, Align2::CENTER_CENTER, title, theme::bold(15.0), theme::TEXT_STRONG);
    // Each line centred under the title, as Slack's text-align: center.
    let mut job = egui::text::LayoutJob::simple(body, theme::regular(15.0), theme::TEXT, 372.0);
    job.halign = egui::Align::Center;
    job.sections[0].format.line_height = Some(23.0);
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos2(center.x, center.y + 15.0), galley, theme::TEXT);
}

/// One entry; true when clicked.
fn row(ui: &mut Ui, ws: &Workspace, item: &ActivityItem) -> bool {
    let top = ui.cursor().top();
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = Rect::from_min_size(pos2(left + 20.0, top + 12.0), vec2(width - 40.0, 100_000.0));

    let conversation = ws.conversation(&item.channel);
    let place = match conversation {
        Some(c) if c.is_channel() => format!("#{}", c.name),
        Some(c) if c.is_dm() && item.kind == "dm" => "Direct message".to_owned(),
        Some(c) => ws.title(c),
        None if item.channel.starts_with('D') => "Direct message".to_owned(),
        None => format!("#{}", ws.channel_label(&item.channel)),
    };
    let (icon, context) = match item.kind.as_str() {
        "at_user" => (Icon::At, format!("Mention in {place}")),
        "at_user_group" => (Icon::At, format!("Group mention in {place}")),
        "at_channel" => (Icon::At, format!("@channel in {place}")),
        "at_everyone" => (Icon::At, format!("@everyone in {place}")),
        "keyword" => (Icon::Bell, format!("Keyword in {place}")),
        "message_reaction" => (Icon::Smile, format!("Reaction in {place}")),
        "thread_v2" => (Icon::Thread, format!("Thread in {place}")),
        "internal_channel_invite" => (Icon::UserPlus, format!("Invitation to {place}")),
        _ => (Icon::Messages, place.clone()),
    };

    // Where and when.
    let line_y = inner.top() + 9.0;
    widgets::paint_icon(ui, icon, pos2(inner.left() + 7.0, line_y), 13.0, theme::MUTED);
    ui.painter().text(
        pos2(inner.left() + 20.0, line_y),
        Align2::LEFT_CENTER,
        &context,
        theme::regular(13.0),
        theme::MUTED,
    );
    let time = ui.painter().text(
        pos2(inner.right(), line_y),
        Align2::RIGHT_CENTER,
        short_time(item.time()),
        theme::regular(12.0),
        theme::MUTED,
    );
    if item.unread {
        ui.painter()
            .circle_filled(pos2(time.left() - 10.0, line_y), 4.0, theme::LINK);
    }

    // Who did what, and the message.
    let message = item.message.as_ref();
    let (name, avatar, key) = match (item.actor.as_deref(), message) {
        (Some(actor), _) => {
            let user = ws.user(actor);
            (
                user.map(|u| u.label().to_owned()).unwrap_or_else(|| actor.to_owned()),
                user.and_then(|u| u.avatar.clone()),
                actor,
            )
        }
        (None, Some(message)) => {
            let (name, avatar, _) = ws.author(message);
            (name, avatar, message.author_key())
        }
        (None, None) => (String::from("Slack"), None, ""),
    };
    let doing = match item.kind.as_str() {
        "at_user" => "mentioned you".to_owned(),
        "at_user_group" => "mentioned your group".to_owned(),
        "at_channel" => "mentioned @channel".to_owned(),
        "at_everyone" => "mentioned @everyone".to_owned(),
        "keyword" => "used one of your keywords".to_owned(),
        "message_reaction" => {
            let name = item.reaction.as_deref().unwrap_or_default();
            let emoji = ws.emoji_text(name).unwrap_or_else(|| format!(":{name}:"));
            format!("reacted {emoji} to your message")
        }
        "thread_v2" => "replied to a thread".to_owned(),
        "internal_channel_invite" => format!("invited you to {place}"),
        _ => String::new(),
    };

    let row_top = inner.top() + 26.0;
    let avatar_rect = Rect::from_min_size(pos2(inner.left(), row_top + 2.0), Vec2::splat(36.0));
    widgets::paint_avatar(ui, avatar_rect, avatar.as_deref(), key, &name, 8.0);
    let body_rect = Rect::from_min_size(
        pos2(inner.left() + 46.0, row_top),
        vec2(inner.width() - 46.0, 100_000.0),
    );
    let mut body = ui.new_child(UiBuilder::new().max_rect(body_rect));
    body.spacing_mut().item_spacing = vec2(4.0, 0.0);
    body.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(&name).font(theme::black(15.0)).color(theme::TEXT_STRONG));
        if !doing.is_empty() {
            ui.label(egui::RichText::new(&doing).font(theme::regular(15.0)).color(theme::TEXT));
        }
    });
    let mut bottom = body.min_rect().bottom();
    if let Some(message) = message.filter(|m| !m.blocks.is_empty()) {
        body.add_space(2.0);
        let preview_top = body.cursor().top();
        let clip = Rect::from_min_max(
            pos2(body_rect.left(), preview_top),
            pos2(body_rect.right(), preview_top + PREVIEW_HEIGHT),
        );
        let mut preview = body.new_child(UiBuilder::new().max_rect(clip));
        preview.set_clip_rect(clip.intersect(ui.clip_rect()));
        text::blocks(&mut preview, ws, &message.blocks, Base::BODY);
        bottom = preview.min_rect().bottom().min(clip.bottom());
    }
    let bottom = bottom.max(avatar_rect.bottom()) + 12.0;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom));
    ui.advance_cursor_after_rect(rect);

    let response = ui.interact(rect, Id::unique(("activity-item", &item.key)), Sense::click());
    let fill = if response.hovered() { theme::MESSAGE_HOVER } else { theme::MAIN_BG };
    ui.painter()
        .set(background, egui::epaint::RectShape::filled(rect, CornerRadius::ZERO, fill));
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme::DIVIDER));
    let label = if doing.is_empty() { format!("{name}: {context}") } else { format!("{name} {doing}: {context}") };
    widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// `10:24 AM` today, `Dec 15` before.
fn short_time(ts: f64) -> String {
    if widgets::same_day(ts, chrono::Local::now().timestamp() as f64) {
        widgets::time_label(ts)
    } else {
        widgets::local(ts).format("%b %-d").to_string()
    }
}
