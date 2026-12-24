//! The window of the huddle you are in: people with their cameras, and the
//! screens they share. A click on one enlarges it, beside the rest; a screen
//! can be drawn on if whoever shares it allows it.
//!
//! It is drawn apart from the main window: a video repaints this one alone,
//! and either goes on while the other is minimized.

use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::epaint::{CubicBezierShape, PathStroke};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Id, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, pos2, vec2,
};

use super::huddle::{Going, HuddleAction, Person};
use super::widgets;
use crate::app::{App, AppAction};
use crate::call::ink::{self, Ink, Pencil};
use crate::call::video::{Feed, Video};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// The row of controls at the foot.
const BAR: f32 = 56.0;
/// Between the tiles, and around them.
const GAP: f32 = 10.0;
/// How wide the rest are beside the one enlarged.
const STRIP: f32 = 190.0;
const WIDE: f32 = 16.0 / 9.0;

/// A person, or a screen shared.
struct Tile<'a> {
    person: &'a Person,
    video: Option<&'a Video>,
    feed: Option<&'a Feed>,
    /// As in a mirror, which is how people know themselves.
    mirrored: bool,
}

impl Tile<'_> {
    fn screen(&self) -> bool {
        self.video.is_some_and(|video| video.screen)
    }

    /// Tells a person from the screens they share.
    fn key(&self) -> String {
        match self.video {
            Some(video) if video.screen => video.attendee.clone(),
            _ => self.person.id.clone(),
        }
    }
}

/// What is enlarged.
#[derive(Clone, Default, PartialEq)]
enum Focus {
    /// The first screen shared, if there is one.
    #[default]
    Auto,
    Nothing,
    On(String),
}

fn focus_id() -> Id {
    Id::unique("huddle focus")
}

/// The pencil, while it is picked up to draw on the enlarged screen.
#[derive(Clone)]
struct Drawing {
    /// The key of the screen it is for.
    on: String,
    /// While the button is down.
    line: Option<Pencil>,
}

fn drawing_id() -> Id {
    Id::unique("huddle pencil")
}

/// What the main window and the huddle's tell each other.
#[derive(Clone, Default)]
pub struct Link(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    going: Option<Going>,
    actions: Vec<AppAction>,
    strokes: Vec<(Video, ink::Stroke)>,
}

/// The window, while the huddle of some workspace has it open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let link = app.huddle_window.clone();
    let (actions, strokes) = {
        let mut shared = link.0.lock().expect("huddle window");
        (std::mem::take(&mut shared.actions), std::mem::take(&mut shared.strokes))
    };
    if let Some(ws) = app.workspaces.iter().find(|ws| ws.huddle_window()) {
        strokes.iter().for_each(|(video, stroke)| ws.draw_on_screen(video, *stroke));
    }
    if !strokes.is_empty() {
        ctx.request_repaint_of(crate::call::window());
    }
    app.apply(actions, ctx);
    let Some(at) = app.workspaces.iter().position(Workspace::huddle_window) else {
        // The next one starts anew.
        ctx.data_mut(|data| {
            data.remove::<Focus>(focus_id());
            data.remove::<Drawing>(drawing_id());
        });
        return;
    };
    let Some(going) = Going::of(at, &app.workspaces[at]) else { return };
    let title = format!("Huddle in {} - rlack", going.place);
    let id = crate::call::window();
    {
        let mut shared = link.0.lock().expect("huddle window");
        if shared.going.as_ref() != Some(&going) {
            shared.going = Some(going);
            ctx.request_repaint_of(id);
        }
    }
    let builder = egui::ViewportBuilder::default()
        .with_active(!crate::snapshot::enabled())
        .with_title(title)
        .with_app_id("rlack")
        .with_icon(theme::app_icon())
        .with_inner_size([960.0, 640.0])
        .with_min_inner_size([420.0, 320.0]);
    ctx.show_viewport_deferred(id, builder, move |ui, _| {
        let shared = &mut *link.0.lock().expect("huddle window");
        let Some(going) = &shared.going else { return };
        let mut strokes = Vec::new();
        let closed = super::closing(ui);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, theme::MAIN_BG);
        let foot = Rect::from_min_max(pos2(full.left(), full.bottom() - BAR), full.max);
        let screen = stage(ui, going, Rect::from_min_max(full.min, foot.right_top()).shrink(GAP), &mut strokes);
        bar(ui, going, screen, foot, &mut shared.actions);
        if closed {
            shared.actions.push(AppAction::Huddle(going.at, String::new(), HuddleAction::Window(false)));
        }
        shared.strokes.extend(strokes.into_iter().map(|(video, stroke)| (video.clone(), stroke)));
        if !shared.actions.is_empty() || !shared.strokes.is_empty() {
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
    });
}

