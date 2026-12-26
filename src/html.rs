//! Turns what was copied from web pages and other applications into Markdown.

use crate::{edit::table, mathml};
use htmd::{HtmlToMarkdown, node::Node};
use std::rc::Rc;

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const STRIKE: u8 = 4;
const MARK: u8 = 8;
const UNDER: u8 = 16;
const SUB: u8 = 32;
const SUP: u8 = 64;

/// How each style is written. Of those that begin and end together, the first is the outer one.
const MARKS: [(u8, &str, &str); 7] = [
    (BOLD, "**", "**"),
    (ITALIC, "*", "*"),
    (STRIKE, "~~", "~~"),
    (MARK, "==", "=="),
    (UNDER, "<u>", "</u>"),
    (SUB, "<sub>", "</sub>"),
    (SUP, "<sup>", "</sup>"),
];

/// Elements that say nothing in a note.
const SKIPPED: [&str; 14] = [
    "head", "title", "meta", "link", "script", "style", "noscript", "template", "svg", "button",
    "select", "textarea", "object", "iframe",
];

/// Signs without a width, which would only get in the way when searching.
const HIDDEN: [char; 4] = ['\u{200b}', '\u{ad}', '\u{2060}', '\u{feff}'];

/// Elements that are nested more deeply than this are left out.
const DEPTH: usize = 150;

/// What the elements around a text say about it.
#[derive(Clone, Default, PartialEq)]
struct Style {
    marks: u8,
    link: Option<Rc<str>>,
    /// Line breaks in the source are line breaks in the text.
    lines: bool,
    /// Directly in a list, where a checkbox belongs to a task.
    item: bool,
    /// In a heading, which is bold as it is.
    heading: bool,
    depth: usize,
}

#[derive(Clone, PartialEq)]
enum Piece {
    Text(String),
    /// Finished Markdown.
    Done(String),
    Break,
}

/// A part of a paragraph.
#[derive(Clone)]
struct Run {
    piece: Piece,
    marks: u8,
    link: Option<Rc<str>>,
}

#[derive(PartialEq)]
enum Kind {
    Paragraph,
    /// Lists that follow each other are not separated by an empty line.
    List,
    Code,
    Other,
}

struct Block {
    kind: Kind,
    text: String,
}

#[derive(Default)]
struct Writer {
    blocks: Vec<Block>,
    line: Vec<Run>,
    /// There is more to it than plain paragraphs.
    rich: bool,
}

/// The nodes right in this one.
pub fn below<'a>(n: &Node<'a>) -> Vec<Node<'a>> {
    std::iter::successors(n.first_child(), Node::next_sibling).collect()
}

/// The text of a node and everything in it, as it is.
pub fn text_of(n: &Node, out: &mut String) {
    if let Some(text) = n.text() {
        out.push_str(&text);
    }
    match n.tag_name() {
        Some("br") => out.push('\n'),
        Some(tag) if SKIPPED.contains(&tag) => return,
        _ => {}
    }
    for child in below(n) {
        text_of(&child, out);
    }
}

pub fn attr(n: &Node, name: &str) -> String {
    n.attr(name).map(|v| v.trim().to_owned()).unwrap_or_default()
}

/// A property in the `style` attribute.
fn css(n: &Node, name: &str) -> Option<String> {
    let style = attr(n, "style");
    let mut found = None;
    for part in style.split(';') {
        if let Some((key, value)) = part.split_once(':')
            && key.trim().eq_ignore_ascii_case(name)
        {
            found = Some(value.trim().to_lowercase());
        }
    }
    found
}

fn any<'a>(n: &Node<'a>, tag: &str) -> Option<Node<'a>> {
    n.find(|n| n.tag_name() == Some(tag))
}

fn has_class(n: &Node, part: &str) -> bool {
    attr(n, "class").contains(part)
}

/// The formula behind what a page shows, if this is one.
fn formula(n: &Node, tag: &str) -> Option<String> {
    if tag != "math" && !has_class(n, "katex") && !has_class(n, "mwe-math") {
        return None;
    }
    let tex = |n: &Node| n.tag_name() == Some("annotation") && attr(n, "encoding").contains("tex");
    let mut source = String::new();
    if let Some(a) = n.find(tex) {
        text_of(&a, &mut source);
    }
    let math = n.find(|n| n.tag_name() == Some("math"));
    // Where Wikipedia keeps what was written.
    let page = || {
        let data: serde_json::Value =
            serde_json::from_str(&attr(math.as_ref()?, "data-mw")).ok()?;
        Some(data["body"]["extsrc"].as_str()?.to_owned())
    };
    // Wikipedia wraps every formula in one of these.
    let bare = |s: String| {
        let s = s.trim();
        let s =
            s.strip_prefix("{\\displaystyle").and_then(|s| s.strip_suffix('}')).unwrap_or(s).trim();
        let s = s.strip_prefix("\\textstyle ").unwrap_or(s);
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        // A dollar sign would end the formula.
        (!s.is_empty() && !s.contains('$')).then_some(s)
    };
    let sources = [
        bare(source),
        page().and_then(bare),
        math.as_ref().and_then(|m| bare(attr(m, "alttext"))),
        bare(attr(n, "alt")),
    ];
    let source = sources.into_iter().flatten().next();
    // Pages know commands of their own, but the finished formula can still be described.
    let described = || math.as_ref().and_then(|m| bare(mathml::latex(m)));
    match source {
        Some(s) if crate::math::parses(&s) => Some(s),
        source => described().or(source),
    }
}

