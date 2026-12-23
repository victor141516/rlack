//! Slack's message formatting in the text boxes: the formatting bar and
//! its shortcuts wrap the selection in marks (`*bold*`, `> quote`,
//! ```` ``` ```` fences…), and the text is drawn as it will be sent, the
//! marks dimmed and smaller. Only formats change, never the text, so the
//! text box's character offsets stay right.

use std::ops::Range;
use std::sync::Arc;

use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Align, Color32, CornerRadius, CursorIcon, Event, Galley, Id, Key, Layout, Modifiers, Sense, Stroke, Ui, Vec2, vec2};

use super::widgets;
use crate::richtext::{self, LineMark, Mark};
use crate::theme::{self, Icon};

/// The bar's buttons in Slack's order: mark, icon, name, shortcut, and
/// whether a separator follows.
const BUTTONS: [(Mark, Icon, &str, &str, bool); 9] = [
    (Mark::Bold, Icon::Bold, "Bold", "Ctrl+B", false),
    (Mark::Italic, Icon::Italic, "Italic", "Ctrl+I", false),
    (Mark::Strike, Icon::Strike, "Strikethrough", "Ctrl+Shift+X", true),
    (Mark::Link, Icon::Link, "Link", "Ctrl+Shift+U", true),
    (Mark::Ordered, Icon::OrderedList, "Ordered list", "Ctrl+Shift+7", false),
    (Mark::Bullet, Icon::BulletedList, "Bulleted list", "Ctrl+Shift+8", true),
    (Mark::Quote, Icon::Quote, "Blockquote", "Ctrl+Shift+9", true),
    (Mark::Code, Icon::Code, "Code", "Ctrl+Shift+C", false),
    (Mark::CodeBlock, Icon::CodeBlock, "Code block", "Ctrl+Alt+Shift+C", false),
];

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT_SHIFT: Modifiers = Modifiers { shift: true, alt: true, ..Modifiers::COMMAND };

/// Slack's shortcuts. Digits match the physical key, so Ctrl+Shift+7 is
/// the same key on any layout.
const SHORTCUTS: [(Mark, Modifiers, Key); 9] = [
    (Mark::Bold, CTRL, Key::B),
    (Mark::Italic, CTRL, Key::I),
    (Mark::Strike, CTRL_SHIFT, Key::X),
    (Mark::Link, CTRL_SHIFT, Key::U),
    (Mark::Ordered, CTRL_SHIFT, Key::Num7),
    (Mark::Bullet, CTRL_SHIFT, Key::Num8),
    (Mark::Quote, CTRL_SHIFT, Key::Num9),
    (Mark::Code, CTRL_SHIFT, Key::C),
    (Mark::CodeBlock, CTRL_ALT_SHIFT, Key::C),
];

fn delimiter(mark: Mark) -> Option<&'static str> {
    match mark {
        Mark::Bold => Some("*"),
        Mark::Italic => Some("_"),
        Mark::Strike => Some("~"),
        Mark::Code => Some("`"),
        _ => None,
    }
}

/// The formatting shortcut pressed this frame, if any. Call it before the
/// text box is shown, while it has the focus: the key is consumed.
pub fn shortcut(ui: &Ui) -> Option<Mark> {
    ui.input_mut(|input| {
        let mut found = None;
        input.events.retain(|event| {
            let Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if found.is_some() {
                return true;
            }
            found = SHORTCUTS
                .iter()
                .find(|(_, wanted, wanted_key)| {
                    modifiers.matches_exact(*wanted) && (key == wanted_key || *physical_key == Some(*wanted_key))
                })
                .map(|(mark, ..)| *mark);
            found.is_none()
        });
        found
    })
}

/// Slack's formatting bar, over the text. `active` lights up the marks
/// the cursor is in; returns the one clicked.
pub fn bar(ui: &mut Ui, active: &[Mark]) -> Option<Mark> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (mark, icon, label, keys, separator) in BUTTONS {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            let on = active.contains(&mark);
            if on {
                ui.painter().rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(24));
            }
            widgets::paint_icon_button(ui, rect, &response, icon, 16.0, if on { theme::TEXT_STRONG } else { theme::MUTED });
            if widgets::named(response, label)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{label}   {keys}"))
                .clicked()
            {
                clicked = Some(mark);
            }
            if separator {
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
                ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0, theme::BORDER_SOFT));
            }
        }
    });
    clicked
}

