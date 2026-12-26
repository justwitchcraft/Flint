//! Editing commands as pure functions: they look at the note and return the changes to make.

use super::blocks::{Line, Marker, Model, Role, list_marker};
use super::inline::{self, Elem, Kind as Inline};
use super::{Doc, table};
use crate::buffer::{self, Change, Edit, Kind, Sel};
use crate::md;
use crate::props;
use crate::tasks::{self, Ticking};
use std::ops::Range;

pub struct Note<'a> {
    pub text: &'a str,
    pub model: &'a Model,
}

/// How much a delete key removes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Char,
    Word,
    Line,
}

/// What a line can be turned into.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    Text,
    Heading(u8),
    Bullet,
    Number,
    Task,
    Quote,
}

/// Where a selection goes once the changes are made.
enum Goal {
    /// Along with the text around it.
    Stay(Sel),
    /// To this place, in front of anything inserted there.
    Before(usize),
    /// Around the same text, inside anything inserted at its ends.
    Around(Sel),
    /// Inside the text of a change, given by its number.
    Within(usize, usize, usize),
}

#[derive(Default)]
struct Plan {
    changes: Vec<Change>,
    goals: Vec<Goal>,
}

impl Plan {
    fn replace(&mut self, range: Range<usize>, text: impl Into<String>) -> usize {
        self.changes.push(Change::replace(range, text));
        self.changes.len() - 1
    }

    /// Replaces text and puts the cursor `at` bytes into the new text.
    fn put(&mut self, range: Range<usize>, text: impl Into<String>, at: usize) {
        let i = self.replace(range, text);
        self.goals.push(Goal::Within(i, at, at));
    }

    fn insert(&mut self, range: Range<usize>, text: impl Into<String>) {
        let text = text.into();
        let at = text.len();
        self.put(range, text, at);
    }

    fn edit(self, kind: Kind) -> Edit {
        // Cursors on the same line can ask for overlapping changes, so settle those first.
        let mut order: Vec<usize> = (0..self.changes.len()).collect();
        order.sort_by_key(|i| (self.changes[*i].range.start, self.changes[*i].range.end));
        let mut starts = vec![0; order.len()];
        let mut kept: Vec<Change> = Vec::with_capacity(order.len());
        let (mut grown, mut free) = (0isize, 0);
        for i in order {
            let mut c = self.changes[i].clone();
            c.range.start = c.range.start.max(free);
            c.range.end = c.range.end.max(c.range.start);
            free = c.range.end;
            starts[i] = (c.range.start as isize + grown) as usize;
            grown += c.text.len() as isize - c.range.len() as isize;
            kept.push(c);
        }
        let after = self.goals.iter().map(|g| match g {
            Goal::Stay(s) => Sel::new(buffer::map(&kept, s.anchor), buffer::map(&kept, s.head)),
            Goal::Before(p) => Sel::at(buffer::map_before(&kept, *p)),
            Goal::Around(s) => {
                let a = buffer::map(&kept, s.start());
                let b = buffer::map_before(&kept, s.end()).max(a);
                if s.head < s.anchor { Sel::new(b, a) } else { Sel::new(a, b) }
            }
            Goal::Within(i, a, b) => Sel::new(starts[*i] + a, starts[*i] + b),
        });
        let after = after.collect();
        Edit::new(kept).then(after).kind(kind)
    }
}

/// Symbols that are typed twice, such as `**`.
const DOUBLE: [char; 6] = ['*', '=', '~', '_', '%', '$'];

fn pair(c: char) -> Option<&'static str> {
    Some(match c {
        '(' => ")",
        '[' => "]",
        '{' => "}",
        '"' => "\"",
        '`' => "`",
        _ => return None,
    })
}

impl<'a> Note<'a> {
    pub(super) fn line_at(&self, pos: usize) -> (usize, &'a Line) {
        let i = self.model.line_of(pos);
        (i, &self.model.lines[i])
    }

    pub fn src(&self, r: Range<usize>) -> &'a str {
        &self.text[r]
    }

    /// Lines a selection touches. A line is not touched when the selection ends right before it.
    pub fn lines(&self, sel: Sel) -> Range<usize> {
        let a = self.model.line_of(sel.start());
        let mut b = self.model.line_of(sel.end());
        if b > a && sel.end() == self.model.lines[b].start {
            b -= 1;
        }
        a..b + 1
    }

    /// Formatting around `pos`, with positions in the note, and the text it is in.
    pub fn elements(&self, pos: usize) -> Vec<Elem> {
        let (i, l) = self.line_at(pos);
        if l.table() {
            let line = self.src(l.content..l.end);
            let found = super::blocks::cells(line).into_iter().find(|c| {
                let c = l.content + c.start..l.content + c.end;
                c.start <= pos && pos <= c.end
            });
            let Some(cell) = found else { return Vec::new() };
            let mut elems = inline::parse(&line[cell.clone()], &self.model.refs);
            let base = l.content + cell.start;
            for e in &mut elems {
                e.range = e.range.start + base..e.range.end + base;
                e.inner = e.inner.start + base..e.inner.end + base;
            }
            return elems;
        }
        if !l.inline() {
            return Vec::new();
        }
        let p = self.model.paragraph(self.text, i);
        let mut elems = inline::parse(&p.text, &self.model.refs);
        for e in &mut elems {
            // An end is measured from the character before it, so it stays on its own line.
            let end = |x: usize, from: usize| {
                if x > from { p.to_note(x - 1) + 1 } else { p.to_note(x) }
            };
            e.range = p.to_note(e.range.start)..end(e.range.end, e.range.start);
            e.inner = p.to_note(e.inner.start)..end(e.inner.end, e.inner.start);
        }
        elems
    }

    /// Whitespace that indents list items in this note.
    fn unit(&self) -> &'a str {
        let mut last: Option<&Line> = None;
        for l in &self.model.lines {
            if !matches!(l.role, Role::Item(_)) {
                continue;
            }
            if let Some(p) = last.filter(|p| l.depth == p.depth + 1 && l.quote == p.quote) {
                let (outer, inner) = (self.src(p.lead..p.marker), self.src(l.lead..l.marker));
                if let Some(rest) = inner.strip_prefix(outer).filter(|r| !r.is_empty()) {
                    return rest;
                }
            }
            last = Some(l);
        }
        "\t"
    }

    /// Lines of a list item together with everything nested in it.
    fn subtree(&self, line: usize) -> Range<usize> {
        match self.model.lines[line].role {
            Role::Item(_) => line..self.model.section(line).end.max(line + 1),
            _ => line..line + 1,
        }
    }

    /// The list item that `line` is nested in.
    fn parent(&self, line: usize) -> Option<usize> {
        let l = &self.model.lines[line];
        (0..line).rev().take_while(|i| self.model.lines[*i].quote == l.quote).find(|i| {
            let x = &self.model.lines[*i];
            matches!(x.role, Role::Item(_)) && x.depth + 1 == l.depth
        })
    }

    /// The item before `line` in the same list.
    fn sibling(&self, line: usize) -> Option<usize> {
        let l = &self.model.lines[line];
        for i in (0..line).rev() {
            let x = &self.model.lines[i];
            if x.role == Role::Blank {
                continue;
            }
            if x.quote != l.quote || x.depth < l.depth {
                return None;
            }
            if x.depth == l.depth && matches!(x.role, Role::Item(_)) {
                return Some(i);
            }
        }
        None
    }
}

/// Types text at every cursor, pairing brackets and Markdown symbols on the way.
pub fn insert(n: &Note, sels: &[Sel], s: &str) -> Edit {
    let mut plan = Plan::default();
    for sel in sels {
        let r = sel.range();
        let (_, l) = n.line_at(r.start);
        let c = s.chars().next().filter(|c| c.len_utf8() == s.len());
        let Some(c) = c else {
            plan.insert(r, s);
            continue;
        };
        if !sel.is_empty() {
            let close = pair(c).or(DOUBLE.contains(&c).then_some(s).filter(|_| !l.verbatim()));
            match close.filter(|_| !n.src(r.clone()).contains('\n')) {
                Some(close) => {
                    plan.replace(r.start..r.start, s);
                    plan.replace(r.end..r.end, close);
                    plan.goals.push(Goal::Around(*sel));
                }
                None => plan.insert(r, s),
            }
            continue;
        }
        let at = r.start;
        let (before, after) = (n.src(l.start..at), n.src(at..l.end));
        if after.starts_with(c) && closes(n, l, at, c) {
            plan.goals.push(Goal::Stay(Sel::at(at + s.len())));
            continue;
        }
        if c == ' ' {
            // `[] ` starts a task.
            let typed = n.src(l.content.min(at)..at);
            if typed == "[]" && matches!(l.role, Role::Text | Role::Item(_)) {
                let item = matches!(l.role, Role::Item(_));
                plan.insert(l.content..at, if item { "[ ] " } else { "- [ ] " });
                continue;
            }
            // A space cannot start formatted text, so the closing symbols were not wanted.
            if let Some(m) = empty_pair(before, after).filter(|m| m.len() == 2 && *m != "[]") {
                plan.insert(at..at + m.len(), s);
                continue;
            }
        }
        if l.table() && c == '|' {
            plan.insert(r, "\\|");
            continue;
        }
        let next = after.chars().next();
        let prev = before.chars().next_back();
        let free = next.is_none_or(|x| x.is_whitespace() || ")]}\"'`,.;:!?|*_=~".contains(x));
        let opens = |p: Option<char>| p.is_none_or(|x| x.is_whitespace() || "([{\"'>|".contains(x));
        if let Some(close) = pair(c).filter(|_| free) {
            let symmetric = close == s;
            if !symmetric || opens(prev) {
                plan.put(r, format!("{s}{close}"), s.len());
                continue;
            }
        }
        let first = before.strip_suffix(c);
        if let Some(rest) = first.filter(|_| DOUBLE.contains(&c) && free && !l.verbatim())
            && opens(rest.chars().next_back())
            && !after.starts_with(c)
        {
            plan.put(r, format!("{s}{s}{s}"), s.len());
            continue;
        }
        plan.insert(r, s);
    }
    plan.edit(Kind::Type)
}

