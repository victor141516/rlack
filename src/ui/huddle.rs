//! The huddle cards at the foot of the sidebar: the one you are in, with
//! who is there and its controls, and whoever is calling you.

use egui::{Align, CornerRadius, CursorIcon, Frame, Id, Layout, Popup, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::widgets;
use crate::app::{App, AppAction};
use crate::call::Sharing;
use crate::call::sound::Devices;
use crate::call::video::{Feed, Video};
use crate::capture::screen::{self, Source};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

pub enum HuddleAction {
    /// Shows its conversation.
    Show,
    Join,
    Mute(bool),
    Camera(bool),
    /// Shares it, or stops sharing.
    Share(Option<Source>),
    /// Opens its window, or closes it.
    Window(bool),
    Leave,
    Dismiss,
}

#[derive(PartialEq)]
pub struct Person {
    pub id: String,
    pub label: String,
    pub avatar: Option<String>,
    pub talking: bool,
    pub muted: bool,
}

/// The huddle you are in.
#[derive(PartialEq)]
pub struct Going {
    /// The workspace, by its place in the rail.
    pub at: usize,
    pub place: String,
    clock: Option<u64>,
    /// Your id, one of theirs.
    pub own: String,
    pub people: Vec<Person>,
    /// Cameras and shared screens.
    pub videos: Vec<Video>,
    /// Your own camera, while it is on.
    pub camera: Option<Feed>,
    pub sharing: Option<Sharing>,
    /// Whether it has its window open.
    window: bool,
    muted: bool,
    pub trouble: Option<String>,
    link: String,
}

/// What the cards say, whichever workspace is on screen.
pub enum Card {
    Going(Going),
    Invite { at: usize, channel: String, person: Person, place: Option<String> },
}

fn place(ws: &Workspace, channel: &str) -> String {
    match ws.conversation(channel) {
        Some(conversation) if conversation.is_channel() => format!("#{}", conversation.name),
        Some(conversation) => ws.title(conversation),
        None => "Huddle".to_owned(),
    }
}

fn person(ws: &Workspace, id: &str) -> Person {
    let avatar = ws.user(id).and_then(|user| user.avatar.clone());
    Person { id: id.to_owned(), label: ws.user_label(id), avatar, talking: false, muted: false }
}

impl Card {
    pub fn all(app: &App) -> Vec<Self> {
        let mut cards = Vec::new();
        for (at, ws) in app.workspaces.iter().enumerate() {
            if let Some(invite) = ws.invite() {
                let place = Some(place(ws, &invite.channel)).filter(|place| place.starts_with('#'));
                cards.push(Card::Invite { at, channel: invite.channel.clone(), person: person(ws, &invite.from), place });
            }
            cards.extend(Going::of(at, ws).map(Card::Going));
        }
        cards
    }
}

impl Going {
    /// The one a workspace is in.
    pub fn of(at: usize, ws: &Workspace) -> Option<Self> {
        let going = ws.going()?;
        let state = going.state.as_ref();
        let mut there = ws.huddle(&going.channel).map(|huddle| huddle.participants.clone()).unwrap_or_default();
        if !there.contains(&ws.self_id) {
            there.insert(0, ws.self_id.clone());
        }
        let people = there.iter().map(|id| {
            let own = *id == ws.self_id;
            Person {
                talking: state.is_some_and(|state| if own { state.self_talking } else { state.talking.contains(id) }),
                muted: if own { going.muted } else { state.is_some_and(|state| state.silent.contains(id)) },
                ..person(ws, id)
            }
        });
        Some(Self {
            at,
            place: place(ws, &going.channel),
            clock: going.since.filter(|_| state.is_some()).map(|since| since.elapsed().as_secs()),
            own: ws.self_id.clone(),
            people: people.collect(),
            videos: state.map(|state| state.videos.clone()).unwrap_or_default(),
            camera: state.and_then(|state| state.camera.clone()),
            sharing: state.and_then(|state| state.sharing.clone()),
            window: ws.huddle_window(),
            muted: going.muted,
            trouble: state.and_then(|state| state.trouble.clone()),
            link: ws.huddle_link(&going.channel),
        })
    }

    pub fn clock(&self) -> String {
        match self.clock {
            Some(clock) => super::player::clock(clock as f64),
            None => "Joining…".to_owned(),
        }
    }
}

/// The cards, over the foot of `ui`; what is above them gets the rest.
pub fn show(ui: &mut Ui, cards: &[Card], actions: &mut Vec<AppAction>) {
    if cards.is_empty() {
        return;
    }
    egui::Panel::bottom("huddles").frame(Frame::NONE.inner_margin(8.0)).show_separator_line(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        for card in cards {
            Frame::new()
                .fill(theme::POPUP_BG)
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(396.0));
                    match card {
                        Card::Going(card) => going(ui, card, actions),
                        Card::Invite { .. } => invite(ui, card, actions),
                    }
                });
        }
    });
}

