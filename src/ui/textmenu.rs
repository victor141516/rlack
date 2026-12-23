//! The right-click menu of text, as the platform's own: Cut, Copy, Paste
//! and Select all in a text field, Copy on a message's selected text.
//!
//! egui starts a new selection on any press, the right button's too, so
//! the right press over text that has this menu never reaches the text:
//! [`TextMenus`] keeps it back, and the menu opens on the selection there
//! was. A field's items then play at the next frame's start, on the
//! selection the menu opened with (a field out of focus collapses it), as
//! the keys and clipboard events egui's own text editing answers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::text::CCursorRange;
use egui::{Event, Id, Key, Modifiers, PointerButton, Popup, RawInput, Response, SetOpenCommand, ViewportId};

use super::clip::{self, Clip};
use super::widgets;
use crate::theme;

/// As wide as a platform's own text menu.
const MENU_WIDTH: f32 = 220.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Field,
    Label,
}

/// The plugin behind the menus; install it once with `ctx.add_plugin`.
#[derive(Default)]
pub struct TextMenus {
    /// Per window: the text with a menu under the pointer, as this frame's
    /// widgets say…
    current: HashMap<ViewportId, (Id, Kind)>,
    /// …and as the last frame's said, for the next press.
    hovered: HashMap<ViewportId, (Id, Kind)>,
    /// Windows whose right press was kept back; its release goes too.
    holding: HashSet<ViewportId>,
    /// A menu to open: the text the right press was over.
    requested: HashMap<ViewportId, Id>,
    /// A field's chosen item, played as input at the next frame's start
    /// on the selection the menu opened with.
    queued: HashMap<ViewportId, (Id, Option<CCursorRange>, Event)>,
    /// Per window: the message text selected, as this frame's labels say…
    pub gathering: HashMap<ViewportId, Clip>,
    /// …and as the last frame's said.
    selected: HashMap<ViewportId, Clip>,
    /// To copy at the frame's end.
    pub copying: HashMap<ViewportId, Clip>,
    /// What was last copied here, as text and as HTML.
    copied: Option<(String, String)>,
}

impl egui::Plugin for TextMenus {
    fn debug_name(&self) -> &'static str {
        "TextMenus"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut RawInput) {
        let viewport = input.viewport_id;
        let target = self
            .hovered
            .get(&viewport)
            .copied()
            .filter(|(_, kind)| *kind == Kind::Field || self.selected.contains_key(&viewport));
        input.events.retain(|event| {
            let Event::PointerButton { button: PointerButton::Secondary, pressed, .. } = event else {
                return true;
            };
            if *pressed && let Some((id, _)) = target {
                self.requested.insert(viewport, id);
                self.holding.insert(viewport);
                false
            } else {
                !(!*pressed && self.holding.remove(&viewport))
            }
        });
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let viewport = ctx.viewport_id();
        self.current.remove(&viewport);
        self.gathering.remove(&viewport);
        if let Some((id, range, event)) = self.queued.remove(&viewport) {
            if let Some(mut state) = egui::TextEdit::load_state(&ctx, id) {
                state.cursor.set_char_range(range);
                state.store(&ctx, id);
            }
            ctx.memory_mut(|memory| memory.request_focus(id));
            ctx.input_mut(|input| input.events.push(event));
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let viewport = ctx.viewport_id();
        match self.current.remove(&viewport) {
            Some(target) => self.hovered.insert(viewport, target),
            None => self.hovered.remove(&viewport),
        };
        self.requested.remove(&viewport);
        let asked = ctx.input(|input| input.events.iter().any(|event| matches!(event, Event::Copy)));
        let mut copying = self.copying.remove(&viewport);
        match self.gathering.remove(&viewport) {
            Some(clip) => {
                if asked {
                    copying = Some(clip.clone());
                }
                self.selected.insert(viewport, clip);
            }
            None => {
                self.selected.remove(&viewport);
            }
        }
        if let Some(clip) = copying {
            // egui copies a selection too, as bare text.
            let is_text = |command: &egui::OutputCommand| matches!(command, egui::OutputCommand::CopyText(_));
            ctx.output_mut(|output| output.commands.retain(|command| !is_text(command)));
            let (text, html) = clip.written();
            store(&ctx, &text, &html);
            self.copied = Some((text, html));
        }
    }
}

/// Whether HTML can go to the clipboard and come from it. Not on Wayland,
/// where only the window's own connection reaches it, for text alone; nor
/// in snapshots, which leave it be. Those keep what was copied here.
fn takes_html() -> bool {
    let wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some();
    !wayland && !crate::snapshot::enabled()
}

fn store(ctx: &egui::Context, text: &str, html: &str) {
    if crate::snapshot::enabled() {
        return;
    }
    if takes_html() {
        match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_html(html, Some(text))) {
            Ok(()) => return,
            Err(error) => log::warn!("clipboard: {error}"),
        }
    }
    ctx.copy_text(text.to_owned());
}

