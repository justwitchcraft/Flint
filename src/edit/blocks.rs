//! Splits a note into lines and blocks, keeping exact positions in the source.
//!
//! The editor draws one source line at a time, so this follows lines rather than building a tree.
//! It is deliberately forgiving about indentation, because notes are written by hand.

use crate::md;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Blank,
    /// Paragraph text, also inside list items and quotes.
    Text,
    Heading(u8),
    /// The `===` or `---` under a heading.
    Underline,
    /// First line of a list item.
    Item(Marker),
    /// First line of a callout: `[!note] Title`.
    Callout,
    /// Opening or closing line of a code block.
    Fence,
    Code,
    /// A line of a `$$` block, including its delimiters.
    Math,
    /// Opening or closing line of the front matter.
    Front,
    Property,
    Comment,
    TableHead,
    TableRule,
    TableRow,
    Rule,
    Html,
    Footnote,
    /// `[name]: address`
    Definition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Marker {
    /// Set for numbered lists.
    pub number: Option<u32>,
    /// Offset of the character between the brackets, from the start of the line, and that character.
    pub task: Option<(u32, char)>,
}

impl Marker {
    pub fn done(&self) -> bool {
        matches!(self.task, Some((_, 'x' | 'X' | '-')))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub start: usize,
    /// End of the text, without the line break.
    pub end: usize,
    pub role: Role,
    /// Index into [`Model::blocks`].
    pub block: usize,
    /// Index of the innermost quote in [`Model::quotes`]. Zero means none.
    pub quote: usize,
    /// How many lists the line is nested in, counted inside its quote.
    pub depth: u8,
    /// Where the indentation begins, after quote signs.
    pub lead: usize,
    /// Where the marker begins, after quote signs and indentation.
    pub marker: usize,
    /// Where the text begins, after quote signs, indentation and markers.
    pub content: usize,
}

impl Line {
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    /// True for lines whose text takes inline formatting.
    pub fn inline(&self) -> bool {
        use Role::*;
        matches!(self.role, Text | Heading(_) | Item(_) | Callout | Footnote)
    }

    /// True for lines drawn exactly as written.
    pub fn verbatim(&self) -> bool {
        matches!(self.role, Role::Fence | Role::Code | Role::Math | Role::Html)
    }

    pub fn table(&self) -> bool {
        matches!(self.role, Role::TableHead | Role::TableRule | Role::TableRow)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Lines whose text belongs together.
    Text,
    Blank,
    Code {
        lang: String,
    },
    Math,
    Front,
    Comment,
    Table(Vec<Align>),
    Html,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub lines: Range<usize>,
}

/// A quote or callout, spanning whole lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quote {
    pub parent: usize,
    /// List depth at which the quote starts.
    pub base: u8,
    pub callout: Option<Callout>,
    pub lines: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callout {
    pub kind: String,
    /// `[!note]-` starts folded, `[!note]+` starts open.
    pub fold: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub lines: Vec<Line>,
    pub blocks: Vec<Block>,
    /// The first entry stands for "not in a quote".
    pub quotes: Vec<Quote>,
    /// Addresses of `[name]: address` lines, by lowercase name.
    pub refs: HashMap<String, String>,
}

impl Model {
    /// The line containing `pos`.
    pub fn line_of(&self, pos: usize) -> usize {
        self.lines.partition_point(|l| l.start <= pos).saturating_sub(1)
    }

    /// Quotes around a line, outermost first.
    pub fn quotes_of(&self, line: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut q = self.lines[line].quote;
        while q != 0 {
            out.push(q);
            q = self.quotes[q].parent;
        }
        out.reverse();
        out
    }

    /// Lines whose text is read together with this one. Very long paragraphs are split up, so
    /// that typing in them stays fast.
    pub fn span(&self, line: usize) -> Range<usize> {
        const LONG: usize = 64;
        let b = &self.blocks[self.lines[line].block];
        if b.kind != BlockKind::Text || b.lines.len() <= LONG {
            return b.lines.clone();
        }
        let from = b.lines.start + (line - b.lines.start) / LONG * LONG;
        from..(from + LONG).min(b.lines.end)
    }

    /// The paragraph that a line belongs to.
    pub fn paragraph(&self, text: &str, line: usize) -> Paragraph {
        let mut p = Paragraph::default();
        for i in self.span(line) {
            let l = &self.lines[i];
            if !p.parts.is_empty() {
                p.text.push(' ');
            }
            p.parts.push((i, p.text.len(), l.content, l.end - l.content));
            p.text.push_str(&text[l.content..l.end]);
        }
        p
    }

    /// The formula in a block between dollar signs, unless there is something else in it.
    pub fn formula(&self, text: &str, block: usize) -> Option<String> {
        let b = &self.blocks[block];
        let lines = b.lines.clone().map(|i| &text[self.lines[i].content..self.lines[i].end]);
        let all = lines.collect::<Vec<_>>().join("\n");
        let tex = all.trim().strip_prefix("$$")?.strip_suffix("$$")?.trim();
        (b.kind == BlockKind::Math && !tex.is_empty() && !tex.contains("$$"))
            .then(|| tex.to_owned())
    }

