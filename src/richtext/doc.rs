//! What a message box holds while it is written: the text without its marks,
//! how each character looks, and which lines are code. Marked text
//! (`*bold*`, ```` ``` ```` fences…) is what is kept and sent; marks typed in
//! the box become formatting as they close. A line's own mark (`- `, `1. `,
//! `> `) stays in the text, for the box to draw in its way.
//!
//! Positions are in characters, as egui's text boxes count.

use std::ops::Range;

use super::{
    EDGE, ESCAPE, Inline, LineMark, Mark, PieceKind, Span, Style, composer_pieces, inline_spans, is_boundary, leading_mention,
    line_mark, link_length, marked_text,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub style: Style,
    /// Which of the links it is part of, counting from one.
    link: u16,
    /// Just typed: may close a mark.
    fresh: bool,
}

impl Look {
    pub fn of(style: Style) -> Self {
        Self { style, ..Self::default() }
    }

    /// Typed by hand: [`Doc::settle`] reads the marks it closes.
    pub fn typed(style: Style) -> Self {
        Self { fresh: true, ..Self::of(style) }
    }

    pub fn is_link(self) -> bool {
        self.link > 0
    }
}

/// A line, without its break.
#[derive(Clone, Debug)]
pub struct Line {
    pub chars: Range<usize>,
    bytes: Range<usize>,
    /// Where its text starts, after its mark.
    pub body: usize,
    pub code: bool,
    pub mark: Option<LineMark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    text: String,
    /// One for each character.
    looks: Vec<Look>,
    /// For each line, whether it is code.
    code: Vec<bool>,
    links: Vec<String>,
}

impl Default for Doc {
    fn default() -> Self {
        Self { text: String::new(), looks: Vec::new(), code: vec![false], links: Vec::new() }
    }
}

fn flag(style: &mut Style, mark: Mark) -> Option<&mut bool> {
    match mark {
        Mark::Bold => Some(&mut style.bold),
        Mark::Italic => Some(&mut style.italic),
        Mark::Strike => Some(&mut style.strike),
        Mark::Code => Some(&mut style.code),
        _ => None,
    }
}

/// `style` with an inline mark turned over.
pub fn toggled(mut style: Style, mark: Mark) -> Style {
    if let Some(on) = flag(&mut style, mark) {
        *on = !*on;
    }
    style
}

fn has(mut style: Style, mark: Mark) -> bool {
    flag(&mut style, mark).is_some_and(|on| *on)
}

/// Where a position goes when `range` becomes `len` characters.
fn moved(at: usize, range: &Range<usize>, len: usize) -> usize {
    if at >= range.end {
        at - range.len() + len
    } else {
        at.min(range.start + len)
    }
}

impl Doc {
    pub fn from_markup(marked: &str) -> Self {
        let mut doc = Self { code: Vec::new(), ..Self::default() };
        for (index, piece) in composer_pieces(marked).into_iter().enumerate() {
            if index > 0 {
                doc.push('\n', Look::default());
            }
            if piece.kind == PieceKind::Code {
                for (number, line) in marked[piece.inner].split('\n').enumerate() {
                    if number > 0 {
                        doc.push('\n', Look::default());
                    }
                    doc.code.push(true);
                    for c in line.chars() {
                        doc.push(c, Look::default());
                    }
                }
                continue;
            }
            doc.code.push(false);
            // What a plain line has outside is space after a closing fence.
            if piece.kind != PieceKind::Text {
                for c in marked[piece.outer.start..piece.inner.start].chars() {
                    doc.push(c, Look::default());
                }
            }
            doc.push_marked(marked, piece.inner);
        }
        doc
    }

    fn push(&mut self, c: char, look: Look) {
        self.text.push(c);
        self.looks.push(look);
    }

    fn link(&mut self, url: &str) -> u16 {
        let index = self.links.iter().position(|known| known == url).unwrap_or_else(|| {
            self.links.push(url.to_owned());
            self.links.len() - 1
        });
        u16::try_from(index + 1).unwrap_or(0)
    }

    fn push_marked(&mut self, marked: &str, range: Range<usize>) {
        let mut spans = Vec::new();
        inline_spans(marked, range.clone(), &mut spans);
        let links: Vec<u16> = spans
            .iter()
            .map(|span| match span.mark {
                Mark::Link if span.inner != span.outer => self.link(&marked[span.inner.end + 2..span.outer.end - 1]),
                _ => 0,
            })
            .collect();
        for (offset, c) in marked[range.clone()].char_indices() {
            let at = range.start + offset;
            let mut look = Look::default();
            let mut is_mark = matches!(c, EDGE | ESCAPE);
            for (span, &link) in spans.iter().zip(&links).filter(|(span, _)| span.outer.contains(&at)) {
                is_mark |= !span.inner.contains(&at);
                look.link = look.link.max(link);
                if let Some(on) = flag(&mut look.style, span.mark) {
                    *on = true;
                }
            }
            if !is_mark {
                self.push(c, look);
            }
        }
    }