/// The HTML that came with `pasted`, the clipboard's text.
pub fn copied_html(ctx: &egui::Context, pasted: &str) -> Option<String> {
    if takes_html() {
        return arboard::Clipboard::new().ok()?.get().html().ok();
    }
    let menus = ctx.plugin::<TextMenus>();
    let menus = menus.lock();
    menus.copied.as_ref().filter(|(text, _)| text == pasted).map(|(_, html)| html.clone())
}

/// The text last copied here, for snapshots to paste.
pub fn copied_text(ctx: &egui::Context) -> Option<String> {
    ctx.plugin::<TextMenus>().lock().copied.as_ref().map(|(text, _)| text.clone())
}

/// Whether message text is selected in this window.
pub fn selecting(ctx: &egui::Context) -> bool {
    ctx.plugin::<TextMenus>().lock().selected.contains_key(&ctx.viewport_id())
}

/// `⌘X` on a Mac, `Ctrl+X` elsewhere.
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘{key}") } else { format!("Ctrl+{key}") }
}

/// Marks `response` as text with a menu and says whether its menu was just
/// asked for.
fn claim(response: &Response, kind: Kind) -> bool {
    let ctx = &response.ctx;
    let viewport = ctx.viewport_id();
    let menus = ctx.plugin::<TextMenus>();
    let mut menus = menus.lock();
    if response.contains_pointer() {
        menus.current.insert(viewport, (response.id, kind));
    }
    menus.requested.get(&viewport) == Some(&response.id)
}

/// A menu row, greyed and inert when `enabled` is false.
fn item(ui: &mut egui::Ui, enabled: bool, text: &str, key: &str) -> bool {
    let hint = shortcut(key);
    ui.add_enabled_ui(enabled, |ui| {
        let color = if enabled { theme::TEXT } else { theme::MUTED };
        widgets::icon_menu_item(ui, None, text, &hint, color).clicked()
    })
    .inner
}

/// Cut, Copy, Paste and Select all on a right-click in the text field
/// `response` is (the response of its `TextEdit`).
pub fn field(response: &Response) {
    let opening = claim(response, Kind::Field);
    let ctx = response.ctx.clone();
    let id = response.id;
    let menu = id.with("text-menu");
    if opening {
        ctx.memory_mut(|memory| memory.request_focus(id));
        let range = egui::TextEdit::load_state(&ctx, id).and_then(|state| state.cursor.char_range());
        ctx.data_mut(|data| data.insert_temp(menu, range));
    }
    Popup::menu(response)
        .id(menu)
        .open_memory(opening.then_some(SetOpenCommand::Bool(true)))
        .at_pointer_fixed()
        .width(MENU_WIDTH)
        .show(|ui| {
            let range: Option<CCursorRange> = ctx.data(|data| data.get_temp(menu)).flatten();
            let selected = range.is_some_and(|range| !range.is_empty());
            let mut chosen = None;
            if item(ui, selected, "Cut", "X") {
                chosen = Some(Event::Cut);
            }
            if item(ui, selected, "Copy", "C") {
                chosen = Some(Event::Copy);
            }
            if item(ui, true, "Paste", "V") {
                chosen = clipboard();
            }
            if item(ui, true, "Select all", "A") {
                chosen = Some(Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                });
            }
            if let Some(event) = chosen {
                ui.close();
                let viewport = ctx.viewport_id();
                ctx.plugin::<TextMenus>().lock().queued.insert(viewport, (id, range, event));
                ctx.request_repaint();
            }
        });
}

/// What Paste puts in: the clipboard's text, or its picture (which the
/// composer stages as a file).
pub fn clipboard() -> Option<Event> {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            log::warn!("clipboard: {error}");
            return None;
        }
    };
    if let Ok(text) = clipboard.get_text()
        && !text.is_empty()
    {
        return Some(Event::Paste(text));
    }
    let image = clipboard.get_image().ok()?;
    let size = [image.width, image.height];
    Some(Event::PasteImage(Arc::new(egui::ColorImage::from_rgba_unmultiplied(size, &image.bytes))))
}

/// Copy on a right-click over message text while some is selected.
pub fn label(response: &Response) {
    let opening = claim(response, Kind::Label);
    let ctx = response.ctx.clone();
    let menu = response.id.with("text-menu");
    if opening {
        let selected = ctx.plugin::<TextMenus>().lock().selected.get(&ctx.viewport_id()).cloned().unwrap_or_default();
        ctx.data_mut(|data| data.insert_temp(menu, selected));
    }
    Popup::menu(response)
        .id(menu)
        .open_memory(opening.then_some(SetOpenCommand::Bool(true)))
        .at_pointer_fixed()
        .width(MENU_WIDTH)
        .show(|ui| {
            let selected: Clip = ctx.data(|data| data.get_temp(menu)).unwrap_or_default();
            if item(ui, !selected.is_empty(), "Copy", "C") {
                clip::copy(&ctx, selected);
                ui.close();
            }
        });
}