/// True when the closing symbol `c` is already there, so typing it only moves past it.
fn closes(n: &Note, l: &Line, at: usize, c: char) -> bool {
    let before = n.src(l.start..at);
    let count = |x: char| before.matches(x).count();
    let in_element = || {
        n.elements(at).iter().any(|e| e.inner.end <= at && at < e.range.end && e.range.start < at)
    };
    match c {
        ')' => count('(') > count(')'),
        ']' => count('[') > count(']'),
        '}' => count('{') > count('}'),
        '"' => count('"') % 2 == 1,
        '`' => before.ends_with('`') && !before.ends_with("``") || in_element(),
        c if DOUBLE.contains(&c) => in_element(),
        _ => false,
    }
}

/// The opening symbols right before the cursor, if the matching ones follow right after it.
fn empty_pair(before: &str, after: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 11] = [
        ("**", "**"),
        ("==", "=="),
        ("~~", "~~"),
        ("__", "__"),
        ("%%", "%%"),
        ("$$", "$$"),
        ("(", ")"),
        ("[", "]"),
        ("{", "}"),
        ("\"", "\""),
        ("`", "`"),
    ];
    let hit = |p: &&(&str, &str)| before.ends_with(p.0) && after.starts_with(p.1);
    PAIRS.iter().find(hit).map(|p| p.1)
}

/// Starts a new line, continuing lists and quotes. `soft` stays in the same list item.
pub fn newline(n: &Note, sels: &[Sel], soft: bool) -> Edit {
    if let [sel] = sels
        && let Some(edit) = leave_properties(n, *sel)
    {
        return edit;
    }
    let mut plan = Plan::default();
    for sel in sels {
        let r = sel.range();
        let (i, l) = n.line_at(r.start);
        let at = r.start;
        let lead = n.src(l.start..l.lead);
        let gap = n.src(l.lead..l.marker);
        let empty = n.src(l.content..l.end).trim().is_empty();
        match l.role {
            Role::Fence if unclosed(n, i) && r.end == l.end => {
                let mark = md::fence(n.src(l.marker..l.end)).map_or(3, |f| f.1);
                let fence = n.src(l.marker..l.marker + mark);
                let first = format!("\n{lead}{gap}");
                plan.put(r, format!("{first}{first}{fence}"), first.len());
            }
            Role::Text | Role::Math if n.src(l.marker..l.end) == "$$$$" && at == l.marker + 2 => {
                let first = format!("\n{lead}{gap}");
                plan.put(r, format!("{first}{first}"), first.len());
            }
            // An empty item ends the list, and the next property can follow.
            Role::Property if n.src(l.range()).trim() == "-" && sel.is_empty() => {
                plan.insert(l.range(), "");
            }
            Role::Code | Role::Fence | Role::Html | Role::Math | Role::Property => {
                let line = n.src(l.lead..at.max(l.lead));
                let space = &line[..line.len() - line.trim_start().len()];
                let mut new = format!("\n{lead}{space}");
                let last = line.trim_end().chars().next_back();
                if l.role == Role::Code && last.is_some_and(|c| "{([:".contains(c)) {
                    new += if space.contains('\t') { "\t" } else { "    " };
                } else if l.role == Role::Property && line.trim_start().starts_with("- ") {
                    new += "- ";
                }
                plan.insert(r, new);
            }
            Role::Item(m) if soft => {
                let mark = m.task.map_or(l.content, |(p, _)| l.start + p as usize - 1);
                let pad = " ".repeat(mark - l.marker);
                plan.insert(r, format!("\n{lead}{gap}{pad}"));
            }
            Role::Item(_) if empty && sel.is_empty() && l.depth > 1 => {
                shift_item(n, i, false, &mut plan.changes);
                plan.goals.push(Goal::Stay(*sel));
            }
            Role::Item(_) if empty && sel.is_empty() => plan.insert(l.lead..l.end, ""),
            Role::Item(m) if at >= l.content => {
                let task = if m.task.is_some() { "[ ] " } else { "" };
                plan.insert(r, format!("\n{lead}{gap}{}{task}", next_marker(n, l, m)));
            }
            // At the start of a heading, make room above it instead of splitting off its marks.
            Role::Heading(_) if at <= l.content && !empty && sel.is_empty() => {
                plan.replace(l.lead..l.lead, format!("\n{lead}"));
                plan.goals.push(Goal::Stay(*sel));
            }
            Role::Blank if l.quote != 0 && !soft && sel.is_empty() => {
                let outer = lead.trim_end().trim_end_matches('>');
                plan.insert(l.start..l.end, outer);
            }
            Role::Text if l.depth > 0 => plan.insert(r, format!("\n{lead}{gap}")),
            _ => plan.insert(r, format!("\n{lead}")),
        }
    }
    plan.edit(Kind::Other)
}

/// The marker for the item after `l`, with its space.
fn next_marker(n: &Note, l: &Line, m: Marker) -> String {
    let mark = n.src(l.marker..l.content);
    match m.number {
        Some(k) => {
            let sign = mark.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{}{} ", k.saturating_add(1), &sign[..1])
        }
        None => format!("{} ", &mark[..1]),
    }
}

/// True when the code block opened on this line needs a closing line.
fn unclosed(n: &Note, line: usize) -> bool {
    let block = &n.model.blocks[n.model.lines[line].block];
    if block.lines.start != line {
        return false;
    }
    let closed = block.lines.len() > 1 && n.model.lines[block.lines.end - 1].role == Role::Fence;
    // A line like "```rust" inside means this fence took the opening of the block below it.
    let stolen = block.lines.clone().skip(1).any(|i| {
        let l = &n.model.lines[i];
        let t = n.src(l.content..l.end).trim();
        l.role == Role::Code && md::fence(t).is_some_and(|f| t.len() > f.1)
    });
    !closed || stolen
}

/// Backspace and Delete.
pub fn delete(n: &Note, sels: &[Sel], unit: Unit, forward: bool) -> Edit {
    let mut plan = Plan::default();
    for sel in sels {
        if !sel.is_empty() {
            plan.insert(sel.range(), "");
            continue;
        }
        let at = sel.head;
        let (i, l) = n.line_at(at);
        if forward {
            let end = match (at < l.end, unit) {
                (true, Unit::Char) => buffer::next_char(n.text, at),
                (true, Unit::Word) => buffer::next_word(n.text, at).min(l.end),
                (true, Unit::Line) => l.end,
                // Joining lines drops the markers of the second one.
                (false, _) => match n.model.lines.get(i + 1) {
                    Some(x) if x.inline() || x.role == Role::Blank => x.content,
                    Some(x) => x.start,
                    None => at,
                },
            };
            plan.insert(at..end, "");
            continue;
        }
        let marked = l.content > l.start && (l.inline() || l.role == Role::Blank);
        if at == l.content && marked {
            unmark(n, i, *sel, &mut plan);
            continue;
        }
        // Nothing is left of properties if the last one goes.
        let nothing = front(n).is_some_and(|f| f.len() == 3) && l.role == Role::Property;
        if nothing
            && sels.len() == 1
            && let Some(edit) = leave_properties(n, *sel)
        {
            return edit;
        }
        let (before, after) = (n.src(l.start..at), n.src(at..l.end));
        if let Some(close) = empty_pair(before, after).filter(|_| unit == Unit::Char) {
            plan.insert(at - 1..at + close.len(), "");
            continue;
        }
        // Stop at the start of the text, so its markers are a separate step.
        let stop = if at > l.content { l.content } else { l.start };
        let start = match unit {
            _ if at == l.start => at.saturating_sub(1),
            Unit::Char => buffer::prev_char(n.text, at),
            Unit::Word => buffer::prev_word(n.text, at).max(stop),
            Unit::Line => stop,
        };
        plan.insert(start..at, "");
    }
    plan.edit(Kind::Delete)
}

