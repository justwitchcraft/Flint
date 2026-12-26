//! Searches all notes.
//!
//! Every word of a query has to be in the name or the text of a note. Quotes keep words together,
//! `-word` must be missing, `a OR b` needs one of them, and parentheses group. Names with a colon,
//! such as `tag:`, `path:` or `line:`, limit where to look. Queries written for Obsidian work too.

use crate::date;
use crate::edit::shown::{Shown, show};
use crate::edit::{Look, inline};
use crate::find::{Options, Pattern, fold};
use crate::graph::Web;
use crate::md;
use crate::tasks;
use crate::vault::{Note, Vault, is_note};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Matches of each word that are listed of a note. Those after them are not even counted.
const KEPT: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sort {
    /// Notes with a matching name first, then the ones that changed last.
    #[default]
    Best,
    Name,
    Changed,
}

/// Where a word is looked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    /// In the name and the text.
    Any,
    Text,
    Name,
    Path,
    Tag,
}

/// Parts of a note that can be searched one by one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Line,
    /// Lines without an empty one between them.
    Block,
    /// A heading and what follows until the next one.
    Section,
    /// The text of a task that is done, open, or either.
    Task(Option<bool>),
}

#[derive(Clone, Debug)]
enum Node {
    Find(Field, Pattern),
    Tag(String),
    Property(String, Option<Pattern>),
    In(Part, Option<Box<Node>>),
    Not(Box<Node>),
    All(Vec<Node>),
    Any(Vec<Node>),
}

impl Node {
    /// Reading the text of a note takes longer than looking at what is known about it.
    fn slow(&self) -> bool {
        !matches!(
            self,
            Self::Tag(_) | Self::Property(..) | Self::Find(Field::Path | Field::Name, _)
        )
    }
}

enum Prefix {
    Field(Field),
    Part(Part),
    Case(bool),
}

const PREFIXES: &[(&str, Prefix)] = &[
    ("tag:", Prefix::Field(Field::Tag)),
    ("file:", Prefix::Field(Field::Name)),
    ("path:", Prefix::Field(Field::Path)),
    ("content:", Prefix::Field(Field::Text)),
    ("line:", Prefix::Part(Part::Line)),
    ("block:", Prefix::Part(Part::Block)),
    ("section:", Prefix::Part(Part::Section)),
    ("task-todo:", Prefix::Part(Part::Task(Some(false)))),
    ("task-done:", Prefix::Part(Part::Task(Some(true)))),
    ("task:", Prefix::Part(Part::Task(None))),
    ("match-case:", Prefix::Case(true)),
    ("ignore-case:", Prefix::Case(false)),
];

/// The most useful things to type, for the panel to offer.
pub const HINTS: &[(&str, &str)] = &[
    ("\"two words\"", "next to each other"),
    ("-word", "without it"),
    ("one OR two", "either of them"),
    ("tag:name", "and the tags below it"),
    ("path:folder", "or part of a name"),
    ("line:(one two)", "both in one line"),
    ("task-todo:", "open tasks"),
    ("[status:done]", "a property"),
    ("/colou?r/", "a regular expression"),
];

/// What to look for, ready to be compared with notes.
#[derive(Clone, Debug, Default)]
pub struct Query {
    root: Option<Node>,
    /// The query without accents and case, to compare it with names.
    plain: String,
}

struct Parser<'a> {
    rest: &'a str,
    field: Field,
    case: bool,
    error: Option<String>,
}

fn group(mut nodes: Vec<Node>, all: bool) -> Option<Node> {
    if nodes.len() < 2 {
        return nodes.pop();
    }
    nodes.sort_by_key(Node::slow);
    Some(if all { Node::All(nodes) } else { Node::Any(nodes) })
}

/// Where a quote or a regular expression ends.
fn closing(text: &str, mark: char) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().find_map(|(i, c)| {
        let after = text[i + c.len_utf8()..].chars().next();
        let last = mark == '"' || after.is_none_or(|c| c.is_whitespace() || c == ')');
        let end = c == mark && !escaped && last;
        escaped = c == '\\' && !escaped;
        end.then_some(i)
    })
}

