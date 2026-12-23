//! The bar across the window's top: the history arrows (⌘[ and ⌘] on a
//! Mac, Alt+Left and Alt+Right elsewhere) and recent places, the search box, which searches
//! messages or jumps to any conversation or person (Ctrl+K) and lists the
//! recent places while empty, and help.

use egui::{
    Align2, Color32, CornerRadius, Frame, Id, Key, Modifiers, Popup, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, pos2,
    vec2,
};

use super::view::ViewState;
use super::{Action, widgets};
use crate::model::{ConvKind, Conversation};
use crate::theme::{self, Icon};
use crate::workspace::{Place, Workspace};

enum Hit<'a> {
    /// Search messages for the query.
    Search(String),
    Conversation(&'a Conversation, String),
    Person(String, String),
    /// A recent place, while the box is empty.
    Place(Place),
}

/// How many recent places the search box and the history button list.
const RECENT: usize = 8;

fn search_id() -> Id {
    Id::unique("top-search")
}

/// Puts `query` in the search box with the cursor after it and the
/// keyboard there, ready for the words to search for.
pub fn prefill(ctx: &egui::Context, view: &mut ViewState, query: String) {
    let id = search_id();
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(query.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    egui::TextEdit::store_state(ctx, id, state);
    ctx.memory_mut(|memory| memory.request_focus(id));
    view.search = query;
    view.search_index = 0;
}

/// Back and forward through the history as Slack binds them: ⌘[ and ⌘]
/// on a Mac (⌘← and ⌘→ too, away from text, where they move to the line's
/// ends), leaving ⌥← and ⌥→ to move by words; Alt+← and Alt+→ elsewhere,
/// where Ctrl moves by words.
fn history_keys(input: &mut egui::InputState, typing: bool) -> (bool, bool) {
    if cfg!(target_os = "macos") {
        let mut step = |bracket: Key, arrow: Key| {
            input.consume_key(Modifiers::COMMAND, bracket) || (!typing && input.consume_key(Modifiers::COMMAND, arrow))
        };
        (step(Key::OpenBracket, Key::ArrowLeft), step(Key::CloseBracket, Key::ArrowRight))
    } else {
        (
            input.consume_key(Modifiers::ALT, Key::ArrowLeft),
            input.consume_key(Modifiers::ALT, Key::ArrowRight),
        )
    }
}

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, rect: Rect, actions: &mut Vec<Action>) {
    let search_id = search_id();
    if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::K)) {
        ui.memory_mut(|memory| memory.request_focus(search_id));
    }
    if view.modal.is_none() && ui.input_mut(|input| input.consume_key(Modifiers::SHIFT, Key::Escape)) {
        actions.push(Action::MarkAllRead);
    }
    if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Comma)) {
        actions.push(Action::ShowPreferences);
    }
    let typing = ui
        .memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
    let step = ui.input_mut(|input| {
        let (back, forward) = history_keys(input, typing);
        if back {
            actions.push(Action::HistoryBack);
        }
        if forward {
            actions.push(Action::HistoryForward);
        }
        // Alt+↑ and Alt+↓ open the sidebar's row above or below.
        if input.consume_key(Modifiers::ALT, Key::ArrowUp) {
            Some(false)
        } else if input.consume_key(Modifiers::ALT, Key::ArrowDown) {
            Some(true)
        } else {
            None
        }
    });
    if let Some((row, action)) = step.and_then(|down| super::sidebar::step(ws, view, down)) {
        view.reveal = Some(row);
        actions.push(action);
    }
    let width = (rect.width() * 0.46).clamp(320.0, 720.0);
    let search = Rect::from_center_size(rect.center(), vec2(width, 28.0));

    let y = rect.center().y;
    history_buttons(ui, ws, pos2(search.left() - 88.0, y), actions);
    help_button(ui, pos2(rect.right() - 22.0, y), actions);

    let focused = ui.memory(|memory| memory.has_focus(search_id));
    ui.painter().rect_filled(
        search,
        CornerRadius::same(6),
        if focused { theme::POPUP_BG } else { theme::chrome().search_bg },
    );
    widgets::paint_icon(ui, Icon::Search, pos2(search.left() + 16.0, y), 14.0, theme::chrome().search_text);
    let mut field = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
        pos2(search.left() + 32.0, search.top() + 4.0),
        pos2(search.right() - 8.0, search.bottom() - 2.0),
    )));
    let team = if ws.team.name.is_empty() { &ws.creds.team_name } else { &ws.team.name };

    let hits = matches(ws, &view.search);
    let recent = view.search.trim().is_empty();
    let mut chosen: Option<usize> = None;
    if focused && !hits.is_empty() {
        ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                view.search_index = (view.search_index + 1) % hits.len();
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                view.search_index = (view.search_index + hits.len() - 1) % hits.len();
            }
            if input.consume_key(Modifiers::NONE, Key::Enter) {
                chosen = Some(view.search_index.min(hits.len() - 1));
            }
        });
    }
    let response = field.add(
        egui::TextEdit::singleline(&mut view.search)
            .id(search_id)
            .frame(Frame::NONE)
            .hint_text(
                egui::RichText::new(format!("Search {team}"))
                    .font(theme::regular(14.0))
                    .color(theme::chrome().search_text),
            )
            .font(theme::regular(14.0))
            .text_color(theme::TEXT_STRONG)
            .desired_width(f32::INFINITY),
    );
    super::textmenu::field(&response);
    if response.changed() {
        view.search_index = 0;
    }
    if focused && ui.input(|input| input.key_pressed(Key::Escape)) {
        view.search.clear();
        response.surrender_focus();
    }

    if (focused || response.has_focus()) && !hits.is_empty() {
        egui::Area::new(Id::unique("search-results"))
            .order(egui::Order::Foreground)
            .fixed_pos(search.left_bottom() + vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(theme::POPUP_BG)
                    .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                    .corner_radius(CornerRadius::same(8))
                    .shadow(ui.visuals().popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(6.0);
                        if recent {
                            let (heading, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
                            ui.painter().text(
                                pos2(heading.left() + 16.0, heading.center().y),
                                Align2::LEFT_CENTER,
                                "Recent places",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );
                        }
                        for (index, hit) in hits.iter().enumerate() {
                            let selected = index == view.search_index.min(hits.len() - 1);
                            if hit_row(ui, ws, hit, selected).clicked() {
                                chosen = Some(index);
                            }
                        }
                        ui.add_space(6.0);
                        let (foot, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                        ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, theme::BORDER_SOFT));
                        ui.painter().text(
                            pos2(foot.left() + 16.0, foot.center().y),
                            Align2::LEFT_CENTER,
                            "↑ ↓",
                            theme::bold(13.0),
                            theme::TEXT,
                        );
                        ui.painter().text(
                            pos2(foot.left() + 46.0, foot.center().y),
                            Align2::LEFT_CENTER,
                            "Select",
                            theme::regular(13.0),
                            theme::TEXT_SECONDARY,
                        );
                    });
            });
    }

    if let Some(index) = chosen
        && let Some(hit) = hits.get(index)
    {
        match hit {
            Hit::Search(query) => actions.push(Action::Search(query.clone())),
            Hit::Conversation(conversation, _) => actions.push(Action::Open(conversation.id.clone())),
            Hit::Person(id, _) => actions.push(Action::OpenDm(id.clone())),
            Hit::Place(place) => actions.push(Action::GoTo(place.clone())),
        }
        view.search.clear();
        ui.memory_mut(|memory| memory.surrender_focus(search_id));
    }
}

