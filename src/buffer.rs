//! Text with undo and several cursors. Knows nothing about Markdown or drawing.

use similar::{ChangeTag, TextDiff};
use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;
use unicode_segmentation::GraphemeCursor;

/// A selection between two byte offsets. The cursor is at `head`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn at(pos: usize) -> Self {
        Self { anchor: pos, head: pos }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// Replaces `range` with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub text: String,
}

impl Change {
    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self { range: at..at, text: text.into() }
    }

    pub fn delete(range: Range<usize>) -> Self {
        Self { range, text: String::new() }
    }

    pub fn replace(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }
}

/// What an edit was. Undo joins neighboring edits of the same kind, except `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Type,
    Delete,
    Other,
    /// Tidies up after the previous edit and is always undone together with it.
    Follow,
}

/// A set of changes and, optionally, where the selections go afterwards.
#[derive(Clone, Debug)]
pub struct Edit {
    pub changes: Vec<Change>,
    pub after: Option<Vec<Sel>>,
    pub kind: Kind,
}

impl Edit {
    pub fn new(changes: Vec<Change>) -> Self {
        Self { changes, after: None, kind: Kind::Other }
    }

    pub fn then(mut self, after: Vec<Sel>) -> Self {
        self.after = Some(after);
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
}

/// Where a position ends up after `changes`. Text inserted exactly at `pos` goes before it.
pub fn map(changes: &[Change], pos: usize) -> usize {
    let mut delta = 0isize;
    for c in changes {
        if c.range.start > pos {
            break;
        }
        if pos <= c.range.end {
            return (c.range.start as isize + delta) as usize + c.text.len();
        }
        delta += c.text.len() as isize - c.range.len() as isize;
    }
    (pos as isize + delta) as usize
}

/// Like [`map`], but text inserted exactly at `pos` goes after it.
pub fn map_before(changes: &[Change], pos: usize) -> usize {
    let mut delta = 0isize;
    for c in changes {
        if c.range.start >= pos {
            break;
        }
        if pos <= c.range.end {
            return (c.range.start as isize + delta) as usize + c.text.len();
        }
        delta += c.text.len() as isize - c.range.len() as isize;
    }
    (pos as isize + delta) as usize
}

/// The changes that turn one text into another, line by line and without what stays the same.
fn differences(old: &str, new: &str) -> Vec<Change> {
    let diff = TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(old, new);
    let mut out = Vec::new();
    let mut at = 0;
    for op in diff.ops() {
        let (mut gone, mut added) = (Vec::new(), Vec::new());
        for line in diff.iter_changes(op) {
            match line.tag() {
                ChangeTag::Equal => at += line.value().len(),
                ChangeTag::Delete => gone.push(line.value()),
                ChangeTag::Insert => added.push(line.value()),
            }
        }
        // As many lines as before are most likely the same ones, so each is compared by itself.
        if gone.len() == added.len() {
            for (a, b) in gone.into_iter().zip(added) {
                out.push(difference(at, a, b));
                at += a.len();
            }
        } else {
            out.push(difference(at, &gone.concat(), &added.concat()));
            at += gone.concat().len();
        }
    }
    out
}

/// What is different between two texts, the first of which begins at a position.
fn difference(at: usize, old: &str, new: &str) -> Change {
    let same = |(a, b): &(char, char)| a == b;
    let size = |(a, _): (char, char)| a.len_utf8();
    let start: usize = old.chars().zip(new.chars()).take_while(same).map(size).sum();
    let (old, new) = (&old[start..], &new[start..]);
    let end: usize = old.chars().rev().zip(new.chars().rev()).take_while(same).map(size).sum();
    Change::replace(at + start..at + start + old.len() - end, &new[..new.len() - end])
}

/// A change that was made, positioned in the text as it was before the edit.
#[derive(Clone, Debug)]
struct Applied {
    at: usize,
    removed: String,
    inserted: String,
}

#[derive(Clone, Debug)]
struct Step {
    edits: Vec<Vec<Applied>>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    kind: Kind,
    time: f64,
}

/// Steps kept for undo. Older ones are forgotten.
const MAX_UNDO: usize = 2000;
/// A pause longer than this many seconds starts a new undo step.
const PAUSE: f64 = 1.5;
/// Edits remembered for [`Buffer::since`].
const MAX_LOG: usize = 64;

#[derive(Clone, Debug)]
pub struct Buffer {
    text: String,
    /// Where each line starts. There is always at least one line.
    lines: Vec<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    version: u64,
    /// Recent edits and the version each of them led to, oldest first.
    log: VecDeque<(u64, Vec<Change>)>,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl Buffer {
    pub fn new(text: String) -> Self {
        let mut b = Self {
            text,
            lines: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            version: 1,
            log: VecDeque::new(),
        };
        b.index();
        b
    }

    /// Edits made after `version`, so that positions from back then can be moved along.
    /// Returns `None` when that was too long ago.
    pub fn since(&self, version: u64) -> Option<impl Iterator<Item = &[Change]>> {
        let known = version >= self.version || self.log.front().is_some_and(|l| l.0 <= version + 1);
        known.then(|| self.log.iter().filter(move |l| l.0 > version).map(|l| l.1.as_slice()))
    }

    fn remember(&mut self, changes: Vec<Change>) {
        self.log.push_back((self.version, changes));
        // Undoing a long step adds many entries at once. Never keep only some of them.
        while self.log.len() > MAX_LOG {
            let oldest = self.log[0].0;
            self.log.retain(|l| l.0 != oldest);
        }
    }

    fn index(&mut self) {
        self.lines.clear();
        self.lines.push(0);
        let ends = self.text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1);
        self.lines.extend(ends);
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Changes with every edit, undo and redo.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn line_starts(&self) -> &[usize] {
        &self.lines
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Nearest character boundary at or before `pos`.
    pub fn floor(&self, pos: usize) -> usize {
        let pos = pos.min(self.text.len());
        (0..=pos).rev().find(|p| self.text.is_char_boundary(*p)).unwrap_or(0)
    }

    /// Applies an edit at time `now`, moving `sels` along. Returns the changes that took effect.
    pub fn apply(&mut self, edit: Edit, sels: &mut Vec<Sel>, now: f64) -> Vec<Change> {
        let before = sels.clone();
        let Edit { changes, after, kind } = edit;
        let changes = tidy(changes, &self.text);
        *sels = match after {
            Some(after) => after,
            None => {
                let to = |p| map(&changes, p);
                sels.iter().map(|s| Sel::new(to(s.anchor), to(s.head))).collect()
            }
        };
        if changes.is_empty() {
            normalize(sels, self.text.len());
            return changes;
        }
        let applied: Vec<Applied> = changes
            .iter()
            .map(|c| Applied {
                at: c.range.start,
                removed: self.text[c.range.clone()].to_owned(),
                inserted: c.text.clone(),
            })
            .collect();
        for c in changes.iter().rev() {
            self.text.replace_range(c.range.clone(), &c.text);
        }
        self.index();
        self.version += 1;
        self.remember(changes.clone());
        for s in sels.iter_mut() {
            *s = Sel::new(self.floor(s.anchor), self.floor(s.head));
        }
        normalize(sels, self.text.len());
        self.redo.clear();

        let joins = |last: &Step| {
            // Typing a new word after a space starts a new step, so undo works word by word.
            let new_word = kind == Kind::Type
                && applied.iter().all(|a| a.inserted.chars().all(|c| !c.is_whitespace()))
                && last
                    .edits
                    .last()
                    .is_some_and(|e| e.iter().all(|a| a.inserted.ends_with(char::is_whitespace)));
            kind == Kind::Follow
                || kind != Kind::Other
                    && last.kind == kind
                    && last.after == before
                    && now - last.time < PAUSE
                    && !new_word
        };
        match self.undo.last_mut().filter(|l| joins(l)) {
            Some(last) => {
                last.edits.push(applied);
                last.after = sels.clone();
                last.time = now;
                if kind == Kind::Follow {
                    last.kind = Kind::Other; // Typing on starts a new step.
                }
            }
            None => {
                let after = sels.clone();
                self.undo.push(Step { edits: vec![applied], before, after, kind, time: now });
                if self.undo.len() > MAX_UNDO {
                    self.undo.remove(0);
                }
            }
        }
        changes
    }

    /// Replaces the whole text with changes as small as possible, so cursors stay in place.
    pub fn replace_all(&mut self, new: &str, sels: &mut Vec<Sel>, now: f64) -> Vec<Change> {
        self.apply(Edit::new(differences(&self.text, new)), sels, now)
    }

    /// Takes back the last step. Returns false when there is nothing to undo.
    pub fn undo(&mut self, sels: &mut Vec<Sel>) -> bool {
        let Some(step) = self.undo.pop() else { return false };
        self.version += 1;
        for edit in step.edits.iter().rev() {
            // Positions are from before the edit, so later ones have shifted by now.
            let mut delta = 0isize;
            let mut back = Vec::with_capacity(edit.len());
            for a in edit {
                let at = (a.at as isize + delta) as usize;
                back.push(Change::replace(at..at + a.inserted.len(), a.removed.as_str()));
                delta += a.inserted.len() as isize - a.removed.len() as isize;
            }
            for c in back.iter().rev() {
                self.text.replace_range(c.range.clone(), &c.text);
            }
            self.remember(back);
        }
        self.finish(sels, &step.before);
        self.redo.push(step);
        true
    }

    pub fn redo(&mut self, sels: &mut Vec<Sel>) -> bool {
        let Some(step) = self.redo.pop() else { return false };
        self.version += 1;
        for edit in &step.edits {
            let again = edit
                .iter()
                .map(|a| Change::replace(a.at..a.at + a.removed.len(), a.inserted.as_str()));
            let again: Vec<Change> = again.collect();
            for c in again.iter().rev() {
                self.text.replace_range(c.range.clone(), &c.text);
            }
            self.remember(again);
        }
        self.finish(sels, &step.after);
        self.undo.push(step);
        true
    }

    fn finish(&mut self, sels: &mut Vec<Sel>, to: &[Sel]) {
        self.index();
        *sels = to.to_vec();
        normalize(sels, self.text.len());
    }
}

/// Sorts changes, drops the ones that do nothing and removes overlaps.
fn tidy(mut changes: Vec<Change>, text: &str) -> Vec<Change> {
    changes.sort_by_key(|c| (c.range.start, c.range.end));
    let mut out: Vec<Change> = Vec::with_capacity(changes.len());
    for mut c in changes {
        if let Some(last) = out.last() {
            c.range.start = c.range.start.max(last.range.end);
            c.range.end = c.range.end.max(c.range.start);
        }
        if text[c.range.clone()] != c.text {
            out.push(c);
        }
    }
    out
}

/// Sorts selections, keeps them inside the text and merges the ones that touch.
pub fn normalize(sels: &mut Vec<Sel>, len: usize) {
    for s in sels.iter_mut() {
        s.anchor = s.anchor.min(len);
        s.head = s.head.min(len);
    }
    if sels.is_empty() {
        sels.push(Sel::default());
    }
    if sels.len() == 1 {
        return;
    }
    sels.sort_by_key(|s| (s.start(), s.end()));
    let mut out: Vec<Sel> = Vec::with_capacity(sels.len());
    for s in sels.drain(..) {
        match out.last_mut() {
            Some(last) if s.start() < last.end() || s.start() == last.start() => {
                let (a, b) = (last.start(), last.end().max(s.end()));
                let backwards = last.head < last.anchor || s.head < s.anchor;
                *last = if backwards { Sel::new(b, a) } else { Sel::new(a, b) };
            }
            _ => out.push(s),
        }
    }
    *sels = out;
}

// Movement

/// Start of the character before `at`, treating accents and joined emoji as one character.
pub fn prev_char(text: &str, at: usize) -> usize {
    GraphemeCursor::new(at, text.len(), true).prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

pub fn next_char(text: &str, at: usize) -> usize {
    let next = GraphemeCursor::new(at, text.len(), true).next_boundary(text, 0).ok().flatten();
    next.unwrap_or(text.len())
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' || c == '\u{2019}' {
        Class::Word
    } else {
        Class::Other
    }
}

/// End of the word at or after `at`. Stops at line ends.
pub fn next_word(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices().peekable();
    if let Some((_, '\n')) = chars.peek() {
        return at + 1;
    }
    let mut seen: Option<Class> = None;
    for (i, c) in chars {
        let k = class(c);
        let stop = c == '\n' || seen.is_some_and(|s| s != Class::Space && s != k);
        if stop {
            return at + i;
        }
        if seen.is_none_or(|s| s == Class::Space) {
            seen = Some(k);
        }
    }
    text.len()
}

/// Start of the word before `at`. Stops at line starts.
pub fn prev_word(text: &str, at: usize) -> usize {
    if text[..at].ends_with('\n') {
        return at - 1;
    }
    let mut seen: Option<Class> = None;
    let mut pos = at;
    for (i, c) in text[..at].char_indices().rev() {
        let k = class(c);
        let stop = c == '\n' || seen.is_some_and(|s| s != Class::Space && s != k);
        if stop {
            return pos;
        }
        if seen.is_none_or(|s| s == Class::Space) {
            seen = Some(k);
        }
        pos = i;
    }
    0
}

/// The word, run of spaces or run of symbols around `at`, for double-click.
pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let after = text[at..].chars().next().filter(|c| *c != '\n').map(class);
    let before = text[..at].chars().next_back().filter(|c| *c != '\n').map(class);
    let want = match (before, after) {
        (Some(Class::Word), _) | (_, Some(Class::Word)) => Class::Word,
        (_, Some(k)) | (Some(k), None) => k,
        (None, None) => return at..at,
    };
    let same = |c: &char| *c != '\n' && class(*c) == want;
    let back: usize = text[..at].chars().rev().take_while(same).map(char::len_utf8).sum();
    let ahead: usize = text[at..].chars().take_while(same).map(char::len_utf8).sum();
    at - back..at + ahead
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn type_in(b: &mut Buffer, sels: &mut Vec<Sel>, text: &str, now: f64) {
        for c in text.chars() {
            let changes = sels.iter().map(|s| Change::replace(s.range(), c)).collect();
            b.apply(Edit::new(changes).kind(Kind::Type), sels, now);
        }
    }

    #[test]
    fn undo_works_word_by_word() {
        let (mut b, mut s) = (Buffer::default(), vec![Sel::at(0)]);
        type_in(&mut b, &mut s, "one two", 0.0);
        assert!(b.undo(&mut s));
        assert_eq!((b.text(), s[0]), ("one ", Sel::at(4)));
        assert!(b.undo(&mut s) && b.text().is_empty());
        assert!(!b.undo(&mut s));
        assert!(b.redo(&mut s) && b.redo(&mut s) && !b.redo(&mut s));
        assert_eq!((b.text(), s[0]), ("one two", Sel::at(7)));
    }

    #[test]
    fn a_pause_splits_undo_steps() {
        let (mut b, mut s) = (Buffer::default(), vec![Sel::at(0)]);
        type_in(&mut b, &mut s, "ab", 0.0);
        type_in(&mut b, &mut s, "cd", 5.0);
        b.undo(&mut s);
        assert_eq!(b.text(), "ab");
    }

    #[test]
    fn follow_up_edits_are_undone_together() {
        let (mut b, mut s) = (Buffer::new("1. a\n2. b".into()), vec![Sel::at(4)]);
        b.apply(Edit::new(vec![Change::insert(4, "\n2. ")]), &mut s, 0.0);
        let fix = Edit::new(vec![Change::replace(9..10, "3")]).kind(Kind::Follow);
        b.apply(fix, &mut s, 9.0);
        assert_eq!((b.text(), s[0]), ("1. a\n2. \n3. b", Sel::at(8)));
        b.undo(&mut s);
        assert_eq!((b.text(), s[0]), ("1. a\n2. b", Sel::at(4)));
    }

    #[test]
    fn many_cursors_edit_together() {
        let mut b = Buffer::new("a\nb\nc".into());
        let mut s = vec![Sel::at(1), Sel::at(3), Sel::at(5)];
        type_in(&mut b, &mut s, "\u{17c}!", 0.0);
        assert_eq!(b.text(), "a\u{17c}!\nb\u{17c}!\nc\u{17c}!");
        assert_eq!(s.iter().map(|s| s.head).collect::<Vec<_>>(), [4, 9, 14]);
        b.undo(&mut s);
        assert_eq!((b.text(), s.len()), ("a\nb\nc", 3));
    }

    #[test]
    fn overlapping_changes_and_selections_merge() {
        let mut b = Buffer::new("hello world".into());
        let mut s = vec![Sel::at(3), Sel::at(5)];
        let changes = vec![Change::delete(0..3), Change::delete(0..5)];
        b.apply(Edit::new(changes), &mut s, 0.0);
        assert_eq!((b.text(), s.as_slice()), (" world", [Sel::at(0)].as_slice()));
        b.undo(&mut s);
        assert_eq!(b.text(), "hello world");
    }

    #[test]
    fn replacing_everything_keeps_the_cursor() {
        let mut b = Buffer::new("one\ntwo\nthree".into());
        let mut s = vec![Sel::at(10)];
        let changes = b.replace_all("one\n2\nthree", &mut s, 0.0);
        assert_eq!(changes, [Change::replace(4..7, "2")]);
        assert_eq!((b.text(), s[0].head), ("one\n2\nthree", 8));
        // Changes above and below leave the place in between alone.
        let mut s = vec![Sel::at(7)];
        b.replace_all("zero\none\n2 or\nthree and four", &mut s, 0.0);
        assert_eq!((b.text(), s[0].head), ("zero\none\n2 or\nthree and four", 15));
        b.undo(&mut s);
        assert_eq!(b.text(), "one\n2\nthree");
        // Multi-byte characters that share bytes must not be split.
        let mut b = Buffer::new("\u{105}".into());
        b.replace_all("\u{107}", &mut s, 0.0);
        assert_eq!(b.text(), "\u{107}");
        b.replace_all("", &mut s, 0.0);
        assert_eq!(b.text(), "");
    }

    #[test]
    fn line_starts_are_known() {
        assert_eq!(Buffer::new("ab\n\ncd".into()).line_starts(), [0, 3, 4]);
    }

    #[test]
    fn words_and_characters() {
        let t = "za\u{17c}\u{f3}\u{142}\u{107}, g\u{119}\u{15b}l\u{105}!\nx e\u{301}";
        let end = t.find(',').unwrap();
        assert_eq!(next_word(t, 0), end);
        assert_eq!(next_word(t, end), end + 1);
        assert_eq!(prev_word(t, end + 2), end);
        assert_eq!(word_at(t, 4), 0..end);
        let nl = t.find('\n').unwrap();
        assert_eq!((next_word(t, nl), prev_word(t, nl + 1)), (nl + 1, nl));
        // An accent written as its own character moves together with its letter.
        assert_eq!(prev_char(t, t.len()), t.len() - 3);
        assert_eq!(next_char(t, t.len() - 3), t.len());
    }

    /// A small deterministic generator, so failures can be repeated.
    pub struct Rng(pub u64);
    impl Rng {
        pub fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }
    }