/// Backspace at the start of the text: takes away one level of structure.
fn unmark(n: &Note, i: usize, sel: Sel, plan: &mut Plan) {
    let l = &n.model.lines[i];
    let previous = i.checked_sub(1).map(|p| &n.model.lines[p]);
    match l.role {
        Role::Item(_) if l.depth > 1 => {
            shift_item(n, i, false, &mut plan.changes);
            plan.goals.push(Goal::Stay(sel));
        }
        Role::Item(_) => plan.insert(l.lead..l.content, ""),
        Role::Heading(_) | Role::Callout | Role::Footnote if l.marker < l.content => {
            plan.insert(l.marker..l.content, "");
        }
        _ => {
            let same = previous.filter(|p| p.quote == l.quote && p.role != Role::Blank);
            match (same, previous) {
                (Some(p), _) => plan.insert(p.end..l.content, ""),
                _ if l.lead > l.start => {
                    let outer = n.src(l.start..l.lead).trim_end();
                    let outer = outer.strip_suffix('>').unwrap_or(outer);
                    plan.insert(l.start..l.lead, outer);
                }
                (_, Some(p)) => plan.insert(p.end..l.content, ""),
                _ => plan.insert(l.start..l.content, ""),
            }
        }
    }
}

/// Moves a list item and everything in it one level deeper or shallower.
/// Returns false when the item cannot move that way.
fn shift_item(n: &Note, i: usize, deeper: bool, out: &mut Vec<Change>) -> bool {
    let l = &n.model.lines[i];
    let old = n.src(l.lead..l.marker);
    let mut first = false;
    let new = if deeper {
        let Some(above) = n.sibling(i) else { return false };
        // Line up with the items already nested there.
        let nested = n.subtree(above).skip(1).find(|c| {
            let c = &n.model.lines[*c];
            matches!(c.role, Role::Item(_)) && c.depth == l.depth + 1 && c.quote == l.quote
        });
        first = nested.is_none();
        match nested {
            Some(c) => n.src(n.model.lines[c].lead..n.model.lines[c].marker).to_owned(),
            None => format!("{old}{}", n.unit()),
        }
    } else {
        match n.parent(i) {
            Some(p) => n.src(n.model.lines[p].lead..n.model.lines[p].marker).to_owned(),
            None if old.is_empty() => return false,
            None => String::new(),
        }
    };
    for x in n.subtree(i) {
        let x = &n.model.lines[x];
        if x.role == Role::Blank {
            continue;
        }
        // Lines that are indented some other way are left as they are.
        let same = if n.src(x.lead..x.end).starts_with(old) { old.len() } else { continue };
        out.push(Change::replace(x.lead..x.lead + same, new.clone()));
    }
    if first && let Role::Item(Marker { number: Some(k), .. }) = l.role {
        let digits = k.to_string().len();
        if n.src(l.marker..l.marker + digits) == k.to_string() {
            out.push(Change::replace(l.marker..l.marker + digits, "1"));
        }
    }
    true
}

/// Tab and Shift+Tab. Returns `None` when there is nothing to indent.
pub fn indent(n: &Note, sels: &[Sel], deeper: bool) -> Option<Edit> {
    let mut plan = Plan::default();
    let mut done: Vec<usize> = Vec::new();
    for sel in sels {
        let lines = n.lines(*sel);
        let single = sel.is_empty() || lines.len() == 1;
        for i in lines.clone() {
            let l = &n.model.lines[i];
            if done.contains(&i) || l.role == Role::Blank && !single {
                continue;
            }
            if matches!(l.role, Role::Item(_)) {
                done.extend(n.subtree(i));
                shift_item(n, i, deeper, &mut plan.changes);
                continue;
            }
            done.push(i);
            let space = n.src(l.lead..l.end);
            let space = &space[..space.len() - space.trim_start().len()];
            if !deeper {
                let cut = if space.starts_with('\t') { 1 } else { space.len().min(4) };
                plan.replace(l.lead..l.lead + cut, "");
                continue;
            }
            let code = l.role == Role::Code;
            let spaces = code && !space.contains('\t');
            let unit = if spaces { "    " } else { "\t" };
            // Right under a list item, the line becomes part of the item.
            let under = i.checked_sub(1).filter(|p| {
                let p = &n.model.lines[*p];
                l.depth == 0 && p.depth > 0 && p.quote == l.quote && !code
            });
            if let Some(p) = under {
                let item = (0..=p).rev().find(|x| matches!(n.model.lines[*x].role, Role::Item(_)));
                let pad = item.map_or(2, |x| {
                    let x = &n.model.lines[x];
                    let mark = list_marker(n.src(x.marker..x.end)).map_or(2, |m| m.0);
                    x.marker - x.lead + mark
                });
                plan.replace(l.lead..l.lead, " ".repeat(pad));
            } else if single {
                plan.replace(sel.range(), unit);
            } else {
                plan.replace(l.lead..l.lead, unit);
            }
        }
        plan.goals.push(if single { Goal::Stay(*sel) } else { Goal::Around(*sel) });
    }
    (!plan.changes.is_empty()).then(|| plan.edit(Kind::Other))
}

/// Corrects the numbers of the lists that the edited lines are in or were taken out of.
pub fn renumber(n: &Note, edited: &[usize]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut seen: Vec<usize> = Vec::new();
    let all = &n.model.lines;
    let number = |i: usize| match all[i].role {
        Role::Item(m) => m.number,
        _ => None,
    };
    let after = |i: usize| (i..all.len()).find(|i| all[*i].role != Role::Blank);
    let near = edited.iter().filter(|i| **i < all.len()).flat_map(|i| {
        let next = after(n.subtree(*i).end);
        [Some(*i), next]
    });
    for line in near.flatten() {
        if number(line).is_none() {
            continue;
        }
        let l = &all[line];
        let mut first = line;
        while let Some(p) = n.sibling(first).filter(|p| number(*p).is_some()) {
            first = p;
        }
        if seen.contains(&first) {
            continue;
        }
        seen.push(first);
        let mut items = vec![first];
        let peer = |i: &usize| {
            all[*i].depth == l.depth && all[*i].quote == l.quote && number(*i).is_some()
        };
        while let Some(i) = after(n.subtree(items[items.len() - 1]).end).filter(peer) {
            items.push(i);
        }
        // Some people number every item `1.` and let the reader count.
        let mut rest = items.iter().filter(|i| !edited.contains(i));
        let lazy = rest.clone().count() > 1 && rest.all(|i| number(*i) == Some(1));
        let start = items.iter().filter_map(|i| number(*i)).min().unwrap_or(1);
        for (k, i) in items.iter().enumerate() {
            let k = if lazy { 0 } else { k as u32 };
            set_number(n, *i, start.saturating_add(k), &mut out);
        }
    }
    out
}

fn set_number(n: &Note, line: usize, number: u32, out: &mut Vec<Change>) {
    let l = &n.model.lines[line];
    let digits = n.src(l.marker..l.content).bytes().take_while(u8::is_ascii_digit).count();
    let r = l.marker..l.marker + digits;
    if n.src(r.clone()) != number.to_string() {
        out.push(Change::replace(r, number.to_string()));
    }
}

/// Inline formatting that can be switched on and off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    Math,
    Underline,
    Comment,
}

impl Mark {
    fn symbols(self) -> (&'static str, &'static str) {
        match self {
            Mark::Bold => ("**", "**"),
            Mark::Italic => ("*", "*"),
            Mark::Strike => ("~~", "~~"),
            Mark::Highlight => ("==", "=="),
            Mark::Code => ("`", "`"),
            Mark::Math => ("$", "$"),
            Mark::Underline => ("<u>", "</u>"),
            Mark::Comment => ("%%", "%%"),
        }
    }

    fn is(self, k: &Inline) -> bool {
        matches!(
            (self, k),
            (Mark::Bold, Inline::Strong)
                | (Mark::Italic, Inline::Emph)
                | (Mark::Strike, Inline::Strike)
                | (Mark::Highlight, Inline::Mark)
                | (Mark::Code, Inline::Code)
                | (Mark::Math, Inline::Math)
                | (Mark::Underline, Inline::Underline)
                | (Mark::Comment, Inline::Comment)
        )
    }
}

/// True when every selection already has this formatting.
pub fn has(n: &Note, sels: &[Sel], mark: Mark) -> bool {
    sels.iter().all(|s| {
        n.elements(s.start())
            .iter()
            .any(|e| mark.is(&e.kind) && e.range.start <= s.start() && s.end() <= e.range.end)
    })
}

