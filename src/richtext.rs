//! Message bodies: Slack's Block Kit `rich_text` (what the web client sends
//! and receives), the older `mrkdwn` text, and the composer's text turned
//! back into `rich_text` the way the web client's editor does.

pub mod doc;
pub mod html;

use std::ops::Range;

use serde_json::{Value, json};

use crate::blockkit::{Element, Input};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// A word a search matched (`client_highlight`); never sent.
    pub highlight: bool,
}

impl Style {
    fn from_json(value: &Value) -> Self {
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        Self {
            bold: flag("bold"),
            italic: flag("italic"),
            strike: flag("strike"),
            code: flag("code"),
            highlight: flag("client_highlight"),
        }
    }

    fn to_json(self) -> Option<Value> {
        if self == Self::default() {
            return None;
        }
        let mut style = serde_json::Map::new();
        for (key, on) in [
            ("bold", self.bold),
            ("italic", self.italic),
            ("strike", self.strike),
            ("code", self.code),
        ] {
            if on {
                style.insert(key.to_owned(), Value::Bool(true));
            }
        }
        Some(Value::Object(style))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text { text: String, style: Style },
    Link { url: String, text: Option<String>, style: Style },
    User { id: String },
    Channel { id: String, name: Option<String> },
    UserGroup { id: String, name: Option<String> },
    /// `@here`, `@channel`, `@everyone`.
    Broadcast(String),
    /// `unicode` is the emoji itself when it is a standard one; a custom
    /// emoji is looked up by name when drawn.
    Emoji { name: String, unicode: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Code(String),
    Quote(Vec<Inline>),
    List {
        ordered: bool,
        indent: u8,
        start: u32,
        items: Vec<Vec<Inline>>,
    },
    Header(Vec<Inline>),
    Context(Vec<Inline>),
    Divider,
    Image { url: String, alt: String },
    /// Buttons, menus and pickers in a row.
    Actions(Vec<Element>),
    /// A section with a button, menu or picker beside its text.
    Accessory { body: Vec<Block>, element: Box<Element> },
    /// A section with a small picture beside its text.
    Thumb { body: Vec<Block>, url: String, alt: String },
    /// A labelled field to fill in.
    Input(Box<Input>),
    /// A section's fields, laid out two to a row.
    Fields(Vec<Vec<Block>>),
}

impl Inline {
    /// The id of who or what it mentions.
    pub fn mentioned(&self) -> Option<&str> {
        match self {
            Inline::User { id } | Inline::Channel { id, .. } | Inline::UserGroup { id, .. } => Some(id),
            _ => None,
        }
    }
}

impl Block {
    /// The text of a paragraph, a quote or a list.
    pub fn inlines(&self) -> impl Iterator<Item = &Inline> {
        let (own, items): (&[Inline], &[Vec<Inline>]) = match self {
            Block::Paragraph(inlines) | Block::Quote(inlines) | Block::Context(inlines) | Block::Header(inlines) => {
                (inlines, &[])
            }
            Block::List { items, .. } => (&[], items),
            _ => (&[], &[]),
        };
        own.iter().chain(items.iter().flatten())
    }
}

/// Puts the text of `blocks` in italics.
pub fn italicize(blocks: &mut [Block]) {
    for block in blocks {
        if let Block::Paragraph(inlines) = block {
            for inline in inlines {
                if let Inline::Text { style, .. } | Inline::Link { style, .. } = inline {
                    style.italic = true;
                }
            }
        }
    }
}

/// `blocks` with the text of sections that have an accessory taken out of
/// them, for reading what a message says.
pub fn text_blocks(blocks: &[Block]) -> impl Iterator<Item = &Block> {
    blocks.iter().flat_map(|block| match block {
        Block::Accessory { body, .. } | Block::Thumb { body, .. } => body.as_slice(),
        _ => std::slice::from_ref(block),
    })
}

/// A `<!date^ts^format|fallback>` token as Slack writes it in the reader's
/// time zone: `{date_num}`, `{date}`, `{date_short}`, `{date_long}`, their
/// `_pretty` forms (today/yesterday), `{time}` and `{time_secs}`.
pub fn format_date(ts: i64, format: &str) -> Option<String> {
    use chrono::{Datelike, Local};
    let time = chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&Local);
    let today = Local::now().date_naive();
    let ordinal = |day: u32| match (day % 10, day % 100) {
        (1, n) if n != 11 => "st",
        (2, n) if n != 12 => "nd",
        (3, n) if n != 13 => "rd",
        _ => "th",
    };
    let pretty = |fallback: String| {
        if time.date_naive() == today {
            "today".to_owned()
        } else if Some(time.date_naive()) == today.pred_opt() {
            "yesterday".to_owned()
        } else if Some(time.date_naive()) == today.succ_opt() {
            "tomorrow".to_owned()
        } else {
            fallback
        }
    };
    let day = time.day();
    let year = if time.year() == today.year() {
        String::new()
    } else {
        format!(", {}", time.year())
    };
    let date = format!("{} {day}{}{year}", time.format("%B"), ordinal(day));
    let short = format!("{} {day}{year}", time.format("%b"));
    let long = format!("{}, {date}", time.format("%A"));
    let mut out = format.to_owned();
    for (token, value) in [
        ("{date_num}", time.format("%Y-%m-%d").to_string()),
        ("{date_short_pretty}", pretty(short.clone())),
        ("{date_long_pretty}", pretty(long.clone())),
        ("{date_pretty}", pretty(date.clone())),
        ("{date_short}", short),
        ("{date_long}", long),
        ("{date}", date),
        ("{time_secs}", time.format("%-I:%M:%S %p").to_string()),
        ("{time}", time.format("%-I:%M %p").to_string()),
    ] {
        out = out.replace(token, &value);
    }
    Some(out)
}

/// The text of a standard emoji by Slack name, with an optional skin tone
/// (2 to 6, as Slack numbers them).
pub fn emoji_by_name(name: &str, skin_tone: Option<u8>) -> Option<String> {
    let (name, tone) = match name.split_once("::skin-tone-") {
        Some((base, tone)) => (base, tone.parse::<u8>().ok()),
        None => (name, skin_tone),
    };
    let emoji = standard_emoji(name)?;
    let emoji = match tone.and_then(skin_tone_of) {
        Some(tone) => emoji.with_skin_tone(tone).unwrap_or(emoji),
        None => emoji,
    };
    Some(emoji.as_str().to_owned())
}

/// A standard emoji by its Slack name (without a skin tone).
pub fn standard_emoji(name: &str) -> Option<&'static emojis::Emoji> {
    emojis::get_by_shortcode(name).or_else(|| emojis::get_by_shortcode(&alias(name)))
}

/// Slack names a few emoji differently from GitHub's list.
fn alias(name: &str) -> String {
    match name {
        "thumbsup" => "+1".into(),
        "thumbsdown" => "-1".into(),
        "simple_smile" => "slightly_smiling_face".into(),
        "slightly_smiling_face" => "slightly_smiling_face".into(),
        "white_check_mark" => "white_check_mark".into(),
        "heavy_check_mark" => "heavy_check_mark".into(),
        "face_with_rolling_eyes" => "roll_eyes".into(),
        "hugging_face" => "hugs".into(),
        other => other.replace('-', "_"),
    }
}

/// The standard emoji `text` starts with, as Slack names it (with
/// `::skin-tone-N` for a toned one), and its length in bytes: the longest
/// sequence the emoji list knows, so a family or a flag is one emoji.
fn leading_emoji(text: &str) -> Option<(String, &'static emojis::Emoji, usize)> {
    let ends: Vec<usize> = text.char_indices().take(12).map(|(at, c)| at + c.len_utf8()).collect();
    let (emoji, len) = ends.iter().rev().find_map(|&end| emojis::get(&text[..end]).map(|emoji| (emoji, end)))?;
    let base = emoji.with_skin_tone(emojis::SkinTone::Default).unwrap_or(emoji);
    let name = base.shortcode()?;
    let tone = match emoji.skin_tone() {
        Some(emojis::SkinTone::Light) => Some(2),
        Some(emojis::SkinTone::MediumLight) => Some(3),
        Some(emojis::SkinTone::Medium) => Some(4),
        Some(emojis::SkinTone::MediumDark) => Some(5),
        Some(emojis::SkinTone::Dark) => Some(6),
        _ => None,
    };
    let name = match tone {
        Some(tone) => format!("{name}::skin-tone-{tone}"),
        None => name.to_owned(),
    };
    Some((name, emoji, len))
}

