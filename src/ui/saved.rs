//! The Saved view, as Slack shows it: the messages you saved, newest first,
//! each with its author, conversation and date; one opens beside the list
//! (Slack's split view), and each can be cleared.

use egui::{Align, Align2, CornerRadius, CursorIcon, Id, Layout, Popup, Rect, RectAlign, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::message::{paint_toolbar, tool_button};
use super::text::{self, Base};
use super::view::ViewState;
use super::{Action, widgets};
use crate::model::{Message, SavedItem};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// How tall a message's preview may grow: two lines.
const PREVIEW_HEIGHT: f32 = 44.0;

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let title = widgets::page_title(ui, "Saved");
    // Each saved message with what Slack has of it; those still coming
    // wait out of the list.
    let items: Vec<(&SavedItem, Option<&Message>)> = ws
        .saved_items()
        .into_iter()
        .filter_map(|item| ws.saved_message(&item.channel, &item.ts).map(|message| (item, message)))
        .collect();
    if !items.is_empty() {
        clean_up(ui, title, view);
    }
    ui.add_space(29.0);
    if items.is_empty() {
        let rect = ui.available_rect_before_wrap();
        if ws.saved_loading {
            ui.put(
                Rect::from_center_size(pos2(rect.center().x, rect.top() + 80.0), Vec2::splat(24.0)),
                egui::Spinner::new().size(24.0).color(theme::MUTED),
            );
        } else {
            empty(ui, rect);
        }
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("saved")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (item, message) in items {
                row(ui, ws, item, message, actions);
            }
            ui.add_space(24.0);
        });
}

/// The broom button at the title's right and its Clean up menu.
fn clean_up(ui: &Ui, title: Rect, view: &mut ViewState) {
    let button = Rect::from_center_size(pos2(title.right() - 47.0, title.center().y), vec2(54.0, 28.0));
    let response = ui.interact(button, ui.scope_id().with("saved-clean-up"), Sense::click());
    let open = Popup::is_id_open(ui.ctx(), clean_up_menu_id());
    if response.hovered() || open {
        ui.painter().rect_filled(button, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    ui.painter().rect_stroke(
        button,
        CornerRadius::same(6),
        Stroke::new(1.0, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );
    widgets::paint_icon(ui, Icon::CleanUp, pos2(button.left() + 18.0, button.center().y), 15.0, theme::TEXT);
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(button.right() - 15.0, button.center().y), 13.0, theme::TEXT);
    let response = widgets::named(response, "Clean up")
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Clean up");
    Popup::menu(&response)
        .id(clean_up_menu_id())
        .align(RectAlign::BOTTOM_END)
        .gap(4.0)
        .width(260.0)
        .show(|ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(egui::RichText::new("Clean up").font(theme::regular(14.0)).color(theme::MUTED));
            });
            ui.add_space(4.0);
            if widgets::menu_item(ui, "Remove all saved items", "", theme::DANGER).clicked() {
                view.confirm_clear_saved = true;
                ui.close();
            }
        });
}

/// The Clean up menu (opened by the snapshot mode too).
pub fn clean_up_menu_id() -> Id {
    Id::unique("saved-clean-up-menu")
}

/// Nothing saved: Slack's bookmark, "Nothing saved yet" and how to save.
fn empty(ui: &Ui, rect: Rect) {
    let center = rect.center();
    widgets::paint_icon(ui, Icon::BookmarkFilled, pos2(center.x, center.y - 47.0), 104.0, theme::SAVED_EMPTY);
    ui.painter().text(
        pos2(center.x, center.y + 63.0),
        Align2::CENTER_CENTER,
        "Nothing saved yet",
        theme::black(18.0),
        theme::TEXT_STRONG,
    );
    ui.painter().text(
        pos2(center.x, center.y + 93.0),
        Align2::CENTER_CENTER,
        "Save a message to keep it here.",
        theme::regular(15.0),
        theme::TEXT,
    );
}

/// Where a message is: `#channel`, or the conversation's title.
fn place(ws: &Workspace, channel: &str) -> String {
    match ws.conversation(channel) {
        Some(c) if c.is_channel() => format!("#{}", c.name),
        Some(c) => ws.title(c),
        None => format!("#{}", ws.channel_label(channel)),
    }
}

