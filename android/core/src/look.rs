//! How a note looks while it is written: formatting is shown, and Markdown symbols only appear
//! next to the cursor. The text itself stays as it is, so the keyboard always sees the source.

use crate::edit::Doc;
use crate::edit::blocks::{Line, Model, Role};
use crate::edit::inline::{self, Elem, Kind};
use crate::edit::shown::{self, FAINT, Style};
use crate::md::Dest;
use std::ops::Range;

/// Takes no place, because the cursor is somewhere else.
pub const HIDDEN: Style = 1 << 20;
/// Something that a picture stands for.
pub const IMAGE: Style = 1 << 21;
pub const BULLET: Style = 1 << 22;
pub const OPEN_BOX: Style = 1 << 23;
pub const DONE_BOX: Style = 1 << 24;

/// Java counts in halves of UTF-16, and Rust in bytes. This knows one for every other.
pub struct Units(Vec<u32>);

impl Units {
    pub fn new(text: &str) -> Self {
        let mut all = Vec::with_capacity(text.len() + 1);
        let mut at = 0;
        for c in text.chars() {
            all.extend(std::iter::repeat_n(at, c.len_utf8()));
            at += c.len_utf16() as u32;
        }
        all.push(at);
        Self(all)
    }

    pub fn of(&self, byte: usize) -> i32 {
        self.0[byte.min(self.0.len() - 1)] as i32
    }

    /// The byte that a character begins with.
    pub fn byte(&self, unit: usize) -> usize {
        self.0.partition_point(|u| (*u as usize) < unit).min(self.0.len() - 1)
    }
}

fn kind(role: Role) -> i32 {
    match role {
        Role::Blank | Role::Text | Role::Footnote => 0,
        Role::Heading(level) => i32::from(level),
        Role::Item(m) if m.done() => 12,
        Role::Item(m) if m.task.is_some() => 11,
        Role::Item(_) => 10,
        Role::Fence => 21,
        Role::Code | Role::Math => 20,
        Role::Front => 31,
        Role::Property => 30,
        Role::Rule => 40,
        Role::TableHead => 51,
        Role::TableRule => 52,
        Role::TableRow => 50,
        Role::Underline | Role::Comment | Role::Html | Role::Definition => 60,
        Role::Callout => 70,
    }
}

type Run = (Range<usize>, Style);

fn touches(range: &Range<usize>, cursor: &Option<Range<usize>>) -> bool {
    cursor.as_ref().is_some_and(|c| c.start <= range.end && range.start <= c.end)
}

/// Adds how an element looks. All its positions are those in the note.
fn add(e: &Elem, open: bool, out: &mut Vec<Run>) {
    let style = shown::style(&e.kind);
    if matches!(e.kind, Kind::Image { .. }) {
        out.push((e.range.clone(), if open { FAINT } else { IMAGE }));
        return;
    }
    let symbols = if open { FAINT } else { HIDDEN };
    for part in [e.range.start..e.inner.start, e.inner.end..e.range.end] {
        // The name of an HTML entity says nothing without its symbols.
        if !part.is_empty() && !matches!(e.kind, Kind::Entity | Kind::Break) {
            out.push((part, symbols));
        }
    }
    if style != 0 && !e.inner.is_empty() {
        out.push((e.inner.clone(), style));
    }
}

fn marks(text: &str, line: &Line, open: bool, out: &mut Vec<Run>) {
    let symbols = if open { FAINT } else { HIDDEN };
    if line.lead > line.start {
        out.push((line.start..line.lead, symbols));
    }
    match line.role {
        Role::Heading(_) | Role::Callout => out.push((line.marker..line.content, symbols)),
        Role::Item(m) => {
            // Lists are moved in by their depth instead.
            if line.marker > line.lead {
                out.push((line.lead..line.marker, HIDDEN));
            }
            let sign = text[line.marker..line.content].trim_end().len();
            let sign = line.marker..line.marker + sign;
            match (m.task, m.number) {
                (Some(_), _) => out.push((sign, if m.done() { DONE_BOX } else { OPEN_BOX })),
                (None, None) => out.push((sign, BULLET)),
                (None, Some(_)) => out.push((sign, FAINT)),
            }
        }
        Role::Fence | Role::Underline | Role::TableRule | Role::Definition => {
            out.push((line.start..line.end, FAINT));
        }
        _ => {}
    }
}

/// Elements of the paragraph at a line, with their positions in the note.
fn elements(text: &str, model: &Model, line: usize) -> Vec<Elem> {
    let p = model.paragraph(text, line);
    let mut elems = inline::parse(&p.text, &model.refs);
    for e in &mut elems {
        let place = |r: &Range<usize>| {
            let start = p.to_note(r.start);
            start..p.to_note(r.end).max(start)
        };
        (e.range, e.inner) = (place(&e.range), place(&e.inner));
    }
    elems
}

