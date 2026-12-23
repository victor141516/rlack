//! A person's profile, as Slack shows it: the panel on the right (picture,
//! status, presence, local time, contact information and "About me"), the
//! compact card that shows while the pointer rests on a name or picture in
//! a message, and the Set a status dialog.

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Margin, Popup, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::view::{ClearAfter, HoverCard, PickerTarget, StatusForm, ViewState};
use super::{Action, widgets};
use crate::model::{FieldKind, User};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const CARD_WIDTH: f32 = 300.0;
/// How long the pointer rests on a name before its card shows.
const HOVER_DELAY: f64 = 0.6;
const PICTURE: f32 = 256.0;
/// The panel's side margin.
const MARGIN: f32 = 16.0;

const CLEAR_CHOICES: [(ClearAfter, &str); 6] = [
    (ClearAfter::Never, "Don't clear"),
    (ClearAfter::HalfHour, "30 minutes"),
    (ClearAfter::Hour, "1 hour"),
    (ClearAfter::FourHours, "4 hours"),
    (ClearAfter::Today, "Today"),
    (ClearAfter::Week, "This week"),
];

// --- The panel

/// The Profile panel, in the right-hand slot.
pub fn panel(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, id: &str, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let y = rect.center().y + 2.0;
    ui.painter().text(
        pos2(rect.left() + MARGIN, y),
        Align2::LEFT_CENTER,
        "Profile",
        theme::bold(18.0),
        theme::TEXT_STRONG,
    );
    let close = Rect::from_center_size(pos2(rect.right() - 24.0, y), Vec2::splat(28.0));
    let response = ui.interact(close, ui.scope_id().with("close-profile"), Sense::click());
    widgets::paint_icon_button(ui, close, &response, Icon::Close, 18.0, theme::MUTED);
    if widgets::named(response, "Close profile")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        view.profile = None;
    }
    egui::ScrollArea::vertical()
        .id_salt(("profile", id))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            panel_body(ui, ws, view, id, actions);
            ui.add_space(24.0);
        });
}

fn panel_body(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, id: &str, actions: &mut Vec<Action>) {
    let user = ws.user(id);
    let label = user.map_or(id, User::label);
    ui.add_space(16.0);
    let side = PICTURE.min(ui.available_width() - 2.0 * MARGIN);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
    widgets::paint_avatar(
        ui,
        Rect::from_center_size(row.center(), Vec2::splat(side)),
        picture_url(user).as_deref(),
        id,
        label,
        12.0,
    );
    ui.add_space(12.0);

    padded(ui, |ui| {
        ui.label(egui::RichText::new(label).font(theme::black(22.0)).color(theme::TEXT_STRONG));
        if let Some(user) = user
            && !user.display_name.is_empty()
            && !user.real_name.is_empty()
            && user.real_name != user.display_name
        {
            ui.label(egui::RichText::new(&user.real_name).font(theme::regular(15.0)).color(theme::MUTED));
        }
        ui.add_space(10.0);
        if let Some(user) = user {
            status_line(ui, ws, user);
            if !user.is_app() {
                let active = ws.is_active(id);
                line(ui, if active { "Active" } else { "Away" }, |ui, center| {
                    widgets::presence_dot(ui, center, 5.0, active, theme::MAIN_BG);
                });
            }
            if let Some(time) = local_time(user) {
                let response = line(ui, &time, |ui, center| {
                    widgets::paint_icon(ui, Icon::Clock, center, 17.0, theme::TEXT);
                });
                if !user.tz_label.is_empty() {
                    response.on_hover_text(&user.tz_label);
                }
            }
        }
        ui.add_space(12.0);
        buttons(ui, ws, view, id, user, actions);
    });

    let Some(profile) = ws.profiles.get(id) else {
        ui.add_space(24.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        ui.put(
            Rect::from_center_size(row.center(), Vec2::splat(18.0)),
            egui::Spinner::new().size(18.0).color(theme::MUTED),
        );
        return;
    };

    let contact: Vec<(Icon, &str, &str, String)> = [
        (Icon::Mail, "Email Address", profile.email.as_str(), "mailto:"),
        (Icon::Phone, "Phone", profile.phone.as_str(), "tel:"),
    ]
    .into_iter()
    .filter(|(_, _, value, _)| !value.is_empty())
    .map(|(icon, name, value, scheme)| (icon, name, value, format!("{scheme}{}", value.replace(' ', ""))))
    .collect();
    if !contact.is_empty() {
        section(ui, "Contact information", |ui| {
            for (icon, name, value, url) in contact {
                contact_row(ui, icon, name, value, &url, actions);
            }
        });
    }

    let title = user.map(|user| user.title.trim()).filter(|title| !title.is_empty());
    if title.is_some() || !profile.fields.is_empty() {
        section(ui, "About me", |ui| {
            if let Some(title) = title {
                about_row(ui, "Title", |ui| text_value(ui, title));
            }
            for field in &profile.fields {
                about_row(ui, &field.label, |ui| match &field.kind {
                    FieldKind::Text => text_value(ui, &field.value),
                    FieldKind::Date => text_value(ui, &date_label(&field.value)),
                    FieldKind::Link { text } => {
                        let shown = if text.is_empty() { &field.value } else { text };
                        if link(ui, shown).clicked() {
                            actions.push(Action::OpenUrl(field.value.clone()));
                        }
                    }
                    FieldKind::Users => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            for person in field.value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                                if link(ui, &format!("@{}", ws.user_label(person))).clicked() {
                                    actions.push(Action::ShowProfile(person.to_owned()));
                                }
                            }
                        });
                    }
                });
            }
        });
    }
}

