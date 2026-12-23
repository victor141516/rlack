//! Keeping the sidebar in order: the menus of its conversations and
//! sections, and the dialogs that make, change and delete a section.

use egui::{Align, CornerRadius, CursorIcon, Frame, Id, Layout, Margin, Sense, Stroke, Ui, Vec2, vec2};

use super::view::{Modal, PickerTarget, SectionForm, ViewState};
use super::{Action, profile, widgets};
use crate::model::Conversation;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// A conversation's right-click menu.
pub fn conversation_menu(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    conversation: &Conversation,
    actions: &mut Vec<Action>,
) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let channel = &conversation.id;
    if (conversation.has_unreads || conversation.mentions > 0)
        && widgets::menu_item(ui, "Mark as read", "", theme::TEXT).clicked()
    {
        actions.push(Action::MarkRead(vec![channel.clone()]));
    }
    let details = if conversation.is_channel() { "Open channel details" } else { "Open conversation details" };
    if widgets::menu_item(ui, details, "", theme::TEXT).clicked() {
        actions.push(Action::ChannelDetails { channel: channel.clone(), members: false });
    }
    if widgets::menu_item(ui, "Copy link", "", theme::TEXT).clicked() {
        ui.ctx().copy_text(format!("https://{}.slack.com/archives/{channel}", ws.team.domain));
    }
    ui.separator();
    let starred = ws.starred.contains(channel);
    if widgets::menu_item(ui, if starred { "Remove from Starred" } else { "Star" }, "", theme::TEXT).clicked() {
        actions.push(Action::Star(channel.clone()));
    }
    let muted = ws.notify.muted(channel);
    if widgets::menu_item(ui, if muted { "Unmute" } else { "Mute" }, "", theme::TEXT).clicked() {
        actions.push(Action::Mute { channel: channel.clone(), on: !muted });
    }
    let place = widgets::menu_item(ui, "Move to section", "›", theme::TEXT);
    egui::containers::menu::SubMenu::new().show(ui, &place, |ui| {
        ui.set_width(220.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let current = ws.own_section(channel);
        for section in ws.sections.iter().filter(|section| section.is_own()) {
            let here = current == Some(section.id.as_str());
            let mark = if here { "✓" } else { "" };
            if widgets::menu_item(ui, &section.name, mark, theme::TEXT).clicked() && !here {
                actions.push(Action::MoveToSection { channel: channel.clone(), section: Some(section.id.clone()) });
            }
        }
        if current.is_some() && widgets::menu_item(ui, "Out of its section", "", theme::TEXT).clicked() {
            actions.push(Action::MoveToSection { channel: channel.clone(), section: None });
        }
        if widgets::menu_item(ui, "New section…", "", theme::TEXT).clicked() {
            view.modal = Some(Modal::Section(SectionForm { channel: Some(channel.clone()), ..Default::default() }));
        }
    });
    if conversation.is_dm() {
        ui.separator();
        if widgets::menu_item(ui, "Close conversation", "", theme::TEXT).clicked() {
            actions.push(Action::CloseDm(channel.clone()));
        }
    } else if !conversation.is_general {
        ui.separator();
        if widgets::menu_item(ui, "Leave channel", "", theme::DANGER).clicked() {
            actions.push(Action::Membership { channel: channel.clone(), join: false });
        }
    }
}

/// What a section's right-click menu needs to know of it.
pub struct Heading<'a> {
    /// Slack's section, when it has one for it.
    pub id: Option<&'a str>,
    /// Those of the sections shown right above and right below.
    pub above: Option<&'a str>,
    pub below: Option<&'a str>,
    /// Its conversations with something unread.
    pub unread: Vec<String>,
}

