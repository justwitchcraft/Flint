//! Tasks of all notes, with the dates and signs that the Tasks and Dataview plugins for Obsidian
//! write into them.

use crate::date;
use crate::edit::blocks::list_marker;
use crate::md;
use crate::repeat::Rule;
use crate::vault::{Vault, stem};
use chrono::NaiveDate;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// What a date says about a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum When {
    Due,
    Planned,
    Start,
    Added,
    Done,
    Dropped,
}

/// Signs before a date. The first one of each kind is written, the others are only read.
const SIGNS: [(char, When); 10] = [
    ('\u{1f4c5}', When::Due),
    ('\u{1f4c6}', When::Due),
    ('\u{1f5d3}', When::Due),
    ('\u{23f3}', When::Planned),
    ('\u{231b}', When::Planned),
    ('\u{1f6eb}', When::Start),
    ('\u{2795}', When::Added),
    ('\u{2705}', When::Done),
    ('\u{274c}', When::Dropped),
    ('\u{274e}', When::Dropped),
];

/// Names of dates in fields such as `[due:: 2026-12-26]`.
const FIELDS: [(&str, When); 6] = [
    ("due", When::Due),
    ("scheduled", When::Planned),
    ("start", When::Start),
    ("created", When::Added),
    ("completion", When::Done),
    ("cancelled", When::Dropped),
];

/// Signs that say how much a task matters, from the most to the least.
const RANKS: [(char, i8); 5] =
    [('\u{1f53a}', 3), ('\u{23eb}', 2), ('\u{1f53c}', 1), ('\u{1f53d}', -1), ('\u{23ec}', -2)];

/// The sign before how often a task comes back.
const REPEATS: char = '\u{1f501}';

/// A date in the text of a task.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub range: Range<usize>,
    /// Only the date.
    pub date: Range<usize>,
    pub when: When,
    pub day: NaiveDate,
}

/// Something else a sign can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sign {
    Rank(i8),
    /// It comes back, but this is not followed by how often.
    Repeats,
}

/// Reads a date such as 2026-12-26 at the start of a text.
fn iso(text: &str) -> Option<NaiveDate> {
    let head = text.get(..10)?;
    let shape = head.bytes().enumerate().all(|(i, b)| match i {
        4 | 7 => b == b'-',
        _ => b.is_ascii_digit(),
    });
    let more = text[10..].starts_with(|c: char| c.is_ascii_digit());
    (shape && !more).then(|| NaiveDate::parse_from_str(head, "%Y-%m-%d").ok()).flatten()
}

/// Whether a text may have signs or dates in it, to skip the others quickly.
pub fn signed(text: &str) -> bool {
    text.bytes().any(|b| b == 0xf0 || b == 0xe2) || text.contains(":: ")
}

/// Finds the dates in a line.
pub fn stamps(text: &str) -> Vec<Stamp> {
    let mut out: Vec<Stamp> = Vec::new();
    if !signed(text) {
        return out;
    }
    for (i, c) in text.char_indices() {
        if out.last().is_some_and(|s| i < s.range.end) {
            continue;
        }
        let after = i + c.len_utf8();
        if let Some((_, when)) = SIGNS.iter().find(|s| s.0 == c) {
            // The sign can be followed by a mark that asks for a picture in color.
            let rest = text[after..].trim_start_matches('\u{fe0f}').trim_start();
            let at = text.len() - rest.len();
            if let Some(day) = iso(rest) {
                out.push(Stamp { range: i..at + 10, date: at..at + 10, when: *when, day });
            }
        } else if c == '[' || c == '(' {
            let Some((name, rest)) = text[after..].split_once("::") else { continue };
            let Some((_, when)) = FIELDS.iter().find(|f| f.0 == name.trim()) else { continue };
            let rest = rest.trim_start();
            let at = text.len() - rest.len();
            let Some(day) = iso(rest) else { continue };
            let close = if c == '[' { ']' } else { ')' };
            let Some(end) = text[at + 10..].find(close) else { continue };
            if text[at + 10..at + 10 + end].trim().is_empty() {
                let range = i..at + 10 + end + 1;
                out.push(Stamp { range, date: at..at + 10, when: *when, day });
            }
        }
    }
    out
}