/// Adds or removes formatting around the selections, or the words the cursors are in.
pub fn toggle(n: &Note, sels: &[Sel], mark: Mark) -> Edit {
    let (open, close) = mark.symbols();
    let mut plan = Plan::default();
    // Every selection is split into the text it covers on each line.
    let mut pieces: Vec<Range<usize>> = Vec::new();
    for sel in sels {
        if sel.is_empty() {
            let at = sel.head;
            let (_, l) = n.line_at(at);
            let elems = n.elements(at);
            let here =
                elems.iter().find(|e| mark.is(&e.kind) && e.range.start <= at && at <= e.range.end);
            // At the end of formatted text, go on without the formatting.
            if let Some(e) = here.filter(|e| at == e.inner.end && at < e.range.end) {
                plan.goals.push(Goal::Stay(Sel::at(e.range.end)));
                continue;
            }
            let (before, after) = (n.src(l.start..at), n.src(at..l.end));
            if before.ends_with(open) && after.starts_with(close) && here.is_none() {
                plan.insert(at - open.len()..at + close.len(), "");
                continue;
            }
            let word = buffer::word_at(n.text, at);
            let is_word = n.src(word.clone()).chars().any(char::is_alphanumeric);
            if here.is_none() && !(is_word && word.start >= l.content) {
                plan.put(at..at, format!("{open}{close}"), open.len());
                continue;
            }
            let end = here.is_none() && at == word.end;
            pieces.push(if here.is_some() { at..at } else { word });
            plan.goals.push(if end { Goal::Before(at) } else { Goal::Stay(*sel) });
            continue;
        }
        for i in n.lines(*sel) {
            let l = &n.model.lines[i];
            if !l.inline() && !l.table() {
                continue;
            }
            let (a, b) = (sel.start().max(l.content), sel.end().min(l.end));
            if a < b {
                let t = n.src(a..b);
                let start = a + t.len() - t.trim_start().len();
                let end = start + t.trim().len();
                if start < end {
                    pieces.push(start..end);
                }
            }
        }
        plan.goals.push(Goal::Around(*sel));
    }
    let around = |p: &Range<usize>| -> Vec<Elem> {
        let found = n.elements(p.start).into_iter();
        found
            .filter(|e| mark.is(&e.kind) && e.range.start <= p.end && p.start <= e.range.end)
            .collect()
    };
    let covered = |p: &Range<usize>| {
        around(p).iter().any(|e| e.range.start <= p.start && p.end <= e.range.end)
    };
    let remove = pieces.iter().all(covered);
    let mut cleared: Vec<Range<usize>> = Vec::new();
    for p in pieces {
        if !remove && covered(&p) {
            continue;
        }
        let (mut start, mut end) = (p.start, p.end);
        for e in around(&p) {
            start = start.min(e.range.start);
            end = end.max(e.range.end);
            if !cleared.contains(&e.range) {
                plan.replace(e.range.start..e.inner.start, "");
                plan.replace(e.inner.end..e.range.end, "");
                cleared.push(e.range);
            }
        }
        if !remove {
            plan.replace(start..start, open);
            plan.replace(end..end, close);
        }
    }
    plan.edit(Kind::Other)
}

/// Turns lines into headings, lists, quotes or plain text. Doing it twice undoes it.
pub fn turn(n: &Note, sels: &[Sel], into: Turn) -> Edit {
    let mut plan = Plan::default();
    let mut lines: Vec<usize> = Vec::new();
    for sel in sels {
        lines.extend(n.lines(*sel));
        plan.goals.push(if sel.is_empty() { Goal::Stay(*sel) } else { Goal::Around(*sel) });
    }
    lines.dedup();
    let alone = lines.len() == 1;
    lines.retain(|i| {
        let l = &n.model.lines[*i];
        l.inline() || l.role == Role::Blank && alone || into == Turn::Quote
    });
    let is = |i: &usize| {
        let l = &n.model.lines[*i];
        match (into, l.role) {
            (Turn::Heading(a), Role::Heading(b)) => a == b,
            (Turn::Bullet, Role::Item(m)) => m.number.is_none() && m.task.is_none(),
            (Turn::Number, Role::Item(m)) => m.number.is_some() && m.task.is_none(),
            (Turn::Task, Role::Item(m)) => m.task.is_some(),
            (Turn::Quote, _) => l.quote != 0,
            _ => false,
        }
    };
    let undo = lines.iter().all(is);
    let mut number = 0;
    for i in lines {
        let l = &n.model.lines[i];
        if into == Turn::Quote {
            if !undo {
                plan.replace(l.start..l.start, "> ");
            } else {
                let sign = n.src(l.start..l.end).find('>').map_or(0, |p| p + 1);
                let space = n.src(l.start + sign..l.end).starts_with(' ');
                plan.replace(l.start..l.start + sign + usize::from(space), "");
            }
            continue;
        }
        let item = match l.role {
            Role::Item(m) => Some(m),
            _ => None,
        };
        let bullet = match item {
            Some(m) => {
                let mark = n.src(l.marker..l.content);
                let len = m.number.map_or(1, |k| k.to_string().len() + 1).min(mark.len());
                Some(&mark[..len])
            }
            None => None,
        };
        number += 1;
        let new = match into {
            _ if undo => String::new(),
            Turn::Text | Turn::Quote => String::new(),
            Turn::Heading(k) => format!("{} ", "#".repeat(k as usize)),
            Turn::Bullet => "- ".into(),
            Turn::Number => format!("{number}. "),
            // A list item keeps its bullet or number and only gains a box.
            Turn::Task => format!("{} [ ] ", bullet.unwrap_or("-")),
        };
        // Headings and plain text do not keep the indentation of a list.
        let list = matches!(into, Turn::Bullet | Turn::Number | Turn::Task) && !undo;
        let from = if list || item.is_none() { l.marker } else { l.lead };
        plan.replace(from..l.content, new);
    }
    plan.edit(Kind::Other)
}

/// The lines of the properties, with the ones around them.
fn front(n: &Note) -> Option<Range<usize>> {
    let first = n.model.lines.first().filter(|l| l.role == Role::Front)?;
    Some(n.model.blocks[first.block].lines.clone())
}

/// Makes room for another property, with the cursor where its name goes.
pub fn add_property(n: &Note) -> Edit {
    let Some(lines) = front(n) else {
        return Edit::new(vec![Change::replace(0..0, "---\n\n---\n")]).then(vec![Sel::at(4)]);
    };
    let (last, end) = (&n.model.lines[lines.end - 2], n.model.lines[lines.end - 1].start);
    // An empty line is as good as a new one.
    if last.role == Role::Property && n.src(last.range()).trim().is_empty() {
        return Edit::new(vec![Change::replace(last.range(), "")]).then(vec![Sel::at(last.start)]);
    }
    Edit::new(vec![Change::replace(end..end, "\n")]).then(vec![Sel::at(end)])
}

/// Leaves an empty line between the properties, which goes, and all of them if there are no
/// others. `None` if there is something in the line.
fn leave_properties(n: &Note, sel: Sel) -> Option<Edit> {
    let (i, l) = n.line_at(sel.head);
    let blank = |i: usize| n.src(n.model.lines[i].range()).trim().is_empty();
    if l.role != Role::Property || !sel.is_empty() || !blank(i) {
        return None;
    }
    let lines = front(n)?;
    let only = (lines.start + 1..lines.end - 1).all(blank);
    let close = n.model.lines[lines.end - 1].end;
    let below = n.model.lines.get(lines.end).map(|l| l.start);
    let gone = if only { 0..below.unwrap_or(close) } else { l.start..l.end + 1 };
    let mut changes = vec![Change::delete(gone.clone())];
    if below.is_none() && !only {
        changes.push(Change::replace(close..close, "\n"));
    }
    let to = below.unwrap_or(close + usize::from(!only)) - gone.len();
    Some(Edit::new(changes).then(vec![Sel::at(to)]))
}

/// Checks and unchecks tasks, and properties that are true or false. Other lines become tasks.
pub fn toggle_task(n: &Note, sels: &[Sel], how: Ticking) -> Edit {
    let mut lines: Vec<usize> = sels.iter().flat_map(|s| n.lines(*s)).collect();
    lines.dedup();
    let top = |i: &usize| matches!(n.model.lines[*i].role, Role::Property | Role::Front);
    if lines.iter().any(top) {
        let ranges = lines.iter().filter(|i| top(i)).map(|i| n.model.lines[*i].range());
        let changes = ranges.filter_map(|line| {
            let (r, new) = props::switch(n.src(line.clone()))?;
            Some(Change::replace(line.start + r.start..line.start + r.end, new))
        });
        return Edit::new(changes.collect());
    }
    let tasks: Vec<_> = lines
        .iter()
        .filter_map(|i| match n.model.lines[*i].role {
            Role::Item(m) => m.task.map(|(_, c)| (n.model.lines[*i].range(), c != ' ')),
            _ => None,
        })
        .collect();
    if tasks.is_empty() {
        return turn(n, sels, Turn::Task);
    }
    let check = tasks.iter().any(|t| !t.1);
    let changes = tasks.into_iter().filter(|t| t.1 != check).filter_map(|(line, _)| {
        let (changes, _) = tasks::toggle(n.src(line.clone()), check, how)?;
        let at = move |r: Range<usize>| line.start + r.start..line.start + r.end;
        Some(changes.into_iter().map(move |(r, new)| Change::replace(at(r), new)))
    });
    Edit::new(changes.flatten().collect())
}

/// Lines that move together with a selection.
fn moving(n: &Note, sel: Sel) -> Range<usize> {
    let lines = n.lines(sel);
    let tree = n.subtree(lines.start);
    if lines.end <= tree.end { tree } else { lines.start..n.subtree(lines.end - 1).end }
}