/// The language named by a class such as `language-rust`.
fn language(n: &Node) -> Option<String> {
    let class = attr(n, "class");
    class.split_whitespace().find_map(|c| {
        let name =
            ["language-", "lang-", "highlight-source-"].iter().find_map(|p| c.strip_prefix(p))?;
        (!name.is_empty() && name != "none").then(|| name.to_owned())
    })
}

/// Code between as many marks as it needs.
fn code(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let mark = "`".repeat(if longest == 0 { 1 } else { longest + 1 });
    let gap = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    if text.is_empty() { text } else { format!("{mark}{gap}{text}{gap}{mark}") }
}

/// Puts a backslash before symbols that would mean something in Markdown.
pub fn escaped(text: &str, before: Option<char>, after: Option<char>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
    for (i, c) in chars.iter().copied().enumerate() {
        let last = if i == 0 { before } else { Some(chars[i - 1]) };
        let next = chars.get(i + 1).copied().or(if i + 1 == chars.len() { after } else { None });
        let rest = &chars[i + 1..];
        let special = match c {
            '\\' => next.is_some_and(|c| c.is_ascii_punctuation()),
            '`' => true,
            '*' => !(blank(last) && blank(next)),
            // Within a word this is just a letter.
            '_' => !(word(last) && word(next)) && !(blank(last) && blank(next)),
            '~' | '=' | '%' => next == Some(c) && last != Some(c),
            '[' => next == Some('[') || rest.windows(2).any(|w| w == [']', '(']),
            '<' => next.is_some_and(|c| c.is_ascii_alphabetic() || "/!?".contains(c)),
            '&' => {
                let name = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '#');
                let n = name.count();
                n > 0 && rest.get(n) == Some(&';')
            }
            '$' => {
                !blank(next) && rest.contains(&'$')
                    || last.is_some_and(|c| !c.is_whitespace()) && chars[..i].contains(&'$')
            }
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Keeps a line of text from being read as a heading, a list or a rule.
fn guarded(line: &str) -> String {
    let first = line.chars().next().unwrap_or(' ');
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let after = |n: usize| line[n..].starts_with([' ', '\t']) || line.len() == n;
    let rule = line.len() > 2 && line.chars().all(|c| c == first) && "-=*_".contains(first);
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if first == '>'
        || rule
        || "-+".contains(first) && after(1)
        || (1..=6).contains(&hashes) && after(hashes)
    {
        return format!("\\{line}");
    }
    if (1..=9).contains(&digits) && line[digits..].starts_with(['.', ')']) && after(digits + 1) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_owned()
}

/// Brings white space together the way a browser does. What is between two styles belongs to
/// neither of them.
fn collapsed(line: &[Run]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut gap = false;
    let add = |out: &mut Vec<Run>, gap: &mut bool, new: Run| {
        if let Some(last) = out.last().filter(|_| *gap).filter(|r| r.piece != Piece::Break) {
            let link = if last.link == new.link { new.link.clone() } else { None };
            let space = Run { piece: Piece::Text(" ".into()), marks: last.marks & new.marks, link };
            if new.piece != Piece::Break {
                out.push(space);
            }
        }
        *gap = false;
        match (out.last_mut(), &new.piece) {
            (Some(Run { piece: Piece::Text(a), marks, link }), Piece::Text(b))
                if *marks == new.marks && *link == new.link =>
            {
                a.push_str(b);
            }
            _ => out.push(new),
        }
    };
    for run in line {
        let Piece::Text(text) = &run.piece else {
            add(&mut out, &mut gap, run.clone());
            continue;
        };
        let space = |c: char| c.is_whitespace() && c != '\u{200b}';
        gap |= text.starts_with(space);
        let words: Vec<&str> = text.split(space).filter(|w| !w.is_empty()).collect();
        if !words.is_empty() {
            let text = words.join(" ").replace(HIDDEN, "");
            add(&mut out, &mut gap, Run { piece: Piece::Text(text), ..run.clone() });
            gap = text_ends_open(run);
        }
    }
    out
}

fn text_ends_open(run: &Run) -> bool {
    matches!(&run.piece, Piece::Text(t) if t.ends_with(char::is_whitespace))
}

/// Something that is open while the parts of a line are written.
#[derive(Clone, PartialEq)]
enum Open {
    Mark(usize),
    Link(Rc<str>),
}

fn opened(run: &Run) -> Vec<Open> {
    let link = run.link.clone().map(Open::Link);
    let marks = (0..MARKS.len()).filter(|k| run.marks & MARKS[*k].0 != 0).map(Open::Mark);
    link.into_iter().chain(marks).collect()
}

/// An address the way it can stand in a link.
fn address(url: &str) -> String {
    let url = url.replace(' ', "%20");
    let level = |c| url.matches(c).count();
    if level('(') == level(')') && !url.contains(['<', '>']) { url } else { format!("<{url}>") }
}

fn close(out: &mut String, open: &Open, starts: usize) {
    match open {
        Open::Mark(k) => out.push_str(MARKS[*k].2),
        Open::Link(url) if out[starts..] == **url => {}
        Open::Link(url) => {
            out.insert(starts, '[');
            *out += &format!("]({})", address(url));
        }
    }
}

/// Writes a paragraph. Lines in it are separated by line breaks.
fn written(line: &[Run]) -> String {
    let mut runs = collapsed(line);
    while runs.last().is_some_and(|r| r.piece == Piece::Break) {
        runs.pop();
    }
    let mut out = String::new();
    // What is open, and where its text begins.
    let mut open: Vec<(Open, usize)> = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let wanted = opened(run);
        let keep = open.iter().take_while(|o| wanted.contains(&o.0)).count();
        for (o, starts) in open.drain(keep..).rev() {
            close(&mut out, &o, starts);
        }
        let mut new: Vec<Open> =
            wanted.into_iter().filter(|w| open.iter().all(|o| o.0 != *w)).collect();
        // What goes on for longer has to be around the rest.
        let lasts = |o: &Open| runs[i..].iter().take_while(|r| opened(r).contains(o)).count();
        new.sort_by_key(|o| std::cmp::Reverse(lasts(o)));
        for o in new {
            if let Open::Mark(k) = o {
                out.push_str(MARKS[k].1);
            }
            open.push((o, out.len()));
        }
        match &run.piece {
            Piece::Break => out.push('\n'),
            Piece::Done(text) => {
                // Between two formulas, two dollar signs would mean something else.
                if out.ends_with('$') && text.starts_with('$') {
                    out.push(' ');
                }
                out.push_str(text);
            }
            Piece::Text(text) => {
                let after = match runs.get(i + 1).map(|r| &r.piece) {
                    Some(Piece::Text(t)) => t.chars().next(),
                    _ => None,
                };
                // An address is a link by itself, and symbols in it are a part of it.
                let plain = run.link.as_deref() == Some(text.as_str());
                let text =
                    if plain { text.clone() } else { escaped(text, out.chars().last(), after) };
                let begins = out.is_empty() || out.ends_with('\n');
                out.push_str(&if begins { guarded(&text) } else { text });
            }
        }
    }
    for (o, starts) in open.into_iter().rev() {
        close(&mut out, &o, starts);
    }
    out.trim().to_owned()
}

/// Puts a text behind a mark, with all other lines below its beginning.
fn hung(mark: &str, text: &str) -> String {
    let indent = " ".repeat(mark.len());
    let mut out = String::from(mark);
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(if line.is_empty() { "" } else { &indent });
        }
        out.push_str(line);
    }
    out
}