/// Finds the other signs in a line, except for the one of a rule.
pub fn signs(text: &str) -> Vec<(Range<usize>, Sign)> {
    if !signed(text) {
        return Vec::new();
    }
    let known = |(i, c): (usize, char)| {
        let rank = RANKS.iter().find(|r| r.0 == c).map(|r| Sign::Rank(r.1));
        let sign = rank.or((c == REPEATS).then_some(Sign::Repeats))?;
        Some((i..i + c.len_utf8(), sign))
    };
    let rule = rule(text).map_or(0..0, |r| r.0);
    text.char_indices().filter(|c| !rule.contains(&c.0)).filter_map(known).collect()
}

/// A date the way it is written for a new task.
pub fn stamp(when: When, day: NaiveDate) -> String {
    let sign = SIGNS.iter().find(|s| s.1 == when).map_or(' ', |s| s.0);
    format!("{sign} {}", day.format("%Y-%m-%d"))
}

/// Where the text of a line ends, before a name such as ` ^this`.
fn end_of_text(line: &str) -> usize {
    let text = line.trim_end();
    let named = text.rfind(" ^").filter(|at| {
        let name = &text[at + 2..];
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    text[..named.unwrap_or(text.len())].trim_end().len()
}

/// The words of a task, before its dates, its rule and other signs.
pub fn words(text: &str) -> &str {
    let dates = stamps(text).into_iter().map(|s| s.range.start);
    let others = signs(text).into_iter().map(|s| s.0.start);
    let first = dates.chain(others).chain(rule(text).map(|r| r.0.start)).min();
    text[..first.unwrap_or(end_of_text(text))].trim_end()
}

/// Sets, moves or removes the due date of a task. Returns what to replace in its line.
pub fn set_due(line: &str, day: Option<NaiveDate>) -> Option<(Range<usize>, String)> {
    let known = stamps(line).into_iter().find(|s| s.when == When::Due);
    match (known, day) {
        (Some(s), Some(day)) if s.day == day => None,
        (Some(s), Some(day)) => Some((s.date, day.format("%Y-%m-%d").to_string())),
        (Some(s), None) => Some((with_gap(line, &s.range), String::new())),
        (None, Some(day)) => {
            let at = end_of_text(line);
            // An empty task still has the space after its box.
            let space = line[at..].starts_with(' ') && line[..at].ends_with(']');
            let at = at + usize::from(space);
            let gap = if line[..at].ends_with(' ') || at == 0 { "" } else { " " };
            Some((at..at, format!("{gap}{}", stamp(When::Due, day))))
        }
        (None, None) => None,
    }
}

/// Finds how often the task in a line comes back: where that is written, together with the sign
/// before it, and what it means.
pub fn rule(line: &str) -> Option<(Range<usize>, Option<Rule>)> {
    if let Some(at) = line.find(REPEATS) {
        let from = at + REPEATS.len_utf8();
        let rest = &line[from..];
        let words = |c: char| c.is_alphanumeric() || " ,\u{fe0f}".contains(c);
        let end = rest.find(|c| !words(c)).unwrap_or(rest.len());
        let text = rest[..end].trim_end();
        let words = text.trim_start_matches('\u{fe0f}').trim();
        return (!words.is_empty()).then(|| (at..from + text.len(), Rule::read(words)));
    }
    let field = "repeat::";
    let at = line.find(field)?;
    let open = line[..at].trim_end().len().checked_sub(1)?;
    let close = match line.as_bytes()[open] {
        b'[' => ']',
        b'(' => ')',
        _ => return None,
    };
    let from = at + field.len();
    let end = from + line[from..].find(close)?;
    Some((open..end + 1, Rule::read(&line[from..end])))
}

/// The date that a rule counts from. The other dates stay as far from this one as they are.
pub fn reference(line: &str) -> Option<NaiveDate> {
    let dates = stamps(line);
    let find = |when| dates.iter().find(|s| s.when == when).map(|s| s.day);
    find(When::Due).or(find(When::Planned)).or(find(When::Start))
}

/// How often the task in a line comes back, in the words it was written in.
pub fn rule_text(line: &str) -> Option<&str> {
    let (range, _) = rule(line)?;
    let text = &line[range];
    let text = text.split_once("::").map_or(text, |t| t.1);
    Some(text.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// Sets how often a task comes back, or makes it a task for one time.
pub fn set_rule(line: &str, new: Option<&str>) -> Option<(Range<usize>, String)> {
    let known = rule(line).map(|r| r.0);
    match (known, new) {
        (Some(r), Some(new)) if line[r.clone()].starts_with(REPEATS) => {
            Some((r, format!("{REPEATS} {new}")))
        }
        (Some(r), Some(new)) => Some((r, format!("[repeat:: {new}]"))),
        (Some(r), None) => Some((with_gap(line, &r), String::new())),
        (None, Some(new)) => {
            // The dates come after it.
            let at = stamps(line).first().map_or(end_of_text(line), |s| s.range.start);
            let gap = if line[..at].ends_with(' ') { "" } else { " " };
            let after = if at < line.trim_end().len() && gap.is_empty() { " " } else { "" };
            Some((at..at, format!("{gap}{REPEATS} {new}{after}")))
        }
        (None, None) => None,
    }
}

/// Sets how often a task comes back. If it has no date yet, it also gets the first one.
pub fn set_repeat(line: &str, new: Option<&str>, today: NaiveDate) -> Option<Changes> {
    let (range, mut text) = set_rule(line, new)?;
    let first = new.and_then(Rule::read).and_then(|r| r.first(today));
    let due = first.filter(|_| reference(line).is_none()).and_then(|d| set_due(line, Some(d)));
    let Some((at, date)) = due else { return Some(vec![(range, text)]) };
    // The date comes after the rule.
    if at.start == range.end {
        text += &date;
        return Some(vec![(range, text)]);
    }
    Some(vec![(range, text), (at, date)])
}

/// The line for the next time, if this task comes back, and when that is.
fn again(line: &str, today: NaiveDate) -> Option<(String, Option<NaiveDate>)> {
    let rule = rule(line)?.1?;
    let (mark, was) = md::task_mark(line)?;
    let old = reference(line);
    let next = match old {
        Some(_) if rule.when_done => Some(rule.next(today, today)?),
        Some(old) => Some(rule.next(old, today)?),
        None => None,
    };
    let mut out = line.to_owned();
    for s in stamps(line).iter().rev() {
        match (s.when, old.zip(next)) {
            (When::Due | When::Planned | When::Start, Some((old, next))) => {
                let day = s.day.checked_add_signed(next - old)?;
                out.replace_range(s.date.clone(), &day.format("%Y-%m-%d").to_string());
            }
            (When::Done | When::Dropped, _) => out.replace_range(with_gap(line, &s.range), ""),
            _ => {}
        }
    }
    // Two blocks cannot have the same name.
    let end = end_of_text(&out);
    out.truncate(end);
    out.replace_range(mark..mark + was.len_utf8(), " ");
    Some((out, next))
}

/// The range of something in a line together with the space before it.
fn with_gap(line: &str, range: &Range<usize>) -> Range<usize> {
    range.start - usize::from(line[..range.start].ends_with(' '))..range.end
}

/// What ticking a task changes.
#[derive(Clone, Copy, Debug)]
pub struct Ticking {
    pub today: NaiveDate,
    /// The day is written into tasks that are done.
    pub dated: bool,
}

/// Changes to a line: what to replace in it, from its start to its end.
pub type Changes = Vec<(Range<usize>, String)>;

/// Applies changes to a text.
pub fn apply(text: &str, changes: &Changes) -> String {
    let mut out = text.to_owned();
    for (r, new) in changes.iter().rev() {
        out.replace_range(r.clone(), new);
    }
    out
}

/// Ticks the task in a line, or takes that back. A task that comes back gets a line for the next
/// time above the old one. Also returns the day of that.
pub fn toggle(line: &str, done: bool, how: Ticking) -> Option<(Changes, Option<NaiveDate>)> {
    let (at, mark) = md::task_mark(line)?;
    let mut changes = vec![(at..at + mark.len_utf8(), if done { "x" } else { " " }.to_owned())];
    let mut next = None;
    if done && let Some((line, day)) = again(line, how.today) {
        changes.insert(0, (0..0, line + "\n"));
        next = day;
    }
    let old = stamps(line).into_iter().filter(|s| matches!(s.when, When::Done | When::Dropped));
    let mut old: Changes = old.map(|s| (with_gap(line, &s.range), String::new())).collect();
    changes.append(&mut old);
    if done && how.dated {
        let at = end_of_text(line);
        let text = match line.contains(":: ") {
            true => format!(" [completion:: {}]", how.today.format("%Y-%m-%d")),
            false => format!(" {}", stamp(When::Done, how.today)),
        };
        // Another date may have been removed from the same place.
        match changes.last_mut().filter(|c| c.0.end == at && c.0.start > 0) {
            Some(last) if last.1.is_empty() => last.1 = text,
            _ => changes.push((at..at, text)),
        }
    }
    Some((changes, next))
}

/// A task in one of the notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub path: PathBuf,
    /// Where its line is, and the character between the brackets.
    pub line: Range<usize>,
    pub mark: usize,
    pub done: bool,
    /// Its Markdown without the dates.
    pub text: String,
    /// How many other tasks it is nested in.
    pub depth: usize,
    pub due: Option<NaiveDate>,
    pub planned: Option<NaiveDate>,
    pub start: Option<NaiveDate>,
    /// The day of the daily note it is in.
    pub noted: Option<NaiveDate>,
    /// When it was done.
    pub closed: Option<NaiveDate>,
    pub rank: i8,
}

/// Where a task belongs in a list by dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Overdue,
    Today,
    Tomorrow,
    Week,
    Later,
    Open,
    /// It was not done on the day of its daily note.
    Left,
    Yesterday,
    LastWeek,
    Earlier,
    Unknown,
}

impl Part {
    pub fn title(self) -> &'static str {
        match self {
            Self::Overdue => "Overdue",
            Self::Today => "Today",
            Self::Tomorrow => "Tomorrow",
            Self::Week => "Next 7 days",
            Self::Later => "Later",
            Self::Open | Self::Unknown => "No date",
            Self::Left => "Left in daily notes",
            Self::Yesterday => "Yesterday",
            Self::LastWeek => "Last 7 days",
            Self::Earlier => "Earlier",
        }
    }

    /// The days of these tasks are over.
    pub fn late(self) -> bool {
        matches!(self, Self::Overdue | Self::Left)
    }
}

impl Task {
    fn new(path: &Path, text: &str, mark: usize, noted: Option<NaiveDate>) -> Option<Self> {
        let start = text[..mark].rfind('\n').map_or(0, |i| i + 1);
        let end = text[mark..].find('\n').map_or(text.len(), |i| mark + i);
        let line = text[start..end].trim_end_matches('\r');
        let (at, sign) = md::task_mark(line)?;
        let from = at + sign.len_utf8() + 1;
        let mut body = line[from..].to_owned();
        let dates = stamps(&body);
        for s in dates.iter().rev() {
            let range = with_gap(&body, &s.range);
            body.replace_range(range, "");
        }
        let body = body[..end_of_text(&body)].trim();
        // Boxes without a text are only prepared, for example by a template.
        if body.is_empty() {
            return None;
        }
        let find = |when| dates.iter().find(|s| s.when == when).map(|s| s.day);
        let rank = signs(body).iter().find_map(|s| match s.1 {
            Sign::Rank(n) => Some(n),
            Sign::Repeats => None,
        });
        Some(Self {
            path: path.to_owned(),
            line: start..start + line.len(),
            mark: start + at,
            done: sign != ' ',
            text: body.to_owned(),
            depth: 0,
            due: find(When::Due),
            planned: find(When::Planned),
            start: find(When::Start),
            noted,
            closed: find(When::Done).or(find(When::Dropped)),
            rank: rank.unwrap_or(0),
        })
    }

    /// Where it belongs among the open or the finished tasks, and the day that says so.
    pub fn part(&self, done: bool, today: NaiveDate) -> (Part, Option<NaiveDate>) {
        if done {
            let any = self.closed.or(self.due).or(self.planned).or(self.noted);
            let Some(day) = any else { return (Part::Unknown, None) };
            let part = match (today - day).num_days() {
                ..=0 => Part::Today,
                1 => Part::Yesterday,
                2..=7 => Part::LastWeek,
                _ => Part::Earlier,
            };
            return (part, Some(day));
        }
        if let Some(due) = self.due.filter(|d| *d < today) {
            return (Part::Overdue, Some(due));
        }
        // What was planned for a day that is over is still there to be done.
        if let Some(day) = self.planned.filter(|d| *d <= today) {
            return (Part::Today, Some(day));
        }
        let ahead = [self.due, self.planned].into_iter().flatten().min();
        let ahead = ahead.or(self.start.filter(|d| *d > today));
        let noted = self.noted.filter(|_| self.start.is_none());
        let Some(day) = ahead.or(noted) else { return (Part::Open, None) };
        let part = match (day - today).num_days() {
            ..0 => Part::Left,
            0 => Part::Today,
            1 => Part::Tomorrow,
            2..=7 => Part::Week,
            _ => Part::Later,
        };
        (part, Some(day))
    }
}

/// Width of the space before a line.
fn indent(line: &str) -> usize {
    let space = line.chars().take_while(|c| matches!(c, ' ' | '\t' | '>'));
    space.map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// Finds the tasks of all notes, except for those in a folder of templates. Tasks in a daily note
/// belong to its day as long as they have no date of their own.
pub fn all(
    vault: &Vault,
    templates: &Path,
    day_of: impl Fn(&Path) -> Option<NaiveDate>,
) -> Vec<Task> {
    let mut out = Vec::new();
    for n in vault.notes.values().filter(|n| !n.info.tasks.is_empty()) {
        if !templates.as_os_str().is_empty() && n.path.starts_with(templates) {
            continue;
        }
        let day = day_of(&n.path);
        let mut around: Vec<usize> = Vec::new();
        for t in &n.info.tasks {
            let Some(mut task) = Task::new(&n.path, &n.text, t.mark, day) else { continue };
            let own = indent(&n.text[task.line.clone()]);
            while around.last().is_some_and(|w| *w >= own) {
                around.pop();
            }
            task.depth = around.len();
            around.push(own);
            out.push(task);
        }
    }
    out
}

/// Tasks that are listed under one title.
#[derive(Debug, PartialEq)]
pub struct Group {
    pub part: Option<Part>,
    /// The note, if they are listed by notes.
    pub note: Option<PathBuf>,
    pub tasks: Vec<usize>,
}

impl Group {
    pub fn title(&self) -> String {
        match (&self.note, self.part) {
            (Some(path), _) => stem(path),
            (None, part) => part.map_or("", Part::title).to_owned(),
        }
    }
}

/// Arranges the tasks at these places under titles, by dates or by notes. A task that was ticked
/// just now can still be among the open ones.
pub fn groups(
    all: &[Task],
    shown: impl Iterator<Item = usize>,
    done: bool,
    by_note: bool,
    today: NaiveDate,
) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    if by_note {
        for i in shown {
            let path = &all[i].path;
            match out.last_mut().filter(|g| g.note.as_ref() == Some(path)) {
                Some(g) => g.tasks.push(i),
                None => {
                    out.push(Group { part: None, note: Some(path.clone()), tasks: vec![i] });
                }
            }
        }
        return out;
    }
    let mut list: Vec<(Part, i64, i8, usize)> = shown
        .map(|i| {
            let (part, day) = all[i].part(done, today);
            let far = day.map_or(0, |d| (d - today).num_days());
            // What was done last comes first, but what has to be done next does.
            (part, if done { -far } else { far }, -all[i].rank, i)
        })
        .collect();
    list.sort_unstable();
    for (part, _, _, i) in list {
        match out.last_mut().filter(|g| g.part == Some(part)) {
            Some(g) => g.tasks.push(i),
            None => out.push(Group { part: Some(part), note: None, tasks: vec![i] }),
        }
    }
    out
}

/// A task the way somebody would say it, such as `Call Ann @next friday`.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub text: String,
    pub day: Option<NaiveDate>,
    pub rule: Option<String>,
}