/// The place, the pencil for the enlarged `screen` and the controls.
fn bar(ui: &mut Ui, going: &Going, screen: Option<&Video>, rect: Rect, actions: &mut Vec<AppAction>) {
    let builder = UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 0.0))).layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let place = egui::RichText::new(&going.place).font(theme::bold(15.0)).color(theme::TEXT_STRONG);
        ui.add(egui::Label::new(place).truncate().selectable(false));
        ui.label(egui::RichText::new(going.clock()).font(theme::regular(13.0)).color(theme::MUTED));
        let width = if screen.is_some() { 304.0 } else { 264.0 };
        let sharing = going.sharing.as_ref().map(|sharing| (sharing.label(), theme::TEXT));
        if let Some((text, colour)) = going.trouble.clone().map(|trouble| (trouble, theme::DANGER)).or(sharing) {
            let room = vec2((ui.available_width() - width - 10.0).max(0.0), 20.0);
            let text = egui::RichText::new(text).font(theme::regular(13.0)).color(colour);
            let builder = Layout::left_to_right(Align::Center);
            ui.allocate_ui_with_layout(room, builder, |ui| ui.add(egui::Label::new(text).truncate()));
        }
        ui.add_space((ui.available_width() - width).max(0.0));
        super::huddle::controls(ui, going, true, actions, |ui| {
            if let Some(screen) = screen {
                pencil(ui, screen);
            }
        });
    });
}

/// Picks the pencil up for `screen`, or puts it away.
fn pencil(ui: &mut Ui, screen: &Video) {
    let drawing = ui.data(|data| data.get_temp::<Drawing>(drawing_id()));
    let on = drawing.is_some_and(|drawing| drawing.on == screen.attendee);
    let open = screen.ink.as_ref().is_some_and(Ink::open);
    let label = match (open, on) {
        (false, _) => "This screen can't be drawn on: whoever shares it has to allow it, from Slack's desktop app",
        (true, false) => "Draw on this screen",
        (true, true) => "Stop drawing",
    };
    let (rect, response) = ui.allocate_exact_size(vec2(36.0, 30.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(6), theme::REACTION_MINE_BG);
    }
    let tint = if open { theme::TEXT_STRONG } else { theme::BORDER };
    widgets::paint_icon(ui, Icon::Pencil, rect.center(), 17.0, tint);
    let response = widgets::named(response, label).on_hover_text(label);
    let done = on && (!open || ui.input(|input| input.key_pressed(egui::Key::Escape)));
    if done || (on && response.clicked()) {
        ui.data_mut(|data| data.remove::<Drawing>(drawing_id()));
    } else if open && response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        let drawing = Drawing { on: screen.attendee.clone(), line: None };
        ui.data_mut(|data| data.insert_temp(drawing_id(), drawing));
    }
}

