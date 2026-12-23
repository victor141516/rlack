//! The channel sidebar: the workspace's name, then the sections Slack
//! shows (Starred, the user's own sections, Channels, Direct messages,
//! Apps) with unread names in bold and mention badges.

use std::collections::HashSet;

use egui::{Align2, CornerRadius, CursorIcon, Id, Popup, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::view::{DirectoryTab, Modal, NewChannel, SectionForm, SidebarMode, ViewState};
use super::sections::{Heading, conversation_menu, section_menu};
use super::{Action, widgets};
use crate::app::AppAction;
use crate::model::{ConvKind, Conversation};
use crate::theme::{self, Icon};
use crate::workspace::{Pane, Workspace};

struct Section<'a> {
    id: String,
    /// Slack's section for it, by id.
    slack: Option<&'a str>,
    title: String,
    icon: Icon,
    items: Vec<&'a Conversation>,
}

/// A row of the sidebar that opens something: Threads, Drafts & sent and
/// Saved (their panes), or a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Pane(Pane),
    Conversation(String),
}

/// What Alt+↓ (`down`) or Alt+↑ opens: the row below or above the one
/// shown, across sections, as Slack's sidebar has them; the row too, for
/// the sidebar to scroll to. Nothing past either end, while no row is the
/// one shown, nor under a dialog.
pub fn step(ws: &Workspace, view: &ViewState, down: bool) -> Option<(Row, Action)> {
    if view.modal.is_some() || !matches!(view.sidebar, SidebarMode::Home | SidebarMode::Dms) {
        return None;
    }
    let mut rows = Vec::new();
    if view.sidebar == SidebarMode::Home {
        rows.extend([Pane::Threads, Pane::Drafts, Pane::Saved].map(Row::Pane));
    }
    for section in sections(ws, view.sidebar) {
        let collapsed = view.collapsed.contains(&section.id);
        rows.extend(
            section
                .items
                .into_iter()
                .filter(|c| listed(c, collapsed, is_open(ws, c)))
                .map(|c| Row::Conversation(c.id.clone())),
        );
    }
    let current = rows.iter().position(|row| match row {
        Row::Pane(pane) => ws.pane == *pane,
        Row::Conversation(id) => ws.pane == Pane::Conversation && ws.current.as_deref() == Some(id),
    })?;
    let next = if down { current + 1 } else { current.checked_sub(1)? };
    let row = rows.into_iter().nth(next)?;
    let action = match &row {
        Row::Pane(Pane::Threads) => Action::ShowThreads,
        Row::Pane(Pane::Drafts) => Action::ShowDrafts,
        Row::Pane(_) => Action::ShowSaved,
        Row::Conversation(id) => Action::Open(id.clone()),
    };
    Some((row, action))
}

/// The open conversation is this one.
fn is_open(ws: &Workspace, conversation: &Conversation) -> bool {
    ws.pane == Pane::Conversation && ws.current.as_deref() == Some(conversation.id.as_str())
}

/// A conversation shows in its section: always, unless the section is
/// collapsed, which keeps only the open one and those with news.
fn listed(conversation: &Conversation, collapsed: bool, selected: bool) -> bool {
    !collapsed || selected || conversation.has_unreads || conversation.mentions > 0
}

/// Scrolls the sidebar to the row drawn as `response` when Alt+↑ or Alt+↓
/// just moved there (`is_row`).
fn reveal(view: &mut ViewState, is_row: impl FnOnce(&Row) -> bool, response: &egui::Response) {
    if view.reveal.as_ref().is_some_and(is_row) {
        response.scroll_to_me(None);
        view.reveal = None;
    }
}

