//! The Files view, as Slack's rail opens it: in the sidebar the kinds of
//! files (All files, Canvases, Lists), the files opened lately and the
//! starred ones; in the main pane a search field, the owner chips and the
//! files themselves.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Key, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::attachments::{self, FileAction};
use super::view::ViewState;
use super::{Action, widgets};
use crate::backend::{FileCategory, FileOwner, FileQuery};
use crate::model::FileInfo;
use crate::theme::{self, Icon};
use crate::workspace::{Pane, Workspace};

/// The widest the main pane's column gets, as Slack's.
const COLUMN: f32 = 970.0;
const ROW: f32 = 60.0;

pub fn sidebar(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Files",
        theme::black(18.0),
        theme::chrome().sidebar_text_strong,
    );
    egui::ScrollArea::vertical()
        .id_salt("files-sidebar-scroll")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (icon, label, category) in [
                (Icon::Files, "All files", FileCategory::All),
                (Icon::Canvas, "Canvases", FileCategory::Canvases),
                (Icon::SlackList, "Lists", FileCategory::Lists),
            ] {
                let selected = ws.pane == Pane::Files && ws.files.query.category == category;
                if row(ui, icon, label, selected).clicked() {
                    view.file_search.clear();
                    actions.push(Action::ListFiles(FileQuery {
                        category,
                        owner: ws.files.query.owner,
                        text: String::new(),
                    }));
                }
            }
            divider(ui);
            group(
                ui,
                Icon::Clock,
                "Recently viewed",
                &view.recent_files,
                "Files you open will show up here.",
                actions,
            );
            // Only when Slack told us which files are starred.
            if let Some(starred) = &ws.files.starred {
                ui.add_space(24.0);
                group(
                    ui,
                    Icon::Star,
                    "Starred",
                    starred,
                    "Click the star on any file to add it here for later.",
                    actions,
                );
            }
            ui.add_space(12.0);
        });
}

/// A sidebar row: an icon and a label, highlighted when `selected`.
fn row(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let row = rect.shrink2(vec2(8.0, 0.0));
    if selected {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::chrome().selected);
    } else if response.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    let color = if selected { theme::chrome().selected_text } else { theme::chrome().sidebar_text };
    widgets::paint_icon(ui, icon, pos2(row.left() + 16.0, row.center().y), 16.0, color);
    let label_galley =
        attachments::one_line(ui, label, theme::regular(15.0), color, (row.width() - 40.0).max(10.0));
    ui.painter()
        .galley(pos2(row.left() + 32.0, row.center().y - label_galley.size().y / 2.0), label_galley, color);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand)
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    ui.painter().hline(
        (rect.left() + 16.0)..=(rect.right() - 12.0),
        rect.center().y,
        Stroke::new(1.0, theme::chrome().divider),
    );
}

/// A titled list of files in the sidebar, or what goes there when empty.
fn group(ui: &mut Ui, icon: Icon, title: &str, files: &[FileInfo], empty: &str, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let heading = rect.shrink2(vec2(8.0, 0.0));
    widgets::paint_icon(ui, icon, pos2(heading.left() + 16.0, heading.center().y), 16.0, theme::chrome().sidebar_text);
    ui.painter().text(
        pos2(heading.left() + 32.0, heading.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::regular(15.0),
        theme::chrome().sidebar_text,
    );
    if files.is_empty() {
        let galley = ui.painter().layout(
            empty.to_owned(),
            theme::regular(15.0),
            theme::chrome().sidebar_text,
            (ui.available_width() - 48.0).max(40.0),
        );
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + 6.0), Sense::hover());
        ui.painter()
            .galley(pos2(rect.left() + 32.0, rect.top() + 2.0), galley, theme::chrome().sidebar_text);
        return;
    }
    for file in files {
        let kind = attachments::kind(&file.filetype, &file.mimetype);
        if row(ui, kind.icon, name(file), false).clicked() {
            actions.push(Action::Files(FileAction::View(Box::new(file.clone()))));
        }
    }
}

fn name(file: &FileInfo) -> &str {
    if file.title.is_empty() { &file.name } else { &file.title }
}

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let list = &ws.files;
    let title = match list.query.category {
        FileCategory::All => "All files",
        FileCategory::Canvases => "Canvases",
        FileCategory::Lists => "Lists",
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 24.0, rect.center().y + 2.0),
        Align2::LEFT_CENTER,
        title,
        theme::black(18.0),
        theme::TEXT_STRONG,
    );

    egui::ScrollArea::vertical()
        .id_salt("files-list")
        .auto_shrink(false)
        .show(ui, |ui| {
            let full = ui.max_rect();
            let width = (full.width() - 48.0).clamp(200.0, COLUMN);
            let column = Rect::from_min_size(
                pos2(full.center().x - width / 2.0, ui.cursor().top() + 16.0),
                vec2(width, 100_000.0),
            );
            ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                let search =
                    widgets::search_field(ui, &mut view.file_search, "Search files", egui::Id::unique("file-search"));
                let text = view.file_search.trim();
                let submitted = search.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                // Clearing the field goes back to the whole list.
                let cleared = search.changed() && text.is_empty() && !list.query.text.is_empty();
                if (submitted && text != list.query.text) || cleared {
                    actions.push(Action::ListFiles(FileQuery {
                        text: text.to_owned(),
                        ..list.query.clone()
                    }));
                }

                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    for (label, owner) in [
                        ("All", FileOwner::Anyone),
                        ("Created by you", FileOwner::Me),
                        ("Shared with you", FileOwner::Others),
                    ] {
                        if chip(ui, label, list.query.owner == owner).clicked() && list.query.owner != owner {
                            actions.push(Action::ListFiles(FileQuery {
                                owner,
                                ..list.query.clone()
                            }));
                        }
                    }
                });
                ui.add_space(16.0);
                files(ui, ws, actions);
                ui.add_space(24.0);
            });
        });
}

