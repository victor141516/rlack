//! Message text as HTML, the way the clipboard carries formatting between
//! programs: written for what is copied here, and read back from here,
//! Slack's own page, documents and web pages.

use super::{Block, Inline, Style, emoji_by_name, text_blocks};

/// Writes a mention: `@label`, `#channel`.
type Name<'a> = &'a dyn Fn(&Inline) -> String;

// ---------------------------------------------------------------------------
// Writing

/// `blocks` without any marks, for programs that only take text.
pub fn plain(blocks: &[Block], name: Name) -> String {
    let words = |inlines: &[Inline]| -> String { inlines.iter().map(|inline| words_of(inline, name)).collect() };
    let mut lines: Vec<String> = Vec::new();
    for block in text_blocks(blocks) {
        match block {
            Block::Paragraph(inlines) | Block::Header(inlines) | Block::Context(inlines) => lines.push(words(inlines)),
            Block::Quote(inlines) => lines.extend(words(inlines).split('\n').map(|line| format!("> {line}"))),
            Block::Code(code) => lines.push(code.clone()),
            Block::List { ordered, indent, start, items } => {
                for (number, item) in items.iter().enumerate() {
                    let marker = if *ordered { format!("{}.", *start as usize + number) } else { "•".to_owned() };
                    lines.push(format!("{}{marker} {}", "    ".repeat(usize::from(*indent)), words(item)));
                }
            }
            _ => {}
        }
    }
    lines.join("\n")
}

fn words_of(inline: &Inline, name: Name) -> String {
    match inline {
        Inline::Text { text, .. } => text.clone(),
        Inline::Link { url, text, .. } => text.as_ref().unwrap_or(url).clone(),
        Inline::Broadcast(range) => format!("@{range}"),
        Inline::Emoji { unicode: Some(unicode), .. } => unicode.clone(),
        Inline::Emoji { name, unicode: None } => format!(":{name}:"),
        mention => name(mention),
    }
}

/// `blocks` as HTML. Mentions carry the ids Slack's page gives them.
pub fn write(blocks: &[Block], name: Name) -> String {
    let mut out = String::new();
    // The lists open, outermost first: whether each is numbered. Their last
    // item stays open for a deeper list to go in it.
    let mut lists: Vec<bool> = Vec::new();
    for block in text_blocks(blocks) {
        if !matches!(block, Block::List { .. }) {
            close_lists(&mut out, &mut lists, 0);
        }
        match block {
            Block::Paragraph(inlines) | Block::Header(inlines) | Block::Context(inlines) => {
                out.push_str("<div>");
                write_inlines(&mut out, inlines, name);
                out.push_str("</div>");
            }
            Block::Quote(inlines) => {
                out.push_str("<blockquote>");
                write_inlines(&mut out, inlines, name);
                out.push_str("</blockquote>");
            }
            Block::Code(code) => {
                out.push_str("<pre>");
                escape(&mut out, code);
                out.push_str("</pre>");
            }
            Block::List { ordered, indent, start, items } => {
                let level = usize::from(*indent) + 1;
                close_lists(&mut out, &mut lists, level);
                if lists.len() == level && lists.last() != Some(ordered) {
                    close_lists(&mut out, &mut lists, level - 1);
                }
                let mut opened = false;
                while lists.len() < level {
                    lists.push(*ordered);
                    opened = true;
                    match (*ordered, *start) {
                        (false, _) => out.push_str("<ul>"),
                        (true, 1) => out.push_str("<ol>"),
                        (true, start) => out.push_str(&format!("<ol start=\"{start}\">")),
                    }
                }
                for item in items {
                    if !std::mem::take(&mut opened) {
                        out.push_str("</li>");
                    }
                    out.push_str("<li>");
                    write_inlines(&mut out, item, name);
                }
            }
            _ => {}
        }
    }
    close_lists(&mut out, &mut lists, 0);
    out
}

fn close_lists(out: &mut String, lists: &mut Vec<bool>, keep: usize) {
    for ordered in lists.drain(keep.min(lists.len())..).rev() {
        out.push_str(if ordered { "</li></ol>" } else { "</li></ul>" });
    }
}

