//! Playing sound and video: the card of an audio file, the still of a
//! video, and the controls under the one playing.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::attachments::{FileAction, one_line};
use super::{Action, widgets};
use crate::media::{Player, Stage};
use crate::model::FileInfo;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// `0:07`, `12:40`, `1:02:03`.
pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn act(actions: &mut Vec<Action>, action: FileAction) {
    actions.push(Action::Files(action));
}

/// The player, if it is this file's.
fn playing<'a>(ws: &'a Workspace, file: &FileInfo) -> Option<&'a Player> {
    ws.player.as_ref().filter(|player| player.file == file.id)
}

/// Where a file is and how long, its player or Slack saying so.
fn progress(ws: &Workspace, file: &FileInfo) -> (f64, f64) {
    match playing(ws, file).map(Player::progress) {
        Some((at, length)) if length > 0.0 => (at, length),
        _ => (0.0, file.duration),
    }
}

/// The round button that plays, pauses, or waits.
fn button(ui: &Ui, ws: &Workspace, file: &FileInfo, center: egui::Pos2, radius: f32, actions: &mut Vec<Action>) {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let player = playing(ws, file);
    let running = player.is_some_and(Player::playing);
    let response = ui.interact(rect, Id::unique(("play", ui.scope_id(), &file.id)), Sense::click());
    let fill = if response.hovered() { theme::MENU_HOVER } else { theme::LINK };
    ui.painter().circle_filled(center, radius, fill);
    if player.is_some_and(|player| player.stage() == Stage::Loading) {
        egui::Spinner::new().color(Color32::WHITE).paint_at(ui, rect.shrink(radius * 0.55));
    } else {
        let icon = if running { Icon::Pause } else { Icon::Play };
        widgets::paint_icon(ui, icon, center, radius, Color32::WHITE);
    }
    let label = if running { "Pause" } else { "Play" };
    if widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).clicked() {
        act(actions, FileAction::Play(Box::new(file.clone())));
    }
}

/// Where along `track` the pointer went, once it lets go or clicks.
fn scrubbed(response: &Response, track: Rect) -> Option<f64> {
    let x = response.interact_pointer_pos().filter(|_| response.clicked() || response.drag_stopped())?.x;
    Some(f64::from(((x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0)))
}

/// An audio file's card: play, its name, how it sounds and how far it is.
pub fn audio_card(ui: &mut Ui, ws: &Workspace, file: &FileInfo, name: &str, actions: &mut Vec<Action>) {
    let width = ui.available_width().min(420.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 62.0), Sense::hover());
    let edge = Stroke::new(1.0, theme::BORDER_SOFT);
    ui.painter().rect(rect, CornerRadius::same(8), theme::COMPOSER_BG, edge, StrokeKind::Inside);
    button(ui, ws, file, pos2(rect.left() + 31.0, rect.center().y), 19.0, actions);

    let left = rect.left() + 62.0;
    let right = rect.right() - 14.0;
    let failed = playing(ws, file).map(Player::stage).and_then(|stage| match stage {
        Stage::Failed(error) => Some(error),
        _ => None,
    });
    if let Some(error) = failed {
        let title = one_line(ui, name, theme::bold(14.0), theme::TEXT_STRONG, right - left);
        ui.painter().galley(pos2(left, rect.top() + 11.0), title, theme::TEXT_STRONG);
        let said = one_line(ui, &format!("Can't play it: {error}"), theme::regular(13.0), theme::DANGER, right - left);
        ui.painter().galley(pos2(left, rect.top() + 33.0), said, theme::DANGER);
        return;
    }
    let (at, length) = progress(ws, file);
    let time = if at > 0.0 { format!("{} / {}", clock(at), clock(length)) } else { clock(length) };
    let time = ui.painter().layout_no_wrap(time, theme::regular(12.0), theme::MUTED);
    let time_left = right - time.size().x;
    ui.painter().galley(pos2(time_left, rect.top() + 12.0), time, theme::MUTED);
    let title = one_line(ui, name, theme::bold(14.0), theme::TEXT_STRONG, time_left - 10.0 - left);
    ui.painter().galley(pos2(left, rect.top() + 10.0), title, theme::TEXT_STRONG);

    // The sound's shape, the part gone by lit.
    let track = Rect::from_min_max(pos2(left, rect.top() + 31.0), pos2(right, rect.bottom() - 9.0));
    let done = if length > 0.0 { (at / length) as f32 } else { 0.0 };
    const STEP: f32 = 4.0;
    let bars = (track.width() / STEP) as usize;
    for bar in 0..bars {
        let part = bar as f32 / bars as f32;
        let tall = file.wave.get((part * file.wave.len() as f32) as usize).map_or(0.15, |tall| f32::from(*tall) / 100.0);
        let height = (track.height() * tall).max(2.0);
        let x = track.left() + bar as f32 * STEP;
        let shape = Rect::from_min_max(pos2(x, track.center().y - height / 2.0), pos2(x + 2.0, track.center().y + height / 2.0));
        let color = if part < done { theme::LINK } else { theme::BORDER };
        ui.painter().rect_filled(shape, CornerRadius::same(1), color);
    }
    let response = ui.interact(track, Id::unique(("wave", ui.scope_id(), &file.id)), Sense::click_and_drag());
    let response = widgets::named(response, "Go to a moment").on_hover_cursor(CursorIcon::PointingHand);
    if let Some(part) = scrubbed(&response, track) {
        if playing(ws, file).is_none() {
            act(actions, FileAction::Play(Box::new(file.clone())));
        } else {
            act(actions, FileAction::Seek(part * length));
        }
    }
}