    pub fn to_markup(&self) -> String {
        if self.text.trim().is_empty() {
            return self.text.clone();
        }
        let lines = self.lines();
        let mut out = String::with_capacity(self.text.len() + 8);
        let mut index = 0;
        while let Some(line) = lines.get(index) {
            if index > 0 {
                out.push('\n');
            }
            if line.code {
                let end = index + lines[index..].iter().take_while(|line| line.code).count();
                out.push_str("```\n");
                out.push_str(&self.text[line.bytes.start..lines[end - 1].bytes.end]);
                out.push_str("\n```");
                index = end;
                continue;
            }
            out.push_str(self.slice_str(line.chars.start..line.body));
            marked_text(&self.inlines(line.body..line.chars.end), &|_| String::new(), &mut out);
            index += 1;
        }
        out
    }

    fn inlines(&self, range: Range<usize>) -> Vec<Inline> {
        let mut out: Vec<Inline> = Vec::new();
        let mut last = None;
        for (c, look) in self.slice_str(range.clone()).chars().zip(&self.looks[range]) {
            let look = Look { fresh: false, ..*look };
            if last != Some(look) {
                last = Some(look);
                let (text, style) = (String::new(), look.style);
                out.push(match self.url(look) {
                    Some(url) => Inline::Link { url: url.to_owned(), text: Some(text), style },
                    None => Inline::Text { text, style },
                });
            }
            if let Some(Inline::Text { text, .. } | Inline::Link { text: Some(text), .. }) = out.last_mut() {
                text.push(c);
            }
        }
        out
    }

