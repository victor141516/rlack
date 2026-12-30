//! Block Kit's elements drawn as Slack draws them, in messages and in the
//! forms apps open: buttons, menus with their search, checkboxes, date and
//! time pickers, and text and file fields.

use chrono::{Datelike, Local, NaiveDate, NaiveTime};
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Id, Key, Popup, PopupCloseBehavior, Rect, Response, Sense,
    Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::text::Target;
use super::{attachments, widgets};
use crate::backend::{ChannelKind, ChannelQuery};
use crate::blockkit::{Among, ButtonStyle, Choice, Element, Field, Interaction, Kind, Origin, TextKind, element_key};
use crate::fold::fold;
use crate::model::ConvKind;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

/// How wide menus and pickers are in a message.
pub const MENU: f32 = 200.0;
/// A menu's list shows this many rows at most.
const MOST: usize = 100;
/// Menus with more options than this have a search field.
const UNSEARCHED: usize = 8;
/// How long typing rests before an app that follows it hears, in seconds.
const QUIET: f64 = 0.5;

fn field_id(origin: &Origin, element: &Element) -> Id {
    Id::unique(("block-field", element_key(origin, element)))
}

/// What is picked or typed in an element: its initial value until touched.
pub fn field(ctx: &Context, origin: &Origin, element: &Element) -> Field {
    ctx.data(|data| data.get_temp(field_id(origin, element))).unwrap_or_else(|| element.initial.clone())
}

pub fn keep(ctx: &Context, origin: &Origin, element: &Element, field: Field) {
    ctx.data_mut(|data| data.insert_temp(field_id(origin, element), field));
}

pub fn forget(ctx: &Context, origin: &Origin, element: &Element) {
    ctx.data_mut(|data| data.remove_temp::<Field>(field_id(origin, element)));
}

/// Draws an element; what using it leads to. Without an `origin` (a
/// message shown elsewhere, or not an app's) it is greyed and does nothing.
pub fn element(ui: &mut Ui, ws: &Workspace, element: &Element, origin: Option<&Origin>, width: f32) -> Option<Target> {
    let Some(origin) = origin else {
        match &element.kind {
            Kind::Button { .. } | Kind::Workflow { .. } => drop(button(ui, &element.label, None)),
            Kind::Overflow => drop(widgets::icon_button(ui, Icon::Ellipsis, 16.0, 28.0, theme::MUTED, "More options")),
            _ => drop(closed_menu(ui, &label(ws, element, &element.initial), true, width, false)),
        }
        return None;
    };
    let act = |field: Field| {
        Some(Target::Use(Box::new(Interaction {
            origin: origin.clone(),
            element: element.clone(),
            field,
        })))
    };
    let acting = ws.apps.acting.contains(&element_key(origin, element));
    let mut field = field(ui.ctx(), origin, element);
    let mut target = None;
    match &element.kind {
        Kind::Button { style, .. } | Kind::Workflow { style, .. } => {
            let response = button(ui, &element.label, (!acting).then_some(*style));
            let pressed = !acting && response.on_hover_cursor(CursorIcon::PointingHand).clicked();
            return pressed.then(|| act(field)).flatten();
        }
        Kind::Overflow => {
            let response = widgets::icon_button(ui, Icon::Ellipsis, 16.0, 28.0, theme::TEXT, "More options");
            let mut picked = Field::default();
            menu(ui, ws, element, origin, &response, &mut picked, &mut target);
            return if picked.picked.is_empty() { target } else { act(picked) };
        }
        _ => {}
    }
    let before = field.clone();
    match &element.kind {
        Kind::Radio | Kind::Checkboxes => options(ui, element, &mut field),
        Kind::Date => date(ui, element, &mut field, width),
        Kind::Time => time(ui, ws, element, origin, &mut field, width),
        Kind::DateTime => date_time(ui, ws, element, origin, &mut field, width),
        Kind::Text(kind) => {
            if text(ui, element, origin, *kind, &mut field, width) {
                keep(ui.ctx(), origin, element, field.clone());
                return act(field);
            }
        }
        Kind::Files => return files(ui, ws, element, origin),
        _ => {
            let empty = field.picked.is_empty();
            let response = closed_menu(ui, &label(ws, element, &field), empty, width, true);
            menu(ui, ws, element, origin, &response, &mut field, &mut target);
        }
    }
    if field != before {
        keep(ui.ctx(), origin, element, field.clone());
        let whole = element.kind != Kind::DateTime || field.date.is_some() == field.time.is_some();
        if element.dispatch && whole && !matches!(element.kind, Kind::Text(_)) {
            return act(field);
        }
    }
    target
}

