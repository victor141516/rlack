//! Slack's Directories page in the main pane: the workspace's people (a
//! grid of cards), channels (search, filter, join or leave, open one) and
//! user groups; and the Create a channel dialog.

use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Id, Layout, Popup, Rect, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, pos2, vec2,
};

use super::view::{DirectoryTab, Membership, Modal, NewChannel, ViewState};
use super::{Action, widgets};
use crate::backend::{ChannelKind, ChannelSort};
use crate::model::{ChannelInfo, User, UserGroup};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// Slack's longest channel name.
const MAX_NAME: usize = 80;

/// The widest the page's content gets, and its least side margin.
const MAX_WIDTH: f32 = 968.0;
const MIN_MARGIN: f32 = 24.0;
/// A channel or user group row of the bordered list.
const ROW: f32 = 79.0;
/// The People directory's cards: their least width, the gap between
/// them, and the name and title under the picture.
const CARD: f32 = 180.0;
const CARD_GAP: f32 = 16.0;
const CARD_TEXT: f32 = 58.0;

const TABS: [DirectoryTab; 3] = [DirectoryTab::People, DirectoryTab::Channels, DirectoryTab::Groups];

const MEMBERSHIPS: [(Membership, &str); 3] = [
    (Membership::All, "All channels"),
    (Membership::Mine, "My channels"),
    (Membership::Others, "Other channels"),
];

const KINDS: [(ChannelKind, &str); 4] = [
    (ChannelKind::Any, "Any channel type"),
    (ChannelKind::Public, "Public channels"),
    (ChannelKind::Private, "Private channels"),
    (ChannelKind::Archived, "Archived channels"),
];

const SORTS: [(ChannelSort, &str); 4] = [
    (ChannelSort::AToZ, "A to Z"),
    (ChannelSort::ZToA, "Z to A"),
    (ChannelSort::MostMembers, "Most members"),
    (ChannelSort::FewestMembers, "Fewest members"),
];

enum Outcome {
    Stay,
    Close,
}

/// A tab's name, as the page and the recent places write it.
pub(super) fn tab_label(tab: DirectoryTab) -> &'static str {
    match tab {
        DirectoryTab::People => "People",
        DirectoryTab::Channels => "Channels",
        DirectoryTab::Groups => "User Groups",
    }
}

pub fn page(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    widgets::page_title(ui, "Directories");
    let selected = TABS.iter().position(|tab| *tab == view.directory.tab).unwrap_or(1);
    if let Some(index) = widgets::tab_row(ui, &TABS.map(tab_label), selected) {
        actions.push(Action::Directory(TABS[index]));
    }
    widgets::hline(ui, theme::DIVIDER);
    match view.directory.tab {
        DirectoryTab::People => people(ui, ws, view, actions),
        DirectoryTab::Channels => channels(ui, ws, view, actions),
        DirectoryTab::Groups => groups(ui, ws, view),
    }
}

/// The page's centred column of `rect`: Slack's width at most.
fn column(rect: Rect) -> Rect {
    let margin = ((rect.width() - MAX_WIDTH) / 2.0).max(MIN_MARGIN);
    Rect::from_min_max(pos2(rect.left() + margin, rect.top()), pos2(rect.right() - margin, rect.bottom()))
}

/// Runs `contents` in the page's column, below what came before.
fn in_column<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = column(ui.available_rect_before_wrap());
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)), contents)
        .inner
}

/// A tab's search field, with a button on its right if any, over the
/// pane-wide line; true for the button when clicked.
fn search_bar(ui: &mut Ui, text: &mut String, hint: &str, button: Option<&str>) -> (egui::Response, bool) {
    ui.add_space(16.0);
    let (field, clicked) = in_column(ui, |ui| {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::right_to_left(Align::Center), |ui| {
            let clicked = button.is_some_and(|label| widgets::outline_button(ui, label).clicked());
            if button.is_some() {
                ui.add_space(16.0);
            }
            let field = widgets::search_field(ui, text, hint, Id::unique(("directory-search", hint)));
            (field, clicked)
        })
        .inner
    });
    if ui.memory(|memory| memory.focused().is_none()) {
        field.request_focus();
    }
    ui.add_space(16.0);
    widgets::hline(ui, theme::DIVIDER);
    (field, clicked)
}