pub fn skin_tone_of(tone: u8) -> Option<emojis::SkinTone> {
    Some(match tone {
        2 => emojis::SkinTone::Light,
        3 => emojis::SkinTone::MediumLight,
        4 => emojis::SkinTone::Medium,
        5 => emojis::SkinTone::MediumDark,
        6 => emojis::SkinTone::Dark,
        _ => return None,
    })
}

/// `1f44b` or `1f468-200d-1f4bb` as text.
fn unicode_from_hex(hex: &str) -> Option<String> {
    hex.split('-')
        .map(|part| u32::from_str_radix(part, 16).ok().and_then(char::from_u32))
        .collect()
}

// ---------------------------------------------------------------------------
// Block Kit

pub fn from_blocks(blocks: &[Value]) -> Vec<Block> {
    let mut out = Vec::new();
    for block in blocks {
        let block_id = block["block_id"].as_str().unwrap_or_default();
        match block["type"].as_str().unwrap_or_default() {
            "rich_text" => {
                for element in block["elements"].as_array().into_iter().flatten() {
                    rich_element(element, &mut out);
                }
            }
            "section" => {
                let mut body = Vec::new();
                if block["text"].is_object() {
                    text_object(&block["text"], &mut body);
                }
                let fields: Vec<Vec<Block>> = block["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|field| {
                        let mut blocks = Vec::new();
                        text_object(field, &mut blocks);
                        blocks
                    })
                    .collect();
                if !fields.is_empty() {
                    body.push(Block::Fields(fields));
                }
                let accessory = &block["accessory"];
                if let Some(url) = accessory["image_url"].as_str() {
                    let alt = accessory["alt_text"].as_str().unwrap_or_default().to_owned();
                    out.push(Block::Thumb { body, url: url.to_owned(), alt });
                } else if let Some(element) = Element::from_json(accessory, block_id) {
                    out.push(Block::Accessory { body, element: Box::new(element) });
                } else {
                    out.append(&mut body);
                }
            }
            "input" => out.extend(Input::from_json(block).map(|input| Block::Input(Box::new(input)))),
            "header" => {
                let text = block["text"]["text"].as_str().unwrap_or_default();
                out.push(Block::Header(plain(text)));
            }
            "context" => {
                let mut inlines = Vec::new();
                for element in block["elements"].as_array().into_iter().flatten() {
                    if let Some(text) = element["text"].as_str() {
                        if !inlines.is_empty() {
                            inlines.push(text_inline("  "));
                        }
                        if element["type"] == "mrkdwn" {
                            inlines.extend(parse_inline(text, Mode::Mrkdwn, &[]));
                        } else {
                            inlines.extend(plain(text));
                        }
                    }
                }
                if !inlines.is_empty() {
                    out.push(Block::Context(inlines));
                }
            }
            "divider" => out.push(Block::Divider),
            "image" => {
                if let Some(url) = block["image_url"].as_str() {
                    out.push(Block::Image {
                        url: url.to_owned(),
                        alt: block["alt_text"].as_str().unwrap_or_default().to_owned(),
                    });
                }
            }
            "actions" => {
                let elements: Vec<Element> = block["elements"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|element| Element::from_json(element, block_id))
                    .collect();
                if !elements.is_empty() {
                    out.push(Block::Actions(elements));
                }
            }
            _ => {}
        }
    }
    out
}

fn text_object(text: &Value, out: &mut Vec<Block>) {
    let body = text["text"].as_str().unwrap_or_default();
    if text["type"] == "mrkdwn" {
        out.extend(from_mrkdwn(body));
    } else if !body.is_empty() {
        out.push(Block::Paragraph(plain(body)));
    }
}

fn plain(text: &str) -> Vec<Inline> {
    vec![text_inline(text)]
}

fn text_inline(text: &str) -> Inline {
    Inline::Text {
        text: text.to_owned(),
        style: Style::default(),
    }
}

fn rich_element(element: &Value, out: &mut Vec<Block>) {
    let children = || element["elements"].as_array().into_iter().flatten();
    match element["type"].as_str().unwrap_or_default() {
        "rich_text_section" => {
            let mut inlines = rich_inlines(element);
            trim_trailing_newline(&mut inlines);
            out.push(Block::Paragraph(inlines));
        }
        "rich_text_preformatted" => {
            let mut code = String::new();
            for child in children() {
                match child["type"].as_str().unwrap_or_default() {
                    "link" => code.push_str(
                        child["text"]
                            .as_str()
                            .or_else(|| child["url"].as_str())
                            .unwrap_or_default(),
                    ),
                    _ => code.push_str(child["text"].as_str().unwrap_or_default()),
                }
            }
            out.push(Block::Code(code.trim_end_matches('\n').to_owned()));
        }
        "rich_text_quote" => {
            let mut inlines = rich_inlines(element);
            trim_trailing_newline(&mut inlines);
            out.push(Block::Quote(inlines));
        }
        "rich_text_list" => {
            let items = children()
                .map(|item| {
                    let mut inlines = rich_inlines(item);
                    trim_trailing_newline(&mut inlines);
                    inlines
                })
                .collect();
            out.push(Block::List {
                ordered: element["style"] == "ordered",
                indent: element["indent"].as_u64().unwrap_or(0).min(8) as u8,
                start: element["offset"].as_u64().unwrap_or(0) as u32 + 1,
                items,
            });
        }
        _ => {}
    }
}

fn trim_trailing_newline(inlines: &mut [Inline]) {
    if let Some(Inline::Text { text, .. }) = inlines.last_mut()
        && text.ends_with('\n')
    {
        text.pop();
    }
}

fn rich_inlines(section: &Value) -> Vec<Inline> {
    let mut out = Vec::new();
    for element in section["elements"].as_array().into_iter().flatten() {
        let style = Style::from_json(&element["style"]);
        let inline = match element["type"].as_str().unwrap_or_default() {
            "text" => Inline::Text {
                text: element["text"].as_str().unwrap_or_default().to_owned(),
                style,
            },
            "link" => Inline::Link {
                url: element["url"].as_str().unwrap_or_default().to_owned(),
                text: element["text"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                style,
            },
            "user" => Inline::User {
                id: element["user_id"].as_str().unwrap_or_default().to_owned(),
            },
            "channel" => Inline::Channel {
                id: element["channel_id"].as_str().unwrap_or_default().to_owned(),
                name: None,
            },
            "usergroup" => Inline::UserGroup {
                id: element["usergroup_id"].as_str().unwrap_or_default().to_owned(),
                name: None,
            },
            "broadcast" => Inline::Broadcast(element["range"].as_str().unwrap_or("here").to_owned()),
            "emoji" => {
                let name = element["name"].as_str().unwrap_or_default().to_owned();
                let tone = element["skin_tone"].as_u64().map(|tone| tone as u8);
                let unicode = element["unicode"]
                    .as_str()
                    .filter(|_| tone.is_none())
                    .and_then(unicode_from_hex)
                    .or_else(|| emoji_by_name(&name, tone));
                Inline::Emoji { name, unicode }
            }
            "date" => Inline::Text {
                text: element["timestamp"]
                    .as_i64()
                    .and_then(|ts| format_date(ts, element["format"].as_str().unwrap_or("{date}")))
                    .or_else(|| element["fallback"].as_str().map(str::to_owned))
                    .unwrap_or_default(),
                style,
            },
            "color" => Inline::Text {
                text: element["value"].as_str().unwrap_or_default().to_owned(),
                style,
            },
            _ => continue,
        };
        out.push(inline);
    }
    out
}

// ---------------------------------------------------------------------------
// mrkdwn

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Slack's stored text: `<...>` references and HTML entities.
    Mrkdwn,
    /// What a person typed: bare links and `@name` mentions.
    Composer,
}