pub fn show(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    actions: &mut Vec<Action>,
    app_actions: &mut Vec<AppAction>,
) {
    header(ui, ws, actions, app_actions);
    let sections = sections(ws, view.sidebar);
    egui::ScrollArea::vertical()
        .id_salt("sidebar-scroll")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(6.0);
            if view.sidebar == SidebarMode::Home {
                static_rows(ui, ws, view, actions);
            }
            let order: Vec<Option<&str>> = sections.iter().map(|section| section.slack).collect();
            for (index, section) in sections.into_iter().enumerate() {
                let collapsed = view.collapsed.contains(&section.id);
                let dms = section.id == "dms" || section.id == "dms-only";
                let channels = section.id == "channels";
                let plus_label = if dms {
                    Some("New message")
                } else if channels {
                    Some("Add channels")
                } else {
                    None
                };
                let menu = Id::unique(("section-plus-menu", &section.id));
                let open = Popup::is_id_open(ui.ctx(), menu);
                let (heading, plus) = section_heading(ui, &section.title, section.icon, collapsed, plus_label, open);
                let place = Heading {
                    id: section.slack,
                    above: index.checked_sub(1).and_then(|above| order[above]),
                    below: order.get(index + 1).copied().flatten(),
                    unread: section
                        .items
                        .iter()
                        .filter(|c| c.has_unreads || c.mentions > 0)
                        .map(|c| c.id.clone())
                        .collect(),
                };
                Popup::context_menu(&heading).width(220.0).show(|ui| section_menu(ui, ws, view, &place, actions));
                let plus_clicked = plus.as_ref().is_some_and(egui::Response::clicked);
                if let Some(plus) = plus.filter(|_| channels) {
                    Popup::menu(&plus).id(menu).width(240.0).show(|ui| add_channels_menu(ui, view, actions));
                }
                if plus_clicked {
                    if dms {
                        actions.push(Action::NewMessage);
                    }
                } else if heading.clicked() {
                    if collapsed {
                        view.collapsed.remove(&section.id);
                    } else {
                        view.collapsed.insert(section.id.clone());
                    }
                }
                for conversation in section.items {
                    let selected = is_open(ws, conversation);
                    if !listed(conversation, collapsed, selected) {
                        continue;
                    }
                    let response = item(ui, ws, conversation, selected);
                    Popup::context_menu(&response)
                        .width(240.0)
                        .show(|ui| conversation_menu(ui, ws, view, conversation, actions));
                    reveal(view, |row| matches!(row, Row::Conversation(id) if *id == conversation.id), &response);
                    if response.clicked() {
                        actions.push(Action::Open(conversation.id.clone()));
                    } else if !ws.histories.contains_key(&conversation.id) && resting_on(ui, &response) {
                        actions.push(Action::Prefetch(conversation.id.clone()));
                    }
                }
                if section.id == "channels" && !collapsed {
                    add_channels(ui, view, actions);
                }
                if section.id == "apps"
                    && !collapsed
                    && add_row(ui, "Connect apps").clicked()
                {
                    actions.push(Action::OpenUrl(format!("https://{}.slack.com/apps", ws.team.domain)));
                }
                ui.add_space(10.0);
            }
            ui.add_space(12.0);
        });
}

/// The rows above the sections (Threads, Drafts & sent, Saved), then a
/// divider.
fn static_rows(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let rows = [
        (Pane::Threads, Icon::Thread, "Threads", ws.followed.unread, Action::ShowThreads),
        (Pane::Drafts, Icon::Send, "Drafts & sent", 0, Action::ShowDrafts),
        (Pane::Saved, Icon::Bookmark, "Saved", 0, Action::ShowSaved),
    ];
    for (pane, icon, label, unread, action) in rows {
        let response = static_row(ui, icon, label, ws.pane == pane, unread);
        reveal(view, |row| *row == Row::Pane(pane), &response);
        if response.clicked() {
            actions.push(action);
        }
    }
    let (gap, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().hline(
        (gap.left() + 16.0)..=(gap.right() - 16.0),
        gap.center().y,
        egui::Stroke::new(1.0, theme::chrome().divider),
    );
}

/// A top row: bold with a badge while `unread` is not zero.
fn static_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool, unread: u32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let row = rect.shrink2(vec2(8.0, 0.0));
    if selected {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::chrome().selected);
    } else if response.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    let bold = unread > 0 && !selected;
    let color = if selected {
        theme::chrome().selected_text
    } else if bold {
        theme::chrome().sidebar_text_strong
    } else {
        theme::chrome().sidebar_text
    };
    widgets::paint_icon(ui, icon, pos2(row.left() + 16.0, row.center().y), 16.0, color);
    ui.painter().text(
        pos2(row.left() + 32.0, row.center().y),
        Align2::LEFT_CENTER,
        label,
        if bold { theme::black(15.0) } else { theme::regular(15.0) },
        color,
    );
    if unread > 0 {
        widgets::badge(
            ui,
            pos2(row.right() - 6.0, row.center().y),
            unread,
            theme::chrome().badge,
            theme::chrome().badge_text,
        );
    }
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand)
}

