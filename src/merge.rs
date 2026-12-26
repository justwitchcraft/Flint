//! Joins what was written into one note in two places, such as on two devices.
//!
//! Lines that only one side touched are taken from there. Where both changed the same lines, their
//! words are compared. What cannot be joined without guessing is left to somebody who can read it.

use similar::{MergeResolution, TextMerge};
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

/// Joins two texts that were both made out of `base`. New lines at the same place follow each
/// other, those of `theirs` first. There is nothing if both changed the same words.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == theirs || theirs == base {
        return Some(ours.to_owned());
    }
    if ours == base {
        return Some(theirs.to_owned());
    }
    // A last line without an end would count as changed as soon as something follows it.
    let ended = |s: &str| s.is_empty() || s.ends_with('\n');
    let end = |s: &str| if ended(s) { s.to_owned() } else { format!("{s}\n") };
    let mut out = lines(&end(base), &end(ours), &end(theirs))?;
    let last = if ended(ours) == ended(base) { ended(theirs) } else { ended(ours) };
    if !last {
        out.truncate(out.trim_end_matches('\n').len());
    }
    let twice = |s: &str| {
        let mut seen = HashSet::new();
        !properties(s).all(|key| seen.insert(key))
    };
    // A property can only be there once, or the others cannot be read any more.
    (!twice(&out) || twice(ours) || twice(theirs)).then_some(out)
}

fn lines(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let merged = TextMerge::from_lines(base, ours, theirs);
    let mut out = String::with_capacity(ours.len().max(theirs.len()));
    for region in merged.regions() {
        let ours: String = region.ours_range().filter_map(|i| merged.ours_line(i)).collect();
        let theirs: String = region.theirs_range().filter_map(|i| merged.theirs_line(i)).collect();
        match region.resolution() {
            MergeResolution::Theirs => out.push_str(&theirs),
            MergeResolution::Unchanged | MergeResolution::Ours | MergeResolution::Both => {
                out.push_str(&ours);
            }
            _ if region.base_range().is_empty() => out.push_str(&both(&ours, &theirs)),
            _ => {
                let base: String =
                    region.base_range().filter_map(|i| merged.base_line(i)).collect();
                out.push_str(&words(&base, &ours, &theirs)?);
            }
        }
    }
    Some(out)
}

/// Lines that were added at the same place. Those that both begin with are written once.
fn both(ours: &str, theirs: &str) -> String {
    let [ours, theirs] = [ours, theirs].map(|s| s.split_inclusive('\n').collect::<Vec<_>>());
    let start = ours.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
    let (first, ours) = ours.split_at(start);
    let theirs = &theirs[start..];
    // Properties also end with the same line.
    let front = first.first() == Some(&"---\n");
    let ends = ours.iter().rev().zip(theirs.iter().rev());
    let end = ends.take_while(|(a, b)| front && a == b).count();
    let (ours, last) = ours.split_at(ours.len() - end);
    [first, &theirs[..theirs.len() - end], ours, last].concat().concat()
}

/// Joins changes to different words of the same lines.
fn words(base: &str, ours: &str, theirs: &str) -> Option<String> {
    // Every word becomes a line, because lines are what can be joined.
    let split = |s: &str| pieces(s).iter().map(|p| escape(p) + "\n").collect::<String>();
    let (base, ours, theirs) = (split(base), split(ours), split(theirs));
    let merged = TextMerge::from_lines(base.as_str(), ours.as_str(), theirs.as_str());
    if merged.is_conflicted() {
        return None;
    }
    Some(merged.to_string().lines().map(unescape).collect())
}

/// Words together with the spaces after them, so that changes need a word between them. The box of
/// a task and the end of a line are always apart from what is next to them.
fn pieces(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        let mark = mark(bare);
        if mark > 0 {
            out.extend([&bare[..mark], ""]);
        }
        let mut at = mark;
        for word in bare[mark..].split_word_bounds() {
            let end = at + word.len();
            match out.last_mut() {
                Some(last) if at > mark && word.trim().is_empty() => {
                    let start = at - last.len();
                    *last = &bare[start..end];
                }
                _ => out.push(word),
            }
            at = end;
        }
        out.push(&line[bare.len()..]);
    }
    out
}

