//! The rail down the window's left: workspace tiles, Home, Activity, DMs
//! and Files, and at the bottom adding a workspace and our own avatar.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Id, Popup, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::view::SidebarMode;
use super::widgets;
use crate::app::{App, AppAction};
use crate::theme::{self, Icon};

pub fn show(ui: &mut Ui, app: &App, rect: Rect, app_actions: &mut Vec<AppAction>) {
    let center_x = rect.center().x;
    let mut y = rect.top() + 8.0;

    for (index, ws) in app.workspaces.iter().enumerate() {
        let tile = Rect::from_center_size(pos2(center_x, y + 18.0), Vec2::splat(36.0));
        let response = ui.interact(tile, Id::unique(("workspace-tile", index)), Sense::click());
        let active = index == app.active;
        if active {
            ui.painter().rect_stroke(
                tile.expand(3.0),
                CornerRadius::same(11),
                Stroke::new(2.0, Color32::from_white_alpha(200)),
                StrokeKind::Inside,
            );
        }
        let name = if ws.team.name.is_empty() { &ws.creds.team_name } else { &ws.team.name };
        let icon = ws.team.icon.as_deref();
        if icon.is_some() {
            widgets::paint_avatar(ui, tile.shrink(if active { 2.0 } else { 0.0 }), icon, name, name, 8.0);
        } else {
            let fill = Color32::from_rgb(0x8c, 0x7f, 0x8f);
            ui.painter()
                .rect_filled(tile.shrink(if active { 2.0 } else { 0.0 }), CornerRadius::same(8), fill);
            let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            ui.painter()
                .text(tile.center(), Align2::CENTER_CENTER, letter, theme::black(18.0), Color32::from_rgb(0x2b, 0x0d, 0x30));
        }
        let unread = ws.conversations.iter().any(|c| c.mentions > 0);
        if unread && !active {
            ui.painter()
                .circle_filled(tile.right_top() + vec2(-2.0, 2.0), 5.0, theme::DANGER);
        }
        if widgets::named(response, name)
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(name.as_str())
            .clicked()
        {
            app_actions.push(AppAction::Switch(index));
        }
        y += 48.0;
    }
    y += 8.0;

    let mode = app.workspaces.get(app.active).map(|ws| ws.view.sidebar).unwrap_or_default();
    for (icon, label, target) in [
        (Icon::House, "Home", SidebarMode::Home),
        (Icon::Bell, "Activity", SidebarMode::Activity),
        (Icon::Messages, "DMs", SidebarMode::Dms),
        (Icon::Files, "Files", SidebarMode::Files),
    ] {
        let tile = Rect::from_center_size(pos2(center_x, y + 18.0), Vec2::splat(36.0));
        let hit = Rect::from_min_max(tile.min - vec2(12.0, 0.0), tile.max + vec2(12.0, 18.0));
        let response = ui.interact(hit, Id::unique(("rail", label)), Sense::click());
        let selected = mode == target;
        if selected || response.hovered() {
            ui.painter().rect_filled(
                tile,
                CornerRadius::same(8),
                if selected { theme::RAIL_TILE } else { Color32::from_white_alpha(22) },
            );
        }
        widgets::paint_icon(ui, icon, tile.center(), 20.0, theme::chrome().rail_text);
        ui.painter().text(
            pos2(center_x, tile.bottom() + 9.0),
            Align2::CENTER_CENTER,
            label,
            theme::bold(11.0),
            theme::chrome().rail_text,
        );
        // A count, as Slack's rail shows: DMs, the DMs waiting for you;
        // Activity, the mentions, or the unread entries of the feed last
        // loaded when there are more.
        let count = match app.workspaces.get(app.active) {
            Some(ws) if mode != target => match target {
                SidebarMode::Dms => ws.conversations.iter().filter(|c| c.is_dm() && c.mentions > 0).count() as u32,
                SidebarMode::Activity => {
                    let mentions: u32 = ws.conversations.iter().map(|c| c.mentions).sum();
                    mentions.max(ws.activity.items.iter().filter(|i| i.unread).count() as u32)
                }
                _ => 0,
            },
            _ => 0,
        };
        if count > 0 {
            widgets::badge(
                ui,
                tile.right_top() + vec2(4.0, 4.0),
                count,
                theme::chrome().badge,
                theme::chrome().badge_text,
            );
        }
        if widgets::named(response, label)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            app_actions.push(AppAction::Sidebar(target));
        }
        y += 64.0;
    }

    // Bottom: add a workspace, then our avatar.
    let me_tile = Rect::from_center_size(pos2(center_x, rect.bottom() - 30.0), Vec2::splat(36.0));
    let add_tile = Rect::from_center_size(pos2(center_x, me_tile.top() - 30.0), Vec2::splat(36.0));
    let add = ui.interact(add_tile, Id::unique("rail-add"), Sense::click());
    ui.painter().circle_filled(
        add_tile.center(),
        18.0,
        if add.hovered() { Color32::from_white_alpha(46) } else { theme::RAIL_TILE },
    );
    widgets::paint_icon(ui, Icon::Plus, add_tile.center(), 18.0, theme::chrome().rail_text);
    if widgets::named(add, "Add a workspace")
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Add a workspace")
        .clicked()
    {
        app_actions.push(AppAction::AddWorkspace);
    }

    if let Some(ws) = app.workspaces.get(app.active)
        && let Some(me) = ws.users.get(&ws.self_id)
    {
        let response = ui.interact(me_tile, Id::unique("rail-me"), Sense::click());
        widgets::paint_avatar(ui, me_tile, me.avatar.as_deref(), &me.id, me.label(), 8.0);
        widgets::presence_dot(ui, me_tile.right_bottom() - vec2(1.0, 1.0), 4.5, true, theme::chrome().window_bottom);
        let response =
            widgets::named(response, "Your profile").on_hover_cursor(CursorIcon::PointingHand);
        Popup::menu(&response).id(me_menu_id()).width(300.0).show(|ui| me_menu(ui, ws, me, app_actions));
    }
}