impl<'a> Parser<'a> {
    /// What follows an `OR` that stands on its own.
    fn or(&self) -> Option<&'a str> {
        let rest = self.rest.strip_prefix("OR")?;
        (rest.is_empty() || rest.starts_with([' ', '('])).then_some(rest)
    }

    /// Whether there is nothing to read before the next space or the end of a group.
    fn ended(&self) -> bool {
        self.rest.chars().next().is_none_or(|c| c.is_whitespace() || c == ')')
    }

    /// `a b OR c d`
    fn any(&mut self) -> Option<Node> {
        let mut sides = Vec::new();
        loop {
            sides.extend(self.all());
            let Some(rest) = self.or() else { return group(sides, false) };
            self.rest = rest;
        }
    }

    /// `a b`
    fn all(&mut self) -> Option<Node> {
        let mut nodes = Vec::new();
        loop {
            self.rest = self.rest.trim_start();
            if self.ended() || self.or().is_some() {
                return group(nodes, true);
            }
            nodes.extend(self.one());
        }
    }

    fn one(&mut self) -> Option<Node> {
        let rest = self.rest;
        if let Some(after) = rest.strip_prefix('-') {
            self.rest = after;
            if !self.ended() {
                return self.one().map(|n| Node::Not(Box::new(n)));
            }
            self.rest = rest;
        }
        if let Some(after) = rest.strip_prefix('(') {
            self.rest = after;
            let inner = self.any();
            self.rest = self.rest.strip_prefix(')').unwrap_or(self.rest);
            return inner;
        }
        let named =
            |name: &str| rest.get(..name.len()).is_some_and(|r| r.eq_ignore_ascii_case(name));
        if let Some((name, prefix)) = PREFIXES.iter().find(|(name, _)| named(name)) {
            self.rest = &rest[name.len()..];
            return self.limited(prefix);
        }
        self.property().or_else(|| self.word())
    }

    /// What follows a name with a colon.
    fn limited(&mut self, prefix: &Prefix) -> Option<Node> {
        let before = (self.field, self.case);
        match prefix {
            Prefix::Field(f) => self.field = *f,
            Prefix::Part(_) => self.field = Field::Text,
            Prefix::Case(c) => self.case = *c,
        }
        let inner = if self.ended() { None } else { self.one() };
        (self.field, self.case) = before;
        match prefix {
            // Without anything else this finds all tasks.
            Prefix::Part(p @ Part::Task(_)) => Some(Node::In(*p, inner.map(Box::new))),
            Prefix::Part(p) => inner.map(|n| Node::In(*p, Some(Box::new(n)))),
            Prefix::Field(_) | Prefix::Case(_) => inner,
        }
    }

    /// `[name]` or `[name:value]`
    fn property(&mut self) -> Option<Node> {
        let inner = self.rest.strip_prefix('[')?;
        let end = inner.find(']')?;
        let clean = |s: &str| s.trim().trim_matches('"').to_owned();
        let (name, value) = match inner[..end].split_once(':') {
            Some((n, v)) => (clean(n), clean(v)),
            None => (clean(&inner[..end]), String::new()),
        };
        // Links, callouts and the boxes of tasks are meant as they are.
        if name.chars().count() < 2 || !name.starts_with(char::is_alphanumeric) {
            return None;
        }
        self.rest = &inner[end + 1..];
        let options = Options { case: self.case, ..Default::default() };
        let value = Pattern::new(&value, options).ok().flatten();
        Some(Node::Property(name.to_lowercase(), value))
    }

    fn word(&mut self) -> Option<Node> {
        let rest = self.rest;
        if let Some(inner) = rest.strip_prefix('"') {
            // A quote that is still being typed goes on to the end.
            let end = closing(inner, '"').unwrap_or(inner.len());
            self.rest = inner.get(end + 1..).unwrap_or("");
            return self.find(&inner[..end].replace("\\\"", "\""), false);
        }
        if let Some(inner) = rest.strip_prefix('/')
            && let Some(end) = closing(inner, '/')
        {
            self.rest = &inner[end + 1..];
            return self.find(&inner[..end], true);
        }
        let link = rest.starts_with("[[").then(|| rest.find("]]")).flatten();
        // Parentheses inside a word belong to it.
        let mut depth = 0;
        let end = rest.find(|c: char| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c.is_whitespace() || depth < 0
        });
        let end = link.map(|i| i + 2).or(end).unwrap_or(rest.len());
        self.rest = &rest[end..];
        let word = &rest[..end];
        match md::tag_ranges(word).first() {
            Some(r) if *r == (0..end) && self.field != Field::Name => Self::tag(word),
            _ => self.find(word, false),
        }
    }

    fn tag(word: &str) -> Option<Node> {
        let name = word.trim_start_matches('#').trim_end_matches('/').to_lowercase();
        (!name.is_empty()).then_some(Node::Tag(name))
    }

    fn find(&mut self, text: &str, regex: bool) -> Option<Node> {
        if self.field == Field::Tag && !regex {
            return Self::tag(text);
        }
        match Pattern::new(text, Options { case: self.case, word: false, regex }) {
            Ok(p) => p.map(|p| Node::Find(self.field, p)),
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
}

/// Splits part of a text into lines without their line breaks.
fn lines(text: &str, within: Range<usize>) -> impl Iterator<Item = Range<usize>> {
    let mut at = within.start;
    text[within].split_inclusive('\n').map(move |l| {
        let start = at;
        at += l.len();
        start..start + l.trim_end_matches(['\n', '\r']).len()
    })
}

/// Places in a note that match.
#[derive(Default)]
struct Matches {
    name: Vec<Range<usize>>,
    text: Vec<Range<usize>>,
    /// There are more matches than those.
    more: bool,
}

struct Finder<'a> {
    note: &'a Note,
    name: &'a str,
    /// Matches of each word to keep.
    most: usize,
    /// Leaves out tags and other things that only limit the search.
    words: bool,
}

