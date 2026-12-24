//! Choosing what to share in a huddle: one of the screens, or a window.

use std::sync::{Arc, Mutex, Weak};

use egui::{Align, Color32, CornerRadius, CursorIcon, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::widgets;
use crate::capture::screen::{self, Source};
use crate::capture::{self, Scaler};
use crate::theme;

const COLUMNS: usize = 3;
const GAP: f32 = 12.0;
/// How large a picture shows.
const PICTURE: Vec2 = vec2(200.0, 113.0);
/// Its pixels, for the sharpest displays.
const LARGEST: (usize, usize) = (400, 226);

/// What there is to share, as it is found.
#[derive(Default)]
struct Found {
    choices: Vec<Choice>,
    /// Nothing more is coming.
    done: bool,
    trouble: Option<String>,
}

#[derive(Clone)]
struct Choice {
    /// Its place among the rest.
    at: usize,
    source: Source,
    picture: egui::TextureHandle,
}

#[derive(Clone, Default)]
struct Picker(Arc<Mutex<Found>>);

/// Looks for what there is until the picker is closed.
fn look(found: &Weak<Mutex<Found>>, ctx: &egui::Context) {
    let sources = screen::sources();
    let change = |change: &mut dyn FnMut(&mut Found)| {
        let there = found.upgrade();
        if let Some(found) = &there {
            change(&mut found.lock().expect("share picker"));
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            ctx.request_repaint_of(crate::call::window());
        }
        there.is_some()
    };
    let sources = match sources {
        Ok(sources) => sources,
        Err(error) => {
            log::warn!("sharing: {error:#}");
            change(&mut |found| found.trouble = Some(format!("{error:#}")));
            return;
        }
    };
    // Windows take their time to be captured the first time.
    let next = Mutex::new(sources.into_iter().enumerate());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut scaler = Scaler::default();
                loop {
                    let Some((at, source)) = next.lock().expect("sources").next() else { return };
                    // Those that can't be seen can't be shown either.
                    let picture = source.glimpse().and_then(|picture| {
                        let (small, size) = scaler.scale(&picture, LARGEST).ok()?;
                        let image = capture::image(small, size);
                        Some(ctx.load_texture(format!("share {at}"), image, egui::TextureOptions::LINEAR))
                    });
                    let choice = picture.map(|picture| Choice { at, source, picture });
                    let there = change(&mut |found| {
                        if let Some(choice) = choice.clone() {
                            let place = found.choices.partition_point(|before| before.at < at);
                            found.choices.insert(place, choice);
                        }
                    });
                    if !there {
                        return;
                    }
                }
            });
        }
    });
    change(&mut |found| found.done = true);
}

fn id(own: bool) -> Id {
    Id::unique(("share picker", own))
}

/// Opens the picker, in the huddle's `own` window or in the main one.
pub fn open(ctx: &egui::Context, own: bool) {
    let picker = Picker::default();
    let (found, there) = (Arc::downgrade(&picker.0), ctx.clone());
    let looking = std::thread::Builder::new().name("share-picker".to_owned()).spawn(move || look(&found, &there));
    if let Err(error) = looking {
        log::error!("sharing: {error}");
    }
    ctx.data_mut(|data| data.insert_temp(id(own), picker));
}

/// Shows the picker if it is open. Gives what was chosen.
pub fn show(ctx: &egui::Context, own: bool) -> Option<Source> {
    let picker = ctx.data(|data| data.get_temp::<Picker>(id(own)))?;
    let modal = egui::Modal::new(id(own).with("dialog")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(COLUMNS as f32 * (PICTURE.x + GAP) - GAP);
        let close = widgets::dialog_title(ui, "Share your screen", |_| {});
        ui.add_space(12.0);
        let found = picker.0.lock().expect("share picker");
        let height = (ui.ctx().content_rect().height() - 160.0).clamp(160.0, 520.0);
        let chosen = egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| choices(ui, &found)).inner;
        (close, chosen)
    });
    let dismissed = modal.should_close();
    let (close, chosen) = modal.inner;
    if close || chosen.is_some() || dismissed {
        ctx.data_mut(|data| data.remove::<Picker>(id(own)));
    }
    chosen
}

fn choices(ui: &mut Ui, found: &Found) -> Option<Source> {
    let mut chosen = None;
    let (windows, screens): (Vec<_>, Vec<_>) = found.choices.iter().partition(|choice| choice.source.app.is_some());
    for (title, group) in [("Screens", screens), ("Windows", windows)] {
        if group.is_empty() {
            continue;
        }
        widgets::field_label(ui, title);
        for line in group.chunks(COLUMNS) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for choice in line {
                    if one(ui, choice) {
                        chosen = Some(choice.source.clone());
                    }
                }
            });
            ui.add_space(8.0);
        }
        ui.add_space(8.0);
    }
    let note = match &found.trouble {
        Some(trouble) => trouble,
        None if found.done && found.choices.is_empty() => "There is nothing to share",
        None if !found.done => "Looking for screens and windows…",
        None => return chosen,
    };
    let colour = if found.trouble.is_some() { theme::DANGER } else { theme::MUTED };
    ui.add(egui::Label::new(egui::RichText::new(note).font(theme::regular(14.0)).color(colour)).wrap());
    chosen
}

/// A screen or a window as it looks, and its name. Whether it was clicked.
fn one(ui: &mut Ui, choice: &Choice) -> bool {
    let source = &choice.source;
    let label = match &source.app {
        Some(app) => format!("{app}: {}", source.name),
        None => source.name.clone(),
    };
    let (rect, response) = ui.allocate_exact_size(PICTURE + vec2(0.0, 26.0), Sense::click());
    let response = widgets::named(response, &format!("Share {label}")).on_hover_text(&label);
    let place = rect.with_max_y(rect.top() + PICTURE.y);
    let round = CornerRadius::same(6);
    ui.painter().rect_filled(place, round, theme::MAIN_BG);
    let size = choice.picture.resolution_vec2();
    let size = size * (place.size() / size).min_elem();
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(choice.picture.id(), Rect::from_center_size(place.center(), size), whole, Color32::WHITE);
    let edge = if response.hovered() || response.has_focus() {
        Stroke::new(2.0, theme::LINK)
    } else {
        Stroke::new(1.0, theme::BORDER)
    };
    ui.painter().rect_stroke(place, round, edge, StrokeKind::Inside);
    let under = egui::UiBuilder::new().max_rect(rect.with_min_y(place.bottom() + 4.0));
    ui.scope_builder(under.layout(Layout::left_to_right(Align::Center)), |ui| {
        let name = egui::RichText::new(&source.name).font(theme::regular(13.0)).color(theme::TEXT);
        ui.add(egui::Label::new(name).truncate().selectable(false));
    });
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