    /// What is written in a code block, unless that is nothing.
    fn code(&self, text: &str, block: usize) -> Option<String> {
        let lines = &self.lines[self.blocks[block].lines.clone()];
        let code = lines.iter().filter(|l| l.role == Role::Code);
        let source = code.map(|l| &text[l.content..l.end]).collect::<Vec<_>>().join("\n");
        (!source.trim().is_empty()).then_some(source)
    }

    /// The source of the diagram in a code block, once the block has an end.
    pub fn diagram(&self, text: &str, block: usize) -> Option<String> {
        self.code(text, block).filter(|_| self.draws(block))
    }

    /// The search in a code block whose results are shown.
    pub fn query(&self, text: &str, block: usize) -> Option<String> {
        self.code(text, block).filter(|_| self.asks(block))
    }

    /// True for blocks that can be shown as a diagram.
    pub fn draws(&self, block: usize) -> bool {
        self.is(block, "mermaid")
    }

    /// True for blocks that can be shown as the results of a search.
    pub fn asks(&self, block: usize) -> bool {
        self.is(block, "query")
    }

    /// True for blocks that are only shown the way they are written while a cursor is in them.
    pub fn stands(&self, block: usize) -> bool {
        self.blocks[block].kind == BlockKind::Math || self.draws(block) || self.asks(block)
    }

    fn is(&self, block: usize, name: &str) -> bool {
        let b = &self.blocks[block];
        let closed = b.lines.len() > 2 && self.lines[b.lines.end - 1].role == Role::Fence;
        matches!(&b.kind, BlockKind::Code { lang } if lang.eq_ignore_ascii_case(name)) && closed
    }

    /// The callout whose title is on `line`.
    pub fn callout(&self, line: usize) -> Option<&Callout> {
        self.quotes[self.lines[line].quote].callout.as_ref()
    }

    /// Lines hidden when `line` is folded: everything below a heading, item or callout title.
    pub fn section(&self, line: usize) -> Range<usize> {
        let l = &self.lines[line];
        let n = self.lines.len();
        let end = match l.role {
            Role::Heading(level) => (line + 1..n)
                .find(|i| matches!(self.lines[*i].role, Role::Heading(x) if x <= level))
                .unwrap_or(n),
            Role::Item(_) => {
                let mut end = line + 1;
                for (i, x) in self.lines.iter().enumerate().skip(line + 1) {
                    if x.role == Role::Blank {
                        continue;
                    }
                    let item = matches!(x.role, Role::Item(_));
                    let deeper = x.depth > l.depth || x.depth == l.depth && !item;
                    if !(self.quote_within(x.quote, l) || x.quote == l.quote && deeper) {
                        break;
                    }
                    end = i + 1;
                }
                end
            }
            Role::Callout => self.quotes[l.quote].lines.end,
            _ => return line + 1..line + 1,
        };
        // Blank lines before the next section stay visible.
        let last = (line + 1..end).rev().find(|i| self.lines[*i].role != Role::Blank);
        line + 1..last.map_or(line + 1, |i| i + 1)
    }

    /// True when quote `q` starts inside the list item on line `item`.
    fn quote_within(&self, mut q: usize, item: &Line) -> bool {
        while q != 0 && q != item.quote {
            if self.quotes[q].parent == item.quote {
                return self.quotes[q].base >= item.depth;
            }
            q = self.quotes[q].parent;
        }
        false
    }
}

/// The text of a block with its lines joined by spaces, so formatting may continue over lines.
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub text: String,
    /// For every line: its index, where it starts in `text` and in the note, and its length.
    parts: Vec<(usize, usize, usize, usize)>,
}

impl Paragraph {
    /// Where a line is within `text`.
    pub fn part(&self, line: usize) -> Range<usize> {
        let found = self.parts.iter().find(|p| p.0 == line);
        found.map_or(0..0, |(_, at, _, len)| *at..at + len)
    }

    /// The spaces in `text` that stand for the end of a line.
    pub fn breaks(&self) -> Vec<usize> {
        self.parts.iter().skip(1).map(|p| p.1 - 1).collect()
    }

    pub fn to_note(&self, at: usize) -> usize {
        let i = self.parts.partition_point(|p| p.1 <= at).saturating_sub(1);
        self.parts.get(i).map_or(0, |(_, start, src, len)| src + (at - start).min(*len))
    }

