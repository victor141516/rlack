//! Files around the composer and the picture viewer: the strip of staged
//! files above the message box, dropping and pasting files into it, the
//! file cards Slack draws, and the full-window viewer pictures open in.

use std::path::PathBuf;
use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, ViewportId, pos2, vec2,
};

use super::player::{CONTROLS, Place, Preview};
use super::view::{FileDialog, FileDialogKind, ForwardForm, Forwarding, ViewState, Viewer};
use super::{Action, filemenu, player, textmenu, widgets};
use crate::backend::{Command, StagedFile};
use crate::media::{Player, Stage};
use crate::model::FileInfo;
use crate::theme::{self, Icon};
use crate::workspace::{Sending, Workspace};

pub enum FileAction {
    /// The composer's "+": the system file dialog.
    Pick { key: String },
    Drop { key: String, paths: Vec<PathBuf> },
    Paste { key: String, image: Arc<egui::ColorImage> },
    Remove { key: String, id: String },
    /// Opens a file: pictures, sound and video in the viewer, the rest in
    /// Slack in the browser.
    View(Box<FileInfo>),
    /// Opens in the viewer the video among the messages at `spot`, where it
    /// had got to. `from` is the conversation and thread it is in.
    Enlarge { file: Box<FileInfo>, spot: Id, from: (String, String) },
    CloseViewer,
    /// Plays a file, or pauses it.
    Play { file: Box<FileInfo>, spot: Option<Id> },
    /// The pointer is on a video: it plays without sound.
    Preview { file: Box<FileInfo>, spot: Id, window: ViewportId },
    /// The pointer left it.
    Leave,
    /// Plays a video among the messages with its sound.
    Choose { file: Box<FileInfo>, spot: Id },
    /// Goes to a second of the file playing at `spot`.
    Seek { spot: Option<Id>, at: f64 },
    /// Plays it this many times as fast.
    Speed { spot: Option<Id>, speed: f64 },
    Mute(bool),
    Dialog(Box<FileDialog>),
    Share(Box<FileInfo>),
    Download(Box<FileInfo>),
    Star { id: String, on: bool },
    Bookmark { channel: String, file: Box<FileInfo>, folder: Option<String> },
    /// The picture at this second becomes the video's thumbnail.
    SetThumbnail { id: String, at: f64 },
    Delete(String),
}

/// How many files the Files view's Recently viewed remembers.
const RECENT_FILES: usize = 10;

pub fn apply(ws: &mut Workspace, action: FileAction, ctx: &egui::Context) {
    match action {
        FileAction::Pick { key } => ws.backend.send(Command::PickFiles { key }),
        FileAction::Drop { key, paths } => ws.backend.send(Command::StagePaths { key, paths }),
        FileAction::Paste { key, image } => ws.backend.send(Command::StageImage { key, image }),
        FileAction::Remove { key, id } => ws.unstage(&key, &id, ctx),
        FileAction::View(file) => view(ws, *file, None, ctx),
        FileAction::Enlarge { file, spot, from } => {
            choose(ws, &file, spot, ctx);
            view(ws, *file, Some(from), ctx);
        }
        FileAction::CloseViewer => {
            // One among the messages stays there, paused where it was.
            match &ws.player {
                Some(player) if ws.view.viewer.is_some() && player.spot.is_some() => player.pause(),
                Some(_) if ws.view.viewer.is_some() => ws.player = None,
                _ => {}
            }
            ws.view.viewer = None;
        }
        FileAction::Play { file, spot } => match player::playing_at(ws, spot) {
            Some(player) if player.file == file.id && !matches!(player.stage(), Stage::Failed(_)) => player.toggle(),
            _ => play(ws, &file, spot, ctx),
        },
        FileAction::Preview { file, spot, window } => match &mut ws.preview {
            Some(preview) if preview.player.spot == Some(spot) && preview.player.file == file.id => {
                (preview.on, preview.window) = (true, window);
                if !preview.player.playing() {
                    preview.player.toggle();
                }
            }
            _ => {
                let player = open(ws, &file, Some(spot), true, ctx);
                ws.preview = player.map(|player| Preview { player, window, on: true });
            }
        },
        FileAction::Leave => {
            ws.preview.take_if(|preview| preview.player.spot == Some(filemenu::thumbnail_spot()));
            if let Some(preview) = &mut ws.preview {
                preview.on = false;
                preview.player.pause();
            }
        }
        FileAction::Choose { file, spot } => choose(ws, &file, spot, ctx),
        FileAction::Seek { spot, at } => {
            if let Some(player) = player::playing_at(ws, spot) {
                player.seek(at);
            }
        }
        FileAction::Speed { spot, speed } => {
            if let Some(player) = player::playing_at(ws, spot) {
                player.set_speed(speed);
            }
        }
        FileAction::Mute(on) => {
            ws.muted = on;
            if let Some(player) = &ws.player {
                player.mute(on);
            }
        }
        FileAction::Dialog(dialog) => {
            match dialog.kind {
                FileDialogKind::Details => ws.backend.send(Command::LoadFile(dialog.file.id.clone())),
                FileDialogKind::Thumbnail => {
                    let player = open(ws, &dialog.file, Some(filemenu::thumbnail_spot()), true, ctx);
                    // Only its pictures are wanted.
                    ws.preview = player.map(|player| {
                        player.pause();
                        Preview { player, window: ViewportId::ROOT, on: false }
                    });
                }
                FileDialogKind::Delete => {}
            }
            ws.view.file_dialog = Some(*dialog);
        }
        FileAction::Share(file) => ws.view.forward = Some(ForwardForm::new(Forwarding::File(file))),
        FileAction::Download(file) => {
            if let Some(url) = file.download {
                ws.toast(format!("Downloading {}…", file.name), ctx);
                ws.backend.send(Command::SaveFile { name: file.name, url });
            }
        }
        FileAction::Star { id, on } => ws.backend.send(Command::StarFile { file: id, on }),
        FileAction::Bookmark { channel, file, folder } => {
            let title = file.label().to_owned();
            let link = file.permalink.or(file.url_private).unwrap_or_default();
            ws.backend.send(Command::BookmarkFile { channel, file: file.id, title, link, folder });
        }
        FileAction::SetThumbnail { id, at } => {
            ws.backend.send(Command::SetThumbnail { file: id, at: (at * 1000.0) as u64 });
        }
        FileAction::Delete(id) => ws.backend.send(Command::DeleteFile(id)),
    }
}

