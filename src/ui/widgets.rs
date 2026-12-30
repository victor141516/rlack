//! Small pieces shared by the views: avatars, icon buttons, badges, and
//! Slack's way of writing times and days.

use chrono::{Datelike, Local, TimeZone};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Popup, Rect, RectAlign, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
    load::TexturePoll, pos2, vec2,
};

use crate::theme::{self, Icon};

/// A square picture with rounded corners, or the name's initial on a
/// colour of its own while the picture loads (or when there is none).
pub fn paint_avatar(ui: &Ui, rect: Rect, url: Option<&str>, key: &str, label: &str, radius: f32) {
    if let Some(url) = url {
        let image = egui::Image::new(url)
            .corner_radius(radius)
            .show_loading_spinner(false)
            .fit_to_exact_size(rect.size());
        if let Ok(TexturePoll::Ready { .. }) = image.load_for_size(ui.ctx(), rect.size()) {
            image.paint_at(ui, rect);
            return;
        }
    }
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius as u8), theme::initial_color(key));
    let initial: String = label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into());
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        theme::bold(rect.height() * 0.5),
        Color32::WHITE,
    );
}

pub fn avatar(ui: &mut Ui, url: Option<&str>, key: &str, label: &str, size: f32, radius: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    paint_avatar(ui, rect, url, key, label, radius);
    response
}

/// The green dot (active) or hollow ring (away) on a DM avatar.
pub fn presence_dot(ui: &Ui, center: egui::Pos2, radius: f32, active: bool, ring: Color32) {
    ui.painter().circle_filled(center, radius + 1.5, ring);
    if active {
        ui.painter().circle_filled(center, radius, theme::PRESENCE);
    } else {
        ui.painter()
            .circle_stroke(center, radius - 0.75, Stroke::new(1.5, theme::MUTED));
    }
}

/// Names a painted control for screen readers (and accessibility
/// actions), as egui's own widgets are named.
pub fn named(response: Response, label: &str) -> Response {
    let label = label.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
    response
}

/// A square button showing `icon`, with Slack's soft hover tile and
/// `label` as its tooltip and accessible name.
pub fn icon_button(ui: &mut Ui, icon: Icon, icon_size: f32, size: f32, tint: Color32, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    paint_icon_button(ui, rect, &response, icon, icon_size, tint);
    named(response, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

pub fn paint_icon_button(ui: &Ui, rect: Rect, response: &Response, icon: Icon, icon_size: f32, tint: Color32) {
    let hovered = response.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(18));
    }
    let tint = if hovered { brighten(tint) } else { tint };
    icon.image(tint, icon_size)
        .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(icon_size)));
}

pub fn paint_icon(ui: &Ui, icon: Icon, center: egui::Pos2, size: f32, tint: Color32) {
    icon.image(tint, size)
        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

pub(super) fn brighten(color: Color32) -> Color32 {
    let [r, g, b, a] = color.to_array();
    let up = |c: u8| c.saturating_add(40);
    Color32::from_rgba_unmultiplied(up(r), up(g), up(b), a)
}

/// A rounded count, as the sidebar marks mentions.
pub fn badge(ui: &Ui, right_center: egui::Pos2, count: u32, fill: Color32, text: Color32) -> Rect {
    let label = if count > 99 { "99+".to_owned() } else { count.to_string() };
    let galley = ui
        .painter()
        .layout_no_wrap(label, theme::bold(12.0), text);
    let width = (galley.size().x + 12.0).max(20.0);
    let rect = Rect::from_min_size(pos2(right_center.x - width, right_center.y - 9.0), vec2(width, 18.0));
    ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        text,
    );
    rect
}

/// A rounded outline button, like Slack's secondary buttons.
pub fn outline_button(ui: &mut Ui, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::bold(14.0), theme::TEXT_STRONG);
    let size = vec2(galley.size().x + 24.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect(rect, CornerRadius::same(6), fill, Stroke::new(1.0, theme::BORDER), StrokeKind::Inside);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, theme::TEXT_STRONG);
    named(response, text).on_hover_cursor(CursorIcon::PointingHand)
}

