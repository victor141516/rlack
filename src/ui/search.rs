//! Message search results in the main pane, as Slack lists them: the
//! query and how many messages matched, then each message with where it
//! was said, its author, time and the matched words highlighted.

use egui::{Align2, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::text::{self, Base};
use super::view::ViewState;
use super::{Action, widgets};
use crate::model::SearchHit;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

pub fn show(ui: &mut Ui, ws: &Workspace, _view: &mut ViewState, actions: &mut Vec<Action>) {
    let results = &ws.results;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let y = rect.center().y + 2.0;
    widgets::paint_icon(ui, Icon::Search, pos2(rect.left() + 26.0, y), 17.0, theme::TEXT_STRONG);
    ui.painter().text(
        pos2(rect.left() + 44.0, y),
        Align2::LEFT_CENTER,
        &results.query,
        theme::black(18.0),
        theme::TEXT_STRONG,
    );

    let (tabs, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let label = ui
        .painter()
        .layout_no_wrap("Messages".into(), theme::bold(14.0), theme::TEXT_STRONG);
    let start = tabs.left() + 20.0;
    let label_width = label.size().x;
    ui.painter()
        .galley(pos2(start, tabs.center().y - label.size().y / 2.0), label, theme::TEXT_STRONG);
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(start - 4.0, tabs.bottom() - 2.0),
            pos2(start + label_width + 4.0, tabs.bottom()),
        ),
        CornerRadius::same(1),
        theme::TEXT_STRONG,
    );
    widgets::hline(ui, theme::DIVIDER);

    if results.loading && results.hits.is_empty() {
        let rect = ui.available_rect_before_wrap();
        ui.put(
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 80.0), Vec2::splat(24.0)),
            egui::Spinner::new().size(24.0).color(theme::MUTED),
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt(("search-results", &results.query))
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let summary = match (&results.error, results.total) {
                        (Some(error), _) => format!("Couldn't search: {error}"),
                        (None, 0) => format!("No results for “{}”", results.query),
                        (None, 1) => "1 result".to_owned(),
                        (None, total) => format!("{total} results"),
                    };
                    ui.label(egui::RichText::new(summary).font(theme::bold(14.0)).color(theme::MUTED));
                    for (index, hit) in results.hits.iter().enumerate() {
                        if result(ui, ws, hit, index) {
                            actions.push(Action::OpenResult {
                                channel: hit.channel.clone(),
                                ts: hit.message.ts.clone(),
                                thread_ts: hit.message.thread_ts.clone(),
                            });
                        }
                    }
                    if results.page < results.pages {
                        ui.add_space(4.0);
                        ui.vertical_centered(|ui| {
                            if results.loading {
                                ui.add(egui::Spinner::new().size(18.0).color(theme::MUTED));
                            } else if widgets::outline_button(ui, "Show more results").clicked() {
                                actions.push(Action::MoreResults);
                            }
                        });
                    }
                });
        });
}

/// One result card; true when clicked.
fn result(ui: &mut Ui, ws: &Workspace, hit: &SearchHit, index: usize) -> bool {
    let message = &hit.message;
    let top = ui.cursor().top();
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = Rect::from_min_size(pos2(left + 16.0, top + 12.0), vec2(width - 32.0, 100_000.0));
    let mut content = ui.new_child(UiBuilder::new().max_rect(inner));
    content.spacing_mut().item_spacing = vec2(6.0, 4.0);

    // Where it was said, and whether in a thread.
    let known = ws.conversation(&hit.channel);
    let (icon, place) = match known {
        Some(conversation) if conversation.is_channel() => (
            Some(if hit.private { Icon::Lock } else { Icon::Hash }),
            conversation.name.clone(),
        ),
        Some(conversation) => (None, ws.title(conversation)),
        None if hit.channel.starts_with('D') => (None, ws.user_label(&hit.channel_name)),
        None => (Some(if hit.private { Icon::Lock } else { Icon::Hash }), hit.channel_name.clone()),
    };
    content.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let Some(icon) = icon {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
            widgets::paint_icon(ui, icon, rect.center(), 13.0, theme::MUTED);
        }
        ui.label(egui::RichText::new(place).font(theme::bold(13.0)).color(theme::MUTED));
        if message.is_reply() {
            ui.label(egui::RichText::new("· Thread").font(theme::regular(13.0)).color(theme::MUTED));
        }
    });
    content.add_space(4.0);

    let (name, avatar, _) = ws.author(message);
    let row_top = content.cursor().top();
    let avatar_rect = Rect::from_min_size(pos2(inner.left(), row_top + 2.0), Vec2::splat(36.0));
    widgets::paint_avatar(&content, avatar_rect, avatar.as_deref(), message.author_key(), &name, 8.0);
    let body_rect = Rect::from_min_size(pos2(inner.left() + 46.0, row_top), vec2(inner.width() - 46.0, 100_000.0));
    let mut body = content.new_child(UiBuilder::new().max_rect(body_rect));
    body.spacing_mut().item_spacing = vec2(8.0, 0.0);
    body.horizontal(|ui| {
        ui.label(egui::RichText::new(&name).font(theme::black(15.0)).color(theme::TEXT_STRONG));
        ui.label(
            egui::RichText::new(widgets::when_label(message.time()))
                .font(theme::regular(12.0))
                .color(theme::MUTED),
        );
    });
    body.add_space(2.0);
    text::blocks(&mut body, ws, &message.blocks, Base::BODY);
    if !message.files.is_empty() {
        let names: Vec<&str> = message.files.iter().map(|file| file.name.as_str()).collect();
        body.label(egui::RichText::new(names.join(", ")).font(theme::regular(13.0)).color(theme::MUTED));
    }
    let bottom = body.min_rect().bottom().max(avatar_rect.bottom()) + 12.0;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, bottom));
    ui.advance_cursor_after_rect(rect);

    let response = ui.interact(rect, Id::unique(("search-hit", index, &message.ts)), Sense::click());
    let fill = if response.hovered() { theme::MESSAGE_HOVER } else { theme::MAIN_BG };
    ui.painter().set(
        background,
        egui::epaint::RectShape::new(
            rect,
            CornerRadius::same(8),
            fill,
            Stroke::new(1.0, theme::BORDER_SOFT),
            StrokeKind::Inside,
        ),
    );
    widgets::named(response, &format!("Message from {name} in {}", hit.channel_name))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}