/// The emoji and text of a status, and when it clears.
fn status_line(ui: &mut Ui, ws: &Workspace, user: &User) {
    if user.status_emoji.is_empty() && user.status_text.is_empty() {
        return;
    }
    let width = ui.available_width();
    let text = crate::richtext::decode_entities(&user.status_text);
    let galley = ui
        .painter()
        .layout(text, theme::regular(15.0), theme::TEXT, width - 28.0);
    let until = (user.status_expiration > 0).then(|| {
        ui.painter().layout_no_wrap(
            format!("Until {}", widgets::when_label(user.status_expiration as f64)),
            theme::regular(13.0),
            theme::MUTED,
        )
    });
    let height = galley.size().y + until.as_ref().map_or(0.0, |until| until.size().y + 2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height.max(22.0) + 18.0), Sense::hover());
    let top = rect.top() + 9.0;
    let first_line = top + galley.rows.first().map_or(11.0, |row| row.height() / 2.0);
    paint_emoji(ui, ws, &user.status_emoji, pos2(rect.left() + 10.0, first_line), 17.0);
    let text_height = galley.size().y;
    ui.painter().galley(pos2(rect.left() + 28.0, top), galley, theme::TEXT);
    if let Some(until) = until {
        ui.painter()
            .galley(pos2(rect.left() + 28.0, top + text_height + 2.0), until, theme::MUTED);
    }
}

/// One of the panel's icon lines: presence, local time.
fn line(ui: &mut Ui, text: &str, icon: impl FnOnce(&Ui, egui::Pos2)) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    icon(ui, pos2(rect.left() + 10.0, rect.center().y));
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::regular(15.0),
        theme::TEXT,
    );
    response
}

/// "Message" (or "Set a status" on your own profile) and the menu with
/// the person's id and name to copy.
fn buttons(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    id: &str,
    user: Option<&User>,
    actions: &mut Vec<Action>,
) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let more = Rect::from_min_size(pos2(row.right() - 36.0, row.top()), Vec2::splat(36.0));
    let main = Rect::from_min_max(row.min, pos2(more.left() - 8.0, row.bottom()));
    if id == ws.self_id {
        if outline(ui, main, "Set a status", None).clicked() {
            view.status = Some(status_form(user));
        }
    } else if outline(ui, main, "Message", None).clicked() {
        actions.push(Action::OpenDm(id.to_owned()));
    }
    let response = outline(ui, more, "More actions", Some(Icon::EllipsisVertical)).on_hover_text("More actions");
    Popup::menu(&response).width(220.0).show(|ui| {
        if ui.button("Copy member ID").clicked() {
            ui.ctx().copy_text(id.to_owned());
            ui.close();
        }
        if let Some(user) = user
            && ui.button("Copy display name").clicked()
        {
            ui.ctx().copy_text(user.label().to_owned());
            ui.close();
        }
    });
}