impl Writer {
    fn within(n: &Node, style: &Style) -> Self {
        let mut w = Self::default();
        w.children(n, style);
        w.flush();
        w
    }

    /// Finishes the paragraph.
    fn flush(&mut self) {
        let line = std::mem::take(&mut self.line);
        // Two line breaks are what many pages have between paragraphs.
        let mut from = 0;
        let is_break = |r: &Run| r.piece == Piece::Break;
        let blank = |r: &Run| matches!(&r.piece, Piece::Text(t) if t.trim().is_empty());
        for i in 0..=line.len() {
            let double = i < line.len() && is_break(&line[i]) && {
                let next = line[i + 1..].iter().find(|r| !blank(r));
                next.is_some_and(is_break)
            };
            if double || i == line.len() {
                let text = written(&line[from..i]);
                if !text.is_empty() {
                    self.blocks.push(Block { kind: Kind::Paragraph, text });
                }
                from = i;
            }
        }
    }

    fn block(&mut self, kind: Kind, text: String) {
        self.flush();
        self.rich = true;
        self.blocks.push(Block { kind, text });
    }

    fn push(&mut self, piece: Piece, style: &Style) {
        let run = Run { piece, marks: style.marks, link: style.link.clone() };
        self.line.push(run);
    }

    fn text(self) -> String {
        let mut out = String::new();
        let mut before = None;
        for b in self.blocks {
            if let Some(before) = before {
                let tight = before == Kind::List && b.kind == Kind::List;
                out.push_str(if tight { "\n" } else { "\n\n" });
            }
            out.push_str(&b.text);
            before = Some(b.kind);
        }
        out
    }