/// The marks the cursor of text box `id` is in, for the bar.
pub fn active(ctx: &egui::Context, id: Id, text: &str) -> Vec<Mark> {
    let at = selection(ctx, id, text).start;
    let mut marks: Vec<Mark> = richtext::composer_spans(text)
        .into_iter()
        .filter(|span| {
            let range = match span.mark {
                Mark::CodeBlock | Mark::Quote | Mark::Bullet | Mark::Ordered => &span.outer,
                _ => &span.inner,
            };
            range.start <= at && at <= range.end
        })
        .map(|span| span.mark)
        .collect();
    // A pair of marks just put in, waiting for the text between them.
    for (mark, ..) in BUTTONS {
        if let Some(delimiter) = delimiter(mark)
            && text[..at].ends_with(delimiter)
            && text[at..].starts_with(delimiter)
        {
            marks.push(mark);
        }
    }
    marks
}

/// After text box `id` is shown: applies `request` (a shortcut or a bar
/// click) to its text and selection, and runs the link dialog. True when
/// the text changed.
pub fn after(ui: &Ui, id: Id, text: &mut String, request: Option<Mark>) -> bool {
    let mut changed = false;
    match request {
        Some(Mark::Link) => open_link(ui.ctx(), id, text),
        Some(mark) => {
            let selection = selection(ui.ctx(), id, text);
            let selection = apply(text, mark, selection);
            select(ui.ctx(), id, text, selection);
            ui.memory_mut(|memory| memory.request_focus(id));
            changed = true;
        }
        None => {}
    }
    changed | link_dialog(ui.ctx(), id, text)
}

/// Whether the link dialog of text box `id` is open (it has the focus).
pub fn linking(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|data| data.get_temp::<LinkDraft>(link_id(id)).is_some())
}

/// The selection of text box `id` in byte offsets; the end of the text
/// when it has none yet.
pub fn selection(ctx: &egui::Context, id: Id, text: &str) -> Range<usize> {
    match egui::TextEdit::load_state(ctx, id).and_then(|state| state.cursor.char_range()) {
        Some(range) => {
            let chars = range.as_sorted_char_range();
            byte_at(text, chars.start.0)..byte_at(text, chars.end.0)
        }
        None => text.len()..text.len(),
    }
}

fn select(ctx: &egui::Context, id: Id, text: &str, range: Range<usize>) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let char_at = |byte: usize| CCursor::new(text[..byte].chars().count());
    state
        .cursor
        .set_char_range(Some(CCursorRange::two(char_at(range.start), char_at(range.end))));
    state.store(ctx, id);
}

fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(byte, _)| byte)
}

/// Applies `mark` to `selection` (byte offsets) and returns the new
/// selection: inline marks wrap or unwrap it, block marks toggle on its
/// lines. Links go through the link dialog instead.
fn apply(text: &mut String, mark: Mark, selection: Range<usize>) -> Range<usize> {
    match mark {
        Mark::CodeBlock => fence(text, selection),
        Mark::Quote | Mark::Bullet | Mark::Ordered => prefix_lines(text, mark, selection),
        Mark::Link => selection,
        _ => wrap(text, mark, selection),
    }
}

/// The innermost span of `mark` holding all of `selection`.
fn enclosing(text: &str, mark: Mark, selection: &Range<usize>) -> Option<richtext::Span> {
    richtext::composer_spans(text)
        .into_iter()
        .filter(|span| span.mark == mark && span.outer.start <= selection.start && selection.end <= span.outer.end)
        .min_by_key(|span| span.outer.len())
}

/// Takes a span's marks away, keeping the selection on the same text.
fn unwrap(text: &mut String, span: &richtext::Span, selection: Range<usize>) -> Range<usize> {
    text.replace_range(span.inner.end..span.outer.end, "");
    text.replace_range(span.outer.start..span.inner.start, "");
    let opening = span.inner.start - span.outer.start;
    let shift = |at: usize| at.clamp(span.inner.start, span.inner.end) - opening;
    shift(selection.start)..shift(selection.end)
}