/// A spinner, or a title and a line centred in what is left of the pane.
fn placeholder(ui: &mut Ui, loading: bool, title: &str, line: &str) {
    let rect = ui.available_rect_before_wrap();
    if loading {
        ui.put(
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 60.0), Vec2::splat(24.0)),
            egui::Spinner::new().size(24.0).color(theme::MUTED),
        );
        return;
    }
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(title).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(line).font(theme::regular(14.0)).color(theme::MUTED));
    });
}

// --- Channels

fn channels(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let state = &mut view.directory;
    let directory = &ws.directory;
    let mut query = directory.query.clone();
    let (field, create) = search_bar(ui, &mut state.channels, "Search for channels", Some("Create Channel"));
    if create {
        view.modal = Some(Modal::CreateChannel(NewChannel::default()));
    }
    let state = &mut view.directory;
    if field.changed() {
        state.channels.trim().clone_into(&mut query.text);
    }

    ui.add_space(16.0);
    in_column(ui, |ui| {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            choice(ui, &MEMBERSHIPS, &mut state.membership);
            choice(ui, &KINDS, &mut query.kind);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                choice(ui, &SORTS, &mut query.sort);
            });
        });
    });
    if query != directory.query {
        actions.push(Action::BrowseChannels(query));
    }
    ui.add_space(10.0);

    let membership = state.membership;
    let items: Vec<&ChannelInfo> = directory
        .items
        .iter()
        .filter(|item| match membership {
            Membership::All => true,
            Membership::Mine => item.is_member,
            Membership::Others => !item.is_member,
        })
        .collect();
    let more = directory.page < directory.pages;
    if items.is_empty() && !more {
        let text = directory.query.text.as_str();
        let title = if text.is_empty() {
            "No channels to show".to_owned()
        } else {
            format!("No results for “{text}”")
        };
        placeholder(ui, directory.loading, &title, "Try another name, or create a new channel.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("directory-channels")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            in_column(ui, |ui| {
                bordered(ui, items.len(), |ui, index| {
                    if channel_row(ui, items[index], actions) {
                        actions.push(Action::Open(items[index].id.clone()));
                    }
                });
                if directory.loading {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                    ui.put(
                        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                        egui::Spinner::new().size(18.0).color(theme::MUTED),
                    );
                } else if more {
                    // The end of the list came into view: the next page.
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                    if ui.is_rect_visible(rect) {
                        actions.push(Action::MoreChannels);
                    }
                }
                ui.add_space(24.0);
            });
        });
}

/// Slack's filter button: the chosen option and a chevron, opening the
/// options.
fn choice<T: Copy + PartialEq>(ui: &mut Ui, options: &[(T, &str)], value: &mut T) {
    let label = options
        .iter()
        .find(|(option, _)| option == value)
        .map_or("", |(_, label)| label);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::bold(13.0), theme::TEXT_STRONG);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 28.0), Sense::click());
    let fill = if response.hovered() {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0, theme::BUTTON_BORDER),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::TEXT_STRONG,
    );
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(rect.right() - 16.0, rect.center().y), 14.0, theme::TEXT);
    let response = widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand);
    Popup::menu(&response).width(200.0).show(|ui| {
        for (option, text) in options {
            if ui.selectable_label(*option == *value, *text).clicked() {
                *value = *option;
                ui.close();
            }
        }
    });
}

/// `count` rows of [`ROW`] in a rounded box, lines between them.
fn bordered(ui: &mut Ui, count: usize, mut row: impl FnMut(&mut Ui, usize)) {
    let top = ui.cursor().top();
    for index in 0..count {
        if index > 0 {
            widgets::hline(ui, theme::DIVIDER);
        }
        row(ui, index);
    }
    let rect = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right(), ui.cursor().top()));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, theme::DIVIDER),
        StrokeKind::Inside,
    );
}