/// Opens a file in the viewer, playing, or in the browser.
fn view(ws: &mut Workspace, file: FileInfo, from: Option<(String, String)>, ctx: &egui::Context) {
    let recent = &mut ws.view.recent_files;
    recent.retain(|seen| seen.id != file.id);
    recent.insert(0, file.clone());
    recent.truncate(RECENT_FILES);
    if file.is_image() {
        ws.view.viewer = Some(Viewer { file, from });
    } else if file.playback.is_some() {
        if ws.player.as_ref().is_none_or(|player| player.file != file.id) {
            play(ws, &file, None, ctx);
        }
        ws.view.viewer = Some(Viewer { file, from });
    } else if let Some(link) = file.permalink.or(file.url_private) {
        super::apply(ws, Action::OpenUrl(link), ctx);
    }
}

fn open(ws: &Workspace, file: &FileInfo, spot: Option<Id>, muted: bool, ctx: &egui::Context) -> Option<Player> {
    let source = file.playback.clone()?;
    Some(Player::open(&file.id, spot, source, ws.backend.fetcher(), muted, ctx))
}

/// Plays a file from its start, in place of any other.
fn play(ws: &mut Workspace, file: &FileInfo, spot: Option<Id>, ctx: &egui::Context) {
    ws.player = open(ws, file, spot, ws.muted, ctx);
}

/// Plays a video among the messages with its sound, from where its preview
/// had got to.
fn choose(ws: &mut Workspace, file: &FileInfo, spot: Id, ctx: &egui::Context) {
    ws.muted = false;
    let here = |player: &Player| {
        player.file == file.id && player.spot == Some(spot) && !matches!(player.stage(), Stage::Failed(_))
    };
    if let Some(preview) = ws.preview.take_if(|preview| here(&preview.player)) {
        ws.player = Some(preview.player);
    } else if !ws.player.as_ref().is_some_and(here) {
        play(ws, file, Some(spot), ctx);
    }
    if let Some(player) = &ws.player {
        player.mute(false);
        if !player.playing() {
            player.toggle();
        }
    }
}

/// How Slack marks a kind of file: its icon, the tile's colour and a name
/// for when Slack gave none.
pub struct Kind {
    pub icon: Icon,
    pub color: Color32,
    pub label: &'static str,
}

