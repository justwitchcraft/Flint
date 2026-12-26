//! Dates and signs in tasks, as the Tasks and Dataview plugins for Obsidian write them.

use chrono::NaiveDate;
use std::ops::Range;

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