/// What an element says it holds, or its placeholder.
fn label(ws: &Workspace, element: &Element, field: &Field) -> String {
    if !field.picked.is_empty() {
        return field.picked.iter().map(|choice| name(ws, element, choice)).collect::<Vec<_>>().join(", ");
    }
    if !element.placeholder.is_empty() {
        return element.placeholder.clone();
    }
    match element.kind {
        Kind::People => "Select a person",
        Kind::Conversations(_) => "Select a conversation",
        Kind::Date => "Select a date",
        Kind::Time => "Select a time",
        _ if element.multi => "Select options",
        _ => "Select an option",
    }
    .to_owned()
}

fn name(ws: &Workspace, element: &Element, choice: &Choice) -> String {
    match element.kind {
        Kind::People => ws.user_label(&choice.value),
        Kind::Conversations(_) => match ws.conversation(&choice.value) {
            Some(conversation) if !conversation.is_channel() => ws.title(conversation),
            Some(conversation) => format!("#{}", conversation.name),
            None => {
                let found = ws.directory.items.iter().find(|channel| channel.id == choice.value);
                found.map_or_else(|| choice.label.clone(), |channel| format!("#{}", channel.name))
            }
        },
        _ => choice.label.clone(),
    }
}

/// A Block Kit button: green primary, red danger, outlined default; greyed
/// (`None`) where or while it can't be pressed.
fn button(ui: &mut Ui, label: &str, style: Option<ButtonStyle>) -> Response {
    let (fill, text, stroke) = match style {
        None => (theme::BUTTON_DISABLED_BG, theme::TEXT_SECONDARY, Stroke::NONE),
        Some(ButtonStyle::Primary) => (theme::SEND, Color32::WHITE, Stroke::NONE),
        Some(ButtonStyle::Danger) => (Color32::TRANSPARENT, theme::DANGER, Stroke::new(1.0, theme::BUTTON_BORDER)),
        Some(ButtonStyle::Default) => {
            (Color32::TRANSPARENT, theme::TEXT_STRONG, Stroke::new(1.0, theme::BUTTON_BORDER))
        }
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), theme::bold(13.0), text);
    let sense = if style.is_some() { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 28.0), sense);
    ui.painter().rect(rect, CornerRadius::same(4), fill, stroke, StrokeKind::Inside);
    if style.is_some() && response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), Color32::from_white_alpha(14));
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, text);
    widgets::named(response, label)
}

/// A menu's box: what it holds, cut to fit, and the chevron.
fn closed_menu(ui: &mut Ui, label: &str, empty: bool, width: f32, live: bool) -> Response {
    let sense = if live { Sense::click() } else { Sense::hover() };
    // As tall as the buttons beside it, or as a form's text fields.
    let height = if width > MENU { 34.0 } else { 28.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    let fill = match (live, response.hovered()) {
        (false, _) => theme::BUTTON_DISABLED_BG,
        (true, true) => Color32::from_white_alpha(10),
        (true, false) => Color32::TRANSPARENT,
    };
    ui.painter().rect(rect, CornerRadius::same(4), fill, Stroke::new(1.0, theme::BUTTON_BORDER), StrokeKind::Inside);
    let color = if empty || !live { theme::PLACEHOLDER } else { theme::TEXT_STRONG };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), theme::regular(14.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 40.0);
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0), galley, color);
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(rect.right() - 16.0, rect.center().y), 14.0, theme::MUTED);
    let response = widgets::named(response, label);
    if live { response.on_hover_cursor(CursorIcon::PointingHand) } else { response }
}

/// A menu just opened: its search field takes the keyboard.
#[derive(Clone, Default)]
struct Opened;