/// The kind of a file from Slack's `filetype` (or a file name's extension)
/// and its MIME type.
pub fn kind(filetype: &str, mimetype: &str) -> Kind {
    let (icon, color, label) = match filetype.to_ascii_lowercase().as_str() {
        "pdf" => (Icon::FileText, theme::FILE_PDF, "PDF"),
        "canvas" | "quip" => (Icon::Canvas, theme::FILE_DOC, "Canvas"),
        "list" => (Icon::SlackList, theme::FILE_SHEET, "List"),
        "zip" | "gzip" | "gz" | "tar" | "tgz" | "7z" | "rar" | "bz2" | "xz" => {
            (Icon::FileArchive, theme::FILE_ARCHIVE, "Zip")
        }
        "csv" | "tsv" | "xls" | "xlsx" | "excel" | "ods" | "numbers" | "gsheet" => {
            (Icon::FileSheet, theme::FILE_SHEET, "Spreadsheet")
        }
        "ppt" | "pptx" | "powerpoint" | "odp" | "key" | "keynote" | "gpres" => {
            (Icon::Slides, theme::FILE_SLIDES, "Presentation")
        }
        "doc" | "docx" | "word" | "odt" | "rtf" | "gdoc" | "text" | "txt" | "markdown" | "md" | "post" => {
            (Icon::FileText, theme::FILE_DOC, "Text")
        }
        "rs" | "rust" | "py" | "python" | "js" | "javascript" | "ts" | "typescript" | "json" | "yaml" | "yml"
        | "toml" | "xml" | "html" | "css" | "c" | "cpp" | "h" | "go" | "java" | "kotlin" | "swift" | "rb"
        | "ruby" | "php" | "sh" | "shell" | "sql" | "diff" | "patch" | "csharp" | "cs" | "lua" => {
            (Icon::FileCode, theme::FILE_CODE, "Code")
        }
        _ if mimetype.starts_with("image/") => (Icon::FileImage, theme::FILE_MEDIA, "Image"),
        _ if mimetype.starts_with("video/") => (Icon::FileVideo, theme::FILE_MEDIA, "Video"),
        _ if mimetype.starts_with("audio/") => (Icon::FileAudio, theme::FILE_SLIDES, "Audio"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "svg" | "tiff" => {
            (Icon::FileImage, theme::FILE_MEDIA, "Image")
        }
        "mp4" | "mov" | "webm" | "mkv" | "avi" => (Icon::FileVideo, theme::FILE_MEDIA, "Video"),
        "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => (Icon::FileAudio, theme::FILE_SLIDES, "Audio"),
        _ => (Icon::File, theme::FILE_DOC, "File"),
    };
    Kind { icon, color, label }
}

/// A byte count as Slack writes it: `27 B`, `4 KB`, `1.2 MB`.
pub fn pretty_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// How far `file_id` of an upload has gone, from 0 to 1.
pub fn progress(sending: &Sending, file_id: &str) -> f32 {
    let mut start = 0u64;
    for file in &sending.files {
        let length = file.bytes.len() as u64;
        if file.id == file_id {
            if length == 0 {
                return if sending.sent >= start { 1.0 } else { 0.0 };
            }
            return (sending.sent.saturating_sub(start) as f32 / length as f32).min(1.0);
        }
        start += length;
    }
    0.0
}

/// A file's card: its kind's tile, the name, and `detail` under it.
pub fn paint_card(ui: &Ui, rect: Rect, name: &str, detail: &str, kind: &Kind, hovered: bool) {
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(8),
        theme::COMPOSER_BG,
        Stroke::new(1.0, if hovered { theme::BORDER } else { theme::BORDER_SOFT }),
        StrokeKind::Inside,
    );
    let tile_size = (rect.height() - 20.0).min(40.0);
    let tile = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - tile_size / 2.0), Vec2::splat(tile_size));
    painter.rect_filled(tile, CornerRadius::same(6), kind.color);
    widgets::paint_icon(ui, kind.icon, tile.center(), tile_size * 0.55, Color32::WHITE);
    let text_left = tile.right() + 10.0;
    let width = (rect.right() - 12.0 - text_left).max(10.0);
    let title = one_line(ui, name, theme::bold(15.0), theme::TEXT_STRONG, width);
    let detail = one_line(ui, detail, theme::regular(13.0), theme::MUTED, width);
    let gap = 2.0;
    let top = rect.center().y - (title.size().y + gap + detail.size().y) / 2.0;
    let below = top + title.size().y + gap;
    painter.galley(pos2(text_left, top), title, theme::TEXT_STRONG);
    painter.galley(pos2(text_left, below), detail, theme::MUTED);
}