/// Back, forward, and the recent places, left of the search box from
/// `start` (the first button's centre).
fn history_buttons(ui: &mut Ui, ws: &Workspace, start: egui::Pos2, actions: &mut Vec<Action>) {
    let buttons = [
        (Icon::ArrowLeft, "Back in history", !ws.places.back.is_empty()),
        (Icon::ArrowRight, "Forward in history", !ws.places.forward.is_empty()),
        (Icon::Clock, "Show history", ws.places.recent.len() > 1),
    ];
    for (index, (icon, label, enabled)) in buttons.into_iter().enumerate() {
        let button = Rect::from_center_size(start + vec2(index as f32 * 32.0, 0.0), Vec2::splat(26.0));
        let response = ui.interact(button, Id::unique(("history", index)), Sense::click());
        if enabled && response.hovered() {
            ui.painter().rect_filled(button, CornerRadius::same(6), Color32::from_white_alpha(30));
        }
        let tint = Color32::from_white_alpha(if enabled { 220 } else { 90 });
        widgets::paint_icon(ui, icon, button.center(), 17.0, tint);
        let response = widgets::named(response, label).on_hover_text(label);
        if !enabled {
            continue;
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        match icon {
            Icon::ArrowLeft if response.clicked() => actions.push(Action::HistoryBack),
            Icon::ArrowRight if response.clicked() => actions.push(Action::HistoryForward),
            Icon::Clock => {
                Popup::menu(&response).width(320.0).show(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(egui::RichText::new("Recent").font(theme::regular(13.0)).color(theme::TEXT_SECONDARY));
                    // The place shown now leads the list; the others follow.
                    for place in ws.places.recent.iter().skip(1).take(RECENT) {
                        if hit_row(ui, ws, &Hit::Place(place.clone()), false).clicked() {
                            actions.push(Action::GoTo(place.clone()));
                            ui.close();
                        }
                    }
                });
            }
            _ => {}
        }
    }
}