fn write_inlines(out: &mut String, inlines: &[Inline], name: Name) {
    // What the line ends with so far: HTML joins the spaces that follow one
    // another or start a line.
    let mut last = '\n';
    for inline in inlines {
        let style = match inline {
            Inline::Text { style, .. } | Inline::Link { style, .. } => *style,
            _ => Style::default(),
        };
        let tags = [(style.bold, "b"), (style.italic, "i"), (style.strike, "s"), (style.code, "code")];
        let tags = tags.into_iter().filter_map(|(on, tag)| on.then_some(tag));
        for tag in tags.clone() {
            out.push_str(&format!("<{tag}>"));
        }
        let close = match inline {
            Inline::Link { url, .. } => {
                out.push_str("<a href=\"");
                escape(out, url);
                out.push_str("\">");
                "</a>"
            }
            Inline::User { id } => mention(out, "member", id),
            Inline::Channel { id, .. } => mention(out, "channel", id),
            Inline::UserGroup { id, .. } => mention(out, "usergroup", id),
            _ => "",
        };
        for c in words_of(inline, name).chars() {
            match c {
                '\n' => out.push_str("<br>"),
                ' ' if matches!(last, ' ' | '\n') => out.push_str("&nbsp;"),
                _ => escape(out, c.encode_utf8(&mut [0; 4])),
            }
            last = c;
        }
        out.push_str(close);
        for tag in tags.rev() {
            out.push_str(&format!("</{tag}>"));
        }
    }
    // A break that ends a block shows nothing unless another follows.
    if last == '\n' {
        out.push_str("<br>");
    }
}

fn mention(out: &mut String, kind: &str, id: &str) -> &'static str {
    out.push_str(&format!("<span data-{kind}-id=\"{id}\">"));
    "</span>"
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

// ---------------------------------------------------------------------------
// Reading

/// Whether `blocks` say anything their text alone doesn't.
pub fn formatted(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(inlines) => inlines.iter().any(|inline| match inline {
            Inline::Text { style, .. } | Inline::Link { style, text: None, .. } => *style != Style::default(),
            _ => true,
        }),
        _ => true,
    })
}

/// The text of an HTML clipboard. `known` tells the ids of people, channels
/// and user groups that can be mentioned here; others stay as text.
pub fn read(html: &str, known: &dyn Fn(&str) -> bool) -> Vec<Block> {
    let mut reader = Reader::new(known);
    let mut tokens = Tokens { rest: html };
    while let Some(token) = tokens.next() {
        match token {
            Token::Text(text) => reader.text(&decode(text)),
            Token::Open { tag, attributes } => reader.open(tag, &attributes),
            Token::Close(tag) => {
                if let Some(at) = reader.open.iter().rposition(|frame| frame.tag == tag) {
                    reader.close_to(at);
                }
            }
        }
    }
    reader.close_to(0);
    reader.flush();
    reader.out
}

enum Token<'a> {
    Text(&'a str),
    Open { tag: String, attributes: Vec<(String, String)> },
    Close(String),
}

struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            if self.rest.starts_with("<!--") {
                self.skip_past("-->");
            } else if self.rest.starts_with("<!") || self.rest.starts_with("<?") {
                self.skip_past(">");
            } else if let Some(rest) = self.rest.strip_prefix("</") {
                let end = rest.find('>').unwrap_or(rest.len());
                let tag = rest[..end].trim().to_ascii_lowercase();
                self.skip_past(">");
                return Some(Token::Close(tag));
            } else if self.rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) && self.rest.starts_with('<') {
                return Some(self.tag());
            } else {
                let first = self.rest.chars().next().map_or(0, char::len_utf8);
                let end = self.rest[first..].find('<').map_or(self.rest.len(), |at| first + at);
                let (text, rest) = self.rest.split_at(end);
                self.rest = rest;
                return Some(Token::Text(text));
            }
        }
    }

    fn skip_past(&mut self, end: &str) {
        self.rest = self.rest.find(end).map_or("", |at| &self.rest[at + end.len()..]);
    }

    fn tag(&mut self) -> Token<'a> {
        let mut rest = &self.rest[1..];
        let cut = |text: &str, stops: &[char]| {
            text.find(|c: char| c.is_whitespace() || stops.contains(&c)).unwrap_or(text.len())
        };
        let (tag, after) = rest.split_at(cut(rest, &['/', '>']));
        let tag = tag.to_ascii_lowercase();
        rest = after;
        let mut attributes = Vec::new();
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() {
                break;
            }
            if let Some(after) = rest.strip_prefix('>') {
                rest = after;
                break;
            }
            // A stray `=` is a name's first letter, as browsers take it.
            let first = rest.chars().next().map_or(0, char::len_utf8);
            let (name, after) = rest.split_at(first + cut(&rest[first..], &['/', '>', '=']));
            rest = after.trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                rest = after.trim_start();
                if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    let (inside, after) = rest[1..].split_once(quote).unwrap_or((&rest[1..], ""));
                    (value, rest) = (inside, after);
                } else {
                    (value, rest) = rest.split_at(cut(rest, &['>']));
                }
            }
            attributes.push((name.to_ascii_lowercase(), decode(value)));
        }
        self.rest = rest;
        Token::Open { tag, attributes }
    }
}

