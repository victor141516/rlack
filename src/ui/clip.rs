//! Copying message text and pasting it with its formatting. What is copied
//! goes to the clipboard as text and as HTML, which other programs paste
//! formatted too; HTML pasted in a message box becomes the marks that write
//! it (`*bold*`, `- item`…).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use egui::{Event, Galley, Id, Key, Modifiers, Response, Shape, Ui};

use super::textmenu::TextMenus;
use super::{format, message, textmenu};
use crate::richtext::{self, Block, Inline, Mark, html};
use crate::workspace::Workspace;

/// HTML longer than this is pasted as plain text.
const LONGEST: usize = 4 * 1024 * 1024;

/// Text of messages, on its way to the clipboard.
#[derive(Clone, Default)]
pub struct Clip {
    /// In order, and whether each is there whole.
    pieces: Vec<(Block, bool)>,
    /// What each mention says, by id.
    names: HashMap<String, String>,
}

impl Clip {
    /// All of `blocks`.
    pub fn of(ws: &Workspace, blocks: &[Block]) -> Self {
        let mut clip = Self::default();
        for block in richtext::text_blocks(blocks) {
            clip.name(ws, block);
            clip.pieces.push((block.clone(), true));
        }
        clip
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    fn name(&mut self, ws: &Workspace, block: &Block) {
        for inline in block.inlines() {
            if let Some(id) = inline.mentioned() {
                self.names.insert(id.to_owned(), message::mention_text(ws, inline));
            }
        }
    }

    /// As text, and as HTML.
    pub fn written(self) -> (String, String) {
        let name = |inline: &Inline| inline.mentioned().and_then(|id| self.names.get(id)).cloned().unwrap_or_default();
        let alone = self.pieces.len() == 1;
        let mut blocks: Vec<Block> = Vec::with_capacity(self.pieces.len());
        for (block, whole) in self.pieces {
            match block {
                // Some words of an item, a quote or code are only words.
                Block::Quote(inlines) if alone && !whole => blocks.push(Block::Paragraph(inlines)),
                Block::List { items, .. } if alone && !whole => {
                    blocks.extend(items.into_iter().map(Block::Paragraph));
                }
                Block::Code(code) if alone && !whole => {
                    let words = Inline::Text { text: code, style: richtext::Style::default() };
                    blocks.push(Block::Paragraph(vec![words]));
                }
                // Drawn item by item.
                Block::List { ordered, indent, start, items } => {
                    for (number, item) in (start..).zip(items) {
                        html::push_item(&mut blocks, ordered, indent, number, item);
                    }
                }
                block => blocks.push(block),
            }
        }
        (html::plain(&blocks, &name), html::write(&blocks, &name))
    }
}

/// Copies at the end of the frame, over whatever egui copies in it.
pub fn copy(ctx: &egui::Context, clip: Clip) {
    let viewport = ctx.viewport_id();
    ctx.plugin::<TextMenus>().lock().copying.insert(viewport, clip);
}

/// Keeps the selected part of a paragraph just drawn, `response`'s, for
/// copying; `part` gives it from the characters selected. Say `ws` if it
/// can have mentions.
pub fn gather(
    ui: &Ui,
    ws: Option<&Workspace>,
    galley: &Arc<Galley>,
    response: &Response,
    part: impl FnOnce(Range<usize>) -> Option<(Block, bool)>,
) {
    let Some((block, whole)) = selected(ui, galley, response).and_then(part) else { return };
    let menus = ui.ctx().plugin::<TextMenus>();
    let mut menus = menus.lock();
    let clip = menus.gathering.entry(ui.ctx().viewport_id()).or_default();
    if let Some(ws) = ws {
        clip.name(ws, &block);
    }
    clip.pieces.push((block, whole));
}

/// The characters selected of the label just drawn. egui keeps the
/// selection to itself, but paints it: rectangles added to the rows of its
/// copy of the galley.
fn selected(ui: &Ui, galley: &Arc<Galley>, response: &Response) -> Option<Range<usize>> {
    let layer = ui.layer_id();
    let painted = ui.ctx().graphics(|graphics| match &graphics.get(layer)?.all_entries().last()?.shape {
        Shape::Text(text) if text.pos == response.rect.min && !Arc::ptr_eq(&text.galley, galley) => {
            Some(text.galley.clone())
        }
        _ => None,
    })?;
    if painted.rows.len() != galley.rows.len() {
        return None;
    }
    let mut found: Option<Range<usize>> = None;
    let mut index = 0;
    for (row, painted) in galley.rows.iter().zip(&painted.rows) {
        let added = painted.visuals.mesh.vertices.get(row.visuals.mesh.vertices.len()..).unwrap_or_default();
        let spans: Vec<(f32, f32)> = added
            .as_chunks::<4>()
            .0
            .iter()
            .map(|corners| {
                let xs = corners.iter().map(|corner| corner.pos.x);
                (xs.clone().fold(f32::INFINITY, f32::min), xs.fold(f32::NEG_INFINITY, f32::max))
            })
            .collect();
        for glyph in &row.glyphs {
            let middle = glyph.logical_rect().center().x;
            if spans.iter().any(|(left, right)| (*left..=*right).contains(&middle)) {
                let start = found.as_ref().map_or(index, |found| found.start);
                found = Some(start..index + 1);
            }
            index += 1;
        }
        if row.ends_with_newline {
            // The rectangle runs past the text when the break is selected.
            if spans.iter().any(|(_, right)| *right > row.size.x) {
                let start = found.as_ref().map_or(index, |found| found.start);
                found = Some(start..index + 1);
            }
            index += 1;
        }
    }
    found
}

/// The part of `inlines` in `range`; `places` is where each is, in
/// characters. Mentions and emoji go whole.
pub fn slice(inlines: &[Inline], places: &[Range<usize>], range: &Range<usize>) -> Vec<Inline> {
    let mut out = Vec::new();
    for (inline, place) in inlines.iter().zip(places) {
        let (start, end) = (range.start.max(place.start), range.end.min(place.end));
        if start >= end {
            continue;
        }
        let cut = |text: &str| text.chars().skip(start - place.start).take(end - start).collect::<String>();
        out.push(match inline {
            _ if (start, end) == (place.start, place.end) => inline.clone(),
            Inline::Text { text, style } => Inline::Text { text: cut(text), style: *style },
            Inline::Link { url, text: Some(text), style } => {
                Inline::Link { url: url.clone(), text: Some(cut(text)), style: *style }
            }
            // Part of an address leads nowhere.
            Inline::Link { url, text: None, style } => Inline::Text { text: cut(url), style: *style },
            whole => whole.clone(),
        });
    }
    out
}

/// Before the message box `id`, which has the keyboard, is shown with
/// `text`: what is pasted in it this frame gets its formatting as marks,
/// and its mentions go in `mentions`. Ctrl+Shift+V pastes the text alone.
pub fn paste(ui: &Ui, ws: &Workspace, id: Id, text: &str, mentions: &mut Vec<(String, String)>) {
    let bare = ui.input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V));
    if bare {
        if let Some(event @ Event::Paste(_)) = textmenu::clipboard() {
            ui.input_mut(|input| input.events.push(event));
        }
        return;
    }
    let pasted = ui.input(|input| {
        input.events.iter().find_map(|event| match event {
            Event::Paste(pasted) => Some(pasted.clone()),
            _ => None,
        })
    });
    let Some(pasted) = pasted else { return };
    if format::active(ui.ctx(), id, text).iter().any(|mark| matches!(mark, Mark::Code | Mark::CodeBlock)) {
        return;
    }
    let Some(source) = textmenu::copied_html(ui.ctx(), &pasted).filter(|source| source.len() <= LONGEST) else { return };
    let known = |id: &str| ws.user(id).is_some() || ws.conversation(id).is_some() || ws.group(id).is_some();
    let blocks = html::read(&source, &known);
    if !html::formatted(&blocks) {
        return;
    }
    let marked = richtext::composer_text(&blocks, &|inline| message::mention_text(ws, inline));
    let marked = fitted(text, format::selection(ui.ctx(), id, text), marked.trim_matches('\n'));
    for mention in message::mentions(ws, &blocks) {
        if !mentions.contains(&mention) {
            mentions.push(mention);
        }
    }
    ui.input_mut(|input| {
        for event in &mut input.events {
            if let Event::Paste(pasted) = event {
                pasted.clone_from(&marked);
            }
        }
    });
}