    /// Everything in one line, such as a heading or a cell.
    fn flat(self, break_as: &str) -> String {
        let texts: Vec<String> = self.blocks.into_iter().map(|b| b.text).collect();
        let lines = texts.iter().flat_map(|t| t.lines()).map(str::trim);
        lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join(break_as)
    }

    fn children(&mut self, n: &Node, style: &Style) {
        for child in below(n) {
            self.node(&child, style);
        }
    }

    fn node(&mut self, n: &Node, style: &Style) {
        if let Some(text) = n.text() {
            let mut rows = text.split('\n');
            if style.lines {
                self.push(Piece::Text(rows.next().unwrap_or("").to_owned()), style);
                for row in rows {
                    self.push(Piece::Break, style);
                    self.push(Piece::Text(row.to_owned()), style);
                }
            } else {
                self.push(Piece::Text(text.to_string()), style);
            }
            return;
        }
        let tag = n.tag_name().unwrap_or("");
        let hidden = attr(n, "aria-hidden") == "true"
            || css(n, "display").as_deref() == Some("none")
            // The sign in front of a list item in Word.
            || css(n, "mso-list").as_deref() == Some("ignore");
        if SKIPPED.contains(&tag) || hidden || style.depth > DEPTH {
            return;
        }
        let mut style = style.clone();
        style.depth += 1;
        if !tag.is_empty() {
            self.element(n, tag, style);
        } else {
            self.children(n, &style);
        }
    }

