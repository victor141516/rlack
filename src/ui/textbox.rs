//! The box messages are written in: it shows them as they will be sent, the
//! formatting without the marks that write it. Outside, its text is always
//! marked text (`*bold*`…); the box keeps the [`Doc`] of it while it is
//! there, and reads it again when something else changes the text.

use std::ops::Range;
use std::sync::Arc;

use egui::epaint::mutex::Mutex;
use egui::text::{CCursor, CCursorRange, CharIndex, LayoutJob};
use egui::util::undoer::Undoer;
use egui::{Context, CornerRadius, Event, Frame, Galley, Id, ImeEvent, Key, Modifiers, Pos2, Rect, Response, Shape, Stroke, Ui, pos2, vec2};

use super::{clip, format, textmenu};
use crate::richtext::doc::{self, Doc, Look};
use crate::richtext::{Mark, Style};
use crate::theme;
use crate::workspace::Workspace;

/// What was written, and the caret or the selection in it.
#[derive(Clone)]
struct Snapshot {
    doc: Doc,
    range: Range<usize>,
}

/// Moving the caret is nothing to undo.
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        self.doc == other.doc
    }
}

#[derive(Default)]
struct Field {
    doc: Doc,
    /// The marked text `doc` was read from, or last written as.
    marked: String,
    /// The style to type in at a place, when it isn't the one of the text
    /// before it: a button was pressed, or a mark has just closed.
    next: Option<(usize, Style)>,
    undoer: Undoer<Snapshot>,
    /// The `(label, id)` it may mention, and the ids of those that are you.
    mentions: Vec<(String, String)>,
    mine: Vec<String>,
    /// `doc` as drawn, shared with the layouter.
    job: Arc<Mutex<LayoutJob>>,
}

impl Field {
    /// Changed the document: draws it again.
    fn redraw(&self) {
        *self.job.lock() = format::styled(&self.doc, &self.mentions, &self.mine);
    }

    fn style(&self, at: usize) -> Style {
        self.next.filter(|(place, _)| *place == at).map_or_else(|| self.doc.style_at(at), |(_, style)| style)
    }

    fn replace(&mut self, range: Range<usize>, other: &Doc) -> Range<usize> {
        if !range.is_empty() {
            self.doc.delete(range.clone());
        }
        self.doc.insert_doc(range.start, other);
        let end = range.start + other.len();
        end..end
    }
}

impl egui::TextBuffer for Field {
    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        self.doc.text()
    }

    fn insert_text(&mut self, text: &str, index: CharIndex) -> usize {
        self.doc.insert(index.0, text, Look::typed(self.style(index.0)));
        self.redraw();
        text.chars().count()
    }

    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        self.doc.delete(range.start.0..range.end.0.min(self.doc.len()));
        self.redraw();
    }

    fn delete_selected(&mut self, range: &CCursorRange) -> CCursor {
        let range = range.as_sorted_char_range();
        if !range.is_empty() {
            // What replaces it looks like it.
            let style = self.doc.looks().get(range.start.0).map(|look| look.style);
            self.delete_char_range(range.clone());
            self.next = style.map(|style| (range.start.0, style));
        }
        CCursor { index: range.start, prefer_next_row: true }
    }

    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Self>()
    }
}

/// Runs `f` on the field of box `id`, whose text is `text`.
fn with<R>(ctx: &Context, id: Id, text: &str, f: impl FnOnce(&mut Field) -> R) -> R {
    let field = ctx.data_mut(|data| data.get_temp_mut_or_default::<Arc<Mutex<Field>>>(id).clone());
    let mut field = field.lock();
    if field.marked != text {
        field.doc = Doc::from_markup(text);
        text.clone_into(&mut field.marked);
        field.next = None;
        field.redraw();
    }
    f(&mut field)
}

/// The caret or the selection of box `id`; the end when it has none yet.
fn selection(ctx: &Context, id: Id, doc: &Doc) -> Range<usize> {
    let range = egui::TextEdit::load_state(ctx, id).and_then(|state| state.cursor.char_range());
    range.map_or(doc.len()..doc.len(), |range| {
        let range = range.as_sorted_char_range();
        range.start.0.min(doc.len())..range.end.0.min(doc.len())
    })
}

fn select(ctx: &Context, id: Id, range: &Range<usize>) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let range = CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end));
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}

/// Changes the document of box `id` from outside; `f` gets the caret or the
/// selection, and returns where it goes.
pub fn edit(ctx: &Context, id: Id, text: &mut String, f: impl FnOnce(&mut Doc, Range<usize>) -> Range<usize>) {
    *text = with(ctx, id, text, |field| {
        let before = selection(ctx, id, &field.doc);
        field.undoer.add_undo(&Snapshot { doc: field.doc.clone(), range: before.clone() });
        let after = f(&mut field.doc, before);
        field.next = None;
        field.redraw();
        field.marked = field.doc.to_markup();
        select(ctx, id, &after);
        field.marked.clone()
    });
}