fn wrap(text: &mut String, mark: Mark, selection: Range<usize>) -> Range<usize> {
    let Some(delimiter) = delimiter(mark) else { return selection };
    if let Some(span) = enclosing(text, mark, &selection) {
        return unwrap(text, &span, selection);
    }
    let width = delimiter.len();
    if selection.is_empty() {
        let at = selection.start;
        // Pressed again before typing: take the pair back.
        if text[..at].ends_with(delimiter) && text[at..].starts_with(delimiter) {
            text.replace_range(at - width..at + width, "");
            return at - width..at - width;
        }
        text.insert_str(at, &delimiter.repeat(2));
        return at + width..at + width;
    }
    // Marks can't cross lines: each line's text gets its own pair,
    // hugging it and leaving list and quote marks outside.
    let mut segments = Vec::new();
    let mut start = selection.start;
    for part in text[selection.clone()].split('\n') {
        let line_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = text[start..].find('\n').map_or(text.len(), |at| start + at);
        let body = line_start + richtext::line_mark(&text[line_start..line_end]).map_or(0, |mark| mark.body);
        let from = start.max(body);
        let end = start + part.len();
        if from < end {
            let piece = &text[from..end];
            let core = piece.trim();
            if !core.is_empty() {
                let lead = piece.len() - piece.trim_start().len();
                segments.push(from + lead..from + lead + core.len());
            }
        }
        start = end + 1;
    }
    let (Some(first), Some(last)) = (segments.first().cloned(), segments.last().cloned()) else {
        return selection;
    };
    for segment in segments.iter().rev() {
        text.insert_str(segment.end, delimiter);
        text.insert_str(segment.start, delimiter);
    }
    first.start + width..last.end + width * (2 * segments.len() - 1)
}

/// The start of the selection's first line and the end of its last.
fn line_bounds(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = text[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[selection.end..].find('\n').map_or(text.len(), |at| selection.end + at);
    start..end
}

fn fence(text: &mut String, selection: Range<usize>) -> Range<usize> {
    if let Some(span) = enclosing(text, Mark::CodeBlock, &selection) {
        return unwrap(text, &span, selection);
    }
    let lines = line_bounds(text, &selection);
    text.insert_str(lines.end, "\n```");
    text.insert_str(lines.start, "```\n");
    selection.start + 4..selection.end + 4
}

/// Toggles a quote or list mark on the selected lines: off when they all
/// have it, otherwise on (replacing another one). List items keep their
/// indentation, and numbers carry on from an item just above.
fn prefix_lines(text: &mut String, mark: Mark, selection: Range<usize>) -> Range<usize> {
    let bounds = line_bounds(text, &selection);
    let block = text[bounds.clone()].to_owned();
    let lines: Vec<&str> = block.split('\n').collect();
    let marks: Vec<Option<LineMark>> = lines.iter().map(|line| richtext::line_mark(line)).collect();
    let has_text = |index: usize| lines.len() == 1 || !lines[index].trim().is_empty();
    let remove = (0..lines.len())
        .filter(|&index| has_text(index))
        .all(|index| marks[index].is_some_and(|line| line.mark == mark));
    let mut number = text[..bounds.start]
        .strip_suffix('\n')
        .and_then(|before| richtext::line_mark(before.rsplit('\n').next().unwrap_or_default()))
        .filter(|above| above.mark == Mark::Ordered)
        .map_or(1, |above| above.number + 1);
    let mut out = String::with_capacity(block.len() + lines.len() * 3);
    let mut body_len = 0;
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let (indent, body) = match marks[index] {
            Some(LineMark { mark: Mark::Quote, body, .. }) => ("", &line[body..]),
            Some(LineMark { body, .. }) => (indent, &line[body..]),
            None => (indent, &line[indent.len()..]),
        };
        body_len = body.len();
        if !has_text(index) {
            out.push_str(line);
            continue;
        }
        match (remove, mark) {
            (true, _) => out.push_str(indent),
            (false, Mark::Quote) => {
                out.push_str("> ");
                out.push_str(indent);
            }
            (false, Mark::Ordered) => {
                out.push_str(indent);
                out.push_str(&format!("{number}. "));
                number += 1;
            }
            (false, _) => {
                out.push_str(indent);
                out.push_str("- ");
            }
        }
        out.push_str(body);
    }
    text.replace_range(bounds.clone(), &out);
    if lines.len() == 1 {
        // The same place in the line's text.
        let shift = |at: usize| bounds.start + out.len() - (bounds.end - at).min(body_len);
        shift(selection.start)..shift(selection.end)
    } else {
        bounds.start..bounds.start + out.len()
    }
}

// ---------------------------------------------------------------------------
// The link dialog