impl Said {
    /// Takes days and rules after an at sign out of a text.
    pub fn new(text: &str, today: NaiveDate) -> Self {
        let mut out = Self { text: text.trim().to_owned(), ..Default::default() };
        let mut before = out.text.len();
        while let Some(at) = out.text[..before].rfind('@') {
            before = at;
            if out.text[..at].chars().next_back().is_some_and(|c| !c.is_whitespace()) {
                continue;
            }
            let rest = &out.text[at + 1..];
            let spaces = rest.match_indices(' ').map(|s| s.0).chain([rest.len()]);
            // More words can mean something else, such as `2 weeks`, so the longest match counts.
            let ends: Vec<usize> = spaces.take(10).collect();
            for end in ends.into_iter().rev() {
                let words = &rest[..end];
                if out.rule.is_none() && Rule::read(words).is_some() {
                    out.rule = Some(words.to_lowercase());
                } else if out.day.is_none()
                    && let Some(day) = date::understand(words, today)
                {
                    out.day = Some(day);
                } else {
                    continue;
                }
                let text = format!("{}{}", out.text[..at].trim_end(), &rest[end..]);
                out.text = text.trim().to_owned();
                before = before.min(out.text.len());
                break;
            }
        }
        // Something that comes back has to begin on some day.
        let rule = out.rule.as_deref().and_then(Rule::read);
        out.day = out.day.or_else(|| rule?.first(today));
        out
    }