/// Parses Slack's `mrkdwn` (a message's `text`, attachments, section blocks).
pub fn from_mrkdwn(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for chunk in split_lines(text) {
        match chunk {
            Chunk::Code(code) => out.push(Block::Code(decode_entities(&code))),
            Chunk::Quote(lines) => out.push(Block::Quote(parse_inline(&lines, Mode::Mrkdwn, &[]))),
            Chunk::List(ordered, items) => out.push(Block::List {
                ordered,
                indent: 0,
                start: 1,
                items: items
                    .iter()
                    .map(|item| parse_inline(item, Mode::Mrkdwn, &[]))
                    .collect(),
            }),
            Chunk::Text(lines) => {
                out.push(Block::Paragraph(parse_inline(&lines, Mode::Mrkdwn, &[])))
            }
        }
    }
    out
}

enum Chunk {
    Text(String),
    Code(String),
    Quote(String),
    List(bool, Vec<String>),
}

fn quote_body(line: &str) -> Option<&str> {
    line.strip_prefix("&gt; ")
        .or_else(|| line.strip_prefix("&gt;"))
        .or_else(|| line.strip_prefix("> "))
        .or_else(|| line.strip_prefix('>'))
}

fn bullet_body(line: &str) -> Option<&str> {
    line.strip_prefix("• ")
        .or_else(|| line.strip_prefix("- "))
        .or_else(|| line.strip_prefix("* "))
}

fn ordered_body(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    line[digits..].strip_prefix(". ")
}

/// Splits text into code fences, quotes, lists and plain runs.
fn split_lines(text: &str) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.trim_start().strip_prefix("```") {
            // A fence: up to the closing ``` (possibly on this same line).
            let mut code = String::new();
            let mut closed = false;
            if let Some(end) = rest.find("```") {
                code.push_str(&rest[..end]);
                let after = rest[end + 3..].trim();
                out.push(Chunk::Code(code));
                if !after.is_empty() {
                    push_text(&mut out, after);
                }
                continue;
            }
            code.push_str(rest);
            for next in lines.by_ref() {
                if let Some(end) = next.find("```") {
                    if !next[..end].is_empty() {
                        if !code.is_empty() {
                            code.push('\n');
                        }
                        code.push_str(&next[..end]);
                    }
                    closed = true;
                    let after = next[end + 3..].trim();
                    out.push(Chunk::Code(std::mem::take(&mut code)));
                    if !after.is_empty() {
                        push_text(&mut out, after);
                    }
                    break;
                }
                if !code.is_empty() {
                    code.push('\n');
                }
                code.push_str(next);
            }
            if !closed {
                out.push(Chunk::Code(code));
            }
        } else if let Some(body) = quote_body(line) {
            match out.last_mut() {
                Some(Chunk::Quote(existing)) => {
                    existing.push('\n');
                    existing.push_str(body);
                }
                _ => out.push(Chunk::Quote(body.to_owned())),
            }
        } else if let Some(body) = bullet_body(line) {
            match out.last_mut() {
                Some(Chunk::List(false, items)) => items.push(body.to_owned()),
                _ => out.push(Chunk::List(false, vec![body.to_owned()])),
            }
        } else if let Some(body) = ordered_body(line) {
            match out.last_mut() {
                Some(Chunk::List(true, items)) => items.push(body.to_owned()),
                _ => out.push(Chunk::List(true, vec![body.to_owned()])),
            }
        } else {
            push_text(&mut out, line);
        }
    }
    out
}

fn push_text(out: &mut Vec<Chunk>, line: &str) {
    match out.last_mut() {
        Some(Chunk::Text(existing)) => {
            existing.push('\n');
            existing.push_str(line);
        }
        _ => out.push(Chunk::Text(line.to_owned())),
    }
}

pub fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Typed marks mean nothing against a word (`5*3*2`). Where a style starts
/// or ends inside one, this invisible character (a word joiner) stands
/// between the two. It isn't sent.
const EDGE: char = '\u{2060}';
/// Before a mark that is only a character. Invisible, and not sent either.
const ESCAPE: char = '\u{2062}';

/// Marked text for others to read, without the invisible characters.
pub fn readable(marked: &str) -> String {
    marked.replace([EDGE, ESCAPE], "")
}

fn is_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || c == EDGE || (c.is_ascii_punctuation() && !is_mark(c)))
}

fn is_mark(c: char) -> bool {
    matches!(c, '*' | '_' | '~' | '`')
}

/// Whether a `delimiter` next to `neighbour` can open or close a span: at
/// a boundary, or against another kind of mark (`*_both_*`, `*a*_b_`).
fn at_edge(neighbour: Option<char>, delimiter: char) -> bool {
    is_boundary(neighbour) || neighbour.is_some_and(|c| is_mark(c) && c != delimiter)
}

/// The length of the `` `code` `` opening `rest`; typed code stays on its line.
fn code_length(rest: &str, multiline: bool) -> Option<usize> {
    let body = rest.strip_prefix('`')?;
    let mut escaped = false;
    let end = body.find(|c| {
        let ends = (c == '`' && !escaped) || (!multiline && c == '\n');
        escaped = c == ESCAPE;
        ends
    })?;
    (end > 0 && body[end..].starts_with('`')).then_some(end + 2)
}

/// `*bold*`, `_italic_` or `~strike~` opening `rest` after `prev`: the
/// mark and the offset of its closing twin.
fn styled_span(rest: &str, prev: Option<char>) -> Option<(char, usize)> {
    let c = rest.chars().next()?;
    if !matches!(c, '*' | '_' | '~') || !at_edge(prev, c) {
        return None;
    }
    closing(rest, c).map(|end| (c, end))
}

/// `[text](https://…)` opening `rest`: where the text ends and the
/// whole length.
fn labelled_link(rest: &str) -> Option<(usize, usize)> {
    let body = rest.strip_prefix('[')?;
    let close = body.find(']')?;
    if close == 0 || body[..close].contains(['\n', '[']) {
        return None;
    }
    let target = body[close + 1..].strip_prefix('(')?;
    let end = target.find(')')?;
    let url = &target[..end];
    let scheme = ["https://", "http://", "mailto:"]
        .into_iter()
        .find(|scheme| url.starts_with(scheme))?;
    if url.len() == scheme.len() || url.contains(char::is_whitespace) {
        return None;
    }
    Some((1 + close, 1 + close + 2 + end + 1))
}

fn is_emoji_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '\'')
}

pub type IsCustom<'a> = &'a dyn Fn(&str) -> bool;

fn no_custom(_: &str) -> bool {
    false
}

/// Parses inline formatting. `mentions` are `(label, user id)` pairs the
/// composer inserted as `@label`.
fn parse_inline(text: &str, mode: Mode, mentions: &[(String, String)]) -> Vec<Inline> {
    parse_inline_with(text, mode, mentions, &no_custom)
}

fn parse_inline_with(
    text: &str,
    mode: Mode,
    mentions: &[(String, String)],
    is_custom: IsCustom<'_>,
) -> Vec<Inline> {
    let mut out = Vec::new();
    parse_styled(text, mode, Style::default(), mentions, is_custom, &mut out);
    out
}

