//! A conversation's tabs: its messages, what is pinned in it and its
//! bookmarks, with the dialog that adds or changes one.

use egui::{CornerRadius, CursorIcon, Id, Popup, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::message::{self, Card};
use super::view::{BookmarkForm, Modal, Tab, ViewState};
use super::{Action, widgets};
use crate::model::{Bookmark, Pin};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const HEIGHT: f32 = 40.0;
/// The widest a bookmark's name gets.
const NAME: f32 = 160.0;
/// The widest an app's Home gets.
const HOME: f32 = 760.0;

/// One tab or bookmark at `x`: its icon and name, underlined when open.
/// Its response, `None` when it doesn't fit before `limit`.
fn tab(ui: &Ui, ws: &Workspace, x: f32, limit: f32, tab: Shown<'_>) -> Option<egui::Response> {
    let Shown { look, name, id, open } = tab;
    let color = if open { theme::TEXT_STRONG } else { theme::MUTED };
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), theme::bold(14.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(NAME);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let bar = ui.max_rect();
    let rect = Rect::from_min_size(pos2(x, bar.top() + 5.0), vec2(galley.size().x + 38.0, HEIGHT - 10.0));
    if rect.right() > limit {
        return None;
    }
    let response = ui.interact(rect, id, Sense::click());
    if response.hovered() && !open {
        ui.painter().rect_filled(rect, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    let center = pos2(rect.left() + 16.0, rect.center().y);
    match look {
        Look::Icon(icon) => widgets::paint_icon(ui, icon, center, 15.0, color),
        Look::Bookmark(bookmark) => picture(ui, ws, bookmark, center),
    }
    ui.painter().galley(pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if open {
        let line = Rect::from_min_max(pos2(rect.left() + 4.0, bar.bottom() - 2.0), pos2(rect.right() - 4.0, bar.bottom()));
        ui.painter().rect_filled(line, CornerRadius::same(1), theme::TEXT_STRONG);
    }
    Some(widgets::named(response, name).on_hover_cursor(CursorIcon::PointingHand))
}

struct Shown<'a> {
    look: Look<'a>,
    name: &'a str,
    id: Id,
    open: bool,
}

enum Look<'a> {
    Icon(Icon),
    Bookmark(&'a Bookmark),
}

/// A bookmark's emoji, site icon, or a link or folder.
fn picture(ui: &Ui, ws: &Workspace, bookmark: &Bookmark, center: egui::Pos2) {
    let rect = Rect::from_center_size(center, Vec2::splat(16.0));
    // A site may have no icon where Slack says, or one in another format.
    let icon = bookmark.icon.as_ref().map(|icon| egui::Image::new(icon.as_str()).corner_radius(3).show_loading_spinner(false));
    if let Some(emoji) = &bookmark.emoji {
        message::paint_emoji(ui, ws, emoji.trim_matches(':'), rect);
    } else if let Some(icon) = icon.filter(|icon| icon.load_for_size(ui.ctx(), rect.size()).is_ok()) {
        // Many are drawn dark, for a white page.
        ui.painter().rect_filled(rect.expand(1.0), CornerRadius::same(4), theme::TEXT_STRONG);
        icon.paint_at(ui, rect.shrink(1.0));
    } else {
        let icon = if bookmark.folder { Icon::Folder } else { Icon::Link };
        widgets::paint_icon(ui, icon, center, 15.0, theme::MUTED);
    }
}

/// The row under a conversation's header.
pub fn tabs(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, channel: &str, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("tabs", channel)));
    let id = |part: &str| Id::unique(("shelf", channel, part));
    let open = open_tab(ws, view, channel);
    let home = ws.homes.get(channel);
    let mut x = rect.left() + 12.0;
    let own = [
        (home.is_some_and(|home| home.tab), Some(Tab::Home), Icon::House, "Home"),
        (home.is_none_or(|home| home.messages), None, Icon::MessageCircle, "Messages"),
        (!ws.pins(channel).is_empty(), Some(Tab::Pins), Icon::Pin, "Pins"),
    ];
    for (_, which, icon, name) in own.into_iter().filter(|(there, ..)| *there) {
        let shown = Shown { look: Look::Icon(icon), name, id: id(name), open: open == which };
        let Some(response) = tab(ui, ws, x, f32::INFINITY, shown) else { continue };
        if response.clicked() {
            match which {
                Some(Tab::Home) => actions.push(Action::ShowHome(channel.to_owned())),
                _ => view.tab = which.map(|which| (channel.to_owned(), which)),
            }
        }
        x = response.rect.right() + 2.0;
    }

    // Bookmarks as far as they fit, before the "+" and, if need be, a menu
    // with the rest.
    let bookmarks = ws.bookmarks(channel);
    let top: Vec<&Bookmark> = bookmarks.iter().filter(|bookmark| bookmark.parent.is_none()).collect();
    let end = rect.right() - 46.0;
    let mut shown = 0;
    for (index, bookmark) in top.iter().enumerate() {
        let last = index + 1 == top.len();
        let limit = if last { end } else { end - 76.0 };
        let Some(response) = tab(ui, ws, x, limit, Shown { look: Look::Bookmark(bookmark), name: &bookmark.title, id: id(&bookmark.id), open: false }) else {
            break;
        };
        x = response.rect.right() + 2.0;
        shown += 1;
        if bookmark.folder {
            Popup::menu(&response).width(240.0).show(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut inside = bookmarks.iter().filter(|b| b.parent.as_ref() == Some(&bookmark.id)).peekable();
                if inside.peek().is_none() {
                    ui.label(egui::RichText::new("This folder is empty").font(theme::regular(14.0)).color(theme::MUTED));
                }
                for bookmark in inside {
                    entry(ui, bookmark, actions);
                }
            });
            manage(&response, channel, bookmark, view, actions);
            continue;
        }
        manage(&response, channel, bookmark, view, actions);
        if response.on_hover_text(&bookmark.link).clicked() {
            actions.push(Action::OpenUrl(bookmark.link.clone()));
        }
    }
    if shown < top.len() {
        let label = format!("{} more", top.len() - shown);
        if let Some(more) = tab(ui, ws, x, end, Shown { look: Look::Icon(Icon::Ellipsis), name: &label, id: id("more"), open: false }) {
            x = more.rect.right() + 2.0;
            Popup::menu(&more).width(240.0).show(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for bookmark in &top[shown..] {
                    let inside = bookmarks.iter().filter(|b| b.parent.as_ref() == Some(&bookmark.id));
                    if bookmark.folder {
                        inside.for_each(|bookmark| entry(ui, bookmark, actions));
                    } else {
                        entry(ui, bookmark, actions);
                    }
                }
            });
        }
    }
    let add = Rect::from_center_size(pos2(x + 16.0, rect.center().y), Vec2::splat(28.0));
    let response = ui.interact(add, id("add"), Sense::click());
    widgets::paint_icon_button(ui, add, &response, Icon::Plus, 16.0, theme::MUTED);
    if widgets::named(response, "Add a bookmark")
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Add a bookmark")
        .clicked()
    {
        view.modal = Some(Modal::Bookmark(BookmarkForm { channel: channel.to_owned(), ..Default::default() }));
    }
}