    fn element(&mut self, n: &Node, tag: &str, mut style: Style) {
        if let Some(source) = formula(n, tag) {
            self.rich = true;
            let block = any(n, "math")
                .is_some_and(|m| attr(&m, "display") == "block" || has_class(&m, "element-block"));
            if block || has_class(n, "display") {
                return self.block(Kind::Other, format!("$$\n{source}\n$$"));
            }
            return self.push(Piece::Done(format!("${source}$")), &style);
        }
        style.marks = marks(n, tag, style.marks);
        if style.heading {
            style.marks &= !BOLD;
        }
        if let Some(space) = css(n, "white-space-collapse").or_else(|| css(n, "white-space")) {
            style.lines = space.contains("pre") || space == "break-spaces";
        }
        let in_item = std::mem::take(&mut style.item);
        match tag {
            "p" if css(n, "mso-list").is_some_and(|l| l != "ignore") => self.word_item(n, &style),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                (style.heading, style.marks) = (true, style.marks & !BOLD);
                // Many headings link to themselves.
                let own = any(n, "a").is_some_and(|a| {
                    let (mut inner, mut outer) = (String::new(), String::new());
                    text_of(&a, &mut inner);
                    text_of(n, &mut outer);
                    attr(&a, "href").contains('#') && inner.trim() == outer.trim()
                });
                let mut w = Self::within(n, &style);
                if own {
                    let mut text = String::new();
                    text_of(n, &mut text);
                    let run = Run { piece: Piece::Text(text), marks: 0, link: None };
                    w = Self { line: vec![run], ..Self::default() };
                    w.flush();
                }
                let text = w.flat(" ");
                if !text.is_empty() {
                    let level = usize::from(tag.as_bytes()[1] - b'0');
                    self.block(Kind::Other, format!("{} {text}", "#".repeat(level)));
                }
            }
            "ul" | "ol" | "menu" => {
                style.lines = false;
                self.list(n, tag == "ol", &style);
            }
            "blockquote" => {
                let w = Self::within(n, &style);
                let text = w.text();
                if !text.is_empty() {
                    let quoted = text.lines().map(|l| format!("> {l}").trim_end().to_owned());
                    self.block(Kind::Other, quoted.collect::<Vec<_>>().join("\n"));
                }
            }
            "pre" => {
                let inner = any(n, "code");
                let mut text = String::new();
                text_of(inner.as_ref().unwrap_or(n), &mut text);
                let text = text.replace('\u{a0}', " ");
                let text = text.trim_end().trim_start_matches(['\n', '\r']);
                let parent = n.parent();
                let named = inner.iter().chain([n]).chain(&parent).find_map(language);
                let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
                let fence = "`".repeat(longest.max(2) + 1);
                if !text.is_empty() {
                    let name = named.unwrap_or_default();
                    self.block(Kind::Code, format!("{fence}{name}\n{text}\n{fence}"));
                }
            }
            "hr" => self.block(Kind::Other, "---".to_owned()),
            "table" => self.table(n, &style),
            "br" => self.push(Piece::Break, &style),
            "img" => self.image(n, &style),
            "input" if in_item && attr(n, "type") == "checkbox" => {
                let done = n.attr("checked").is_some();
                self.push(Piece::Done(if done { "[x]" } else { "[ ]" }.to_owned()), &style);
                self.push(Piece::Text(" ".to_owned()), &style);
            }
            "code" | "tt" | "samp" | "kbd" => {
                let mut text = String::new();
                text_of(n, &mut text);
                let key = tag == "kbd" && text.trim().chars().count() < 16;
                let text = if key { format!("<kbd>{}</kbd>", text.trim()) } else { code(&text) };
                self.gap(n, &style, true);
                self.push(Piece::Done(text), &style);
                self.gap(n, &style, false);
                self.rich = true;
            }
            "a" => {
                let url = attr(n, "href");
                let known =
                    ["http://", "https://", "mailto:", "tel:", "obsidian:", "file:", "ftp:"];
                if known.iter().any(|k| url.starts_with(k)) {
                    style.link = Some(url.as_str().into());
                    let mut text = String::new();
                    text_of(n, &mut text);
                    self.rich |= !text.trim().is_empty() && text.trim() != url;
                }
                self.children(n, &style);
            }
            // References of Wikipedia lead back to the page, and its links for editing are no text.
            "sup" if has_class(n, "reference") => {}
            "span" if has_class(n, "mw-editsection") => {}
            _ if INLINE.contains(&tag) => {
                style.item = in_item;
                self.children(n, &style);
                self.rich |= style.marks != 0;
            }
            _ => {
                style.item = in_item;
                self.flush();
                self.children(n, &style);
                self.flush();
                self.rich |= style.marks != 0;
            }
        }
    }

    /// White space at the edge of an element that is written in one piece.
    fn gap(&mut self, n: &Node, style: &Style, before: bool) {
        let mut text = String::new();
        text_of(n, &mut text);
        let space = char::is_whitespace;
        if if before { text.starts_with(space) } else { text.ends_with(space) } {
            self.push(Piece::Text(" ".to_owned()), style);
        }
    }

    fn list(&mut self, n: &Node, ordered: bool, style: &Style) {
        let mut number = attr(n, "start").parse().unwrap_or(1);
        let mut items: Vec<(String, usize)> = Vec::new();
        for child in below(n) {
            let tag = child.tag_name().unwrap_or("");
            if tag.is_empty() || SKIPPED.contains(&tag) {
                continue;
            }
            let mut inner = style.clone();
            (inner.item, inner.depth) = (true, style.depth + 1);
            if inner.depth > DEPTH {
                continue;
            }
            if tag == "ul" || tag == "ol" {
                // A list right in another belongs to the item before it.
                let mut w = Self::default();
                w.list(&child, tag == "ol", &inner);
                let text = w.text();
                match items.last_mut() {
                    Some((last, width)) => {
                        let indent = " ".repeat(*width);
                        for line in text.lines() {
                            *last += &format!("\n{indent}{line}");
                        }
                    }
                    None => items.push((text, 0)),
                }
                continue;
            }
            let w = Self::within(&child, &inner);
            let mark = if ordered { format!("{number}. ") } else { "- ".to_owned() };
            number += 1;
            let mut mark_and_box = mark.clone();
            if attr(&child, "role") == "checkbox" {
                let done = attr(&child, "aria-checked") == "true";
                mark_and_box += if done { "[x] " } else { "[ ] " };
            }
            let mut text = String::new();
            for b in w.blocks {
                if !text.is_empty() {
                    text.push_str(if b.kind == Kind::List { "\n" } else { "\n\n" });
                }
                text += &b.text;
            }
            if text.is_empty() {
                continue;
            }
            let hung = hung(&mark, &text);
            items.push((format!("{mark_and_box}{}", &hung[mark.len()..]), mark.len()));
        }
        if !items.is_empty() {
            let texts: Vec<String> = items.into_iter().map(|i| i.0).collect();
            self.block(Kind::List, texts.join("\n"));
        }
    }

    /// A list item of Word, which is a paragraph that says how deep in a list it is.
    fn word_item(&mut self, n: &Node, style: &Style) {
        let place = css(n, "mso-list").unwrap_or_default();
        let level = place.split("level").nth(1).and_then(|l| l.chars().next()?.to_digit(10));
        let mark = n.find(|n| css(n, "mso-list").as_deref() == Some("ignore"));
        let mut label = String::new();
        if let Some(mark) = &mark {
            text_of(mark, &mut label);
        }
        let digits: String = label.trim().chars().take_while(char::is_ascii_digit).collect();
        let sign = if digits.is_empty() { "- ".to_owned() } else { format!("{digits}. ") };
        let text = Self::within(n, style).flat(" ");
        let indent = "    ".repeat(level.unwrap_or(1).saturating_sub(1) as usize);
        self.block(Kind::List, format!("{indent}{sign}{text}"));
    }

    fn table(&mut self, n: &Node, style: &Style) {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut layout = false;
        let mut todo = vec![n.clone()];
        while let Some(at) = todo.pop() {
            let mut inner = Vec::new();
            for child in below(&at) {
                match child.tag_name() {
                    Some("thead" | "tbody" | "tfoot") => inner.push(child.clone()),
                    Some("tr") => {
                        let mut row = Vec::new();
                        for cell in below(&child) {
                            if !matches!(cell.tag_name(), Some("td" | "th")) {
                                continue;
                            }
                            let mut style = style.clone();
                            style.depth += 1;
                            style.heading = cell.tag_name() == Some("th");
                            style.marks = marks(&cell, "", style.marks);
                            if style.heading {
                                style.marks &= !BOLD;
                            }
                            let w = Self::within(&cell, &style);
                            layout |= w.blocks.iter().any(|b| b.kind != Kind::Paragraph);
                            row.push(w.flat("<br>").replace('|', "\\|"));
                            let wide = attr(&cell, "colspan").parse().unwrap_or(1).clamp(1, 50);
                            row.extend(vec![String::new(); wide - 1]);
                        }
                        rows.push(row);
                    }
                    _ => {}
                }
            }
            // The parts are read in their order.
            todo.extend(inner.into_iter().rev());
        }
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        if layout || wide < 2 {
            // It only arranges what is in it.
            self.flush();
            for row in rows_of(n) {
                self.children(&row, style);
                self.flush();
            }
            return;
        }
        rows.iter_mut().for_each(|r| r.resize(wide, String::new()));
        self.block(Kind::Other, table::written_rows(rows));
    }

    fn image(&mut self, n: &Node, style: &Style) {
        let (src, alt) = (attr(n, "src"), attr(n, "alt"));
        let tiny =
            |name| attr(n, name).trim_end_matches("px").parse::<f32>().is_ok_and(|x| x < 3.0);
        if !alt.is_empty() && alt.chars().count() < 9 && alt.chars().all(|c| !c.is_ascii()) {
            // An emoji that is drawn as a picture.
            return self.push(Piece::Text(alt), style);
        }
        if !src.starts_with("http") || tiny("width") || tiny("height") {
            return;
        }
        let alt = alt.replace(['[', ']', '|', '\n'], " ");
        let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
        self.rich = true;
        self.push(Piece::Done(format!("![{alt}]({})", address(&src))), style);
    }
}

