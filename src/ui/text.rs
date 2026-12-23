//! Message bodies drawn as Slack draws them: styled runs, mentions on a
//! tint, inline code in orange, links in blue, emoji in colour (the
//! fastframe-emoji plugin paints standard ones; custom ones are pictures
//! painted over placeholders), code blocks, quotes and lists.

use std::ops::Range;
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CornerRadius, CursorIcon, Galley, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::{clip, controls};
use crate::backend::ChannelQuery;
use crate::blockkit::{Interaction, Kind, Origin};
use crate::richtext::{Block, Inline, Style};
use crate::theme;
use crate::workspace::Workspace;

/// Where a click in a body leads.
pub enum Target {
    Link(Link),
    /// An app's element was used.
    Use(Box<Interaction>),
    /// An app's menu wants its options for the text typed in it.
    Suggest(Box<Interaction>),
    SearchPeople(String),
    SearchChannels(ChannelQuery),
    /// Whatever else a control does.
    Do(Box<super::Action>),
}

/// Where a link in a text leads.
#[derive(Clone, Debug)]
pub enum Link {
    Url(String),
    User(String),
    Channel(String),
}

/// Laid out over each custom emoji, then covered by its picture.
const PLACEHOLDER: char = '\u{2003}';

#[derive(Clone, Copy)]
pub struct Base<'a> {
    pub size: f32,
    pub color: Color32,
    pub line_height: f32,
    /// Bold drawn as Lato Black, as Slack's header blocks are.
    pub heavy: bool,
    /// Where the blocks are, for their buttons and menus to work: only
    /// apps' messages and forms have live ones; elsewhere Slack draws them
    /// greyed.
    pub origin: Option<&'a Origin>,
}

impl Base<'_> {
    pub const BODY: Base<'static> = Base {
        size: 15.0,
        color: theme::TEXT,
        line_height: 22.0,
        heavy: false,
        origin: None,
    };
}

struct Rich {
    job: LayoutJob,
    links: Vec<(Range<usize>, Link)>,
    customs: Vec<String>,
    /// Inline code runs, outlined after layout as Slack boxes them.
    codes: Vec<Range<usize>>,
    chars: usize,
    /// Space before the next run: inline code keeps a little air around
    /// its box.
    pad: f32,
    /// Where each inline is.
    places: Vec<Range<usize>>,
}

impl Rich {
    fn new(wrap: f32) -> Self {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        job.halign = Align::LEFT;
        Self {
            job,
            links: Vec::new(),
            customs: Vec::new(),
            codes: Vec::new(),
            chars: 0,
            pad: 0.0,
            places: Vec::new(),
        }
    }

    fn push(&mut self, text: &str, format: TextFormat) -> Range<usize> {
        let start = self.chars;
        let count = text.chars().count();
        self.chars += count;
        let lead = std::mem::take(&mut self.pad);
        self.job.append(text, lead, format);
        start..self.chars
    }

    fn push_code(&mut self, text: &str, format: TextFormat) {
        self.pad = self.pad.max(3.0);
        let range = self.push(text, format);
        self.codes.push(range);
        self.pad = 3.0;
    }
}

fn format(style: Style, base: &Base) -> TextFormat {
    let font = match (style.bold, style.italic) {
        (true, true) => theme::bold_italic(base.size),
        (true, false) if base.heavy => theme::black(base.size),
        (true, false) => theme::bold(base.size),
        (false, true) => theme::italic(base.size),
        (false, false) => theme::regular(base.size),
    };
    let mut format = TextFormat {
        font_id: font,
        color: base.color,
        line_height: Some(base.line_height),
        valign: Align::Center,
        ..Default::default()
    };
    if style.strike {
        format.strikethrough = Stroke::new(1.0, base.color);
    }
    if style.code {
        // Slack: 12px mono on 15px text.
        format.font_id = theme::mono(base.size * 0.8);
        format.color = theme::CODE;
        format.background = theme::CODE_BG;
    }
    if style.highlight {
        format.color = theme::TEXT_STRONG;
        format.background = theme::SEARCH_HIGHLIGHT;
    }
    format
}

