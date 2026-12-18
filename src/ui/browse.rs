//! Slack's channel dialogs: the channel browser (search the workspace's
//! channels, join or leave them, open one) and Create a channel.

use egui::{Align, Align2, CornerRadius, CursorIcon, Id, Layout, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};

use super::view::{Modal, NewChannel, ViewState};
use super::{Action, widgets};
use crate::model::ChannelInfo;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// Slack's longest channel name.
const MAX_NAME: usize = 80;

enum Outcome {
    Stay,
    Close,
    Switch(Modal),
}

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let outcome = match &mut view.modal {
        Some(Modal::BrowseChannels { query }) => browse(ctx, ws, query, actions),
        Some(Modal::CreateChannel(form)) => create(ctx, ws, form, actions),
        _ => return,
    };
    match outcome {
        Outcome::Stay => {}
        Outcome::Close => view.modal = None,
        Outcome::Switch(modal) => view.modal = Some(modal),
    }
}

fn browse(ctx: &egui::Context, ws: &Workspace, query: &mut String, actions: &mut Vec<Action>) -> Outcome {
    let modal = egui::Modal::new(Id::unique("browse-channels"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(640.0);
            let mut outcome = Outcome::Stay;
            let closed = widgets::dialog_title(ui, "Channels", |ui| {
                if widgets::outline_button(ui, "Create channel").clicked() {
                    outcome = Outcome::Switch(Modal::CreateChannel(NewChannel::default()));
                }
            });
            if closed {
                outcome = Outcome::Close;
            }
            ui.add_space(14.0);
            let field_id = Id::unique("browse-search");
            let field = widgets::search_field(ui, query, "Search for channels", field_id);
            if ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            if field.changed() {
                actions.push(Action::BrowseChannels(query.trim().to_owned()));
            }
            ui.add_space(10.0);

            let directory = &ws.directory;
            let more = directory.page < directory.pages;
            let count = directory.items.len();
            let summary = match count {
                _ if directory.loading && count == 0 => String::new(),
                1 if !more => "1 result".to_owned(),
                _ => format!("{count}{} results", if more { "+" } else { "" }),
            };
            ui.label(egui::RichText::new(summary).font(theme::regular(13.0)).color(theme::MUTED));
            ui.add_space(6.0);
            widgets::hline(ui, theme::DIVIDER);

            egui::ScrollArea::vertical()
                .id_salt("browse-list")
                .max_height(440.0)
                .min_scrolled_height(440.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for item in &directory.items {
                        if row(ui, item, actions) {
                            actions.push(Action::Open(item.id.clone()));
                            outcome = Outcome::Close;
                        }
                    }
                    if directory.loading {
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                        ui.put(
                            Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                            egui::Spinner::new().size(18.0).color(theme::MUTED),
                        );
                    } else if more {
                        // The end of the list came into view: the next page.
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                        if ui.is_rect_visible(rect) {
                            actions.push(Action::MoreChannels);
                        }
                    } else if count == 0 {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new(format!("No results for “{}”", query.trim()))
                                    .font(theme::bold(15.0))
                                    .color(theme::TEXT_STRONG),
                            );
                            ui.label(
                                egui::RichText::new("Try another name, or create a new channel.")
                                    .font(theme::regular(14.0))
                                    .color(theme::MUTED),
                            );
                        });
                    }
                });
            outcome
        });
    if modal.should_close() {
        return Outcome::Close;
    }
    modal.inner
}

/// One channel: its name, then whether we are in it, its members and its
/// purpose; Join or Leave on hover. True when the row was clicked.
fn row(ui: &mut Ui, item: &ChannelInfo, actions: &mut Vec<Action>) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    let icon = if item.private { Icon::Lock } else { Icon::Hash };
    let name_y = rect.top() + 22.0;
    widgets::paint_icon(ui, icon, pos2(rect.left() + 20.0, name_y), 15.0, theme::TEXT_STRONG);
    ui.painter().text(
        pos2(rect.left() + 34.0, name_y),
        Align2::LEFT_CENTER,
        &item.name,
        theme::black(15.0),
        theme::TEXT_STRONG,
    );

    let buttons_width = if hovered { 150.0 } else { 0.0 };
    let detail_clip = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.top()),
        pos2(rect.right() - 12.0 - buttons_width, rect.bottom()),
    );
    let detail_y = rect.top() + 44.0;
    let mut x = rect.left() + 14.0;
    let painter = ui.painter().with_clip_rect(detail_clip);
    if item.is_member {
        widgets::paint_icon(ui, Icon::Check, pos2(x + 7.0, detail_y), 13.0, theme::PRESENCE);
        let joined = painter.text(
            pos2(x + 17.0, detail_y),
            Align2::LEFT_CENTER,
            "Joined",
            theme::bold(13.0),
            theme::PRESENCE,
        );
        x = joined.right();
        x = dot(&painter, x, detail_y);
    }
    let members = if item.members == 1 {
        "1 member".to_owned()
    } else {
        format!("{} members", item.members)
    };
    x = painter
        .text(pos2(x, detail_y), Align2::LEFT_CENTER, members, theme::regular(13.0), theme::MUTED)
        .right();
    if !item.purpose.is_empty() {
        x = dot(&painter, x, detail_y);
        let purpose = crate::richtext::decode_entities(&item.purpose).replace('\n', " ");
        painter.text(pos2(x, detail_y), Align2::LEFT_CENTER, purpose, theme::regular(13.0), theme::MUTED);
    }

    if hovered {
        let area = Rect::from_min_max(pos2(rect.right() - 12.0 - buttons_width, rect.top()), rect.right_bottom() - vec2(12.0, 0.0));
        let mut buttons = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::right_to_left(Align::Center)));
        if item.is_member {
            if widgets::outline_button(&mut buttons, "Leave").clicked() {
                actions.push(Action::Membership {
                    channel: item.id.clone(),
                    join: false,
                });
            }
        } else if widgets::primary_button(&mut buttons, "Join", theme::SEND, true).clicked() {
            actions.push(Action::Membership {
                channel: item.id.clone(),
                join: true,
            });
        }
        if widgets::outline_button(&mut buttons, "View").clicked() {
            return true;
        }
    }
    widgets::named(response, &item.name)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// A middle dot between details; returns where the next one starts.