/// Elements within a line. All others begin a new paragraph.
const INLINE: [&str; 33] = [
    "span", "b", "strong", "i", "em", "u", "ins", "s", "strike", "del", "mark", "sub", "sup",
    "small", "big", "font", "abbr", "cite", "dfn", "q", "time", "var", "label", "bdi", "bdo",
    "data", "wbr", "o:p", "g-emoji", "picture", "source", "acronym", "input",
];

/// The cells of a table that is only there for the layout, row by row.
fn rows_of<'a>(n: &Node<'a>) -> Vec<Node<'a>> {
    let mut found = Vec::new();
    for c in below(n) {
        match c.tag_name() {
            Some("thead" | "tbody" | "tfoot" | "tr") => found.extend(rows_of(&c)),
            Some("td" | "th" | "caption") => found.push(c.clone()),
            _ => {}
        }
    }
    found
}

/// Which marks a text in an element gets, by its name and by how it looks.
fn marks(n: &Node, tag: &str, before: u8) -> u8 {
    let mut marks = before
        | match tag {
            "b" | "strong" => BOLD,
            "i" | "em" | "cite" | "dfn" | "var" => ITALIC,
            "s" | "strike" | "del" => STRIKE,
            "mark" => MARK,
            "u" | "ins" => UNDER,
            "sub" => SUB,
            "sup" => SUP,
            _ => 0,
        };
    match css(n, "font-weight").as_deref() {
        Some("bold" | "bolder" | "700" | "800" | "900") => marks |= BOLD,
        Some("normal" | "lighter" | "100" | "200" | "300" | "400") => marks &= !BOLD,
        _ => {}
    }
    match css(n, "font-style").as_deref() {
        Some("italic" | "oblique") => marks |= ITALIC,
        Some("normal") if tag != "em" => marks &= !ITALIC,
        _ => {}
    }
    let line = css(n, "text-decoration-line").or_else(|| css(n, "text-decoration"));
    if line.is_some_and(|l| l.contains("line-through")) {
        marks |= STRIKE;
    }
    match css(n, "vertical-align").as_deref() {
        Some("super") => marks |= SUP,
        Some("sub") => marks |= SUB,
        _ => {}
    }
    marks
}