fn header(ui: &mut Ui, ws: &Workspace, actions: &mut Vec<Action>, app_actions: &mut Vec<AppAction>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    let name = if ws.team.name.is_empty() { &ws.creds.team_name } else { &ws.team.name };
    let galley = ui
        .painter()
        .layout_no_wrap(name.clone(), theme::black(18.0), theme::chrome().sidebar_text_strong);
    let name_rect = Rect::from_min_size(
        pos2(rect.left() + 16.0, rect.center().y - 14.0),
        vec2(galley.size().x + 30.0, 28.0),
    );
    let response = ui.interact(name_rect, Id::unique("team-menu-button"), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(name_rect.expand2(vec2(6.0, 0.0)), CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    ui.painter().galley(
        pos2(name_rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        theme::chrome().sidebar_text_strong,
    );
    widgets::paint_icon(
        ui,
        Icon::ChevronDown,
        pos2(name_rect.right() - 10.0, rect.center().y + 1.0),
        14.0,
        theme::chrome().sidebar_text_strong,
    );
    let response = widgets::named(response, name).on_hover_cursor(CursorIcon::PointingHand);
    Popup::menu(&response).id(team_menu_id()).width(300.0).show(|ui| {
        // The workspace's tile, name and address, as Slack heads the menu.
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            widgets::paint_avatar(ui, tile, ws.team.icon.as_deref(), name, name, 8.0);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(name).font(theme::black(15.0)).color(theme::TEXT_STRONG));
                ui.label(
                    egui::RichText::new(format!("{}.slack.com", ws.team.domain))
                        .font(theme::regular(13.0))
                        .color(theme::TEXT_SECONDARY),
                );
            });
        });
        ui.add_space(6.0);
        ui.separator();
        let tools = widgets::menu_item(ui, "Tools & settings", "›", theme::TEXT);
        egui::containers::menu::SubMenu::new().show(ui, &tools, |ui| {
            ui.set_width(220.0);
            for (label, path) in [
                ("Workspace settings", "admin/settings"),
                ("Manage apps", "apps/manage"),
                ("Customize emoji", "customize/emoji"),
            ] {
                if widgets::menu_item(ui, label, "↗", theme::TEXT).clicked() {
                    actions.push(Action::OpenUrl(format!("https://{}.slack.com/{path}", ws.team.domain)));
                    ui.close();
                }
            }
        });
        if widgets::menu_item(ui, "Mark all as read", "Shift+Esc", theme::TEXT).clicked() {
            actions.push(Action::MarkAllRead);
            ui.close();
        }
        ui.separator();
        if widgets::menu_item(ui, "Add a workspace…", "", theme::TEXT).clicked() {
            app_actions.push(AppAction::AddWorkspace);
            ui.close();
        }
        ui.separator();
        if widgets::menu_item(ui, &format!("Sign out of {name}"), "", theme::TEXT).clicked() {
            app_actions.push(AppAction::SignOutTeam(ws.creds.team_id.clone()));
            ui.close();
        }
    });

    let compose = Rect::from_center_size(pos2(rect.right() - 26.0, rect.center().y), Vec2::splat(30.0));
    let response = ui.interact(compose, Id::unique("compose"), Sense::click());
    widgets::paint_icon_button(ui, compose, &response, Icon::Compose, 18.0, theme::chrome().sidebar_text_strong);
    if widgets::named(response, "New message")
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("New message")
        .clicked()
    {
        actions.push(Action::NewMessage);
    }
}

/// The workspace name's menu (opened by the snapshot mode too).
pub fn team_menu_id() -> Id {
    Id::unique("team-menu")
}

/// Where an item's icon is centred and its name starts, from the row's left
/// edge: items sit indented under their section's heading.
const ITEM_ICON: f32 = 32.0;
const ITEM_LABEL: f32 = 48.0;

/// A "+ Add …" row at the end of a section.
fn add_row(ui: &mut Ui, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let row = rect.shrink2(vec2(8.0, 0.0));
    if response.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    widgets::paint_icon(ui, Icon::Plus, pos2(row.left() + ITEM_ICON, row.center().y), 14.0, theme::chrome().sidebar_text);
    ui.painter().text(
        pos2(row.left() + ITEM_LABEL, row.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(15.0),
        theme::chrome().sidebar_text,
    );
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand)
}