    #[test]
    fn random_edits_undo_and_redo_exactly() {
        let mut rng = Rng(42);
        for _ in 0..200 {
            let mut b = Buffer::new("Zw\u{105}tpi\u{119}\nna - [ ] \u{1f980}\n\nend".into());
            let mut sels = vec![Sel::at(0)];
            let start = b.text().to_owned();
            for step in 0..20 {
                let changes = (0..1 + rng.below(3))
                    .map(|_| {
                        let (x, y) = (rng.below(b.len() + 1), rng.below(b.len() + 1));
                        let (x, y) = (b.floor(x.min(y)), b.floor(x.max(y).min(x.min(y) + 4)));
                        let text = ["", "x", "\n", "\u{142}\u{f3}", " a "][rng.below(5)];
                        Change::replace(x..y, text)
                    })
                    .collect();
                b.apply(Edit::new(changes), &mut sels, step as f64);
                assert!(sels.iter().all(|s| b.text().is_char_boundary(s.head)));
                assert_eq!(b.line_count(), b.text().matches('\n').count() + 1);
            }
            let end = b.text().to_owned();
            while b.undo(&mut sels) {}
            assert_eq!(b.text(), start);
            while b.redo(&mut sels) {}
            assert_eq!(b.text(), end);
        }
    }