/// Reads the document of box `id`, with the caret or the selection.
pub fn read<R>(ctx: &Context, id: Id, text: &str, f: impl FnOnce(&Doc, Range<usize>) -> R) -> R {
    with(ctx, id, text, |field| f(&field.doc, selection(ctx, id, &field.doc)))
}

pub fn caret_to_end(ctx: &Context, id: Id, text: &str) {
    let end = read(ctx, id, text, |doc, _| doc.len());
    select(ctx, id, &(end..end));
}

/// The marks the caret is in, for the formatting bar.
pub fn marks(ctx: &Context, id: Id, text: &str) -> Vec<Mark> {
    with(ctx, id, text, |field| {
        let range = selection(ctx, id, &field.doc);
        field.doc.marks(&range, field.style(range.end))
    })
}

pub struct Output {
    pub response: Response,
    pub changed: bool,
    pub galley: Arc<Galley>,
    pub galley_pos: Pos2,
}

/// Shows box `id`. `request` is the formatting asked for this frame, with a
/// shortcut or the bar; `hint` shows while it is empty.
pub fn show(
    ui: &mut Ui,
    ws: &Workspace,
    id: Id,
    hint: &str,
    text: &mut String,
    mentions: &mut Vec<(String, String)>,
    request: Option<Mark>,
) -> Output {
    let ctx = ui.ctx().clone();
    if request == Some(Mark::Link) {
        format::open_link(&ctx, id, text);
    }
    let output = with(&ctx, id, text, |field| {
        let now = ui.input(|input| input.time);
        let mut changed = false;
        if ui.memory(|memory| memory.has_focus(id)) {
            changed |= keys(ui, ws, field, id, mentions);
        }
        if let Some(mark) = request.filter(|&mark| mark != Mark::Link) {
            let range = selection(&ctx, id, &field.doc);
            let inline = matches!(mark, Mark::Bold | Mark::Italic | Mark::Strike | Mark::Code);
            if inline && range.is_empty() {
                field.next = Some((range.start, doc::toggled(field.style(range.start), mark)));
            } else {
                field.undoer.add_undo(&Snapshot { doc: field.doc.clone(), range: range.clone() });
                select(&ctx, id, &field.doc.toggle(mark, range));
                changed = true;
            }
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let known = field.mentions == *mentions;
        if !known {
            field.mentions.clone_from(mentions);
            let ids = mentions.iter().map(|(_, id)| id);
            field.mine = ids.filter(|&id| *id == ws.self_id || ws.my_groups.contains(id)).cloned().collect();
        }
        if changed || !known {
            field.redraw();
        }

        let under = ui.painter().add(Shape::Noop);
        let job = field.job.clone();
        let mut layouter = move |ui: &Ui, _: &dyn egui::TextBuffer, width: f32| {
            let mut job = job.lock().clone();
            job.wrap.max_width = width;
            ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        // An empty block of code is something already.
        let hint = if field.doc.is_code(0) { "" } else { hint };
        let output = egui::TextEdit::multiline(field)
            .id(id)
            .layouter(&mut layouter)
            .frame(Frame::NONE)
            .font(theme::regular(15.0))
            .text_color(theme::TEXT)
            .hint_text(egui::RichText::new(hint).font(theme::regular(15.0)).color(theme::PLACEHOLDER))
            .desired_rows(1)
            .desired_width(f32::INFINITY)
            .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
            .show(ui);
        frames(ui, &field.doc, &output.galley, output.galley_pos, under);

        changed |= output.response.changed();
        // What an input method is still composing isn't typed yet.
        let composing = ui.input(|input| {
            let composes = |event: &Event| matches!(event, Event::Ime(ImeEvent::Preedit { text, .. }) if !text.is_empty());
            input.events.iter().any(composes)
        });
        let range = selection(&ctx, id, &field.doc);
        let mut caret = range.end;
        if field.doc.is_fresh() && output.response.changed() && !composing {
            let typed = field.doc.literal();
            field.doc.settle(&mut caret, &mut field.next);
            if field.doc != typed {
                // Undoing it leaves the marks as they were typed.
                field.undoer.add_undo(&Snapshot { doc: typed, range: range.clone() });
                select(&ctx, id, &(caret..caret));
                field.redraw();
                ctx.request_repaint();
            }
        }
        if output.response.has_focus() && field.next.is_some_and(|(at, _)| at != caret) {
            field.next = None;
        }
        if !field.doc.is_fresh() {
            let range = selection(&ctx, id, &field.doc);
            field.undoer.feed_state(now, &Snapshot { doc: field.doc.clone(), range });
        }
        if changed {
            field.marked = field.doc.to_markup();
        }
        let response = output.response.response.clone();
        (changed.then(|| field.marked.clone()), Output { response, changed, galley: output.galley, galley_pos: output.galley_pos })
    });
    let (marked, mut output) = output;
    if let Some(marked) = marked {
        *text = marked;
    }
    textmenu::field(&output.response);
    output.changed |= format::link_dialog(&ctx, id, text);
    output
}

/// Handles what egui's text box would do without the formatting: copying,
/// pasting, undoing, and deleting a line's mark. Returns whether the
/// document changed.
fn keys(ui: &Ui, ws: &Workspace, field: &mut Field, id: Id, mentions: &mut Vec<(String, String)>) -> bool {
    let ctx = ui.ctx();
    let mut range = selection(ctx, id, &field.doc);
    let copies = !range.is_empty() && field.doc.slice(range.clone()).formatted();
    let mut taken = Vec::new();
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let ours = match event {
                Event::Paste(_) => true,
                Event::Copy | Event::Cut => copies,
                Event::Key { key, pressed: true, modifiers, .. } => {
                    let undo = matches!(key, Key::Z | Key::Y) && modifiers.command && !modifiers.alt;
                    let bare = *key == Key::V && modifiers.matches_exact(Modifiers::COMMAND | Modifiers::SHIFT);
                    undo || bare || (*key == Key::Backspace && modifiers.is_none() && range.is_empty())
                }
                _ => false,
            };
            if ours {
                taken.push(event.clone());
            }
            !ours
        });
    });
    let mut changed = false;
    for event in taken {
        let before = Snapshot { doc: field.doc.clone(), range: range.clone() };
        match event {
            Event::Copy | Event::Cut => {
                clip::copy(ctx, clip::Clip::of_marked(ws, &field.doc.slice(range.clone()).to_markup(), mentions));
                if event != Event::Cut {
                    continue;
                }
                range = field.replace(range, &Doc::default());
            }
            Event::Paste(pasted) => {
                let pasted = clip::pasted(ctx, ws, &field.doc, &range, &pasted, true, mentions);
                range = field.replace(range, &pasted);
            }
            Event::Key { key: Key::V, .. } => {
                // The text alone.
                let Some(Event::Paste(pasted)) = textmenu::clipboard().event else { continue };
                let pasted = clip::pasted(ctx, ws, &field.doc, &range, &pasted, false, mentions);
                range = field.replace(range, &pasted);
            }
            Event::Key { key: Key::Backspace, .. } => {
                let Some(caret) = field.doc.backspace(range.start) else {
                    ui.input_mut(|input| input.events.push(event));
                    continue;
                };
                range = caret..caret;
            }
            Event::Key { key, modifiers, .. } => {
                let again = key == Key::Y || modifiers.shift;
                let other = if again { field.undoer.redo(&before) } else { field.undoer.undo(&before) };
                let Some(other) = other.cloned() else { continue };
                Snapshot { doc: field.doc, range } = other;
                field.next = None;
                changed = true;
                continue;
            }
            _ => continue,
        }
        field.undoer.add_undo(&before);
        field.next = None;
        changed = true;
    }
    if changed {
        select(ctx, id, &range);
    }
    changed
}

