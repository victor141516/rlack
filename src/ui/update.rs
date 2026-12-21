//! The dialog offering a newer rlack: its download link, to click, copy or
//! open in the default browser, then "Not now" and "Skip this version".

use egui::{Align, CursorIcon, Id, Layout, Sense, Stroke, vec2};

use super::widgets;
use crate::theme::{self, Icon};
use crate::update::Updates;

enum Choice {
    PutOff,
    Skip,
}

pub fn show(ctx: &egui::Context, updates: &mut Updates) {
    let current = updates.current().to_owned();
    let Some(offer) = &mut updates.offer else { return };
    let modal = egui::Modal::new(Id::unique("update-dialog"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(500.0);
            let mut choice = None;
            if widgets::dialog_title(ui, "Update available", |_| {}) {
                choice = Some(Choice::PutOff);
            }
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(format!(
                    "rlack {} is out; you have {current}.",
                    offer.release.version
                ))
                .font(theme::regular(15.0))
                .color(theme::TEXT),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("Download it, unzip it and put it in place of this copy of rlack.")
                    .font(theme::regular(14.0))
                    .color(theme::MUTED),
            );
            ui.add_space(14.0);
            let url = offer.release.url.clone();
            let mut open = false;
            egui::Frame::new()
                .fill(theme::POPUP_BG)
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .corner_radius(8)
                .inner_margin(egui::Margin { left: 12, right: 6, top: 8, bottom: 8 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let width = ui.available_width() - 36.0;
                        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                            let link = ui.add(
                                egui::Label::new(egui::RichText::new(&url).font(theme::regular(14.0)).color(theme::LINK))
                                    .wrap()
                                    .sense(Sense::click()),
                            );
                            open |= widgets::named(link, "Download link")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked();
                        });
                        let (icon, label) = if offer.copied { (Icon::Check, "Copied") } else { (Icon::Copy, "Copy link") };
                        if widgets::icon_button(ui, icon, 16.0, 28.0, theme::TEXT_SECONDARY, label)
                            .on_hover_text(label)
                            .clicked()
                        {
                            ui.ctx().copy_text(url.clone());
                            offer.copied = true;
                        }
                    });
                });
            match offer.opened {
                Some(true) => note(ui, "Opened in your browser. Not the one you wanted? Copy the link."),
                Some(false) => note(ui, "Couldn't open a browser; copy the link instead."),
                None => {}
            }
            ui.add_space(22.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                open |= widgets::primary_button(ui, "Open in browser", theme::SEND, true).clicked();
                if widgets::outline_button(ui, "Not now").clicked() {
                    choice = Some(Choice::PutOff);
                }
                if widgets::outline_button(ui, "Skip this version").clicked() {
                    choice = Some(Choice::Skip);
                }
            });
            if open {
                let result = open::that_detached(&url);
                if let Err(error) = &result {
                    log::warn!("opening {url}: {error}");
                }
                offer.opened = Some(result.is_ok());
            }
            choice
        });
    match modal.inner {
        Some(Choice::Skip) => updates.skip(),
        Some(Choice::PutOff) => updates.put_off(),
        None if modal.should_close() => updates.put_off(),
        None => {}
    }
}

/// A muted line under the link.
fn note(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}
