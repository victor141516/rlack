//! The forms apps open over the window (Slack's modals and older dialogs),
//! and the confirmation some of their buttons ask for.

use std::collections::HashMap;

use egui::{Align, Context, Id, Key, Layout, Modifiers, vec2};

use super::message::target_action;
use super::text::{self, Base};
use super::view::ViewState;
use super::{Action, controls, widgets};
use crate::blockkit::{ButtonStyle, Kind, View};
use crate::richtext::Block;
use crate::theme;
use crate::workspace::Workspace;

const WIDTH: f32 = 520.0;
/// The window's height left around a form, its title and its buttons.
const AROUND: f32 = 230.0;

pub fn show(ctx: &Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    form(ctx, ws, view, actions);
    confirm(ctx, ws, view, actions);
}

/// The form on top of those open.
fn form(ctx: &Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let stacked = view.forms.len() > 1;
    let asking = view.confirm_use.is_some();
    let Some(form) = view.forms.last_mut() else { return };
    let mut close = false;
    let mut cancel = false;
    let mut submit = false;
    let modal = egui::Modal::new(Id::unique(("app-form", &form.view.id))).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(WIDTH);
        close = widgets::dialog_title(ui, &form.view.title, |ui| {
            if form.busy {
                ui.add(egui::Spinner::new().size(18.0).color(theme::MUTED));
            }
        });
        ui.add_space(12.0);
        if let Some(error) = &form.error {
            ui.label(egui::RichText::new(error).font(theme::regular(14.0)).color(theme::DANGER));
            ui.add_space(12.0);
        }
        egui::ScrollArea::vertical()
            .id_salt(&form.view.id)
            .max_height((ui.ctx().content_rect().height() - AROUND).max(160.0))
            .show(ui, |ui| {
                // Clear of the scroll bar.
                ui.set_width(WIDTH - 24.0);
                ui.add_enabled_ui(!form.busy, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    blocks(ui, ws, &form.view, &form.errors, &mut form.reveal, actions);
                });
            });
        ui.add_space(6.0);
        // No taller than its buttons, for the dialog to shrink with a form
        // that got shorter.
        let row = vec2(ui.available_width(), 30.0);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if let Some(label) = &form.view.submit {
                submit = widgets::primary_button(ui, label, theme::SEND, !form.busy).clicked();
            }
            cancel = widgets::outline_button(ui, &form.view.close).clicked();
        });
    });
    let sent = !asking && ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Enter));
    if form.view.submit.is_some() && (submit || sent) {
        actions.push(Action::SubmitForm(form.view.id.clone()));
    }
    // A click beside the form doesn't throw away what is in it; Esc closes
    // it only while there is nothing to lose.
    let escape = modal.should_close() && !modal.backdrop_response.clicked();
    let untouched = || {
        form.view.inputs().all(|input| {
            let element = &input.element;
            let key = crate::blockkit::element_key(&form.view.origin, element);
            controls::field(ctx, &form.view.origin, element) == element.initial
                && (element.kind != Kind::Files || ws.staged.get(&key).is_none_or(Vec::is_empty))
        })
    };
    if close {
        actions.push(Action::CloseForm { all: true });
    } else if cancel || (escape && !asking && untouched()) {
        actions.push(Action::CloseForm { all: !stacked });
    }
}

/// What an app put in a form or in its Home, fields and all, with what is
/// wrong in them; the first of those is scrolled to on `reveal`.
pub fn blocks(
    ui: &mut egui::Ui,
    ws: &Workspace,
    view: &View,
    errors: &HashMap<String, String>,
    reveal: &mut bool,
    actions: &mut Vec<Action>,
) {
    for block in &view.blocks {
        let base = Base { origin: Some(&view.origin), ..Base::BODY };
        let target = match block {
            Block::Input(input) => {
                let error = errors.get(&input.element.block_id).map(String::as_str);
                let top = ui.cursor();
                let target = controls::input(ui, ws, input, base.origin, error);
                if error.is_some() && std::mem::take(reveal) {
                    ui.scroll_to_rect(top.with_max_y(ui.cursor().top()), Some(Align::Center));
                }
                target
            }
            block => text::blocks(ui, ws, std::slice::from_ref(block), base),
        };
        actions.extend(target.map(target_action));
        ui.add_space(18.0);
    }
}

/// "Are you sure?", in the app's words, before one of its buttons acts.
fn confirm(ctx: &Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(interaction) = &view.confirm_use else { return };
    let Some(confirm) = &interaction.element.confirm else { return };
    let mut answer = None;
    let modal = egui::Modal::new(Id::unique("confirm-use")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(400.0);
        if widgets::dialog_title(ui, &confirm.title, |_| {}) {
            answer = Some(false);
        }
        ui.add_space(8.0);
        actions.extend(text::blocks(ui, ws, &confirm.text, Base::BODY).map(target_action));
        ui.add_space(20.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let danger = confirm.danger
                || matches!(interaction.element.kind, Kind::Button { style: ButtonStyle::Danger, .. });
            let fill = if danger { theme::DANGER } else { theme::SEND };
            if widgets::primary_button(ui, &confirm.yes, fill, true).clicked() {
                answer = Some(true);
            }
            if widgets::outline_button(ui, &confirm.no).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() {
        answer = answer.or(Some(false));
    }
    match answer {
        Some(true) => actions.extend(view.confirm_use.take().map(|interaction| Action::Confirmed(Box::new(interaction)))),
        Some(false) => {
            // A menu goes back to how it was.
            if let Some(interaction) = view.confirm_use.take() {
                controls::forget(ctx, &interaction.origin, &interaction.element);
            }
        }
        None => {}
    }
}