/// Moves lines up or down. List items move together with what is nested in them.
pub fn move_lines(n: &Note, sel: Sel, down: bool) -> Option<Edit> {
    let block = moving(n, sel);
    let all = &n.model.lines;
    let first = &all[block.start];
    let item = matches!(first.role, Role::Item(_));
    let other = if down {
        let next = all.get(block.end)?;
        let peer = item && matches!(next.role, Role::Item(_)) && next.depth == first.depth;
        if peer { n.subtree(block.end) } else { block.end..block.end + 1 }
    } else {
        let above = block.start.checked_sub(1)?;
        let peer = n.sibling(block.start).filter(|_| item);
        peer.filter(|p| n.subtree(*p).end == block.start)
            .map_or(above..block.start, |p| p..block.start)
    };
    let (a, b) = (first.start, all[block.end - 1].end);
    let (c, d) = (all[other.start].start, all[other.end - 1].end);
    let text = n.src(c..d);
    let shift = |p: usize| if down { p + text.len() + 1 } else { p - text.len() - 1 };
    let changes = if down {
        vec![Change::insert(a, format!("{text}\n")), Change::delete(b..d)]
    } else {
        vec![Change::delete(c..a), Change::insert(b, format!("\n{text}"))]
    };
    Some(Edit::new(changes).then(vec![Sel::new(shift(sel.anchor), shift(sel.head))]))
}

/// Copies the selected text, or the whole line when nothing is selected.
pub fn duplicate(n: &Note, sels: &[Sel]) -> Edit {
    let mut plan = Plan::default();
    for sel in sels {
        if sel.is_empty() {
            let (_, l) = n.line_at(sel.head);
            let i = plan.replace(l.end..l.end, format!("\n{}", n.src(l.range())));
            let at = 1 + sel.head - l.start;
            plan.goals.push(Goal::Within(i, at, at));
        } else {
            let text = n.src(sel.range());
            let i = plan.replace(sel.end()..sel.end(), text);
            plan.goals.push(Goal::Within(i, 0, text.len()));
        }
    }
    plan.edit(Kind::Other)
}

pub fn delete_lines(n: &Note, sels: &[Sel]) -> Edit {
    let mut plan = Plan::default();
    for sel in sels {
        let lines = n.lines(*sel);
        let (a, b) = (&n.model.lines[lines.start], &n.model.lines[lines.end - 1]);
        let range = match n.model.lines.get(lines.end) {
            Some(next) => a.start..next.start,
            None => a.start.saturating_sub(1)..b.end,
        };
        plan.insert(range, "");
    }
    plan.edit(Kind::Other)
}

/// Text for the clipboard, and what cutting it would remove.
pub fn copy(n: &Note, sels: &[Sel]) -> (String, Vec<Range<usize>>) {
    if sels.iter().all(Sel::is_empty) {
        // With nothing selected, take whole lines.
        let mut lines: Vec<usize> = sels.iter().map(|s| n.line_at(s.head).0).collect();
        lines.dedup();
        let whole = |i: &usize| {
            let end = n.model.lines.get(i + 1).map_or(n.text.len(), |l| l.start);
            n.model.lines[*i].start..end
        };
        let ranges: Vec<_> = lines.iter().map(whole).collect();
        let text: String = ranges.iter().map(|r| n.src(r.clone())).collect();
        return (if text.ends_with('\n') { text } else { text + "\n" }, ranges);
    }
    let full: Vec<_> = sels.iter().filter(|s| !s.is_empty()).collect();
    let parts = full.iter().map(|s| {
        let (_, l) = n.line_at(s.start());
        // Several lines of a list are only useful with the marker of the first one.
        let from = s.start() == l.content && s.end() > l.end;
        n.src(if from { l.start } else { s.start() }..s.end())
    });
    (parts.collect::<Vec<_>>().join("\n"), full.iter().map(|s| s.range()).collect())
}

fn is_address(s: &str) -> bool {
    let web = ["http://", "https://", "mailto:"].iter().any(|p| s.starts_with(p));
    web && s.len() > 8 && !s.contains(char::is_whitespace)
}

pub fn paste(n: &Note, sels: &[Sel], text: &str) -> Edit {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if let [sel] = *sels
        && !n.line_at(sel.start()).1.verbatim()
    {
        if let Some(edit) = table::fill(n, sel.head, &text) {
            return edit;
        }
        if let Some(cells) = table::from_cells(&text).filter(|_| sel.is_empty()) {
            return insert_block(n, sel, &cells, cells.len());
        }
    }
    let mut plan = Plan::default();
    let rows: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    // One line for every cursor, as when copied from several cursors.
    let spread = sels.len() > 1 && rows.len() == sels.len();
    for (k, sel) in sels.iter().enumerate() {
        let r = sel.range();
        let (_, l) = n.line_at(r.start);
        let piece = if spread { rows[k] } else { text.as_str() };
        if l.table() {
            let flat = piece.trim().replace('\n', "<br>").replace("\\|", "|").replace('|', "\\|");
            plan.insert(r, flat);
            continue;
        }
        let chosen = n.src(r.clone());
        let label = !chosen.trim().is_empty() && !chosen.contains('\n') && !is_address(chosen);
        if label && is_address(piece.trim()) && l.inline() {
            plan.insert(r, format!("[{chosen}]({})", piece.trim()));
            continue;
        }
        let quoted = n.src(l.start..l.lead);
        let nested = l.verbatim() || !quoted.is_empty() || matches!(l.role, Role::Item(_));
        if !piece.contains('\n') || !nested || r.start < l.content {
            plan.insert(r, piece);
            continue;
        }
        // Keep pasted lines inside the quote, list or code block they are pasted into.
        let item = matches!(l.role, Role::Item(_));
        let list = item && list_marker(piece.trim_start()).is_some();
        let gap = if list || l.verbatim() { n.src(l.lead..l.marker) } else { "" };
        let mut out = piece.lines();
        let mut new = out.next().unwrap_or("").to_owned();
        let empty = n.src(l.content..l.end).is_empty();
        let from = if list && empty { l.marker } else { r.start };
        if list && empty {
            new = new.trim_start().to_owned();
        }
        for row in out {
            new += &format!("\n{quoted}{gap}{row}");
        }
        plan.insert(from..r.end, new);
    }
    plan.edit(Kind::Other)
}

/// Puts a text where the cursors are, exactly as it is.
pub fn paste_plain(sels: &[Sel], text: &str) -> Edit {
    let mut plan = Plan::default();
    for sel in sels {
        plan.insert(sel.range(), text);
    }
    plan.edit(Kind::Other)
}

/// Moves what is selected to another place, or copies it there, where it is selected again.
/// `None` if that would change nothing.
pub fn carry(n: &Note, sels: &[Sel], to: usize, copied: bool) -> Option<Edit> {
    let full: Vec<Sel> = sels.iter().copied().filter(|s| !s.is_empty()).collect();
    let mut text = copy(n, &full).0;
    let mut gone: Vec<Range<usize>> = full.iter().map(|s| from_marker(n, s)).collect();
    // Words keep a space between them and what is around, and do not leave two behind.
    let (mut pad, mut tail) = (0, 0);
    if let [sel] = full[..]
        && let Some(whole) = as_words(n, sel)
    {
        gone = vec![whole];
        let before = n.text[..to].chars().next_back();
        let after = n.text[to..].chars().next();
        let opens = |c: char| c.is_whitespace() || "([{\"'*_=~`".contains(c);
        if !n.line_at(to).1.verbatim() {
            pad = usize::from(before.is_some_and(|c| !opens(c)));
            tail = usize::from(after.is_some_and(char::is_alphanumeric));
        }
        text = format!("{}{text}{}", &" "[..pad], &" "[..tail]);
    }
    if full.is_empty() || gone.iter().any(|r| r.start <= to && to <= r.end) {
        return None;
    }
    if copied {
        gone.clear();
    }
    let mut edit = paste(n, &[Sel::at(to)], &text);
    let clear = |c: &Change| gone.iter().all(|g| c.range.end <= g.start || g.end <= c.range.start);
    if !edit.changes.iter().all(clear) {
        edit = Edit::new(vec![Change::insert(to, &*text)]).then(vec![Sel::at(to + text.len())]);
    }
    let end = edit.after.as_ref()?.last()?.head;
    // Cells of a table are pasted without the spaces around them.
    let new = match &edit.changes[..] {
        [c] if c.range.is_empty() && c.range.start + c.text.len() == end => c.text.as_str(),
        _ => "",
    };
    let len = new.len();
    pad *= usize::from(new.starts_with(' '));
    tail *= usize::from(new.ends_with(' '));
    let before: usize = gone.iter().filter(|g| g.end <= to).map(Range::len).sum();
    let end = end - before;
    edit.changes.extend(gone.into_iter().map(Change::delete));
    edit.changes.sort_by_key(|c| (c.range.start, c.range.end));
    Some(edit.then(vec![Sel::new(end - len + pad, end - tail)]))
}