fn invite(ui: &mut Ui, card: &Card, actions: &mut Vec<AppAction>) {
    let Card::Invite { at, channel, person, place } = card else { return };
    ui.horizontal(|ui| {
        widgets::avatar(ui, person.avatar.as_deref(), &person.id, &person.label, 36.0, 6.0);
        let what = place.as_ref().map_or("a huddle".to_owned(), |place| format!("a huddle in {place}"));
        let text = format!("{} is inviting you to {what}", person.label);
        ui.add(egui::Label::new(egui::RichText::new(text).font(theme::regular(14.0)).color(theme::TEXT)).wrap());
    });
    ui.horizontal(|ui| {
        if widgets::primary_button(ui, "Join", theme::SEND, true).clicked() {
            actions.push(AppAction::Huddle(*at, channel.clone(), HuddleAction::Join));
        }
        if widgets::outline_button(ui, "Dismiss").clicked() {
            actions.push(AppAction::Huddle(*at, channel.clone(), HuddleAction::Dismiss));
        }
    });
}

fn going(ui: &mut Ui, card: &Going, actions: &mut Vec<AppAction>) {
    let mut chosen = None;
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        widgets::paint_icon(ui, Icon::Headphones, icon.center(), 16.0, theme::PRESENCE);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(egui::RichText::new(card.clock()).font(theme::regular(13.0)).color(theme::MUTED));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let title = egui::RichText::new(&card.place).font(theme::bold(14.0)).color(theme::TEXT_STRONG);
                let title = ui.add(egui::Label::new(title).truncate().selectable(false).sense(Sense::click()));
                if title.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    chosen = Some(HuddleAction::Show);
                }
            });
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for person in &card.people {
            tile(ui, person);
        }
    });
    if !card.window {
        for video in card.videos.iter().filter(|video| video.screen) {
            let Some(person) = card.people.iter().find(|person| person.id == video.user) else { continue };
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::outline_button(ui, "Watch").clicked() {
                        chosen = Some(HuddleAction::Window(true));
                    }
                    let text = format!("{} is sharing", person.label);
                    let text = egui::RichText::new(text).font(theme::regular(13.0)).color(theme::TEXT);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(text).truncate().selectable(false));
                    });
                });
            });
        }
    }
    if let Some(sharing) = &card.sharing {
        let text = egui::RichText::new(sharing.label()).font(theme::regular(13.0)).color(theme::TEXT);
        ui.add(egui::Label::new(text).truncate().selectable(false));
    }
    if let Some(trouble) = &card.trouble {
        ui.add(egui::Label::new(egui::RichText::new(trouble).font(theme::regular(13.0)).color(theme::DANGER)).wrap());
    }
    controls(ui, card, false, actions, |_| {});
    actions.extend(chosen.map(|action| AppAction::Huddle(card.at, String::new(), action)));
}

/// Mute, the devices, the huddle's window unless this is it (`own`), and
/// hanging up, in a row after `first`.
pub fn controls(ui: &mut Ui, card: &Going, own: bool, actions: &mut Vec<AppAction>, first: impl FnOnce(&mut Ui)) {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        first(ui);
        let (icon, label) =
            if card.muted { (Icon::MicOff, "Unmute your microphone") } else { (Icon::Mic, "Mute your microphone") };
        let fill = if card.muted { theme::DANGER } else { theme::REACTION_BG };
        if switch(ui, icon, label, fill) {
            chosen = Some(HuddleAction::Mute(!card.muted));
        }
        let filming = card.camera.is_some();
        let (icon, label, fill) = if filming {
            (Icon::Video, "Turn off your camera", theme::SEND)
        } else {
            (Icon::VideoOff, "Turn on your camera", theme::REACTION_BG)
        };
        if switch(ui, icon, label, fill) {
            chosen = Some(HuddleAction::Camera(!filming));
        }
        if card.sharing.is_some() {
            if switch(ui, Icon::ShareScreen, "Stop sharing your screen", theme::SEND) {
                chosen = Some(HuddleAction::Share(None));
            }
        } else if screen::POSSIBLE && switch(ui, Icon::ShareScreen, "Share your screen", theme::REACTION_BG) {
            super::share::open(ui.ctx(), own);
        }
        let label = "Microphone, speaker and camera";
        let more = widgets::icon_button(ui, Icon::Settings, 17.0, 30.0, theme::MUTED, label);
        let menu = Popup::menu(&more).width(380.0).show(|ui| devices_menu(ui, more.id, &card.link));
        actions.extend(menu.and_then(|menu| menu.inner));
        if !own {
            let label = if card.window {
                "Go to its window"
            } else {
                "Open its window, with cameras and shared screens"
            };
            if widgets::icon_button(ui, Icon::Enlarge, 16.0, 30.0, theme::MUTED, label).clicked() {
                chosen = Some(HuddleAction::Window(true));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::primary_button(ui, "Leave", theme::DANGER, true).clicked() {
                chosen = Some(HuddleAction::Leave);
            }
        });
    });
    let shared = super::share::show(ui.ctx(), own).map(|source| HuddleAction::Share(Some(source)));
    actions.extend(chosen.or(shared).map(|action| AppAction::Huddle(card.at, String::new(), action)));
}