/// The question mark: Slack's help, and reporting a problem with rlack.
fn help_button(ui: &mut Ui, center: egui::Pos2, actions: &mut Vec<Action>) {
    let button = Rect::from_center_size(center, Vec2::splat(26.0));
    let response = ui.interact(button, Id::unique("help"), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(button, CornerRadius::same(6), Color32::from_white_alpha(30));
    }
    widgets::paint_icon(ui, Icon::Help, center, 18.0, Color32::from_white_alpha(200));
    let response = widgets::named(response, "Help")
        .on_hover_text("Help")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    Popup::menu(&response).width(240.0).show(|ui| {
        for (label, url) in [
            ("Slack help center", "https://slack.com/help"),
            ("Report a problem", "https://github.com/victor141516/rlack/issues"),
        ] {
            if widgets::menu_item(ui, label, "↗", theme::TEXT).clicked() {
                actions.push(Action::OpenUrl(url.to_owned()));
                ui.close();
            }
        }
    });
}

/// One row of the search box's list or the history menu: an icon or
/// picture and the name; the chosen row lighter, with an "Enter" key cap.
fn hit_row(ui: &mut Ui, ws: &Workspace, hit: &Hit<'_>, selected: bool) -> egui::Response {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(row, 0.0, theme::SUGGESTION_SELECTED);
    }
    let center = pos2(row.left() + 24.0, row.center().y);
    let picture = |ui: &Ui, user: &str, name: &str| {
        let found = ws.users.get(user);
        widgets::paint_avatar(
            ui,
            Rect::from_center_size(center, Vec2::splat(20.0)),
            found.and_then(|u| u.avatar.as_deref()),
            user,
            name,
            4.0,
        );
    };
    let conversation = |ui: &Ui, conversation: &Conversation, title: &str| match conversation.im_user() {
        Some(user) => picture(ui, user, title),
        None => {
            let icon = match conversation.kind {
                ConvKind::Channel { private: true } => Icon::Lock,
                ConvKind::Mpim => Icon::Users,
                _ => Icon::Hash,
            };
            widgets::paint_icon(ui, icon, center, 15.0, theme::TEXT);
        }
    };
    let label = match hit {
        Hit::Search(query) => {
            widgets::paint_icon(ui, Icon::Search, center, 15.0, theme::TEXT);
            format!("Search for “{query}”")
        }
        Hit::Conversation(found, title) => {
            conversation(ui, found, title);
            title.clone()
        }
        Hit::Person(id, name) => {
            picture(ui, id, name);
            name.clone()
        }
        Hit::Place(place) => {
            let (icon, label) = match place {
                Place::Conversation(channel) => match ws.conversation(channel) {
                    Some(found) => {
                        let title = ws.title(found);
                        conversation(ui, found, &title);
                        let label = if found.im_user() == Some(ws.self_id.as_str()) {
                            format!("{title} (you)")
                        } else {
                            title
                        };
                        (None, label)
                    }
                    None => (Some(Icon::Hash), channel.clone()),
                },
                Place::Threads => (Some(Icon::Thread), "Threads".to_owned()),
                Place::Drafts => (Some(Icon::Pencil), "Drafts & sent".to_owned()),
                Place::Saved => (Some(Icon::Bookmark), "Saved".to_owned()),
                Place::Files => (Some(Icon::Files), "Files".to_owned()),
                Place::Search => (Some(Icon::Search), "Search results".to_owned()),
                Place::Directory(tab) => (Some(Icon::Users), format!("Directories · {}", super::browse::tab_label(*tab))),
            };
            if let Some(icon) = icon {
                widgets::paint_icon(ui, icon, center, 15.0, theme::TEXT);
            }
            label
        }
    };
    ui.painter().text(
        pos2(row.left() + 44.0, row.center().y),
        Align2::LEFT_CENTER,
        &label,
        theme::regular(15.0),
        theme::TEXT_STRONG,
    );
    if selected {
        let cap = ui.painter().layout_no_wrap("Enter".to_owned(), theme::bold(13.0), theme::TEXT_STRONG);
        let chip = Rect::from_min_size(
            pos2(row.right() - 16.0 - cap.size().x - 12.0, row.center().y - 11.0),
            vec2(cap.size().x + 12.0, 22.0),
        );
        ui.painter().rect_filled(chip, CornerRadius::same(4), theme::MAIN_BG);
        ui.painter().galley(chip.center() - cap.size() / 2.0, cap, theme::TEXT_STRONG);
    }
    widgets::named(response, &label).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The rows under the search box: the recent places while it is empty;
