//! Playing sound and video: the card of an audio file, a video among the
//! messages, and the controls it has there and in the viewer.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Id, Popup, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportId, pos2, vec2};

use super::attachments::{FileAction, one_line};
use super::{Action, filemenu, widgets};
use crate::media::{Player, Stage};
use crate::model::FileInfo;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// How long the pointer rests on a video before it plays.
const PREVIEW_DELAY: f64 = 0.15;
/// Slack's playback speeds.
const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// A video playing without sound for as long as the pointer is on it.
pub struct Preview {
    pub player: Player,
    /// The window it is in.
    pub window: ViewportId,
    /// The pointer is on it.
    pub on: bool,
}

/// `0:07`, `12:40`, `1:02:03`.
pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn act(actions: &mut Vec<Action>, action: FileAction) {
    actions.push(Action::Files(action));
}

/// What plays at `spot`: among the messages the preview there or the file
/// chosen there, and without one the file chosen anywhere.
pub fn playing_at(ws: &Workspace, spot: Option<Id>) -> Option<&Player> {
    let preview = ws.preview.as_ref().map(|preview| &preview.player);
    match spot {
        Some(_) => preview.into_iter().chain(&ws.player).find(|player| player.spot == spot),
        None => ws.player.as_ref(),
    }
}

/// The player, if it is this file's.
fn playing<'a>(ws: &'a Workspace, spot: Option<Id>, file: &FileInfo) -> Option<&'a Player> {
    playing_at(ws, spot).filter(|player| player.file == file.id)
}

/// Where a file is and how long, its player or Slack saying so.
fn progress(player: Option<&Player>, file: &FileInfo) -> (f64, f64) {
    match player.map(Player::progress) {
        Some((at, length)) if length > 0.0 => (at, length),
        _ => (0.0, file.duration),
    }
}

/// The round button that plays, pauses, or waits.
fn button(ui: &Ui, ws: &Workspace, file: &FileInfo, center: egui::Pos2, radius: f32, actions: &mut Vec<Action>) {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let player = playing(ws, None, file);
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
        act(actions, FileAction::Play { file: Box::new(file.clone()), spot: None });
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
    let failed = playing(ws, None, file).map(Player::stage).and_then(|stage| match stage {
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
    let (at, length) = progress(playing(ws, None, file), file);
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
        if playing(ws, None, file).is_none() {
            act(actions, FileAction::Play { file: Box::new(file.clone()), spot: None });
        } else {
            act(actions, FileAction::Seek { spot: None, at: part * length });
        }
    }
}

/// The line telling where a video is, at `at` of its `length`: how far
/// along it the pointer asks to go.
pub fn track(ui: &Ui, id: Id, track: Rect, at: f64, length: f64) -> Option<f64> {
    let response = ui.interact(track, id, Sense::click_and_drag());
    let response = widgets::named(response, "Go to a moment").on_hover_cursor(CursorIcon::PointingHand);
    // While dragged, the mark follows the pointer.
    let held = response.interact_pointer_pos().filter(|_| response.dragged());
    let done = match held {
        Some(pointer) => ((pointer.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0),
        None if length > 0.0 => (at / length) as f32,
        None => 0.0,
    };
    let line = Rect::from_center_size(track.center(), vec2(track.width(), 4.0));
    let mark = pos2(line.left() + line.width() * done, line.center().y);
    ui.painter().rect_filled(line, CornerRadius::same(2), Color32::from_white_alpha(90));
    ui.painter().rect_filled(line.with_max_x(mark.x), CornerRadius::same(2), theme::LINK);
    if response.hovered() || response.dragged() {
        ui.painter().circle_filled(mark, 6.0, Color32::WHITE);
    }
    scrubbed(&response, track)
}

/// One of the controls' buttons.
fn tool(ui: &Ui, id: Id, center: egui::Pos2, icon: Icon, label: &str) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(TOOL));
    let response = ui.interact(rect, id.with(label), Sense::click());
    widgets::paint_icon_button(ui, rect, &response, icon, 17.0, Color32::WHITE);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label)
}

const TOOL: f32 = 28.0;
/// How tall the controls are.
pub const CONTROLS: f32 = 56.0;

/// Where a video's controls are, and what they are for.
pub struct Place<'a> {
    /// Which of the videos among the messages; `None` in the viewer.
    pub spot: Option<Id>,
    /// The conversation and thread of the message it is in.
    pub from: Option<(&'a str, &'a str)>,
}

impl Place<'_> {
    fn id(&self) -> Id {
        self.spot.unwrap_or_else(|| Id::unique("viewer-player"))
    }

    fn menu(&self, which: &str) -> Id {
        self.id().with(which)
    }
}

