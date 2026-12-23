//! Schedule a message for later: the menu beside the send button, and the
//! dialog for a time of your own.

use chrono::Local;
use egui::{Align, Id, Layout, Ui};

use super::view::{ScheduleForm, ViewState};
use super::{Action, controls, message, widgets};
use crate::blockkit::Field;
use crate::theme;
use crate::workspace::{Workspace, schedule::refusal};

/// What the schedule menu picked.
pub enum Pick {
    At(i64),
    Custom,
}

/// The schedule menu's entries.
pub fn menu(ui: &mut Ui) -> Option<Pick> {
    let mut picked = None;
    ui.set_width(240.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(egui::RichText::new("Schedule message").font(theme::regular(13.0)).color(theme::MUTED));
    });
    ui.add_space(4.0);
    let mut last = 0;
    for (label, at) in &message::reminder_times(Local::now())[3..] {
        // On a Sunday, tomorrow is Monday.
        if *at != last && widgets::menu_item(ui, label, "", theme::TEXT).clicked() {
            picked = Some(Pick::At(*at));
        }
        last = *at;
    }
    if widgets::menu_item(ui, "Custom time", "", theme::TEXT).clicked() {
        picked = Some(Pick::Custom);
    }
    picked
}

impl ScheduleForm {
    /// Starts on `at`, or on tomorrow morning.
    pub fn new(what: super::view::Scheduling, at: Option<f64>) -> Self {
        let at = at.unwrap_or_else(|| message::reminder_times(Local::now())[3].1 as f64);
        Self { what, when: Field::at(widgets::local(at)) }
    }
}

/// The dialog, while it is open.
pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    use super::view::Scheduling;
    let Some(form) = &mut view.schedule else { return };
    let title = match form.what {
        Scheduling::Composer { .. } => "Schedule message",
        Scheduling::Again(_) => "Reschedule message",
    };
    let modal = egui::Modal::new(Id::unique("schedule-message")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(420.0);
        let mut close = widgets::dialog_title(ui, title, |_| {});
        ui.add_space(18.0);
        controls::moment(ui, ws, "schedule-at", &mut form.when, 420.0);
        ui.add_space(8.0);
        let at = form.when.moment();
        let refused = at.and_then(refusal);
        let (note, color) = match (at, refused) {
            (_, Some(refused)) => (refused.to_owned(), theme::DANGER),
            (Some(at), None) => (format!("Sends {}", widgets::when_label(at as f64)), theme::MUTED),
            (None, None) => ("Pick a date and a time.".to_owned(), theme::MUTED),
        };
        ui.label(egui::RichText::new(note).font(theme::regular(13.0)).color(color));
        ui.add_space(20.0);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            let ready = at.filter(|_| refused.is_none());
            if widgets::primary_button(ui, "Schedule Message", theme::SEND, ready.is_some()).clicked()
                && let Some(at) = ready
            {
                actions.push(match &form.what {
                    Scheduling::Composer { channel, thread_ts } => {
                        Action::Schedule { channel: channel.clone(), thread_ts: thread_ts.clone(), at }
                    }
                    Scheduling::Again(id) => Action::Reschedule { id: id.clone(), at },
                });
                close = true;
            }
            ui.add_space(8.0);
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
        close
    });
    if modal.inner || modal.should_close() {
        view.schedule = None;
    }
}