/// otherwise searching messages for the query first (last when it starts
/// with `#` or `@`, which ask for a conversation), then the conversations
/// and people whose names match.
fn matches<'a>(ws: &'a Workspace, query: &str) -> Vec<Hit<'a>> {
    let typed = query.trim();
    if typed.is_empty() {
        return ws.places.recent.iter().take(RECENT).cloned().map(Hit::Place).collect();
    }
    let jump = typed.starts_with(['#', '@']);
    let mut hits = conversation_matches(ws, typed);
    if jump {
        hits.push(Hit::Search(typed.to_owned()));
    } else {
        hits.insert(0, Hit::Search(typed.to_owned()));
    }
    hits
}

fn conversation_matches<'a>(ws: &'a Workspace, query: &str) -> Vec<Hit<'a>> {
    let query = query.to_lowercase();
    let query = query.trim_start_matches(['#', '@']);
    let mut hits: Vec<(bool, Hit<'a>)> = ws
        .conversations
        .iter()
        .filter(|c| (c.is_channel() && c.is_member && !c.is_archived) || c.is_dm())
        .filter_map(|c| {
            let title = ws.title(c);
            let lower = title.to_lowercase();
            lower
                .contains(query)
                .then(|| (lower.starts_with(query), Hit::Conversation(c, title)))
        })
        .collect();
    let dm_users: Vec<&str> = ws.conversations.iter().filter_map(Conversation::im_user).collect();
    for user in ws.users.values() {
        if user.deleted || dm_users.contains(&user.id.as_str()) {
            continue;
        }
        let label = user.label().to_lowercase();
        if label.contains(query) || user.name.to_lowercase().starts_with(query) {
            hits.push((label.starts_with(query), Hit::Person(user.id.clone(), user.label().to_owned())));
        }
    }
    hits.sort_by_key(|(prefix, _)| !*prefix);
    hits.into_iter().map(|(_, hit)| hit).take(10).collect()
}