/// A button that shows how things are on `fill`. Whether it was clicked.
fn switch(ui: &mut Ui, icon: Icon, label: &str, fill: egui::Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(36.0, 30.0), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    widgets::paint_icon(ui, icon, rect.center(), 17.0, theme::TEXT_STRONG);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label).clicked()
}

/// Someone there: ringed while they talk, marked while muted.
fn tile(ui: &mut Ui, person: &Person) {
    let response = widgets::avatar(ui, person.avatar.as_deref(), &person.id, &person.label, 36.0, 6.0);
    let rect = response.rect;
    if person.talking {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(7),
            Stroke::new(2.0, theme::PRESENCE),
            StrokeKind::Outside,
        );
    }
    if person.muted {
        let badge = Rect::from_center_size(pos2(rect.right() - 5.0, rect.bottom() - 5.0), Vec2::splat(16.0));
        ui.painter().circle_filled(badge.center(), 8.0, theme::POPUP_BG);
        widgets::paint_icon(ui, Icon::MicOff, badge.center(), 11.0, theme::TEXT_STRONG);
    }
    let label = if person.muted { format!("{} (muted)", person.label) } else { person.label.clone() };
    response.on_hover_text(label);
}

/// The devices to talk, to listen and to be seen with. Looking for them takes
/// a moment, so it is done once each time the menu opens.
fn devices_menu(ui: &mut Ui, id: Id, link: &str) -> Option<AppAction> {
    type Found = (Vec<String>, Vec<String>, Vec<String>, Devices);
    let key = id.with("devices");
    let frame = ui.ctx().cumulative_pass_nr();
    let known: Option<(u64, Found)> = ui.data(|data| data.get_temp(key));
    let found = match known {
        Some((last, found)) if last + 2 >= frame => found,
        _ => {
            let (microphones, speakers) = crate::call::sound::devices();
            let cameras = crate::capture::camera::cameras();
            (microphones, speakers, cameras, crate::settings::load().huddles)
        }
    };
    let (microphones, speakers, cameras, mut chosen) = found.clone();
    ui.data_mut(|data| data.insert_temp(key, (frame, found)));

    ui.spacing_mut().item_spacing.y = 0.0;
    let mut picked = None;
    let list = |ui: &mut Ui, title: &str, names: &[String], chosen: &Option<String>| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(egui::RichText::new(title).font(theme::regular(13.0)).color(theme::MUTED));
        });
        let mut choice = None;
        let system = std::iter::once((None, "System's choice"));
        for (name, label) in system.chain(names.iter().map(|name| (Some(name.clone()), name.as_str()))) {
            let row = widgets::menu_item(ui, label, "", theme::TEXT);
            if name == *chosen {
                let check = pos2(row.rect.right() - 24.0, row.rect.center().y);
                widgets::paint_icon(ui, Icon::Check, check, 16.0, theme::TEXT);
            }
            if row.clicked() {
                choice = Some(name);
            }
        }
        choice
    };
    if let Some(name) = list(ui, "Microphone", &microphones, &chosen.microphone) {
        chosen.microphone = name;
        picked = Some(AppAction::HuddleDevices(chosen.clone()));
    }
    if let Some(name) = list(ui, "Speaker", &speakers, &chosen.speaker) {
        chosen.speaker = name;
        picked = Some(AppAction::HuddleDevices(chosen.clone()));
    }
    if !cameras.is_empty()
        && let Some(name) = list(ui, "Camera", &cameras, &chosen.camera)
    {
        chosen.camera = name;
        picked = Some(AppAction::HuddleDevices(chosen));
    }
    ui.add_space(6.0);
    let why = if screen::POSSIBLE { "" } else { "to share your screen" };
    if widgets::menu_item(ui, "Open in the browser", why, theme::TEXT).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(link));
    }
    if picked.is_some() {
        ui.data_mut(|data| data.remove::<(u64, Found)>(key));
    }
    picked
}