/// Everyone and their screens. Gives the screen enlarged, if one is, and what
/// is drawn on it.
fn stage<'a>(ui: &mut Ui, going: &'a Going, rect: Rect, strokes: &mut Vec<(&'a Video, ink::Stroke)>) -> Option<&'a Video> {
    let person = |id: &str| going.people.iter().find(|person| person.id == id);
    let screens = going.videos.iter().filter(|video| video.screen);
    let shared = |video: &'a Video| {
        let person = person(&video.user)?;
        Some(Tile { person, video: Some(video), feed: Some(&video.feed), mirrored: false })
    };
    let mut tiles: Vec<Tile> = screens.filter_map(shared).collect();
    tiles.extend(going.people.iter().map(|person| {
        if person.id == going.own {
            return Tile { person, video: None, feed: going.camera.as_ref(), mirrored: true };
        }
        let camera = going.videos.iter().find(|video| !video.screen && video.user == person.id);
        Tile { person, video: camera, feed: camera.map(|video| &video.feed), mirrored: false }
    }));

    let focus: Focus = ui.data(|data| data.get_temp(focus_id())).unwrap_or_default();
    let screen = || tiles.iter().position(Tile::screen);
    let enlarged = match &focus {
        Focus::Auto => screen(),
        Focus::Nothing => None,
        // Whoever left, or stopped sharing.
        Focus::On(key) => tiles.iter().position(|tile| tile.key() == *key).or_else(screen),
    };
    let mut chosen = None;
    match enlarged {
        Some(large) => {
            let rest = tiles.len() > 1;
            let strip = if rest { STRIP.min(rect.width() / 3.0) } else { 0.0 };
            let main = rect.with_max_x(rect.right() - strip - if rest { GAP } else { 0.0 });
            let one = &tiles[large];
            let drawing = ui.data(|data| data.get_temp::<Drawing>(drawing_id()));
            let (response, picture) = tile(ui, going, one, main, true);
            match (drawing.filter(|drawing| drawing.on == one.key()), one.video) {
                (Some(drawing), Some(video)) => draw(ui, going, video, drawing, &response, picture, strokes),
                _ if response.clicked() => chosen = Some(Focus::Nothing),
                _ => {}
            }
            let side = UiBuilder::new().max_rect(rect.with_min_x(rect.right() - strip));
            ui.scope_builder(side, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = GAP;
                    for (_, small) in tiles.iter().enumerate().filter(|(at, _)| *at != large) {
                        let (_, rect) = ui.allocate_space(vec2(strip, strip / WIDE));
                        if tile(ui, going, small, rect, false).0.clicked() {
                            chosen = Some(Focus::On(small.key()));
                        }
                    }
                });
            });
        }
        None => {
            let (columns, size) = grid(tiles.len(), rect.size());
            let rows = tiles.len().div_ceil(columns);
            let height = rows as f32 * (size.y + GAP) - GAP;
            for (row, line) in tiles.chunks(columns).enumerate() {
                let width = line.len() as f32 * (size.x + GAP) - GAP;
                let corner = rect.center() - vec2(width, height) / 2.0;
                for (column, one) in line.iter().enumerate() {
                    let min = corner + vec2(column as f32 * (size.x + GAP), row as f32 * (size.y + GAP));
                    if tile(ui, going, one, Rect::from_min_size(min, size), false).0.clicked() {
                        chosen = Some(Focus::On(one.key()));
                    }
                }
            }
        }
    }
    if let Some(chosen) = chosen {
        ui.data_mut(|data| data.insert_temp(focus_id(), chosen));
    }
    enlarged.and_then(|large| tiles[large].video).filter(|video| video.screen)
}

/// Follows the pencil over the `picture` of a screen.
fn draw<'a>(
    ui: &Ui,
    going: &Going,
    video: &'a Video,
    mut drawing: Drawing,
    response: &Response,
    picture: Rect,
    strokes: &mut Vec<(&'a Video, ink::Stroke)>,
) {
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    let (at, down) = ui.input(|input| (input.pointer.interact_pos(), input.pointer.primary_down()));
    let inside = |at: egui::Pos2| ((at.clamp(picture.min, picture.max) - picture.min) / picture.size()).to_pos2();
    let begins = response.is_pointer_button_down_on() && at.is_some_and(|at| picture.contains(at));
    match (&mut drawing.line, at) {
        (None, Some(at)) if down && begins => {
            let (line, stroke) = Pencil::down(inside(at));
            drawing.line = Some(line);
            strokes.extend([(video, ink::Stroke::Hue(own_hue(&going.own))), (video, stroke)]);
        }
        (Some(line), Some(at)) if down => {
            // Not for each trembling of the hand.
            if (line.at() - inside(at)).length() * picture.width() > 3.0 {
                strokes.push((video, line.to(inside(at))));
            }
        }
        (Some(_), _) => {
            let last = drawing.line.take().map(Pencil::up);
            strokes.extend(last.into_iter().chain([ink::Stroke::End]).map(|stroke| (video, stroke)));
        }
        _ => {}
    }
    ui.data_mut(|data| data.insert_temp(drawing_id(), drawing));
}