    /// Position in `text`, for positions within the text of the paragraph.
    pub fn locate(&self, pos: usize) -> Option<usize> {
        let inside = |p: &&(usize, usize, usize, usize)| (p.2..=p.2 + p.3).contains(&pos);
        self.parts.iter().find(inside).map(|p| p.1 + pos - p.2)
    }
}

/// Column width and byte length of the whitespace at the start of `s`.
fn indent(s: &str) -> (usize, usize) {
    let (mut col, mut len) = (0, 0);
    for b in s.bytes() {
        match b {
            b' ' => col += 1,
            b'\t' => col += 4 - col % 4,
            _ => break,
        }
        len += 1;
    }
    (col, len)
}

/// Bytes of whitespace that make up at most `cols` columns.
fn skip_columns(s: &str, cols: usize) -> usize {
    let (mut col, mut len) = (0, 0);
    for b in s.bytes() {
        let width = match b {
            b' ' => 1,
            b'\t' => 4 - col % 4,
            _ => break,
        };
        if col + width > cols {
            break;
        }
        col += width;
        len += 1;
    }
    len
}

/// Parses a list marker at the start of `s`. Returns its length with the space, and its number.
pub fn list_marker(s: &str) -> Option<(usize, Option<u32>)> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let (len, number) = if digits > 0 {
        if digits > 9 || !s[digits..].starts_with(['.', ')']) {
            return None;
        }
        (digits + 1, s[..digits].parse().ok())
    } else {
        if !s.starts_with(['-', '*', '+']) {
            return None;
        }
        (1, None)
    };
    s[len..].starts_with([' ', '\t']).then_some((len + 1, number))
}

fn is_rule(s: &str) -> bool {
    let mut marks = s.chars().filter(|c| !c.is_whitespace());
    let Some(c) = marks.next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    let mut n = 1;
    for x in marks {
        if x != c {
            return false;
        }
        n += 1;
    }
    n >= 3
}