impl Finder<'_> {
    /// Whether a node matches the note, or the given part of its text. Adds what matched.
    fn check(&self, node: &Node, part: Option<&Range<usize>>, out: &mut Matches) -> bool {
        let text = &self.note.text;
        let range = part.cloned().unwrap_or(0..text.len());
        match node {
            Node::Find(field, p) => {
                let mut ok = false;
                if part.is_none() && matches!(field, Field::Any | Field::Name) {
                    let found = p.all(self.name);
                    ok |= !found.is_empty();
                    out.name.extend(found);
                }
                if *field == Field::Path && part.is_none() {
                    ok |= p.is_match(&crate::vault::slashed(&self.note.path));
                }
                if matches!(field, Field::Any | Field::Text) {
                    let before = out.text.len();
                    let mut at = range.start;
                    while let Some(m) = p.next(&text[..range.end], at) {
                        ok = true;
                        at = m.end;
                        if out.text.len() - before == self.most {
                            out.more = true;
                            break;
                        }
                        out.text.push(m);
                    }
                }
                ok |= *field == Field::Tag && self.note.info.tags.iter().any(|t| p.is_match(t));
                ok
            }
            Node::Tag(want) => {
                let same = |tag: &str| {
                    let tag = tag.to_lowercase();
                    tag.strip_prefix(want.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                };
                if !self.note.info.tags.iter().any(|t| same(t)) {
                    return false;
                }
                let before = out.text.len();
                for l in lines(text, range).filter(|l| text[l.clone()].contains('#')) {
                    for r in md::tag_ranges(&text[l.clone()]) {
                        if same(&text[l.start + r.start + 1..l.start + r.end]) {
                            out.text.push(l.start + r.start..l.start + r.end);
                        }
                    }
                }
                // Tags of the whole note are listed among its properties.
                let ok = part.is_none() || out.text.len() > before;
                if self.words {
                    out.text.truncate(before);
                }
                ok
            }
            Node::Property(name, value) => {
                let Some(yaml) = md::front_matter(text).0.filter(|_| part.is_none()) else {
                    return false;
                };
                let fits =
                    |v: &Vec<&str>| value.as_ref().is_none_or(|p| v.iter().any(|v| p.is_match(v)));
                let named = |key: &str| key.trim().to_lowercase() == *name;
                let ok = md::properties(yaml).iter().any(|(k, v)| named(k) && fits(v));
                let first = text.find('\n').map_or(0, |i| i + 1);
                let mut all = lines(text, first..first + yaml.len());
                let key =
                    |l: &Range<usize>| text[l.clone()].split_once(':').is_some_and(|k| named(k.0));
                if ok && let Some(line) = all.find(key) {
                    out.text.push(line.start..line.start);
                }
                ok
            }
            Node::In(kind, inner) => {
                let mut ok = false;
                for r in self.parts(*kind, range) {
                    if let Some(node) = inner {
                        ok |= self.check(node, Some(&r), out);
                        continue;
                    }
                    ok = true;
                    out.text.push(r.start..r.start);
                }
                ok
            }
            Node::Not(inner) => !self.check(inner, part, &mut Matches::default()),
            Node::All(nodes) => {
                let before = (out.name.len(), out.text.len());
                let ok = nodes.iter().all(|n| self.check(n, part, out));
                if !ok {
                    out.name.truncate(before.0);
                    out.text.truncate(before.1);
                }
                ok
            }
            Node::Any(nodes) => {
                // All of them have to be looked at to point out every match.
                let hits = nodes.iter().filter(|n| self.check(n, part, out));
                hits.count() > 0
            }
        }
    }

    fn parts(&self, part: Part, within: Range<usize>) -> Vec<Range<usize>> {
        let (text, info) = (&self.note.text, &self.note.info);
        match part {
            Part::Line => lines(text, within).collect(),
            Part::Block => {
                let mut out: Vec<Range<usize>> = Vec::new();
                let mut open = false;
                for l in lines(text, within) {
                    let filled = !text[l.clone()].trim().is_empty();
                    match out.last_mut() {
                        Some(b) if open && filled => b.end = l.end,
                        _ if filled => out.push(l),
                        _ => {}
                    }
                    open = filled;
                }
                out
            }
            Part::Section => {
                let inside = info.headings.iter().map(|h| h.offset).filter(|o| within.contains(o));
                let mut cuts: Vec<usize> = std::iter::once(within.start).chain(inside).collect();
                cuts.push(within.end);
                cuts.windows(2).map(|w| w[0]..w[1]).filter(|r| !r.is_empty()).collect()
            }
            Part::Task(done) => {
                let wanted = info
                    .tasks
                    .iter()
                    .filter(|t| within.contains(&t.mark) && done.is_none_or(|done| done == t.done));
                let after = |t: &md::Task| {
                    let end = text[t.mark..].find('\n').map_or(text.len(), |i| t.mark + i);
                    let start = text[t.mark..end].find(']').map_or(end, |i| t.mark + i + 1);
                    let space = text[start..end].len() - text[start..end].trim_start().len();
                    start + space..start.max(end)
                };
                wanted.map(after).collect()
            }
        }
    }
}