/// One of the owner filters: filled in Slack's blue when chosen.
fn chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let text = if selected { theme::MAIN_BG } else { theme::TEXT_STRONG };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), theme::bold(14.0), text);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 28.0), Sense::click());
    let (fill, stroke) = if selected {
        (theme::LINK, Stroke::NONE)
    } else if response.hovered() {
        (theme::MESSAGE_HOVER, Stroke::new(1.0, theme::BORDER))
    } else {
        (theme::COMPOSER_BG, Stroke::new(1.0, theme::BORDER))
    };
    ui.painter()
        .rect(rect, CornerRadius::same(6), fill, stroke, StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, text);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand)
}

/// The listed files, or why there are none.
fn files(ui: &mut Ui, ws: &Workspace, actions: &mut Vec<Action>) {
    let list = &ws.files;
    if list.loading && list.files.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.add(egui::Spinner::new().size(24.0).color(theme::MUTED));
        });
        return;
    }
    if list.files.is_empty() {
        let message = match (&list.error, list.query.text.is_empty(), list.query.category) {
            (Some(error), _, _) => format!("Couldn't load files: {error}"),
            (None, false, _) => format!("No files match “{}”", list.query.text),
            (None, true, FileCategory::All) => "No files yet".to_owned(),
            (None, true, FileCategory::Canvases) => "No canvases yet".to_owned(),
            (None, true, FileCategory::Lists) => "No lists yet".to_owned(),
        };
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(message).font(theme::regular(15.0)).color(theme::MUTED));
        });
        return;
    }
    for file in &list.files {
        if file_row(ui, ws, file) {
            actions.push(Action::Files(FileAction::View(Box::new(file.clone()))));
        }
    }
    if list.page < list.pages {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            if list.loading {
                ui.add(egui::Spinner::new().size(18.0).color(theme::MUTED));
            } else if widgets::outline_button(ui, "Show more files").clicked() {
                actions.push(Action::MoreFiles);
            }
        });
    }
}

/// One file: its picture or kind, its name, who shared it where and when,
/// and its type and size. True when clicked.
fn file_row(ui: &mut Ui, ws: &Workspace, file: &FileInfo) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), theme::MESSAGE_HOVER);
    }
    let tile = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 20.0), Vec2::splat(40.0));
    match &file.thumb {
        Some((url, width, height)) if file.is_image() => {
            // Fill the square without stretching: crop the longer side.
            let (width, height) = (width.max(1.0), height.max(1.0));
            let side = width.min(height);
            let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(side / width, side / height));
            egui::Image::new(url.as_str())
                .show_loading_spinner(false)
                .uv(uv)
                .corner_radius(6)
                .paint_at(ui, tile);
            ui.painter().rect_stroke(
                tile,
                CornerRadius::same(6),
                Stroke::new(1.0, Color32::from_white_alpha(18)),
                StrokeKind::Inside,
            );
        }
        _ => {
            let kind = attachments::kind(&file.filetype, &file.mimetype);
            ui.painter().rect_filled(tile, CornerRadius::same(6), kind.color);
            widgets::paint_icon(ui, kind.icon, tile.center(), 22.0, Color32::WHITE);
        }
    }

    let kind_label = attachments::kind(&file.filetype, &file.mimetype).label;
    let pretty = if file.pretty_type.is_empty() { kind_label } else { file.pretty_type.as_str() };
    let about = if file.size > 0 {
        format!("{pretty} · {}", attachments::pretty_size(file.size))
    } else {
        pretty.to_owned()
    };
    let about = ui.painter().layout_no_wrap(about, theme::regular(13.0), theme::MUTED);
    let about_width = about.size().x;
    ui.painter().galley(
        pos2(rect.right() - 14.0 - about_width, rect.center().y - about.size().y / 2.0),
        about,
        theme::MUTED,
    );

    let text_left = tile.right() + 12.0;
    let text_width = (rect.right() - 32.0 - about_width - text_left).max(20.0);
    let title = attachments::one_line(ui, name(file), theme::bold(15.0), theme::TEXT_STRONG, text_width);
    let detail = attachments::one_line(ui, &shared(ws, file), theme::regular(13.0), theme::MUTED, text_width);
    let top = rect.center().y - (title.size().y + 2.0 + detail.size().y) / 2.0;
    let below = top + title.size().y + 2.0;
    ui.painter().galley(pos2(text_left, top), title, theme::TEXT_STRONG);
    ui.painter().galley(pos2(text_left, below), detail, theme::MUTED);

    widgets::named(response, name(file))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// `Shared by Ana in #general · Today at 3:12 PM`.
fn shared(ws: &Workspace, file: &FileInfo) -> String {
    let who = if file.user == ws.self_id { "you".to_owned() } else { ws.user_label(&file.user) };
    let mut text = format!("Shared by {who}");
    if let Some(conversation) = file.shared_in.iter().find_map(|id| ws.conversation(id)) {
        if conversation.is_channel() {
            text.push_str(&format!(" in #{}", conversation.name));
        } else {
            text.push_str(&format!(" in {}", ws.title(conversation)));
        }
    }
    if file.created > 0.0 {
        text.push_str(&format!(" · {}", widgets::when_label(file.created)));
    }
    text
}