/// A bookmark's row in a menu.
fn entry(ui: &mut Ui, bookmark: &Bookmark, actions: &mut Vec<Action>) {
    if widgets::menu_item(ui, &bookmark.title, "", theme::TEXT).clicked() {
        actions.push(Action::OpenUrl(bookmark.link.clone()));
    }
}

/// A bookmark's right-click menu.
fn manage(response: &egui::Response, channel: &str, bookmark: &Bookmark, view: &mut ViewState, actions: &mut Vec<Action>) {
    widgets::by_pointer(Popup::context_menu(response)).width(200.0).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if !bookmark.folder {
            if widgets::menu_item(ui, "Copy link", "", theme::TEXT).clicked() {
                ui.ctx().copy_text(bookmark.link.clone());
            }
            if widgets::menu_item(ui, "Edit bookmark", "", theme::TEXT).clicked() {
                view.modal = Some(Modal::Bookmark(BookmarkForm {
                    channel: channel.to_owned(),
                    id: Some(bookmark.id.clone()),
                    link: bookmark.link.clone(),
                    title: bookmark.title.clone(),
                    emoji: bookmark.emoji.clone(),
                }));
            }
        }
        if widgets::menu_item(ui, "Remove for everyone", "", theme::DANGER).clicked() {
            actions.push(Action::RemoveBookmark { channel: channel.to_owned(), id: bookmark.id.clone() });
        }
    });
}

/// The tab open instead of the messages. Its last pin gone, a conversation
/// shows its messages; an app without them shows its Home.
pub fn open_tab(ws: &Workspace, view: &ViewState, channel: &str) -> Option<Tab> {
    let home = ws.homes.get(channel);
    let chosen = view.tab.as_ref().filter(|(shown, _)| shown == channel).map(|(_, tab)| *tab);
    chosen
        .filter(|tab| match tab {
            Tab::Home => home.is_some_and(|home| home.tab),
            Tab::Pins => !ws.pins(channel).is_empty(),
        })
        .or_else(|| home.filter(|home| home.tab && !home.messages).map(|_| Tab::Home))
}