/// Code editors describe how code looks, which would only be in the way.
fn is_editor(n: &Node) -> bool {
    let fixed = |n: &Node| {
        css(n, "font-family").is_some_and(|f| f.contains("mono") || f.contains("consolas"))
            && css(n, "white-space").is_some_and(|w| w.starts_with("pre"))
    };
    any(n, "div").is_some_and(|d| fixed(&d)) && any(n, "code").is_none()
}

/// Whether both are about the same text. A page can also leave something else in the clipboard.
pub fn same_text(html: &str, text: &str) -> bool {
    let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let Ok(tree) = HtmlToMarkdown::new().html_to_tree(html) else { return false };
    let mut all = String::new();
    text_of(&tree.root(), &mut all);
    let text: String = letters(text).chars().take(40).collect();
    !text.is_empty() && letters(&all).contains(&text)
}

/// The Markdown for a piece of HTML, or nothing if it has no formatting to speak of.
pub fn to_markdown(html: &str) -> Option<String> {
    let tree = HtmlToMarkdown::new().html_to_tree(html).ok()?;
    let root = tree.root();
    if is_editor(&root) {
        return None;
    }
    let w = Writer::within(&root, &Style::default());
    let line = matches!(&w.blocks[..], [b] if b.kind == Kind::Code && b.text.lines().count() < 4);
    if !w.rich || line {
        return None;
    }
    Some(w.text()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(html: &str) -> String {
        to_markdown(html).unwrap_or_else(|| "-".to_owned())
    }

    #[test]
    fn text_keeps_its_formatting() {
        assert_eq!(
            md("<p>Some <b>bold</b> and <em>italic</em> text.</p>"),
            "Some **bold** and *italic* text."
        );
        assert_eq!(md("<b>a </b><i>b</i>"), "**a** *b*");
        assert_eq!(md("<b>a <i>b</i></b> c"), "**a *b*** c");
        assert_eq!(md("<i>a <b>b</b></i> c"), "*a **b*** c");
        assert_eq!(md("<b>one</b><b> two</b>"), "**one two**");
        assert_eq!(md("<del>a</del> <mark>b</mark> x<sup>2</sup>"), "~~a~~ ==b== x<sup>2</sup>");
        assert_eq!(
            md("press <kbd>Ctrl</kbd> and <code>let `x`</code>"),
            "press <kbd>Ctrl</kbd> and `` let `x` ``"
        );
        assert_eq!(md("<b>a<br>b</b>"), "**a\nb**");
        assert_eq!(md("<b>a</b><br><br>b"), "**a**\n\nb");
        assert_eq!(md("<p>nothing   special</p><p>here</p>"), "-");
    }

    #[test]
    fn links_and_pictures() {
        assert_eq!(
            md("see <a href='https://a.b/c'>this <b>page</b></a>."),
            "see [this **page**](https://a.b/c)."
        );
        assert_eq!(md("<b>x</b> <a href='https://a.b/c'>https://a.b/c</a>"), "**x** https://a.b/c");
        assert_eq!(md("<a href='https://a.b/c'>https://a.b/c</a>"), "-");
        assert_eq!(
            md("<a href='/c'>rel</a> <a href='https://x.y/a_(b'>z</a>"),
            "rel [z](<https://x.y/a_(b>)"
        );
        assert_eq!(
            md("<img src='https://a.b/c d.png' alt='A [b]'>"),
            "![A b](https://a.b/c%20d.png)"
        );
        assert_eq!(
            md("<b>hi</b> <img alt='\u{1f600}' src='https://a.b/x.svg'>"),
            "**hi** \u{1f600}"
        );
        assert_eq!(md("<h2><a href='https://a.b/#x'>Title</a></h2>"), "## Title");
        assert_eq!(md("<a href='https://a.b/'><h3>Card</h3></a>"), "### [Card](https://a.b/)");
    }

    #[test]
    fn lists_quotes_and_code() {
        assert_eq!(
            md(
                "<ul>\n <li>One</li>\n <li><p>Two</p><ol start=3><li>a</li><li>b</li></ol></li>\n</ul>"
            ),
            "- One\n- Two\n  3. a\n  4. b"
        );
        assert_eq!(md("<ul><li>a</li><ul><li>b</li></ul></ul>"), "- a\n  - b");
        assert_eq!(
            md(
                "<ul><li><input type=checkbox checked> done</li><li><label><input type=checkbox>open</label></li></ul>"
            ),
            "- [x] done\n- [ ] open"
        );
        assert_eq!(
            md("<ul><li role=checkbox aria-checked=true><span>x</span></li></ul>"),
            "- [x] x"
        );
        assert_eq!(md("<ul><li><p>a</p><p>b</p></li><li>c</li></ul>"), "- a\n\n  b\n- c");
        assert_eq!(md("<blockquote><p>a</p><p>b</p></blockquote>"), "> a\n>\n> b");
        assert_eq!(
            md(
                "<div class='highlight-source-rust'><pre><span>fn</span> main() {\n    x\n}\n</pre></div>"
            ),
            "```rust\nfn main() {\n    x\n}\n```"
        );
        assert_eq!(
            md("<pre><code class='language-sh'>ls</code></pre>"),
            "-",
            "one line is better plain"
        );
        assert_eq!(md("<h1>A <b>B</b></h1><hr>text"), "# A B\n\n---\n\ntext");
    }

    #[test]
    fn tables() {
        let html = "<table><thead><tr><th><b>A</b></th><th>B</th></tr></thead>\
                    <tbody><tr><td>1 | 2</td><td><a href='https://a.b'>x</a><br>y</td></tr></tbody></table>";
        assert_eq!(
            md(html),
            "| A      | B                       |\n| ------ | ----------------------- |\n| 1 \\| 2 | [x](https://a.b)<br>y |"
                .replace("B                       |", "B                     |")
                .replace("| ----------------------- |", "| --------------------- |")
        );
        let layout = "<table><tr><td><h2>T</h2><p>a</p></td><td>b</td></tr></table>";
        assert_eq!(md(layout), "## T\n\na\n\nb");
    }

    #[test]
    fn symbols_stay_symbols() {
        let text =
            |s: &str| md(&format!("<b>x</b> {s}")).strip_prefix("**x** ").unwrap().to_owned();
        assert_eq!(text("snake_case 2 * 3 a & b [1] C#"), "snake_case 2 * 3 a & b [1] C#");
        assert_eq!(text("_a_ *b* `c`"), "\\_a\\_ \\*b\\* \\`c\\`");
        assert_eq!(text("&lt;div&gt; 1 &lt; 2 [a](b) &amp;amp;"), "\\<div> 1 < 2 \\[a](b) \\&amp;");
        assert_eq!(text("$5 or 5$"), "\\$5 or 5\\$");
        assert_eq!(text("only $5"), "only $5");
        assert_eq!(
            md("<p># a</p><p>1. b</p><p>- c</p><p>#d</p><b>e</b>"),
            "\\# a\n\n1\\. b\n\n\\- c\n\n#d\n\n**e**"
        );
    }

    #[test]
    fn formulas_are_written_in_latex() {
        let katex = "so <span class='katex'><span class='katex-mathml'><math><semantics><mrow><mi>E</mi></mrow>\
                     <annotation encoding='application/x-tex'>E = mc^2</annotation></semantics></math></span>\
                     <span class='katex-html' aria-hidden='true'>E=mc2</span></span>.";
        assert_eq!(md(katex), "so $E = mc^2$.");
        let wiki = "<img class='mwe-math-fallback-image-inline' alt='{\\displaystyle a_{1}}' src='https://w.org/x.svg'> holds";
        assert_eq!(md(wiki), "$a_{1}$ holds");
        let display = "<span class='katex-display'><span class='katex'><math><annotation encoding='application/x-tex'>x</annotation></math></span></span>";
        assert_eq!(md(display), "$$\nx\n$$");
    }

    #[test]
    fn office_programs_and_editors() {
        let docs = "<b style='font-weight:normal;' id='docs-internal-guid-1'><p dir='ltr'>\
                    <span style='font-weight:700'>Bold</span><span style='font-weight:400'> text</span></p></b>";
        assert_eq!(md(docs), "**Bold** text");
        let word = "<p class=MsoListParagraph style='mso-list:l0 level1 lfo1'><span style='mso-list:Ignore'>\u{b7}&nbsp; </span>One<o:p></o:p></p>\
                    <p class=MsoListParagraph style='mso-list:l0 level2 lfo1'><span style='mso-list:Ignore'>1.&nbsp; </span>Two</p>";
        assert_eq!(md(word), "- One\n    1. Two");
        let code = "<meta charset='utf-8'><div style=\"font-family: 'Fira Code', monospace; white-space: pre;\"><div><span style='font-weight: bold'>fn</span> x</div></div>";
        assert_eq!(md(code), "-");
        let tweet =
            "<span style='white-space: pre-wrap'>a\nb <a href='https://t.co/x'>c</a></span>";
        assert_eq!(md(tweet), "a\nb [c](https://t.co/x)");
        assert!(same_text("<p>One <b>two</b></p>", "One two"));
        assert!(!same_text("<p>One <b>two</b></p>", "Other"));
    }

    #[test]
    fn deep_nesting_is_no_problem() {
        let html = "<div>".repeat(3000) + "x" + &"<ul><li>".repeat(3000) + "<b>y</b>";
        let _ = to_markdown(&html);
        assert_eq!(md(&("<span>".repeat(50) + "<b>y</b>")), "**y**");
    }
}