/// A paragraph that is only emoji is drawn large, as Slack's
/// "jumbomoji".
fn jumbo(inlines: &[Inline]) -> bool {
    let mut emoji = 0;
    for inline in inlines {
        match inline {
            Inline::Emoji { .. } => emoji += 1,
            Inline::Text { text, .. } if text.trim().is_empty() => {}
            _ => return false,
        }
    }
    emoji > 0 && emoji <= 23
}

fn build(ws: &Workspace, inlines: &[Inline], base: &Base, wrap: f32) -> Rich {
    let mut rich = Rich::new(wrap);
    let big = jumbo(inlines);
    // Slack draws emoji 22px tall in 15px text, 32px when alone.
    let emoji_size = if big { 32.0 } else { base.size * 22.0 / 15.0 };
    let emoji_line = if big { 38.0 } else { base.line_height };
    for inline in inlines {
        let start = rich.chars;
        match inline {
            Inline::Text { text, style } => {
                let text = text.replace(PLACEHOLDER, " ");
                if style.code {
                    rich.push_code(&text, format(*style, base));
                } else {
                    rich.push(&text, format(*style, base));
                }
            }
            Inline::Link { url, text, style } => {
                let mut fmt = format(*style, base);
                fmt.color = theme::LINK;
                let label = text.clone().unwrap_or_else(|| pretty_url(url));
                let range = rich.push(&label.replace(PLACEHOLDER, " "), fmt);
                rich.links.push((range, Link::Url(url.clone())));
            }
            Inline::User { id } => {
                let me = *id == ws.self_id;
                let mut fmt = format(Style::default(), base);
                fmt.color = if me { theme::MENTION_SELF } else { theme::LINK };
                fmt.background = if me { theme::MENTION_SELF_BG } else { theme::MENTION_BG };
                let range = rich.push(&format!("@{}", ws.user_label(id)), fmt);
                rich.links.push((range, Link::User(id.clone())));
            }
            Inline::Channel { id, name } => {
                let mut fmt = format(Style::default(), base);
                fmt.color = theme::LINK;
                fmt.background = theme::MENTION_BG;
                let label = name.clone().unwrap_or_else(|| ws.channel_label(id));
                let range = rich.push(&format!("#{label}"), fmt);
                rich.links.push((range, Link::Channel(id.clone())));
            }
            Inline::UserGroup { id, name } => {
                let mine = ws.my_groups.contains(id);
                let mut fmt = format(Style::default(), base);
                fmt.color = if mine { theme::MENTION_SELF } else { theme::LINK };
                fmt.background = if mine { theme::MENTION_SELF_BG } else { theme::MENTION_BG };
                rich.push(&ws.group_label(id, name.as_deref()), fmt);
            }
            Inline::Broadcast(range) => {
                let mut fmt = format(Style::default(), base);
                fmt.font_id = theme::bold(base.size);
                fmt.color = theme::MENTION_SELF;
                fmt.background = theme::MENTION_SELF_BG;
                rich.push(&format!("@{range}"), fmt);
            }
            Inline::Emoji { name, unicode } => {
                let mut fmt = format(Style::default(), base);
                fmt.line_height = Some(emoji_line);
                if let Some(text) = unicode.clone().or_else(|| ws.emoji_text(name)) {
                    fmt.font_id = theme::regular(emoji_size);
                    rich.push(&text, fmt);
                } else if let Some(url) = ws.custom_emoji_url(name) {
                    // An em space is as wide as its font is tall.
                    fmt.font_id = theme::regular(emoji_size);
                    rich.push(&PLACEHOLDER.to_string(), fmt);
                    rich.customs.push(url.to_owned());
                } else {
                    rich.push(&format!(":{name}:"), fmt);
                }
            }
        }
        rich.places.push(start..rich.chars);
    }
    rich
}