    #[test]
    fn a_copy_can_follow_every_edit() {
        let mut rng = Rng(7);
        let mut b = Buffer::new("one \u{17c}two\nthree\n".into());
        let mut sels = vec![Sel::at(0)];
        let (mut copy, mut seen) = (b.text().to_owned(), b.version());
        for step in 0..3000 {
            match rng.below(4) {
                0 => _ = b.undo(&mut sels),
                1 => _ = b.redo(&mut sels),
                n => {
                    let at = b.floor(rng.below(b.len() + 1));
                    let end = b.floor((at + rng.below(3)).min(b.len()));
                    let c = Change::replace(at..end.max(at), ["\u{142}", "ab\n"][n - 2]);
                    let kind = [Kind::Type, Kind::Other, Kind::Follow][rng.below(3)];
                    b.apply(Edit::new(vec![c]).kind(kind), &mut sels, step as f64 * 0.3);
                }
            }
            if rng.below(3) == 0 {
                match b.since(seen) {
                    Some(edits) => {
                        for edit in edits {
                            for c in edit.iter().rev() {
                                copy.replace_range(c.range.clone(), &c.text);
                            }
                        }
                    }
                    None => copy = b.text().to_owned(),
                }
                seen = b.version();
                assert_eq!(copy, b.text());
            }
        }
        assert!(b.since(0).is_none());
    }
}
