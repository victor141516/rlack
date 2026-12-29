//! What can be done with a file: the menu of a video's "More actions", and
//! the dialogs it opens.

use egui::{Align, CornerRadius, CursorIcon, Id, Layout, Popup, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::attachments::{self, FileAction};
use super::view::{FileDialog, FileDialogKind, ViewState};
use super::{Action, message, player, widgets};
use crate::media::{Player, Stage};
use crate::model::{FileInfo, FileShare};
use crate::theme;
use crate::workspace::Workspace;

const WIDTH: f32 = 472.0;

/// Something chosen in the menu that a dialog follows.
fn dialog(actions: &mut Vec<Action>, file: &FileInfo, kind: FileDialogKind) {
    let dialog = FileDialog { file: file.clone(), kind };
    actions.push(Action::Files(FileAction::Dialog(Box::new(dialog))));
}

fn share(actions: &mut Vec<Action>, file: &FileInfo) {
    actions.push(Action::Files(FileAction::Share(Box::new(file.clone()))));
}

fn download(actions: &mut Vec<Action>, file: &FileInfo) {
    actions.push(Action::Files(FileAction::Download(Box::new(file.clone()))));
}

/// The menu `button` opens, as Slack's. `from` is the conversation and
/// thread of the message the file is in.
pub fn show(button: &Response, id: Id, ws: &Workspace, file: &FileInfo, from: Option<(&str, &str)>, actions: &mut Vec<Action>) {
    let frame = egui::Frame::menu(&button.ctx.global_style()).inner_margin(egui::Margin::same(12));
    Popup::menu(button).id(id).gap(4.0).width(260.0).frame(frame).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let item = |ui: &mut Ui, text: &str| widgets::menu_item(ui, text, "", theme::TEXT).clicked();
        let own = file.user == ws.self_id;
        if file.download.is_some() && item(ui, "Download") {
            download(actions, file);
        }
        if item(ui, "Share file…") {
            share(actions, file);
        }
        if let Some(link) = &file.permalink
            && item(ui, "Copy link")
        {
            ui.ctx().copy_text(link.clone());
        }
        widgets::menu_divider(ui);
        let open = widgets::menu_item(ui, "Open in", "›", theme::TEXT);
        egui::containers::menu::SubMenu::new().show(ui, &open, |ui| {
            ui.set_width(220.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some((channel, thread)) = from {
                let (channel, ts) = (channel.to_owned(), thread.to_owned());
                if item(ui, "Open in thread") {
                    actions.push(Action::Files(FileAction::CloseViewer));
                    actions.push(Action::OpenThread { channel, ts });
                } else if item(ui, "Open in new window") {
                    actions.push(Action::Files(FileAction::CloseViewer));
                    actions.push(Action::OpenThreadWindow { channel, ts });
                }
            }
            if let Some(link) = file.permalink.as_ref().or(file.url_private.as_ref())
                && item(ui, "Open in the browser")
            {
                actions.push(Action::OpenUrl(link.clone()));
            }
        });
        if own && file.is_video() && file.playback.is_some() && item(ui, "Edit thumbnail…") {
            dialog(actions, file, FileDialogKind::Thumbnail);
        }
        if item(ui, "View details") {
            dialog(actions, file, FileDialogKind::Details);
        }
        widgets::menu_divider(ui);
        if let Some((channel, _)) = from {
            let add = widgets::menu_item(ui, "Add to folder", "›", theme::TEXT);
            egui::containers::menu::SubMenu::new().show(ui, &add, |ui| {
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let folders = ws.bookmarks(channel).iter().filter(|bookmark| bookmark.folder);
                let places = folders.map(|folder| (folder.title.as_str(), Some(&folder.id)));
                for (title, folder) in std::iter::once(("Bookmarks", None)).chain(places) {
                    if item(ui, title) {
                        actions.push(Action::Files(FileAction::Bookmark {
                            channel: channel.to_owned(),
                            file: Box::new(file.clone()),
                            folder: folder.cloned(),
                        }));
                    }
                }
            });
        }
        let starred = match &ws.files.starred {
            Some(starred) => starred.iter().any(|other| other.id == file.id),
            None => file.starred,
        };
        if item(ui, if starred { "Remove from Starred" } else { "Add to Starred" }) {
            actions.push(Action::Files(FileAction::Star { id: file.id.clone(), on: !starred }));
        }
        if own {
            widgets::menu_divider(ui);
            if widgets::menu_item(ui, "Delete file", "", theme::DANGER).clicked() {
                dialog(actions, file, FileDialogKind::Delete);
            }
        }
    });
}

