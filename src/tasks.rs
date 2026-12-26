//! Tasks of all notes, with the dates and signs that the Tasks and Dataview plugins for Obsidian
//! write into them.

use crate::date;
use crate::md;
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

/// Finds the other signs in a line.
pub fn signs(text: &str) -> Vec<(Range<usize>, Sign)> {
    if !signed(text) {
        return Vec::new();
    }
    let known = |(i, c): (usize, char)| {
        let rank = RANKS.iter().find(|r| r.0 == c).map(|r| Sign::Rank(r.1));
        let sign = rank.or((c == REPEATS).then_some(Sign::Repeats))?;
        Some((i..i + c.len_utf8(), sign))
    };
    text.char_indices().filter_map(known).collect()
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

/// Sets, moves or removes the due date of a task. Returns what to replace in its line.
pub fn set_due(line: &str, day: Option<NaiveDate>) -> Option<(Range<usize>, String)> {
    let known = stamps(line).into_iter().find(|s| s.when == When::Due);
    match (known, day) {
        (Some(s), Some(day)) if s.day == day => None,
        (Some(s), Some(day)) => Some((s.date, day.format("%Y-%m-%d").to_string())),
        (Some(s), None) => {
            // One of the spaces around it goes as well.
            let before = line[..s.range.start].ends_with(' ');
            Some((s.range.start - usize::from(before)..s.range.end, String::new()))
        }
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

/// Ticks the task in a line, or takes that back.
pub fn toggle(line: &str, done: bool) -> Option<Changes> {
    let (at, mark) = md::task_mark(line)?;
    let mark = at..at + mark.len_utf8();
    Some(vec![(mark, if done { "x" } else { " " }.to_owned())])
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
            let before = body[..s.range.start].ends_with(' ');
            body.replace_range(s.range.start - usize::from(before)..s.range.end, "");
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

/// Turns the words after an at sign into a day, as in `Call Ann @next friday`.
pub fn with_words(text: &str, today: NaiveDate) -> (String, Option<NaiveDate>) {
    let free = |i: usize| text[..i].chars().next_back().is_none_or(char::is_whitespace);
    for (at, _) in text.rmatch_indices('@').filter(|(i, _)| free(*i)) {
        let rest = &text[at + 1..];
        let spaces = rest.match_indices(' ').map(|s| s.0).chain([rest.len()]);
        // More words can mean another day, such as `2 weeks`, so the longest match counts.
        let ends: Vec<usize> = spaces.take(4).collect();
        for end in ends.into_iter().rev() {
            if let Some(day) = date::understand(&rest[..end], today) {
                let text = format!("{}{}", text[..at].trim_end(), rest[end..].trim_end());
                return (text.trim().to_owned(), Some(day));
            }
        }
    }
    (text.trim().to_owned(), None)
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
        assert_eq!(signs, [Sign::Rank(2), Sign::Repeats]);
        for none in ["2026-12-24", "\u{1f4c5} 2026-13-24", "\u{1f4c5} 2026-12-245", "[due:: soon]"]
        {
            assert_eq!(stamps(none), [], "{none}");
        }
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
        let today = day(12, 26);
        let read = |s: &str| with_words(s, today);
        assert_eq!(read("Call Ann @tomorrow"), ("Call Ann".into(), Some(day(12, 27))));
        assert_eq!(read("Call @in 2 days about it"), ("Call about it".into(), Some(day(12, 28))));
        assert_eq!(read("Write to @ann or a@b"), ("Write to @ann or a@b".into(), None));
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