#[derive(Clone)]
struct LinkDraft {
    text: String,
    url: String,
    /// What the link replaces: the selection, or the link being edited.
    range: Range<usize>,
    editing: bool,
}

fn link_id(id: Id) -> Id {
    id.with("link")
}

fn open_link(ctx: &egui::Context, id: Id, text: &str) {
    let selection = selection(ctx, id, text);
    let draft = match enclosing(text, Mark::Link, &selection) {
        // A bare address: its own text.
        Some(span) if span.inner == span.outer => LinkDraft {
            text: String::new(),
            url: text[span.outer.clone()].to_owned(),
            range: span.outer,
            editing: true,
        },
        Some(span) => LinkDraft {
            text: text[span.inner.clone()].to_owned(),
            url: text[span.inner.end + 2..span.outer.end - 1].to_owned(),
            range: span.outer,
            editing: true,
        },
        None => LinkDraft {
            text: text[selection.clone()].to_owned(),
            url: String::new(),
            range: selection,
            editing: false,
        },
    };
    ctx.data_mut(|data| data.insert_temp(link_id(id), draft));
}

/// Slack's "Add link" dialog: the text and the address, saved as
/// `[text](url)` in place of the selection. True when it changed `text`.
fn link_dialog(ctx: &egui::Context, id: Id, text: &mut String) -> bool {
    let key = link_id(id);
    let Some(mut draft) = ctx.data(|data| data.get_temp::<LinkDraft>(key)) else {
        return false;
    };
    let mut close = false;
    let mut save = false;
    let modal = egui::Modal::new(key).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(440.0);
        close |= widgets::dialog_title(ui, if draft.editing { "Edit link" } else { "Add link" }, |_| {});
        ui.add_space(18.0);
        let field = |ui: &mut Ui, label: &str, value: &mut String, salt: &str| {
            widgets::field_label(ui, label);
            let response = ui.add(
                egui::TextEdit::singleline(value)
                    .id(key.with(salt))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            super::textmenu::field(&response);
            ui.add_space(14.0);
            response
        };
        let label = field(ui, "Text", &mut draft.text, "text");
        let url = field(ui, "Link", &mut draft.url, "url");
        if ui.memory(|memory| memory.focused().is_none()) {
            if draft.text.is_empty() { label.request_focus() } else { url.request_focus() }
        }
        let ready = !draft.url.trim().is_empty();
        let entered = (label.lost_focus() || url.lost_focus()) && ui.input(|input| input.key_pressed(Key::Enter));
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            save = widgets::primary_button(ui, "Save", theme::SEND, ready).clicked() || (ready && entered);
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
    });
    if save {
        let url = draft.url.trim();
        let url = if url.contains("://") || url.starts_with("mailto:") {
            url.to_owned()
        } else {
            format!("https://{url}")
        };
        let label = draft.text.trim();
        let link = if label.is_empty() || label == url { url } else { format!("[{label}]({url})") };
        let range = draft.range.start.min(text.len())..draft.range.end.min(text.len());
        text.replace_range(range.clone(), &link);
        let end = range.start + link.len();
        select(ctx, id, text, end..end);
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    if save || close || modal.should_close() {
        ctx.data_mut(|data| data.remove::<LinkDraft>(key));
        if !save {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    } else {
        ctx.data_mut(|data| data.insert_temp(key, draft));
    }
    save
}

// ---------------------------------------------------------------------------
// Live styling

#[derive(Default)]
struct Styler;

impl egui::cache::ComputerMut<&str, LayoutJob> for Styler {
    fn compute(&mut self, text: &str) -> LayoutJob {
        styled(text)
    }
}

type StyleCache = egui::cache::FrameCache<LayoutJob, Styler>;

/// A text box layouter drawing its text as it will be sent.
pub fn layouter(ui: &Ui, text: &dyn egui::TextBuffer, wrap_width: f32) -> Arc<Galley> {
    let mut job = ui.memory_mut(|memory| memory.caches.cache::<StyleCache>().get(text.as_str()).clone());
    job.wrap.max_width = wrap_width;
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

fn styled(text: &str) -> LayoutJob {
    if text.is_empty() {
        return LayoutJob::single_section(String::new(), look(&[], 0));
    }
    let spans = richtext::composer_spans(text);
    let mut cuts: Vec<usize> = spans
        .iter()
        .flat_map(|span| [span.outer.start, span.inner.start, span.inner.end, span.outer.end])
        .chain([0, text.len()])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    for pair in cuts.windows(2) {
        job.append(&text[pair[0]..pair[1]], 0.0, look(&spans, pair[0]));
    }
    job
}

/// How the text at byte `at` looks, from the spans around it.
fn look(spans: &[richtext::Span], at: usize) -> TextFormat {
    let (mut bold, mut italic, mut strike, mut code, mut block, mut link, mut mark, mut prefix) =
        (false, false, false, false, false, false, false, false);
    for span in spans.iter().filter(|span| span.outer.contains(&at)) {
        let inside = span.inner.contains(&at);
        match span.mark {
            Mark::Quote | Mark::Bullet | Mark::Ordered => prefix |= !inside,
            _ if !inside => mark = true,
            Mark::Bold => bold = true,
            Mark::Italic => italic = true,
            Mark::Strike => strike = true,
            Mark::Code => code = true,
            Mark::CodeBlock => block = true,
            Mark::Link => link = true,
        }
    }
    let size = 15.0;
    if mark {
        return TextFormat {
            font_id: theme::regular(11.0),
            color: theme::MUTED.gamma_multiply(0.6),
            valign: Align::Center,
            ..Default::default()
        };
    }
    if prefix {
        return TextFormat::simple(theme::regular(size), theme::MUTED);
    }
    let font_id = match (code || block, bold, italic) {
        (true, ..) => theme::mono(14.0),
        (false, true, true) => theme::bold_italic(size),
        (false, true, false) => theme::bold(size),
        (false, false, true) => theme::italic(size),
        (false, false, false) => theme::regular(size),
    };
    let color = if code {
        theme::CODE
    } else if link {
        theme::LINK
    } else {
        theme::TEXT
    };
    TextFormat {
        font_id,
        color,
        background: if code || block { theme::CODE_BG } else { Color32::TRANSPARENT },
        background_corner_radius: if code { CornerRadius::same(3) } else { CornerRadius::ZERO },
        strikethrough: if strike { Stroke::new(1.0, color) } else { Stroke::NONE },
        valign: Align::Center,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(text: &str, mark: Mark, selection: Range<usize>) -> (String, String) {
        let mut text = text.to_owned();
        let selection = apply(&mut text, mark, selection);
        let selected = text[selection].to_owned();
        (text, selected)
    }

    #[test]
    fn inline_marks_wrap_and_unwrap() {
        assert_eq!(applied("say hi there", Mark::Bold, 4..6), ("say *hi* there".into(), "hi".into()));
        assert_eq!(applied("say *hi* there", Mark::Bold, 5..7), ("say hi there".into(), "hi".into()));
        // Spaces stay outside; list marks too; each line gets a pair.
        assert_eq!(
            applied("- one \ntwo", Mark::Strike, 0..10),
            ("- ~one~ \n~two~".into(), "one~ \n~two".into())
        );
    }

    #[test]
    fn empty_selection_puts_a_pair_and_takes_it_back() {
        let mut text = "a ".to_owned();
        let at = apply(&mut text, Mark::Code, 2..2);
        assert_eq!((text.as_str(), at.clone()), ("a ``", 3..3));
        let at = apply(&mut text, Mark::Code, at);
        assert_eq!((text.as_str(), at), ("a ", 2..2));
    }

    #[test]
    fn lists_toggle_and_number_on() {
        assert_eq!(
            applied("one\n\ntwo", Mark::Ordered, 0..8),
            ("1. one\n\n2. two".into(), "1. one\n\n2. two".into())
        );
        assert_eq!(applied("1. one\n2. two", Mark::Ordered, 0..13).0, "one\ntwo");
        // A bullet becomes a quote; the cursor stays on its text.
        let mut text = "x\n  - item".to_owned();
        let at = apply(&mut text, Mark::Quote, 8..8);
        assert_eq!((text.as_str(), at), ("x\n>   item", 8..8));
        // Numbers carry on from the item above.
        assert_eq!(applied("1. a\nb", Mark::Ordered, 5..5).0, "1. a\n2. b");
    }

    #[test]
    fn code_block_fences_lines() {
        assert_eq!(applied("a\nlet x\nb", Mark::CodeBlock, 3..5), ("a\n```\nlet x\n```\nb".into(), "et".into()));
        assert_eq!(applied("a\n```\nlet x\n```\nb", Mark::CodeBlock, 7..9), ("a\nlet x\nb".into(), "et".into()));
    }
}
