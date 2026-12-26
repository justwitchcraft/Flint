//! Finds misspelled words in the parts of a note that are written in a language.

use super::blocks::{Role, cells};
use super::inline::{Elem, Kind};
use super::ops::Note;
use crate::md::Dest;
use crate::spell::Spelling;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Symbols that make a word part of a path, a name or an address.
const JOINTS: [char; 8] = ['/', '\\', '@', '#', '$', '.', ':', '+'];

/// Misspelled words in a line, as places in the note.
pub fn find(n: &Note, line: usize, spelling: &Spelling) -> Vec<Range<usize>> {
    let l = &n.model.lines[line];
    let whole = l.content..l.end;
    let parts = match l.role {
        Role::TableRule => return Vec::new(),
        _ if l.table() => {
            let cells = cells(n.src(whole.clone())).into_iter();
            cells.map(|c| whole.start + c.start..whole.start + c.end).collect()
        }
        _ if l.inline() => vec![whole],
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for part in parts {
        let text = n.src(part.clone());
        let mut elems = None;
        for (at, word) in text.unicode_word_indices() {
            let bare = word.trim_start_matches(['_', '\'']);
            let from = part.start + at + word.len() - bare.len();
            let bare = bare.trim_end_matches(['_', '\'', '\u{2019}']);
            let r = from..from + bare.len();
            if spelling.right(bare) || joined(n.text, &r, spelling) {
                continue;
            }
            let elems = elems.get_or_insert_with(|| n.elements(part.start));
            if prose(n, &r, elems) {
                out.push(r);
            }
        }
    }
    out
}

/// True if a word is only a part of something longer that should be left alone.
fn joined(text: &str, r: &Range<usize>, spelling: &Spelling) -> bool {
    let (before, after) = (&text[..r.start], &text[r.end..]);
    let next = after.chars().next();
    // A dot or a colon usually ends a sentence, unless something follows at once.
    let ends = matches!(next, Some('.' | ':'))
        && after.chars().nth(1).is_none_or(|c| !c.is_alphanumeric() && c != '/');
    let marks: [char; 4] = ['*', '_', '=', '~'];
    let glued = |rest: &str, c: Option<char>| {
        rest.len() < text.len() && c.is_some_and(char::is_alphanumeric)
    };
    let (left, right) = (before.trim_end_matches(marks), after.trim_start_matches(marks));
    let left = left.len() < before.len() && glued(left, left.chars().next_back());
    let right = right.len() < after.len() && glued(right, right.chars().next());
    if left
        || right
        || before.ends_with(JOINTS) && !before.ends_with(": ")
        || !ends && next.is_some_and(|c| JOINTS.contains(&c))
    {
        return true;
    }
    // Words such as `wi-fi` are only known as a whole.
    let part = |c: char| !c.is_alphanumeric() && c != '-' && c != '\'';
    let from =
        before.rfind(part).map_or(0, |i| i + before[i..].chars().next().map_or(0, char::len_utf8));
    let to = after.find(part).map_or(text.len(), |i| r.end + i);
    let all = text[from..to].trim_matches('-');
    all.len() > r.len() && all.contains('-') && spelling.right(all)
}

/// Whether a word is a part of a sentence, and not of code, an address or the like.
fn prose(n: &Note, r: &Range<usize>, elems: &[Elem]) -> bool {
    let over = |e: &&Elem| e.range.start < r.end && r.start < e.range.end;
    elems.iter().filter(over).all(|e| {
        let inside = e.inner.start <= r.start && r.end <= e.inner.end;
        match &e.kind {
            Kind::Strong | Kind::Emph | Kind::Strike | Kind::Mark => inside,
            Kind::Underline | Kind::Sub | Kind::Sup => inside,
            // The name of a note is no text of this one, but what is shown for it is.
            Kind::Link(Dest::Note { .. }) if n.src(e.range.clone()).starts_with("[[") => {
                inside && n.src(e.range.clone()).contains('|')
            }
            Kind::Link(_) => inside,
            _ => false,
        }
    })
}

/// The misspelled word at a place, if there is one.
pub fn at(n: &Note, pos: usize, spelling: &Spelling) -> Option<Range<usize>> {
    let line = n.model.line_of(pos);
    find(n, line, spelling).into_iter().find(|r| r.start <= pos && pos <= r.end)
}

/// The first misspelled word after a place. After the last one it starts over.
pub fn next(n: &Note, pos: usize, spelling: &Spelling) -> Option<Range<usize>> {
    let (first, count) = (n.model.line_of(pos), n.model.lines.len());
    (0..=count).find_map(|k| {
        let found = find(n, (first + k) % count, spelling);
        found.into_iter().find(|r| k > 0 || r.start >= pos)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Doc;
    use crate::spell::tests::{folder, write};

    #[test]
    fn only_words_in_sentences_are_judged() {
        let dir = folder("typos");
        write(&dir, "en_US", "UTF-8", &["one", "two", "wi-fi", "don't", "unable"]);
        let s = Spelling::with(&dir);
        let wrong = |text: &str| {
            let doc = Doc::new(text.to_owned());
            let n = doc.note();
            let all = (0..n.model.lines.len()).flat_map(|i| find(&n, i, &s));
            all.map(|r| n.src(r)).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(wrong("One twoo, onne."), "twoo onne");
        assert_eq!(wrong("# Onne\n- [ ] **twoo** _onee_\n> onne"), "Onne twoo onee onne");
        assert_eq!(wrong("| onne | two |\n|---|---|\n| one | twoo |"), "onne twoo");
        assert_eq!(wrong("`onne` $onne$ #onne <u>onne</u> %%onne%% :onne: ~~onne~~"), "onne onne");
        assert_eq!(wrong("```\nonne\n```\n---\nonne: twoo\n---"), "onne twoo", "no front matter");
        assert_eq!(wrong("---\nonne: twoo\n---\none"), "");
        assert_eq!(wrong("[[Onne]] [[Onne|twoo]] [onne](twoo.md) https://onne.tw"), "twoo onne");
        assert_eq!(wrong("src/onne onne.md on_ne o@nne.de 3onne wi-fi don't"), "");
        // A word with formatting in the middle of it is still one word.
        assert_eq!(wrong("un**able** and _o_ne"), "and");
        let doc = Doc::new("one onne\n\ntwoo one".to_owned());
        let n = doc.note();
        assert_eq!((next(&n, 0, &s), next(&n, 8, &s)), (Some(4..8), Some(10..14)));
        assert_eq!((next(&n, 14, &s), at(&n, 8, &s)), (Some(4..8), Some(4..8)));
        assert_eq!(at(&n, 2, &s), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