/// One channel: its name, then whether we are in it, its members and its
/// purpose; Join or Leave and View on hover. True when it was clicked.
fn channel_row(ui: &mut Ui, item: &ChannelInfo, actions: &mut Vec<Action>) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(7), theme::MESSAGE_HOVER);
    }
    let icon = if item.archived {
        Icon::Archive
    } else if item.private {
        Icon::Lock
    } else {
        Icon::Hash
    };
    let name_y = rect.top() + 27.0;
    widgets::paint_icon(ui, icon, pos2(rect.left() + 24.0, name_y), 14.0, theme::TEXT_STRONG);
    ui.painter().text(
        pos2(rect.left() + 34.0, name_y),
        Align2::LEFT_CENTER,
        &item.name,
        theme::bold(15.0),
        theme::TEXT_STRONG,
    );

    let buttons_width = if hovered { 150.0 } else { 0.0 };
    let detail_clip = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.top()),
        pos2(rect.right() - 16.0 - buttons_width, rect.bottom()),
    );
    let detail_y = rect.top() + 51.0;
    let mut x = rect.left() + 18.0;
    let painter = ui.painter().with_clip_rect(detail_clip);
    if item.archived {
        x = painter
            .text(pos2(x, detail_y), Align2::LEFT_CENTER, "Archived", theme::regular(13.0), theme::MUTED)
            .right();
        x = dot(&painter, x, detail_y);
    } else if item.is_member {
        widgets::paint_icon(ui, Icon::Check, pos2(x + 5.0, detail_y), 11.0, theme::PRESENCE);
        let joined = painter.text(
            pos2(x + 14.0, detail_y),
            Align2::LEFT_CENTER,
            "Joined",
            theme::regular(13.0),
            theme::PRESENCE,
        );
        x = dot(&painter, joined.right(), detail_y);
    }
    let members = if item.members == 1 {
        "1 member".to_owned()
    } else {
        format!("{} members", item.members)
    };
    x = painter
        .text(pos2(x, detail_y), Align2::LEFT_CENTER, members, theme::regular(13.0), theme::TEXT)
        .right();
    if !item.purpose.is_empty() {
        x = dot(&painter, x, detail_y);
        let purpose = crate::richtext::decode_entities(&item.purpose).replace('\n', " ");
        painter.text(pos2(x, detail_y), Align2::LEFT_CENTER, purpose, theme::regular(13.0), theme::TEXT);
    }

    if hovered {
        let area = Rect::from_min_max(
            pos2(rect.right() - 16.0 - buttons_width, rect.top()),
            rect.right_bottom() - vec2(16.0, 0.0),
        );
        let mut buttons = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::right_to_left(Align::Center)));
        if item.is_member {
            if widgets::outline_button(&mut buttons, "Leave").clicked() {
                actions.push(Action::Membership {
                    channel: item.id.clone(),
                    join: false,
                });
            }
        } else if !item.archived && widgets::primary_button(&mut buttons, "Join", theme::SEND, true).clicked() {
            actions.push(Action::Membership {
                channel: item.id.clone(),
                join: true,
            });
        }
        if widgets::outline_button(&mut buttons, "View").clicked() {
            return true;
        }
    }
    widgets::named(response, &item.name)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// A middle dot between details; returns where the next one starts.
fn dot(painter: &egui::Painter, x: f32, y: f32) -> f32 {
    painter
        .text(pos2(x + 6.0, y), Align2::LEFT_CENTER, "·", theme::bold(13.0), theme::MUTED)
        .right()
        + 6.0
}

// --- People

/// Whether the People directory lists `user` for the lowercased `query`:
/// deleted people and bots only when searched for.
fn listed(user: &User, query: &str) -> bool {
    if query.is_empty() {
        return !user.deleted && !user.is_app();
    }
    [user.label(), user.real_name.as_str(), user.name.as_str(), user.title.as_str()]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
}

fn people(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    search_bar(ui, &mut view.directory.people, "Search for people", None);
    let query = view.directory.people.trim().to_lowercase();
    let found: Vec<&User> = ws
        .everyone
        .ids
        .iter()
        .filter_map(|id| ws.users.get(id))
        .filter(|user| listed(user, &query))
        .collect();
    if found.is_empty() {
        let title = if query.is_empty() {
            "No one to show".to_owned()
        } else {
            format!("No results for “{}”", view.directory.people.trim())
        };
        placeholder(ui, ws.everyone.loading, &title, "Try another name or title.");
        return;
    }

    let width = column(ui.available_rect_before_wrap()).width();
    let columns = (((width + CARD_GAP) / (CARD + CARD_GAP)).floor() as usize).max(1);
    let card = (width - CARD_GAP * (columns - 1) as f32) / columns as f32;
    let row_height = card + CARD_TEXT + CARD_GAP;
    let rows = found.len().div_ceil(columns);
    ui.add_space(20.0);
    egui::ScrollArea::vertical()
        .id_salt("directory-people")
        .auto_shrink(false)
        .show_rows(ui, row_height, rows, |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            in_column(ui, |ui| {
                for row in range {
                    let (line, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
                    for (index, user) in found.iter().skip(row * columns).take(columns).enumerate() {
                        let left = line.left() + index as f32 * (card + CARD_GAP);
                        let rect = Rect::from_min_size(pos2(left, line.top()), vec2(card, card + CARD_TEXT));
                        if person_card(ui, ws, user, rect) {
                            actions.push(Action::ShowProfile(user.id.clone()));
                        }
                    }
                }
            });
        });
}