/// The colour we draw in, as degrees around the wheel: always the same.
fn own_hue(user: &str) -> i32 {
    let mut hasher = std::hash::DefaultHasher::new();
    user.hash(&mut hasher);
    (hasher.finish() % 360) as i32
}

/// CSS's `hsl()`, which Slack's apps draw with.
fn hsl(hue: i32, saturation: f32, lightness: f32, alpha: f32) -> Color32 {
    let reach = saturation * lightness.min(1.0 - lightness);
    let channel = |offset: f32| {
        let turn = (offset + hue.rem_euclid(360) as f32 / 30.0) % 12.0;
        let level = lightness - reach * (turn - 3.0).min(9.0 - turn).clamp(-1.0, 1.0);
        (level * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(channel(0.0), channel(8.0), channel(4.0), (alpha * 255.0).round() as u8)
}

/// Shows what is drawn over the `picture` of a screen, and whose pencil is
/// where. Whether there is anything.
pub fn lines(ui: &Ui, going: &Going, ink: &Ink, picture: Rect, enlarged: bool) -> bool {
    let (lines, next) = ink.lines(Instant::now());
    let painter = ui.painter().with_clip_rect(picture.intersect(ui.clip_rect()));
    let place = |at: egui::Pos2| picture.min + at.to_vec2() * picture.size();
    for line in &lines {
        // As in Slack's apps, thinner as it goes.
        let width = (4.0 + 3.0 * line.strength) * if enlarged { 1.0 } else { 0.4 };
        let under = Stroke::new(width + 3.0, hsl(line.hue, 0.8, 0.5, 0.35 * line.strength));
        let over = Stroke::new(width, hsl(line.hue, 1.0, 0.75, line.strength));
        for stroke in [under, over] {
            for (at, curve) in line.curves.iter().enumerate() {
                let points = curve.map(place);
                if points[0] != points[3] {
                    let stroke = PathStroke::new(stroke.width, stroke.color);
                    painter.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
                }
                // Round where the pencil went down and where it came up.
                let ends = line.curves.get(at + 1).is_none_or(|next| next[0] != curve[3]);
                if points[0] == points[3] || ends {
                    painter.circle_filled(points[3], stroke.width / 2.0, stroke.color);
                }
            }
        }
        let own = line.user == going.own;
        if let Some(at) = line.pencil.filter(|_| enlarged && !own) {
            let name = going.people.iter().find(|person| person.id == line.user);
            let name = name.map_or(String::new(), |person| person.label.clone());
            let text = painter.layout_no_wrap(name, theme::bold(12.0), theme::MAIN_BG);
            let tag = Align2::LEFT_TOP.anchor_size(place(at) + vec2(10.0, 10.0), text.size() + vec2(12.0, 6.0));
            painter.rect_filled(tag, CornerRadius::same(5), hsl(line.hue, 1.0, 0.75, 1.0));
            painter.galley(tag.min + vec2(6.0, 3.0), text, theme::MAIN_BG);
        }
    }
    if let Some(next) = next {
        ui.ctx().request_repaint_after(next.max(std::time::Duration::from_millis(16)));
    }
    !lines.is_empty()
}

/// How many columns show `count` tiles the largest, and how large.
fn grid(count: usize, room: Vec2) -> (usize, Vec2) {
    let size = |columns: usize| {
        let rows = count.div_ceil(columns);
        let width = (room.x + GAP) / columns as f32 - GAP;
        let height = (room.y + GAP) / rows as f32 - GAP;
        let width = width.min(height * WIDE).max(1.0);
        vec2(width, width / WIDE)
    };
    let best = (1..=count.max(1)).max_by(|a, b| size(*a).x.total_cmp(&size(*b).x)).unwrap_or(1);
    (best, size(best))
}

/// Draws one. Gives where its picture is too.
fn tile(ui: &mut Ui, going: &Going, tile: &Tile, rect: Rect, enlarged: bool) -> (Response, Rect) {
    let person = tile.person;
    let round = CornerRadius::same(10);
    let picture = tile.feed.and_then(|feed| feed.picture(ui.ctx()));
    ui.painter().rect_filled(rect, round, theme::POPUP_BG);
    let label = if tile.screen() { format!("{}'s screen", person.label) } else { person.label.clone() };
    let mut shown = rect;
    match &picture {
        Some(picture) => {
            // A screen whole; a camera filling its tile, cut at the sides
            // or above and below.
            let size = picture.resolution_vec2();
            let (place, part) = if tile.screen() || enlarged {
                let scale = (rect.size() / size).min_elem();
                (Rect::from_center_size(rect.center(), size * scale), Vec2::splat(1.0))
            } else {
                let scale = (rect.size() / size).max_elem();
                (rect, rect.size() / (size * scale))
            };
            let part = if tile.mirrored { vec2(-part.x, part.y) } else { part };
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            egui::Image::new((picture.id(), size)).uv(uv).corner_radius(round).paint_at(ui, place);
            shown = place;
            if let Some(ink) = tile.video.and_then(|video| video.ink.as_ref()) {
                lines(ui, going, ink, place, enlarged);
            }
        }
        None if tile.screen() => {
            let text = format!("Loading {label}…");
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, theme::regular(14.0), theme::MUTED);
        }
        None => {
            let size = (rect.height() * 0.45).clamp(32.0, 128.0);
            let place = Rect::from_center_size(rect.center(), Vec2::splat(size));
            widgets::paint_avatar(ui, place, person.avatar.as_deref(), &person.id, &person.label, size / 6.0);
        }
    }
    if person.talking && !tile.screen() {
        ui.painter().rect_stroke(rect, round, Stroke::new(3.0, theme::PRESENCE), StrokeKind::Inside);
    }

    let muted = person.muted && !tile.screen();
    let icon = if muted { 18.0 } else { 0.0 };
    let room = rect.width() - 28.0 - icon;
    let mut text = egui::text::LayoutJob::simple_singleline(label.clone(), theme::regular(13.0), theme::TEXT_STRONG);
    text.wrap = egui::text::TextWrapping::truncate_at_width(room.max(20.0));
    let text = ui.painter().layout_job(text);
    let size = vec2(text.size().x + icon + 16.0, 24.0);
    let pill = Rect::from_min_size(pos2(rect.left() + 8.0, rect.bottom() - 32.0), size);
    ui.painter().rect_filled(pill, CornerRadius::same(6), Color32::from_black_alpha(170));
    if muted {
        widgets::paint_icon(ui, Icon::MicOff, pos2(pill.left() + 15.0, pill.center().y), 13.0, theme::TEXT_STRONG);
    }
    let at = pos2(pill.left() + 8.0 + icon, pill.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, theme::TEXT_STRONG);

    let what = if enlarged { "Back to everyone".to_owned() } else { format!("Enlarge {label}") };
    let response = ui.interact(rect, ui.scope_id().with(("huddle tile", tile.key())), Sense::click_and_drag());
    (widgets::named(response, &what).on_hover_cursor(CursorIcon::PointingHand), shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_those_of_css() {
        assert_eq!(hsl(0, 1.0, 0.5, 1.0), Color32::from_rgb(255, 0, 0));
        assert_eq!(hsl(120, 1.0, 0.75, 1.0), Color32::from_rgb(128, 255, 128));
        assert_eq!(hsl(210, 1.0, 0.5, 1.0), Color32::from_rgb(0, 128, 255));
        assert_eq!(hsl(-150, 1.0, 0.5, 1.0), hsl(210, 1.0, 0.5, 1.0));
    }

    #[test]
    fn tiles_fill_the_room_there_is() {
        let columns = |count, width, height| grid(count, vec2(width, height)).0;
        assert_eq!(columns(1, 900.0, 500.0), 1);
        assert_eq!(columns(2, 900.0, 500.0), 2);
        assert_eq!(columns(2, 400.0, 900.0), 1);
        assert_eq!(columns(4, 900.0, 500.0), 2);
        for count in 1..=50 {
            let room = vec2(900.0, 500.0);
            let (columns, size) = grid(count, room);
            let rows = count.div_ceil(columns);
            assert!(columns as f32 * (size.x + GAP) - GAP <= room.x + 0.1, "{count}");
            assert!(rows as f32 * (size.y + GAP) - GAP <= room.y + 0.1, "{count}");
        }
    }
}
