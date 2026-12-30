//! A thread: in the pane on the right, or in a window of its own. The
//! parent, its replies, and a composer that can also send the reply to the
//! channel.

use egui::{Align2, Frame, Id, Popup, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::composer::{self, Spec};
use super::message::{self, Row};
use super::view::ViewState;
use super::{Action, channel::continues, posting, widgets};
use crate::posting::Access;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// The thread's ⋮ menu, as Slack's: open it in a window of its own (from
/// the pane), copy its link, and turn its reply notifications off or on.
fn options(ui: &Ui, ws: &Workspace, channel: &str, ts: &str, window: bool, center: egui::Pos2, actions: &mut Vec<Action>) {
    let button = Rect::from_center_size(center, Vec2::splat(28.0));
    let response = ui.interact(button, ui.scope_id().with("thread-options"), Sense::click());
    widgets::paint_icon_button(ui, button, &response, Icon::EllipsisVertical, 18.0, theme::MUTED);
    let response = widgets::named(response, "More options")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("More options");
    let subscribed = ws
        .threads
        .get(&(channel.to_owned(), ts.to_owned()))
        .and_then(|thread| thread.messages.first())
        .and_then(|parent| parent.subscribed);
    Popup::menu(&response).id(options_menu_id(channel, ts)).width(280.0).show(|ui| {
        if !window && widgets::icon_menu_item(ui, Some(Icon::ExternalLink), "Open in new window", "", theme::TEXT).clicked() {
            actions.push(Action::OpenThreadWindow {
                channel: channel.to_owned(),
                ts: ts.to_owned(),
            });
            ui.close();
        }
        if widgets::icon_menu_item(ui, Some(Icon::Link), "Copy link", "", theme::TEXT).clicked() {
            ui.ctx().copy_text(format!(
                "https://{}.slack.com/archives/{channel}/p{}",
                ws.team.domain,
                ts.replace('.', "")
            ));
            ui.close();
        }
        if let Some(on) = subscribed {
            let (icon, label) = if on {
                (Icon::BellOff, "Turn off notifications for replies")
            } else {
                (Icon::Bell, "Get notified about new replies")
            };
            if widgets::icon_menu_item(ui, Some(icon), label, "", theme::TEXT).clicked() {
                actions.push(Action::SubscribeThread {
                    channel: channel.to_owned(),
                    thread_ts: ts.to_owned(),
                    on: !on,
                });
                ui.close();
            }
        }
    });
}

/// The thread's ⋮ menu (opened by the snapshot mode too).
pub fn options_menu_id(channel: &str, ts: &str) -> Id {
    Id::unique(("thread-options", channel, ts))
}

/// The native window of a thread opened in a window of its own.
pub fn window_id(ws: &Workspace, channel: &str, ts: &str) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("thread-window", &ws.creds.team_id, channel, ts))
}

/// Draws the thread at `channel`/`ts`; `window` when it fills a window of
/// its own (no close button, nothing to open it in).
pub fn show(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    channel: &str,
    ts: &str,
    window: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let y = rect.center().y + 2.0;
    let title = ui.painter().text(
        pos2(rect.left() + 16.0, y),
        Align2::LEFT_CENTER,
        "Thread",
        theme::black(18.0),
        theme::TEXT_STRONG,
    );
    let conversation = ws.conversation(channel);
    let place = match conversation {
        Some(c) if c.is_channel() => format!("# {}", c.name),
        Some(c) => ws.title(c),
        None => String::new(),
    };
    ui.painter().text(
        pos2(title.right() + 10.0, y + 1.0),
        Align2::LEFT_CENTER,
        place.as_str(),
        theme::regular(13.0),
        theme::MUTED,
    );
    let mut right = rect.right() - 24.0;
    if !window {
        let close = Rect::from_center_size(pos2(right, y), Vec2::splat(28.0));
        let response = ui.interact(close, ui.scope_id().with("close-thread"), Sense::click());
        widgets::paint_icon_button(ui, close, &response, Icon::Close, 18.0, theme::MUTED);
        if widgets::named(response, "Close thread")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(Action::CloseThread);
        }
        right -= 32.0;
    }
    options(ui, ws, channel, ts, window, pos2(right, y), actions);
    widgets::hline(ui, theme::DIVIDER);

    let key = format!("{channel}/{ts}");
    let access = ws.access(channel);
    let broadcast_to = conversation.filter(|_| access == Access::Anywhere).map(|c| {
        if c.is_channel() {
            format!("#{}", c.name)
        } else {
            ws.title(c)
        }
    });
    egui::Panel::bottom(Id::unique(("thread-composer", channel, ts)))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| {
            if access == Access::Nowhere {
                posting::bar(ui, ws, channel, true, 16, actions);
                return;
            }
            composer::show(
                ui,
                ws,
                view,
                Spec {
                    key: key.clone(),
                    channel: channel.to_owned(),
                    thread_ts: Some(ts.to_owned()),
                    placeholder: "Reply…".to_owned(),
                    broadcast_to,
                    margin: 16.0,
                },
                actions,
            );
        });

    egui::CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
        let Some(thread) = ws.threads.get(&(channel.to_owned(), ts.to_owned())) else { return };
        egui::ScrollArea::vertical()
            .id_salt(("thread", channel, ts))
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(8.0);
                let mut messages = thread.messages.iter();
                if let Some(parent) = messages.next() {
                    message::show(
                        ui,
                        ws,
                        view,
                        Row {
                            pane: "thread",
                            channel,
                            message: parent,
                            compact: false,
                            in_thread: true,
                            highlighted: false,
                        },
                        actions,
                    );
                    let replies = thread.messages.len().saturating_sub(1).max(parent.reply_count as usize);
                    if replies > 0 {
                        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                        let label = if replies == 1 {
                            "1 reply".to_owned()
                        } else {
                            format!("{replies} replies")
                        };
                        let text = ui.painter().text(
                            pos2(row.left() + 16.0, row.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            theme::regular(13.0),
                            theme::MUTED,
                        );
                        ui.painter().hline(
                            (text.right() + 10.0)..=(row.right() - 16.0),
                            row.center().y,
                            Stroke::new(1.0, theme::DIVIDER),
                        );
                    }
                }
                let mut previous = None;
                for reply in messages {
                    let compact = continues(previous, reply);
                    previous = Some(reply);
                    message::show(
                        ui,
                        ws,
                        view,
                        Row {
                            pane: "thread",
                            channel,
                            message: reply,
                            compact,
                            in_thread: true,
                            highlighted: false,
                        },
                        actions,
                    );
                }
                if thread.loading && thread.messages.len() <= 1 {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                    ui.put(
                        Rect::from_center_size(row.center(), Vec2::splat(18.0)),
                        egui::Spinner::new().size(18.0).color(theme::MUTED),
                    );
                }
                ui.add_space(12.0);
            });
    });
}