/// What is selected, together with the marker of the first line if there are several.
fn from_marker(n: &Note, s: &Sel) -> Range<usize> {
    let (_, l) = n.line_at(s.start());
    if s.start() == l.content && s.end() > l.end { l.start..s.end() } else { s.range() }
}

/// Whole words that are selected, together with the space that would be left over without them.
fn as_words(n: &Note, s: Sel) -> Option<Range<usize>> {
    let (r, (_, l)) = (s.range(), n.line_at(s.start()));
    let text = n.src(r.clone());
    let trimmed = text.trim() == text && !text.contains('\n');
    if !trimmed || l.verbatim() || r.start < l.content {
        return None;
    }
    let before = n.src(l.content..r.start).chars().next_back();
    let after = n.src(r.end..l.end).chars().next();
    let apart = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    if !apart(before) || !apart(after) {
        return None;
    }
    Some(match (before, after) {
        (Some(' '), None | Some(' ' | ',' | '.' | ';' | ':' | '!' | '?' | ')')) => {
            r.start - 1..r.end
        }
        (None, Some(' ')) => r.start..r.end + 1,
        _ => r,
    })
}

/// Pastes Markdown that can have several blocks. Those that are more than a paragraph get lines
/// of their own.
pub fn paste_blocks(n: &Note, sel: Sel, text: &str) -> Edit {
    let new = Doc::new(text.to_owned());
    let lines = &new.model().lines;
    let block = |l: Option<&Line>| l.is_some_and(|l| !matches!(l.role, Role::Text));
    let (r, (_, l)) = (sel.range(), n.line_at(sel.start()));
    let (_, end) = n.line_at(sel.end());
    let before = !n.src(l.content.min(r.start)..r.start).trim().is_empty();
    let after = !n.src(r.end..end.end).trim().is_empty();
    let own = l.table() || l.verbatim();
    let above = if !own && before && block(lines.first()) { "\n\n" } else { "" };
    let below = if !own && after && block(lines.last()) { "\n\n" } else { "" };
    paste(n, &[sel], &format!("{above}{text}{below}"))
}

/// Inserts a block on lines of its own. `at` is where the cursor goes within `block`.
pub fn insert_block(n: &Note, sel: Sel, block: &str, at: usize) -> Edit {
    let (_, l) = n.line_at(sel.start());
    let lead = n.src(l.start..l.lead);
    let body = block.replace('\n', &format!("\n{lead}"));
    let extra = block[..at].matches('\n').count() * lead.len();
    let blank = n.src(l.content..l.end).trim().is_empty();
    let mut plan = Plan::default();
    if blank && !matches!(l.role, Role::Item(_)) {
        plan.put(l.lead..l.end, body, at + extra);
    } else {
        let gap = format!("\n{lead}\n{lead}");
        plan.put(l.end..l.end, format!("{gap}{body}"), gap.len() + at + extra);
    }
    plan.edit(Kind::Other)
}

/// Puts the selected text, or the cursor, between the brackets of a link. The cursor ends up
/// where the target is typed.
pub fn link(n: &Note, sels: &[Sel]) -> Edit {
    let mut plan = Plan::default();
    for s in sels {
        let text = n.src(s.range());
        if text.contains('\n') {
            plan.goals.push(Goal::Around(*s));
        } else if is_address(text) {
            plan.put(s.range(), format!("[]({text})"), 1);
        } else {
            plan.put(s.range(), format!("[[{text}]]"), 2 + text.len());
        }
    }
    plan.edit(Kind::Other)
}

/// Puts the selected lines into a code block, or starts an empty one.
pub fn code_block(n: &Note, sels: &[Sel]) -> Edit {
    let sel = sels.last().copied().unwrap_or_default();
    if sel.is_empty() {
        return insert_block(n, sel, "```\n\n```", 4);
    }
    let lines = n.lines(sel);
    let (first, last) = (&n.model.lines[lines.start], &n.model.lines[lines.end - 1]);
    let lead = n.src(first.start..first.lead);
    let mut plan = Plan::default();
    plan.replace(first.lead..first.lead, format!("```\n{lead}"));
    plan.replace(last.end..last.end, format!("\n{lead}```"));
    plan.goals.push(Goal::Around(Sel::new(first.lead, last.end)));
    plan.edit(Kind::Other)
}