/// A filled button in `fill` (Slack's green, or red for deletions).
pub fn primary_button(ui: &mut Ui, text: &str, fill: Color32, enabled: bool) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::bold(14.0), Color32::WHITE);
    let size = vec2(galley.size().x + 24.0, 30.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = if !enabled {
        fill.gamma_multiply(0.45)
    } else if response.hovered() {
        brighten(fill)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    let response = named(response, text);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

// --- Times

pub fn local(ts: f64) -> chrono::DateTime<Local> {
    let seconds = ts.floor() as i64;
    Local
        .timestamp_opt(seconds, 0)
        .single()
        .unwrap_or_else(Local::now)
}

/// `6:48 PM`
pub fn time_label(ts: f64) -> String {
    local(ts).format("%-I:%M %p").to_string()
}

fn ordinal(day: u32) -> &'static str {
    match (day % 10, day % 100) {
        (1, n) if n != 11 => "st",
        (2, n) if n != 12 => "nd",
        (3, n) if n != 13 => "rd",
        _ => "th",
    }
}

/// `Today`, `Yesterday`, `Monday, December 15th`, or with the year when
/// it is not this one.
pub fn day_label(ts: f64) -> String {
    let date = local(ts).date_naive();
    let today = Local::now().date_naive();
    if date == today {
        return "Today".into();
    }
    if Some(date) == today.pred_opt() {
        return "Yesterday".into();
    }
    let day = date.day();
    if date.year() == today.year() {
        format!("{}, {} {day}{}", date.format("%A"), date.format("%B"), ordinal(day))
    } else {
        format!("{} {day}{}, {}", date.format("%B"), ordinal(day), date.year())
    }
}

/// "Just now" and "15 minutes ago" within the hour, then as
/// [`when_label`].
pub fn ago_label(ts: f64) -> String {
    let minutes = ((Local::now().timestamp() as f64 - ts) / 60.0).floor() as i64;
    match minutes {
        ..1 => "Just now".to_owned(),
        1 => "1 minute ago".to_owned(),
        2..60 => format!("{minutes} minutes ago"),
        _ => when_label(ts),
    }
}

/// `Today at 6:49 PM`, `Yesterday at ...`, `Dec 15th at ...`.
pub fn when_label(ts: f64) -> String {
    let date = local(ts).date_naive();
    let today = Local::now().date_naive();
    let time = time_label(ts);
    if date == today {
        format!("Today at {time}")
    } else if Some(date) == today.pred_opt() {
        format!("Yesterday at {time}")
    } else if Some(date) == today.succ_opt() {
        format!("Tomorrow at {time}")
    } else {
        let day = date.day();
        format!("{} {day}{} at {time}", date.format("%b"), ordinal(day))
    }
}

/// The full date and time, for tooltips.
pub fn full_label(ts: f64) -> String {
    let time = local(ts);
    let day = time.day();
    format!(
        "{} {}{} at {}",
        time.format("%A, %B"),
        day,
        ordinal(day),
        time.format("%-I:%M:%S %p")
    )
}

pub fn same_day(a: f64, b: f64) -> bool {
    local(a).date_naive() == local(b).date_naive()
}

/// A full-width hairline.
pub fn hline(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, color));
}

/// Whether the pointer has been `over` what `id` names for `seconds`,
/// rather than passing on its way elsewhere.
pub fn resting(ui: &Ui, id: egui::Id, over: bool, seconds: f64) -> bool {
    let id = id.with("resting-since");
    if !over {
        ui.data_mut(|data| data.remove::<f64>(id));
        return false;
    }
    let now = ui.input(|input| input.time);
    let since = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(id, || now));
    let left = seconds - (now - since);
    if left > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    left <= 0.0
}

// --- Menus

/// Puts a right-click menu at the pointer: to its right and below it, or
/// to whichever sides have the room.
pub fn by_pointer(popup: Popup<'_>) -> Popup<'_> {
    let popup = popup.at_pointer_fixed();
    let align = match (popup.get_anchor_rect(), popup.get_expected_size()) {
        (Some(at), Some(size)) => roomiest(popup.ctx().content_rect(), at.min, size),
        _ => RectAlign::BOTTOM_START,
    };
    popup.align(align).align_alternatives(&[])
}

/// Which way a menu this big opens from `at` in a window.
fn roomiest(window: Rect, at: egui::Pos2, size: Vec2) -> RectAlign {
    let leftwards = at.x + size.x > window.right() && at.x - window.left() > window.right() - at.x;
    let upwards = at.y + size.y > window.bottom() && at.y - window.top() > window.bottom() - at.y;
    match (leftwards, upwards) {
        (false, false) => RectAlign::BOTTOM_START,
        (true, false) => RectAlign::BOTTOM_END,
        (false, true) => RectAlign::TOP_START,
        (true, true) => RectAlign::TOP_END,
    }
}

/// What a menu's rows below are about.
pub fn menu_title(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(egui::RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
    });
}

/// A row of a menu of choices, marked when it is the one there is.
pub fn choice_item(ui: &mut Ui, text: &str, chosen: bool) -> Response {
    let row = menu_item(ui, text, "", theme::TEXT);
    if chosen {
        paint_icon(ui, Icon::Check, pos2(row.rect.right() - 24.0, row.rect.center().y), 16.0, theme::TEXT);
    }
    row
}

/// The hairline between a menu's sections, across the whole menu.
pub fn menu_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
    ui.painter().hline(rect.left() - 12.0..=rect.right() + 12.0, rect.center().y, Stroke::new(1.0, theme::DIVIDER));
}

/// A row of a Slack menu: the label and an optional muted `hint` on the
/// right (a shortcut, a value, "›"), blue under the pointer.
pub fn menu_item(ui: &mut Ui, text: &str, hint: &str, color: Color32) -> Response {
    icon_menu_item(ui, None, text, hint, color)
}