/// A video's controls along `bar`: where it is, play, sound and speed. In
/// the viewer, its menu too.
pub fn controls(ui: &mut Ui, ws: &Workspace, file: &FileInfo, bar: Rect, place: &Place<'_>, actions: &mut Vec<Action>) {
    let id = place.id();
    let spot = place.spot;
    let player = playing(ws, spot, file);
    let (at, length) = progress(player, file);
    let line = Rect::from_min_max(bar.min + vec2(12.0, 4.0), pos2(bar.right() - 12.0, bar.top() + 20.0));
    if let Some(part) = track(ui, id.with("track"), line, at, length) {
        act(actions, FileAction::Seek { spot, at: part * length });
    }

    let y = bar.bottom() - 19.0;
    let running = player.is_some_and(Player::playing);
    let (icon, label) = if running { (Icon::Pause, "Pause") } else { (Icon::Play, "Play") };
    let mut x = bar.left() + 8.0 + TOOL / 2.0;
    if player.is_some_and(|player| player.stage() == Stage::Loading) {
        let waiting = Rect::from_center_size(pos2(x, y), Vec2::splat(16.0));
        egui::Spinner::new().color(Color32::WHITE).paint_at(ui, waiting);
    } else if tool(ui, id, pos2(x, y), icon, label).clicked() {
        act(actions, FileAction::Play { file: Box::new(file.clone()), spot });
    }
    x += TOOL / 2.0 + 4.0;
    let narrow = bar.width() < 230.0;
    let time = if narrow { clock(at) } else { format!("{} / {}", clock(at), clock(length)) };
    x = ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, time, theme::bold(13.0), Color32::WHITE).right();

    // A preview never has sound: asking for it chooses the video.
    let chosen = ws.player.as_ref().is_some_and(|player| player.file == file.id && player.spot == spot) || spot.is_none();
    let silent = ws.muted || !chosen;
    let (icon, label) = if silent { (Icon::Muted, "Unmute") } else { (Icon::Volume, "Mute") };
    if tool(ui, id, pos2(x + 6.0 + TOOL / 2.0, y), icon, label).clicked() {
        act(actions, match spot {
            Some(spot) if !chosen => FileAction::Choose { file: Box::new(file.clone()), spot },
            _ => FileAction::Mute(!ws.muted),
        });
    }

    let mut right = bar.right() - 8.0;
    if spot.is_none() {
        let more = tool(ui, id, pos2(right - TOOL / 2.0, y), Icon::EllipsisVertical, "More actions");
        filemenu::show(&more, place.menu("more"), ws, file, place.from, actions);
        right -= TOOL + 4.0;
    }
    speed_button(ui, right, y, player, place, actions);
}

/// How fast it plays, and the menu to change it.
fn speed_button(ui: &Ui, right: f32, y: f32, player: Option<&Player>, place: &Place<'_>, actions: &mut Vec<Action>) {
    let speed = player.map_or(1.0, Player::speed);
    let shown = ui.painter().layout_no_wrap(format!("{speed}x"), theme::bold(13.0), Color32::WHITE);
    let rect = Rect::from_min_max(pos2(right - shown.size().x - 30.0, y - TOOL / 2.0), pos2(right, y + TOOL / 2.0));
    let response = ui.interact(rect, place.id().with("speed-button"), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(30));
    }
    ui.painter().galley(pos2(rect.left() + 8.0, y - shown.size().y / 2.0), shown, Color32::WHITE);
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(rect.right() - 12.0, y), 12.0, Color32::WHITE);
    let response = widgets::named(response, &format!("Playback speed: {speed}x"))
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Playback speed");
    Popup::menu(&response).id(place.menu("speed")).width(200.0).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        widgets::menu_title(ui, "Playback speed");
        for choice in SPEEDS {
            if widgets::choice_item(ui, &format!("{choice}x"), choice == speed).clicked() {
                act(actions, FileAction::Speed { spot: place.spot, speed: choice });
            }
        }
    });
}