/// A video's still, with a play mark and how long it is; it opens playing.
pub fn video_still(ui: &mut Ui, file: &FileInfo, name: &str, actions: &mut Vec<Action>) {
    ui.label(egui::RichText::new(name).font(theme::regular(13.0)).color(theme::MUTED));
    ui.add_space(4.0);
    let (width, height) = file.thumb.as_ref().map_or((320.0, 180.0), |(_, width, height)| (*width, *height));
    let scale = (360.0 / width.max(1.0)).min(360.0 / height.max(1.0)).min(1.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width * scale, height * scale), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(8), Color32::BLACK);
    if let Some((url, ..)) = &file.thumb {
        egui::Image::new(url.as_str()).corner_radius(8).show_loading_spinner(false).paint_at(ui, rect);
    }
    let hovered = response.hovered();
    ui.painter().circle_filled(rect.center(), 24.0, Color32::from_black_alpha(if hovered { 220 } else { 160 }));
    widgets::paint_icon(ui, Icon::Play, rect.center() + vec2(1.5, 0.0), 24.0, Color32::WHITE);
    if file.duration > 0.0 {
        let time = ui.painter().layout_no_wrap(clock(file.duration), theme::bold(12.0), Color32::WHITE);
        let place = Align2::RIGHT_BOTTOM.anchor_size(rect.right_bottom() - vec2(10.0, 8.0), time.size());
        ui.painter().rect_filled(place.expand2(vec2(5.0, 2.0)), CornerRadius::same(4), Color32::from_black_alpha(170));
        ui.painter().galley(place.min, time, Color32::WHITE);
    }
    if widgets::named(response, &format!("Play {name}")).on_hover_cursor(CursorIcon::PointingHand).clicked() {
        act(actions, FileAction::View(Box::new(file.clone())));
    }
}

/// The bar under the file playing in the viewer: play, where it is, and
/// mute.
pub fn controls(ui: &Ui, ws: &Workspace, file: &FileInfo, bar: Rect, actions: &mut Vec<Action>) {
    let y = bar.center().y;
    button(ui, ws, file, pos2(bar.left() + 20.0, y), 18.0, actions);
    let (at, length) = progress(ws, file);
    let paint_time = |x: f32, align: Align2, time: f64| {
        ui.painter().text(pos2(x, y), align, clock(time), theme::regular(14.0), theme::TEXT).width()
    };
    let left = bar.left() + 52.0;
    let left = left + paint_time(left, Align2::LEFT_CENTER, at) + 14.0;

    let mute = Rect::from_center_size(pos2(bar.right() - 18.0, y), Vec2::splat(32.0));
    let response = ui.interact(mute, Id::unique("player-mute"), Sense::click());
    let (icon, label) = if ws.muted { (Icon::Muted, "Unmute") } else { (Icon::Volume, "Mute") };
    widgets::paint_icon_button(ui, mute, &response, icon, 19.0, theme::TEXT);
    if widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label).clicked() {
        act(actions, FileAction::Mute(!ws.muted));
    }
    let right = mute.left() - 10.0;
    let right = right - paint_time(right, Align2::RIGHT_CENTER, length) - 14.0;

    let track = Rect::from_min_max(pos2(left, y - 10.0), pos2(right, y + 10.0));
    let response = ui.interact(track, Id::unique("player-track"), Sense::click_and_drag());
    let response = widgets::named(response, "Go to a moment").on_hover_cursor(CursorIcon::PointingHand);
    // While dragged, the mark follows the pointer.
    let held = response.interact_pointer_pos().filter(|_| response.dragged());
    let done = match held {
        Some(pointer) => ((pointer.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0),
        None if length > 0.0 => (at / length) as f32,
        None => 0.0,
    };
    let line = Rect::from_center_size(track.center(), vec2(track.width(), 4.0));
    let mark = pos2(line.left() + line.width() * done, y);
    ui.painter().rect_filled(line, CornerRadius::same(2), Color32::from_white_alpha(60));
    ui.painter().rect_filled(line.with_max_x(mark.x), CornerRadius::same(2), theme::LINK);
    ui.painter().circle_filled(mark, if response.hovered() { 8.0 } else { 6.0 }, Color32::WHITE);
    if let Some(part) = scrubbed(&response, track) {
        act(actions, FileAction::Seek(part * length));
    }
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn times() {
        let cases = [(0.0, "0:00"), (7.9, "0:07"), (75.0, "1:15"), (760.0, "12:40"), (3723.0, "1:02:03"), (-1.0, "0:00")];
        for (seconds, shown) in cases {
            assert_eq!(clock(seconds), shown);
        }
    }
}
