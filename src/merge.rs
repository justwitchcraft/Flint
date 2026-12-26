//! Joins what was written into one note in two places, such as on two devices.
//!
//! Lines that only one side touched are taken from there. Where both changed something, lines that
//! look alike are taken for the same one, and their words are compared. What cannot be joined
//! without guessing is left to somebody who can read it.

use similar::{MergeResolution, TextMerge};
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;

/// The largest number of pairs of lines that are compared with each other.
const MOST: usize = 20_000;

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

/// The one of two texts that has all lines of the other, in the same order.
pub fn whole<'a>(a: &'a str, b: &'a str) -> Option<&'a str> {
    let within = |all: &str, part: &str| {
        let mut lines = all.lines();
        part.lines().all(|line| lines.any(|l| l == line))
    };
    if within(a, b) { Some(a) } else { within(b, a).then_some(b) }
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
            _ => {
                let base: String =
                    region.base_range().filter_map(|i| merged.base_line(i)).collect();
                out.push_str(&neighbors(&base, &ours, &theirs)?);
            }
        }
    }
    Some(out)
}

/// Joins changes to lines that are next to each other.
fn neighbors(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let split = |s| str::split_inclusive(s, '\n').collect::<Vec<_>>();
    let (base, ours, theirs) = (split(base), split(ours), split(theirs));
    let (in_ours, in_theirs) = (pairs(&base, &ours)?, pairs(&base, &theirs)?);
    let mut out = String::new();
    // The first lines that were not written yet.
    let (mut b, mut o, mut t) = (0, 0, 0);
    for (i, line) in base.iter().enumerate() {
        // Both sides still have this line, so what is before and after it can be told apart.
        let (Some(oi), Some(ti)) = (in_ours[i], in_theirs[i]) else { continue };
        out.push_str(&between(&base[b..i], &ours[o..oi], &theirs[t..ti])?);
        out.push_str(&words(line, ours[oi], theirs[ti])?);
        (b, o, t) = (i + 1, oi + 1, ti + 1);
    }
    out.push_str(&between(&base[b..], &ours[o..], &theirs[t..])?);
    Some(out)
}

/// Finds the line that every line of `base` has become, if there is one.
fn pairs(base: &[&str], side: &[&str]) -> Option<Vec<Option<usize>>> {
    if base.len() * side.len() > MOST {
        return None;
    }
    let text = |line: &&'_ str| -> Vec<String> {
        let bare = line.trim_end();
        let words = bare[mark(bare)..].split_word_bounds().filter(|w| !w.trim().is_empty());
        words.map(str::to_owned).collect()
    };
    let (olds, news): (Vec<_>, Vec<_>) =
        (base.iter().map(text).collect(), side.iter().map(text).collect());
    // The best sum for the ends of both, beginning with a line each.
    let mut best = vec![vec![0.0f32; side.len() + 1]; base.len() + 1];
    let mut like = vec![vec![0.0f32; side.len()]; base.len()];
    for i in (0..base.len()).rev() {
        for j in (0..side.len()).rev() {
            like[i][j] = if base[i] == side[j] { 1.0 } else { 0.9 * alike(&olds[i], &news[j]) };
            best[i][j] = (like[i][j] + best[i + 1][j + 1]).max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }
    let (mut out, mut i, mut j) = (vec![None; base.len()], 0, 0);
    while i < base.len() && j < side.len() {
        if best[i][j] == best[i + 1][j] {
            i += 1;
        } else if best[i][j] == best[i][j + 1] {
            j += 1;
        } else {
            out[i] = Some(j);
            (i, j) = (i + 1, j + 1);
        }
    }
    // Something else at the same place is still the same line.
    let (mut b, mut s) = (0, 0);
    for i in 0..=base.len() {
        let end = if i < base.len() { out[i] } else { Some(side.len()) };
        let Some(end) = end else { continue };
        if i - b == end - s {
            (b..i).zip(s..).for_each(|(b, s)| out[b] = Some(s));
        }
        (b, s) = (i + 1, end + 1);
    }
    Some(out)
}