/// The list a menu opens under `anchor`, with a search field when it is
/// long or comes from elsewhere.
fn menu(
    ui: &Ui,
    ws: &Workspace,
    element: &Element,
    origin: &Origin,
    anchor: &Response,
    field: &mut Field,
    target: &mut Option<Target>,
) {
    let search = !matches!(element.kind, Kind::Select | Kind::Overflow) || element.options.len() > UNSEARCHED;
    let typed_id = anchor.id.with("typed");
    if anchor.clicked() {
        ui.data_mut(|data| {
            data.insert_temp(typed_id, String::new());
            data.insert_temp(typed_id, Opened);
        });
    }
    Popup::menu(anchor)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(anchor.rect.width().max(240.0))
        .show(|ui| {
            let mut typed: String = ui.data(|data| data.get_temp(typed_id)).unwrap_or_default();
            let mut enter = false;
            if search {
                let response = widgets::search_field(ui, &mut typed, "Search", typed_id.with("field"));
                enter = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                let opened = ui.data_mut(|data| {
                    data.insert_temp(typed_id, typed.clone());
                    data.remove_temp::<Opened>(typed_id)
                });
                if opened.is_some() {
                    response.request_focus();
                }
                ui.add_space(6.0);
            }
            let query = typed.trim();
            let (entries, wait) = entries(ws, element, origin, query, target);
            let mut picked = enter.then(|| entries.first().cloned()).flatten();
            // As tall as its rows, also when more arrive while it is open.
            egui::ScrollArea::vertical().max_height(280.0).min_scrolled_height(280.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // A single choice can be taken back.
                let clears = !element.multi && element.kind != Kind::Overflow && !field.picked.is_empty();
                if clears
                    && query.is_empty()
                    && widgets::menu_item(ui, "Clear selection", "", theme::MUTED).clicked()
                {
                    field.picked.clear();
                    ui.close();
                }
                let mut group = "";
                for choice in &entries {
                    if choice.group != group {
                        group = &choice.group;
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(group).font(theme::bold(13.0)).color(theme::MUTED));
                        ui.add_space(2.0);
                    }
                    let on = field.picked.iter().any(|picked| picked.value == choice.value);
                    let icon = (on && element.kind != Kind::Overflow).then_some(Icon::Check);
                    let row = widgets::icon_menu_item(ui, icon, &choice.label, &choice.description, theme::TEXT_STRONG);
                    if row.clicked() {
                        picked = Some(choice.clone());
                    }
                }
                if entries.is_empty() {
                    let line = if wait { "Searching…" } else { "No results" };
                    ui.label(egui::RichText::new(line).font(theme::regular(14.0)).color(theme::MUTED));
                }
            });
            if let Some(choice) = picked {
                let at = field.picked.iter().position(|picked| picked.value == choice.value);
                match at {
                    Some(at) if element.multi => drop(field.picked.remove(at)),
                    _ if element.multi => field.picked.push(choice),
                    _ => {
                        field.picked = vec![choice];
                        ui.close();
                    }
                }
            }
        });
}

/// A menu's rows for what is typed, and whether more are on their way; what
/// to ask Slack or the app for goes in `target`.
fn entries(
    ws: &Workspace,
    element: &Element,
    origin: &Origin,
    query: &str,
    target: &mut Option<Target>,
) -> (Vec<Choice>, bool) {
    let wanted = query.trim_start_matches(['@', '#']).to_lowercase();
    let folded = fold(&wanted);
    let matches = |label: &str| fold(label).contains(&folded);
    match element.kind {
        Kind::External { least } => {
            if query.chars().count() < least {
                return (Vec::new(), false);
            }
            let suggestions = &ws.apps.suggestions;
            let asked = suggestions.key == element_key(origin, element);
            if !asked || suggestions.query != query {
                *target = Some(Target::Suggest(Box::new(Interaction {
                    origin: origin.clone(),
                    element: element.clone(),
                    field: Field { text: query.to_owned(), ..Field::default() },
                })));
            }
            let options = if asked { suggestions.options.clone() } else { Vec::new() };
            (options, !asked || suggestions.loading)
        }
        Kind::People => {
            if !wanted.is_empty() && ws.people.0 != wanted {
                *target = Some(Target::SearchPeople(wanted.clone()));
            }
            let found = ws.users.values().filter(|user| !user.deleted && !user.is_app());
            let found = found.filter(|user| matches(user.label()) || matches(&user.real_name) || matches(&user.name));
            let mut found: Vec<Choice> = found.map(|user| Choice::named(&user.id, user.label().to_owned())).collect();
            found.sort_by_cached_key(|choice| choice.label.to_lowercase());
            found.truncate(MOST);
            (found, false)
        }
        Kind::Conversations(among) => {
            let mut found: Vec<Choice> = ws
                .conversations
                .iter()
                .filter(|conversation| !conversation.is_archived && listed(among, &conversation.kind))
                .filter(|conversation| conversation.is_member || !conversation.is_channel())
                .map(|conversation| Choice::named(&conversation.id, name(ws, element, &Choice::id(&conversation.id))))
                .filter(|choice| matches(&choice.label))
                .collect();
            // Public channels you aren't in come from Slack's search.
            if among.public && !wanted.is_empty() {
                let search = ChannelQuery { text: wanted.clone(), kind: ChannelKind::Public, ..ChannelQuery::default() };
                if ws.directory.query == search {
                    for channel in &ws.directory.items {
                        if found.iter().all(|choice| choice.value != channel.id) {
                            found.push(Choice::named(&channel.id, format!("#{}", channel.name)));
                        }
                    }
                } else {
                    *target = Some(Target::SearchChannels(search));
                }
            }
            found.sort_by_cached_key(|choice| choice.label.to_lowercase());
            found.truncate(MOST);
            (found, false)
        }
        _ => {
            let found = element.options.iter().filter(|choice| matches(&choice.label));
            (found.take(MOST).cloned().collect(), false)
        }
    }
}