    /// The text for a note.
    pub fn markdown(&self) -> String {
        let mut out = self.text.clone();
        if let Some(rule) = &self.rule {
            out += &format!(" {REPEATS} {rule}");
        }
        if let Some(day) = self.day {
            out += &format!(" {}", stamp(When::Due, day));
        }
        out
    }
}

/// Adds a task to a note: to the last list of tasks, or at the end if there is none.
pub fn add(note: &str, task: &str) -> String {
    let tasks = md::analyze(note).tasks;
    let Some(last) = tasks.last() else {
        let text = note.trim_end();
        let gap = if text.is_empty() { "" } else { "\n\n" };
        // The front matter is part of the text here.
        return format!("{text}{gap}- [ ] {task}\n");
    };
    let start = note[..last.mark].rfind('\n').map_or(0, |i| i + 1);
    let end = note[last.mark..].find('\n').map_or(note.len(), |i| last.mark + i);
    let line = &note[start..end];
    let from = last.mark - start + 2;
    let mut out = note.to_owned();
    // A box that was prepared for something is filled in.
    if line.get(from..).is_some_and(|text| text.trim().is_empty()) && !last.done {
        out.replace_range(start + from..end, &format!(" {task}"));
        return out;
    }
    // It goes below what is nested in the last task, to the level of the first in this list.
    let below = note[end..].split_inclusive('\n').skip(1);
    let nested = below.take_while(|l| !l.trim().is_empty() && indent(l) > indent(line));
    let end = end + nested.map(str::len).sum::<usize>() + usize::from(note[end..].len() > 1);
    let mut head = line;
    for t in tasks.iter().rev() {
        let start = note[..t.mark].rfind('\n').map_or(0, |i| i + 1);
        let line = note[start..].lines().next().unwrap_or_default();
        if indent(line) < indent(head) {
            head = line;
        }
        if indent(head) == 0 {
            break;
        }
    }
    let space: String = head.chars().take_while(|c| matches!(c, ' ' | '\t' | '>')).collect();
    let text = out[..end.min(out.len())].trim_end_matches('\n').len();
    out.insert_str(text, &format!("\n{space}- [ ] {task}"));
    out
}