/// The row under the channels that adds more: browse the workspace's
/// channels, or create one.
fn add_channels(ui: &mut Ui, view: &mut ViewState, actions: &mut Vec<Action>) {
    let response = add_row(ui, "Add channels");
    Popup::menu(&response).width(240.0).show(|ui| add_channels_menu(ui, view, actions));
}

/// Slack's menu for adding channels: create one, or browse them.
fn add_channels_menu(ui: &mut Ui, view: &mut ViewState, actions: &mut Vec<Action>) {
    if widgets::menu_item(ui, "Create a new channel", "", theme::TEXT).clicked() {
        view.modal = Some(Modal::CreateChannel(NewChannel::default()));
        ui.close();
    }
    if widgets::menu_item(ui, "Browse channels", "", theme::TEXT).clicked() {
        actions.push(Action::Directory(DirectoryTab::Channels));
        ui.close();
    }
    if widgets::menu_item(ui, "Create a section", "", theme::TEXT).clicked() {
        view.modal = Some(Modal::Section(SectionForm::default()));
        ui.close();
    }
}

fn sections(ws: &Workspace, mode: SidebarMode) -> Vec<Section<'_>> {
    let visible = |c: &&Conversation| match &c.kind {
        ConvKind::Channel { .. } => c.is_member && !c.is_archived,
        _ => (c.is_open || c.has_unreads) && !c.is_archived,
    };
    let is_app = |c: &Conversation| {
        c.im_user()
            .and_then(|user| ws.users.get(user))
            .is_some_and(|user| user.is_app() && user.id != ws.self_id)
            || c.im_user().is_some_and(|user| user == "USLACKBOT" || user == "USLACK")
    };
    let by_id = |id: &str| ws.conversations.iter().find(|c| c.id == id);
    let mut placed: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();

    if mode == SidebarMode::Dms {
        let mut dms: Vec<&Conversation> = ws.conversations.iter().filter(|c| c.is_dm()).filter(visible).collect();
        sort_dms(&ws.self_id, &mut dms);
        out.push(Section {
            id: "dms-only".into(),
            slack: None,
            title: "Direct messages".into(),
            icon: Icon::Messages,
            items: dms,
        });
        return out;
    }

    let slack = |kind: &str| ws.sections.iter().find(|section| section.kind == kind).map(|section| section.id.as_str());
    let starred: Vec<&Conversation> = ws.starred.iter().filter_map(|id| by_id(id)).filter(visible).collect();
    if !starred.is_empty() {
        placed.extend(starred.iter().map(|c| c.id.as_str()));
        out.push(Section {
            id: "starred".into(),
            slack: slack("stars"),
            title: "Starred".into(),
            icon: Icon::Star,
            items: starred,
        });
    }

    for section in ws.sections.iter().filter(|section| section.is_own()) {
        let mut items: Vec<&Conversation> = section
            .channel_ids
            .iter()
            .filter_map(|id| by_id(id))
            .filter(visible)
            .filter(|c| !placed.contains(c.id.as_str()))
            .collect();
        items.sort_by_key(|c| ws.title(c).to_lowercase());
        placed.extend(items.iter().map(|c| c.id.as_str()));
        let title = if section.emoji.is_empty() {
            section.name.clone()
        } else {
            match ws.emoji_text(&section.emoji) {
                Some(emoji) => format!("{emoji} {}", section.name),
                None => section.name.clone(),
            }
        };
        out.push(Section {
            id: section.id.clone(),
            slack: Some(&section.id),
            title,
            icon: Icon::ChannelsSection,
            items,
        });
    }

    let mut channels: Vec<&Conversation> = ws
        .conversations
        .iter()
        .filter(|c| c.is_channel())
        .filter(visible)
        .filter(|c| !placed.contains(c.id.as_str()))
        .collect();
    channels.sort_by_key(|c| c.name.to_lowercase());
    out.push(Section {
        id: "channels".into(),
        slack: slack("channels"),
        title: "Channels".into(),
        icon: Icon::ChannelsSection,
        items: channels,
    });

    let mut dms: Vec<&Conversation> = ws
        .conversations
        .iter()
        .filter(|c| c.is_dm() && !is_app(c))
        .filter(visible)
        .filter(|c| !placed.contains(c.id.as_str()))
        .collect();
    sort_dms(&ws.self_id, &mut dms);
    out.push(Section {
        id: "dms".into(),
        slack: slack("direct_messages"),
        title: "Direct messages".into(),
        icon: Icon::Messages,
        items: dms,
    });

    let mut apps: Vec<&Conversation> = ws
        .conversations
        .iter()
        .filter(|c| c.is_dm() && is_app(c))
        .filter(visible)
        .filter(|c| !placed.contains(c.id.as_str()))
        .collect();
    apps.sort_by_key(|c| ws.title(c).to_lowercase());
    // Always there, like Slack's, as the home of "Connect apps".
    out.push(Section {
        id: "apps".into(),
        slack: slack("recent_apps"),
        title: "Apps".into(),
        icon: Icon::AppsSection,
        items: apps,
    });
    // As the person ordered them on Slack; those it doesn't know, last.
    out.sort_by_key(|section| ws.sections.iter().position(|known| Some(known.id.as_str()) == section.slack).unwrap_or(usize::MAX));
    out
}

