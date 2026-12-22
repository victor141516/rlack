//! Preferences, as Slack's dialog lays them out: its sections down the
//! left, the chosen one's settings on the right. Notifications chooses
//! what notifies you and how notifications read; Appearance the
//! workspace's theme. Both are Slack's own preferences, shared with its
//! other apps. AI agents is rlack's: the MCP server they connect to.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::view::{Modal, Preferences, PrefsSection, ViewState};
use super::{Action, widgets};
use crate::agent::Agents;
use crate::app::AppAction;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// Above and below the dialog.
const MARGIN: f32 = 48.0;
/// The section list's width.
const NAV: f32 = 220.0;

pub fn show(
    ctx: &egui::Context,
    ws: &Workspace,
    agents: &Agents,
    view: &mut ViewState,
    actions: &mut Vec<Action>,
    app_actions: &mut Vec<AppAction>,
) {
    let Some(Modal::Preferences(prefs)) = &mut view.modal else { return };
    let id = Id::unique("preferences");
    let height = (ctx.content_rect().height() - 2.0 * MARGIN).clamp(360.0, 720.0);
    let mut close = false;
    let modal = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, MARGIN)))
        .frame(widgets::dialog_frame().inner_margin(egui::Margin { left: 0, right: 0, top: 20, bottom: 0 }))
        .show(ctx, |ui| {
            ui.set_width(860.0);
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(28, 0)).show(ui, |ui| {
                close |= widgets::dialog_title(ui, "Preferences", |_| {});
            });
            ui.add_space(14.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, theme::BORDER_SOFT));
            ui.horizontal_top(|ui| {
                ui.set_height(height - 80.0);
                ui.vertical(|ui| {
                    ui.set_width(NAV);
                    ui.add_space(12.0);
                    for (section, icon, label) in [
                        (PrefsSection::Notifications, Icon::Bell, "Notifications"),
                        (PrefsSection::Appearance, Icon::Paintbrush, "Appearance"),
                        (PrefsSection::Agents, Icon::Sparkles, "AI agents"),
                    ] {
                        if nav_row(ui, icon, label, prefs.section == section) {
                            prefs.section = section;
                        }
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt(("preferences", prefs.section))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        // The scroll area takes the row's layout; settings go down.
                        ui.vertical(|ui| {
                            egui::Frame::NONE
                                .inner_margin(egui::Margin { left: 12, right: 28, top: 16, bottom: 24 })
                                .show(ui, |ui| match prefs.section {
                                    PrefsSection::Notifications => notifications(ui, ws, prefs, actions),
                                    PrefsSection::Appearance => appearance(ui, ws, actions),
                                    PrefsSection::Agents => ai_agents(ui, agents, app_actions),
                                });
                        });
                    });
            });
        });
    if close || modal.should_close() {
        // Keywords still being typed are kept, as leaving the field would.
        if let Some(Modal::Preferences(prefs)) = &mut view.modal {
            save_keywords(ws, prefs, actions);
        }
        view.modal = None;
    }
}

/// A section in the list; whether it was clicked.
fn nav_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(NAV, 34.0), Sense::click());
    let row = rect.shrink2(vec2(12.0, 1.0));
    if selected {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::MENU_HOVER);
    } else if response.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    let color = if selected { Color32::WHITE } else { theme::TEXT };
    widgets::paint_icon(ui, icon, pos2(row.left() + 18.0, row.center().y), 16.0, color);
    ui.painter()
        .text(pos2(row.left() + 36.0, row.center().y), Align2::LEFT_CENTER, label, theme::regular(15.0), color);
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::black(18.0)).color(theme::TEXT_STRONG));
    ui.add_space(6.0);
}

fn subheading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
    ui.add_space(4.0);
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}

fn divider(ui: &mut Ui) {
    ui.add_space(16.0);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, theme::BORDER_SOFT));
    ui.add_space(16.0);
}

/// A checkbox with Slack's label; the new value when it was clicked.
fn toggle(ui: &mut Ui, on: bool, label: &str) -> Option<bool> {
    let mut value = on;
    let response = ui.checkbox(&mut value, egui::RichText::new(label).font(theme::regular(15.0)).color(theme::TEXT));
    response.changed().then_some(value)
}