/// Splits a table row at its unescaped pipes. Returns the byte range of every cell, untrimmed.
pub fn cells(row: &str) -> Vec<Range<usize>> {
    let start = row.len() - row.trim_start().len();
    let end = row.trim_end().len().max(start);
    let b = row.as_bytes();
    let mut out = Vec::new();
    let mut from = if b.get(start) == Some(&b'|') { start + 1 } else { start };
    let mut i = from;
    while i < end {
        match b[i] {
            b'\\' => i += 1,
            b'|' => {
                out.push(from..i);
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    // Text after the last pipe is a cell, unless the row simply ends with a pipe.
    if from < end || out.is_empty() {
        out.push(from.min(end)..end);
    }
    out
}

/// Parses a `|---|:-:|` row.
fn table_rule(s: &str) -> Option<Vec<Align>> {
    if !s.contains('-') || !s.contains(['|', ':']) {
        return None;
    }
    let one = |r: Range<usize>| {
        let c = s[r].trim();
        let dashes = c.trim_start_matches(':').trim_end_matches(':');
        let ok = !dashes.is_empty() && dashes.bytes().all(|b| b == b'-');
        ok.then(|| match (c.starts_with(':'), c.ends_with(':')) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
        })
    };
    cells(s).into_iter().map(one).collect()
}

/// True when `s` opens an HTML block, as opposed to an address in angle brackets.
fn is_html(s: &str) -> bool {
    const TAGS: &str = " address article aside audio blockquote body br center details dialog dir div \
        dl dt dd fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hr html iframe img \
        legend li link main menu nav ol p picture script section source style summary svg table \
        tbody td tfoot th thead title tr ul video ";
    let Some(rest) = s.strip_prefix('<') else { return false };
    if rest.starts_with("!--") {
        return true;
    }
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
    let name = rest[..end].to_ascii_lowercase();
    let closed = rest[end..].is_empty() || rest[end..].starts_with(['>', '/', ' ', '\t']);
    !name.is_empty() && closed && TAGS.contains(&format!(" {name} "))
}

/// Label and rest of `[label]: rest`.
fn definition(s: &str) -> Option<(&str, &str)> {
    let (label, rest) = s.strip_prefix('[')?.split_once("]:")?;
    (!label.is_empty() && !label.contains(['[', ']'])).then_some((label, rest))
}

/// A quote level that is open, with the lists open inside it.
struct Frame {
    quote: usize,
    /// Column of the marker and of the text of every open list item.
    lists: Vec<(usize, usize)>,
}

#[derive(Clone, Copy)]
enum Open {
    Nothing,
    Text(usize),
    Code { block: usize, mark: (char, usize), indent: usize, level: usize },
    Indented(usize),
    Math { block: usize, level: usize },
    Comment(usize),
    Table(usize),
    Html { block: usize, comment: bool },
}

struct Scan<'a> {
    text: &'a str,
    model: Model,
    frames: Vec<Frame>,
    open: Open,
    /// End of the quote signs on the current line.
    lead: usize,
}

pub fn scan(text: &str, starts: &[usize]) -> Model {
    let mut s = Scan {
        text,
        model: Model { quotes: vec![Quote::default()], ..Default::default() },
        frames: vec![Frame { quote: 0, lists: Vec::new() }],
        open: Open::Nothing,
        lead: 0,
    };
    s.model.lines.reserve(starts.len());
    let (_, body) = md::front_matter(text);
    let front = starts.partition_point(|p| *p < body);
    if front > 0 {
        s.model.blocks.push(Block { kind: BlockKind::Front, lines: 0..front });
    }
    for i in 0..starts.len() {
        let end = starts.get(i + 1).map_or(text.len(), |n| n - 1);
        let end = if text[starts[i]..end].ends_with('\r') { end - 1 } else { end };
        if i < front {
            let role = if i == 0 || i + 1 == front { Role::Front } else { Role::Property };
            s.push(starts[i], end, role, 0, 0, 0);
            continue;
        }
        let next = starts.get(i + 1).map(|n| {
            let end = starts.get(i + 2).map_or(text.len(), |n| n - 1);
            &text[*n..end]
        });
        s.line(i, starts[i], end, next);
    }
    s.model
}

/// Position after up to `max` quote signs, and how many there were.
fn quote_signs(line: &str, max: usize, deep: bool) -> (usize, usize) {
    let (mut pos, mut n) = (0, 0);
    while n < max {
        let (col, len) = indent(&line[pos..]);
        if !line[pos + len..].starts_with('>') || (col > 3 && !(deep && n == 0)) {
            break;
        }
        pos += len + 1;
        if line[pos..].starts_with(' ') {
            pos += 1;
        }
        n += 1;
    }
    (n, pos)
}

impl Scan<'_> {
    fn push(
        &mut self,
        start: usize,
        end: usize,
        role: Role,
        block: usize,
        mark: usize,
        text: usize,
    ) {
        let frame = self.frames.last().expect("the outer frame is never closed");
        self.model.lines.push(Line {
            start,
            end,
            role,
            block,
            quote: frame.quote,
            depth: frame.lists.len().min(255) as u8,
            lead: start + self.lead,
            marker: start + mark,
            content: start + text,
        });
    }

    fn block(&mut self, kind: BlockKind, line: usize) -> usize {
        self.model.blocks.push(Block { kind, lines: line..line + 1 });
        self.model.blocks.len() - 1
    }

    /// Adds `line` to an open block.
    fn extend(&mut self, block: usize, line: usize) -> usize {
        self.model.blocks[block].lines.end = line + 1;
        block
    }

    fn lists(&mut self) -> &mut Vec<(usize, usize)> {
        &mut self.frames.last_mut().expect("the outer frame is never closed").lists
    }

    /// Closes list items that text at column `col` is not part of.
    fn close_lists(&mut self, col: usize) {
        let lists = self.lists();
        while lists.last().is_some_and(|(marker, _)| col < marker + 2) {
            lists.pop();
        }
    }

    /// Opens and closes quotes so that `level` of them are open.
    fn set_level(&mut self, level: usize, line: &str, body: &str, i: usize) {
        while self.frames.len() - 1 > level {
            self.frames.pop();
            self.open = Open::Nothing;
        }
        while self.frames.len() - 1 < level {
            if self.frames.len() == 1 {
                self.close_lists(indent(line).0);
            }
            let outer = self.frames.last().expect("the outer frame is never closed");
            let innermost = self.frames.len() == level;
            let quote = Quote {
                parent: outer.quote,
                base: outer.lists.len().min(255) as u8,
                callout: if innermost { callout(body) } else { None },
                lines: i..i + 1,
            };
            self.model.quotes.push(quote);
            let quote = self.model.quotes.len() - 1;
            self.frames.push(Frame { quote, lists: Vec::new() });
            self.open = Open::Nothing;
        }
        for f in &self.frames[1..] {
            self.model.quotes[f.quote].lines.end = i + 1;
        }
    }

    fn line(&mut self, i: usize, start: usize, end: usize, next: Option<&str>) {
        let text = self.text;
        let line = &text[start..end];

        // Blocks that take every line until they are closed.
        let open = self.open;
        match open {
            Open::Code { block, mark, indent: cols, level } => {
                let (n, pos) = quote_signs(line, level, true);
                if n == level {
                    self.lead = pos;
                    self.set_level(level, line, "", i);
                    let body = line[pos..].trim_start();
                    let closes = md::fence(body).is_some_and(|(c, n)| {
                        c == mark.0 && n >= mark.1 && body[n..].trim().is_empty()
                    });
                    let at = pos + skip_columns(&line[pos..], cols);
                    let block = self.extend(block, i);
                    let role = if closes { Role::Fence } else { Role::Code };
                    self.push(start, end, role, block, at, at);
                    if closes {
                        self.open = Open::Nothing;
                    }
                    return;
                }
                self.open = Open::Nothing;
            }
            Open::Math { block, level } => {
                let (n, pos) = quote_signs(line, level, true);
                if n == level {
                    self.lead = pos;
                    self.set_level(level, line, "", i);
                    let block = self.extend(block, i);
                    self.push(start, end, Role::Math, block, pos, pos);
                    if line.contains("$$") {
                        self.open = Open::Nothing;
                    }
                    return;
                }
                self.open = Open::Nothing;
            }
            Open::Comment(block) => {
                self.lead = 0;
                let block = self.extend(block, i);
                self.push(start, end, Role::Comment, block, 0, 0);
                if line.contains("%%") {
                    self.open = Open::Nothing;
                }
                return;
            }
            _ => {}
        }

        let in_list = !self.frames[0].lists.is_empty();
        let (level, pos) = quote_signs(line, usize::MAX, in_list);
        self.lead = pos;
        let (cols, len) = indent(&line[pos..]);
        let at = pos + len;
        let body = &line[at..];
        let entered = level > self.frames.len() - 1;
        self.set_level(level, line, body, i);

        if body.is_empty() && !matches!(self.open, Open::Html { comment: true, .. }) {
            let block = self.block(BlockKind::Blank, i);
            // Depth is only drawn, so a blank line between items belongs to none of them.
            let lists = std::mem::take(self.lists());
            self.push(start, end, Role::Blank, block, at, at);
            *self.lists() = lists;
            self.open = Open::Nothing;
            return;
        }

        let open = self.open;
        match open {
            Open::Html { block, comment } => {
                let block = self.extend(block, i);
                self.push(start, end, Role::Html, block, at, at);
                if comment && body.contains("-->") {
                    self.open = Open::Nothing;
                }
                return;
            }
            Open::Indented(block) if cols >= 4 => {
                let block = self.extend(block, i);
                let at = pos + skip_columns(&line[pos..], 4);
                self.push(start, end, Role::Code, block, at, at);
                return;
            }
            Open::Table(block) if !self.interrupts(body, cols) => {
                let rule = self.model.blocks[block].lines.len() == 1;
                let role = if rule { Role::TableRule } else { Role::TableRow };
                let block = self.extend(block, i);
                self.push(start, end, role, block, at, at);
                return;
            }
            _ => {}
        }
        let paragraph = match self.open {
            Open::Text(b) => Some(b),
            _ => None,
        };

        if entered && callout(body).is_some() {
            let after = at + body.find(']').map_or(body.len(), |p| p + 1);
            let after = after + usize::from(line[after..].starts_with(['-', '+']));
            let text = after + indent(&line[after..]).1;
            let block = self.block(BlockKind::Text, i);
            self.push(start, end, Role::Callout, block, at, text);
            self.open = Open::Nothing;
            return;
        }

        // Code indented by four spaces, outside lists.
        if cols >= 4
            && paragraph.is_none()
            && self.lists().is_empty()
            && list_marker(body).is_none()
        {
            let block = self.block(BlockKind::Code { lang: String::new() }, i);
            let at = pos + skip_columns(&line[pos..], 4);
            self.push(start, end, Role::Code, block, at, at);
            self.open = Open::Indented(block);
            return;
        }

        if let Some(mark) = md::fence(body) {
            self.close_lists(cols);
            let info = body[mark.1..].trim();
            let lang = info.split([' ', ',', '{']).next().unwrap_or("").to_lowercase();
            let block = self.block(BlockKind::Code { lang }, i);
            self.push(start, end, Role::Fence, block, at, at);
            self.open = Open::Code { block, mark, indent: cols, level };
            return;
        }

        if let Some(rest) = body.strip_prefix("$$") {
            let closed = rest.trim_end().strip_suffix("$$");
            // `$$x$$ and more` is a formula inside a sentence.
            let single = closed.is_some_and(|m| !m.trim().is_empty() && !m.contains("$$"));
            let spans = !rest.contains("$$") && text[end..].contains("$$");
            if single || spans {
                self.close_lists(cols);
                let block = self.block(BlockKind::Math, i);
                self.push(start, end, Role::Math, block, at, at);
                self.open = if single { Open::Nothing } else { Open::Math { block, level } };
                return;
            }
        }

        if body.starts_with("%%") && !body[2..].contains("%%") && text[end..].contains("%%") {
            let block = self.block(BlockKind::Comment, i);
            self.push(start, end, Role::Comment, block, at, at);
            self.open = Open::Comment(block);
            return;
        }

        if let Some(n) = md::heading_level(body).filter(|_| cols < 4 || !self.lists().is_empty()) {
            self.close_lists(cols);
            let after = at + n as usize;
            let after = after + indent(&line[after..]).1;
            let block = self.block(BlockKind::Text, i);
            self.push(start, end, Role::Heading(n), block, at, after);
            self.open = Open::Nothing;
            return;
        }

        // A line under a paragraph turns the paragraph into a heading.
        if let Some(block) = paragraph
            && cols < 4
            && self.lists().is_empty()
        {
            let line = body.trim_end();
            let all = |c: u8| line.bytes().all(|b| b == c);
            let level = if all(b'=') { 1 } else { 2 };
            let first = self.model.blocks[block].lines.start;
            let plain = self.model.lines[first].role == Role::Text;
            // Whoever types a dash and a space begins a list.
            let list = line == "-" && body.len() > 1;
            if plain && !list && (all(b'=') || all(b'-')) {
                for l in self.model.blocks[block].lines.clone() {
                    self.model.lines[l].role = Role::Heading(level);
                }
                let block = self.block(BlockKind::Other, i);
                self.push(start, end, Role::Underline, block, at, at);
                self.open = Open::Nothing;
                return;
            }
        }

        if is_rule(body) {
            self.close_lists(cols);
            let block = self.block(BlockKind::Other, i);
            self.push(start, end, Role::Rule, block, at, at);
            self.open = Open::Nothing;
            return;
        }

        if let Some((width, number)) = list_marker(body) {
            // A sentence may wrap right before a number, so only `1.` starts a list there.
            let wrapped = paragraph.is_some() && self.lists().is_empty();
            if !wrapped || number.is_none_or(|n| n == 1) {
                self.close_lists(cols);
                self.lists().push((cols, cols + width));
                let mut text = at + width;
                text += indent(&line[text..]).1;
                let task = md::task_mark(body).map(|(p, c)| ((at + p) as u32, c));
                if let Some((p, c)) = task {
                    text = p as usize + c.len_utf8() + 1;
                    text += usize::from(line[text..].starts_with([' ', '\t']));
                }
                let block = self.block(BlockKind::Text, i);
                self.push(start, end, Role::Item(Marker { number, task }), block, at, text);
                self.open = Open::Text(block);
                return;
            }
        }

        let columns = |s: &str| cells(s).len();
        if let Some(next) = next.filter(|_| body.contains('|'))
            && let (n, pos) = quote_signs(next, level, in_list)
            && n == level
            && let Some(align) = table_rule(next[pos..].trim())
            && align.len() == columns(body)
        {
            self.close_lists(cols);
            let block = self.block(BlockKind::Table(align), i);
            self.push(start, end, Role::TableHead, block, at, at);
            self.open = Open::Table(block);
            return;
        }

        if is_html(body) && paragraph.is_none() {
            self.close_lists(cols);
            let block = self.block(BlockKind::Html, i);
            self.push(start, end, Role::Html, block, at, at);
            let comment = body.starts_with("<!--");
            let done = comment && body.contains("-->");
            self.open = if done { Open::Nothing } else { Open::Html { block, comment } };
            return;
        }

        if let Some((label, rest)) = definition(body).filter(|_| paragraph.is_none()) {
            let after = line.len() - rest.len();
            let after = after + indent(rest).1;
            if label.starts_with('^') {
                self.close_lists(cols);
                let block = self.block(BlockKind::Text, i);
                self.push(start, end, Role::Footnote, block, at, after);
                self.open = Open::Text(block);
                return;
            }
            let address = rest.split_whitespace().next().unwrap_or("").trim_matches(['<', '>']);
            if !address.is_empty() {
                self.model.refs.insert(label.to_lowercase(), address.to_owned());
                let block = self.block(BlockKind::Other, i);
                self.push(start, end, Role::Definition, block, at, after);
                self.open = Open::Nothing;
                return;
            }
        }

        // Plain text. Its indentation decides which list item it belongs to.
        let depth = self.lists().len();
        self.close_lists(cols);
        let block = match paragraph {
            Some(b) if self.lists().len() == depth => self.extend(b, i),
            _ => self.block(BlockKind::Text, i),
        };
        self.push(start, end, Role::Text, block, at, at);
        self.open = Open::Text(block);
    }

    /// True when `body` starts a block of its own and so ends a table.
    fn interrupts(&self, body: &str, cols: usize) -> bool {
        // The row of dashes belongs to the table, although it can look like other things.
        if matches!(self.open, Open::Table(b) if self.model.blocks[b].lines.len() == 1) {
            return false;
        }
        let list = list_marker(body).is_some() && !body.contains('|');
        list || md::fence(body).is_some()
            || md::heading_level(body).is_some()
            || is_rule(body)
            || is_html(body)
            || cols >= 4 && self.frames.iter().all(|f| f.lists.is_empty())
    }
}

