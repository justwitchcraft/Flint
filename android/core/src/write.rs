//! What the keyboard and the buttons above it do to a note.

use crate::buffer::{Edit, Sel};
use crate::edit::Doc;
use crate::edit::blocks::Role;
use crate::edit::ops::{self, Mark, Turn, Unit};
use crate::look::Units;
use crate::tasks::Ticking;
use serde_json::{Value, json};

/// The part of a text that has to be replaced to get another one.
pub fn difference(old: &str, new: &str) -> (usize, usize, String) {
    let same = |a: &str, b: &str| {
        let pairs = a.char_indices().zip(b.chars());
        let end = pairs.take_while(|((_, x), y)| x == y).last();
        end.map_or(0, |((i, c), _)| i + c.len_utf8())
    };
    let start = same(old, new);
    let (a, b) = (&old[start..], &new[start..]);
    let mut end = 0;
    for (x, y) in a.chars().rev().zip(b.chars().rev()) {
        if x != y {
            break;
        }
        end += x.len_utf8();
    }
    (start, old.len() - end, new[start..new.len() - end].to_owned())
}

/// The next kind of heading, for a button that goes through them.
fn heading(doc: &Doc, at: usize) -> Turn {
    match doc.model().lines[doc.model().line_of(at)].role {
        Role::Heading(3..) => Turn::Text,
        Role::Heading(level) => Turn::Heading(level + 1),
        _ => Turn::Heading(1),
    }
}

/// Changes a text. The answer says what to replace in it and where the cursor goes, all in the
/// units of Java. For `enter` and `erase` the keyboard has already done something, and this puts
/// something better in its place.
pub fn edit(text: &str, from: usize, to: usize, what: &str, how: Ticking) -> Option<Value> {
    let units = Units::new(text);
    let (from, to) = (units.byte(from), units.byte(to));
    let mut before = text.to_owned();
    let mut sel = Sel::new(from, to);
    match what {
        "enter" => {
            let at = from.checked_sub(1).filter(|at| text[*at..].starts_with('\n'))?;
            before.remove(at);
            sel = Sel::at(at);
        }
        "erase" => {
            before.insert(from, ' ');
            sel = Sel::at(from + 1);
        }
        _ => {}
    }
    let mut doc = Doc::new(before);
    if what == "erase" {
        // Only the sign of a line is worth more than the space after it.
        let line = &doc.model().lines[doc.model().line_of(sel.head)];
        if line.content != sel.head || line.content == line.start || !line.inline() {
            return None;
        }
    }
    let (note, sels) = (doc.note(), [sel]);
    let edit: Edit = match what {
        "enter" => ops::newline(&note, &sels, false),
        "erase" => ops::delete(&note, &sels, Unit::Char, false),
        "bold" => ops::toggle(&note, &sels, Mark::Bold),
        "italic" => ops::toggle(&note, &sels, Mark::Italic),
        "strike" => ops::toggle(&note, &sels, Mark::Strike),
        "highlight" => ops::toggle(&note, &sels, Mark::Highlight),
        "code" => ops::toggle(&note, &sels, Mark::Code),
        "heading" => ops::turn(&note, &sels, heading(&doc, sel.start())),
        "bullet" => ops::turn(&note, &sels, Turn::Bullet),
        "number" => ops::turn(&note, &sels, Turn::Number),
        "task" => ops::turn(&note, &sels, Turn::Task),
        "quote" => ops::turn(&note, &sels, Turn::Quote),
        "tick" => ops::toggle_task(&note, &sels, how),
        "deeper" => ops::indent(&note, &sels, true)?,
        "higher" => ops::indent(&note, &sels, false)?,
        "up" => ops::move_lines(&note, sel, false)?,
        "down" => ops::move_lines(&note, sel, true)?,
        _ => return None,
    };
    let mut sels = sels.to_vec();
    doc.apply(edit, &mut sels, 0.0);
    let (start, end, new) = difference(text, doc.text());
    let (now, sel) = (Units::new(doc.text()), sels.first().copied().unwrap_or_default());
    Some(json!({
        "start": units.of(start),
        "end": units.of(end),
        "text": new,
        "from": now.of(sel.anchor),
        "to": now.of(sel.head),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    /// Does something where the `|` are, and shows the text with the cursor.
    fn done(text: &str, what: &str) -> Option<String> {
        let from = text.find('|').unwrap();
        let plain = text.replacen('|', "", 1);
        let to = plain.find('|').unwrap_or(from);
        let plain = plain.replacen('|', "", 1);
        let units = Units::new(&plain);
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let how = Ticking { today, dated: false };
        let at = |b: usize| units.of(b) as usize;
        let e = edit(&plain, at(from), at(to), what, how)?;
        let mut wide: Vec<u16> = plain.encode_utf16().collect();
        let n = |k: &str| e[k].as_u64().unwrap() as usize;
        wide.splice(n("start")..n("end"), e["text"].as_str().unwrap().encode_utf16());
        let (from, to) = (n("from").min(n("to")), n("from").max(n("to")));
        if to > from {
            wide.insert(to, u16::from(b'|'));
        }
        wide.insert(from, u16::from(b'|'));
        Some(String::from_utf16(&wide).unwrap())
    }

    #[test]
    fn enter_goes_on_with_a_list() {
        let is = |a: &str, b: &str| assert_eq!(done(a, "enter").as_deref(), Some(b), "{a}");
        is("- \u{1f600} a\n|", "- \u{1f600} a\n- |");
        is("- [x] a\n|", "- [x] a\n- [ ] |");
        is("1. a\n|\n2. b", "1. a\n2. |\n3. b");
        // An empty item ends the list.
        is("- a\n- \n|", "- a\n|");
        is("plain\n|", "plain\n|");
    }

    #[test]
    fn erasing_the_space_removes_the_whole_sign() {
        assert_eq!(done("- [ ]|a", "erase").as_deref(), Some("|a"));
        assert_eq!(done("a|b", "erase"), None);
    }

    #[test]
    fn buttons_format_words_and_lines() {
        let is = |a: &str, what: &str, b: &str| assert_eq!(done(a, what).as_deref(), Some(b));
        is("a |word| b", "bold", "a **|word|** b");
        is("ti|tle", "heading", "# ti|tle");
        is("# ti|tle", "heading", "## ti|tle");
        is("### ti|tle", "heading", "ti|tle");
        is("a|", "task", "- [ ] a|");
        is("- [ ] a|", "tick", "- [x] a|");
    }

    #[test]
    fn differences_are_small() {
        assert_eq!(difference("abc", "axc"), (1, 2, "x".into()));
        assert_eq!(difference("aa", "aaa"), (2, 2, "a".into()));
        assert_eq!(difference("\u{142}\u{f3}", "\u{142}"), (2, 4, String::new()));
        assert_eq!(difference("same", "same"), (4, 4, String::new()));
    }
}