/// A line of a note and the places in it that matched. All positions are those in the note.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    pub marks: Vec<Range<usize>>,
}

/// A note with places that matter.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// Places in the name of the note.
    pub name: Vec<Range<usize>>,
    pub lines: Vec<Line>,
    /// How many places there are in the text, and whether that is not all of them.
    pub count: usize,
    pub more: bool,
}

/// Sorts ranges and joins those that overlap.
fn tidy(ranges: &mut Vec<Range<usize>>) {
    ranges.sort_by_key(|r| (r.start, r.end));
    ranges.dedup_by(|next, last| {
        let joined = next.start < last.end || *next == *last;
        if joined {
            last.end = last.end.max(next.end);
        }
        joined
    });
}

impl Found {
    pub fn new(note: &Note, mut marks: Vec<Range<usize>>) -> Self {
        tidy(&mut marks);
        let (text, count) = (&note.text, marks.len());
        let mut lines: Vec<Line> = Vec::new();
        for m in marks {
            match lines.last_mut() {
                Some(l) if m.start <= l.end => l.marks.push(m.start..m.end.min(l.end)),
                _ => {
                    let start = text[..m.start].rfind('\n').map_or(0, |i| i + 1);
                    let end = text[m.start..].find('\n').map_or(text.len(), |i| m.start + i);
                    let end = start + text[start..end].trim_end_matches('\r').len();
                    let mark = m.start.min(end)..m.end.min(end);
                    lines.push(Line { start, end, marks: Vec::from([mark]) });
                }
            }
        }
        Self { path: note.path.clone(), name: Vec::new(), lines, count, more: false }
    }
}