/// Text with its `&…;` turned into what they stand for.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let found = rest.find(';').filter(|&end| end <= 10).and_then(|end| Some((entity(&rest[..end])?, end)));
        match found {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return char::from_u32(code.ok()?);
    }
    // Browsers write the rest as the characters themselves.
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Quote,
    List,
    /// A list's item; its text may be out already, a deeper list after it.
    Item { written: bool },
}

struct Frame {
    tag: String,
    style: Style,
    url: Option<String>,
    holds: Option<Holds>,
    /// Its text isn't shown, or stands for something already read.
    skip: bool,
    /// Spaces and line breaks count (`white-space: pre`).
    pre: bool,
    /// Code copied from an editor: its colours and weights mean nothing.
    mono: bool,
    /// Blank space above and below it.
    margin: bool,
}

struct OpenList {
    ordered: bool,
    indent: u8,
    next: u32,
}

struct Reader<'a> {
    known: &'a dyn Fn(&str) -> bool,
    out: Vec<Block>,
    open: Vec<Frame>,
    lists: Vec<OpenList>,
    /// The lines done of the block being read, and the one being read.
    lines: Vec<Vec<Inline>>,
    line: Vec<Inline>,
    /// A space was read, to write if something follows it on its line.
    space: bool,
    /// Blank space goes before the next line.
    gap: bool,
    /// Inside `<pre>`: its text so far.
    code: Option<String>,
}

fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Elements that start a line of their own.
fn is_block(tag: &str) -> bool {
    is_heading(tag)
        || matches!(
            tag,
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "nav" | "address" | "figure"
                | "figcaption" | "details" | "summary" | "table" | "caption" | "tr" | "dl" | "dt" | "dd" | "form"
                | "fieldset" | "html" | "body"
        )
}