/// The bar a file being uploaded shows along its bottom edge.
pub fn paint_progress(ui: &Ui, rect: Rect, fraction: f32) {
    let track = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 9.0), pos2(rect.right() - 8.0, rect.bottom() - 5.0));
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(2), Color32::from_black_alpha(140));
    let done = Rect::from_min_max(track.min, pos2(track.left() + track.width() * fraction.clamp(0.0, 1.0), track.bottom()));
    painter.rect_filled(done, CornerRadius::same(2), theme::LINK);
}

/// `text` on one line, cut with an ellipsis to fit `width`.
pub fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// Takes files dropped on this composer's pane, and files and pictures
/// pasted into it while it has the keyboard. With the thread open, a drop goes to the pane
/// under the pointer; when the window never saw the pointer during the drag
/// (Windows hides it from the app), the channel's composer takes it.
pub fn intake(ui: &Ui, ws: &Workspace, channel: &str, key: &str, thread: bool, focused: bool, actions: &mut Vec<Action>) {
    if focused {
        let paths = textmenu::take_files(ui.ctx());
        if !paths.is_empty() {
            actions.push(Action::Files(FileAction::Drop { key: key.to_owned(), paths }));
        }
        let pasted = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::PasteImage(image) => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = pasted {
            actions.push(Action::Files(FileAction::Paste { key: key.to_owned(), image }));
        }
    }

    let (hovering, dropping, pointer) = ui.input(|input| {
        (
            !input.raw.hovered_files.is_empty(),
            !input.raw.dropped_files.is_empty(),
            input.pointer.latest_pos(),
        )
    });
    if !hovering && !dropping {
        return;
    }
    let pane = ui.max_rect();
    let mine = if thread {
        pointer.is_some_and(|pos| pos.x >= pane.left())
    } else {
        ws.thread.is_none() || pointer.is_none_or(|pos| pos.x < pane.right())
    };
    if !mine {
        return;
    }
    if dropping {
        let paths: Vec<PathBuf> = ui.input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).collect());
        if !paths.is_empty() {
            actions.push(Action::Files(FileAction::Drop { key: key.to_owned(), paths }));
        }
        return;
    }

    // Slack's drop overlay over the whole pane.
    let screen = ui.ctx().content_rect();
    let rect = Rect::from_min_max(
        pos2(pane.left(), screen.top() + super::TOP_BAR),
        pos2(pane.right(), screen.bottom() - 4.0),
    );
    let target = if thread {
        "this thread".to_owned()
    } else {
        match ws.conversation(channel) {
            Some(conversation) if conversation.is_channel() => format!("#{}", conversation.name),
            Some(conversation) => ws.title(conversation),
            None => "this conversation".to_owned(),
        }
    };
    egui::Area::new(Id::unique(("drop-overlay", key)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(8), theme::MAIN_BG.gamma_multiply(0.94));
            painter.rect_stroke(
                rect.shrink(10.0),
                CornerRadius::same(10),
                Stroke::new(2.0, theme::LINK),
                StrokeKind::Inside,
            );
            let center = rect.center();
            let tile = Rect::from_center_size(center - vec2(0.0, 44.0), Vec2::splat(64.0));
            painter.rect_filled(tile, CornerRadius::same(14), theme::LINK);
            widgets::paint_icon(ui, Icon::Paperclip, tile.center(), 32.0, Color32::WHITE);
            painter.text(
                center + vec2(0.0, 12.0),
                Align2::CENTER_CENTER,
                format!("Upload to {target}"),
                theme::black(22.0),
                theme::TEXT_STRONG,
            );
            painter.text(
                center + vec2(0.0, 40.0),
                Align2::CENTER_CENTER,
                "Drop your files here to add them to your message",
                theme::regular(15.0),
                theme::MUTED,
            );
        });
}