    fn url(&self, look: Look) -> Option<&str> {
        self.links.get(usize::from(look.link).checked_sub(1)?).map(String::as_str)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn looks(&self) -> &[Look] {
        &self.looks
    }

    /// How many characters it has.
    pub fn len(&self) -> usize {
        self.looks.len()
    }

    /// The byte offset of a position in [`Self::text`].
    pub fn byte(&self, at: usize) -> usize {
        self.text.char_indices().nth(at).map_or(self.text.len(), |(byte, _)| byte)
    }

    pub fn slice_str(&self, range: Range<usize>) -> &str {
        &self.text[self.byte(range.start)..self.byte(range.end)]
    }

    pub fn lines(&self) -> Vec<Line> {
        let (mut chars, mut bytes) = (0, 0);
        self.text
            .split('\n')
            .zip(&self.code)
            .map(|(text, &code)| {
                let mark = if code { None } else { line_mark(text) };
                let line = Line {
                    chars: chars..chars + text.chars().count(),
                    bytes: bytes..bytes + text.len(),
                    body: chars + mark.map_or(0, |mark| text[..mark.body].chars().count()),
                    code,
                    mark,
                };
                chars = line.chars.end + 1;
                bytes = line.bytes.end + 1;
                line
            })
            .collect()
    }

    fn line_at(&self, at: usize) -> usize {
        self.text.chars().take(at).filter(|&c| c == '\n').count()
    }

    /// Whether what is typed at `at` is code, a line's or a word's.
    pub fn is_code(&self, at: usize) -> bool {
        self.code[self.line_at(at)] || self.style_at(at).code
    }

    /// The style of what is typed at `at`: the one of what is before it.
    pub fn style_at(&self, at: usize) -> Style {
        let lines = self.lines();
        let line = &lines[self.line_at(at)];
        if line.code || at == 0 {
            return Style::default();
        }
        if at <= line.body {
            // A new line goes on in the style of the one above, but not in
            // its code.
            let above = line.chars.start.checked_sub(1).map_or(Style::default(), |end| self.looks[end].style);
            return Style { code: false, ..above };
        }
        self.looks[at - 1].style
    }

    pub fn insert(&mut self, at: usize, text: &str, look: Look) {
        let line = self.line_at(at);
        let look = if self.code[line] { Look { fresh: look.fresh, ..Look::default() } } else { look };
        // Inside a link, more of it.
        let inside = |next: &Look| next.link > 0 && at > 0 && next.link == self.looks[at - 1].link;
        let link = if self.looks.get(at).is_some_and(inside) {
            self.looks[at].link
        } else {
            look.link
        };
        let byte = self.byte(at);
        self.text.insert_str(byte, text);
        self.looks.splice(at..at, text.chars().map(|_| Look { link, ..look }));
        let breaks = text.matches('\n').count();
        let code = self.code[line];
        self.code.splice(line..line, std::iter::repeat_n(code, breaks));
    }

    /// Puts `other` in, its first and last lines joining the one there.
    pub fn insert_doc(&mut self, at: usize, other: &Doc) {
        let index = self.line_at(at);
        let line = self.lines().swap_remove(index);
        let code = self.code[index];
        let last = other.code.len() - 1;
        let mut codes = other.code.clone();
        if at > line.chars.start || (last == 0 && at < line.chars.end) {
            codes[0] = code;
        }
        if last > 0 && other.text.ends_with('\n') && at < line.chars.end {
            codes[last] = code;
        }
        self.code.splice(index..=index, codes);
        let links: Vec<u16> = other.links.iter().map(|url| self.link(url)).collect();
        let looks = other.looks.iter().map(|look| Look {
            link: usize::from(look.link).checked_sub(1).map_or(0, |link| links[link]),
            ..*look
        });
        self.looks.splice(at..at, looks);
        let byte = self.byte(at);
        self.text.insert_str(byte, &other.text);
    }

    pub fn delete(&mut self, range: Range<usize>) {
        let (first, last) = (self.line_at(range.start), self.line_at(range.end));
        // What is left of the two lines is code if the part that stays was.
        let starts = range.start == 0 || self.slice_str(range.start - 1..range.start) == "\n";
        let code = self.code[if starts { last } else { first }];
        self.code.splice(first..=last, [code]);
        let bytes = self.byte(range.start)..self.byte(range.end);
        self.text.replace_range(bytes, "");
        self.looks.drain(range);
    }

    /// A part of it. Some words of a line of code are only words.
    pub fn slice(&self, range: Range<usize>) -> Self {
        let lines = self.line_at(range.start)..self.line_at(range.end) + 1;
        let mut code = self.code[lines.clone()].to_vec();
        if let [code] = code.as_mut_slice() {
            *code &= self.lines()[lines.start].chars == range;
        }
        Self {
            text: self.slice_str(range.clone()).to_owned(),
            looks: self.looks[range].to_vec(),
            code,
            links: self.links.clone(),
        }
    }

    /// Whether any of it is more than plain text.
    pub fn formatted(&self) -> bool {
        self.looks.iter().any(|look| look.is_link() || look.style != Style::default())
            || self.lines().iter().any(|line| line.code || line.mark.is_some())
    }

    /// Puts `text` in place of `range`, keeping `caret` on what it was on.
    fn replace(&mut self, range: Range<usize>, text: &str, caret: &mut Range<usize>) {
        if !range.is_empty() {
            self.delete(range.clone());
        }
        if !text.is_empty() {
            self.insert(range.start, text, Look::default());
        }
        let len = text.chars().count();
        *caret = moved(caret.start, &range, len)..moved(caret.end, &range, len);
    }

    /// The marks the caret or the selection is in. `next` is the style of
    /// what is typed at the caret.
    pub fn marks(&self, range: &Range<usize>, next: Style) -> Vec<Mark> {
        let mut marks: Vec<Mark> = [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code]
            .into_iter()
            .filter(|&mark| if range.is_empty() { has(next, mark) } else { self.all(range, mark) })
            .collect();
        if self.link_at(range).is_some() {
            marks.push(Mark::Link);
        }
        let lines = self.lines();
        let line = &lines[self.line_at(range.start)];
        marks.extend(if line.code { Some(Mark::CodeBlock) } else { line.mark.map(|mark| mark.mark) });
        marks
    }

    /// The places in `range` an inline style can go: not a line's mark, nor
    /// lines of code.
    fn stylable(&self, range: &Range<usize>) -> Vec<usize> {
        let lines = self.lines();
        let bodies = lines.iter().filter(|line| !line.code).map(|line| line.body.max(range.start)..line.chars.end.min(range.end));
        bodies.flatten().collect()
    }

    /// Whether all the words of `range` have an inline mark.
    fn all(&self, range: &Range<usize>, mark: Mark) -> bool {
        let words: Vec<char> = self.text.chars().collect();
        let mut words = self.stylable(range).into_iter().filter(|&at| !words[at].is_whitespace()).peekable();
        words.peek().is_some() && words.all(|at| has(self.looks[at].style, mark))
    }

    /// Puts a mark on `range`, or takes it from it when all of it has it.
    /// Inline ones need something selected; links have [`Self::set_link`].
    /// Returns where the selection goes.
    pub fn toggle(&mut self, mark: Mark, range: Range<usize>) -> Range<usize> {
        match mark {
            Mark::Link => range,
            Mark::Quote | Mark::Bullet | Mark::Ordered => self.toggle_lines(mark, range),
            Mark::CodeBlock => {
                let lines = self.line_at(range.start)..=self.line_at(range.end);
                let code = !self.code[lines.clone()].iter().all(|&code| code);
                self.set_code(lines, code);
                range
            }
            _ => {
                let on = !self.all(&range, mark);
                for at in self.stylable(&range) {
                    if let Some(flag) = flag(&mut self.looks[at].style, mark) {
                        *flag = on;
                    }
                }
                range
            }
        }
    }

    fn set_code(&mut self, lines: std::ops::RangeInclusive<usize>, code: bool) {
        let all = self.lines();
        let chars = all[*lines.start()].chars.start..all[*lines.end()].chars.end;
        self.code[lines].fill(code);
        if code {
            for look in &mut self.looks[chars] {
                *look = Look { fresh: look.fresh, ..Look::default() };
            }
        }
    }

    /// Toggles a quote or list mark on the selected lines: off when they all
    /// have it, otherwise on (replacing another one). List items keep their
    /// indentation, and numbers carry on from an item just above.
    fn toggle_lines(&mut self, mark: Mark, range: Range<usize>) -> Range<usize> {
        let lines = self.lines();
        let (first, last) = (self.line_at(range.start), self.line_at(range.end));
        let has_text = |line: &Line| first == last || !self.slice_str(line.chars.clone()).trim().is_empty();
        let chosen: Vec<Line> = lines[first..=last].iter().filter(|line| has_text(line)).cloned().collect();
        let is = |line: &Line| line.mark.is_some_and(|line| line.mark == mark);
        let remove = chosen.iter().all(is);
        let above = first.checked_sub(1).and_then(|above| lines[above].mark);
        let first_number = above.filter(|above| above.mark == Mark::Ordered).map_or(1, |above| above.number + 1);
        let mut changes = Vec::new();
        for (number, line) in (first_number..).zip(&chosen) {
            let text = self.slice_str(line.chars.clone());
            let lead = text.len() - text.trim_start_matches([' ', '\t']).len();
            let quoted = line.mark.is_some_and(|line| line.mark == Mark::Quote);
            let indent = if quoted { "" } else { &text[..lead] };
            let put = match mark {
                _ if remove => indent.to_owned(),
                Mark::Quote => format!("> {indent}"),
                Mark::Ordered => format!("{indent}{number}. "),
                _ => format!("{indent}- "),
            };
            // Spaces before the text are indentation too.
            let end = if line.mark.is_some() { line.body } else { line.chars.start + lead };
            changes.push((line.chars.start..end, put));
        }
        let mut caret = range.clone();
        for (line, (range, put)) in chosen.iter().zip(changes).rev() {
            if line.code {
                let index = self.line_at(line.chars.start);
                self.code[index] = false;
            }
            self.replace(range, &put, &mut caret);
        }
        if first != last {
            caret.start = lines[first].chars.start;
        }
        caret
    }

    /// The link holding `range`, and where it leads. An address alone in the
    /// text is one.
    pub fn link_at(&self, range: &Range<usize>) -> Option<(Range<usize>, String)> {
        let holds = |link: &Range<usize>| link.start <= range.start && range.end <= link.end;
        let linked = |at: usize| self.looks.get(at).map_or(0, |look| look.link);
        let beside = [Some(range.start), range.start.checked_sub(1)];
        if let Some(at) = beside.into_iter().flatten().find(|&at| linked(at) > 0) {
            let link = linked(at);
            let start = (0..at).rev().take_while(|&at| linked(at) == link).last().unwrap_or(at);
            let end = (at..self.len()).take_while(|&at| linked(at) == link).last().unwrap_or(at) + 1;
            return Some(start..end).filter(holds).zip(self.url(self.looks[at]).map(str::to_owned));
        }
        let line = self.lines().swap_remove(self.line_at(range.start));
        self.addresses(&line).into_iter().find(holds).map(|link| (link.clone(), self.slice_str(link).to_owned()))
    }

    /// The addresses written as they are in a line.
    pub fn addresses(&self, line: &Line) -> Vec<Range<usize>> {
        if line.code {
            return Vec::new();
        }
        let spans = self.spans(line);
        spans.into_iter().filter(|(span, inner)| span == inner).map(|(span, _)| span).collect()
    }

    /// What a line mentions, as it will be sent: those of `picked`, `(label,
    /// id)`, and `@here` and the like.
    pub fn mentions(&self, line: &Line, picked: &[(String, String)]) -> Vec<(Range<usize>, Inline)> {
        let mut out = Vec::new();
        if line.code {
            return out;
        }
        let body = self.slice_str(line.body..line.chars.end);
        let looks = &self.looks[line.body..line.chars.end];
        let like = |a: Look, b: Look| a.style == b.style && a.link == b.link;
        // What is before a character once it has its marks.
        let mut prev: Option<(char, Look)> = None;
        // Where the last mention or address found ends, in `body`.
        let mut read = 0;
        for ((byte, c), (index, &look)) in body.char_indices().zip(looks.iter().enumerate()) {
            let before = prev.replace((c, look)).and_then(|(c, before)| {
                let left_code = before.style.code && look.style == Style { code: false, ..before.style };
                if like(before, look) { Some(c) } else { left_code.then_some('`') }
            });
            if byte < read || !matches!(c, '@' | '#' | 'h') || look.style.code || look.is_link() {
                continue;
            }
            // One in two styles is only text. The style of a space is nobody's.
            let rest = &body[byte..];
            let changes = rest.char_indices().zip(&looks[index..]).find(|((_, c), other)| !c.is_whitespace() && !like(**other, look));
            let run = &rest[..changes.map_or(rest.len(), |((end, _), _)| end)];
            if let Some((mention, len)) = leading_mention(run, before, picked) {
                let at = line.body + index;
                out.push((at..at + run[..len].chars().count(), mention));
                read = byte + len;
            } else if is_boundary(before) && (run.starts_with("https://") || run.starts_with("http://")) {
                read = byte + link_length(run).unwrap_or(0);
            }
        }
        out
    }

    /// The marks and addresses in a line's text, with their insides.
    fn spans(&self, line: &Line) -> Vec<(Range<usize>, Range<usize>)> {
        let body = self.slice_str(line.body..line.chars.end);
        let mut spans: Vec<Span> = Vec::new();
        inline_spans(body, 0..body.len(), &mut spans);
        let at = |byte: usize| line.body + body[..byte].chars().count();
        spans.into_iter().map(|Span { outer, inner, .. }| (at(outer.start)..at(outer.end), at(inner.start)..at(inner.end))).collect()
    }

    /// Makes `range` a link saying `label`, or the bare address without one.
    /// Returns where it ends.
    pub fn set_link(&mut self, range: Range<usize>, label: &str, url: &str) -> usize {
        let style = self.looks.get(range.start).map_or_else(|| self.style_at(range.start), |look| look.style);
        self.delete(range.clone());
        let bare = label.is_empty() || label == url;
        let link = if bare { 0 } else { self.link(url) };
        let text = if bare { url } else { label };
        self.insert(range.start, text, Look { link, ..Look::of(style) });
        range.start + text.chars().count()
    }

    /// Backspace with the caret at `at`, where it takes a line's formatting
    /// instead of a character: just after its mark, or at the start of a
    /// block of code.
    pub fn backspace(&mut self, at: usize) -> Option<usize> {
        let index = self.line_at(at);
        let line = self.lines().swap_remove(index);
        if line.code && at == line.chars.start && (index == 0 || !self.code[index - 1]) {
            let end = index + self.code[index..].iter().take_while(|&&code| code).count();
            self.set_code(index..=end - 1, false);
            return Some(at);
        }
        if line.mark.is_some() && at == line.body {
            self.delete(line.chars.start..at);
            return Some(line.chars.start);
        }
        None
    }

    /// Whether something typed has yet to be read by [`Self::settle`].
    pub fn is_fresh(&self) -> bool {
        self.looks.iter().any(|look| look.fresh)
    }

    /// It with what was typed left as it is.
    pub fn literal(&self) -> Self {
        let mut doc = self.clone();
        for look in &mut doc.looks {
            look.fresh = false;
        }
        doc
    }

    /// Turns the marks that were just typed into the formatting they stand
    /// for, and carries lists and quotes on to the next line. `caret`
    /// follows; `next`, the style to type in at a place, changes where a
    /// mark closed.
    pub fn settle(&mut self, caret: &mut usize, next: &mut Option<(usize, Style)>) {
        while let Some(at) = self.looks.iter().position(|look| look.fresh) {
            self.looks[at].fresh = false;
            let mut place = *caret..*caret;
            match self.text.chars().nth(at) {
                Some('\n') => self.broke_line(at, &mut place),
                Some('`') if self.fenced(at, &mut place) => {}
                Some('*' | '_' | '~' | '`' | ')') => {
                    if let Some(closed) = self.closed(at, &mut place) {
                        *next = Some(closed);
                    }
                }
                _ => {}
            }
            *caret = place.start;
        }
    }

    /// A break was typed at `at`: the next line is another item, or, from an
    /// empty one, the end of the list. The same goes for quotes and code.
    fn broke_line(&mut self, at: usize, caret: &mut Range<usize>) {
        let index = self.line_at(at);
        let lines = self.lines();
        let (line, after) = (&lines[index], &lines[index + 1]);
        let empty = self.slice_str(line.body..line.chars.end).trim().is_empty() && after.chars.is_empty();
        if line.code {
            // Code has blank lines in it: two at its end are its end.
            let last = lines.get(index + 2).is_none_or(|line| !line.code);
            if empty && last && index > 0 && lines[index - 1].code && lines[index - 1].chars.is_empty() {
                self.replace(at - 1..at + 1, "", caret);
                self.code[index - 1] = false;
            }
            return;
        }
        let Some(mark) = line.mark else { return };
        if empty {
            self.replace(line.chars.start..at + 1, "", caret);
        } else if after.mark.is_none() {
            let text = self.slice_str(line.chars.start..line.body);
            let put = if mark.mark == Mark::Ordered {
                let indent = &text[..text.len() - text.trim_start().len()];
                format!("{indent}{}. ", mark.number + 1)
            } else {
                text.to_owned()
            };
            self.replace(at + 1..at + 1, &put, caret);
        }
    }

    /// A backquote typed at `at` that is the third of a fence: starts a block
    /// of code at the beginning of a line, and ends the one it is in.
    fn fenced(&mut self, at: usize, caret: &mut Range<usize>) -> bool {
        let index = self.line_at(at);
        let line = self.lines().swap_remove(index);
        if at < line.chars.start + 2 || self.slice_str(at - 2..at + 1) != "```" {
            return false;
        }
        if !line.code && at > line.chars.start + 2 {
            return false;
        }
        self.replace(at - 2..at + 1, "", caret);
        if !line.code {
            self.set_code(index..=index, true);
        } else if line.chars.len() == 3 {
            self.code[index] = false;
        } else {
            self.replace(at - 2..at - 2, "\n", caret);
            self.code[index + 1] = false;
        }
        true
    }

    /// The mark typed at `at`, if it closes one: takes the pair away and
    /// formats what is between. Returns where it ended and the style before.
    fn closed(&mut self, at: usize, caret: &mut Range<usize>) -> Option<(usize, Style)> {
        let index = self.line_at(at);
        let line = self.lines().swap_remove(index);
        if line.code || at < line.body {
            return None;
        }
        let literal = |at: usize| self.looks[at].style.code || self.looks[at].link > 0;
        let (outer, inner) = self
            .spans(&line)
            .into_iter()
            .find(|(outer, inner)| outer.end == at + 1 && outer != inner && !literal(at) && !literal(outer.start))?;
        let before = self.looks[outer.start].style;
        if inner.end + 1 == outer.end {
            let mark = match self.slice_str(at..at + 1) {
                "*" => Mark::Bold,
                "_" => Mark::Italic,
                "~" => Mark::Strike,
                _ => Mark::Code,
            };
            for look in &mut self.looks[inner.clone()] {
                if let Some(on) = flag(&mut look.style, mark) {
                    *on = true;
                }
            }
        } else {
            let url = self.slice_str(inner.end + 2..outer.end - 1).to_owned();
            let link = self.link(&url);
            for look in &mut self.looks[inner.clone()] {
                look.link = link;
            }
        }
        self.replace(inner.end..outer.end, "", caret);
        self.replace(outer.start..inner.start, "", caret);
        Some((outer.start + inner.len(), before))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types `keys` one by one at the end of `marked`, as the text box does.
    fn typed(marked: &str, keys: &str) -> Doc {
        let mut doc = Doc::from_markup(marked);
        let mut caret = doc.len();
        let mut next: Option<(usize, Style)> = None;
        for key in keys.chars() {
            let style = next.filter(|(at, _)| *at == caret).map_or_else(|| doc.style_at(caret), |(_, style)| style);
            doc.insert(caret, &key.to_string(), Look::typed(style));
            caret += 1;
            doc.settle(&mut caret, &mut next);
        }
        assert_eq!(caret, doc.len());
        doc
    }

    fn toggled_on(marked: &str, mark: Mark, range: Range<usize>) -> (String, Range<usize>) {
        let mut doc = Doc::from_markup(marked);
        let range = doc.toggle(mark, range);
        (doc.to_markup(), range)
    }

    #[test]
    fn marks_leave_the_text_and_come_back() {
        let marked = "hi *b* _i_ ~s~ `c` *_x_* [l](https://x.y) https://a.b/_c_\n> q *w*\n  - i\n1. n\n```\n*z*\n\n- k\n```\nend";
        let doc = Doc::from_markup(marked);
        assert_eq!(doc.text(), "hi b i s c x l https://a.b/_c_\n> q w\n  - i\n1. n\n*z*\n\n- k\nend");
        assert_eq!(doc.to_markup(), marked);
        for marked in ["", " \n", "```\nx\n```\n", "a\n\n\nb", "snake_case 5*3*2", "añ *ño* 🎉"] {
            assert_eq!(Doc::from_markup(marked).to_markup(), marked);
        }
    }

    #[test]
    fn any_styling_reads_back() {
        // Every way to style four characters of these, words touching and all.
        let styles = [Style::default(), Style { bold: true, ..Style::default() }, Style { italic: true, bold: true, ..Style::default() }];
        let letters = ['a', ' ', '*'];
        let kinds = letters.len() * styles.len();
        for code in 0..kinds.pow(4) {
            let mut doc = Doc::default();
            for place in 0..4 {
                let kind = code / kinds.pow(place) % kinds;
                doc.push(letters[kind % letters.len()], Look::of(styles[kind / letters.len()]));
            }
            if doc.lines()[0].mark.is_some() {
                continue;
            }
            let read = Doc::from_markup(&doc.to_markup());
            assert_eq!(read.text(), doc.text(), "{:?}", doc.to_markup());
            // Spaces look the same either way.
            let words = |of: &Doc| -> Vec<Look> {
                of.text.chars().zip(&of.looks).filter(|(c, _)| *c != ' ').map(|(_, look)| *look).collect()
            };
            assert_eq!(words(&read), words(&doc), "{:?}", doc.to_markup());
        }
    }

    #[test]
    fn what_shows_as_a_mention_is_sent_as_one() {
        let picked = [("Ana Ruiz", "U1"), ("Ana", "U2"), ("equipo_web", "S1"), ("general", "C1")]
            .map(|(label, id)| (label.to_owned(), id.to_owned()));
        let who = |inline: &Inline| match inline {
            Inline::Broadcast(range) => Some(range.clone()),
            other => other.mentioned().map(str::to_owned),
        };
        let shown = |doc: &Doc| -> Vec<String> {
            let of = |line: &Line| doc.mentions(line, &picked);
            doc.lines().iter().flat_map(of).filter_map(|(_, mention)| who(&mention)).collect()
        };
        let sent = |doc: &Doc| -> Vec<String> {
            let blocks = crate::richtext::to_blocks(&doc.to_markup(), &picked, &|_| false);
            let blocks = crate::richtext::from_blocks(blocks.as_array().unwrap());
            let inlines = crate::richtext::text_blocks(&blocks).flat_map(crate::richtext::Block::inlines);
            inlines.filter_map(who).collect()
        };
        // Every way to put three of these together, each in any of the styles.
        let pieces = ["@Ana", " Ruiz", "@equipo_web", "#general", "@here", "x", ",", " ", "_", "https://a.b/"];
        let styles = [
            Style::default(),
            Style { bold: true, ..Style::default() },
            Style { italic: true, ..Style::default() },
            Style { code: true, ..Style::default() },
            Style { bold: true, code: true, ..Style::default() },
        ];
        let kinds = pieces.len() * styles.len();
        let mut wrong = Vec::new();
        for code in 0..kinds.pow(3) {
            let mut doc = Doc::default();
            for place in 0..3 {
                let kind = code / kinds.pow(place) % kinds;
                doc.insert(doc.len(), pieces[kind % pieces.len()], Look::of(styles[kind / pieces.len()]));
            }
            // What the box reads back is what it shows.
            let doc = Doc::from_markup(&doc.to_markup());
            let (shown, sent) = (shown(&doc), sent(&doc));
            if shown != sent {
                wrong.push((doc.to_markup(), shown, sent));
            }
        }
        assert!(wrong.is_empty(), "{} wrong: {:?}", wrong.len(), &wrong[..wrong.len().min(12)]);
        for (marked, ranges) in [
            ("hi @Ana Ruiz, see #general", &[(3, 12), (18, 26)][..]),
            ("- *@Ana* @here", &[(2, 6), (7, 12)]),
            ("@Ana Rui @nobody a@Ana", &[(0, 4)]),
            ("```\n@Ana\n```\n> @Anax", &[(7, 11)]),
            ("`@Ana` [@Ana](https://a.b) https://a.b/@Ana", &[]),
        ] {
            let doc = Doc::from_markup(marked);
            let of = |line: &Line| doc.mentions(line, &picked);
            let at: Vec<(usize, usize)> = doc.lines().iter().flat_map(of).map(|(range, _)| (range.start, range.end)).collect();
            assert_eq!(at, ranges, "{marked:?}");
        }
    }

    #[test]
    fn typed_marks_become_formatting() {
        for (keys, text, marked) in [
            ("a *b c* d", "a b c d", "a *b c* d"),
            ("*a _b_* c", "a b c", "*a _b_* c"),
            ("`x*y*` z", "x*y* z", "`x*y*` z"),
            ("[l](https://x.y) z", "l z", "[l](https://x.y) z"),
            ("5*3*2 a_b_c", "5*3*2 a_b_c", "5*3*2 a_b_c"),
            ("```a\nb```c", "a\nb\nc", "```\na\nb\n```\nc"),
        ] {
            let doc = typed("", keys);
            assert_eq!((doc.text(), doc.to_markup().as_str()), (text, marked));
        }
        // Undone, marks are only characters, and stay so.
        let mut doc = Doc::default();
        doc.insert(0, "*a*", Look::default());
        assert_eq!(Doc::from_markup(&doc.to_markup()), doc);
    }

    #[test]
    fn typing_goes_on_in_the_style_it_is_in() {
        assert_eq!(typed("*a*", " b").to_markup(), "*a b*");
        assert_eq!(typed("*a*", "\nb").to_markup(), "*a*\n*b*");
        assert_eq!(typed("`a`", "\nb").to_markup(), "`a`\nb");
        assert_eq!(typed("[a](https://x.y)", "b").to_markup(), "[a](https://x.y)b");
        // In the middle of a link, more of it.
        let mut doc = Doc::from_markup("[ab](https://x.y)");
        doc.insert(1, "-", Look::typed(Style::default()));
        assert_eq!(doc.to_markup(), "[a-b](https://x.y)");
    }

    #[test]
    fn lists_quotes_and_code_go_on_and_end() {
        assert_eq!(typed("", "- a\nb\n\nc").text(), "- a\n- b\nc");
        assert_eq!(typed("", "  9. a\nb").text(), "  9. a\n  10. b");
        assert_eq!(typed("", "> a\nb").text(), "> a\n> b");
        assert_eq!(typed("", "```a\n\nb").to_markup(), "```\na\n\nb\n```");
        assert_eq!(typed("", "```a\n\n\nb").to_markup(), "```\na\n```\nb");
        let mut doc = Doc::from_markup("- a");
        assert_eq!((doc.backspace(3), doc.backspace(2), doc.text()), (None, Some(0), "a"));
        let mut doc = Doc::from_markup("x\n```\na\nb\n```");
        assert_eq!((doc.backspace(4), doc.backspace(2), doc.to_markup().as_str()), (None, Some(2), "x\na\nb"));
    }

    #[test]
    fn inline_marks_toggle() {
        assert_eq!(toggled_on("say hi there", Mark::Bold, 4..6).0, "say *hi* there");
        assert_eq!(toggled_on("say *hi* there", Mark::Bold, 4..6).0, "say hi there");
        assert_eq!(toggled_on("say *hi* there", Mark::Bold, 0..12).0, "*say hi there*");
        // List marks stay outside, and each line gets a pair.
        assert_eq!(toggled_on("- one \ntwo", Mark::Strike, 0..10).0, "- ~one~ \n~two~");
        assert_eq!(super::super::readable(&toggled_on("hola", Mark::Bold, 1..3).0), "h*ol*a");
    }

    #[test]
    fn lists_toggle_and_number_on() {
        assert_eq!(toggled_on("one\n\ntwo", Mark::Ordered, 0..8), ("1. one\n\n2. two".into(), 0..14));
        assert_eq!(toggled_on("1. one\n2. two", Mark::Ordered, 0..13).0, "one\ntwo");
        // A bullet becomes a quote; the caret stays on its text.
        assert_eq!(toggled_on("x\n  - *item*", Mark::Quote, 8..8), ("x\n>   *item*".into(), 8..8));
        // Numbers carry on from the item above.
        assert_eq!(toggled_on("1. a\nb", Mark::Ordered, 5..5), ("1. a\n2. b".into(), 8..8));
    }

    #[test]
    fn code_blocks_toggle_whole_lines() {
        assert_eq!(toggled_on("a\nlet *x*\nb", Mark::CodeBlock, 3..5).0, "a\n```\nlet x\n```\nb");
        assert_eq!(toggled_on("a\n```\nlet x\n```\nb", Mark::CodeBlock, 3..5).0, "a\nlet x\nb");
    }

    #[test]
    fn parts_go_in_and_out() {
        let doc = Doc::from_markup("ab *cd*\n```\nxy\nz\n```");
        assert_eq!(doc.slice(1..4).to_markup(), "b *c*");
        assert_eq!(doc.slice(6..7).to_markup(), "x");
        assert_eq!(doc.slice(6..8).to_markup(), "```\nxy\n```");
        let mut into = Doc::from_markup("1 _2_");
        into.insert_doc(1, &Doc::from_markup("*x*"));
        assert_eq!(super::super::readable(&into.to_markup()), "1*x* _2_");
        into.insert_doc(0, &Doc::from_markup("```\ny\n```\n"));
        assert_eq!(super::super::readable(&into.to_markup()), "```\ny\n```\n1*x* _2_");
        into.delete(0..2);
        assert_eq!(into.text(), "1x 2");
        assert!(!into.lines()[0].code);
    }

    #[test]
    fn links_are_found_and_set() {
        let mut doc = Doc::from_markup("see [docs](https://a.b) or https://c.d now");
        assert_eq!(doc.link_at(&(6..6)), Some((4..8, "https://a.b".to_owned())));
        assert_eq!(doc.link_at(&(14..14)), Some((12..23, "https://c.d".to_owned())));
        assert_eq!(doc.link_at(&(2..6)), None);
        assert_eq!(doc.set_link(12..23, "here", "https://c.d"), 16);
        assert_eq!(doc.to_markup(), "see [docs](https://a.b) or [here](https://c.d) now");
    }
}