fn pretty_url(url: &str) -> String {
    url.strip_prefix("mailto:").unwrap_or(url).to_owned()
}

/// Draws `inlines` as one selectable paragraph and returns where a click
/// on a link or mention leads.
pub fn paragraph(ui: &mut Ui, ws: &Workspace, inlines: &[Inline], base: Base) -> Option<Target> {
    paragraph_with(ui, ws, inlines, base, None, &Block::Paragraph)
}

/// A paragraph with a small muted `suffix`, as Slack writes "(edited)".
/// Copied, it is the block `copied` makes of its text.
fn paragraph_with(
    ui: &mut Ui,
    ws: &Workspace,
    inlines: &[Inline],
    base: Base,
    suffix: Option<&str>,
    copied: &dyn Fn(Vec<Inline>) -> Block,
) -> Option<Target> {
    if inlines.is_empty() && suffix.is_none() {
        return None;
    }
    let mut rich = build(ws, inlines, &base, ui.available_width().max(40.0));
    if let Some(suffix) = suffix {
        rich.push(
            suffix,
            TextFormat {
                font_id: theme::regular(12.0),
                color: theme::MUTED,
                line_height: Some(base.line_height),
                valign: Align::Center,
                ..Default::default()
            },
        );
    }
    let galley = ui.painter().layout_job(rich.job);
    let response = ui.add(egui::Label::new(galley.clone()).selectable(true));
    clip::gather(ui, Some(ws), &galley, &response, |range| {
        let end = rich.places.last()?.end;
        let part = clip::slice(inlines, &rich.places, &range);
        (!part.is_empty()).then(|| (copied(part), range.start == 0 && range.end >= end))
    });
    super::textmenu::label(&response);
    let origin = response.rect.min;
    paint_customs(ui, &galley, origin, &rich.customs);
    paint_code_boxes(ui, &galley, origin, &rich.codes);

    if rich.links.is_empty() {
        return None;
    }
    let pointer = response.hover_pos()?;
    let index = char_at(&galley, pointer - origin.to_vec2())?;
    let (_, target) = rich.links.iter().find(|(range, _)| range.contains(&index))?;
    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    if let Link::Url(url) = target {
        response.clone().on_hover_text_at_pointer(url.as_str());
    }
    response.clicked().then(|| Target::Link(target.clone()))
}

/// The index of the character under `pos` (relative to the galley).
fn char_at(galley: &Galley, pos: egui::Pos2) -> Option<usize> {
    let mut index = 0;
    for row in &galley.rows {
        for glyph in &row.glyphs {
            let rect = glyph.logical_rect().translate(row.pos.to_vec2());
            if rect.contains(pos) {
                return Some(index);
            }
            index += 1;
        }
        if row.ends_with_newline {
            index += 1;
        }
    }
    None
}