/// A person's card: a large picture, then the name with their presence
/// and the title. True when clicked.
fn person_card(ui: &mut Ui, ws: &Workspace, user: &User, rect: Rect) -> bool {
    let response = ui.interact(rect, Id::unique(("person-card", &user.id)), Sense::click());
    let picture = Rect::from_min_size(rect.min, Vec2::splat(rect.width()));
    let label = user.label();
    widgets::paint_avatar(
        ui,
        picture,
        user.avatar_large.as_deref().or(user.avatar.as_deref()),
        &user.id,
        label,
        8.0,
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(picture, CornerRadius::same(8), Color32::from_black_alpha(40));
    }
    let painter = ui.painter().with_clip_rect(rect);
    let name_y = picture.bottom() + 18.0;
    let name_color = if user.deleted { theme::MUTED } else { theme::TEXT_STRONG };
    let name = painter.text(
        pos2(rect.left(), name_y),
        Align2::LEFT_CENTER,
        label,
        theme::bold(15.0),
        name_color,
    );
    if !user.is_app() && !user.deleted {
        widgets::presence_dot(
            ui,
            pos2((name.right() + 9.0).min(rect.right() - 5.0), name_y),
            4.0,
            ws.is_active(&user.id),
            theme::MAIN_BG,
        );
    }
    let detail = if user.deleted {
        "Deactivated account"
    } else {
        user.title.as_str()
    };
    painter.text(
        pos2(rect.left(), name_y + 21.0),
        Align2::LEFT_CENTER,
        detail,
        theme::regular(13.0),
        theme::MUTED,
    );
    widgets::named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

// --- User groups

fn groups(ui: &mut Ui, ws: &Workspace, view: &mut ViewState) {
    search_bar(ui, &mut view.directory.groups, "Search user groups", None);
    let query = view.directory.groups.trim().to_lowercase();
    let found: Vec<&UserGroup> = ws
        .groups
        .items
        .iter()
        .filter(|group| {
            !group.disabled
                && (query.is_empty()
                    || group.name.to_lowercase().contains(&query)
                    || group.handle.to_lowercase().contains(&query))
        })
        .collect();
    if found.is_empty() {
        if query.is_empty() {
            placeholder(
                ui,
                ws.groups.loading,
                "No user groups yet",
                "User groups let you reach a whole team at once, like @design or @engineering.",
            );
        } else {
            let title = format!("No results for “{}”", view.directory.groups.trim());
            placeholder(ui, ws.groups.loading, &title, "Try another name or handle.");
        }
        return;
    }
    ui.add_space(20.0);
    egui::ScrollArea::vertical()
        .id_salt("directory-groups")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            in_column(ui, |ui| {
                bordered(ui, found.len(), |ui, index| group_row(ui, found[index]));
                ui.add_space(24.0);
            });
        });
}

/// One user group: its name, then its handle, members and description.
fn group_row(ui: &mut Ui, group: &UserGroup) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let name_y = rect.top() + 27.0;
    let painter = ui.painter().with_clip_rect(rect.shrink2(vec2(16.0, 0.0)));
    widgets::paint_icon(ui, Icon::Users, pos2(rect.left() + 26.0, name_y), 15.0, theme::TEXT_STRONG);
    painter.text(
        pos2(rect.left() + 40.0, name_y),
        Align2::LEFT_CENTER,
        &group.name,
        theme::bold(15.0),
        theme::TEXT_STRONG,
    );
    let detail_y = rect.top() + 51.0;
    let mut x = painter
        .text(
            pos2(rect.left() + 18.0, detail_y),
            Align2::LEFT_CENTER,
            format!("@{}", group.handle),
            theme::regular(13.0),
            theme::TEXT,
        )
        .right();
    x = dot(&painter, x, detail_y);
    let members = if group.members == 1 {
        "1 member".to_owned()
    } else {
        format!("{} members", group.members)
    };
    x = painter
        .text(pos2(x, detail_y), Align2::LEFT_CENTER, members, theme::regular(13.0), theme::TEXT)
        .right();
    if !group.description.is_empty() {
        x = dot(&painter, x, detail_y);
        painter.text(
            pos2(x, detail_y),
            Align2::LEFT_CENTER,
            group.description.replace('\n', " "),
            theme::regular(13.0),
            theme::TEXT,
        );
    }
}