/// A menu row led by `icon` (in the label's colour), as Slack's message
/// menu draws them; without one, like [`menu_item`].
pub fn icon_menu_item(ui: &mut Ui, icon: Option<Icon>, text: &str, hint: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(200.0), 30.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(4), theme::MENU_HOVER);
    }
    let color = if hovered { Color32::WHITE } else { color };
    let mut left = rect.left() + 12.0;
    if let Some(icon) = icon {
        paint_icon(ui, icon, pos2(left + 9.0, rect.center().y), 18.0, color);
        left += 28.0;
    }
    ui.painter().text(
        pos2(left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        theme::regular(15.0),
        color,
    );
    if !hint.is_empty() {
        ui.painter().text(
            pos2(rect.right() - 12.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            hint,
            theme::regular(13.0),
            if hovered { Color32::WHITE } else { theme::MUTED },
        );
    }
    named(response, text).on_hover_cursor(egui::CursorIcon::PointingHand)
}

// --- Dialogs

/// The frame of Slack's dialogs.
pub fn dialog_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::POPUP_BG)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .inner_margin(egui::Margin::same(24))
}

/// A dialog's title, `extra` controls beside its close button; true when
/// the close button was clicked.
pub fn dialog_title(ui: &mut Ui, title: &str, extra: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).font(theme::black(22.0)).color(theme::TEXT_STRONG));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let closed = icon_button(ui, Icon::Close, 18.0, 32.0, theme::MUTED, "Close").clicked();
            extra(ui);
            closed
        })
        .inner
    })
    .inner
}

/// A field's label above it, as Slack's forms write them.
pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
    ui.add_space(4.0);
}

/// A single-line field with a magnifier, like Slack's search boxes.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, id: egui::Id) -> Response {
    let response = ui.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(egui::RichText::new(hint).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
            .font(theme::regular(15.0))
            .text_color(theme::TEXT_STRONG)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin {
                left: 34,
                right: 10,
                top: 9,
                bottom: 9,
            }),
    );
    super::textmenu::field(&response);
    paint_icon(
        ui,
        Icon::Search,
        pos2(response.rect.left() + 18.0, response.rect.center().y),
        16.0,
        theme::MUTED,
    );
    response
}

/// Slack's on/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let fill = if *on { theme::SEND } else { theme::BORDER };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    let knob_x = if *on { rect.right() - 10.0 } else { rect.left() + 10.0 };
    ui.painter().circle_filled(pos2(knob_x, rect.center().y), 7.0, Color32::WHITE);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, label));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A full view's title bar, like Slack's "Threads" or "Drafts & sent";
/// its rect, for controls on its right.
pub fn page_title(ui: &mut Ui, title: &str) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 17.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::black(18.0),
        theme::TEXT_STRONG,
    );
    rect
}

/// A row of tabs under a title, the selected one white and underlined;
/// the index of a clicked tab.
pub fn tab_row(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let mut x = rect.left() + 23.0;
    let mut clicked = None;
    for (index, label) in labels.iter().enumerate() {
        let on = index == selected;
        let galley = ui.painter().layout_no_wrap((*label).to_owned(), theme::bold(13.0), theme::TEXT_STRONG);
        let width = galley.size().x;
        let tab = Rect::from_min_max(pos2(x - 4.0, rect.top()), pos2(x + width + 4.0, rect.bottom()));
        let response = ui.interact(tab, ui.scope_id().with(("tab", *label)), Sense::click());
        let color = if on || response.hovered() { theme::TEXT_STRONG } else { theme::TEXT };
        ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0 - 1.0), galley, color);
        if on {
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(x, rect.bottom() - 2.0), pos2(x + width, rect.bottom())),
                CornerRadius::same(1),
                theme::TEXT_STRONG,
            );
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *label));
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            clicked = Some(index);
        }
        x += width + 28.0;
    }
    clicked
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Rect, RectAlign, pos2, vec2};

    use super::{ago_label, roomiest};

    /// To the right and down where it fits, else to the other side; when it
    /// fits on neither, to the one with more room.
    #[test]
    fn menus_open_where_there_is_room() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0));
        let menu = vec2(300.0, 400.0);
        let cases = [
            (pos2(100.0, 100.0), RectAlign::BOTTOM_START),
            (pos2(900.0, 100.0), RectAlign::BOTTOM_END),
            (pos2(100.0, 550.0), RectAlign::TOP_START),
            (pos2(900.0, 550.0), RectAlign::TOP_END),
            (pos2(700.0, 200.0), RectAlign::BOTTOM_START),
            (pos2(900.0, 250.0), RectAlign::BOTTOM_END),
            (pos2(100.0, 350.0), RectAlign::TOP_START),
        ];
        for (at, way) in cases {
            assert_eq!(roomiest(window, at, menu), way, "{at:?}");
        }
    }

    #[test]
    fn ago_label_counts_minutes_within_the_hour() {
        let now = chrono::Local::now().timestamp() as f64;
        assert_eq!(ago_label(now - 10.0), "Just now");
        assert_eq!(ago_label(now - 90.0), "1 minute ago");
        assert_eq!(ago_label(now - 30.0 * 60.0 - 5.0), "30 minutes ago");
        assert!(ago_label(now - 2.0 * 3600.0).contains(" at "));
    }
}