/// `pasted` as it goes in place of `selection`: lists, quotes and code
/// blocks need lines of their own, and marks mean nothing against a word.
fn fitted(text: &str, selection: Range<usize>, pasted: &str) -> String {
    const MARKS: [char; 3] = ['*', '_', '~'];
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let own_line = |line: &str| line.starts_with("```") || richtext::line_mark(line).is_some();
    let before = text[..selection.start].rsplit('\n').next().unwrap_or_default();
    let after = text[selection.end..].split('\n').next().unwrap_or_default();
    let first = pasted.split('\n').next().unwrap_or_default();
    let last = pasted.rsplit('\n').next().unwrap_or_default();
    let mut out = String::with_capacity(pasted.len() + 2);
    let mut rest = pasted;
    if own_line(first) && !before.is_empty() {
        let started = richtext::line_mark(before).filter(|mark| mark.body == before.len());
        match (started, richtext::line_mark(first)) {
            // An item just started takes the first one's words.
            (Some(_), Some(mark)) => rest = &pasted[mark.body..],
            _ => out.push('\n'),
        }
    } else if pasted.starts_with(MARKS) && word(before.chars().next_back()) {
        out.push(' ');
    }
    out.push_str(rest);
    if own_line(last) && !after.trim().is_empty() {
        out.push('\n');
    } else if pasted.ends_with(MARKS) && word(after.chars().next()) {
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::Style;

    fn text(text: &str) -> Inline {
        Inline::Text { text: text.to_owned(), style: Style::default() }
    }

    fn item(number: u32, words: &str) -> Block {
        Block::List { ordered: true, indent: 0, start: number, items: vec![vec![text(words)]] }
    }

    #[test]
    fn a_selection_keeps_its_blocks() {
        let clip = |pieces: Vec<(Block, bool)>| Clip { pieces, names: HashMap::new() }.written();
        let (plain, html) = clip(vec![
            (Block::Paragraph(vec![text("end")]), false),
            (item(2, "two"), true),
            (item(3, "thr"), false),
        ]);
        assert_eq!(plain, "end\n2. two\n3. thr");
        assert_eq!(html, "<div>end</div><ol start=\"2\"><li>two</li><li>thr</li></ol>");
        // Some words of an item aren't a list; the whole item is.
        assert_eq!(clip(vec![(item(2, "tw"), false)]).0, "tw");
        assert_eq!(clip(vec![(item(2, "two"), true)]).0, "2. two");
        assert_eq!(clip(vec![(Block::Code("a\nb".to_owned()), false)]).1, "<div>a<br>b</div>");
    }

    #[test]
    fn slices_keep_styles_and_whole_mentions() {
        let bold = Style { bold: true, ..Style::default() };
        let link = |text: Option<&str>| Inline::Link {
            url: "https://a.dev".to_owned(),
            text: text.map(str::to_owned),
            style: Style::default(),
        };
        let inlines =
            [text("añadido "), Inline::Text { text: "bold".to_owned(), style: bold }, Inline::User { id: "U1".into() }, link(Some("here")), link(None)];
        let places = [0..8, 8..12, 12..16, 16..20, 20..33];
        assert_eq!(
            slice(&inlines, &places, &(5..10)),
            [text("do "), Inline::Text { text: "bo".to_owned(), style: bold }]
        );
        assert_eq!(slice(&inlines, &places, &(14..18)), [Inline::User { id: "U1".into() }, link(Some("he"))]);
        assert_eq!(slice(&inlines, &places, &(20..25)), [text("https")]);
        assert_eq!(slice(&inlines, &places, &(0..33)), inlines);
    }

    #[test]
    fn lists_and_code_are_pasted_on_their_own_lines() {
        let paste = |text: &str, pasted: &str| {
            let at = text.find('|').unwrap();
            let text = text.replace('|', "");
            let pasted = fitted(&text, at..at, pasted);
            format!("{}{pasted}{}", &text[..at], &text[at..])
        };
        assert_eq!(paste("|", "- a\n- b"), "- a\n- b");
        assert_eq!(paste("see |", "- a\n- b"), "see \n- a\n- b");
        assert_eq!(paste("- |", "- a\n- b"), "- a\n- b");
        assert_eq!(paste("x\n| y", "> q"), "x\n> q\n y");
        assert_eq!(paste("a|", "```\nx\n```"), "a\n```\nx\n```");
        assert_eq!(paste("a |b", "*x* y"), "a *x* yb");
        assert_eq!(paste("a|b", "*x*"), "a *x* b");
    }
}