/// The panel's outlined buttons: a label, or an icon named `label`.
fn outline(ui: &mut Ui, rect: Rect, label: &str, icon: Option<Icon>) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(("profile-button", label)), Sense::click());
    let fill = if response.hovered() {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    match icon {
        Some(icon) => widgets::paint_icon(ui, icon, rect.center(), 18.0, theme::TEXT_STRONG),
        None => {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::bold(15.0),
                theme::TEXT_STRONG,
            );
        }
    }
    widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand)
}

/// A divider, then a titled section with the panel's margins.
fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(18.0);
    widgets::hline(ui, theme::DIVIDER);
    ui.add_space(16.0);
    padded(ui, |ui| {
        ui.label(egui::RichText::new(title).font(theme::bold(15.0)).color(theme::TEXT_STRONG));
        ui.add_space(14.0);
        add(ui);
    });
}

/// An email address or phone number: its icon in a tile, what it is, and
/// the value as a link.
fn contact_row(ui: &mut Ui, icon: Icon, name: &str, value: &str, url: &str, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
        ui.painter()
            .rect_filled(tile, CornerRadius::same(8), Color32::from_white_alpha(14));
        widgets::paint_icon(ui, icon, tile.center(), 18.0, theme::TEXT);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(name).font(theme::bold(13.0)).color(theme::TEXT_STRONG));
            if link(ui, value).clicked() {
                actions.push(Action::OpenUrl(url.to_owned()));
            }
        });
    });
    ui.add_space(12.0);
}

/// One entry of "About me": its label over its value.
fn about_row(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui)) {
    ui.label(egui::RichText::new(label).font(theme::bold(13.0)).color(theme::TEXT_STRONG));
    ui.add_space(2.0);
    value(ui);
    ui.add_space(12.0);
}

fn text_value(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(crate::richtext::decode_entities(text))
            .font(theme::regular(15.0))
            .color(theme::TEXT),
    );
}

fn link(ui: &mut Ui, text: &str) -> Response {
    let response = ui.add(
        egui::Label::new(egui::RichText::new(text).font(theme::regular(15.0)).color(theme::LINK)).sense(Sense::click()),
    );
    widgets::named(response, text).on_hover_cursor(CursorIcon::PointingHand)
}

/// `December 1, 2026` for a date field's `2026-12-01`.
fn date_label(value: &str) -> String {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_or_else(|_| value.to_owned(), |date| date.format("%B %-d, %Y").to_string())
}