/// How long the pointer rests on a conversation before it is fetched ahead
/// of the click that likely follows.
const HOVER_PREFETCH: f64 = 0.12;

/// The pointer has rested on `response` for [`HOVER_PREFETCH`], rather than
/// passing over it on the way elsewhere.
fn resting_on(ui: &Ui, response: &egui::Response) -> bool {
    let id = response.id.with("resting-since");
    if !response.hovered() {
        ui.data_mut(|data| data.remove::<f64>(id));
        return false;
    }
    let now = ui.input(|input| input.time);
    let since = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(id, || now));
    let left = HOVER_PREFETCH - (now - since);
    if left > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        return false;
    }
    true
}

/// Slack's order for direct messages: the unread ones first, then the
/// rest, each by latest activity; the one with yourself always last.
fn sort_dms(self_id: &str, dms: &mut [&Conversation]) {
    let group = |c: &Conversation| {
        let me = c.im_user() == Some(self_id);
        (me, !(c.has_unreads || c.mentions > 0))
    };
    dms.sort_by(|a, b| group(a).cmp(&group(b)).then_with(|| b.latest.cmp(&a.latest)));
}

/// A section's heading: its icon, which turns into the collapse chevron on
/// hover, and a "+" button named `plus` on hover (or while `keep_plus`, its
/// menu being open); the heading's response and the "+"'s.
fn section_heading(
    ui: &mut Ui,
    title: &str,
    icon: Icon,
    collapsed: bool,
    plus: Option<&str>,
    keep_plus: bool,
) -> (egui::Response, Option<egui::Response>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let row = rect.shrink2(vec2(8.0, 0.0));
    let hovered = ui.rect_contains_pointer(row);
    if hovered {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    let mut plus_response = None;
    if let Some(label) = plus
        && (hovered || keep_plus)
    {
        let button = Rect::from_center_size(pos2(row.right() - 16.0, row.center().y), Vec2::splat(24.0));
        let response = ui.interact(button, Id::unique(("section-plus", title)), Sense::click());
        widgets::paint_icon_button(ui, button, &response, Icon::Plus, 15.0, theme::chrome().sidebar_text);
        plus_response = Some(
            widgets::named(response, label)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(label),
        );
    }
    let icon = match (hovered, collapsed) {
        (true, true) => Icon::ChevronRight,
        (true, false) => Icon::ChevronDown,
        (false, _) => icon,
    };
    widgets::paint_icon(ui, icon, pos2(row.left() + 16.0, row.center().y), 16.0, theme::chrome().sidebar_text);
    ui.painter().text(
        pos2(row.left() + 32.0, row.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::regular(15.0),
        theme::chrome().sidebar_text,
    );
    (widgets::named(response, title).on_hover_cursor(CursorIcon::PointingHand), plus_response)
}

fn item(ui: &mut Ui, ws: &Workspace, conversation: &Conversation, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let row = rect.shrink2(vec2(8.0, 0.0));
    // Muted conversations are dimmed, and only mentions make them stand out.
    let muted = ws.notify.muted(&conversation.id);
    let unread = (conversation.has_unreads && !muted) || conversation.mentions > 0;
    if selected {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::chrome().selected);
    } else if response.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), theme::SIDEBAR_HOVER);
    }
    let color = if selected {
        theme::chrome().selected_text
    } else if muted {
        theme::chrome().sidebar_text.gamma_multiply(0.5)
    } else if unread {
        theme::chrome().sidebar_text_strong
    } else {
        theme::chrome().sidebar_text
    };
    let font = if unread && !selected {
        theme::black(15.0)
    } else {
        theme::regular(15.0)
    };
    let icon_center = pos2(row.left() + ITEM_ICON, row.center().y);
    let background = if selected { theme::chrome().selected } else { theme::chrome().sidebar };
    let mut suffix = None;
    match &conversation.kind {
        ConvKind::Channel { private } => {
            let icon = if *private { Icon::Lock } else { Icon::Hash };
            widgets::paint_icon(ui, icon, icon_center, 15.0, color);
        }
        ConvKind::Im { user } => {
            let found = ws.user(user);
            let avatar = Rect::from_center_size(icon_center, Vec2::splat(20.0));
            widgets::paint_avatar(
                ui,
                avatar,
                found.and_then(|u| u.avatar.as_deref()),
                user,
                found.map_or("?", |u| u.label()),
                5.0,
            );
            if found.is_none_or(|u| !u.is_app()) {
                widgets::presence_dot(ui, avatar.right_bottom() - vec2(1.0, 1.0), 3.5, ws.is_active(user), background);
            }
            if *user == ws.self_id {
                suffix = Some("you");
            }
        }
        ConvKind::Mpim => {
            let others = conversation.members.iter().filter(|m| **m != ws.self_id).count().max(2);
            let tile = Rect::from_center_size(icon_center, Vec2::splat(20.0));
            ui.painter()
                .rect_filled(tile, CornerRadius::same(5), egui::Color32::from_white_alpha(30));
            ui.painter().text(
                tile.center(),
                Align2::CENTER_CENTER,
                others.to_string(),
                theme::bold(12.0),
                color,
            );
        }
    }
    let label_left = row.left() + ITEM_LABEL;
    let huddle = ws.huddle(&conversation.id).is_some();
    let badge_room = if conversation.mentions > 0 || huddle { 36.0 } else { 8.0 };
    let clip = Rect::from_min_max(pos2(label_left, row.top()), pos2(row.right() - badge_room, row.bottom()));
    let title = ws.title(conversation);
    let response = widgets::named(response, &title);
    let galley = ui.painter().layout_no_wrap(title, font, color);
    let title_width = galley.size().x;
    ui.painter()
        .with_clip_rect(clip)
        .galley(pos2(label_left, row.center().y - galley.size().y / 2.0), galley, color);
    if let Some(suffix) = suffix {
        ui.painter().with_clip_rect(clip).text(
            pos2(label_left + title_width + 6.0, row.center().y),
            Align2::LEFT_CENTER,
            suffix,
            theme::regular(15.0),
            theme::chrome().sidebar_text.gamma_multiply(0.75),
        );
    }
    if huddle && conversation.mentions == 0 {
        widgets::paint_icon(ui, Icon::Headphones, pos2(row.right() - 16.0, row.center().y), 14.0, color);
    }
    if conversation.mentions > 0 {
        widgets::badge(
            ui,
            pos2(row.right() - 6.0, row.center().y),
            conversation.mentions,
            theme::chrome().badge,
            theme::chrome().badge_text,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dm(id: &str, user: &str, latest: &str, unread: bool) -> Conversation {
        let mut c = Conversation::from_json(&serde_json::json!({ "id": id, "is_im": true, "user": user })).unwrap();
        c.latest = latest.to_owned();
        c.has_unreads = unread;
        c
    }

    #[test]
    fn unread_dms_come_first_and_the_self_dm_last() {
        let me = dm("D0", "U0", "9", true);
        let old_read = dm("D1", "U1", "1", false);
        let new_read = dm("D2", "U2", "5", false);
        let old_unread = dm("D3", "U3", "2", true);
        let mut mentioned = dm("D4", "U4", "3", false);
        mentioned.mentions = 1;
        let mut dms = vec![&me, &old_read, &new_read, &old_unread, &mentioned];
        sort_dms("U0", &mut dms);
        let order: Vec<&str> = dms.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, ["D4", "D3", "D2", "D1", "D0"]);
    }
}