/// Describes every line: where it starts and ends, its kind, how deep it is in lists and in
/// quotes, how many styles there are in it, and for each its start, its end and its flags.
pub fn lines(text: &str, cursor: Option<(usize, usize)>) -> Vec<i32> {
    let units = Units::new(text);
    let cursor = cursor.map(|(a, b)| units.byte(a.min(b))..units.byte(a.max(b)));
    let doc = Doc::new(text.to_owned());
    let model = doc.model();
    let mut runs: Vec<Vec<Run>> = vec![Vec::new(); model.lines.len()];
    let mut next = 0;
    for (i, line) in model.lines.iter().enumerate() {
        marks(text, line, touches(&line.range(), &cursor), &mut runs[i]);
        if i < next || !line.inline() {
            continue;
        }
        next = model.span(i).end.max(i + 1);
        let mut all = Vec::new();
        for e in elements(text, model, i) {
            add(&e, touches(&e.range, &cursor), &mut all);
        }
        // What goes on over several lines is a part of each of them.
        for (range, style) in all {
            let (from, to) = (model.line_of(range.start), model.line_of(range.end));
            for n in from..=to {
                let l = &model.lines[n];
                let part = range.start.max(l.content)..range.end.min(l.end);
                if !part.is_empty() {
                    runs[n].push((part, style));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (line, runs) in model.lines.iter().zip(runs) {
        let quotes = if line.quote == 0 { 0 } else { depth(model, line.quote) };
        let kind = kind(line.role);
        out.extend([units.of(line.start), units.of(line.end), kind]);
        out.extend([i32::from(line.depth), quotes, runs.len() as i32]);
        for (r, style) in runs {
            out.extend([units.of(r.start), units.of(r.end), style as i32]);
        }
    }
    out
}

fn depth(model: &Model, mut quote: usize) -> i32 {
    let mut n = 0;
    while quote != 0 {
        n += 1;
        quote = model.quotes[quote].parent;
    }
    n
}

/// What is at a place.
#[derive(Debug, PartialEq)]
pub enum Thing {
    /// The box of a task, and where its line begins.
    Box(usize),
    Link(Dest),
    Picture(Dest),
}

pub fn thing(text: &str, at: usize) -> Option<Thing> {
    let doc = Doc::new(text.to_owned());
    let model = doc.model();
    let i = model.line_of(at);
    let line = &model.lines[i];
    if let Role::Item(m) = line.role
        && m.task.is_some()
        && (line.marker..line.content).contains(&at)
    {
        return Some(Thing::Box(line.start));
    }
    if !line.inline() {
        return None;
    }
    let found = elements(text, model, i).into_iter().filter(|e| e.range.contains(&at));
    // The innermost one was meant.
    found.min_by_key(|e| e.range.len()).and_then(|e| match e.kind {
        Kind::Image { ref dest, .. } => Some(Thing::Picture(dest.clone())),
        _ => e.dest().map(Thing::Link),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::shown::{BOLD, LINK};

    /// Kinds of the lines, and the styles in them with their text.
    fn seen(text: &str, cursor: Option<usize>) -> Vec<(i32, Vec<(String, i32)>)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let all = lines(text, cursor.map(|c| (c, c)));
        let (mut out, mut i) = (Vec::new(), 0);
        while i < all.len() {
            let n = all[i + 5] as usize;
            let runs = all[i + 6..i + 6 + n * 3].chunks(3);
            let text = |a: i32, b: i32| String::from_utf16(&wide[a as usize..b as usize]).unwrap();
            out.push((all[i + 2], runs.map(|r| (text(r[0], r[1]), r[2])).collect()));
            i += 6 + n * 3;
        }
        out
    }

    fn run(text: &str, style: Style) -> (String, i32) {
        (text.to_owned(), style as i32)
    }

    #[test]
    fn symbols_appear_next_to_the_cursor() {
        let text = "# \u{1f600} \u{17c}\u{f3}\u{142}w\na **b** [[N]]";
        let away = seen(text, None);
        assert_eq!(away[0], (1, vec![run("# ", HIDDEN)]));
        let bold = |s| [run("**", s), run("**", s), run("b", BOLD)];
        let link = |s| [run("[[", s), run("]]", s), run("N", LINK)];
        assert_eq!(away[1], (0, [bold(HIDDEN), link(HIDDEN)].concat()));
        // Emoji are two units long there.
        let at = "# \u{1f600} \u{17c}\u{f3}\u{142}w\na **".encode_utf16().count();
        let near = seen(text, Some(at));
        assert_eq!(near[0], away[0]);
        assert_eq!(near[1], (0, [bold(FAINT), link(HIDDEN)].concat()));
        assert_eq!(seen(text, Some(0))[0].1, [run("# ", FAINT)]);
    }

    #[test]
    fn lists_tasks_and_quotes_have_their_signs() {
        let all = seen("- a\n  - [x] b\n- [ ] c\n1. d\n\n> q\n\n---\n", None);
        let signs: Vec<_> = all.iter().map(|l| l.1.clone()).collect();
        assert_eq!(all.iter().map(|l| l.0).collect::<Vec<_>>(), [10, 12, 11, 10, 0, 0, 0, 40, 0]);
        assert_eq!(signs[0], [run("-", BULLET)]);
        assert_eq!(signs[1], [run("  ", HIDDEN), run("- [x]", DONE_BOX)]);
        assert_eq!(signs[2], [run("- [ ]", OPEN_BOX)]);
        assert_eq!(signs[3], [run("1.", FAINT)]);
        assert_eq!(signs[5], [run("> ", HIDDEN)]);
    }

    #[test]
    fn formatting_goes_on_over_lines() {
        let all = seen("**one\ntwo** x", None);
        assert_eq!(all[0].1, [run("**", HIDDEN), run("one", BOLD)]);
        assert_eq!(all[1].1, [run("**", HIDDEN), run("two", BOLD)]);
    }

    #[test]
    fn a_tap_finds_what_is_there() {
        let text = "- [ ] see [[Garden#Beds|it]] and ![[a.png]]";
        let note = |t: &str, h: Option<&str>| Dest::Note {
            target: t.into(),
            heading: h.map(str::to_owned),
        };
        assert_eq!(thing(text, 3), Some(Thing::Box(0)));
        assert_eq!(thing(text, 7), None);
        assert_eq!(thing(text, 26), Some(Thing::Link(note("Garden", Some("Beds")))));
        assert_eq!(thing(text, 38), Some(Thing::Picture(note("a.png", None))));
    }
}