/// Notifications: what notifies you, your keywords, and how they read.
fn notifications(ui: &mut Ui, ws: &Workspace, prefs: &mut Preferences, actions: &mut Vec<Action>) {
    // Radio buttons and checkboxes keep their box under the pointer.
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.hovered.bg_stroke = widgets.inactive.bg_stroke;
    widgets.hovered.bg_fill = widgets.inactive.bg_fill;
    heading(ui, "Notify me about…");
    let current = ws.notify.global_desktop();
    for (value, label) in [
        ("everything", "All new messages"),
        ("mentions_dms", "Direct messages, mentions & keywords"),
        ("nothing", "Nothing"),
    ] {
        let chosen = current == value || (value == "mentions_dms" && current == "mention");
        let response = ui.radio(chosen, egui::RichText::new(label).font(theme::regular(15.0)).color(theme::TEXT));
        if response.clicked() && !chosen {
            actions.push(Action::SetGlobalNotify { name: "global_desktop", value: value.to_owned() });
        }
    }
    ui.add_space(10.0);
    if let Some(on) = toggle(ui, ws.notify.threads_everything, "Notify me about replies to threads I'm following") {
        actions.push(Action::SetGlobalNotify { name: "threads_everything", value: on.to_string() });
    }
    ui.add_space(4.0);
    note(ui, "Channels and conversations with their own choice (their header's bell) keep it.");

    divider(ui);
    heading(ui, "My keywords");
    note(ui, "You'll be notified whenever someone uses one of these words, as if they mentioned you. Use commas to separate each keyword. Keywords are not case sensitive.");
    ui.add_space(8.0);
    let keywords = prefs.keywords.get_or_insert_with(|| ws.notify.keywords.clone());
    let field = ui.add(
        egui::TextEdit::multiline(keywords)
            .id(Id::unique("preferences-keywords"))
            .hint_text(egui::RichText::new("deploy, incident, lunch").color(theme::PLACEHOLDER))
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .margin(vec2(10.0, 9.0)),
    );
    super::textmenu::field(&field);
    if field.lost_focus() {
        save_keywords(ws, prefs, actions);
    }

    divider(ui);
    heading(ui, "Sound & appearance");
    if let Some(on) = toggle(ui, !ws.notify.no_text, "Include a preview of the message in each notification") {
        actions.push(Action::SetGlobalNotify { name: "no_text_in_notifications", value: (!on).to_string() });
    }
    ui.add_space(2.0);
    note(ui, "Turn this off for extra privacy: notifications say who wrote, but not what.");
    ui.add_space(8.0);
    if let Some(on) = toggle(ui, ws.mute_sounds, "Mute all messaging sounds from Slack") {
        actions.push(Action::SetMuteSounds(on));
    }
    ui.add_space(2.0);
    note(ui, "Notifications play your system's notification sound otherwise.");
}

/// Saves the keywords typed when they differ from Slack's.
fn save_keywords(ws: &Workspace, prefs: &mut Preferences, actions: &mut Vec<Action>) {
    let Some(typed) = prefs.keywords.take() else { return };
    let keywords = typed
        .split(',')
        .map(str::trim)
        .filter(|keyword| !keyword.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    if keywords != ws.notify.keywords {
        actions.push(Action::SetGlobalNotify { name: "global_keywords", value: keywords });
    }
}

/// Appearance: Slack's themes, in its groups, the workspace's one marked.
fn appearance(ui: &mut Ui, ws: &Workspace, actions: &mut Vec<Action>) {
    heading(ui, "Themes");
    note(ui, "Change the colours of the window and the sidebar. Your theme is kept on Slack, so its apps share it.");
    let current = theme::preset_of(&ws.theme);
    for group in theme::GROUPS {
        ui.add_space(16.0);
        subheading(ui, group.name());
        let presets: Vec<&theme::Preset> = theme::PRESETS.iter().filter(|preset| preset.group == group).collect();
        let columns = 3;
        let gap = 10.0;
        let width = ((ui.available_width() - gap * (columns as f32 - 1.0)) / columns as f32).max(120.0);
        for row in presets.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for preset in row {
                    if theme_tile(ui, preset, width, preset.id == current.id) {
                        actions.push(Action::SetTheme(preset.id));
                    }
                }
            });
            ui.add_space(gap);
        }
    }
}