/// A video among the messages: a still, playing without sound while the
/// pointer is on it; a click gives it its sound, and it goes on playing.
/// `spot` tells it from the same file elsewhere.
pub fn video(ui: &mut Ui, ws: &Workspace, file: &FileInfo, spot: Id, from: (&str, &str), actions: &mut Vec<Action>) {
    let name = file.label();
    ui.label(egui::RichText::new(name).font(theme::regular(13.0)).color(theme::MUTED));
    ui.add_space(4.0);
    let still = file.thumb.as_ref().map_or(vec2(320.0, 180.0), |(_, width, height)| vec2(width.max(1.0), height.max(1.0)));
    let size = still * (360.0 / still.max_elem()).min(1.0);
    // Room for the controls around a small or a narrow one.
    let (rect, response) = ui.allocate_exact_size(size.max(vec2(230.0, 130.0)), Sense::click());
    let place = Place { spot: Some(spot), from: Some(from) };
    let player = playing(ws, place.spot, file);
    let chosen = ws.player.as_ref().is_some_and(|player| player.spot == place.spot);

    let round = CornerRadius::same(8);
    ui.painter().rect_filled(rect, round, Color32::BLACK);
    match (player.and_then(Player::picture), &file.thumb) {
        (Some(picture), _) => {
            let size = picture.resolution_vec2();
            let frame = Rect::from_center_size(rect.center(), size * (rect.size() / size).min_elem());
            egui::Image::new((picture.id(), size)).corner_radius(round).paint_at(ui, frame);
        }
        (None, Some((url, ..))) => {
            let frame = Rect::from_center_size(rect.center(), size);
            egui::Image::new(url.as_str()).corner_radius(round).show_loading_spinner(false).paint_at(ui, frame);
        }
        (None, None) => widgets::paint_icon(ui, Icon::FileVideo, rect.center(), 40.0, theme::MUTED),
    }

    let held = ui.ctx().is_being_dragged(spot.with("track"));
    let menu = ["speed", "more"].iter().any(|which| Popup::is_id_open(ui.ctx(), place.menu(which)));
    let over = ui.rect_contains_pointer(rect) || held || menu;
    if over && !chosen {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|data| data.insert_temp(seen(), (spot, pass)));
        let on = ws.preview.as_ref().is_some_and(|preview| preview.on && preview.player.spot == place.spot);
        if !on && widgets::resting(ui, spot, over, PREVIEW_DELAY) {
            act(actions, FileAction::Preview { file: Box::new(file.clone()), spot, window: ui.ctx().viewport_id() });
        }
    } else {
        widgets::resting(ui, spot, false, PREVIEW_DELAY);
    }

    // A click gives the sound first, then pauses and plays.
    let label = if chosen { format!("Play or pause {name}") } else { format!("Play {name}") };
    if widgets::named(response, &label).on_hover_cursor(CursorIcon::PointingHand).clicked() {
        let file = Box::new(file.clone());
        act(actions, if chosen { FileAction::Play { file, spot: place.spot } } else { FileAction::Choose { file, spot } });
    }

    let failed = player.map(Player::stage).and_then(|stage| match stage {
        Stage::Failed(error) => Some(error),
        _ => None,
    });
    if let Some(error) = failed {
        let said = format!("Can't play it: {error}");
        let said = ui.painter().layout(said, theme::regular(13.0), theme::TEXT_STRONG, rect.width() - 40.0);
        let at = Align2::CENTER_CENTER.anchor_size(rect.center(), said.size());
        ui.painter().rect_filled(at.expand(8.0), CornerRadius::same(6), Color32::from_black_alpha(200));
        ui.painter().galley(at.min, said, theme::TEXT_STRONG);
    }
    if over {
        let bar = Rect::from_min_max(pos2(rect.left() + 5.0, rect.bottom() - 5.0 - CONTROLS), rect.max - vec2(5.0, 5.0));
        ui.painter().rect_filled(bar, CornerRadius::same(6), Color32::from_black_alpha(170));
        controls(ui, ws, file, bar, &place, actions);

        let more = rect.right_top() + vec2(-8.0 - TOOL / 2.0, 8.0 + TOOL / 2.0);
        let enlarge = more - vec2(TOOL + 2.0, 0.0);
        for center in [enlarge, more] {
            let tile = Rect::from_center_size(center, Vec2::splat(TOOL));
            ui.painter().rect_filled(tile, CornerRadius::same(6), Color32::from_black_alpha(170));
        }
        if tool(ui, spot, enlarge, Icon::Enlarge, "Expand").clicked() {
            act(actions, FileAction::Enlarge {
                file: Box::new(file.clone()),
                spot,
                from: (from.0.to_owned(), from.1.to_owned()),
            });
        }
        let more = tool(ui, spot, more, Icon::EllipsisVertical, "More actions");
        filemenu::show(&more, place.menu("more"), ws, file, place.from, actions);
    } else if !player.is_some_and(Player::playing) {
        let (at, length) = progress(player, file);
        let time = clock(if at > 0.0 { at } else { length });
        let time = ui.painter().layout_no_wrap(time, theme::bold(13.0), Color32::WHITE);
        let size = vec2(time.size().x + 38.0, 26.0);
        let badge = Rect::from_min_size(rect.left_bottom() + vec2(8.0, -8.0 - size.y), size);
        ui.painter().rect_filled(badge, CornerRadius::same(6), Color32::from_black_alpha(190));
        widgets::paint_icon(ui, Icon::Play, badge.left_center() + vec2(16.0, 0.0), 13.0, Color32::WHITE);
        ui.painter().galley(pos2(badge.left() + 28.0, badge.center().y - time.size().y / 2.0), time, Color32::WHITE);
    }
}

/// Where the video under the pointer is noted, with the frame it was drawn
/// in.
fn seen() -> Id {
    Id::unique("video-under-pointer")
}

/// After a window is drawn: a preview no longer under the pointer, or no
/// longer drawn, stops.
pub fn leave(ctx: &egui::Context, ws: &Workspace, actions: &mut Vec<Action>) {
    let Some(preview) = ws.preview.as_ref().filter(|preview| preview.on && preview.window == ctx.viewport_id()) else {
        return;
    };
    let seen: Option<(Id, u64)> = ctx.data(|data| data.get_temp(seen()));
    if seen.is_none_or(|(spot, pass)| preview.player.spot != Some(spot) || pass != ctx.cumulative_pass_nr()) {
        act(actions, FileAction::Leave);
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