/// The files staged in composer `key`, as Slack lines them up above the
/// message box: picture thumbnails and file cards, each with its remove
/// button on hover.
pub fn staged_strip(ui: &mut Ui, files: &[StagedFile], key: &str, actions: &mut Vec<Action>) {
    const THUMB: f32 = 64.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for file in files {
            let size = if file.image.is_some() { Vec2::splat(THUMB) } else { vec2(240.0, THUMB) };
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            match file.image {
                Some((_, [width, height])) => {
                    // Cropped to a square, as Slack fills the tile.
                    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
                    let uv = if width > height {
                        let cut = (1.0 - height / width) / 2.0;
                        Rect::from_min_max(pos2(cut, 0.0), pos2(1.0 - cut, 1.0))
                    } else {
                        let cut = (1.0 - width / height) / 2.0;
                        Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut))
                    };
                    egui::Image::new(file.preview_uri())
                        .uv(uv)
                        .corner_radius(8)
                        .paint_at(ui, rect);
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        Stroke::new(1.0, theme::BORDER_SOFT),
                        StrokeKind::Inside,
                    );
                }
                None => {
                    let extension = file.name.rsplit_once('.').map_or("", |(_, ext)| ext);
                    let kind = kind(extension, "");
                    paint_card(ui, rect, &file.name, kind.label, &kind, false);
                }
            }
            let response = response.on_hover_text(file.name.as_str());
            let button = Rect::from_center_size(rect.right_top() + vec2(-4.0, 4.0), Vec2::splat(22.0));
            let remove = ui.interact(button, Id::unique(("unstage", key, &file.id)), Sense::click());
            if response.hovered() || remove.hovered() {
                let painter = ui.painter();
                painter.circle(
                    button.center(),
                    10.0,
                    if remove.hovered() { theme::DANGER } else { Color32::from_black_alpha(220) },
                    Stroke::new(1.0, theme::BORDER),
                );
                widgets::paint_icon(ui, Icon::Close, button.center(), 12.0, Color32::WHITE);
            }
            let remove = widgets::named(remove, &format!("Remove {}", file.name));
            if remove.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                actions.push(Action::Files(FileAction::Remove {
                    key: key.to_owned(),
                    id: file.id.clone(),
                }));
            }
        }
    });
}

/// The viewer over the whole window: the full-size picture, or the video
/// playing, on a dark backdrop. Esc or a click beside it closes it.
pub fn viewer(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(Viewer { file, from }) = view.viewer.as_ref() else { return };
    let playing = ws.player.as_ref().filter(|player| player.file == file.id && file.playback.is_some());
    // A menu or a dialog over it closes first.
    let covered = egui::Popup::is_any_open(ctx) || view.file_dialog.is_some() || view.forward.is_some();
    let mut close = !covered && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    let screen = ctx.content_rect();
    egui::Area::new(Id::unique("file-viewer"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let backdrop = ui.allocate_rect(screen, Sense::click());
            ui.painter().rect_filled(screen, 0.0, theme::BACKDROP);

            // The bar along the top: the name, then the buttons.
            let bar = Rect::from_min_size(screen.min, vec2(screen.width(), 56.0));
            let title = one_line(ui, file.label(), theme::bold(16.0), theme::TEXT_STRONG, (bar.width() - 140.0).max(40.0));
            ui.painter()
                .galley(pos2(bar.left() + 20.0, bar.center().y - title.size().y / 2.0), title, theme::TEXT_STRONG);
            let close_rect = Rect::from_center_size(pos2(bar.right() - 32.0, bar.center().y), Vec2::splat(36.0));
            let close_button = ui.interact(close_rect, Id::unique("viewer-close"), Sense::click());
            widgets::paint_icon_button(ui, close_rect, &close_button, Icon::Close, 20.0, theme::TEXT_STRONG);
            if widgets::named(close_button, "Close")
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Close")
                .clicked()
            {
                close = true;
            }
            if let Some(link) = file.permalink.as_ref().or(file.url_private.as_ref()) {
                let open_rect = close_rect.translate(vec2(-44.0, 0.0));
                let open = ui.interact(open_rect, Id::unique("viewer-open"), Sense::click());
                widgets::paint_icon_button(ui, open_rect, &open, Icon::ExternalLink, 19.0, theme::TEXT_STRONG);
                if widgets::named(open, "Open in browser")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Open in browser")
                    .clicked()
                {
                    actions.push(Action::OpenUrl(link.clone()));
                }
            }

            // The picture: the thumbnail at once, the full size over it
            // when it has loaded.
            let area = Rect::from_min_max(
                pos2(screen.left() + 40.0, bar.bottom() + 4.0),
                pos2(screen.right() - 40.0, screen.bottom() - 40.0),
            );
            if file.playback.is_some() {
                let place = Place { spot: None, from: from.as_ref().map(|(channel, ts)| (channel.as_str(), ts.as_str())) };
                let shown = playback(ui, ws, file, playing, area, (&place, covered), actions);
                let beside = |pos| !shown.contains(pos) && !bar.contains(pos);
                close |= backdrop.clicked() && backdrop.interact_pointer_pos().is_some_and(beside);
                return;
            }
            let full = file.url_private.as_deref().map(|url| egui::Image::new(url).show_loading_spinner(false));
            let full_size = full
                .as_ref()
                .and_then(|image| image.load_for_size(ctx, area.size()).ok())
                .and_then(|poll| poll.size());
            let natural = full_size.or_else(|| file.thumb.as_ref().map(|(_, width, height)| vec2(*width, *height)));
            let Some(natural) = natural.filter(|size| size.x > 0.0 && size.y > 0.0) else {
                ui.put(
                    Rect::from_center_size(area.center(), Vec2::splat(32.0)),
                    egui::Spinner::new().size(32.0).color(theme::MUTED),
                );
                return;
            };
            let scale = (area.width() / natural.x).min(area.height() / natural.y).min(1.0);
            let picture = Rect::from_center_size(area.center(), natural * scale);
            if full_size.is_none()
                && let Some((thumb, _, _)) = &file.thumb
            {
                egui::Image::new(thumb.as_str()).corner_radius(4).paint_at(ui, picture);
            }
            if let Some(full) = full {
                full.corner_radius(4).paint_at(ui, picture);
            }
            if backdrop.clicked()
                && backdrop
                    .interact_pointer_pos()
                    .is_some_and(|pos| !picture.contains(pos) && !bar.contains(pos))
            {
                close = true;
            }
        });
    if close {
        actions.push(Action::Files(FileAction::CloseViewer));
    }
}