/// Outlines each inline code run, row by row, as Slack's rounded boxes.
fn paint_code_boxes(ui: &Ui, galley: &Galley, origin: egui::Pos2, codes: &[Range<usize>]) {
    if codes.is_empty() {
        return;
    }
    let mut index = 0;
    for row in &galley.rows {
        let mut boxes: Vec<(usize, Rect)> = Vec::new();
        for glyph in &row.glyphs {
            if let Some(code) = codes.iter().position(|range| range.contains(&index)) {
                let rect = glyph.logical_rect().translate(row.pos.to_vec2() + origin.to_vec2());
                match boxes.last_mut() {
                    Some((last, union)) if *last == code => *union = union.union(rect),
                    _ => boxes.push((code, rect)),
                }
            }
            index += 1;
        }
        if row.ends_with_newline {
            index += 1;
        }
        for (_, rect) in boxes {
            let rect = Rect::from_center_size(rect.center(), vec2(rect.width() + 6.0, 18.0));
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(3),
                Stroke::new(1.0, theme::CODE_BORDER),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn paint_customs(ui: &Ui, galley: &Arc<Galley>, origin: egui::Pos2, customs: &[String]) {
    if customs.is_empty() {
        return;
    }
    let mut next = customs.iter();
    for row in &galley.rows {
        for glyph in &row.glyphs {
            if glyph.chr != PLACEHOLDER {
                continue;
            }
            let Some(url) = next.next() else { return };
            let cell = glyph
                .logical_rect()
                .translate(row.pos.to_vec2() + origin.to_vec2());
            let side = cell.width().min(cell.height());
            let rect = Rect::from_center_size(cell.center(), Vec2::splat(side));
            egui::Image::new(url.as_str())
                .show_loading_spinner(false)
                .paint_at(ui, rect);
        }
    }
}

/// Draws a message's blocks top to bottom.
pub fn blocks(ui: &mut Ui, ws: &Workspace, blocks: &[Block], base: Base) -> Option<Target> {
    blocks_edited(ui, ws, blocks, base, false)
}

/// The space Slack leaves between two blocks: none between rich text
/// sections and lists, a little around quotes and code, more between
/// Block Kit blocks.
fn gap(previous: &Block, next: &Block) -> f32 {
    let kit = |block: &Block| {
        matches!(
            block,
            Block::Header(_)
                | Block::Fields(_)
                | Block::Context(_)
                | Block::Divider
                | Block::Actions(_)
                | Block::Accessory { .. }
                | Block::Thumb { .. }
                | Block::Input(_)
                | Block::Image { .. }
        )
    };
    let boxed = |block: &Block| matches!(block, Block::Code(_) | Block::Quote(_));
    if kit(previous) || kit(next) {
        8.0
    } else if boxed(previous) || boxed(next) {
        4.0
    } else {
        0.0
    }
}

/// Draws blocks, ending with "(edited)" when the message was changed.
pub fn blocks_edited(ui: &mut Ui, ws: &Workspace, blocks: &[Block], base: Base, edited: bool) -> Option<Target> {
    let mut clicked = None;
    let last = blocks.len().saturating_sub(1);
    let inline_mark = edited && matches!(blocks.last(), Some(Block::Paragraph(_)));
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            ui.add_space(gap(&blocks[index - 1], block));
        }
        let hit = match block {
            Block::Paragraph(inlines) if inline_mark && index == last => {
                paragraph_with(ui, ws, inlines, base, Some(" (edited)"), &Block::Paragraph)
            }
            Block::Paragraph(inlines) => paragraph(ui, ws, inlines, base),
            Block::Header(inlines) => paragraph(
                ui,
                ws,
                &bold_all(inlines),
                Base {
                    color: theme::TEXT_STRONG,
                    heavy: true,
                    ..base
                },
            ),
            Block::Context(inlines) => paragraph(
                ui,
                ws,
                inlines,
                Base {
                    size: 12.0,
                    color: theme::TEXT_SECONDARY,
                    line_height: 18.0,
                    ..base
                },
            ),
            Block::Fields(fields) => fields_grid(ui, ws, fields, base),
            Block::Code(code) => {
                code_block(ui, code);
                None
            }
            Block::Quote(inlines) => quote(ui, ws, inlines, base),
            Block::List {
                ordered,
                indent,
                start,
                items,
            } => list(ui, ws, *ordered, *indent, *start, items, base),
            Block::Divider => {
                ui.add_space(4.0);
                super::widgets::hline(ui, theme::DIVIDER);
                ui.add_space(4.0);
                None
            }
            Block::Image { url, alt } => {
                let response = ui.add(
                    egui::Image::new(url.as_str())
                        .max_size(vec2(360.0, 360.0))
                        .corner_radius(8)
                        .sense(Sense::click()),
                );
                let response = response.on_hover_text(alt.as_str());
                response.clicked().then(|| Target::Link(Link::Url(url.clone())))
            }
            Block::Actions(elements) => {
                let mut hit = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for element in elements {
                        hit = hit.take().or(controls::element(ui, ws, element, base.origin, controls::MENU));
                    }
                });
                hit
            }
            Block::Accessory { body, element } => {
                let under = matches!(element.kind, Kind::Radio | Kind::Checkboxes);
                let width = match element.kind {
                    _ if under => 0.0,
                    Kind::Button { .. } | Kind::Workflow { .. } => {
                        let label = element.label.clone();
                        ui.painter().layout_no_wrap(label, theme::bold(13.0), theme::TEXT).size().x + 24.0
                    }
                    Kind::Overflow => 28.0,
                    _ => controls::MENU,
                };
                beside(
                    ui,
                    width,
                    |ui| blocks_edited(ui, ws, body, base, false),
                    |ui| controls::element(ui, ws, element, base.origin, controls::MENU),
                )
            }
            Block::Thumb { body, url, alt } => {
                const SIDE: f32 = 88.0;
                beside(
                    ui,
                    SIDE,
                    |ui| blocks_edited(ui, ws, body, base, false),
                    |ui| {
                        let image = egui::Image::new(url.as_str())
                            .fit_to_exact_size(Vec2::splat(SIDE))
                            .corner_radius(8)
                            .sense(Sense::click());
                        let response = ui.add(image).on_hover_text(alt.as_str());
                        response.clicked().then(|| Target::Link(Link::Url(url.clone())))
                    },
                )
            }
            Block::Input(input) => controls::input(ui, ws, input, base.origin, None),
        };
        clicked = clicked.or(hit);
    }
    if edited && !inline_mark {
        ui.label(egui::RichText::new("(edited)").font(theme::regular(12.0)).color(theme::MUTED));
    }
    clicked
}