fn parse_styled(
    text: &str,
    mode: Mode,
    style: Style,
    mentions: &[(String, String)],
    is_custom: IsCustom<'_>,
    out: &mut Vec<Inline>,
) {
    let mut buffer = String::new();
    let flush = |buffer: &mut String, out: &mut Vec<Inline>| {
        if buffer.is_empty() {
            return;
        }
        let text = if mode == Mode::Mrkdwn {
            decode_entities(buffer)
        } else {
            buffer.clone()
        };
        buffer.clear();
        if let Some(Inline::Text { text: last, style: last_style }) = out.last_mut()
            && *last_style == style
        {
            last.push_str(&text);
            return;
        }
        out.push(Inline::Text { text, style });
    };

    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or_default();
        let prev = text[..i].chars().next_back();

        // <@U123>, <#C123|name>, <https://...|label>, <!here>
        if mode == Mode::Mrkdwn && c == '<'
            && let Some(end) = rest.find('>')
        {
            let inner = &rest[1..end];
            flush(&mut buffer, out);
            out.push(reference(inner, style));
            i += end + 1;
            continue;
        }

        if mode == Mode::Composer && matches!(c, EDGE | ESCAPE) {
            i += c.len_utf8();
            if c == ESCAPE
                && let Some(literal) = text[i..].chars().next()
            {
                buffer.push(literal);
                i += literal.len_utf8();
            }
            continue;
        }

        if c == '`' && let Some(len) = code_length(rest, mode == Mode::Mrkdwn) {
            flush(&mut buffer, out);
            let code = &rest[1..len - 1];
            out.push(Inline::Text {
                text: if mode == Mode::Mrkdwn {
                    decode_entities(code)
                } else {
                    readable(code)
                },
                style: Style { code: true, ..style },
            });
            i += len;
            continue;
        }

        if mode == Mode::Composer && c == '['
            && let Some((label_end, len)) = labelled_link(rest)
        {
            flush(&mut buffer, out);
            out.push(Inline::Link {
                url: rest[label_end + 2..len - 1].to_owned(),
                text: Some(rest[1..label_end].to_owned()),
                style,
            });
            i += len;
            continue;
        }

        if let Some((c, end)) = styled_span(rest, prev) {
            flush(&mut buffer, out);
            let mut inner_style = style;
            match c {
                '*' => inner_style.bold = true,
                '_' => inner_style.italic = true,
                _ => inner_style.strike = true,
            }
            parse_styled(&rest[1..end], mode, inner_style, mentions, is_custom, out);
            i += end + 1;
            continue;
        }

        if c == ':'
            && let Some(len) = rest[1..].find(':')
            && len > 0
            && len < 64
            && rest[1..1 + len].chars().all(is_emoji_name_char)
        {
            let mut name = rest[1..1 + len].to_owned();
            let mut consumed = len + 2;
            if let Some(tone) = rest[consumed..].strip_prefix(":skin-tone-")
                && let Some(digit) = tone.chars().next().filter(char::is_ascii_digit)
                && tone[1..].starts_with(':')
            {
                name = format!("{name}::skin-tone-{digit}");
                consumed += ":skin-tone-".len() + 2;
            }
            let unicode = emoji_by_name(&name, None);
            // Custom emoji are only known by name: stored text keeps every
            // well-formed name and the view decides; typed text only names
            // the workspace knows, so "10:30:45" stays text.
            if unicode.is_some() || mode == Mode::Mrkdwn || is_custom(&name) {
                flush(&mut buffer, out);
                out.push(Inline::Emoji { name, unicode });
                i += consumed;
                continue;
            }
        }

        // An emoji typed as itself (picked from the suggestions or the
        // system's picker) goes out as Slack's composer sends one.
        if mode == Mode::Composer
            && !c.is_ascii()
            && let Some((name, emoji, len)) = leading_emoji(rest)
        {
            flush(&mut buffer, out);
            out.push(Inline::Emoji {
                name,
                unicode: Some(emoji.as_str().to_owned()),
            });
            i += len;
            continue;
        }

        if mode == Mode::Composer
            && is_boundary(prev)
            && (rest.starts_with("https://") || rest.starts_with("http://"))
            && let Some(len) = link_length(rest)
        {
            flush(&mut buffer, out);
            out.push(Inline::Link {
                url: rest[..len].to_owned(),
                text: None,
                style,
            });
            i += len;
            continue;
        }

        if mode == Mode::Composer
            && let Some((mention, len)) = leading_mention(rest, prev, mentions)
        {
            flush(&mut buffer, out);
            out.push(mention);
            i += len;
            continue;
        }

        buffer.push(c);
        i += c.len_utf8();
    }
    flush(&mut buffer, out);
}

/// The mention that typed text opens with, and its length: one of
/// `mentions`, or `@here` and the like. `prev` is what comes before it.
fn leading_mention(text: &str, prev: Option<char>, mentions: &[(String, String)]) -> Option<(Inline, usize)> {
    let channel = text.starts_with('#');
    if !(channel || text.starts_with('@')) || !(is_boundary(prev) || prev.is_some_and(is_mark)) {
        return None;
    }
    let body = &text[1..];
    let picked = mentions
        .iter()
        .filter(|(_, id)| is_channel_id(id) == channel)
        .filter_map(|(label, id)| Some((label, id, label_length(body, label)?)))
        .max_by_key(|(label, ..)| label.len());
    if let Some((label, id, len)) = picked {
        let (id, name) = (id.clone(), Some(label.clone()));
        let mention = if channel {
            Inline::Channel { id, name }
        } else if id.starts_with('S') {
            Inline::UserGroup { id, name }
        } else {
            Inline::User { id }
        };
        return Some((mention, 1 + len));
    }
    let ends = |next: Option<char>| is_boundary(next) || next == Some('`');
    let whole = |range: &&str| body.strip_prefix(range).is_some_and(|rest| ends(rest.chars().find(|&c| c != ESCAPE)));
    let range = ["here", "channel", "everyone"].into_iter().filter(|_| !channel).find(whole)?;
    Some((Inline::Broadcast(range.to_owned()), 1 + range.len()))
}

/// How much of `text` its opening `label` takes, whose own `_` or `*` may
/// be escaped there.
fn label_length(text: &str, label: &str) -> Option<usize> {
    let mut chars = text.char_indices().filter(|&(_, c)| c != ESCAPE);
    let mut len = 0;
    for wanted in label.chars() {
        let (at, c) = chars.next().filter(|&(_, c)| c == wanted)?;
        len = at + c.len_utf8();
    }
    Some(len)
}

/// Whether a composer mention's id names a conversation (`#name`) rather
/// than a person or a user group (`@name`).
fn is_channel_id(id: &str) -> bool {
    id.starts_with('C') || id.starts_with('G')
}

/// Where the `delimiter` opening `rest` closes: before a boundary, after a
/// non-space, on the same line.
fn closing(rest: &str, delimiter: char) -> Option<usize> {
    let body = &rest[1..];
    if body.starts_with(char::is_whitespace) || body.starts_with(delimiter) {
        return None;
    }
    let mut prev = None;
    for (offset, c) in body.char_indices() {
        if c == '\n' {
            return None;
        }
        if c == delimiter
            && prev != Some(ESCAPE)
            && offset > 0
            && prev.is_some_and(|p: char| !p.is_whitespace())
            && at_edge(body[offset + 1..].chars().next(), delimiter)
        {
            return Some(offset + 1);
        }
        prev = Some(c);
    }
    None
}

fn link_length(rest: &str) -> Option<usize> {
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '<' || c == '>')
        .unwrap_or(rest.len());
    let trimmed = rest[..end].trim_end_matches(['.', ',', ')', '!', '?', ';', ':', '"', '\'']);
    (trimmed.len() > "https://".len()).then_some(trimmed.len())
}