// --- Create a channel

pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(Modal::CreateChannel(form)) = &mut view.modal else { return };
    if matches!(create(ctx, ws, form, actions), Outcome::Close) {
        view.modal = None;
    }
}

/// Slack's channel-name rules as typed: lowercase, spaces become hyphens,
/// at most 80 characters.
pub(super) fn normalize(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .take(MAX_NAME)
        .collect()
}

/// Whether Slack accepts the characters of `name` (letters, digits,
/// hyphens, underscores).
pub(super) fn valid(name: &str) -> bool {
    name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

fn create(ctx: &egui::Context, ws: &Workspace, form: &mut NewChannel, actions: &mut Vec<Action>) -> Outcome {
    let modal = egui::Modal::new(Id::unique("create-channel"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(520.0);
            let mut outcome = Outcome::Stay;
            if widgets::dialog_title(ui, "Create a channel", |_| {}) {
                outcome = Outcome::Close;
            }
            ui.add_space(18.0);

            widgets::field_label(ui, "Name");
            let name_id = Id::unique("create-channel-name");
            let field = ui.add(
                egui::TextEdit::singleline(&mut form.name)
                    .id(name_id)
                    .hint_text(egui::RichText::new("e.g. plan-budget").color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .char_limit(MAX_NAME)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin {
                        left: 30,
                        right: 40,
                        top: 9,
                        bottom: 9,
                    }),
            );
            super::textmenu::field(&field);
            if ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            if field.changed() {
                form.name = normalize(&form.name);
            }
            let icon = if form.private { Icon::Lock } else { Icon::Hash };
            widgets::paint_icon(ui, icon, pos2(field.rect.left() + 16.0, field.rect.center().y), 15.0, theme::MUTED);
            ui.painter().text(
                pos2(field.rect.right() - 12.0, field.rect.center().y),
                Align2::RIGHT_CENTER,
                (MAX_NAME - form.name.chars().count()).to_string(),
                theme::regular(14.0),
                theme::MUTED,
            );
            ui.add_space(6.0);
            let name = form.name.trim_matches('-');
            let error = if !valid(name) {
                Some("Channel names can't contain spaces, periods, or most punctuation. Try again?".to_owned())
            } else if ws.creating.name == name {
                ws.creating.error.clone()
            } else {
                None
            };
            match &error {
                Some(error) => ui.label(egui::RichText::new(error).font(theme::regular(13.0)).color(theme::DANGER)),
                None => ui.label(
                    egui::RichText::new(
                        "Channels are where conversations happen around a topic. Use a name that is easy to find and understand.",
                    )
                    .font(theme::regular(13.0))
                    .color(theme::MUTED),
                ),
            };
            ui.add_space(16.0);

            widgets::field_label(ui, "Description (optional)");
            let description = ui.add(
                egui::TextEdit::multiline(&mut form.description)
                    .hint_text(egui::RichText::new("What is this channel about?").color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            super::textmenu::field(&description);
            ui.add_space(16.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 48.0);
                    ui.label(egui::RichText::new("Make private").font(theme::bold(15.0)).color(theme::TEXT_STRONG));
                    ui.label(
                        egui::RichText::new(
                            "When a channel is set to private, it can only be viewed or joined by invitation.",
                        )
                        .font(theme::regular(13.0))
                        .color(theme::MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::toggle(ui, &mut form.private, "Make private");
                });
            });
            ui.add_space(24.0);

            let ready = !name.is_empty() && error.is_none() && !ws.creating.busy;
            let submit = ready && field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if ws.creating.busy { "Creating…" } else { "Create" };
                if widgets::primary_button(ui, label, theme::SEND, ready).clicked() || submit {
                    actions.push(Action::CreateChannel(NewChannel {
                        name: name.to_owned(),
                        private: form.private,
                        description: form.description.clone(),
                    }));
                }
                if widgets::outline_button(ui, "Cancel").clicked() {
                    outcome = Outcome::Close;
                }
            });
            outcome
        });
    if modal.should_close() {
        return Outcome::Close;
    }
    modal.inner
}