/// Adds the next place where the selected text, or the word at the cursor, occurs.
pub fn select_next(text: &str, sels: &[Sel]) -> Option<Vec<Sel>> {
    let last = *sels.last()?;
    if sels.iter().any(Sel::is_empty) {
        let word = |s: &Sel| {
            let w = buffer::word_at(text, s.head);
            if s.is_empty() { Sel::new(w.start, w.end) } else { *s }
        };
        let new: Vec<_> = sels.iter().map(word).collect();
        return new.iter().any(|s| !s.is_empty()).then_some(new);
    }
    let want = &text[last.range()];
    let free = |at: &usize| !sels.iter().any(|s| s.start() < at + want.len() && *at < s.end());
    let after = text[last.end()..].match_indices(want).map(|(i, _)| last.end() + i).find(free);
    let at = after.or_else(|| text.match_indices(want).map(|(i, _)| i).find(free))?;
    let mut out = sels.to_vec();
    out.push(Sel::new(at, at + want.len()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::blocks::model;
    use super::*;
    use crate::buffer::Buffer;

    const HOW: Ticking = Ticking { today: chrono::NaiveDate::MIN, dated: false };

    /// Reads a note where `¦` marks cursors and `«»` selections.
    fn read(s: &str) -> (Buffer, Vec<Sel>) {
        let (mut text, mut sels, mut from) = (String::new(), Vec::new(), None);
        for c in s.chars() {
            match c {
                '¦' => sels.push(Sel::at(text.len())),
                '«' => from = Some(text.len()),
                '»' => sels.push(Sel::new(from.take().unwrap(), text.len())),
                c => text.push(c),
            }
        }
        (Buffer::new(text), sels)
    }

    fn write(b: &Buffer, sels: &[Sel]) -> String {
        let mut marks: Vec<(usize, char)> = Vec::new();
        for s in sels {
            if s.is_empty() {
                marks.push((s.head, '¦'));
            } else {
                marks.extend([(s.start(), '«'), (s.end(), '»')]);
            }
        }
        marks.sort_by_key(|m| m.0);
        let mut out = b.text().to_owned();
        for (p, c) in marks.iter().rev() {
            out.insert(*p, *c);
        }
        out
    }

    /// Applies a command, then renumbers lists the way the editor does.
    fn run(s: &str, f: impl Fn(&Note, &[Sel]) -> Option<Edit>) -> String {
        let (mut b, mut sels) = read(s);
        let before = b.text().to_owned();
        let m = model(b.text());
        let note = Note { text: b.text(), model: &m };
        let Some(edit) = f(&note, &sels) else { return "nothing".into() };
        b.apply(edit, &mut sels, 0.0);
        let m = model(b.text());
        let lines: Vec<usize> = sels.iter().map(|s| m.line_of(s.head)).collect();
        let fix = renumber(&Note { text: b.text(), model: &m }, &lines);
        b.apply(Edit::new(fix).kind(Kind::Follow), &mut sels, 0.0);
        let out = write(&b, &sels);
        while b.undo(&mut sels) {}
        assert_eq!(b.text(), before);
        out
    }

    fn type_in(s: &str, keys: &str) -> String {
        let (mut b, mut sels) = read(s);
        for c in keys.chars() {
            let m = model(b.text());
            let note = Note { text: b.text(), model: &m };
            let edit = if c == '\n' {
                newline(&note, &sels, false)
            } else {
                insert(&note, &sels, &c.to_string())
            };
            b.apply(edit, &mut sels, 0.0);
        }
        write(&b, &sels)
    }

    #[test]
    fn typing_pairs_symbols() {
        assert_eq!(type_in("¦", "(a)"), "(a)¦");
        assert_eq!(type_in("x¦y", "(a"), "x(a¦y");
        assert_eq!(type_in("¦", "**a** b"), "**a** b¦");
        assert_eq!(type_in("¦", "**a"), "**a¦**");
        assert_eq!(type_in("¦", "a == b"), "a == b¦");
        assert_eq!(type_in("2¦", " ** 3"), "2 ** 3¦");
        assert_eq!(type_in("see ¦", "[[Note]]!"), "see [[Note]]!¦");
        assert_eq!(type_in("¦", "it's \"so\" 5\""), "it's \"so\" 5\"¦");
        assert_eq!(type_in("¦", "`a` b"), "`a` b¦");
        assert_eq!(type_in("«ab» c", "**"), "**«ab»** c");
        assert_eq!(type_in("«ab» c", "["), "[«ab»] c");
        assert_eq!(type_in("«ab» c", "x"), "x¦ c");
        assert_eq!(type_in("|a|\n|-|\n|b¦|", "|"), "|a|\n|-|\n|b\\|¦|");
    }

    #[test]
    fn typing_starts_lists_and_code() {
        assert_eq!(type_in("¦", "* a\nb\n\nc"), "* a\n* b\nc¦");
        assert_eq!(type_in("¦", "[] a\nb"), "- [ ] a\n- [ ] b¦");
        assert_eq!(type_in("- ¦", "[ ] a"), "- [ ] a¦");
        assert_eq!(type_in("¦", "```rust\nx"), "```rust\nx¦\n```");
        assert_eq!(type_in("¦\n\n```js\ny\n```", "```\nx"), "```\nx¦\n```\n\n```js\ny\n```");
        assert_eq!(type_in("```\nif x {¦\n```", "\ny"), "```\nif x {\n    y¦\n```");
        assert_eq!(type_in("¦", "$$\nx"), "$$\nx¦\n$$");
    }

    fn enter(s: &str) -> String {
        run(s, |n, s| Some(newline(n, s, false)))
    }

    #[test]
    fn enter_continues_lists_and_quotes() {
        assert_eq!(enter("- a¦b"), "- a\n- ¦b");
        assert_eq!(enter("- ¦ab"), "- \n- ¦ab");
        assert_eq!(enter("1. a¦\n2. b\n3. c"), "1. a\n2. ¦\n3. b\n4. c");
        assert_eq!(enter("1. a¦\n1. b\n1. c"), "1. a\n1. ¦\n1. b\n1. c");
        assert_eq!(enter("\t9) a¦"), "\t9) a\n\t10) ¦");
        assert_eq!(enter("- [x] a¦"), "- [x] a\n- [ ] ¦");
        assert_eq!(enter("- a\n  - ¦"), "- a\n- ¦");
        assert_eq!(enter("- a\n- ¦"), "- a\n¦");
        assert_eq!(enter("> a¦"), "> a\n> ¦");
        assert_eq!(enter("> a\n> ¦"), "> a\n¦");
        assert_eq!(enter("> [!tip] T¦"), "> [!tip] T\n> ¦");
        assert_eq!(enter("> - a¦"), "> - a\n> - ¦");
        assert_eq!(enter("# ¦T"), "\n# ¦T");
        assert_eq!(enter("# T¦"), "# T\n¦");
        assert_eq!(enter("- a\n  b¦"), "- a\n  b\n  ¦");
        assert_eq!(run("1. a¦", |n, s| Some(newline(n, s, true))), "1. a\n   ¦");
        assert_eq!(run("- [ ] a¦", |n, s| Some(newline(n, s, true))), "- [ ] a\n  ¦");
        assert_eq!(enter("---\ntags:\n  - a¦\n---"), "---\ntags:\n  - a\n  - ¦\n---");
    }

    fn backspace(s: &str) -> String {
        run(s, |n, s| Some(delete(n, s, Unit::Char, false)))
    }

    #[test]
    fn selected_text_can_be_carried() {
        let carried = |s: &str, to: &str, copied| {
            let to = s.replace(['«', '»'], "").rfind(to).unwrap() + to.len();
            run(s, |n, s| carry(n, s, to, copied))
        };
        assert_eq!(carried("one «two »three.", ".", false), "one three.«two »");
        assert_eq!(carried("one «two »three.", ".", true), "one two three.«two »");
        assert_eq!(carried("a «b» c", "b", false), "nothing");
        // Words take care of the spaces around them.
        assert_eq!(carried("one «two» three four.", "three", false), "one three «two» four.");
        assert_eq!(carried("one «two» three four.", "three ", false), "one three «two» four.");
        assert_eq!(carried("one three, «two».", "one", false), "one «two» three,.");
        assert_eq!(carried("«two» one (three)", " (", false), "one («two» three)");
        assert_eq!(carried("t«w»o one", "one", false), "to one«w»");
        assert_eq!(carried("`a` «b» c\n\n```\nxy\n```", "x", false), "`a` c\n\n```\nx«b»y\n```");
        assert_eq!(carried("- «a\n- b»\n\nend.", ".", false), "\n\nend.«- a\n- b»");
        // A line of a table stays in one piece.
        let row = carried("| x | y |\n|---|---|\n| a | b |\n\n«p|q»", "a", false);
        assert!(row.contains("| a«p\\|q» | b |"), "{row}");
    }

    #[test]
    fn properties_are_added_and_left() {
        let add = |s: &str| run(s, |n, _| Some(add_property(n)));
        assert_eq!(add("Te¦xt"), "---\n¦\n---\nText");
        assert_eq!(add("---\na: b\n---\nTe¦xt"), "---\na: b\n¦\n---\nText");
        assert_eq!(add("---\na: b\n\n---\nTe¦xt"), "---\na: b\n¦\n---\nText");
        assert_eq!(add("---\n---\nTe¦xt"), "---\n¦\n---\nText");
        let enter = |s: &str| run(s, |n, s| Some(newline(n, s, false)));
        assert_eq!(enter("---\na: b¦\n---\nText"), "---\na: b\n¦\n---\nText");
        assert_eq!(enter("---\na: b\n¦\n---\nText"), "---\na: b\n---\n¦Text");
        assert_eq!(enter("---\n¦\n---\nText"), "¦Text");
        assert_eq!(enter("---\na: b\n¦\n---"), "---\na: b\n---\n¦");
        assert_eq!(enter("---\n¦\n---"), "¦");
        assert_eq!(enter("---\na:\n  - b¦\n---"), "---\na:\n  - b\n  - ¦\n---");
        assert_eq!(enter("---\na:\n  - b\n  - ¦\n---"), "---\na:\n  - b\n¦\n---");
        assert_eq!(backspace("---\n¦\n---\nText"), "¦Text");
        assert_eq!(backspace("---\na: b\n¦\n---\nText"), "---\na: b¦\n---\nText");
    }

    #[test]
    fn backspace_takes_structure_away_step_by_step() {
        assert_eq!(backspace("- a\n\t- ¦b"), "- a\n- ¦b");
        assert_eq!(backspace("- a\n- ¦b"), "- a\n¦b");
        assert_eq!(backspace("a\n¦b"), "a¦b");
        assert_eq!(backspace("- [ ] ¦b"), "¦b");
        assert_eq!(backspace("## ¦b"), "¦b");
        assert_eq!(backspace("> ¦a"), "¦a");
        assert_eq!(backspace("> a\n> ¦b"), "> a¦b");
        assert_eq!(backspace("> [!tip] ¦T"), "> ¦T");
        assert_eq!(backspace("- a\n  ¦b"), "- a¦b");
        assert_eq!(backspace("(¦)"), "¦");
        assert_eq!(backspace("**¦**"), "*¦");
        assert_eq!(backspace("za\u{17c}¦"), "za¦");
        assert_eq!(backspace("a«b\nc»d"), "a¦d");
        assert_eq!(backspace("¦a"), "¦a");
        assert_eq!(run("- one two¦", |n, s| Some(delete(n, s, Unit::Word, false))), "- one ¦");
        assert_eq!(run("- one¦ two", |n, s| Some(delete(n, s, Unit::Line, false))), "- ¦ two");
        assert_eq!(run("a¦\n- b", |n, s| Some(delete(n, s, Unit::Char, true))), "a¦b");
        assert_eq!(run("a¦", |n, s| Some(delete(n, s, Unit::Char, true))), "a¦");
    }

    #[test]
    fn tab_moves_items_with_their_children() {
        let deeper = |s: &str| run(s, |n, s| indent(n, s, true));
        let back = |s: &str| run(s, |n, s| indent(n, s, false));
        assert_eq!(deeper("- a\n- b¦\n  - c\n- d"), "- a\n  - b¦\n    - c\n- d");
        assert_eq!(deeper("- a¦"), "nothing");
        assert_eq!(deeper("1. a\n2. b¦\n3. c"), "1. a\n\t1. b¦\n2. c");
        assert_eq!(deeper("- a\n   - x\n- b¦"), "- a\n   - x\n   - b¦");
        assert_eq!(back("- a\n\t- b¦\n\t\t- c"), "- a\n- b¦\n\t- c");
        assert_eq!(back("1. a\n   1. b¦\n2. c"), "1. a\n2. b¦\n3. c");
        assert_eq!(deeper("- a\n«- b\n- c»"), "- a\n\t«- b\n\t- c»");
        assert_eq!(deeper("> - a\n> - b¦"), "> - a\n> \t- b¦");
        assert_eq!(deeper("```\n«a\nb»\n```"), "```\n    «a\n    b»\n```");
        assert_eq!(deeper("a¦b"), "a\t¦b");
        assert_eq!(deeper("- a\n¦b"), "- a\n  ¦b");
    }

    #[test]
    fn formatting_toggles_around_words_and_selections() {
        let bold = |s: &str| run(s, |n, s| Some(toggle(n, s, Mark::Bold)));
        assert_eq!(bold("a wo¦rd b"), "a **wo¦rd** b");
        assert_eq!(bold("a **wo¦rd** b"), "a wo¦rd b");
        assert_eq!(bold("a word¦ b"), "a **word¦** b");
        assert_eq!(bold("a **word¦** b"), "a **word**¦ b");
        assert_eq!(bold("a ¦ b"), "a **¦** b");
        assert_eq!(bold("a **¦** b"), "a ¦ b");
        assert_eq!(bold("a« word »b"), "a« **word** »b");
        assert_eq!(bold("a« **word** »b"), "a« word »b");
        assert_eq!(bold("a **«word»** b"), "a «word» b");
        assert_eq!(bold("a «**word**» b"), "a «word» b");
        assert_eq!(bold("x **a «b** c» d"), "x **a «b c»** d");
        assert_eq!(bold("- «one\n- two»"), "- **«one**\n- **two»**");
        assert_eq!(bold("- **«one**\n- **two»**"), "- «one\n- two»");
        assert_eq!(bold("«one *two*»"), "**«one *two*»**");
        assert_eq!(bold("|a|\n|-|\n|b «c» d|"), "|a|\n|-|\n|b **«c»** d|");
        let code = |s: &str| run(s, |n, s| Some(toggle(n, s, Mark::Code)));
        assert_eq!(code("«a» b"), "`«a»` b");
        let (b, s) = read("**a¦b** c");
        let m = model(b.text());
        assert!(has(&Note { text: b.text(), model: &m }, &s, Mark::Bold));
        assert!(!has(&Note { text: b.text(), model: &m }, &s, Mark::Italic));
    }

    #[test]
    fn lines_turn_into_other_blocks() {
        let to = |s: &str, t: Turn| run(s, |n, s| Some(turn(n, s, t)));
        assert_eq!(to("a¦b", Turn::Heading(2)), "## a¦b");
        assert_eq!(to("# a¦b", Turn::Heading(2)), "## a¦b");
        assert_eq!(to("## a¦b", Turn::Heading(2)), "a¦b");
        assert_eq!(to("- [x] a¦b", Turn::Heading(1)), "# a¦b");
        assert_eq!(to("«a\n\nb»", Turn::Bullet), "- «a\n\n- b»");
        assert_eq!(to("«a\n- b»", Turn::Number), "1. «a\n2. b»");
        assert_eq!(to("- a\n  - b¦", Turn::Task), "- a\n  - [ ] b¦");
        assert_eq!(to("- «a\n- b»", Turn::Bullet), "«a\nb»");
        assert_eq!(to("«a\nb»", Turn::Quote), "> «a\n> b»");
        assert_eq!(to("> «a\n> b»", Turn::Quote), "«a\nb»");
        assert_eq!(to("¦", Turn::Task), "- [ ] ¦");
        let task = |s: &str| run(s, |n, s| Some(toggle_task(n, s, HOW)));
        assert_eq!(task("- [ ] a¦"), "- [x] a¦");
        assert_eq!(task("- [x] a¦"), "- [ ] a¦");
        assert_eq!(task("«- [x] a\n- [ ] b»"), "«- [x] a\n- [x] b»");
        assert_eq!(task("1. a¦"), "1. [ ] a¦");
    }

    #[test]
    fn lines_move_and_copy() {
        let down = |s: &str| run(s, |n, s| move_lines(n, s[0], true));
        let up = |s: &str| run(s, |n, s| move_lines(n, s[0], false));
        assert_eq!(down("a¦\nb\nc"), "b\na¦\nc");
        assert_eq!(up("a\nb¦\nc"), "b¦\na\nc");
        assert_eq!(down("- a¦\n  - x\n- b\n  - y\n- c"), "- b\n  - y\n- a¦\n  - x\n- c");
        assert_eq!(up("- a\n  - x\n- b¦\n  - y"), "- b¦\n  - y\n- a\n  - x");
        assert_eq!(down("1. a¦\n2. b"), "1. b\n2. a¦");
        assert_eq!(up("¦a"), "nothing");
        assert_eq!(down("a¦"), "nothing");
        assert_eq!(run("a¦b\nc", |n, s| Some(duplicate(n, s))), "ab\na¦b\nc");
        assert_eq!(run("«a»b", |n, s| Some(duplicate(n, s))), "a«a»b");
        assert_eq!(run("a\nb¦\nc", |n, s| Some(delete_lines(n, s))), "a\n¦c");
        assert_eq!(run("a\nb¦", |n, s| Some(delete_lines(n, s))), "a¦");
    }

    #[test]
    fn paste_fits_its_surroundings() {
        let put = |s: &str, t: &str| run(s, |n, s| Some(paste(n, s, t)));
        assert_eq!(put("«word» b", "https://x.y"), "[word](https://x.y)¦ b");
        assert_eq!(put("«https://a.b»", "https://x.y"), "https://x.y¦");
        assert_eq!(put("- ¦", "- a\r\n- b"), "- a\n- b¦");
        assert_eq!(put("- x\n\t- ¦", "- a\n- b"), "- x\n\t- a\n\t- b¦");
        assert_eq!(put("> ¦x", "a\nb"), "> ¦x".replace('¦', "a\n> b¦"));
        assert_eq!(put("|a|\n|-|\n|¦|", "x|y\nz"), "|a|\n|-|\n|x\\|y<br>z¦|");
        assert_eq!(put("¦\n¦", "a\nb"), "a¦\nb¦");
        let taken = |s: &str| {
            let (b, sels) = read(s);
            let m = model(b.text());
            copy(&Note { text: b.text(), model: &m }, &sels).0
        };
        assert_eq!(taken("a\n- b¦\nc"), "- b\n");
        assert_eq!(taken("- «a\n- b»"), "- a\n- b");
        assert_eq!(taken("- «a»"), "a");
    }

    #[test]
    fn blocks_get_lines_of_their_own() {
        let add = |s: &str| run(s, |n, s| Some(insert_block(n, s[0], "```\n\n```", 4)));
        assert_eq!(add("¦"), "```\n¦\n```");
        assert_eq!(add("a¦b"), "ab\n\n```\n¦\n```");
        assert_eq!(add("> ¦"), "> ```\n> ¦\n> ```");
    }

    #[test]
    fn next_occurrences_are_added() {
        let next = |s: &str| {
            let (b, sels) = read(s);
            select_next(b.text(), &sels).map(|s| write(&b, &s))
        };
        assert_eq!(next("a¦b x ab").as_deref(), Some("«ab» x ab"));
        assert_eq!(next("«ab» x ab ab").as_deref(), Some("«ab» x «ab» ab"));
        assert_eq!(next("ab «ab»").as_deref(), Some("«ab» «ab»"));
        assert_eq!(next("«ab»"), None);
    }

    #[test]
    fn random_commands_keep_the_note_consistent() {
        let start = "# T\n- a **b**\n\t1. [ ] c\n> [!tip] x\n> y\n\n|a|b|\n|-|-|\n|c|d|\n```\nz\n```\n\u{17c}\u{f3}\u{142}w";
        let mut rng = 5u64;
        let mut next = |n: usize| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % n as u64) as usize
        };
        for _ in 0..400 {
            let mut b = Buffer::new(start.into());
            let mut sels = vec![Sel::at(0)];
            for _ in 0..25 {
                let m = model(b.text());
                let count = 1 + next(3);
                sels = (0..count)
                    .map(|_| {
                        let (x, y) = (b.floor(next(b.len() + 1)), b.floor(next(b.len() + 1)));
                        if next(2) == 0 { Sel::at(x) } else { Sel::new(x, y) }
                    })
                    .collect();
                buffer::normalize(&mut sels, b.len());
                let n = Note { text: b.text(), model: &m };
                let keys = ["*", "`", "[", "]", " ", "x", "|", "=", "\u{142}"];
                let edit = match next(14) {
                    0..3 => Some(insert(&n, &sels, keys[next(keys.len())])),
                    3 => Some(newline(&n, &sels, false)),
                    4 => Some(newline(&n, &sels, true)),
                    5 => Some(delete(&n, &sels, Unit::Char, next(2) == 0)),
                    6 => Some(delete(&n, &sels, Unit::Word, next(2) == 0)),
                    7 => indent(&n, &sels, next(2) == 0),
                    8 => Some(toggle(&n, &sels, Mark::Bold)),
                    9 => Some(turn(&n, &sels, [Turn::Task, Turn::Number, Turn::Quote][next(3)])),
                    10 => move_lines(&n, sels[0], next(2) == 0),
                    11 => Some(paste(&n, &sels, "- p\n- \u{105}")),
                    12 => Some(duplicate(&n, &sels)),
                    _ => Some(delete_lines(&n, &sels)),
                };
                let Some(edit) = edit else { continue };
                b.apply(edit, &mut sels, 0.0);
                assert!(
                    sels.iter().all(|s| b.text().is_char_boundary(s.head)
                        && b.text().is_char_boundary(s.anchor))
                );
                let m = model(b.text());
                let lines: Vec<usize> = (0..m.lines.len()).collect();
                let fix = renumber(&Note { text: b.text(), model: &m }, &lines);
                b.apply(Edit::new(fix).kind(Kind::Follow), &mut sels, 0.0);
            }
            while b.undo(&mut sels) {}
            assert_eq!(b.text(), start);
        }
    }
}