/// Adds something to the end of a note. One line becomes an item of a list, and anything else
/// stays the way it is.
pub fn append(note: &str, text: &str) -> String {
    let marked = |line: &str| {
        let line = line.trim_start();
        let block = list_marker(line).is_some() || md::heading_level(line).is_some();
        block || md::fence(line).is_some() || line.starts_with(['>', '|']) || line.starts_with("$$")
    };
    let item = !text.contains('\n') && !marked(text);
    let text = if item { format!("- {text}") } else { text.to_owned() };
    let note = note.trim_end();
    let list = |line: Option<&str>| line.is_some_and(|l| list_marker(l.trim_start()).is_some());
    let gap = match () {
        () if note.is_empty() => "",
        // Lists go on without a gap.
        () if list(note.lines().last()) && list(text.lines().next()) => "\n",
        () => "\n\n",
    };
    format!("{note}{gap}{text}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    #[test]
    fn dates_are_found_in_both_notations() {
        let text = "Pay \u{1f4c5} 2026-12-24 [scheduled:: 2026-12-20] (start::2026-12-01) \
                    \u{2705}\u{fe0f} 2026-12-23 \u{23eb} \u{1f501} every week";
        let found = stamps(text);
        let list: Vec<_> = found.iter().map(|s| (s.when, s.day, &text[s.range.clone()])).collect();
        assert_eq!(
            list,
            [
                (When::Due, day(12, 24), "\u{1f4c5} 2026-12-24"),
                (When::Planned, day(12, 20), "[scheduled:: 2026-12-20]"),
                (When::Start, day(12, 1), "(start::2026-12-01)"),
                (When::Done, day(12, 23), "\u{2705}\u{fe0f} 2026-12-23"),
            ]
        );
        assert!(found.iter().all(|s| iso(&text[s.date.clone()]) == Some(s.day)));
        let signs: Vec<_> = signs(text).into_iter().map(|s| s.1).collect();
        assert_eq!(signs, [Sign::Rank(2)]);
        for none in ["2026-12-24", "\u{1f4c5} 2026-13-24", "\u{1f4c5} 2026-12-245", "[due:: soon]"]
        {
            assert_eq!(stamps(none), [], "{none}");
        }
    }

    #[test]
    fn tasks_that_repeat_come_back() {
        let how = |dated| Ticking { today: day(12, 26), dated };
        let tick = |line: &str, done: bool, dated: bool| {
            let (changes, next) = toggle(line, done, how(dated)).unwrap();
            assert!(changes.is_sorted_by_key(|c| c.0.start), "{changes:?}");
            (apply(line, &changes), next)
        };
        let line = "  - [ ] Pay \u{1f501} every month \u{23f3} 2026-12-20 \u{1f4c5} 2026-12-24 ^id";
        let next = "  - [ ] Pay \u{1f501} every month \u{23f3} 2027-01-20 \u{1f4c5} 2027-01-24";
        let old = line.replace("[ ]", "[x]").replace(" ^id", " \u{2705} 2026-12-26 ^id");
        assert_eq!(
            tick(line, true, true),
            (format!("{next}\n{old}"), NaiveDate::from_ymd_opt(2027, 1, 24))
        );
        // It counts from today if the rule says so, and works in the notation of Dataview.
        assert_eq!(
            tick("- [ ] a [repeat:: every week when done] [due:: 2026-12-01]", true, true).0,
            "- [ ] a [repeat:: every week when done] [due:: 2027-01-02]\n\
             - [x] a [repeat:: every week when done] [due:: 2026-12-01] [completion:: 2026-12-26]"
        );
        assert_eq!(
            tick("- [ ] a \u{1f501} every day", true, false).0,
            "- [ ] a \u{1f501} every day\n- [x] a \u{1f501} every day"
        );
        // Rules that make no sense are left alone.
        let odd = "- [ ] a \u{1f501} every moon \u{1f4c5} 2026-12-24";
        assert_eq!(tick(odd, true, false).0, odd.replace("[ ]", "[x]"));
        assert_eq!((signs(line), rule(odd).unwrap().1), (Vec::new(), None));
        assert_eq!(signs("- [ ] a \u{1f501}")[0].1, Sign::Repeats);
        // The day it was done goes when it is open again.
        assert_eq!(tick("- [x] a \u{2705} 2026-12-01", false, true).0, "- [ ] a");
        assert_eq!(
            tick("- [-] a \u{274c} 2026-12-01", true, true).0,
            "- [x] a \u{2705} 2026-12-26"
        );
        assert!(toggle("text", true, how(true)).is_none());
    }

    #[test]
    fn rules_are_set_and_removed() {
        let set = |line: &str, new: Option<&str>| {
            set_rule(line, new).map(|change| apply(line, &vec![change]))
        };
        let plain = "- [ ] a \u{1f4c5} 2026-12-24 ^id";
        let weekly = "- [ ] a \u{1f501} every week \u{1f4c5} 2026-12-24 ^id";
        assert_eq!(set(plain, Some("every week")).unwrap(), weekly);
        assert_eq!(set(weekly, None).unwrap(), plain);
        assert_eq!(set(weekly, Some("every day")).unwrap(), weekly.replace("week", "day"));
        assert_eq!(
            set("- [ ] a ^id", Some("every day")).unwrap(),
            "- [ ] a \u{1f501} every day ^id"
        );
        assert_eq!(set(plain, None), None);
        let today = day(12, 26);
        let begin =
            |line: &str| apply(line, &set_repeat(line, Some("every friday"), today).unwrap());
        let both = "- [ ] a \u{1f501} every friday \u{1f4c5} 2027-01-01";
        assert_eq!(begin("- [ ] a"), both);
        assert_eq!(begin("- [ ] a \u{1f501} every day"), both);
        assert_eq!(begin("- [ ] a ^id"), format!("{both} ^id"));
        assert_eq!(begin(plain), weekly.replace("week", "friday"), "the date stays as it is");
        let field = "- [ ] a [repeat:: every week]";
        assert_eq!(set(field, Some("every day")).unwrap(), "- [ ] a [repeat:: every day]");
        assert_eq!(rule_text(field), Some("every week"));
        assert_eq!(rule_text(weekly), Some("every week"));
    }

    #[test]
    fn tasks_of_all_notes_are_listed_by_date_or_note() {
        let (_d, v) = crate::vault::tests::vault(
            "tasks",
            &[
                ("Forms/Day.md", "- [ ] not a task yet"),
                ("Log/2026-12-20.md", "- [ ] of a day that is over"),
                ("Log/2026-12-26.md", "- [ ] \n- [ ] of today\n- [ ] moved \u{1f4c5} 2026-12-28"),
                (
                    "Home.md",
                    "- [ ] parent\n    - [ ] child \u{1f4c5} 2026-12-01 ^id\n\
                     - [x] past [due:: 2026-12-02]\n- [ ] far \u{1f4c5} 2027-03-01\n\
                     - [ ] soon \u{1f4c5} 2026-12-27\n- [ ] first \u{23eb} \u{1f4c5} 2026-12-26\n\
                     - [ ] planned \u{23f3} 2026-12-22 \u{1f4c5} 2027-01-20\n\
                     - [ ] begins \u{1f6eb} 2026-12-30\n- [ ] begun \u{1f6eb} 2026-12-03\n\
                     - [x] ended \u{2705} 2026-12-25",
                ),
            ],
        );
        let today = day(12, 26);
        let day_of = |p: &Path| date::read(&stem(p), "YYYY-MM-DD");
        let all = all(&v, Path::new("Forms"), day_of);
        let show = |done: bool, by_note: bool| -> Vec<String> {
            let shown = (0..all.len()).filter(|i| all[*i].done == done);
            let line = |g: &Group| {
                let text = |i: &usize| format!("{}{}", ".".repeat(all[*i].depth), all[*i].text);
                let tasks: Vec<String> = g.tasks.iter().map(text).collect();
                format!("{}: {}", g.title(), tasks.join(", "))
            };
            groups(&all, shown, done, by_note, today).iter().map(line).collect()
        };
        assert_eq!(
            show(false, false),
            [
                "Overdue: .child",
                "Today: planned, first \u{23eb}, of today",
                "Tomorrow: soon",
                "Next 7 days: moved, begins",
                "Later: far",
                "No date: parent, begun",
                "Left in daily notes: of a day that is over",
            ]
        );
        assert_eq!(
            show(false, true),
            [
                "Home: parent, .child, far, soon, first \u{23eb}, planned, begins, begun",
                "2026-12-20: of a day that is over",
                "2026-12-26: of today, moved"
            ]
        );
        assert_eq!(show(true, false), ["Yesterday: ended", "Earlier: past"]);
    }

    #[test]
    fn new_tasks_find_their_place() {
        let read = |s: &str| Said::new(s, day(12, 26)).markdown();
        assert_eq!(read("Call Ann @tomorrow"), "Call Ann \u{1f4c5} 2026-12-27");
        assert_eq!(read("Call @in 2 days about it"), "Call about it \u{1f4c5} 2026-12-28");
        assert_eq!(read(" Write to @ann or a@b "), "Write to @ann or a@b");
        assert_eq!(
            read("Water @every 2 weeks on Friday the ficus"),
            "Water the ficus \u{1f501} every 2 weeks on friday \u{1f4c5} 2027-01-08"
        );
        assert_eq!(
            read("Pay @every month @5 jan"),
            "Pay \u{1f501} every month \u{1f4c5} 2027-01-05"
        );
        assert_eq!(read("@today"), " \u{1f4c5} 2026-12-26");
        for (note, want) in [
            ("", "- [ ] new\n"),
            ("Text\n\n", "Text\n\n- [ ] new\n"),
            ("- [ ] a\n", "- [ ] a\n- [ ] new\n"),
            ("- [x] a", "- [x] a\n- [ ] new"),
            ("# T\n- [ ] a\n    - b\n\nEnd\n", "# T\n- [ ] a\n    - b\n- [ ] new\n\nEnd\n"),
            ("- [ ] a\n    - [ ] b\n", "- [ ] a\n    - [ ] b\n- [ ] new\n"),
            ("# T\n- [ ] \n\n# N\n", "# T\n- [ ] new\n\n# N\n"),
            ("# T\n- [ ]\n", "# T\n- [ ] new\n"),
            ("> - [ ] a\n\nb", "> - [ ] a\n> - [ ] new\n\nb"),
        ] {
            assert_eq!(add(note, "new"), want, "{note:?}");
        }
    }

    #[test]
    fn due_dates_are_set_moved_and_removed() {
        let put = |line: &str, day| {
            let mut line = line.to_owned();
            if let Some((r, s)) = set_due(&line, day) {
                line.replace_range(r, &s);
            }
            line
        };
        let (a, b) = (Some(day(12, 24)), Some(day(12, 30)));
        assert_eq!(put("- [ ] Pay", a), "- [ ] Pay \u{1f4c5} 2026-12-24");
        assert_eq!(put("- [ ] ", a), "- [ ] \u{1f4c5} 2026-12-24");
        assert_eq!(put("- [ ] Pay ^rent", a), "- [ ] Pay \u{1f4c5} 2026-12-24 ^rent");
        assert_eq!(
            put("- [ ] Pay \u{1f4c5} 2026-12-24 #x", b),
            "- [ ] Pay \u{1f4c5} 2026-12-30 #x"
        );
        assert_eq!(put("- [ ] Pay [due:: 2026-12-24]", b), "- [ ] Pay [due:: 2026-12-30]");
        assert_eq!(put("- [ ] Pay \u{1f4c5} 2026-12-24 #x", None), "- [ ] Pay #x");
        assert_eq!(put("- [ ] Pay", None), "- [ ] Pay");
    }
}