/// Draws the boxes around blocks of code, in the place kept `under` the
/// text, and the bars of quotes.
fn frames(ui: &Ui, doc: &Doc, galley: &Galley, at: Pos2, under: egui::layers::ShapeIdx) {
    // A little outside the text, where there is only margin.
    let painter = ui.painter().with_clip_rect(ui.clip_rect().expand2(vec2(9.0, 0.0)));
    let lines = doc.lines();
    let right = at.x + ui.available_width().max(galley.rect.width());
    let mut boxes: Vec<Rect> = Vec::new();
    let mut last_code = None;
    let mut index = 0;
    for row in &galley.rows {
        let Some(line) = lines.get(index) else { break };
        let rect = row.rect().translate(at.to_vec2());
        if line.code {
            let rect = Rect::from_min_max(pos2(at.x - 5.0, rect.top()), pos2(right + 5.0, rect.bottom()));
            match boxes.last_mut().filter(|_| last_code.is_some_and(|last| last + 1 >= index)) {
                Some(code) => code.max.y = rect.max.y,
                None => boxes.push(rect),
            }
            last_code = Some(index);
        } else if line.mark.is_some_and(|mark| mark.mark == Mark::Quote) {
            let bar = Rect::from_min_max(pos2(at.x - 7.0, rect.top()), pos2(at.x - 3.0, rect.bottom()));
            painter.rect_filled(bar, CornerRadius::ZERO, theme::QUOTE_BAR);
        }
        index += usize::from(row.ends_with_newline);
    }
    let stroke = Stroke::new(1.0, theme::CODE_BORDER);
    let shape = |code| Shape::from(egui::epaint::RectShape::new(code, 4, theme::CODE_BG, stroke, egui::StrokeKind::Inside));
    painter.set(under, Shape::Vec(boxes.into_iter().map(shape).collect()));
}