impl<'a> Reader<'a> {
    fn new(known: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            known,
            out: Vec::new(),
            open: Vec::new(),
            lists: Vec::new(),
            lines: Vec::new(),
            line: Vec::new(),
            space: false,
            gap: false,
            code: None,
        }
    }

    fn open(&mut self, tag: String, attributes: &[(String, String)]) {
        let attribute = |name: &str| attributes.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
        let outer = self.open.last();
        let skipped = outer.is_some_and(|frame| frame.skip);
        match tag.as_str() {
            "br" if !skipped => match &mut self.code {
                Some(code) => code.push('\n'),
                None => self.end_line(true),
            },
            "img" if !skipped => {
                let name = attribute("data-stringify-emoji").map(|name| name.trim_matches(':').to_owned());
                if let Some(name) = name.filter(|name| !name.is_empty()) {
                    let unicode = emoji_by_name(&name, None);
                    self.push(Inline::Emoji { name, unicode });
                }
            }
            _ => {}
        }
        // These have no end tag.
        if matches!(tag.as_str(), "br" | "img" | "hr" | "wbr" | "input" | "meta" | "link" | "col" | "source" | "base") {
            return;
        }
        if tag == "li" {
            // An item ends the one before it, if nothing else did.
            let list = self.open.iter().rposition(|frame| frame.holds == Some(Holds::List)).map_or(0, |at| at + 1);
            if let Some(at) = self.open[list..].iter().position(|frame| matches!(frame.holds, Some(Holds::Item { .. }))) {
                self.close_to(list + at);
            }
        }

        let outer = self.open.last();
        let mut frame = Frame {
            style: outer.map_or_else(Style::default, |frame| frame.style),
            url: outer.and_then(|frame| frame.url.clone()),
            holds: None,
            skip: skipped
                || attribute("data-stringify-ignore").is_some()
                || matches!(tag.as_str(), "head" | "title" | "style" | "script" | "template" | "button" | "svg" | "select"),
            pre: outer.is_some_and(|frame| frame.pre),
            mono: outer.is_some_and(|frame| frame.mono),
            margin: tag == "p" || is_heading(&tag),
            tag,
        };
        match frame.tag.as_str() {
            "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => frame.style.bold = true,
            "i" | "em" => frame.style.italic = true,
            "s" | "del" | "strike" => frame.style.strike = true,
            "code" | "kbd" | "samp" | "tt" => frame.style.code = true,
            "a" => {
                let href = attribute("href").map(str::trim).unwrap_or_default();
                let leads = ["https://", "http://", "mailto:"].iter().any(|scheme| href.starts_with(scheme));
                frame.url = leads.then(|| href.to_owned());
            }
            _ => {}
        }
        frame.look(attribute("style").unwrap_or_default());

        if frame.skip {
            self.open.push(frame);
            return;
        }
        let mentioned = ["data-member-id", "data-channel-id", "data-usergroup-id"]
            .into_iter()
            .find_map(|key| Some((key, attribute(key).filter(|id| (self.known)(id))?.to_owned())));
        if let Some((key, id)) = mentioned {
            self.push(match key {
                "data-member-id" => Inline::User { id },
                "data-channel-id" => Inline::Channel { id, name: None },
                _ => Inline::UserGroup { id, name: None },
            });
            frame.skip = true;
        }
        match frame.tag.as_str() {
            "ul" | "ol" => {
                self.flush();
                let ordered = frame.tag == "ol";
                // Slack says how deep a list is; elsewhere they nest.
                let said = attribute("data-indent").and_then(|indent| indent.parse().ok());
                let indent: u8 = said.unwrap_or(self.lists.len() as u8).min(8);
                let start = attribute("start").and_then(|start| start.parse().ok());
                let next = start.unwrap_or_else(|| said.and_then(|_| self.carried_on(indent)).unwrap_or(1));
                self.lists.push(OpenList { ordered, indent, next });
                frame.holds = Some(Holds::List);
            }
            "li" => {
                self.flush();
                frame.holds = Some(Holds::Item { written: false });
            }
            "blockquote" => {
                self.flush();
                frame.holds = Some(Holds::Quote);
            }
            "pre" => {
                self.flush();
                self.code = Some(String::new());
            }
            "td" | "th" => self.space = true,
            tag if is_block(tag) => self.boundary(frame.margin),
            _ => {}
        }
        self.open.push(frame);
    }

    /// Closes the open elements from `at` in.
    fn close_to(&mut self, at: usize) {
        while self.open.len() > at {
            let Some(frame) = self.open.last() else { return };
            let margin = frame.margin;
            match frame.tag.as_str() {
                _ if frame.skip => {}
                "ul" | "ol" => {
                    self.flush();
                    self.lists.pop();
                }
                "li" | "blockquote" => self.flush(),
                "pre" => {
                    if let Some(code) = self.code.take() {
                        let code = code.strip_prefix('\n').unwrap_or(&code).trim_end();
                        if !code.is_empty() {
                            self.out.push(Block::Code(code.to_owned()));
                        }
                    }
                }
                tag if is_block(tag) => self.boundary(margin),
                _ => {}
            }
            self.open.pop();
        }
    }

    /// The number a list Slack broke off for a deeper one goes on with.
    fn carried_on(&self, indent: u8) -> Option<u32> {
        for block in self.out.iter().rev() {
            let Block::List { ordered, indent: at, start, items } = block else { return None };
            if *at == indent && *ordered {
                return Some(start + items.len() as u32);
            }
            if *at <= indent {
                return None;
            }
        }
        None
    }

    /// An element that has its own lines starts or ends.
    fn boundary(&mut self, margin: bool) {
        if let Some(code) = &mut self.code {
            if !code.is_empty() && !code.ends_with('\n') {
                code.push('\n');
            }
            return;
        }
        self.end_line(false);
        self.gap |= margin;
    }

    fn end_line(&mut self, empty_too: bool) {
        self.space = false;
        if empty_too && self.line.is_empty() {
            self.gap = false;
        }
        if empty_too || !self.line.is_empty() {
            self.lines.push(std::mem::take(&mut self.line));
        }
    }

    fn text(&mut self, text: &str) {
        let Some(frame) = self.open.last() else {
            return self.words(text, Style::default(), None, false);
        };
        if frame.skip {
            return;
        }
        if let Some(code) = &mut self.code {
            code.push_str(&text.replace('\u{a0}', " "));
            return;
        }
        let (style, url, pre) = (frame.style, frame.url.clone(), frame.pre);
        self.words(text, style, url.as_deref(), pre);
    }

    /// Text as a page shows it: a stretch of blanks is one space, unless
    /// `pre` keeps them.
    fn words(&mut self, text: &str, style: Style, url: Option<&str>, pre: bool) {
        let mut run = String::new();
        for c in text.chars() {
            match c {
                '\r' => {}
                '\n' if pre => {
                    self.styled(std::mem::take(&mut run), style, url);
                    self.end_line(true);
                }
                ' ' | '\n' | '\t' | '\x0c' if !pre => {
                    self.styled(std::mem::take(&mut run), style, url);
                    self.space = !self.line.is_empty();
                }
                c => {
                    if std::mem::take(&mut self.space) {
                        run.push(' ');
                    }
                    run.push(if c == '\u{a0}' { ' ' } else { c });
                }
            }
        }
        self.styled(run, style, url);
    }

    fn styled(&mut self, text: String, style: Style, url: Option<&str>) {
        if text.is_empty() {
            return;
        }
        match (self.line.last_mut(), url) {
            (Some(Inline::Text { text: last, style: same }), None) if *same == style => last.push_str(&text),
            (Some(Inline::Link { text: Some(last), url: to, style: same }), Some(url)) if *same == style && to == url => {
                last.push_str(&text);
            }
            (_, None) => self.push(Inline::Text { text, style }),
            (_, Some(url)) => {
                // The space before a link isn't part of it.
                let word = text.trim_start();
                if word.len() < text.len() {
                    self.push(Inline::Text { text: " ".to_owned(), style });
                }
                if !word.is_empty() {
                    self.push(Inline::Link { url: url.to_owned(), text: Some(word.to_owned()), style });
                }
            }
        }
    }

    fn push(&mut self, inline: Inline) {
        if std::mem::take(&mut self.gap) && self.line.is_empty() && self.lines.last().is_some_and(|line| !line.is_empty()) {
            self.lines.push(Vec::new());
        }
        if std::mem::take(&mut self.space) && !self.line.is_empty() {
            self.line.push(Inline::Text { text: " ".to_owned(), style: Style::default() });
        }
        self.line.push(inline);
    }

    /// Ends the block being read.
    fn flush(&mut self) {
        self.end_line(false);
        self.gap = false;
        let mut inlines: Vec<Inline> = Vec::new();
        let lines = std::mem::take(&mut self.lines);
        let holder = self.open.iter_mut().rev().find_map(|frame| frame.holds.as_mut());
        if lines.is_empty() || (holder.is_some() && lines.iter().all(Vec::is_empty)) {
            return;
        }
        for (index, line) in lines.into_iter().enumerate() {
            if index > 0 {
                inlines.push(Inline::Text { text: "\n".to_owned(), style: Style::default() });
            }
            inlines.extend(line);
        }
        for inline in &mut inlines {
            if let Inline::Link { url, text, .. } = inline
                && text.as_ref().is_some_and(|text| text.trim_end_matches('/') == url.trim_end_matches('/'))
            {
                *text = None;
            }
        }
        match holder {
            Some(Holds::Quote) => self.out.push(Block::Quote(inlines)),
            Some(Holds::Item { written }) if !*written && !self.lists.is_empty() => {
                *written = true;
                self.item(inlines);
            }
            _ => self.out.push(Block::Paragraph(inlines)),
        }
    }

    fn item(&mut self, inlines: Vec<Inline>) {
        let Some(list) = self.lists.last_mut() else { return };
        let number = list.next;
        list.next += 1;
        push_item(&mut self.out, list.ordered, list.indent, number, inlines);
    }
}