pub fn section_menu(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, heading: &Heading<'_>, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    if !heading.unread.is_empty() {
        if widgets::menu_item(ui, "Mark all as read", "", theme::TEXT).clicked() {
            actions.push(Action::MarkRead(heading.unread.clone()));
        }
        ui.separator();
    }
    if let Some(id) = heading.id {
        // Up is above the one before; down, that one's turn to go up.
        let mut raise = |ui: &mut Ui, label: &str, lower: Option<&str>, upper: Option<&str>| {
            if let (Some(lower), Some(upper)) = (lower, upper)
                && widgets::menu_item(ui, label, "", theme::TEXT).clicked()
            {
                actions.push(Action::RaiseSection { id: lower.to_owned(), above: upper.to_owned() });
            }
        };
        raise(ui, "Move up", Some(id), heading.above);
        raise(ui, "Move down", heading.below, Some(id));
        ui.separator();
    }
    if widgets::menu_item(ui, "New section…", "", theme::TEXT).clicked() {
        view.modal = Some(Modal::Section(SectionForm::default()));
    }
    let own = heading.id.and_then(|id| ws.sections.iter().find(|section| section.id == id && section.is_own()));
    if let Some(section) = own {
        if widgets::menu_item(ui, "Edit section", "", theme::TEXT).clicked() {
            view.modal = Some(Modal::Section(SectionForm {
                id: Some(section.id.clone()),
                name: section.name.clone(),
                emoji: if section.emoji.is_empty() { String::new() } else { format!(":{}:", section.emoji) },
                channel: None,
            }));
        }
        if widgets::menu_item(ui, "Delete section", "", theme::DANGER).clicked() {
            view.modal = Some(Modal::DeleteSection(section.id.clone()));
        }
    }
}

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let picking = matches!(view.picker, Some((PickerTarget::Section, _)));
    let done = match &mut view.modal {
        Some(Modal::Section(form)) => edit(ctx, ws, form, picking, actions),
        Some(Modal::DeleteSection(id)) => delete(ctx, ws, id, actions),
        _ => return,
    };
    if done {
        view.modal = None;
        if picking {
            view.picker = None;
        }
    }
}

/// The dialog that makes a section or changes one; true once done with.
fn edit(ctx: &egui::Context, ws: &Workspace, form: &mut SectionForm, picking: bool, actions: &mut Vec<Action>) -> bool {
    let title = if form.id.is_some() { "Edit section" } else { "New section" };
    let modal = egui::Modal::new(Id::unique("sidebar-section")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(440.0);
        let mut close = widgets::dialog_title(ui, title, |_| {});
        ui.add_space(18.0);
        let mut entered = false;
        Frame::new()
            .fill(theme::COMPOSER_BG)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(4, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (button, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                    if response.hovered() || picking {
                        ui.painter().rect_filled(button, CornerRadius::same(6), theme::MESSAGE_HOVER);
                    }
                    if form.emoji.is_empty() {
                        widgets::paint_icon(ui, Icon::Smile, button.center(), 20.0, theme::MUTED);
                    } else {
                        profile::paint_emoji(ui, ws, &form.emoji, button.center(), 20.0);
                    }
                    if widgets::named(response, "Choose an emoji").on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        let at = button.left_bottom() + vec2(0.0, 8.0);
                        actions.push(Action::Picker(PickerTarget::Section, at));
                    }
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut form.name)
                            .frame(Frame::NONE)
                            .hint_text(
                                egui::RichText::new("Name this section").font(theme::regular(15.0)).color(theme::PLACEHOLDER),
                            )
                            .font(theme::regular(15.0))
                            .text_color(theme::TEXT_STRONG)
                            .char_limit(80)
                            .desired_width(ui.available_width()),
                    );
                    super::textmenu::field(&field);
                    entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if !picking && ui.memory(|memory| memory.focused().is_none()) {
                        field.request_focus();
                    }
                });
            });
        ui.add_space(24.0);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            let ready = !form.name.trim().is_empty();
            let label = if form.id.is_some() { "Save" } else { "Create" };
            if (widgets::primary_button(ui, label, theme::SEND, ready).clicked() || entered) && ready {
                actions.push(Action::SaveSection(Box::new(form.clone())));
                close = true;
            }
            ui.add_space(8.0);
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
        close
    });
    modal.inner || (modal.should_close() && !picking)
}

/// "Delete this section?"; true once answered.
fn delete(ctx: &egui::Context, ws: &Workspace, id: &str, actions: &mut Vec<Action>) -> bool {
    let Some(section) = ws.sections.iter().find(|section| section.id == id) else { return true };
    let modal = egui::Modal::new(Id::unique("delete-section")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(440.0);
        let mut done = widgets::dialog_title(ui, "Delete this section?", |_| {});
        ui.add_space(10.0);
        let text = format!("The conversations in {} go back to where they were. You don't leave any.", section.name);
        ui.label(egui::RichText::new(text).font(theme::regular(15.0)).color(theme::TEXT));
        ui.add_space(24.0);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if widgets::primary_button(ui, "Delete Section", theme::DANGER, true).clicked() {
                actions.push(Action::DeleteSection(id.to_owned()));
                done = true;
            }
            ui.add_space(8.0);
            done |= widgets::outline_button(ui, "Cancel").clicked();
        });
        done
    });
    modal.inner || modal.should_close()
}