/// The menu under your picture (opened by the snapshot mode too).
pub fn me_menu_id() -> Id {
    Id::unique("me-menu")
}

/// Slack's menu under your picture: who you are, your status, presence,
/// pausing notifications, your profile, and signing out.
fn me_menu(ui: &mut Ui, ws: &crate::workspace::Workspace, me: &crate::model::User, app_actions: &mut Vec<AppAction>) {
    use crate::ui::Action;
    let mut act = |action: Action| app_actions.push(AppAction::Workspace(action));
    let now = chrono::Utc::now().timestamp();
    let active = ws.is_active(&ws.self_id);
    let paused = ws.dnd.paused_until(now);

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        let (picture, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
        widgets::paint_avatar(ui, picture, me.avatar.as_deref(), &me.id, me.label(), 8.0);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(me.label()).font(theme::black(15.0)).color(theme::TEXT_STRONG));
            let presence = match (active, paused.is_some()) {
                (true, false) => "Active",
                (true, true) => "Active, notifications paused",
                (false, false) => "Away",
                (false, true) => "Away, notifications paused",
            };
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                widgets::presence_dot(ui, dot.center(), 4.0, active, theme::POPUP_BG);
                ui.label(egui::RichText::new(presence).font(theme::regular(13.0)).color(theme::TEXT));
            });
        });
    });
    ui.add_space(10.0);

    // "Update your status", drawn as Slack's outlined field.
    let (field, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let field = field.shrink2(vec2(10.0, 0.0));
    ui.painter().rect(
        field,
        CornerRadius::same(4),
        if response.hovered() { theme::MESSAGE_HOVER } else { theme::POPUP_BG },
        Stroke::new(1.0, theme::BUTTON_BORDER),
        StrokeKind::Inside,
    );
    let status = if me.status_text.is_empty() && me.status_emoji.is_empty() {
        None
    } else {
        let emoji = ws.emoji_text(me.status_emoji.trim_matches(':')).unwrap_or_default();
        Some(format!("{emoji} {}", me.status_text).trim().to_owned())
    };
    if status.is_none() {
        widgets::paint_icon(ui, Icon::Smile, pos2(field.left() + 20.0, field.center().y), 18.0, theme::MUTED);
    }
    ui.painter().text(
        pos2(field.left() + if status.is_some() { 12.0 } else { 38.0 }, field.center().y),
        Align2::LEFT_CENTER,
        status.as_deref().unwrap_or("Update your status"),
        theme::regular(15.0),
        if status.is_some() { theme::TEXT_STRONG } else { theme::MUTED },
    );
    if widgets::named(response, "Update your status")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        act(Action::EditStatus);
        ui.close();
    }
    ui.add_space(6.0);

    let away_label = if active { "Set yourself as away" } else { "Set yourself as active" };
    if widgets::menu_item(ui, away_label, "", theme::TEXT).clicked() {
        act(Action::SetAway(active));
        ui.close();
    }
    let notifications = widgets::menu_item(ui, "Notifications", if paused.is_some() { "Paused  ›" } else { "On  ›" }, theme::TEXT);
    egui::containers::menu::SubMenu::new().show(ui, &notifications, |ui| {
        ui.set_width(220.0);
        if let Some(until) = paused {
            let label = format!("Paused until {}", widgets::local(until as f64).format("%-I:%M %p"));
            ui.label(egui::RichText::new(label).font(theme::regular(13.0)).color(theme::MUTED));
            if widgets::menu_item(ui, "Resume notifications", "", theme::TEXT).clicked() {
                act(Action::Snooze(None));
                ui.close();
            }
            ui.separator();
        }
        ui.label(egui::RichText::new("Pause notifications…").font(theme::regular(13.0)).color(theme::MUTED));
        for (label, minutes) in [("For 30 minutes", 30), ("For 1 hour", 60), ("For 2 hours", 120)] {
            if widgets::menu_item(ui, label, "", theme::TEXT).clicked() {
                act(Action::Snooze(Some(minutes)));
                ui.close();
            }
        }
        if widgets::menu_item(ui, "Until tomorrow", "", theme::TEXT).clicked() {
            act(Action::Snooze(Some(minutes_until_tomorrow_morning())));
            ui.close();
        }
    });
    ui.separator();
    if widgets::menu_item(ui, "Profile", "", theme::TEXT).clicked() {
        act(Action::ShowProfile(ws.self_id.clone()));
        ui.close();
    }
    let shortcut = if cfg!(target_os = "macos") { "⌘," } else { "Ctrl+," };
    if widgets::menu_item(ui, "Preferences", shortcut, theme::TEXT).clicked() {
        act(Action::ShowPreferences);
        ui.close();
    }
    if widgets::menu_item(ui, "Account settings", "↗", theme::TEXT).clicked() {
        act(Action::OpenUrl(format!("https://{}.slack.com/account/settings", ws.team.domain)));
        ui.close();
    }
    // macOS keeps its own traffic lights either way.
    if !cfg!(target_os = "macos") {
        let system = !fastframe_titlebar::enabled();
        if widgets::menu_item(ui, "System title bar", if system { "On" } else { "Off" }, theme::TEXT).clicked() {
            app_actions.push(AppAction::SystemTitleBar(!system));
            ui.close();
        }
    }
    ui.separator();
    let name = if ws.team.name.is_empty() { &ws.creds.team_name } else { &ws.team.name };
    if widgets::menu_item(ui, &format!("Sign out of {name}"), "", theme::TEXT).clicked() {
        app_actions.push(AppAction::SignOutTeam(ws.creds.team_id.clone()));
        ui.close();
    }
}

/// Minutes from now until 9:00 tomorrow, local time (Slack's "Until
/// tomorrow").
fn minutes_until_tomorrow_morning() -> u32 {
    use chrono::{Duration, Local, TimeZone};
    let now = Local::now();
    let tomorrow = (now.date_naive() + Duration::days(1)).and_hms_opt(9, 0, 0).unwrap_or_default();
    let target = Local.from_local_datetime(&tomorrow).earliest().unwrap_or(now);
    ((target - now).num_minutes().max(1)) as u32
}
