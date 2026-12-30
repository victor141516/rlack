//! In place of the composer where you can't write: why, and the buttons of
//! the channel's workflows, whose forms post for you.

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::{Action, widgets};
use crate::posting::Trigger;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const HELP: &str = "https://slack.com/help/articles/360004635551";
const BUTTON: f32 = 32.0;
/// The widest a workflow's name gets before it is cut.
const NAME: f32 = 260.0;

pub fn bar(ui: &mut Ui, ws: &Workspace, channel: &str, thread: bool, margin: i8, actions: &mut Vec<Action>) {
    // Slack offers the workflows only beside the channel's own messages.
    let offered = ws.conversation(channel).filter(|_| !thread).map_or(&[][..], |c| &c.posting.workflows);
    let shown: Vec<(&str, &Trigger)> = offered
        .iter()
        .filter_map(|workflow| Some((workflow.title.as_str(), ws.triggers.get(&workflow.trigger)?)))
        .filter(|(_, trigger)| **trigger != Trigger::Gone)
        .collect();
    Frame::new()
        .fill(theme::COMPOSER_BG)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .outer_margin(Margin { left: margin, right: margin, top: 4, bottom: 20 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if shown.is_empty() {
                ui.vertical_centered(|ui| why(ui, actions));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for &(title, trigger) in &shown {
                    let url = match trigger {
                        Trigger::Ready(url) if !ws.apps.acting.contains(url) => Some(url),
                        _ => None,
                    };
                    let response = button(ui, title, shown.len() == 1, url.is_some());
                    match url {
                        Some(url) if response.clicked() => {
                            actions.push(Action::StartWorkflow { channel: channel.to_owned(), url: url.clone() });
                        }
                        None if *trigger == Trigger::Denied => {
                            response.on_hover_text("You don't have access to this workflow");
                        }
                        _ => {}
                    }
                }
                // At the right of what is left of the line, or below.
                let room = ui.available_size_before_wrap().x;
                if room >= why_width(ui) {
                    ui.allocate_ui_with_layout(vec2(room, BUTTON), Layout::right_to_left(Align::Center), |ui| {
                        why(ui, actions);
                    });
                } else {
                    ui.end_row();
                    why(ui, actions);
                }
            });
        });
}

fn why_text() -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |color| egui::TextFormat::simple(theme::regular(14.0), color);
    job.append("Only certain people can post in this channel. ", 0.0, format(theme::MUTED));
    job.append("Learn more", 0.0, format(theme::LINK));
    job
}

fn why_width(ui: &Ui) -> f32 {
    ui.painter().layout_job(why_text()).size().x
}

fn why(ui: &mut Ui, actions: &mut Vec<Action>) {
    let response = ui.add(egui::Label::new(why_text()).sense(Sense::click()));
    if widgets::named(response, "Learn more about who can post")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenUrl(HELP.to_owned()));
    }
}

/// A workflow's button: filled when it is the only one.
fn button(ui: &mut Ui, title: &str, filled: bool, enabled: bool) -> Response {
    let color = if filled { Color32::WHITE } else { theme::TEXT_STRONG };
    let color = if enabled { color } else { color.gamma_multiply(0.5) };
    let mut job = LayoutJob::simple_singleline(title.to_owned(), theme::bold(14.0), color);
    job.wrap = TextWrapping::truncate_at_width(NAME);
    let galley = ui.painter().layout_job(job);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 44.0, BUTTON), sense);
    let hovered = enabled && response.hovered();
    let (fill, stroke) = if filled {
        let fill = if hovered { widgets::brighten(theme::SEND) } else { theme::SEND };
        (if enabled { fill } else { fill.gamma_multiply(0.45) }, Stroke::NONE)
    } else {
        let fill = if hovered { Color32::from_white_alpha(14) } else { Color32::TRANSPARENT };
        (fill, Stroke::new(1.0, theme::BORDER))
    };
    ui.painter().rect(rect, CornerRadius::same(6), fill, stroke, StrokeKind::Inside);
    widgets::paint_icon(ui, Icon::Play, pos2(rect.left() + 18.0, rect.center().y), 15.0, color);
    ui.painter().galley(pos2(rect.left() + 32.0, rect.center().y - galley.size().y / 2.0), galley, color);
    let response = widgets::named(response, title);
    if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response }
}