fn padded<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .inner_margin(Margin::symmetric(MARGIN as i8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// `8:46 PM local time` where the person is.
pub(super) fn local_time(user: &User) -> Option<String> {
    let offset = user.tz_offset?;
    let local = chrono::Utc::now() + chrono::Duration::seconds(i64::from(offset));
    Some(format!("{} local time", local.format("%-I:%M %p")))
}

/// A status emoji (`:name:`), standard or the workspace's own picture.
pub(super) fn paint_emoji(ui: &Ui, ws: &Workspace, emoji: &str, center: egui::Pos2, size: f32) {
    let name = emoji.trim_matches(':');
    if let Some(text) = ws.emoji_text(name) {
        ui.painter()
            .text(center, Align2::CENTER_CENTER, text, theme::regular(size), theme::TEXT);
    } else if let Some(url) = ws.custom_emoji_url(name) {
        egui::Image::new(url).paint_at(ui, Rect::from_center_size(center, Vec2::splat(size + 2.0)));
    } else {
        widgets::paint_icon(ui, Icon::MessageCircle, center, size, theme::MUTED);
    }
}

pub(super) fn picture_url(user: Option<&User>) -> Option<String> {
    user.and_then(|u| u.avatar_large.as_deref().or(u.avatar.as_deref()))
        .map(larger)
}

/// The 512-pixel version of a profile picture, sharp at card size.
fn larger(url: &str) -> String {
    if let Some(base) = url.strip_suffix("-192").or_else(|| url.strip_suffix("-72")) {
        return format!("{base}-512");
    }
    url.replacen("_192.", "_512.", 1).replacen("_72.", "_512.", 1)
}

// --- The hover card

/// Keeps `user`'s hover card coming while the pointer is on `anchor`, their
/// name or picture.
pub fn hovering(ui: &Ui, view: &mut ViewState, user: &str, anchor: Rect) {
    match &mut view.hover_card {
        Some(card) if card.user == user => card.anchor = anchor,
        _ => {
            view.hover_card = Some(HoverCard {
                user: user.to_owned(),
                anchor,
                since: ui.input(|input| input.time),
                card: None,
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(HOVER_DELAY));
        }
    }
}

/// The hover card and the Set a status dialog, over the window.
pub fn show(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    hover_card(ctx, ws, view, actions);
    status_dialog(ctx, ws, view, actions);
}

fn hover_card(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(hover) = view.hover_card.clone() else { return };
    let pointer = ctx.pointer_hover_pos();
    let over = |rect: Rect| pointer.is_some_and(|pointer| rect.expand(6.0).contains(pointer));
    if !(over(hover.anchor) || hover.card.is_some_and(over)) || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        view.hover_card = None;
        return;
    }
    let waited = ctx.input(|input| input.time) - hover.since;
    if waited < HOVER_DELAY {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(HOVER_DELAY - waited));
        return;
    }
    // Beside the name or picture, on the screen; where it first showed.
    let screen = ctx.content_rect();
    let height = hover.card.map_or(480.0, |card| card.height());
    let x = hover.card.map_or_else(
        || {
            if hover.anchor.right() + 4.0 + CARD_WIDTH <= screen.right() - 8.0 {
                hover.anchor.right() + 4.0
            } else {
                (hover.anchor.left() - 4.0 - CARD_WIDTH).max(screen.left() + 8.0)
            }
        },
        |card| card.left(),
    );
    let y = hover
        .card
        .map_or(hover.anchor.top() - 8.0, |card| card.top())
        .clamp(screen.top() + 8.0, (screen.bottom() - height - 8.0).max(screen.top() + 8.0));
    let mut close = false;
    let area = egui::Area::new(Id::unique("profile-hover-card"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::POPUP_BG)
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(10))
                .shadow(ui.visuals().popup_shadow)
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(CARD_WIDTH - 32.0);
                    card(ui, ws, &hover.user, actions, &mut close);
                });
        });
    view.hover_card = (!close).then_some(HoverCard {
        card: Some(area.response.rect),
        ..hover
    });
}