fn reference(inner: &str, style: Style) -> Inline {
    let (target, label) = match inner.split_once('|') {
        Some((target, label)) => (target, Some(decode_entities(label))),
        None => (inner, None),
    };
    if let Some(id) = target.strip_prefix('@') {
        return Inline::User { id: id.to_owned() };
    }
    if let Some(id) = target.strip_prefix('#') {
        return Inline::Channel {
            id: id.to_owned(),
            name: label,
        };
    }
    if let Some(special) = target.strip_prefix('!') {
        if let Some(group) = special.strip_prefix("subteam^") {
            return Inline::UserGroup {
                id: group.to_owned(),
                name: label,
            };
        }
        if matches!(special, "here" | "channel" | "everyone") {
            return Inline::Broadcast(special.to_owned());
        }
        if let Some(date) = special.strip_prefix("date^") {
            // `date^<ts>^<format>[^<link>]`
            let mut parts = date.split('^');
            let text = parts
                .next()
                .and_then(|ts| ts.parse::<i64>().ok())
                .zip(parts.next())
                .and_then(|(ts, format)| format_date(ts, &decode_entities(format)))
                .or(label)
                .unwrap_or_default();
            return Inline::Text { text, style };
        }
        return Inline::Text {
            text: label.unwrap_or_else(|| format!("@{special}")),
            style,
        };
    }
    Inline::Link {
        url: decode_entities(target),
        text: label,
        style,
    }
}

// ---------------------------------------------------------------------------
// Composer → rich_text

/// The composer's formatting, as the toolbar names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Link,
    Ordered,
    Bullet,
    Quote,
    Code,
    CodeBlock,
}

/// A formatted stretch of the composer's text, in byte offsets: `outer`
/// with its marks, `inner` the text they format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub mark: Mark,
    pub outer: Range<usize>,
    pub inner: Range<usize>,
}

/// A line's block mark: `> ` quotes, `- ` / `1. ` list items (indented
/// by leading spaces or tabs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMark {
    pub mark: Mark,
    /// Where the line's text starts, after the mark.
    pub body: usize,
    /// Leading whitespace, a tab counting four.
    pub depth: usize,
    pub number: u32,
}

pub fn line_mark(line: &str) -> Option<LineMark> {
    if let Some(body) = line.strip_prefix("> ").or_else(|| line.strip_prefix('>')) {
        return Some(LineMark {
            mark: Mark::Quote,
            body: line.len() - body.len(),
            depth: 0,
            number: 0,
        });
    }
    let item = line.trim_start_matches([' ', '\t']);
    let depth = line[..line.len() - item.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let (mark, body, number) = match bullet_body(item) {
        Some(body) => (Mark::Bullet, body, 1),
        None => {
            let body = ordered_body(item)?;
            let digits = &item[..item.len() - body.len() - 2];
            (Mark::Ordered, body, digits.parse().unwrap_or(1))
        }
    };
    Some(LineMark {
        mark,
        body: line.len() - body.len(),
        depth,
        number,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PieceKind {
    Text,
    Code,
    Quote,
    List { ordered: bool, depth: usize, number: u32 },
}

/// A line of the composer's text, or a fenced code block, in byte offsets.
struct Piece {
    kind: PieceKind,
    outer: Range<usize>,
    inner: Range<usize>,
}

/// Splits typed text into lines and ``` fences, the way both the sent
/// blocks and the live styling read it.
fn composer_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut start = 0;
    loop {
        let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
        let line = &text[start..end];
        let lead = line.len() - line.trim_start().len();
        let mut next = end + 1;
        if line[lead..].starts_with("```") {
            let open = start + lead;
            let body = open + 3;
            let inner_start = if text[body..].starts_with('\n') { body + 1 } else { body };
            let Some(at) = text[body..].find("```") else {
                // Unclosed: code to the end, as it is being typed.
                pieces.push(Piece {
                    kind: PieceKind::Code,
                    outer: open..text.len(),
                    inner: inner_start..text.len(),
                });
                break;
            };
            let close = body + at;
            let inner_end = if close > inner_start && text[..close].ends_with('\n') {
                close - 1
            } else {
                close.max(inner_start)
            };
            pieces.push(Piece {
                kind: PieceKind::Code,
                outer: open..close + 3,
                inner: inner_start..inner_end,
            });
            // Text after the closing fence is a line of its own.
            let after_start = close + 3;
            let after_end = text[after_start..].find('\n').map_or(text.len(), |at| after_start + at);
            let after = &text[after_start..after_end];
            let trimmed = after.trim();
            if !trimmed.is_empty() {
                let from = after_start + (after.len() - after.trim_start().len());
                pieces.push(Piece {
                    kind: PieceKind::Text,
                    outer: after_start..after_end,
                    inner: from..from + trimmed.len(),
                });
            }
            next = after_end + 1;
        } else {
            let mark = line_mark(line);
            let kind = match mark {
                Some(LineMark { mark: Mark::Quote, .. }) => PieceKind::Quote,
                Some(LineMark { mark, depth, number, .. }) => PieceKind::List {
                    ordered: mark == Mark::Ordered,
                    depth,
                    number,
                },
                None => PieceKind::Text,
            };
            pieces.push(Piece {
                kind,
                outer: start..end,
                inner: start + mark.map_or(0, |mark| mark.body)..end,
            });
        }
        if next > text.len() {
            break;
        }
        start = next;
    }
    pieces
}

/// The inline marks `parse_styled` reads in composer text, with offsets.
/// Spans nest, the outer first; an address alone is a link with no marks.
fn inline_spans(text: &str, range: Range<usize>, out: &mut Vec<Span>) {
    let base = range.start;
    let line = &text[range];
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        let c = rest.chars().next().unwrap_or_default();
        let prev = line[..i].chars().next_back();
        let at = base + i;
        if c == ESCAPE {
            i += rest.chars().take(2).map(char::len_utf8).sum::<usize>();
            continue;
        }
        if c == '`' && let Some(len) = code_length(rest, false) {
            out.push(Span { mark: Mark::Code, outer: at..at + len, inner: at + 1..at + len - 1 });
            i += len;
            continue;
        }
        if c == '['
            && let Some((label_end, len)) = labelled_link(rest)
        {
            out.push(Span { mark: Mark::Link, outer: at..at + len, inner: at + 1..at + label_end });
            i += len;
            continue;
        }
        if let Some((c, end)) = styled_span(rest, prev) {
            let mark = match c {
                '*' => Mark::Bold,
                '_' => Mark::Italic,
                _ => Mark::Strike,
            };
            out.push(Span { mark, outer: at..at + end + 1, inner: at + 1..at + end });
            inline_spans(text, at + 1..at + end, out);
            i += end + 1;
            continue;
        }
        if is_boundary(prev)
            && (rest.starts_with("https://") || rest.starts_with("http://"))
            && let Some(len) = link_length(rest)
        {
            out.push(Span { mark: Mark::Link, outer: at..at + len, inner: at..at + len });
            i += len;
            continue;
        }
        i += c.len_utf8();
    }
}

/// The `blocks` field of `chat.postMessage` for what a person typed, as
/// the web client's editor builds it: markdown-style marks become styles,
/// `:name:` emoji, links and lists their own elements.
pub fn to_blocks(text: &str, mentions: &[(String, String)], is_custom: IsCustom<'_>) -> Value {
    let inlines = |body: &str| inline_json(&parse_inline_with(body, Mode::Composer, mentions, is_custom));
    let pieces = composer_pieces(text);
    let mut elements = Vec::new();
    let mut rest = pieces.as_slice();
    while let Some(first) = rest.first() {
        // Runs of quote lines, list items or plain lines make one element.
        let length = match first.kind {
            PieceKind::Code => 1,
            kind => rest
                .iter()
                .take_while(|piece| match (kind, piece.kind) {
                    (PieceKind::List { .. }, PieceKind::List { .. }) => true,
                    (kind, other) => kind == other,
                })
                .count(),
        };
        let (run, tail) = rest.split_at(length);
        rest = tail;
        let body = || {
            run.iter()
                .map(|piece| &text[piece.inner.clone()])
                .collect::<Vec<_>>()
                .join("\n")
        };
        match first.kind {
            PieceKind::Code => elements.push(json!({
                "type": "rich_text_preformatted",
                "elements": [{"type": "text", "text": &text[first.inner.clone()]}],
                "border": 0,
            })),
            PieceKind::Quote => elements.push(json!({
                "type": "rich_text_quote",
                "elements": inlines(&body()),
            })),
            PieceKind::Text => {
                let mut body = body();
                // The break before a list, a quote or code is no blank line:
                // one typed there takes another.
                if !rest.is_empty() && (body.is_empty() || body.ends_with('\n')) {
                    body.push('\n');
                }
                elements.push(json!({"type": "rich_text_section", "elements": inlines(&body)}));
            }
            PieceKind::List { .. } => lists_json(text, run, &inlines, &mut elements),
        }
    }
    json!([{ "type": "rich_text", "elements": elements }])
}

/// A run of list items as the web client sends it: one `rich_text_list`
/// per stretch of the same style and level, deeper indentation nesting a
/// level, and `offset` carrying the numbering on past a nested list.
fn lists_json(text: &str, run: &[Piece], inlines: &dyn Fn(&str) -> Vec<Value>, out: &mut Vec<Value>) {
    // The leading whitespace of each open level.
    let mut depths: Vec<usize> = Vec::new();
    // Per level: the style of its latest list and the items it has had.
    let mut counts: Vec<Option<(bool, u32)>> = Vec::new();
    let mut current: Option<(usize, bool)> = None;
    for piece in run {
        let PieceKind::List { ordered, depth, number } = piece.kind else { continue };
        while depths.len() > 1 && depths.last().is_some_and(|&open| depth < open) {
            depths.pop();
        }
        if depths.last().is_none_or(|&open| depth > open) {
            depths.push(depth);
        }
        let level = depths.len() - 1;
        counts.truncate(level + 1);
        counts.resize(level + 1, None);
        let item = json!({
            "type": "rich_text_section",
            "elements": inlines(&text[piece.inner.clone()]),
        });
        if current == Some((level, ordered))
            && let Some(Value::Array(items)) = out.last_mut().map(|list| &mut list["elements"])
        {
            items.push(item);
        } else {
            let offset = match counts[level] {
                Some((style, seen)) if style == ordered => seen,
                _ => number.saturating_sub(1),
            };
            counts[level] = Some((ordered, offset));
            let mut list = json!({
                "type": "rich_text_list",
                "elements": [item],
                "style": if ordered { "ordered" } else { "bullet" },
                "indent": level,
                "border": 0,
            });
            if offset > 0 {
                list["offset"] = offset.into();
            }
            out.push(list);
            current = Some((level, ordered));
        }
        if let Some((_, seen)) = &mut counts[level] {
            *seen += 1;
        }
    }
}

/// Blocks as a person types them, the inverse of [`to_blocks`]: styles
/// become marks again. `name` writes a mention (`@label`, `#channel`).
pub fn composer_text(blocks: &[Block], name: &dyn Fn(&Inline) -> String) -> String {
    let mut out = String::new();
    for (index, block) in text_blocks(blocks).enumerate() {
        if index > 0 {
            out.push('\n');
        }
        match block {
            Block::Paragraph(inlines) | Block::Header(inlines) | Block::Context(inlines) => {
                marked_text(inlines, name, &mut out)
            }
            Block::Quote(inlines) => {
                let mut body = String::new();
                marked_text(inlines, name, &mut body);
                for (number, line) in body.split('\n').enumerate() {
                    if number > 0 {
                        out.push('\n');
                    }
                    out.push_str("> ");
                    out.push_str(line);
                }
            }
            Block::Code(code) => {
                out.push_str("```\n");
                out.push_str(code);
                out.push_str("\n```");
            }
            Block::List { ordered, indent, start, items } => {
                for (number, item) in items.iter().enumerate() {
                    if number > 0 {
                        out.push('\n');
                    }
                    out.push_str(&"    ".repeat(usize::from(*indent)));
                    if *ordered {
                        out.push_str(&format!("{}. ", *start as usize + number));
                    } else {
                        out.push_str("- ");
                    }
                    marked_text(item, name, &mut out);
                }
            }
            Block::Divider
            | Block::Image { .. }
            | Block::Actions(_)
            | Block::Accessory { .. }
            | Block::Thumb { .. }
            | Block::Input(_)
            | Block::Fields(_) => {}
        }
    }
    out
}

/// Marked text being written. A mark that closed against what comes next,
/// or that opens against what came before, gets an [`EDGE`].
struct Marker<'a> {
    out: &'a mut String,
    /// The marks open, the outer first.
    open: Vec<char>,
    /// Where `out` ended when the last mark closed.
    closed: usize,
    /// Whitespace held back until the marks before it are closed.
    pending: String,
}

impl Marker<'_> {
    fn text(&mut self, text: &str) {
        if self.closed == self.out.len()
            && let Some(mark) = self.out.chars().next_back().filter(|&c| is_mark(c) && c != '`')
            && text.chars().next().is_some_and(|c| !at_edge(Some(c), mark))
        {
            self.out.push(EDGE);
        }
        self.out.push_str(text);
    }

    /// Closes the marks past the first `keep`, then lets the whitespace go.
    fn close(&mut self, keep: usize) {
        if keep < self.open.len() {
            self.out.extend(self.open.drain(keep..).rev());
            self.closed = self.out.len();
        }
        let pending = std::mem::take(&mut self.pending);
        self.text(&pending);
    }

    fn open(&mut self, mark: char) {
        if mark != '`' && !at_edge(self.out.chars().next_back(), mark) {
            self.out.push(EDGE);
        }
        self.out.push(mark);
        self.open.push(mark);
    }
}