/// An item's ⋮ menu (opened by the snapshot mode too).
pub fn more_menu_id(channel: &str, ts: &str) -> Id {
    Id::unique(("saved-more", channel, ts))
}

/// One saved message: avatar, two lines of it, and "Author in #channel |
/// date saved"; it opens beside the list when clicked, and its hover toolbar
/// clears it or offers Slack's other ways to open it. `message` is `None`
/// when Slack no longer has it.
fn row(ui: &mut Ui, ws: &Workspace, item: &SavedItem, message: Option<&Message>, actions: &mut Vec<Action>) {
    let top = ui.cursor().top();
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let background = ui.painter().add(egui::Shape::Noop);
    let avatar_rect = Rect::from_min_size(pos2(left + 24.0, top + 12.0), Vec2::splat(36.0));
    let body_rect = Rect::from_min_size(pos2(left + 68.0, top + 11.0), vec2((width - 92.0).max(80.0), 100_000.0));

    let mut body = ui.new_child(UiBuilder::new().max_rect(body_rect).layout(Layout::top_down(Align::Min)));
    let name = match message {
        Some(message) => {
            let (name, avatar, _) = ws.author(message);
            widgets::paint_avatar(ui, avatar_rect, avatar.as_deref(), message.author_key(), &name, 8.0);
            let preview_top = body.cursor().top();
            let clip = Rect::from_min_max(
                pos2(body_rect.left(), preview_top),
                pos2(body_rect.right(), preview_top + PREVIEW_HEIGHT),
            );
            let mut preview = body.new_child(UiBuilder::new().max_rect(clip));
            preview.set_clip_rect(clip.intersect(ui.clip_rect()));
            text::blocks(&mut preview, ws, &message.blocks, Base::BODY);
            let shown = preview.min_rect().bottom().min(clip.bottom());
            body.advance_cursor_after_rect(Rect::from_min_max(clip.min, pos2(clip.right(), shown)));
            let own = message.user.as_deref() == Some(ws.self_id.as_str());
            Some(if own { format!("{name} (you)") } else { name })
        }
        None => {
            body.label(
                egui::RichText::new("This message was deleted.")
                    .font(theme::regular(15.0))
                    .color(theme::MUTED),
            );
            None
        }
    };

    // Who, where and when.
    body.add_space(4.0);
    let (meta, _) = body.allocate_exact_size(vec2(body_rect.width(), 18.0), Sense::hover());
    let y = meta.center().y;
    let mut x = meta.left();
    let painter = ui.painter();
    if let Some(name) = name {
        x = painter
            .text(pos2(x, y), Align2::LEFT_CENTER, name, theme::bold(13.0), theme::MUTED)
            .right();
        x = painter
            .text(pos2(x, y), Align2::LEFT_CENTER, " in ", theme::regular(13.0), theme::MUTED)
            .right();
    }
    x = painter
        .text(pos2(x, y), Align2::LEFT_CENTER, place(ws, &item.channel), theme::regular(13.0), theme::MUTED)
        .right();
    painter.vline(x + 8.5, (y - 7.0)..=(y + 7.0), Stroke::new(1.0, theme::DIVIDER));
    painter.text(
        pos2(x + 17.0, y),
        Align2::LEFT_CENTER,
        // Slack gives the day even for today.
        widgets::local(item.created as f64).format("%b %-d").to_string(),
        theme::regular(13.0),
        theme::MUTED,
    );

    let bottom = meta.bottom().max(avatar_rect.bottom()) + 13.0;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom));
    ui.advance_cursor_after_rect(rect);
    let response = ui.interact(rect, Id::unique(("saved-item", &item.channel, &item.ts)), Sense::click());

    let toolbar_width = 2.0 * 32.0 + 8.0;
    let toolbar = Rect::from_min_size(
        pos2(rect.right() - 16.0 - toolbar_width, (rect.top() - 17.0).max(ui.clip_rect().top() + 2.0)),
        vec2(toolbar_width, 40.0),
    );
    let more_id = more_menu_id(&item.channel, &item.ts);
    let hovered = ui.rect_contains_pointer(rect)
        || ui.rect_contains_pointer(toolbar)
        || Popup::is_id_open(ui.ctx(), more_id);
    let open = ws.saved_open.as_ref().is_some_and(|(c, t)| *c == item.channel && *t == item.ts);
    let fill = if open {
        Some(theme::SAVED_ITEM_OPEN)
    } else if hovered {
        Some(theme::SAVED_ITEM_HOVER)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter()
            .set(background, egui::epaint::RectShape::filled(rect, CornerRadius::ZERO, fill));
    }
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme::DIVIDER));
    let channel = item.channel.clone();
    let ts = item.ts.clone();
    if widgets::named(response, "Saved message")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenSaved { channel: channel.clone(), ts: ts.clone() });
    }
    if !hovered {
        return;
    }

    paint_toolbar(ui, toolbar);
    let mut bar = ui.new_child(
        UiBuilder::new()
            .max_rect(toolbar.shrink(4.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    bar.spacing_mut().item_spacing.x = 0.0;
    if tool_button(&mut bar, Icon::Eraser, "Clear").clicked() {
        actions.push(Action::ClearSaved { channel: channel.clone(), ts: ts.clone() });
    }
    let more = tool_button(&mut bar, Icon::EllipsisVertical, "More actions");
    // The thread a window can show: the message's own, or the one it is in.
    let thread = message.and_then(|message| match &message.thread_ts {
        Some(thread_ts) if message.is_reply() => Some(thread_ts.clone()),
        _ if message.reply_count > 0 => Some(message.ts.clone()),
        _ => None,
    });
    Popup::menu(&more)
        .id(more_id)
        .align(RectAlign::BOTTOM_END)
        .gap(4.0)
        .width(260.0)
        .show(|ui| {
            if widgets::icon_menu_item(ui, Some(Icon::House), "Open in Home", "", theme::TEXT).clicked() {
                actions.push(Action::OpenSavedInHome { channel: channel.clone(), ts: ts.clone() });
                ui.close();
            }
            if widgets::icon_menu_item(ui, Some(Icon::SplitView), "Open in split view", "", theme::TEXT).clicked() {
                actions.push(Action::OpenSaved { channel: channel.clone(), ts: ts.clone() });
                ui.close();
            }
            if let Some(thread) = thread
                && widgets::icon_menu_item(ui, Some(Icon::ExternalLink), "Open in new window", "", theme::TEXT).clicked()
            {
                actions.push(Action::OpenThreadWindow { channel: channel.clone(), ts: thread });
                ui.close();
            }
            ui.separator();
            if widgets::icon_menu_item(ui, Some(Icon::Eraser), "Clear", "", theme::DANGER).clicked() {
                actions.push(Action::ClearSaved { channel: channel.clone(), ts: ts.clone() });
                ui.close();
            }
        });
}

/// Slack's "Remove all saved items?" confirmation.
pub fn confirm_clear_all(ctx: &egui::Context, view: &mut ViewState, actions: &mut Vec<Action>) {
    if !view.confirm_clear_saved {
        return;
    }
    let modal = egui::Modal::new(Id::unique("confirm-clear-saved"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(440.0);
            let mut result = None;
            if widgets::dialog_title(ui, "Remove all saved items?", |_| {}) {
                result = Some(false);
            }
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("This action can’t be undone. All of your saved items will be permanently removed.")
                    .font(theme::regular(15.0))
                    .color(theme::TEXT),
            );
            ui.add_space(24.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::primary_button(ui, "Remove all", theme::DANGER, true).clicked() {
                    result = Some(true);
                }
                if widgets::outline_button(ui, "Cancel").clicked() {
                    result = Some(false);
                }
            });
            result
        });
    match modal.inner {
        Some(true) => {
            actions.push(Action::ClearAllSaved);
            view.confirm_clear_saved = false;
        }
        Some(false) => view.confirm_clear_saved = false,
        None if modal.should_close() => view.confirm_clear_saved = false,
        None => {}
    }
}