fn card(ui: &mut Ui, ws: &Workspace, id: &str, actions: &mut Vec<Action>, close: &mut bool) {
    let user = ws.user(id);
    let label = user.map_or(id, User::label);
    let side = CARD_WIDTH - 32.0;
    let (picture, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    widgets::paint_avatar(ui, picture, picture_url(user).as_deref(), id, label, 10.0);
    ui.add_space(12.0);

    let name = ui.add(
        egui::Label::new(egui::RichText::new(label).font(theme::black(20.0)).color(theme::TEXT_STRONG))
            .sense(Sense::click()),
    );
    if widgets::named(name, label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::ShowProfile(id.to_owned()));
        *close = true;
    }
    let Some(user) = user else { return };
    if !user.display_name.is_empty() && !user.real_name.is_empty() && user.real_name != user.display_name {
        ui.label(egui::RichText::new(&user.real_name).font(theme::regular(15.0)).color(theme::MUTED));
    }
    if !user.title.is_empty() {
        ui.add_space(2.0);
        ui.label(egui::RichText::new(&user.title).font(theme::regular(15.0)).color(theme::TEXT));
    }
    if !user.status_emoji.is_empty() || !user.status_text.is_empty() {
        ui.add_space(6.0);
        let emoji = ws.emoji_text(user.status_emoji.trim_matches(':')).unwrap_or_default();
        let status = crate::richtext::decode_entities(&user.status_text);
        ui.label(
            egui::RichText::new(format!("{emoji} {status}").trim().to_owned())
                .font(theme::regular(15.0))
                .color(theme::TEXT),
        );
    }
    ui.add_space(8.0);
    if !user.is_app() {
        let active = ws.is_active(id);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        widgets::presence_dot(ui, pos2(rect.left() + 8.0, rect.center().y), 4.5, active, theme::POPUP_BG);
        ui.painter().text(
            pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            if active { "Active" } else { "Away" },
            theme::regular(15.0),
            theme::TEXT,
        );
    }
    if let Some(time) = local_time(user) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        widgets::paint_icon(ui, Icon::Clock, pos2(rect.left() + 8.0, rect.center().y), 15.0, theme::MUTED);
        ui.painter().text(
            pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            time,
            theme::regular(15.0),
            theme::TEXT,
        );
        if !user.tz_label.is_empty() {
            response.on_hover_text(&user.tz_label);
        }
    }
    ui.add_space(12.0);

    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let fill = if response.hovered() {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    let text = ui
        .painter()
        .layout_no_wrap("Message".to_owned(), theme::bold(14.0), theme::TEXT_STRONG);
    let start = rect.center().x - (text.size().x + 22.0) / 2.0;
    widgets::paint_icon(ui, Icon::MessageCircle, pos2(start + 7.0, rect.center().y), 15.0, theme::TEXT_STRONG);
    ui.painter()
        .galley(pos2(start + 22.0, rect.center().y - text.size().y / 2.0), text, theme::TEXT_STRONG);
    if widgets::named(response, "Message")
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenDm(id.to_owned()));
        *close = true;
    }
}

// --- Set a status

/// The dialog's form, starting from the status you have.
pub fn status_form(me: Option<&User>) -> StatusForm {
    let Some(me) = me.filter(|me| !me.status_text.is_empty() || !me.status_emoji.is_empty()) else {
        return StatusForm::default();
    };
    StatusForm {
        emoji: me.status_emoji.clone(),
        text: crate::richtext::decode_entities(&me.status_text),
        clear_after: if me.status_expiration == 0 {
            ClearAfter::Never
        } else {
            ClearAfter::Today
        },
    }
}

fn status_dialog(ctx: &egui::Context, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(mut form) = view.status.take() else { return };
    let has_status = ws
        .user(&ws.self_id)
        .is_some_and(|me| !me.status_text.is_empty() || !me.status_emoji.is_empty());
    let picker_open = matches!(view.picker, Some((PickerTarget::Status, _)));
    let mut open = true;
    let modal = egui::Modal::new(Id::unique("set-status"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(480.0);
            if widgets::dialog_title(ui, "Set a status", |_| {}) {
                open = false;
            }
            ui.add_space(18.0);
            let submitted = status_field(ui, ws, &mut form, picker_open, actions);
            ui.add_space(20.0);
            widgets::field_label(ui, "Clear after");
            clear_after(ui, &mut form.clear_after);
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                if has_status && widgets::outline_button(ui, "Clear status").clicked() {
                    actions.push(Action::SetStatus {
                        text: String::new(),
                        emoji: String::new(),
                        expiration: 0,
                    });
                    open = false;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = form.text.trim();
                    let ready = !text.is_empty() || !form.emoji.is_empty();
                    if (widgets::primary_button(ui, "Save", theme::SEND, ready).clicked() || submitted) && ready {
                        // Slack's own default when only the text is set.
                        let emoji = if form.emoji.is_empty() { ":speech_balloon:" } else { &form.emoji };
                        actions.push(Action::SetStatus {
                            text: text.to_owned(),
                            emoji: emoji.to_owned(),
                            expiration: expiration(form.clear_after),
                        });
                        open = false;
                    }
                    if widgets::outline_button(ui, "Cancel").clicked() {
                        open = false;
                    }
                });
            });
        });
    if modal.should_close() && !picker_open {
        open = false;
    }
    if open {
        view.status = Some(form);
    } else if picker_open {
        view.picker = None;
    }
}