fn listed(among: Among, kind: &ConvKind) -> bool {
    match kind {
        ConvKind::Channel { private: true } => among.private,
        ConvKind::Channel { private: false } => among.public,
        ConvKind::Im { .. } => among.im,
        ConvKind::Mpim => among.mpim,
    }
}

/// Radio buttons or checkboxes, one to a line.
fn options(ui: &mut Ui, element: &Element, field: &mut Field) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        // They keep their box under the pointer.
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.hovered.bg_stroke = widgets.inactive.bg_stroke;
        widgets.hovered.bg_fill = widgets.inactive.bg_fill;
        for choice in &element.options {
            let at = field.picked.iter().position(|picked| picked.value == choice.value);
            let label = egui::RichText::new(&choice.label).font(theme::regular(15.0)).color(theme::TEXT);
            if element.multi {
                let mut on = at.is_some();
                if ui.checkbox(&mut on, label).changed() {
                    match at {
                        Some(at) => drop(field.picked.remove(at)),
                        None => field.picked.push(choice.clone()),
                    }
                }
            } else if ui.radio(at.is_some(), label).clicked() {
                field.picked = vec![choice.clone()];
            }
            if !choice.description.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.label(egui::RichText::new(&choice.description).font(theme::regular(13.0)).color(theme::MUTED));
                });
            }
        }
    });
}

fn date_time(ui: &mut Ui, ws: &Workspace, element: &Element, origin: &Origin, field: &mut Field, width: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let half = (width - 8.0) / 2.0;
        date(ui, element, field, half);
        time(ui, ws, element, origin, field, half);
    });
}

/// A date and a time side by side, for a dialog of rlack's own.
pub fn moment(ui: &mut Ui, ws: &Workspace, name: &str, field: &mut Field, width: f32) {
    let origin = Origin::View { id: name.to_owned(), dialog: false, service: Default::default() };
    date_time(ui, ws, &Element::date_time(name), &origin, field, width);
}

/// A date, picked in a month's calendar.
fn date(ui: &mut Ui, element: &Element, field: &mut Field, width: f32) {
    const CELL: f32 = 34.0;
    let shown = match field.date {
        Some(date) => date.format("%B %-d, %Y").to_string(),
        None if element.placeholder.is_empty() => "Select a date".to_owned(),
        None => element.placeholder.clone(),
    };
    let response = closed_menu(ui, &shown, field.date.is_none(), width, true);
    let month_id = response.id.with("month");
    let today = Local::now().date_naive();
    if response.clicked() {
        ui.data_mut(|data| data.insert_temp(month_id, field.date.unwrap_or(today)));
    }
    Popup::menu(&response).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(CELL * 7.0).show(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let month = ui.data(|data| data.get_temp::<NaiveDate>(month_id)).unwrap_or(today);
        let first = month.with_day(1).unwrap_or(month);
        ui.horizontal(|ui| {
            let (title, _) = ui.allocate_exact_size(vec2(CELL * 5.0, CELL), Sense::hover());
            ui.painter().text(
                pos2(title.left() + 8.0, title.center().y),
                Align2::LEFT_CENTER,
                first.format("%B %Y").to_string(),
                theme::bold(15.0),
                theme::TEXT_STRONG,
            );
            for (icon, name, moved) in [
                (Icon::ArrowLeft, "Previous month", first.checked_sub_months(chrono::Months::new(1))),
                (Icon::ArrowRight, "Next month", first.checked_add_months(chrono::Months::new(1))),
            ] {
                if widgets::icon_button(ui, icon, 16.0, CELL, theme::MUTED, name).clicked()
                    && let Some(moved) = moved
                {
                    ui.data_mut(|data| data.insert_temp(month_id, moved));
                }
            }
        });
        ui.horizontal(|ui| {
            for day in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                let (rect, _) = ui.allocate_exact_size(vec2(CELL, 24.0), Sense::hover());
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, day, theme::regular(12.0), theme::MUTED);
            }
        });
        let before = i64::from(first.weekday().num_days_from_monday());
        for week in 0..6 {
            let start = first + chrono::Duration::days(week * 7 - before);
            if week > 0 && start.month() != first.month() {
                break;
            }
            ui.horizontal(|ui| {
                for day in 0..7 {
                    let day = start + chrono::Duration::days(day);
                    if day_cell(ui, day, day.month() == first.month(), field.date == Some(day), day == today, CELL) {
                        field.date = Some(day);
                        ui.close();
                    }
                }
            });
        }
        if field.date.is_some() && widgets::menu_item(ui, "Clear date", "", theme::MUTED).clicked() {
            field.date = None;
            ui.close();
        }
    });
}