/// Plain text with an [`ESCAPE`] before what would read as a mark: in the
/// marks `open`, next to others `used` in the same text.
fn escaped(text: &str, open: &[char], used: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = None;
    // Where the address being gone over ends: nothing in it is a mark.
    let mut address = 0;
    for (at, c) in text.char_indices() {
        let rest = &text[at + c.len_utf8()..];
        if is_boundary(prev) && (text[at..].starts_with("https://") || text[at..].starts_with("http://")) {
            address = at + link_length(&text[at..]).unwrap_or(0);
        }
        if at < address {
            out.push(c);
            prev = Some(c);
            continue;
        }
        let paired = used.contains(&c) || rest.contains(c);
        let live = match c {
            _ if open.contains(&c) => true,
            '*' | '_' | '~' => paired && at_edge(prev, c) && !rest.starts_with(char::is_whitespace),
            '`' => paired,
            '[' => labelled_link(&text[at..]).is_some(),
            _ => false,
        };
        if live {
            out.push(ESCAPE);
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// Inline elements with their styles as marks. Marks stay open across
/// elements that share them and hug the text (spaces go outside), so they
/// read back the same; a line break closes them all.
fn marked_text(inlines: &[Inline], name: &dyn Fn(&Inline) -> String, out: &mut String) {
    let marks = |style: Style| {
        [(style.bold, '*'), (style.italic, '_'), (style.strike, '~'), (style.code, '`')]
            .into_iter()
            .filter_map(|(on, mark)| on.then_some(mark))
    };
    let used: Vec<char> = inlines
        .iter()
        .flat_map(|inline| match inline {
            Inline::Text { style, .. } | Inline::Link { style, .. } => marks(*style),
            _ => marks(Style::default()),
        })
        .collect();
    let mut marker = Marker { out, open: Vec::new(), closed: usize::MAX, pending: String::new() };
    for inline in inlines {
        let (style, body) = match inline {
            Inline::Text { text, style } => (*style, text.clone()),
            Inline::Link { url, text, style } => (
                *style,
                match text {
                    // A label can't have brackets in it, nor an address a
                    // closing parenthesis.
                    Some(text) if text != url => {
                        format!("[{}]({})", text.replace('[', "(").replace(']', ")"), url.replace(')', "%29"))
                    }
                    _ => url.clone(),
                },
            ),
            // Mentions and emoji carry no marks of their own, and are only
            // text inside code.
            other => {
                let code = marker.open.iter().position(|&mark| mark == '`');
                marker.close(code.unwrap_or(marker.open.len()));
                match other {
                    Inline::Broadcast(range) => marker.text(&format!("@{range}")),
                    Inline::Emoji { unicode: Some(unicode), .. } => marker.text(unicode),
                    Inline::Emoji { name, unicode: None } => marker.text(&format!(":{name}:")),
                    reference => marker.text(&name(reference)),
                }
                continue;
            }
        };
        let wanted: Vec<char> = marks(style).collect();
        for (number, part) in body.split('\n').enumerate() {
            if number > 0 {
                marker.close(0);
                marker.out.push('\n');
            }
            let core = part.trim();
            if core.is_empty() {
                marker.pending.push_str(part);
                continue;
            }
            marker.pending.push_str(&part[..part.len() - part.trim_start().len()]);
            let open = &marker.open;
            let mut keep = open.iter().take_while(|mark| wanted.contains(mark)).count();
            // Nothing opens inside code: close it to open the others.
            if let Some(code) = open[..keep].iter().position(|&mark| mark == '`')
                && wanted.iter().any(|mark| !open[..keep].contains(mark))
            {
                keep = code;
            }
            marker.close(keep);
            for &mark in &wanted {
                if !marker.open.contains(&mark) {
                    marker.open(mark);
                }
            }
            match inline {
                Inline::Text { .. } if style.code => marker.text(&core.replace('`', &format!("{ESCAPE}`"))),
                Inline::Text { .. } => {
                    let core = escaped(core, &marker.open, &used);
                    marker.text(&core);
                }
                _ => marker.text(core),
            }
            marker.pending.push_str(&part[part.trim_end().len()..]);
        }
    }
    marker.close(0);
}

fn inline_json(inlines: &[Inline]) -> Vec<Value> {
    inlines
        .iter()
        .map(|inline| {
            let mut value = match inline {
                Inline::Text { text, style } => {
                    let mut value = json!({"type": "text", "text": text});
                    if let Some(style) = style.to_json() {
                        value["style"] = style;
                    }
                    value
                }
                Inline::Link { url, text, style } => {
                    let mut value = json!({"type": "link", "url": url});
                    if let Some(text) = text {
                        value["text"] = Value::String(text.clone());
                    }
                    if let Some(style) = style.to_json() {
                        value["style"] = style;
                    }
                    value
                }
                Inline::User { id } => json!({"type": "user", "user_id": id}),
                Inline::Channel { id, .. } => json!({"type": "channel", "channel_id": id}),
                Inline::UserGroup { id, .. } => json!({"type": "usergroup", "usergroup_id": id}),
                Inline::Broadcast(range) => json!({"type": "broadcast", "range": range}),
                Inline::Emoji { name, unicode } => {
                    let mut value = json!({"type": "emoji", "name": name});
                    if let Some(unicode) = unicode {
                        let hex: Vec<String> = unicode
                            .chars()
                            .filter(|c| *c != '\u{fe0f}')
                            .map(|c| format!("{:x}", c as u32))
                            .collect();
                        value["unicode"] = Value::String(hex.join("-"));
                    }
                    value
                }
            };
            if value.is_null() {
                value = json!({"type": "text", "text": ""});
            }
            value
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blockkit::{ButtonStyle, Kind};

    /// 2014-02-18 12:00 UTC: the same calendar day in nearly every zone,
    /// and a past year, so dates carry it.
    const NOON: i64 = 1_392_724_800;

    #[test]
    fn date_tokens_format_like_slack() {
        assert_eq!(format_date(NOON, "{date_num}").as_deref(), Some("2014-02-18"));
        assert_eq!(format_date(NOON, "{date}").as_deref(), Some("February 18th, 2014"));
        assert_eq!(format_date(NOON, "{date_short}").as_deref(), Some("Feb 18, 2014"));
        assert_eq!(format_date(NOON, "{date_long}").as_deref(), Some("Tuesday, February 18th, 2014"));
        assert_eq!(format_date(NOON, "Due {date_pretty}").as_deref(), Some("Due February 18th, 2014"));
    }

    #[test]
    fn date_references_use_the_token_or_the_fallback() {
        let Block::Paragraph(inlines) = &from_mrkdwn(&format!("<!date^{NOON}^{{date_num}}|fallback>"))[0] else {
            panic!("paragraph")
        };
        assert_eq!(inlines, &vec![text_inline("2014-02-18")]);
        let Block::Paragraph(inlines) = &from_mrkdwn("<!date^nonsense^{date}|fallback>")[0] else {
            panic!("paragraph")
        };
        assert_eq!(inlines, &vec![text_inline("fallback")]);
    }

    #[test]
    fn section_fields_and_button_styles() {
        let blocks = from_blocks(&[
            json!({"type": "section", "fields": [{"type": "mrkdwn", "text": "*A*"}, {"type": "plain_text", "text": "B"}]}),
            json!({"type": "actions", "elements": [
                {"type": "button", "text": {"type": "plain_text", "text": "Go"}, "style": "primary"},
                {"type": "button", "text": {"type": "plain_text", "text": "Stop"}, "style": "danger"},
                {"type": "button", "text": {"type": "plain_text", "text": "Later"}}
            ]}),
        ]);
        let Block::Fields(fields) = &blocks[0] else { panic!("fields") };
        assert_eq!(fields.len(), 2);
        let Block::Actions(buttons) = &blocks[1] else { panic!("buttons") };
        let styles: Vec<ButtonStyle> = buttons
            .iter()
            .map(|button| match button.kind {
                Kind::Button { style, .. } => style,
                _ => panic!("a button"),
            })
            .collect();
        assert_eq!(styles, [ButtonStyle::Primary, ButtonStyle::Danger, ButtonStyle::Default]);
    }

    #[test]
    fn a_section_keeps_its_text_beside_its_accessory() {
        let blocks = from_blocks(&[json!({
            "type": "section", "block_id": "s", "text": {"type": "mrkdwn", "text": "Hi <@U1>"},
            "accessory": {"type": "button", "action_id": "go", "text": {"type": "plain_text", "text": "Go"}},
        })]);
        let Block::Accessory { element, .. } = &blocks[0] else { panic!("an accessory") };
        assert_eq!((element.block_id.as_str(), element.action_id.as_str()), ("s", "go"));
        assert_eq!(composer_text(&blocks, &|_| "@ann".to_owned()), "Hi @ann");
    }

    #[test]
    fn mrkdwn_references_and_styles() {
        let blocks = from_mrkdwn("Hi <@U1>, see <https://a.b|this> *now* &amp; :wave:");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("paragraph")
        };
        assert_eq!(inlines[0], text_inline("Hi "));
        assert_eq!(inlines[1], Inline::User { id: "U1".into() });
        assert!(matches!(&inlines[3], Inline::Link { url, text: Some(t), .. } if url == "https://a.b" && t == "this"));
        assert!(matches!(&inlines[5], Inline::Text { text, style } if text == "now" && style.bold));
        assert!(matches!(&inlines[6], Inline::Text { text, .. } if text == " & "));
        assert!(matches!(&inlines[7], Inline::Emoji { unicode: Some(e), .. } if e == "👋"));
    }

    #[test]
    fn snake_case_words_are_not_italic() {
        let blocks = from_mrkdwn("snake_case_name stays");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("paragraph")
        };
        assert_eq!(inlines, &vec![text_inline("snake_case_name stays")]);
    }

    #[test]
    fn composer_builds_rich_text() {
        let blocks = to_blocks("hola *mundo* :wave: https://x.y/z.\n- uno\n- dos", &[], &no_custom);
        let elements = &blocks[0]["elements"];
        let section = &elements[0]["elements"];
        assert_eq!(section[0]["text"], "hola ");
        assert_eq!(section[1]["style"]["bold"], true);
        assert_eq!(section[3]["type"], "emoji");
        assert_eq!(section[3]["unicode"], "1f44b");
        assert_eq!(section[5]["url"], "https://x.y/z");
        assert_eq!(elements[1]["type"], "rich_text_list");
        assert_eq!(elements[1]["elements"][1]["elements"][0]["text"], "dos");
    }

    #[test]
    fn emoji_typed_as_themselves_go_out_as_emoji_and_read_back() {
        let text = "hola 👋🏽 y 👨‍👩‍👧 ok";
        let blocks = to_blocks(text, &[], &no_custom);
        let section = &blocks[0]["elements"][0]["elements"];
        assert_eq!(section[0]["text"], "hola ");
        assert_eq!(section[1]["type"], "emoji");
        assert_eq!(section[1]["name"], "wave::skin-tone-4");
        assert_eq!(section[1]["unicode"], "1f44b-1f3fd");
        assert_eq!(section[2]["text"], " y ");
        // A family is one emoji, not three people.
        assert_eq!(section[3]["type"], "emoji");
        assert_eq!(section[4]["text"], " ok");
        // Accented letters are no emoji.
        let plain = to_blocks("canción ñ", &[], &no_custom);
        assert_eq!(plain[0]["elements"][0]["elements"][0]["text"], "canción ñ");
        let read = from_blocks(blocks.as_array().unwrap());
        assert_eq!(composer_text(&read, &|_| String::new()), text);
    }

    #[test]
    fn composer_turns_picked_names_into_mentions() {
        // A person and a channel can share a name; the sigil decides.
        let mentions = [
            ("general".to_owned(), "U1".to_owned()),
            ("general".to_owned(), "C1".to_owned()),
        ];
        let blocks = to_blocks("@general see #general and #other", &mentions, &no_custom);
        let section = &blocks[0]["elements"][0]["elements"];
        assert_eq!(section[0], json!({"type": "user", "user_id": "U1"}));
        assert_eq!(section[1]["text"], " see ");
        assert_eq!(section[2], json!({"type": "channel", "channel_id": "C1"}));
        assert_eq!(section[3]["text"], " and #other");
    }

    fn sent(text: &str) -> Value {
        to_blocks(text, &[], &no_custom)[0]["elements"].clone()
    }

    fn section(text: &str) -> Value {
        json!({"type": "rich_text_section", "elements": [{"type": "text", "text": text}]})
    }

    #[test]
    fn bulleted_list() {
        assert_eq!(
            sent("- one\n- two"),
            json!([{
                "type": "rich_text_list",
                "elements": [section("one"), section("two")],
                "style": "bullet",
                "indent": 0,
                "border": 0,
            }])
        );
    }

    #[test]
    fn ordered_list_keeps_its_numbers() {
        assert_eq!(
            sent("3. three\n4. four"),
            json!([{
                "type": "rich_text_list",
                "elements": [section("three"), section("four")],
                "style": "ordered",
                "indent": 0,
                "offset": 2,
                "border": 0,
            }])
        );
    }

    #[test]
    fn nested_lists_indent_and_continue_numbering() {
        assert_eq!(
            sent("1. one\n    - sub\n\t- tab\n        1. deep\n2. two"),
            json!([
                {"type": "rich_text_list", "elements": [section("one")], "style": "ordered", "indent": 0, "border": 0},
                {"type": "rich_text_list", "elements": [section("sub"), section("tab")], "style": "bullet", "indent": 1, "border": 0},
                {"type": "rich_text_list", "elements": [section("deep")], "style": "ordered", "indent": 2, "border": 0},
                {"type": "rich_text_list", "elements": [section("two")], "style": "ordered", "indent": 0, "offset": 1, "border": 0},
            ])
        );
    }

    #[test]
    fn quote_spans_lines() {
        assert_eq!(
            sent("> first\n> second\nafter"),
            json!([
                {"type": "rich_text_quote", "elements": [{"type": "text", "text": "first\nsecond"}]},
                section("after"),
            ])
        );
    }

    #[test]
    fn code_block_is_preformatted() {
        assert_eq!(
            sent("before\n```\nlet a = 1;\n\n*not bold*\n```\nafter"),
            json!([
                section("before"),
                {"type": "rich_text_preformatted", "elements": [{"type": "text", "text": "let a = 1;\n\n*not bold*"}], "border": 0},
                section("after"),
            ])
        );
    }

    #[test]
    fn labelled_link() {
        assert_eq!(
            sent("see [the docs](https://slack.com/help) *[bold](https://a.b)*"),
            json!([{"type": "rich_text_section", "elements": [
                {"type": "text", "text": "see "},
                {"type": "link", "url": "https://slack.com/help", "text": "the docs"},
                {"type": "text", "text": " "},
                {"type": "link", "url": "https://a.b", "text": "bold", "style": {"bold": true}},
            ]}])
        );
        // Not a link without a web address.
        assert_eq!(sent("[a](b)"), json!([section("[a](b)")]));
    }

    #[test]
    fn combined_and_adjacent_styles() {
        assert_eq!(
            sent("*bold _both_*_it_"),
            json!([{"type": "rich_text_section", "elements": [
                {"type": "text", "text": "bold ", "style": {"bold": true}},
                {"type": "text", "text": "both", "style": {"bold": true, "italic": true}},
                {"type": "text", "text": "it", "style": {"italic": true}},
            ]}])
        );
    }

    #[test]
    fn styles_round_trip_through_editing() {
        let text = "*bold _both_* and ~strike~ `code` [docs](https://a.b/c) 👋\n\
                    > quote _one_\n> two\n\
                    1. one\n    - sub *b*\n2. two\n\
                    ```\nfn main() {}\n```\n\
                    after";
        let blocks = to_blocks(text, &[], &no_custom);
        let parsed = from_blocks(blocks.as_array().expect("blocks"));
        assert_eq!(composer_text(&parsed, &|_| String::new()), text);
    }

    #[test]
    fn code_closes_before_an_emoji() {
        let parsed = from_blocks(to_blocks("`code` 🎉 *`x` 🎉 y*", &[], &|_| false).as_array().unwrap());
        assert_eq!(composer_text(&parsed, &|_| String::new()), "`code` 🎉 *`x` 🎉 y*");
    }

    #[test]
    fn marks_close_around_spaces_and_lines() {
        let blocks = vec![Block::Paragraph(vec![
            Inline::Text { text: "a ".into(), style: Style { bold: true, ..Style::default() } },
            Inline::Text { text: "b\nc".into(), style: Style { italic: true, ..Style::default() } },
        ])];
        assert_eq!(composer_text(&blocks, &|_| String::new()), "*a* _b_\n_c_");
    }

    #[test]
    fn marks_survive_words_and_literal_ones() {
        let styled = |text: &str, style: Style| Inline::Text { text: text.into(), style };
        let plain = |text: &str| styled(text, Style::default());
        let bold = Style { bold: true, ..Style::default() };
        let code = Style { code: true, ..Style::default() };
        for inlines in [
            vec![plain("ho"), styled("la", bold), plain("mundo")],
            vec![plain("say *hi* and `x` to snake_case, 5*3*2")],
            vec![plain("*a "), styled("b*c", bold)],
            vec![styled("a`b", code)],
        ] {
            let marked = composer_text(&[Block::Paragraph(inlines.clone())], &|_| String::new());
            assert_eq!(from_blocks(to_blocks(&marked, &[], &no_custom).as_array().unwrap()), [Block::Paragraph(inlines)]);
        }
        let marked = composer_text(&[Block::Paragraph(vec![plain("ho"), styled("la", bold)])], &|_| String::new());
        assert_eq!(readable(&marked), "ho*la*");
    }

    #[test]
    fn fenced_code_is_one_block() {
        let blocks = from_mrkdwn("before\n```\nlet a = 1;\nlet b = 2;\n```\nafter");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1], Block::Code("let a = 1;\nlet b = 2;".into()));
    }
}
