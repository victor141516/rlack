//! The right-click menu of text, as the platform's own: Cut, Copy, Paste
//! and Select all in a text field, Copy on a message's selected text.
//!
//! egui starts a new selection on any press, the right button's too, so
//! the right press over text that has this menu never reaches the text:
//! [`TextMenus`] keeps it back, and the menu opens on the selection there
//! was. A field's items then play at the next frame's start, on the
//! selection the menu opened with (a field out of focus collapses it), as
//! the keys and clipboard events egui's own text editing answers.
//!
//! The clipboard's keys are read here too, for files copied elsewhere to
//! be pasted: egui only knows of text and pictures.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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
    queued: HashMap<ViewportId, (Id, Option<CCursorRange>, Pasted)>,
    /// The files pasted this frame.
    files: HashMap<ViewportId, Vec<PathBuf>>,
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
        input.events.retain_mut(|event| {
            if let Event::Key { key, pressed: true, modifiers, .. } = *event
                && let Some(key) = clipboard_key(key, modifiers)
            {
                let Pasted { event: played, files } = match key {
                    Key::Cut => Event::Cut.into(),
                    Key::Copy => Event::Copy.into(),
                    _ => clipboard(),
                };
                self.files.insert(viewport, files);
                return played.map(|played| *event = played).is_some();
            }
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
        if let Some((id, range, Pasted { event, files })) = self.queued.remove(&viewport) {
            if let Some(mut state) = egui::TextEdit::load_state(&ctx, id) {
                state.cursor.set_char_range(range);
                state.store(&ctx, id);
            }
            ctx.memory_mut(|memory| memory.request_focus(id));
            ctx.input_mut(|input| input.events.extend(event));
            self.files.insert(viewport, files);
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
        self.files.remove(&viewport);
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

/// Whether the clipboard is read and written here. Not on Wayland, where
/// only the window's own connection reaches it, for text alone.
pub fn reaches_clipboard() -> bool {
    !(cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some())
}

/// Whether HTML can go to the clipboard and come from it: not in
/// snapshots, which leave it be. Without it, what was copied here is kept.
fn takes_html() -> bool {
    reaches_clipboard() && !crate::snapshot::enabled()
}

/// Which of [`Key::Cut`], [`Key::Copy`] and [`Key::Paste`] these keys are,
/// on the platform. None on Wayland: there the window reads them.
fn clipboard_key(key: Key, modifiers: Modifiers) -> Option<Key> {
    let command = modifiers.command_only();
    let windows = cfg!(target_os = "windows");
    let known = match key {
        Key::Cut | Key::Copy | Key::Paste => key,
        Key::X if command => Key::Cut,
        Key::C if command => Key::Copy,
        Key::V if command => Key::Paste,
        Key::Delete if windows && modifiers.shift => Key::Cut,
        Key::Insert if windows && modifiers.ctrl => Key::Copy,
        Key::Insert if windows && modifiers.shift => Key::Paste,
        _ => return None,
    };
    reaches_clipboard().then_some(known)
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
    let popup = Popup::menu(response).id(menu).open_memory(opening.then_some(SetOpenCommand::Bool(true)));
    widgets::by_pointer(popup)
        .width(MENU_WIDTH)
        .show(|ui| {
            let range: Option<CCursorRange> = ctx.data(|data| data.get_temp(menu)).flatten();
            let selected = range.is_some_and(|range| !range.is_empty());
            let mut chosen = None;
            if item(ui, selected, "Cut", "X") {
                chosen = Some(Event::Cut.into());
            }
            if item(ui, selected, "Copy", "C") {
                chosen = Some(Event::Copy.into());
            }
            if item(ui, true, "Paste", "V") {
                chosen = Some(clipboard());
            }
            if item(ui, true, "Select all", "A") {
                let key = Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                };
                chosen = Some(key.into());
            }
            if let Some(chosen) = chosen {
                ui.close();
                let viewport = ctx.viewport_id();
                ctx.plugin::<TextMenus>().lock().queued.insert(viewport, (id, range, chosen));
                ctx.request_repaint();
            }
        });
}

/// What Paste puts in: the clipboard's text, or its picture (which the
/// composer stages as a file); and the files copied, which a composer takes
/// instead of the names that come with them.
#[derive(Default)]
pub struct Pasted {
    pub event: Option<Event>,
    files: Vec<PathBuf>,
}

impl From<Event> for Pasted {
    fn from(event: Event) -> Self {
        Self { event: Some(event), files: Vec::new() }
    }
}

pub fn clipboard() -> Pasted {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            log::warn!("clipboard: {error}");
            return Pasted::default();
        }
    };
    let files = clipboard.get().file_list().unwrap_or_default();
    let text = clipboard.get_text().ok().filter(|text| !text.is_empty());
    let event = match text {
        Some(text) => Some(Event::Paste(text.replace("\r\n", "\n"))),
        None if files.is_empty() => clipboard.get_image().ok().map(|image| {
            let size = [image.width, image.height];
            Event::PasteImage(Arc::new(egui::ColorImage::from_rgba_unmultiplied(size, &image.bytes)))
        }),
        None => None,
    };
    Pasted { event, files }
}

/// The files being pasted in this window, in place of any text or picture
/// that came with them.
pub fn take_files(ctx: &egui::Context) -> Vec<PathBuf> {
    let files = ctx.plugin::<TextMenus>().lock().files.remove(&ctx.viewport_id()).unwrap_or_default();
    if !files.is_empty() {
        let pasted = |event: &Event| matches!(event, Event::Paste(_) | Event::PasteImage(_));
        ctx.input_mut(|input| input.events.retain(|event| !pasted(event)));
    }
    files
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
    let popup = Popup::menu(response).id(menu).open_memory(opening.then_some(SetOpenCommand::Bool(true)));
    widgets::by_pointer(popup)
        .width(MENU_WIDTH)
        .show(|ui| {
            let selected: Clip = ctx.data(|data| data.get_temp(menu)).unwrap_or_default();
            if item(ui, !selected.is_empty(), "Copy", "C") {
                clip::copy(&ctx, selected);
                ui.close();
            }
        });
}