/// An app's Home tab: what it shows you, as it left it.
pub fn home(ui: &mut Ui, ws: &Workspace, channel: &str, actions: &mut Vec<Action>) {
    let Some(shown) = ws.homes.get(channel).and_then(|home| home.view.as_ref()) else {
        ui.painter().text(
            ui.available_rect_before_wrap().center(),
            egui::Align2::CENTER_CENTER,
            "This app has nothing in its Home yet",
            theme::regular(15.0),
            theme::MUTED,
        );
        return;
    };
    egui::ScrollArea::vertical().id_salt(("app-home", channel)).auto_shrink(false).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(24, 20)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(HOME));
            ui.spacing_mut().item_spacing.y = 0.0;
            super::forms::blocks(ui, ws, shown, &Default::default(), &mut false, actions);
        });
    });
}

/// The Pins tab: each pinned message, the last pinned first.
pub fn pins(ui: &mut Ui, ws: &Workspace, channel: &str, actions: &mut Vec<Action>) {
    egui::ScrollArea::vertical().id_salt(("pins", channel)).auto_shrink(false).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 16)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            for pin in ws.pins(channel) {
                pinned(ui, ws, channel, pin, actions);
            }
        });
    });
}

fn pinned(ui: &mut Ui, ws: &Workspace, channel: &str, pin: &Pin, actions: &mut Vec<Action>) {
    let message = &pin.message;
    let (name, avatar, _) = ws.author(message);
    let mut place = format!("{} · {}", widgets::when_label(message.time()), pinned_by(ws, &pin.by));
    match message.files.len() {
        0 => {}
        1 => place.push_str(" · 1 file"),
        files => place.push_str(&format!(" · {files} files")),
    }
    let card = Card {
        author: message.author_key(),
        name: &name,
        avatar: avatar.as_deref(),
        ts: &message.ts,
        place,
        blocks: &message.blocks,
    };
    let response = message::message_card(ui, ws, &card, actions);
    let unpin = Rect::from_center_size(response.rect.right_top() + vec2(-26.0, 26.0), Vec2::splat(28.0));
    let near = ui.rect_contains_pointer(response.rect);
    if near {
        let button = ui.interact(unpin, Id::unique(("unpin", channel, &message.ts)), Sense::click());
        widgets::paint_icon_button(ui, unpin, &button, Icon::Close, 16.0, theme::MUTED);
        if widgets::named(button, "Un-pin")
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Un-pin")
            .clicked()
        {
            actions.push(Action::Pin { channel: channel.to_owned(), ts: message.ts.clone(), on: false });
        }
    }
    if widgets::named(response, "Open the pinned message").on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::OpenResult {
            channel: channel.to_owned(),
            ts: message.ts.clone(),
            thread_ts: message.thread_ts.clone(),
        });
    }
}

/// "Pinned by you", "Pinned by Ana".
pub fn pinned_by(ws: &Workspace, user: &str) -> String {
    if user == ws.self_id { "Pinned by you".to_owned() } else { format!("Pinned by {}", ws.user_label(user)) }
}

/// The dialog that adds a bookmark or changes one, while it is open.
pub fn show(ctx: &egui::Context, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some(Modal::Bookmark(form)) = &mut view.modal else { return };
    let title = if form.id.is_some() { "Edit bookmark" } else { "Add a bookmark" };
    let modal = egui::Modal::new(Id::unique("bookmark")).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(460.0);
        let mut close = widgets::dialog_title(ui, title, |_| {});
        ui.add_space(18.0);
        let field = |ui: &mut Ui, label: &str, text: &mut String, hint: &str| {
            widgets::field_label(ui, label);
            let response = ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text(egui::RichText::new(hint).color(theme::PLACEHOLDER))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            super::textmenu::field(&response);
            ui.add_space(14.0);
            response
        };
        let link = field(ui, "Link", &mut form.link, "https://");
        let name = field(ui, "Name", &mut form.title, "What everyone here sees");
        let entered = (link.lost_focus() || name.lost_focus()) && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if ui.memory(|memory| memory.focused().is_none()) {
            link.request_focus();
        }
        ui.add_space(6.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            let ready = address(&form.link).is_some();
            let label = if form.id.is_some() { "Save" } else { "Add" };
            if (widgets::primary_button(ui, label, theme::SEND, ready).clicked() || entered)
                && let Some(link) = address(&form.link)
            {
                let mut bookmark = form.clone();
                if bookmark.title.trim().is_empty() {
                    bookmark.title = host(&link).to_owned();
                }
                bookmark.link = link;
                actions.push(Action::SaveBookmark(Box::new(bookmark)));
                close = true;
            }
            ui.add_space(8.0);
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
        close
    });
    if modal.inner || modal.should_close() {
        view.modal = None;
    }
}

/// `text` as a web address: `example.com` becomes `https://example.com`.
fn address(text: &str) -> Option<String> {
    let text = text.trim();
    let link = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    let named = host(&link).contains('.') && !link.contains(char::is_whitespace);
    named.then_some(link)
}

fn host(link: &str) -> &str {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}