fn dot(painter: &egui::Painter, x: f32, y: f32) -> f32 {
    painter
        .text(pos2(x + 6.0, y), Align2::LEFT_CENTER, "·", theme::bold(13.0), theme::MUTED)
        .right()
        + 6.0
}

/// Slack's channel-name rules as typed: lowercase, spaces become hyphens,
/// at most 80 characters.
pub(super) fn normalize(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .take(MAX_NAME)
        .collect()
}

/// Whether Slack accepts the characters of `name` (letters, digits,
/// hyphens, underscores).
pub(super) fn valid(name: &str) -> bool {
    name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

fn create(ctx: &egui::Context, ws: &Workspace, form: &mut NewChannel, actions: &mut Vec<Action>) -> Outcome {
    let modal = egui::Modal::new(Id::unique("create-channel"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(520.0);
            let mut outcome = Outcome::Stay;
            if widgets::dialog_title(ui, "Create a channel", |_| {}) {
                outcome = Outcome::Close;
            }
            ui.add_space(18.0);

            widgets::field_label(ui, "Name");
            let name_id = Id::unique("create-channel-name");
            let field = ui.add(
                egui::TextEdit::singleline(&mut form.name)
                    .id(name_id)
                    .hint_text(egui::RichText::new("e.g. plan-budget").color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .char_limit(MAX_NAME)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin {
                        left: 30,
                        right: 40,
                        top: 9,
                        bottom: 9,
                    }),
            );
            if ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            if field.changed() {
                form.name = normalize(&form.name);
            }
            let icon = if form.private { Icon::Lock } else { Icon::Hash };
            widgets::paint_icon(ui, icon, pos2(field.rect.left() + 16.0, field.rect.center().y), 15.0, theme::MUTED);
            ui.painter().text(
                pos2(field.rect.right() - 12.0, field.rect.center().y),
                Align2::RIGHT_CENTER,
                (MAX_NAME - form.name.chars().count()).to_string(),
                theme::regular(14.0),
                theme::MUTED,
            );
            ui.add_space(6.0);
            let name = form.name.trim_matches('-');
            let error = if !valid(name) {
                Some("Channel names can't contain spaces, periods, or most punctuation. Try again?".to_owned())
            } else if ws.creating.name == name {
                ws.creating.error.clone()
            } else {
                None
            };
            match &error {
                Some(error) => ui.label(egui::RichText::new(error).font(theme::regular(13.0)).color(theme::DANGER)),
                None => ui.label(
                    egui::RichText::new(
                        "Channels are where conversations happen around a topic. Use a name that is easy to find and understand.",
                    )
                    .font(theme::regular(13.0))
                    .color(theme::MUTED),
                ),
            };
            ui.add_space(16.0);

            widgets::field_label(ui, "Description (optional)");
            ui.add(
                egui::TextEdit::multiline(&mut form.description)
                    .hint_text(egui::RichText::new("What is this channel about?").color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            ui.add_space(16.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 48.0);
                    ui.label(egui::RichText::new("Make private").font(theme::bold(15.0)).color(theme::TEXT_STRONG));
                    ui.label(
                        egui::RichText::new(
                            "When a channel is set to private, it can only be viewed or joined by invitation.",
                        )
                        .font(theme::regular(13.0))
                        .color(theme::MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::toggle(ui, &mut form.private, "Make private");
                });
            });
            ui.add_space(24.0);

            let ready = !name.is_empty() && error.is_none() && !ws.creating.busy;
            let submit = ready && field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if ws.creating.busy { "Creating…" } else { "Create" };
                if widgets::primary_button(ui, label, theme::SEND, ready).clicked() || submit {
                    actions.push(Action::CreateChannel(NewChannel {
                        name: name.to_owned(),
                        private: form.private,
                        description: form.description.clone(),
                    }));
                }
                if widgets::outline_button(ui, "Cancel").clicked() {
                    outcome = Outcome::Close;
                }
            });
            outcome
        });
    if modal.should_close() {
        return Outcome::Close;
    }
    modal.inner
}