/// Adds a list's item to `out`: to the list that ends it, if it goes on
/// with it.
pub fn push_item(out: &mut Vec<Block>, ordered: bool, indent: u8, number: u32, inlines: Vec<Inline>) {
    if let Some(Block::List { ordered: same, indent: at, start, items }) = out.last_mut()
        && *same == ordered
        && *at == indent
        && (!ordered || *start + items.len() as u32 == number)
    {
        items.push(inlines);
        return;
    }
    let start = if ordered { number } else { 1 };
    out.push(Block::List { ordered, indent, start, items: vec![inlines] });
}

impl Frame {
    /// What a `style` attribute changes.
    fn look(&mut self, css: &str) {
        for (name, value) in css.split(';').filter_map(|rule| rule.split_once(':')) {
            let value = value.trim().to_ascii_lowercase();
            match name.trim().to_ascii_lowercase().as_str() {
                "font-family" => self.mono |= value.contains("mono") || value.contains("consolas") || value.contains("courier"),
                "white-space" => self.pre = value.starts_with("pre") && value != "pre-line",
                "display" => self.skip |= value == "none",
                "margin-bottom" => self.margin &= !value.starts_with('0'),
                "font-weight" if !self.mono => {
                    let heavy = value.parse::<u32>().map_or(value.starts_with("bold"), |weight| weight >= 600);
                    self.style.bold = heavy || (is_heading(&self.tag) && self.style.bold);
                }
                "font-style" if !self.mono => self.style.italic = value == "italic",
                "text-decoration" | "text-decoration-line" if !self.mono => {
                    self.style.strike |= value.contains("line-through");
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::{composer_text, from_blocks, to_blocks};

    fn name(inline: &Inline) -> String {
        match inline {
            Inline::User { .. } => "@Ana".to_owned(),
            _ => "#general".to_owned(),
        }
    }

    fn typed(html: &str) -> String {
        composer_text(&read(html, &|id| id == "U1" || id == "C1"), &name)
    }

    /// Copying a message and pasting it gives what was typed.
    #[test]
    fn what_is_copied_pastes_the_same() {
        let mentions = [("Ana".to_owned(), "U1".to_owned()), ("general".to_owned(), "C1".to_owned())];
        for text in [
            "*bold* _italic_ ~strike~ `a < b && c`",
            "*bold _both_* plain, *_all_*",
            "- one\n- *two*\n    - deeper\n        - deepest\n    - back\n- three",
            "1. one\n2. two\n    1. sub\n3. three",
            "3. three\n4. four",
            "- bullet\n1. number",
            "Before\n> quoted _text_\n> \n> more\nafter",
            "```\nfn main() {\n    let x = \"<b>\";\n\n}\n```",
            "text\n```\ncode\n```\ntext",
            "[label](https://example.com/a?b=1&c=2) and https://example.com",
            "hi @Ana in #general 🎉 :party:",
            "first\n\nthird  with   spaces\n  led",
            "a line\n\n- then a list\n\nand on",
            "- a list\n\n1. another\n\n> quote",
        ] {
            let blocks = from_blocks(to_blocks(text, &mentions, &|name| name == "party").as_array().unwrap());
            assert_eq!(composer_text(&blocks, &name), text);
            assert_eq!(typed(&write(&blocks, &name)), text, "{}", write(&blocks, &name));
        }
    }

    #[test]
    fn plain_text_has_no_marks() {
        let text = "*bold* [label](https://example.com)\n- one\n    - two\n1. first\n> quote\n```\ncode\n```";
        let blocks = from_blocks(to_blocks(text, &[], &|_| false).as_array().unwrap());
        assert_eq!(plain(&blocks, &name), "bold label\n• one\n    • two\n1. first\n> quote\ncode");
    }

    /// As Slack's own page has them.
    #[test]
    fn reads_slack() {
        let html = concat!(
            "<html><body><!--StartFragment--><div>Say: <b data-stringify-type=\"bold\"><i data-stringify-type=\"italic\">",
            "both</i></b>, <span><a data-stringify-link=\"https://a.dev\" href=\"https://a.dev\">a link</a></span> and ",
            "<span><a href=\"https://b.dev/\">https://b.dev</a></span>.<br>Hey <a data-member-id=\"U1\" ",
            "href=\"https://x.slack.com/team/U1\">@Ana B</a> <span data-stringify-text=\"@here\">@here</span> ",
            "<img alt=\":+1::skin-tone-4:\" data-stringify-emoji=\":+1::skin-tone-4:\"></div>",
            "<ul data-indent=\"0\"><li>one<ul data-indent=\"1\"><li>two</li></ul></li><li>three</li></ul>",
            "<ol data-indent=\"0\"><li>a</li></ol><ol data-indent=\"1\"><li>b</li></ol><ol data-indent=\"0\"><li>c</li></ol>",
            "<blockquote type=\"cite\">q <i>x</i><br>r</blockquote>",
            "<pre data-stringify-type=\"pre\"><div>let a;\n  b</div><span data-stringify-ignore=\"true\"><button>Copy",
            "</button></span></pre><!--EndFragment--></body></html>",
        );
        assert_eq!(
            typed(html),
            "Say: *_both_*, [a link](https://a.dev) and https://b.dev/.\nHey @Ana @here 👍🏽\n\
             - one\n    - two\n- three\n1. a\n    1. b\n2. c\n> q _x_\n> r\n```\nlet a;\n  b\n```"
        );
    }

    #[test]
    fn reads_documents_and_pages() {
        // Google Docs wraps everything in a <b> that isn't bold.
        let docs = "<meta charset='utf-8'><b style=\"font-weight:normal;\" id=\"docs-internal\"><p dir=\"ltr\" \
            style=\"margin-top:0pt;margin-bottom:0pt;\"><span style=\"font-weight:700;white-space:pre-wrap;\">Bold</span>\
            <span style=\"font-weight:400;font-style:italic\"> slanted</span></p><br/><ul style=\"margin:0\"><li \
            style=\"font-weight:400\"><p style=\"margin-bottom:0pt\"><span>item</span></p></li></ul></b>";
        assert_eq!(typed(docs), "*Bold* _slanted_\n\n- item");
        // A page: blanks join, paragraphs stand apart, a heading is bold.
        let page = "<h2>Title</h2>\n<p>One\n   two <strong>three</strong>&nbsp;&amp; four</p>\n<p>Five</p>\n\
            <ol start=\"4\">\n <li>\n<p>x</p>\n</li>\n <li>y</li>\n</ol><style>p { color: red }</style>";
        assert_eq!(typed(page), "*Title*\n\nOne two *three* & four\n\nFive\n4. x\n5. y");
    }

    /// Text that only looks different is pasted as text.
    #[test]
    fn only_formatting_counts() {
        let plain = |html: &str| !formatted(&read(html, &|_| false));
        assert!(plain("<div style=\"color:red\">a</div><div>https://a.dev <a href=\"https://b.dev\">https://b.dev/</a></div>"));
        // A code editor's: its theme's bold is no formatting.
        assert!(plain(
            "<div style=\"font-family: Consolas, monospace;white-space: pre;\"><div><span style=\"font-weight: bold;\">fn\
             </span><span style=\"font-style:italic\">  x</span></div></div>"
        ));
        // Someone of another workspace can't be mentioned here.
        assert!(plain("<span data-member-id=\"U9\">@Zoe</span>"));
        assert!(!plain("<b>a</b>"));
        assert!(!plain("<ul><li>a</li></ul>"));
    }

    #[test]
    fn broken_html_is_no_trouble() {
        for html in ["", "<", "<b", "<b>x", "a < b", "</i>x", "<a href=>x", "<a href='", "&", "&#xZZ;", "<li>x", "<ul><li>a<li>b", "<é>x", "<p =>x"] {
            read(html, &|_| true);
        }
        assert_eq!(typed("a < b"), "a < b");
        assert_eq!(typed("<ul><li>a<li>b"), "- a\n- b");
    }
}