fn bold_all(inlines: &[Inline]) -> Vec<Inline> {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text { text, style } => Inline::Text {
                text: text.clone(),
                style: Style { bold: true, ..*style },
            },
            other => other.clone(),
        })
        .collect()
}

/// A section's fields, two to a row in 300px columns as Slack lays them.
pub fn fields_grid(ui: &mut Ui, ws: &Workspace, fields: &[Vec<Block>], base: Base) -> Option<Target> {
    let column = (ui.available_width() / 2.0).min(300.0);
    let mut hit = None;
    for (row, pair) in fields.chunks(2).enumerate() {
        if row > 0 {
            ui.add_space(8.0);
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for field in pair {
                ui.allocate_ui(vec2(column, 0.0), |ui| {
                    ui.set_width(column - 8.0);
                    ui.vertical(|ui| {
                        if let Some(target) = blocks(ui, ws, field, base) {
                            hit = Some(target);
                        }
                    });
                });
            }
        });
    }
    hit
}

/// A section's text with its accessory, `width` wide, at the right; under
/// the text when it has no width of its own.
fn beside(
    ui: &mut Ui,
    width: f32,
    body: impl FnOnce(&mut Ui) -> Option<Target>,
    accessory: impl FnOnce(&mut Ui) -> Option<Target>,
) -> Option<Target> {
    if width == 0.0 {
        let hit = body(ui);
        ui.add_space(8.0);
        return hit.or(accessory(ui));
    }
    let gap = 16.0;
    let column = (ui.available_width().min(600.0) - width - gap).max(80.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let hit = ui
            .allocate_ui(vec2(column, 0.0), |ui| {
                ui.set_width(column);
                ui.vertical(body).inner
            })
            .inner;
        ui.add_space(gap);
        hit.or(ui.vertical(accessory).inner)
    })
    .inner
}