/// The emoji button and "What's your status?"; true when Enter was
/// pressed in it.
fn status_field(ui: &mut Ui, ws: &Workspace, form: &mut StatusForm, picker_open: bool, actions: &mut Vec<Action>) -> bool {
    Frame::new()
        .fill(theme::COMPOSER_BG)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(4, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (button, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                if response.hovered() || picker_open {
                    ui.painter()
                        .rect_filled(button, CornerRadius::same(6), Color32::from_white_alpha(18));
                }
                if form.emoji.is_empty() {
                    widgets::paint_icon(ui, Icon::Smile, button.center(), 20.0, theme::MUTED);
                } else {
                    paint_emoji(ui, ws, &form.emoji, button.center(), 20.0);
                }
                if widgets::named(response, "Choose an emoji")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::Picker(PickerTarget::Status, button.left_bottom() + vec2(0.0, 8.0)));
                }
                let filled = !form.text.is_empty() || !form.emoji.is_empty();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut form.text)
                        .id(Id::unique("status-text"))
                        .frame(Frame::NONE)
                        .hint_text(
                            egui::RichText::new("What's your status?")
                                .font(theme::regular(15.0))
                                .color(theme::PLACEHOLDER),
                        )
                        .font(theme::regular(15.0))
                        .text_color(theme::TEXT_STRONG)
                        .char_limit(100)
                        .desired_width(ui.available_width() - if filled { 32.0 } else { 0.0 }),
                );
                super::textmenu::field(&field);
                if !picker_open && ui.memory(|memory| memory.focused().is_none()) {
                    field.request_focus();
                }
                if filled && widgets::icon_button(ui, Icon::Close, 14.0, 28.0, theme::MUTED, "Clear").clicked() {
                    form.text.clear();
                    form.emoji.clear();
                }
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
            })
            .inner
        })
        .inner
}

/// The "Clear after" choice, as a drop-down.
fn clear_after(ui: &mut Ui, choice: &mut ClearAfter) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let fill = if response.hovered() {
        Color32::from_white_alpha(10)
    } else {
        theme::COMPOSER_BG
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    let label = CLEAR_CHOICES
        .iter()
        .find(|(option, _)| option == choice)
        .map_or("", |(_, label)| label);
    ui.painter().text(
        pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(15.0),
        theme::TEXT_STRONG,
    );
    widgets::paint_icon(ui, Icon::ChevronDown, pos2(rect.right() - 18.0, rect.center().y), 16.0, theme::MUTED);
    let response = widgets::named(response, "Clear after").on_hover_cursor(CursorIcon::PointingHand);
    Popup::menu(&response).width(rect.width()).show(|ui| {
        for (option, label) in CLEAR_CHOICES {
            if ui.selectable_label(*choice == option, label).clicked() {
                *choice = option;
                ui.close();
            }
        }
    });
}

/// When Slack clears a status set now with this choice (Unix seconds, 0
/// for never): the end of today, or of this week (Sunday).
fn expiration(choice: ClearAfter) -> i64 {
    let now = Local::now();
    let end_of = |date: NaiveDate| {
        date.and_hms_opt(23, 59, 59)
            .and_then(|end| Local.from_local_datetime(&end).earliest())
            .map_or(now.timestamp(), |end| end.timestamp())
    };
    let today = now.date_naive();
    match choice {
        ClearAfter::Never => 0,
        ClearAfter::HalfHour => now.timestamp() + 30 * 60,
        ClearAfter::Hour => now.timestamp() + 60 * 60,
        ClearAfter::FourHours => now.timestamp() + 4 * 60 * 60,
        ClearAfter::Today => end_of(today),
        ClearAfter::Week => end_of(today + chrono::Days::new(u64::from(6 - today.weekday().num_days_from_monday()))),
    }
}