/// The dialog open about a file.
pub fn dialogs(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(FileDialog { file, kind }) = &view.file_dialog else { return };
    let modal = egui::Modal::new(Id::unique("file-dialog")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(WIDTH);
        match kind {
            FileDialogKind::Details => details(ui, ws, file, actions),
            FileDialogKind::Thumbnail => thumbnail(ui, ws, file, actions),
            FileDialogKind::Delete => delete(ui, ws, file, actions),
        }
    });
    if modal.inner || modal.should_close() {
        if *kind == FileDialogKind::Thumbnail {
            actions.push(Action::Files(FileAction::Leave));
        }
        view.file_dialog = None;
    }
}

/// A file's picture or kind, its name, and whose it is since when.
pub fn card(ui: &mut Ui, ws: &Workspace, file: &FileInfo) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
    let kind = attachments::kind(&file.filetype, &file.mimetype);
    let detail = format!("{}   {}", ws.user_label(&file.user), widgets::when_label(file.created));
    attachments::paint_card(ui, rect, file.label(), &detail, &kind, false);
}

fn label(ui: &mut Ui, text: impl Into<String>, color: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(theme::regular(15.0)).color(color)).wrap());
}

/// Whose the file is, what it is, and where it was shared. True to close.
fn details(ui: &mut Ui, ws: &Workspace, file: &FileInfo, actions: &mut Vec<Action>) -> bool {
    let mut close = widgets::dialog_title(ui, "File", |_| {});
    ui.add_space(12.0);
    ui.add(egui::Label::new(egui::RichText::new(file.label()).font(theme::black(18.0)).color(theme::TEXT_STRONG)).wrap());
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        label(ui, "Owned by", theme::MUTED);
        let owner = egui::RichText::new(ws.user_label(&file.user)).font(theme::regular(15.0)).color(theme::LINK);
        let owner = ui.add(egui::Label::new(owner).selectable(false).sense(Sense::click()));
        if owner.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::Files(FileAction::CloseViewer));
            actions.push(Action::ShowProfile(file.user.clone()));
            close = true;
        }
    });
    label(ui, format!("Created {}", widgets::when_label(file.created)), theme::MUTED);
    let kind = attachments::kind(&file.filetype, &file.mimetype).label;
    let mut about = vec![if file.pretty_type.is_empty() { kind.to_owned() } else { file.pretty_type.clone() }];
    about.push(attachments::pretty_size(file.size));
    if file.duration > 0.0 {
        about.push(player::clock(file.duration));
    }
    label(ui, about.join(" · "), theme::MUTED);
    if let Some((url, width, height)) = &file.thumb {
        ui.add_space(12.0);
        let size = vec2(width.max(1.0), height.max(1.0));
        let size = size * (WIDTH / size.x).min(260.0 / size.y).min(1.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        egui::Image::new(url.as_str()).corner_radius(8).show_loading_spinner(false).paint_at(ui, rect);
    }
    if !file.shares.is_empty() {
        ui.add_space(16.0);
        widgets::field_label(ui, &format!("Conversations {}", file.shares.len()));
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for share in &file.shares {
                if shared_row(ui, ws, share).clicked() {
                    actions.push(Action::Files(FileAction::CloseViewer));
                    actions.push(Action::OpenResult {
                        channel: share.channel.clone(),
                        ts: share.ts.clone(),
                        thread_ts: share.thread_ts.clone(),
                    });
                    close = true;
                }
            }
        });
    }
    ui.add_space(20.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if widgets::primary_button(ui, "Share File…", theme::SEND, true).clicked() {
            share(actions, file);
            close = true;
        }
        if file.download.is_some() && widgets::outline_button(ui, "Download").clicked() {
            download(actions, file);
        }
    });
    close
}