/// How much the words of two lines have in common: 0 if they are not the same line, and up to 1.
fn alike(a: &[String], b: &[String]) -> f32 {
    // Something was only added at the end.
    if a.starts_with(b) || b.starts_with(a) {
        return if a.is_empty() == b.is_empty() { 1.0 } else { 0.0 };
    }
    let mut left: HashMap<&String, usize> = HashMap::new();
    a.iter().for_each(|w| *left.entry(w).or_default() += 1);
    let both = b.iter().filter(|w| match left.get_mut(w) {
        Some(n) if *n > 0 => {
            *n -= 1;
            true
        }
        _ => false,
    });
    let share = 2.0 * both.count() as f32 / (a.len() + b.len()) as f32;
    if share >= 0.5 { share } else { 0.0 }
}

/// Joins what is between two lines that both sides have.
fn between(base: &[&str], ours: &[&str], theirs: &[&str]) -> Option<String> {
    let within = |part: &[&str], all: &[&str]| {
        let mut lines = all.iter();
        part.iter().all(|line| lines.any(|l| l == line))
    };
    // Without lines that one side removed, if that is all it did, what the other one added stays.
    let without = |all: &[&str], less: &[&str]| -> String {
        let mut stay = less.iter().peekable();
        let mut old = base.iter().peekable();
        let keep = |line: &&&str| {
            if old.next_if_eq(line).is_none() { true } else { stay.next_if_eq(line).is_some() }
        };
        all.iter().filter(keep).copied().collect()
    };
    match () {
        () if ours == theirs || theirs == base => Some(ours.concat()),
        () if ours == base => Some(theirs.concat()),
        () if base.is_empty() => Some(both(ours, theirs)),
        () if within(ours, base) && within(base, theirs) => Some(without(theirs, ours)),
        () if within(theirs, base) && within(base, ours) => Some(without(ours, theirs)),
        () => None,
    }
}

/// Lines that were added at the same place. Those that both begin with are written once.
fn both(ours: &[&str], theirs: &[&str]) -> String {
    let start = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
    let (first, ours) = ours.split_at(start);
    let theirs = &theirs[start..];
    // Properties also end with the same line.
    let front = first.first() == Some(&"---\n");
    let ends = ours.iter().rev().zip(theirs.iter().rev());
    let end = ends.take_while(|(a, b)| front && a == b).count();
    let (ours, last) = ours.split_at(ours.len() - end);
    [first, &theirs[..theirs.len() - end], ours, last].concat().concat()
}

/// Joins changes to different words of the same line.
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
        check("a\nb\nc\n", "a\nc\n", "a\nx\nb\ny\nc\n", Some("a\nx\ny\nc\n"));
        check("a\nb\nc\n", "a\nx\nb\nc\n", "a\nc\n", Some("a\nx\nc\n"));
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
        let (ours, theirs) =
            ("- [x] Call\n- [ ] Peas\n", "- [ ] Call Ann today or so\n- [ ] Corn\n");
        let joined = "- [x] Call Ann today or so\n- [ ] Corn\n- [ ] Peas\n";
        check("- [ ] Call\n", ours, theirs, Some(joined));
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
        // Two new lines instead of the same old one.
        check("Water the beans\n", "Give peas a drink\n", "Buy some corn\n", None);
        check("a\\n b c\r\n", "A\\n b c\r\n", "a\\n b C\r\n", Some("A\\n b C\r\n"));
    }

    #[test]
    fn a_text_that_only_grew_has_everything() {
        assert_eq!(whole("a\nb\n", "a\nx\nb\ny"), Some("a\nx\nb\ny"));
        assert_eq!(whole("a\nx\nb", "a\nb\n"), Some("a\nx\nb"));
        assert_eq!(whole("", "a"), Some("a"));
        assert_eq!(whole("a\nb", "b\na"), None);
        assert_eq!(whole("a", "ab"), None);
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
                    let count = out.split_whitespace().filter(|w| *w == word).count();
                    assert_eq!(count, 1, "{seed}: {word} in {out:?} of {texts:?}");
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
