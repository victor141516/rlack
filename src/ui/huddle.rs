//! The huddle cards at the foot of the sidebar: the one you are in, with
//! who is there and its controls, and whoever is calling you.

use egui::{Align, CornerRadius, CursorIcon, Frame, Id, Layout, Popup, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::widgets;
use crate::app::{App, AppAction};
use crate::call::sound::Devices;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

pub enum HuddleAction {
    /// Shows its conversation.
    Show,
    Join,
    Mute(bool),
    Leave,
    Dismiss,
}

pub struct Person {
    id: String,
    label: String,
    avatar: Option<String>,
    talking: bool,
    muted: bool,
}

/// What the cards say, whichever workspace is on screen.
pub enum Card {
    Going {
        /// The workspace, by its place in the rail.
        at: usize,
        place: String,
        clock: Option<u64>,
        people: Vec<Person>,
        muted: bool,
        trouble: Option<String>,
        link: String,
    },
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
            let Some(going) = ws.going() else { continue };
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
            cards.push(Card::Going {
                at,
                place: place(ws, &going.channel),
                clock: going.since.filter(|_| state.is_some()).map(|since| since.elapsed().as_secs()),
                people: people.collect(),
                muted: going.muted,
                trouble: state.and_then(|state| state.trouble.clone()),
                link: ws.huddle_link(&going.channel),
            });
        }
        cards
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
                        Card::Going { .. } => going(ui, card, actions),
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

fn going(ui: &mut Ui, card: &Card, actions: &mut Vec<AppAction>) {
    let Card::Going { at, place, clock, people, muted, trouble, link } = card else { return };
    let mut chosen = None;
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        widgets::paint_icon(ui, Icon::Headphones, icon.center(), 16.0, theme::PRESENCE);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let clock = match clock {
                Some(clock) => super::player::clock(*clock as f64),
                None => "Joining…".to_owned(),
            };
            ui.label(egui::RichText::new(clock).font(theme::regular(13.0)).color(theme::MUTED));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let title = egui::RichText::new(place).font(theme::bold(14.0)).color(theme::TEXT_STRONG);
                let title = ui.add(egui::Label::new(title).truncate().selectable(false).sense(Sense::click()));
                if title.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    chosen = Some(HuddleAction::Show);
                }
            });
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for person in people {
            tile(ui, person);
        }
    });
    if let Some(trouble) = trouble {
        ui.add(egui::Label::new(egui::RichText::new(trouble).font(theme::regular(13.0)).color(theme::DANGER)).wrap());
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (icon, label) =
            if *muted { (Icon::MicOff, "Unmute your microphone") } else { (Icon::Mic, "Mute your microphone") };
        let (rect, response) = ui.allocate_exact_size(vec2(36.0, 30.0), Sense::click());
        ui.painter().rect_filled(rect, CornerRadius::same(6), if *muted { theme::DANGER } else { theme::REACTION_BG });
        widgets::paint_icon(ui, icon, rect.center(), 17.0, theme::TEXT_STRONG);
        if widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label).clicked() {
            chosen = Some(HuddleAction::Mute(!muted));
        }
        let more = widgets::icon_button(ui, Icon::Settings, 17.0, 30.0, theme::MUTED, "Microphone and speaker");
        let menu = Popup::menu(&more).width(380.0).show(|ui| devices_menu(ui, more.id, link));
        actions.extend(menu.and_then(|menu| menu.inner));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::primary_button(ui, "Leave", theme::DANGER, true).clicked() {
                chosen = Some(HuddleAction::Leave);
            }
        });
    });
    actions.extend(chosen.map(|action| AppAction::Huddle(*at, String::new(), action)));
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

/// The devices to talk and to listen with. Looking for them takes a moment,
/// so it is done once each time the menu opens.
fn devices_menu(ui: &mut Ui, id: Id, link: &str) -> Option<AppAction> {
    type Found = (Vec<String>, Vec<String>, Devices);
    let key = id.with("devices");
    let frame = ui.ctx().cumulative_pass_nr();
    let known: Option<(u64, Found)> = ui.data(|data| data.get_temp(key));
    let found = match known {
        Some((last, found)) if last + 2 >= frame => found,
        _ => {
            let (microphones, speakers) = crate::call::sound::devices();
            (microphones, speakers, crate::settings::load().huddles)
        }
    };
    let (microphones, speakers, mut chosen) = found.clone();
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
        picked = Some(AppAction::HuddleDevices(chosen));
    }
    ui.add_space(6.0);
    if widgets::menu_item(ui, "Open in the browser", "camera, shared screens", theme::TEXT).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(link));
    }
    if picked.is_some() {
        ui.data_mut(|data| data.remove::<(u64, Found)>(key));
    }
    picked
}