/// Length of what makes a line an item of a list, with the box of a task.
fn mark(line: &str) -> usize {
    let text = line.trim_start();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let sign = match digits {
        0 => text.starts_with(['-', '*', '+']),
        _ => text[digits..].starts_with(['.', ')']),
    };
    let after = &text[(digits + 1).min(text.len())..];
    if !sign || !after.starts_with([' ', '\t']) {
        return 0;
    }
    let item = after.trim_start();
    let mut inside = item.chars();
    let boxed = inside.next() == Some('[') && inside.next().is_some() && {
        inside.next() == Some(']') && inside.next().is_none_or(char::is_whitespace)
    };
    let boxed = if boxed { item.find(']').map_or(0, |i| i + 1) } else { 0 };
    line.len() - item[boxed..].trim_start().len()
}

fn escape(piece: &str) -> String {
    piece.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                _ => '\\',
            },
            c => c,
        });
    }
    out
}

/// The names of the properties at the top of a note.
fn properties(text: &str) -> impl Iterator<Item = &str> {
    let mut lines = text.lines();
    let there = lines.next() == Some("---");
    lines
        .take_while(move |l| there && *l != "---")
        .filter(|l| !l.starts_with([' ', '\t', '-', '#']))
        .filter_map(|l| l.split_once(':'))
        .map(|(key, _)| key.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(base: &str, ours: &str, theirs: &str, joined: Option<&str>) {
        assert_eq!(merge(base, ours, theirs).as_deref(), joined, "{ours:?} and {theirs:?}");
    }

    #[test]
    fn changes_in_different_places_are_joined() {
        let base = "# Garden\n\nBeans\nSoil\n\nWater daily.\n";
        let ours = "# Garden\n\nBeans and peas\nSoil\n\nWater daily.\n";
        let theirs = "# Garden\n\nBeans\nSoil\n\nWater daily.\n\nCall Ann.\n";
        let joined = "# Garden\n\nBeans and peas\nSoil\n\nWater daily.\n\nCall Ann.\n";
        check(base, ours, theirs, Some(joined));
        check(base, theirs, ours, Some(joined));
        check(base, base, ours, Some(ours));
        check(base, ours, base, Some(ours));
        check(base, ours, ours, Some(ours));
        // A line that one side removed stays away if the other did not touch it.
        check("a\nb\nc\nd\n", "a\nc\nd\n", "a\nb\nc\nD\n", Some("a\nc\nD\n"));
        check("", "a\n", "b\n", Some("b\na\n"));
    }

    #[test]
    fn neighbors_in_a_list_do_not_get_in_the_way() {
        let base = "- [ ] Beans\n- [ ] Soil\n- [ ] Call Ann\n";
        let ours = "- [x] Beans\n- [ ] Soil\n- [x] Call Ann\n";
        let theirs = "- [ ] Beans\n- [x] Soil\n- [ ] Call Ann today\n";
        check(base, ours, theirs, Some("- [x] Beans\n- [x] Soil\n- [x] Call Ann today\n"));
        // Ticked in one place and written on in the other.
        check("- [ ] Call", "- [x] Call", "- [ ] Call Ann", Some("- [x] Call Ann"));
        check("1. [ ] Call\n", "1. [x] Call\n", "1. [ ] Phone\n", Some("1. [x] Phone\n"));
    }

    #[test]
    fn lines_added_at_the_same_place_follow_each_other() {
        check("# Today\n", "# Today\nours\n", "# Today\ntheirs\n", Some("# Today\ntheirs\nours\n"));
        // Without an end of the last line as well.
        check("# Today", "# Today\nours", "# Today\ntheirs", Some("# Today\ntheirs\nours"));
        check("a", "a\nb", "a\nc\n", Some("a\nc\nb\n"));
        // What arrived earlier is not there twice.
        check("a\n", "a\nb\nc\n", "a\nb\n", Some("a\nb\nc\n"));
        check("a\n", "a\nb\nc\n", "a\nb\nd\n", Some("a\nb\nd\nc\n"));
    }

    #[test]
    fn words_of_one_line_are_joined_unless_they_are_the_same_or_neighbors() {
        let base = "Water the beans every morning before work.\n";
        let ours = "Water the peas every morning before work.\n";
        let theirs = "Water the beans every morning before breakfast.\n";
        check(base, ours, theirs, Some("Water the peas every morning before breakfast.\n"));
        check(base, ours, "Water the roses every morning before work.\n", None);
        check(base, ours, "Water the beans twice, every morning before work.\n", None);
        check(base, "", theirs, None);
        check("buy\n", "buy milk\n", "buy milk and eggs\n", None);
        check("a\\n b c\r\n", "A\\n b c\r\n", "a\\n b C\r\n", Some("A\\n b C\r\n"));
    }

    #[test]
    fn properties_stay_readable() {
        let base = "---\ntags: a\n---\nText\n";
        let ours = "---\ntags: a\ndue: 2027-01-01\n---\nText\n";
        let theirs = "---\ntags: a\nstatus: new\n---\nText\n";
        let joined = "---\ntags: a\nstatus: new\ndue: 2027-01-01\n---\nText\n";
        check(base, ours, theirs, Some(joined));
        check(base, ours, "---\ntags: a\ndue: 2027-02-02\n---\nText\n", None);
        // Both added the first one.
        let (ours, theirs) = ("---\na: 1\n---\nText\n", "---\nb: 2\n---\nText\n");
        check("Text\n", ours, theirs, Some("---\nb: 2\na: 1\n---\nText\n"));
        check("Text\n", ours, "---\na: 2\n---\nText\n", None);
    }

    /// Numbers that look random and are the same in every run.
    fn dice(seed: u64) -> impl FnMut(usize) -> usize {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move |n| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as usize % n.max(1)
        }
    }

    #[test]
    fn nothing_that_was_written_gets_lost() {
        let mut joined = 0;
        for seed in 0..3000 {
            let mut roll = dice(seed);
            let base: Vec<String> =
                (0..roll(12)).map(|i| format!("line {i} of the note")).collect();
            let mut change = |who: &str| {
                let mut lines = base.clone();
                for i in 0..1 + roll(4) {
                    let at = roll(lines.len() + 1);
                    match roll(3) {
                        0 => lines.insert(at, format!("{who}{i} is new")),
                        1 if at < lines.len() => lines[at] = format!("{who}{i} {}", lines[at]),
                        2 if at < lines.len() => _ = lines.remove(at),
                        _ => lines.push(format!("{who}{i} at the end")),
                    }
                }
                lines
            };
            let (ours, theirs) = (change("our"), change("their"));
            let text = |lines: &[String], end: bool| lines.join("\n") + if end { "\n" } else { "" };
            let ends = [roll(2) == 0, roll(2) == 0, roll(2) == 0];
            let texts = [text(&base, ends[0]), text(&ours, ends[1]), text(&theirs, ends[2])];
            let Some(out) = merge(&texts[0], &texts[1], &texts[2]) else { continue };
            joined += 1;
            // Every word that somebody added is there, and what nobody touched as well.
            for word in ours.iter().chain(&theirs).flat_map(|l| l.split(' ')) {
                if word.starts_with("our") || word.starts_with("their") {
                    assert!(
                        out.contains(word),
                        "{seed}: {word} is missing in {out:?} of {texts:?}"
                    );
                }
            }
            for line in base.iter().filter(|l| ours.contains(l) && theirs.contains(l)) {
                assert!(out.lines().any(|o| o == line), "{seed}: {line} is missing in {out:?}");
            }
            assert!(!out.contains("<<<<") && !out.contains("===="));
        }
        assert!(joined > 1000, "only {joined}");
    }
}