/// A message the file was shared in: where, by whom and when.
fn shared_row(ui: &mut Ui, ws: &Workspace, share: &FileShare) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let edge = Stroke::new(1.0, if response.hovered() { theme::BORDER } else { theme::BORDER_SOFT });
    let row = rect.with_max_y(rect.bottom() - 6.0);
    ui.painter().rect(row, CornerRadius::same(8), theme::COMPOSER_BG, edge, StrokeKind::Inside);
    let when = share.ts.parse().map(widgets::when_label).unwrap_or_default();
    let when = ui.painter().layout_no_wrap(when, theme::regular(13.0), theme::MUTED);
    let left = row.left() + 12.0;
    let right = row.right() - 12.0 - when.size().x;
    ui.painter().galley(pos2(right, row.center().y - when.size().y / 2.0), when, theme::MUTED);
    let place = message::place_label(ws, &share.channel, share.thread_ts.is_some());
    let who = ws.user_label(&share.user);
    let width = right - 12.0 - left;
    let who = attachments::one_line(ui, &who, theme::bold(14.0), theme::TEXT_STRONG, width);
    let place_line = attachments::one_line(ui, &place, theme::regular(12.0), theme::MUTED, width);
    ui.painter().galley(pos2(left, row.top() + 4.0), place_line, theme::MUTED);
    ui.painter().galley(pos2(left, row.top() + 20.0), who, theme::TEXT_STRONG);
    widgets::named(response, &place).on_hover_cursor(CursorIcon::PointingHand)
}

/// Where the video of the thumbnail dialog plays, or rather waits.
pub fn thumbnail_spot() -> Id {
    Id::unique("video-thumbnail")
}

/// The video at the moment its thumbnail is taken from. True to close.
fn thumbnail(ui: &mut Ui, ws: &Workspace, file: &FileInfo, actions: &mut Vec<Action>) -> bool {
    let mut close = widgets::dialog_title(ui, "Select thumbnail", |_| {});
    ui.add_space(12.0);
    let spot = Some(thumbnail_spot());
    let player = player::playing_at(ws, spot);
    let picture = player.and_then(Player::picture);
    let still = file.thumb.as_ref().map_or(vec2(16.0, 9.0), |(_, width, height)| vec2(*width, *height));
    let size = picture.as_ref().map_or(still, egui::TextureHandle::resolution_vec2).max(vec2(1.0, 1.0));
    let size = size * (WIDTH / size.x).min(300.0 / size.y);
    let (room, _) = ui.allocate_exact_size(vec2(WIDTH, size.y), Sense::hover());
    let frame = Rect::from_center_size(room.center(), size);
    match &picture {
        Some(picture) => egui::Image::new((picture.id(), size)).corner_radius(8).paint_at(ui, frame),
        None => {
            ui.painter().rect_filled(frame, CornerRadius::same(8), theme::MAIN_BG);
            let waiting = Rect::from_center_size(frame.center(), vec2(28.0, 28.0));
            match player.map(Player::stage) {
                Some(Stage::Failed(error)) => label(ui, format!("Can't show it: {error}"), theme::DANGER),
                _ => egui::Spinner::new().color(theme::MUTED).paint_at(ui, waiting),
            }
        }
    }
    ui.add_space(12.0);
    let (at, length) = player.map_or((0.0, 0.0), Player::progress);
    let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 24.0), Sense::hover());
    if let Some(part) = player::track(ui, thumbnail_spot().with("track"), line, at, length) {
        // The very end has no picture.
        let at = (part * length).min(length - 0.1);
        actions.push(Action::Files(FileAction::Seek { spot, at }));
    }
    ui.horizontal(|ui| {
        label(ui, player::clock(at), theme::MUTED);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::primary_button(ui, "Select", theme::SEND, picture.is_some()).clicked() {
                actions.push(Action::Files(FileAction::SetThumbnail { id: file.id.clone(), at }));
                close = true;
            }
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
    });
    close
}

/// Asks before deleting the file. True to close.
fn delete(ui: &mut Ui, ws: &Workspace, file: &FileInfo, actions: &mut Vec<Action>) -> bool {
    let mut close = widgets::dialog_title(ui, "Delete file", |_| {});
    ui.add_space(12.0);
    label(ui, "Are you sure you want to delete this file permanently?", theme::TEXT);
    ui.add_space(12.0);
    card(ui, ws, file);
    ui.add_space(20.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if widgets::primary_button(ui, "Yes, Delete This File", theme::DANGER, true).clicked() {
            actions.push(Action::Files(FileAction::Delete(file.id.clone())));
            close = true;
        }
        close |= widgets::outline_button(ui, "Cancel").clicked();
    });
    close
}