impl Query {
    pub fn parse(text: &str, case: bool) -> Result<Self, String> {
        let mut p = Parser { rest: text, field: Field::Any, case, error: None };
        let mut nodes = Vec::new();
        loop {
            nodes.extend(p.any());
            // A parenthesis too many does no harm.
            match p.rest.strip_prefix(')') {
                Some(rest) => p.rest = rest,
                None => break,
            }
        }
        match p.error {
            Some(e) => Err(e),
            None => Ok(Self { root: group(nodes, true), plain: fold(text.trim()) }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// Looks through one note. The number tells how good the match is, the lower the better.
    fn check(&self, note: &Note) -> Option<(u8, Found)> {
        let name = note.name();
        let mut m = Matches::default();
        let finder = Finder { note, name: &name, most: KEPT, words: false };
        if !finder.check(self.root.as_ref()?, None, &mut m) {
            return None;
        }
        tidy(&mut m.name);
        let mut found = Found::new(note, m.text);
        let title = |l: &Line| md::heading_level(&note.text[l.start..l.end]).is_some();
        let rank = match m.name.first() {
            Some(_) if fold(&name) == self.plain => 0,
            Some(first) if first.start == 0 => 1,
            Some(_) => 2,
            None if found.lines.iter().any(title) => 3,
            None => 4,
        };
        found.name = m.name;
        found.more = m.more;
        Some((rank, found))
    }

    /// Whether this finds a note.
    pub fn fits(&self, note: &Note) -> bool {
        let name = note.name();
        let finder = Finder { note, name: &name, most: 1, words: false };
        self.root.as_ref().is_none_or(|r| finder.check(r, None, &mut Matches::default()))
    }

    /// Every match in the text of a note.
    pub fn places(&self, note: &Note) -> Vec<Range<usize>> {
        self.matches(note, false)
    }

    fn matches(&self, note: &Note, words: bool) -> Vec<Range<usize>> {
        let mut m = Matches::default();
        let name = note.name();
        if let Some(root) = &self.root {
            Finder { note, name: &name, most: usize::MAX, words }.check(root, None, &mut m);
        }
        m.text.retain(|r| !r.is_empty());
        tidy(&mut m.text);
        m.text
    }

    /// The text to look for, if something else can be put in its place: there has to be exactly
    /// one, next to names with a colon that limit where it is looked for.
    pub fn replaceable(&self) -> Result<&Pattern, &'static str> {
        fn collect<'a>(node: &'a Node, out: &mut Vec<&'a Pattern>) {
            match node {
                Node::Find(Field::Any | Field::Text, p) => out.push(p),
                Node::In(_, Some(inner)) => collect(inner, out),
                Node::All(nodes) | Node::Any(nodes) => nodes.iter().for_each(|n| collect(n, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        self.root.iter().for_each(|n| collect(n, &mut found));
        match found[..] {
            [one] => Ok(one),
            [] => Err("There is no text to replace"),
            _ => Err("Put the words in quotes to replace them"),
        }
    }

    /// The text of a note after replacing the matches that `only` allows, and how many there were.
    pub fn replace(
        &self,
        note: &Note,
        with: &str,
        only: impl Fn(&Range<usize>) -> bool,
    ) -> Option<(String, usize)> {
        let pattern = self.replaceable().ok()?;
        let mut places = self.matches(note, true);
        places.retain(only);
        let mut text = note.text.clone();
        for r in places.iter().rev() {
            text.replace_range(r.clone(), &pattern.replacement(&note.text, r, with));
        }
        (!places.is_empty()).then_some((text, places.len()))
    }

    pub fn run(&self, vault: &Vault, sort: Sort) -> Vec<Found> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut found = everywhere(vault, |n| self.check(n));
        let changed = |f: &Found| Reverse(vault.notes.get(&f.path).and_then(|n| n.modified));
        match sort {
            Sort::Best => found.sort_by_key(|(rank, f)| (*rank, changed(f))),
            Sort::Changed => found.sort_by_key(|(_, f)| changed(f)),
            Sort::Name => found.sort_by_cached_key(|(_, f)| fold(&crate::vault::stem(&f.path))),
        }
        found.into_iter().map(|f| f.1).collect()
    }
}

/// Calls a function for every note, on all cores.
pub fn everywhere<T: Send>(vault: &Vault, f: impl Fn(&Note) -> Option<T> + Sync) -> Vec<T> {
    let notes: Vec<&Note> = vault.notes.values().collect();
    let cores = std::thread::available_parallelism().map_or(1, usize::from).min(8);
    let size = notes.len().div_ceil(cores).max(64);
    std::thread::scope(|s| {
        let f = &f;
        let parts = notes.chunks(size);
        let jobs: Vec<_> = parts
            .map(|p| s.spawn(move || p.iter().filter_map(|n| f(n)).collect::<Vec<_>>()))
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
    })
}

/// Notes that link to `path`, with the lines the links are on.
pub fn backlinks(vault: &Vault, web: &Web, path: &Path) -> Vec<Found> {
    // Only notes are part of the web, but other files have links to them as well.
    let note = is_note(path);
    let from: Vec<&Note> = if note {
        web.leading_to(path).filter_map(|p| vault.notes.get(p)).collect()
    } else {
        vault.notes.values().collect()
    };
    let found = from.into_iter().filter_map(|n| {
        let mine = |l: &&md::Link| match note {
            true => vault.resolve(&l.target, &n.path).as_deref() == Some(path),
            false => vault.leads_to(l, &n.path, path),
        };
        let marks: Vec<_> = n.info.links.iter().filter(mine).map(|l| l.range.clone()).collect();
        (!marks.is_empty()).then(|| Found::new(n, marks))
    });
    found.collect()
}

/// A line as it reads, without Markdown symbols and not longer than needed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snippet {
    pub text: String,
    /// The matches. There is one for each of those in the line, even if it is cut off.
    pub marks: Vec<Range<usize>>,
    /// Whether it is a task, and if so, whether that is done.
    pub task: Option<bool>,
    pub heading: bool,
}

/// Where the text of a line begins, after the symbols for quotes, lists, tasks and headings.
fn body(line: &str) -> usize {
    let mut at = 0;
    loop {
        let rest = line[at..].trim_start();
        at = line.len() - rest.len();
        if rest.starts_with('>') {
            at += 1;
            continue;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let mark = match rest.as_bytes().get(digits) {
            Some(b'-' | b'*' | b'+') if digits == 0 => 1,
            Some(b'.' | b')') if (1..10).contains(&digits) => digits + 1,
            _ => 0,
        };
        if mark > 0 && rest[mark..].starts_with([' ', '\t']) {
            at += mark;
        } else if let Some(end) = rest.strip_prefix("[!").and_then(|r| r.find(']')) {
            // The kind of a callout, which its title follows.
            let after = &rest[end + 3..];
            return line.len() - after.strip_prefix(['+', '-']).unwrap_or(after).len();
        } else if rest.starts_with('|') {
            return at + 1;
        } else if let Some(level) = md::heading_level(rest) {
            return at + usize::from(level);
        } else {
            return at;
        }
    }
}

impl Snippet {
    pub fn new(text: &str, line: &Line) -> Self {
        let raw = &text[line.start..line.end];
        let task = md::task_mark(raw);
        let skip = match task {
            Some((at, mark)) => at + mark.len_utf8() + 1,
            None => body(raw),
        };
        let skip = raw.len() - raw[skip..].trim_start().len();
        let content = raw[skip..].trim_end();
        let row = raw.trim_start().starts_with('|');
        let content = content.strip_suffix('|').filter(|_| row).unwrap_or(content).trim_end();
        let elems = inline::parse(content, &HashMap::new());
        let all = 0..content.len();
        let shown = show(Shown::default(), content, &elems, all, skip, Look::Read, |_| false);
        let marks = |s: &Shown| -> Vec<Range<usize>> {
            let place = |at: usize| s.map.to_shown(at - line.start);
            line.marks.iter().map(|m| place(m.start)..place(m.end)).collect()
        };
        let mut out = Self {
            marks: marks(&shown),
            text: shown.text,
            task: task.map(|t| t.1 != ' '),
            heading: md::heading_level(raw).is_some(),
        };
        // Matches in something that is not shown, such as an address, need the source.
        if line.marks.iter().zip(&out.marks).any(|(m, s)| !m.is_empty() && s.is_empty()) {
            let start = raw.len() - raw.trim_start().len();
            let plain = Shown::plain(raw[start..].trim_end(), start, 0);
            out = Self { marks: marks(&plain), text: plain.text, task: None, heading: false };
        }
        out.shorten();
        out
    }

    /// The same with the dates of tasks as words, such as "Tomorrow". A date that someone looked
    /// for stays as it is.
    pub fn with_days(mut self, today: NaiveDate) -> Self {
        for s in tasks::stamps(&self.text).into_iter().rev() {
            let old = s.date.end;
            if self.marks.iter().any(|m| m.start < old && s.date.start < m.end) {
                continue;
            }
            let day = date::short(s.day, today);
            let new = s.date.start + day.len();
            self.text.replace_range(s.date, &day);
            for m in self.marks.iter_mut().filter(|m| m.start >= old) {
                *m = m.start - old + new..m.end - old + new;
            }
        }
        self
    }

    /// Keeps what is near the first match of a long line.
    fn shorten(&mut self) {
        const BEFORE: usize = 28;
        const MOST: usize = 200;
        let first = self.marks.first().map_or(0, |m| m.start);
        let near = self.text[..first].char_indices().rev().nth(BEFORE).map_or(0, |(i, _)| i);
        if near > 8 {
            // Begins with a whole word if there is one.
            let from = self.text[near..first].find(' ').map_or(near, |i| near + i + 1);
            self.text.replace_range(..from, "\u{2026}");
            let less = from - "\u{2026}".len();
            self.marks.iter_mut().for_each(|m| *m = m.start - less..m.end - less);
        }
        if let Some((end, _)) = self.text.char_indices().nth(MOST) {
            self.text.truncate(end);
            self.text.push('\u{2026}');
            self.marks.iter_mut().for_each(|m| *m = m.start.min(end)..m.end.min(end));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, text: &str) -> Note {
        Note { path: path.into(), text: text.into(), info: md::analyze(text), modified: None }
    }

    fn vault() -> Vault {
        let mut v = Vault::default();
        for (path, text) in [
            (
                "Garden.md",
                "---\nstatus: active\ntags: [home]\n---\n# Beds\nPlant the *red* roses\n\n- [ ] buy soil\n- [x] dig beds",
            ),
            (
                "work/Plan.md",
                "Meeting about the garden #work/client\nroses\n\n## Later\nred paint, f(x) and a \"quote\"",
            ),
            (
                "work/Garden notes.md",
                "nothing\u{142}\u{f3} here, see [site](https://example.com/red)",
            ),
        ] {
            v.notes.insert(path.into(), note(path, text));
        }
        v
    }

    fn run(query: &str) -> Vec<String> {
        let q = Query::parse(query, false).unwrap();
        let found = q.run(&vault(), Sort::Name);
        found.iter().map(|f| crate::vault::stem(&f.path)).collect()
    }

    #[test]
    fn words_quotes_groups_and_exclusion() {
        assert_eq!(run("red roses"), ["Garden", "Plan"]);
        assert_eq!(run("\"about the\""), ["Plan"]);
        assert_eq!(run("garden -roses"), ["Garden notes"]);
        assert_eq!(run("soil OR paint"), ["Garden", "Plan"]);
        assert_eq!(run("(soil OR paint) -meeting"), ["Garden"]);
        assert_eq!(run("-(soil OR paint)"), ["Garden notes"]);
        assert_eq!(run("nothinglo"), ["Garden notes"], "accents are ignored");
        assert_eq!(run("f(x)"), ["Plan"]);
        assert_eq!(run("\"\\\"quote\\\"\""), ["Plan"]);
        assert_eq!(run("/pa.nt/ red"), ["Plan"]);
        assert_eq!(run("match-case:Plant"), ["Garden"]);
        assert_eq!(run("match-case:plant"), Vec::<String>::new());
        for odd in [
            "", "  ", "(", ")", "OR", "-", "\"", "a OR", "tag:", "()", "-(", "/", "[", "OR OR",
            "path:)", "\"\"",
        ] {
            let q = Query::parse(odd, false).unwrap();
            let n = q.run(&vault(), Sort::Best).len();
            assert!(n == 0 || ["a OR", "-", "/", "["].contains(&odd), "{odd:?} finds {n}");
        }
        assert!(Query::parse("/a(/", false).is_err());
    }

    #[test]
    fn names_with_a_colon_limit_the_search() {
        assert_eq!(run("tag:work"), ["Plan"]);
        assert_eq!(run("#work/client"), ["Plan"]);
        assert_eq!(run("#wor"), Vec::<String>::new());
        assert_eq!(run("tag:home"), ["Garden"], "tags among the properties count");
        assert_eq!(run("path:work garden"), ["Garden notes", "Plan"]);
        assert_eq!(run("file:garden"), ["Garden", "Garden notes"]);
        assert_eq!(run("content:garden"), ["Plan"]);
        assert_eq!(run("line:(red roses)"), ["Garden"]);
        assert_eq!(run("block:(garden roses)"), ["Plan"]);
        assert_eq!(run("section:(garden paint)"), Vec::<String>::new());
        assert_eq!(run("section:(later paint)"), ["Plan"]);
        assert_eq!(run("task-todo:"), ["Garden"]);
        assert_eq!(run("task-todo:beds"), Vec::<String>::new());
        assert_eq!(run("task-done:beds task:\"\""), ["Garden"]);
        assert_eq!(run("[status]"), ["Garden"]);
        assert_eq!(run("[status:ACTIVE]"), ["Garden"]);
        assert_eq!(run("[status:done]"), Vec::<String>::new());
        assert_eq!(run("https://example"), ["Garden notes"], "other names are only text");
    }

    #[test]
    fn best_matches_come_first() {
        let q = Query::parse("garden", false).unwrap();
        let found = q.run(&vault(), Sort::Best);
        let names: Vec<_> = found.iter().map(|f| crate::vault::stem(&f.path)).collect();
        assert_eq!(names, ["Garden", "Garden notes", "Plan"]);
        assert_eq!((found[0].name[0].clone(), found[2].count), (0..6, 1));
    }

    #[test]
    fn dates_in_snippets_are_words() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let show = |marks: &[Range<usize>], text: &str| {
            let s = Snippet { text: text.into(), marks: marks.to_vec(), ..Default::default() };
            let s = s.with_days(today);
            let marked: Vec<_> = s.marks.iter().map(|m| s.text[m.clone()].to_owned()).collect();
            (s.text, marked.join("|"))
        };
        let want = |text: &str, marks: &str| (text.to_owned(), marks.to_owned());
        let text = "Call Ann \u{1f4c5} 2026-12-25 today";
        assert_eq!(
            show(&[5..8, 25..30], text),
            want("Call Ann \u{1f4c5} Yesterday today", "Ann|today")
        );
        // Someone who looks for a date wants to see it.
        assert_eq!(show(std::slice::from_ref(&(14..18)), text), want(text, "2026"));
        assert_eq!(show(&[], "On 2026-12-25").0, "On 2026-12-25");
    }

    #[test]
    fn snippets_read_like_the_finished_note() {
        let show = |query: &str, text: &str| {
            let n = note("A.md", text);
            let q = Query::parse(query, false).unwrap();
            let f = Found::new(&n, q.places(&n));
            let s = Snippet::new(&n.text, &f.lines[0]);
            let marked: Vec<_> = s.marks.iter().map(|m| s.text[m.clone()].to_owned()).collect();
            (s.text, marked.join("|"), s.task)
        };
        let want = |text: &str, marks: &str, task| (text.to_owned(), marks.to_owned(), task);
        assert_eq!(
            show("red", "x\n> - [x] the **red** [[Rose|roses]]"),
            want("the red roses", "red", Some(true))
        );
        assert_eq!(show("one two", "## One *two* three"), want("One two three", "One|two", None));
        assert_eq!(show("example.com", "1. see [it](https://example.com)").1, "example.com");
        assert_eq!(show("roses", "[[Rose|roses]]"), want("roses", "roses", None));
        assert_eq!(show("b", "| a | **b** |"), want("a | b", "b", None));
        assert_eq!(show("beds", "> [!tip]- New beds"), want("New beds", "beds", None));
        assert_eq!(show("tip", "> [!tip]").0, "> [!tip]");
        let long = format!("{}needle {}", "word ".repeat(50), "tail ".repeat(100));
        let (text, marks, _) = show("needle", &long);
        assert!(text.starts_with("\u{2026}word") && text.ends_with('\u{2026}'), "{text}");
        assert!(marks == "needle" && text.chars().count() < 210);
    }

    #[test]
    fn replacing_changes_only_what_was_searched() {
        let n = note("A.md", "#red red\n- [ ] Red x\nred\n");
        let run = |query: &str, with: &str| {
            let q = Query::parse(query, false).unwrap();
            q.replaceable().map(|_| q.replace(&n, with, |_| true))
        };
        let want = |text: &str, n: usize| Ok(Some((text.to_owned(), n)));
        assert_eq!(run("red", "blue"), want("#blue blue\n- [ ] blue x\nblue\n", 4));
        assert_eq!(
            run("tag:red line:(match-case:Red)", "b"),
            want("#red red\n- [ ] b x\nred\n", 1)
        );
        assert_eq!(run("/(r)ed$/", "$1!"), want("#red r!\n- [ ] Red x\nr!\n", 2));
        assert_eq!(run("tag:red red", "blue"), want("#blue blue\n- [ ] blue x\nblue\n", 4));
        assert_eq!(run("tag:blue red", "b"), Ok(None));
        assert!(run("red x", "").is_err() && run("tag:red", "").is_err());
        let q = Query::parse("red", false).unwrap();
        assert_eq!(q.replace(&n, "", |r| r.start > 20).unwrap().0, "#red red\n- [ ] Red x\n\n");
    }

    #[test]
    fn lines_group_their_matches() {
        let n = note("A.md", "aa b aa\r\nb\naa");
        let f = Found::new(&n, vec![11..13, 0..2, 5..7, 1..3]);
        assert_eq!(f.lines.len(), 2);
        assert_eq!(f.lines[0], Line { start: 0, end: 7, marks: vec![0..3, 5..7] });
        assert_eq!((f.count, f.lines[1].start), (3, 11));
    }

    /// Any query has to end in a result, never in a crash or an endless loop.
    #[test]
    fn random_queries_are_safe() {
        let mut rng = crate::buffer::tests::Rng(11);
        let parts = [
            "(", ")", "\"", "/", "-", " ", "OR", "tag:", "line:", "task:", "[", "]", ":", "a",
            "\u{142}", "\\", "#x", "[[",
        ];
        let v = vault();
        for _ in 0..3000 {
            let q: String = (0..1 + rng.below(8)).map(|_| parts[rng.below(parts.len())]).collect();
            if let Ok(q) = Query::parse(&q, rng.below(2) == 0) {
                for f in v.notes.values().filter_map(|n| q.check(n)).map(|f| f.1) {
                    let text = &v.notes[&f.path].text;
                    f.lines.iter().for_each(|l| _ = Snippet::new(text, l));
                }
            }
        }
    }
}