fn code_block(ui: &mut Ui, code: &str) {
    egui::Frame::new()
        .fill(theme::CODE_BG)
        .stroke(Stroke::new(1.0, theme::CODE_BORDER))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut job = LayoutJob::single_section(
                code.to_owned(),
                TextFormat {
                    font_id: theme::mono(12.0),
                    color: theme::TEXT,
                    line_height: Some(18.0),
                    ..Default::default()
                },
            );
            job.wrap.max_width = ui.available_width();
            let galley = ui.painter().layout_job(job);
            let response = ui.add(egui::Label::new(galley.clone()).selectable(true));
            clip::gather(ui, None, &galley, &response, |range| {
                let part: String = code.chars().skip(range.start).take(range.len()).collect();
                let whole = part.len() == code.len();
                Some((Block::Code(part), whole))
            });
            super::textmenu::label(&response);
        });
}

fn quote(ui: &mut Ui, ws: &Workspace, inlines: &[Inline], base: Base) -> Option<Target> {
    let top = ui.cursor().top();
    let left = ui.cursor().left();
    let mut hit = None;
    ui.horizontal_top(|ui| {
        ui.add_space(16.0);
        ui.vertical(|ui| {
            hit = paragraph_with(ui, ws, inlines, base, None, &Block::Quote);
        });
    });
    let bottom = ui.min_rect().bottom();
    ui.painter().rect_filled(
        Rect::from_min_max(pos2(left, top), pos2(left + 4.0, bottom)),
        CornerRadius::same(8),
        theme::QUOTE_BAR,
    );
    hit
}

/// An ordered list's marker at `indent`: 1. at the top level, then a.,
/// then i., repeating, as Slack numbers nested lists.
fn ordered_marker(indent: u8, number: usize) -> String {
    match indent % 3 {
        0 => format!("{number}."),
        1 => {
            let mut letters = String::new();
            let mut n = number;
            while n > 0 {
                n -= 1;
                letters.insert(0, char::from(b'a' + (n % 26) as u8));
                n /= 26;
            }
            format!("{letters}.")
        }
        _ => {
            const NUMERALS: [(usize, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let mut roman = String::new();
            let mut n = number;
            for (value, numeral) in NUMERALS {
                while n >= value {
                    roman.push_str(numeral);
                    n -= value;
                }
            }
            format!("{roman}.")
        }
    }
}

fn list(
    ui: &mut Ui,
    ws: &Workspace,
    ordered: bool,
    indent: u8,
    start: u32,
    items: &[Vec<Inline>],
    base: Base,
) -> Option<Target> {
    let mut hit = None;
    for (index, item) in items.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Each level sits 28px further in; the marker fills those 28px.
            ui.add_space(f32::from(indent) * 28.0);
            let (rect, _) = ui.allocate_exact_size(vec2(28.0, base.line_height), Sense::hover());
            let center = pos2(rect.left() + 10.0, rect.center().y);
            if ordered {
                ui.painter().text(
                    pos2(rect.left() + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    ordered_marker(indent, start as usize + index),
                    theme::regular(base.size),
                    base.color,
                );
            } else {
                let painter = ui.painter();
                match indent % 3 {
                    0 => painter.circle_filled(center, 3.0, base.color),
                    1 => painter.circle_stroke(center, 2.6, Stroke::new(1.2, base.color)),
                    _ => painter.rect_filled(Rect::from_center_size(center, Vec2::splat(5.5)), 1.0, base.color),
                };
            }
            ui.vertical(|ui| {
                let start = if ordered { start + index as u32 } else { 1 };
                let copied = |part| Block::List { ordered, indent, start, items: vec![part] };
                if let Some(target) = paragraph_with(ui, ws, item, base, None, &copied) {
                    hit = Some(target);
                }
            });
        });
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::ordered_marker;

    #[test]
    fn nested_lists_number_like_slack() {
        assert_eq!(ordered_marker(0, 3), "3.");
        assert_eq!(ordered_marker(1, 2), "b.");
        assert_eq!(ordered_marker(1, 27), "aa.");
        assert_eq!(ordered_marker(2, 4), "iv.");
        assert_eq!(ordered_marker(2, 1994), "mcmxciv.");
        assert_eq!(ordered_marker(3, 1), "1.");
    }
}