/// The file playing in the viewer, with its controls: where it is drawn.
fn playback(
    ui: &mut Ui,
    ws: &Workspace,
    file: &FileInfo,
    playing: Option<&Player>,
    area: Rect,
    (place, covered): (&Place<'_>, bool),
    actions: &mut Vec<Action>,
) -> Rect {
    let room = area.with_max_y(area.bottom() - CONTROLS);
    let picture = playing.and_then(Player::picture);
    let still = file.thumb.as_ref().map(|(_, width, height)| vec2(*width, *height));
    let natural = picture.as_ref().map(egui::TextureHandle::resolution_vec2).or(still).unwrap_or(vec2(480.0, 270.0));
    // A small one fills the room as well as it can, up to twice its size.
    let scale = (room.width() / natural.x.max(1.0)).min(room.height() / natural.y.max(1.0)).min(2.0);
    let frame = Rect::from_center_size(room.center(), natural * scale);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    match (&picture, &file.thumb) {
        (Some(picture), _) => drop(ui.painter().image(picture.id(), frame, whole, Color32::WHITE)),
        (None, Some((thumb, ..))) => egui::Image::new(thumb.as_str()).show_loading_spinner(false).paint_at(ui, frame),
        (None, None) => widgets::paint_icon(ui, kind(&file.filetype, &file.mimetype).icon, frame.center(), 72.0, theme::MUTED),
    }
    match playing.map(Player::stage) {
        Some(Stage::Failed(error)) => {
            let text = format!("rlack can't play this: {error}. Open it in the browser instead.");
            let said = ui.painter().layout(text, theme::regular(15.0), theme::TEXT_STRONG, 420.0);
            let place = Align2::CENTER_CENTER.anchor_size(frame.center(), said.size());
            ui.painter().rect_filled(place.expand(14.0), CornerRadius::same(8), Color32::from_black_alpha(200));
            ui.painter().galley(place.min, said, theme::TEXT_STRONG);
        }
        Some(Stage::Loading) => {
            let place = Rect::from_center_size(frame.center(), Vec2::splat(36.0));
            egui::Spinner::new().color(Color32::WHITE).paint_at(ui, place);
        }
        _ => {}
    }
    // A click on the picture plays and pauses it, as the space bar does.
    let response = ui.interact(frame, Id::unique("player-picture"), Sense::click());
    let (space, back, on) = ui.input_mut(|input| {
        let mut key = |key| !covered && input.consume_key(Modifiers::NONE, key);
        (key(Key::Space), key(Key::ArrowLeft), key(Key::ArrowRight))
    });
    if response.clicked() || space {
        actions.push(Action::Files(FileAction::Play { file: Box::new(file.clone()), spot: None }));
    }
    if let Some(player) = playing.filter(|_| back != on) {
        let at = player.progress().0 + if on { 5.0 } else { -5.0 };
        actions.push(Action::Files(FileAction::Seek { spot: None, at }));
    }
    let width = frame.width().clamp(area.width().min(480.0), area.width());
    let controls = Rect::from_center_size(pos2(area.center().x, frame.bottom() + CONTROLS / 2.0), vec2(width, CONTROLS));
    player::controls(ui, ws, file, controls, place, actions);
    frame.union(controls)
}