/// Reads `[!kind]` with an optional fold sign.
fn callout(body: &str) -> Option<Callout> {
    let (kind, rest) = body.strip_prefix("[!")?.split_once(']')?;
    let kind = kind.split('|').next().unwrap_or("").trim().to_lowercase();
    if kind.is_empty() {
        return None;
    }
    let fold = match rest.chars().next() {
        Some('-') => Some(false),
        Some('+') => Some(true),
        _ => None,
    };
    Some(Callout { kind, fold })
}

/// Scans text without a prepared line index.
#[cfg(test)]
pub fn model(text: &str) -> Model {
    scan(text, crate::buffer::Buffer::new(text.into()).line_starts())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One word per line: role, list depth and the text after the markers.
    fn outline(text: &str) -> Vec<String> {
        let m = model(text);
        let mut out = Vec::new();
        for l in &m.lines {
            let role = match l.role {
                Role::Item(Marker { number: Some(n), task: None }) => format!("Item{n}"),
                Role::Item(Marker { task: Some((at, c)), .. }) => {
                    assert_eq!(text[l.start + at as usize..].chars().next(), Some(c));
                    format!("Task{c}")
                }
                Role::Item(_) => "Item".into(),
                Role::Heading(n) => format!("H{n}"),
                r => format!("{r:?}"),
            };
            out.push(format!("{role}:{}:{}", l.depth, &text[l.content..l.end]));
        }
        out
    }

    #[test]
    fn headings_lists_and_text() {
        let text = "# One\ntext\nmore\n\n- a\n  - [ ] b\n    rest\n- [x] c\n1. d\n\nend";
        let want = [
            "H1:0:One",
            "Text:0:text",
            "Text:0:more",
            "Blank:0:",
            "Item:1:a",
            "Task :2:b",
            "Text:2:rest",
            "Taskx:1:c",
            "Item1:1:d",
            "Blank:0:",
            "Text:0:end",
        ];
        assert_eq!(outline(text), want);
        let m = model(text);
        assert_eq!(m.lines[1].block, m.lines[2].block);
        assert_eq!(m.lines[5].block, m.lines[6].block);
        assert_ne!(m.lines[4].block, m.lines[5].block);
        let p = m.paragraph(text, 5);
        assert_eq!((p.text.as_str(), p.part(6)), ("b rest", 2..6));
        let rest = text.find("rest").unwrap();
        assert_eq!((p.to_note(2), p.locate(rest + 1), p.locate(0)), (rest, Some(3), None));
    }

    #[test]
    fn list_nesting_accepts_tabs_and_uneven_indents() {
        let want = ["Item:1:a", "Item:2:b", "Item:3:c", "Item:2:d", "Item:1:e"];
        assert_eq!(outline("- a\n\t- b\n\t\t- c\n\t- d\n- e"), want);
        assert_eq!(outline("- a\n   - b\n      - c\n  - d\n - e"), want);
        // Two spaces nest under a number too, although CommonMark asks for three.
        assert_eq!(outline("1. a\n  - b"), ["Item1:1:a", "Item:2:b"]);
        assert_eq!(outline("In\n1986. was"), ["Text:0:In", "Text:0:1986. was"]);
        assert_eq!(
            outline("- a\n\n  still a\n\nnot a")[2..],
            ["Text:1:still a", "Blank:0:", "Text:0:not a"]
        );
    }

    #[test]
    fn code_math_and_comments_swallow_markdown() {
        let text = "```rust\n# no\n\n```\n$$\n- x\n$$\n%%\n# hidden\n%%\n~~~\nopen";
        let want = [
            "Fence:0:```rust",
            "Code:0:# no",
            "Code:0:",
            "Fence:0:```",
            "Math:0:$$",
            "Math:0:- x",
            "Math:0:$$",
            "Comment:0:%%",
            "Comment:0:# hidden",
            "Comment:0:%%",
            "Fence:0:~~~",
            "Code:0:open",
        ];
        assert_eq!(outline(text), want);
        assert_eq!(model(text).blocks[0].kind, BlockKind::Code { lang: "rust".into() });
        // Unclosed markers are ordinary text.
        assert_eq!(outline("$$\nx"), ["Text:0:$$", "Text:0:x"]);
        assert_eq!(outline("%%\nx"), ["Text:0:%%", "Text:0:x"]);
        assert_eq!(outline("$$a$$ b"), ["Text:0:$$a$$ b"]);
    }

    #[test]
    fn code_in_lists_loses_its_indentation() {
        let text = "- a\n  ```\n  x\n    y\n  ```\n- b";
        let want = ["Item:1:a", "Fence:1:```", "Code:1:x", "Code:1:  y", "Fence:1:```", "Item:1:b"];
        assert_eq!(outline(text), want);
        assert_eq!(
            outline("a\n\n    code\n    more"),
            ["Text:0:a", "Blank:0:", "Code:0:code", "Code:0:more"]
        );
    }

    #[test]
    fn quotes_and_callouts_nest() {
        let text = "> [!tip]- Title *x*\n> body\n> > inner\n> - item\nout\n> plain";
        let want = [
            "Callout:0:Title *x*",
            "Text:0:body",
            "Text:0:inner",
            "Item:1:item",
            "Text:0:out",
            "Text:0:plain",
        ];
        assert_eq!(outline(text), want);
        let m = model(text);
        let first = &m.quotes[m.lines[0].quote];
        assert_eq!(first.callout, Some(Callout { kind: "tip".into(), fold: Some(false) }));
        assert_eq!(first.lines, 0..4);
        assert_eq!(m.quotes_of(2).len(), 2);
        assert_eq!((m.quotes_of(3).len(), m.quotes_of(4).len()), (1, 0));
        assert_ne!(m.lines[5].quote, m.lines[0].quote);
        // A quote in a list belongs to its item.
        let m = model("- a\n  > q\n- b");
        assert_eq!(
            (m.quotes[m.lines[1].quote].base, m.lines[1].depth, m.lines[2].depth),
            (1, 0, 1)
        );
    }

    #[test]
    fn tables_need_a_matching_rule() {
        let text = "| a | b |\n|:-:|--:|\n| 1 | x \\| y |\nz\n\n| a |\n|-|-|";
        let want = [
            "TableHead:0:| a | b |",
            "TableRule:0:|:-:|--:|",
            "TableRow:0:| 1 | x \\| y |",
            "TableRow:0:z",
            "Blank:0:",
            "Text:0:| a |",
            "Text:0:|-|-|",
        ];
        let mut got = outline(text);
        let m = model(text);
        assert_eq!(m.blocks[0].kind, BlockKind::Table(vec![Align::Center, Align::Right]));
        got.truncate(want.len());
        assert_eq!(got, want);
        let row = "| 1 | x \\| y |";
        assert_eq!(
            cells(row).into_iter().map(|r| row[r].trim()).collect::<Vec<_>>(),
            ["1", "x \\| y"]
        );
        assert_eq!(cells("a|b"), [0..1, 2..3]);
        assert_eq!(cells("|a||"), [1..2, 3..3]);
    }

    #[test]
    fn underlined_headings_rules_html_and_definitions() {
        let text = "Big\n===\nSmall\n---\n\n---\n* * *\n<div>\nx\n</div>\n\n[a]: https://x.y\n[^1]: note\n<https://x.y>";
        let want = [
            "H1:0:Big",
            "Underline:0:===",
            "H2:0:Small",
            "Underline:0:---",
            "Blank:0:",
            "Rule:0:---",
            "Rule:0:* * *",
            "Html:0:<div>",
            "Html:0:x",
            "Html:0:</div>",
            "Blank:0:",
            "Definition:0:https://x.y",
            "Footnote:0:note",
            "Text:0:<https://x.y>",
        ];
        assert_eq!(outline(text), want);
        assert_eq!(model(text).refs["a"], "https://x.y");
        assert_eq!(outline("- a\n---"), ["Item:1:a", "Rule:0:---"]);
        // A list that begins under a line does not make a heading of it for a moment.
        assert_eq!(outline("a\n- "), ["Text:0:a", "Item:1:"]);
        assert_eq!(outline("a\n-"), ["H2:0:a", "Underline:0:-"]);
    }

    #[test]
    fn front_matter_only_at_the_top() {
        let text = "---\ntags: [a]\n---\n# T";
        assert_eq!(outline(text), ["Front:0:---", "Property:0:tags: [a]", "Front:0:---", "H1:0:T"]);
        assert_eq!(outline("x\n\n---")[2], "Rule:0:---");
    }

    #[test]
    fn sections_cover_what_folding_hides() {
        let m = model("# A\nx\n## B\ny\n\n# C\n- i\n  - j\n    k\n\n  l\n- m");
        assert_eq!(m.section(0), 1..4);
        assert_eq!(m.section(2), 3..4);
        assert_eq!(m.section(6), 7..11);
        assert_eq!(m.section(11), 12..12);
        assert_eq!(m.section(1), 2..2);
        let m = model("- a\n  > q\n- b");
        assert_eq!(m.section(0), 1..2);
    }

    #[test]
    fn every_line_is_covered_exactly_once() {
        let pieces = [
            "# h",
            "- a",
            "  - [ ] b",
            "> q",
            "> [!note] t",
            "```",
            "$$",
            "%%",
            "| a | b |",
            "|-|-|",
            "",
            "text",
            "    code",
            "1. n",
            "---",
            "===",
            "<div>",
            "\t- t",
            "> > d",
            "[^1]: f",
            "\u{17c}",
        ];
        let mut rng = 7u64;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..8 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                text += pieces[(rng % pieces.len() as u64) as usize];
                text += if rng & 64 == 0 { "\r\n" } else { "\n" };
            }
            let m = model(&text);
            assert_eq!(m.lines.len(), text.matches('\n').count() + 1);
            for (i, l) in m.lines.iter().enumerate() {
                let order = [l.start, l.lead, l.marker, l.content, l.end];
                assert!(order.is_sorted(), "{text:?} {l:?}");
                assert!(text.is_char_boundary(l.content));
                assert!(m.blocks[l.block].lines.contains(&i), "{text:?} {i}");
                assert!(l.quote == 0 || m.quotes[l.quote].lines.contains(&i));
                assert!(m.section(i).end <= m.lines.len());
            }
        }
    }
}