/// AI agents: the MCP server on or off, and what a client needs to connect.
fn ai_agents(ui: &mut Ui, agents: &Agents, actions: &mut Vec<AppAction>) {
    // The checkbox keeps its box under the pointer.
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.hovered.bg_stroke = widgets.inactive.bg_stroke;
    widgets.hovered.bg_fill = widgets.inactive.bg_fill;
    heading(ui, "AI agents");
    note(ui, "Lets an AI agent on this computer (Claude Code, Codex, OpenCode or any other that speaks MCP) read and write in your open workspaces while rlack runs. It acts as you.");
    ui.add_space(10.0);
    if let Some(on) = toggle(ui, agents.enabled(), "Let AI agents use rlack") {
        actions.push(AppAction::Agents(on));
    }
    if let Some(error) = &agents.error {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(error).font(theme::regular(13.0)).color(theme::DANGER));
    }

    divider(ui);
    heading(ui, "What they can do");
    for (kind, about) in [
        ("Read", "Conversations, threads, reactions, files, search. Nothing is marked read."),
        ("Private and undoable", "Drafts for you to review and send, read and unread, Saved, stars."),
        ("Lasting", "Send, edit, delete, forward, react, join. Agents are told to do these only when you explicitly ask, and must quote your words; whether they obey is up to the agent."),
    ] {
        subheading(ui, kind);
        note(ui, about);
        ui.add_space(8.0);
    }
    note(ui, "Your settings, status and notifications are out of their reach.");

    if !agents.enabled() {
        return;
    }
    divider(ui);
    heading(ui, "Connect one");
    note(ui, "Copy the instructions and paste them to your agent: they tell it how to set itself up. They include your token, and whoever has it can act as you.");
    ui.add_space(4.0);
    note(ui, &format!("To set it up yourself: {}, over Streamable HTTP, with the header \"Authorization: Bearer\" and the token.", agents.address()));
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if widgets::outline_button(ui, "Copy instructions for your agent").clicked() {
            ui.ctx().copy_text(agents.setup());
        }
        if widgets::outline_button(ui, "Copy address").clicked() {
            ui.ctx().copy_text(agents.address());
        }
        if widgets::outline_button(ui, "Copy token").clicked() {
            ui.ctx().copy_text(agents.token());
        }
        if widgets::outline_button(ui, "New token")
            .on_hover_text("Agents using the old one are refused until you give them the new one")
            .clicked()
        {
            actions.push(AppAction::NewAgentToken);
        }
    });
}

/// A theme's tile: its colours in a round swatch, and its name; whether
/// it was clicked.
fn theme_tile(ui: &mut Ui, preset: &theme::Preset, width: f32, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 56.0), Sense::click());
    let stroke = if chosen {
        Stroke::new(2.0, theme::LINK)
    } else if response.hovered() {
        Stroke::new(1.0, theme::TEXT_SECONDARY)
    } else {
        Stroke::new(1.0, theme::BORDER_SOFT)
    };
    ui.painter().rect(rect, CornerRadius::same(8), theme::POPUP_BG, stroke, StrokeKind::Inside);
    let swatch = Rect::from_center_size(pos2(rect.left() + 30.0, rect.center().y), vec2(32.0, 32.0));
    // The window's colour, with the highlight cut in as Slack's swatches show.
    ui.painter().circle_filled(swatch.center(), 16.0, preset.chrome.window_top);
    ui.painter().circle_filled(swatch.center() + vec2(6.0, 6.0), 7.0, preset.chrome.selected);
    ui.painter().circle_stroke(swatch.center(), 16.0, Stroke::new(1.0, Color32::from_white_alpha(30)));
    // Long names end in "…" inside the tile.
    let mut name = egui::text::LayoutJob::simple_singleline(preset.name.to_owned(), theme::bold(14.0), theme::TEXT_STRONG);
    name.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - swatch.right() - 24.0);
    let name = ui.fonts_mut(|fonts| fonts.layout_job(name));
    let at = pos2(swatch.right() + 12.0, rect.center().y - name.size().y / 2.0);
    ui.painter().galley(at, name, theme::TEXT_STRONG);
    widgets::named(response, preset.name).on_hover_cursor(CursorIcon::PointingHand).clicked()
}