fn day_cell(ui: &mut Ui, day: NaiveDate, inside: bool, chosen: bool, today: bool, size: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let cell = rect.shrink(2.0);
    if chosen {
        ui.painter().rect_filled(cell, CornerRadius::same(4), theme::MENU_HOVER);
    } else if response.hovered() {
        ui.painter().rect_filled(cell, CornerRadius::same(4), Color32::from_white_alpha(18));
    }
    let color = match (chosen, today, inside) {
        (true, _, _) => Color32::WHITE,
        (_, true, _) => theme::LINK,
        (_, _, true) => theme::TEXT,
        _ => theme::BORDER,
    };
    let font = if chosen || today { theme::bold(14.0) } else { theme::regular(14.0) };
    ui.painter().text(cell.center(), Align2::CENTER_CENTER, day.day(), font, color);
    widgets::named(response, &day.format("%B %-d, %Y").to_string()).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A time, picked from every quarter of an hour or typed.
fn time(ui: &mut Ui, ws: &Workspace, element: &Element, origin: &Origin, field: &mut Field, width: f32) {
    let shown = |time: NaiveTime| time.format("%-I:%M %p").to_string();
    let label = match field.time {
        Some(time) => shown(time),
        None if element.placeholder.is_empty() || element.kind == Kind::DateTime => "Select a time".to_owned(),
        None => element.placeholder.clone(),
    };
    let response = closed_menu(ui, &label, field.time.is_none(), width, true);
    let typed: String = ui.data(|data| data.get_temp(response.id.with("typed"))).unwrap_or_default();
    let value = |time: NaiveTime| time.format("%H:%M").to_string();
    let choice = |time: NaiveTime| Choice::named(&value(time), shown(time));
    let quarters = (0..96).filter_map(|quarter| NaiveTime::from_hms_opt(quarter / 4, quarter % 4 * 15, 0));
    let mut times: Vec<Choice> = quarters.map(choice).collect();
    if let Some(exact) = clock(&typed) {
        // Under what was typed, which "3:30 PM" doesn't hold for "15:30".
        times.retain(|time| time.value != value(exact));
        times.insert(0, Choice::named(&value(exact), format!("{} ({})", shown(exact), typed.trim())));
    }
    // The list is a menu's, over times for options.
    let list = element.listing(times);
    let mut picked = Field {
        picked: field.time.map(choice).into_iter().collect(),
        ..Field::default()
    };
    menu(ui, ws, &list, origin, &response, &mut picked, &mut None);
    field.time = picked.picked.first().and_then(|time| clock(&time.value));
}

/// `9:41`, `21:41` or `9:41 pm`.
fn clock(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_lowercase();
    let (text, late) = match (text.strip_suffix("pm"), text.strip_suffix("am")) {
        (Some(rest), _) => (rest.trim_end(), Some(true)),
        (_, Some(rest)) => (rest.trim_end(), Some(false)),
        _ => (text.as_str(), None),
    };
    let (hour, minute) = text.split_once(':').unwrap_or((text, "00"));
    if minute.len() != 2 {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let hour = match late {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(late) => hour % 12 + if late { 12 } else { 0 },
        None => hour,
    };
    NaiveTime::from_hms_opt(hour, minute.parse().ok()?, 0)
}

/// A text field; whether what is in it goes to the app now.
fn text(ui: &mut Ui, element: &Element, origin: &Origin, kind: TextKind, field: &mut Field, width: f32) -> bool {
    let lines = matches!(kind, TextKind::Paragraph | TextKind::Rich);
    let id = field_id(origin, element).with("text");
    let edit = if lines {
        egui::TextEdit::multiline(&mut field.text).desired_rows(4)
    } else {
        egui::TextEdit::singleline(&mut field.text)
    };
    let response = ui.add(
        edit.id(id)
            .hint_text(egui::RichText::new(&element.placeholder).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_width(width)
            .margin(vec2(10.0, 8.0)),
    );
    super::textmenu::field(&response);
    if response.changed() {
        keep(ui.ctx(), origin, element, field.clone());
    }
    if !element.dispatch {
        return false;
    }
    if !element.dispatch_typing {
        return !lines && response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    }
    let since = id.with("since");
    let now = ui.input(|input| input.time);
    if response.changed() {
        ui.data_mut(|data| data.insert_temp(since, now));
    }
    let Some(changed) = ui.data(|data| data.get_temp::<f64>(since)) else { return false };
    if now - changed < QUIET {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(QUIET - (now - changed)));
        return false;
    }
    ui.data_mut(|data| data.remove_temp::<f64>(since));
    true
}

/// A file field: the files given so far, and the button to add more.
fn files(ui: &mut Ui, ws: &Workspace, element: &Element, origin: &Origin) -> Option<Target> {
    let key = element_key(origin, element);
    let mut target = None;
    ui.vertical(|ui| {
        if let Some(files) = ws.staged.get(&key).filter(|files| !files.is_empty()) {
            let mut actions = Vec::new();
            attachments::staged_strip(ui, files, &key, &mut actions);
            target = actions.pop().map(|action| Target::Do(Box::new(action)));
            ui.add_space(8.0);
        }
        if widgets::outline_button(ui, "Upload File").clicked() {
            let pick = attachments::FileAction::Pick { key: key.clone() };
            target = Some(Target::Do(Box::new(super::Action::Files(pick))));
        }
    });
    target
}

/// Draws a labelled field: its label, the element, and its hint or what is
/// wrong with it.
pub fn input(
    ui: &mut Ui,
    ws: &Workspace,
    input: &crate::blockkit::Input,
    origin: Option<&Origin>,
    error: Option<&str>,
) -> Option<Target> {
    let mut label = egui::text::LayoutJob::default();
    let write = |job: &mut egui::text::LayoutJob, text: &str, font, color| {
        job.append(text, 0.0, egui::TextFormat::simple(font, color));
    };
    write(&mut label, &input.label, theme::bold(15.0), theme::TEXT_STRONG);
    if input.optional {
        write(&mut label, " (optional)", theme::regular(15.0), theme::MUTED);
    }
    ui.label(label);
    ui.add_space(6.0);
    let top = ui.cursor().top();
    let width = ui.available_width().min(600.0);
    let target = element(ui, ws, &input.element, origin, width);
    if error.is_some() && !matches!(input.element.kind, Kind::Radio | Kind::Checkboxes | Kind::Files) {
        let bottom = ui.min_rect().bottom();
        let around = Rect::from_min_max(pos2(ui.min_rect().left(), top), pos2(ui.min_rect().left() + width, bottom));
        ui.painter().rect_stroke(around, CornerRadius::same(4), Stroke::new(1.0, theme::DANGER), StrokeKind::Inside);
    }
    let (note, color) = match error {
        Some(error) => (error, theme::DANGER),
        None => (input.hint.as_str(), theme::MUTED),
    };
    if !note.is_empty() {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(note).font(theme::regular(13.0)).color(color));
    }
    target
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn typed_times() {
        let at = |text: &str| clock(text).map(|time| time.format("%H:%M").to_string());
        for (text, time) in [("9:41", "09:41"), ("21:05", "21:05"), ("9:41 pm", "21:41"), ("12am", "00:00"), ("12 PM", "12:00"), ("7", "07:00")] {
            assert_eq!(at(text).as_deref(), Some(time), "{text}");
        }
        for text in ["", "25:00", "9:4", "13 pm", "9:75", "later"] {
            assert_eq!(at(text), None, "{text}");
        }
    }
}
