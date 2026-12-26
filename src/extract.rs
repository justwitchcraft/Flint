//! Turning a part of a note into a note of its own.

use crate::buffer::Sel;
use crate::edit::blocks::{Line, Model, Role};
use crate::edit::{self, Doc};
use crate::md::{self, Link};
use crate::moves::{Change, Text, retarget};
use crate::names;
use crate::render::same_heading;
use crate::tasks;
use crate::vault::{Vault, alone};
use std::io;
use std::ops::Range;
use std::path::Path;

/// How many letters of a text become a name.
const LONG: usize = 60;

/// A part of a note that is about to be a note of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// This is empty if nothing in the text can be a name.
    pub name: String,
    pub text: String,
    /// What a link takes the place of.
    link: Range<usize>,
    /// What leaves along with it.
    below: Range<usize>,
    /// The heading that became the name.
    heading: Option<String>,
}

/// The beginning of a text as a name, and whether that says all of it.
fn name_of(text: &str) -> (String, bool) {
    let plain = names::clean_name(&edit::plain(text));
    let mut name = plain.as_str();
    if let Some((end, _)) = plain.char_indices().nth(LONG) {
        name = plain[..end].rsplit_once(' ').map_or(&plain[..end], |s| s.0);
    }
    let name = name.trim_end_matches([' ', '.', ',', ':', ';', '-', '\u{2013}', '\u{2014}']);
    let all = name == text.trim().trim_end_matches(['.', ':']);
    (name.to_owned(), all)
}

/// Removes the space that all lines begin with.
fn dedent(text: &str) -> String {
    let space = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let least = text.lines().filter(|l| !l.trim().is_empty()).map(space).min().unwrap_or(0);
    let lines: Vec<&str> = text.lines().map(|l| l.get(least..).unwrap_or("")).collect();
    lines.join("\n")
}

/// The lines around the cursor that belong together: a section, or else a paragraph, a list item
/// with everything below it, a table or a quote.
fn around(m: &Model, line: usize) -> Range<usize> {
    let l = &m.lines[line];
    match l.role {
        Role::Heading(_) if l.quote == 0 => line..m.section(line).end.max(line + 1),
        _ if l.quote != 0 => {
            m.quotes_of(line).first().map_or(line..line + 1, |q| m.quotes[*q].lines.clone())
        }
        _ => edit::block(m, line),
    }
}

/// The lines that are selected. A table or code block is not torn apart.
fn selected(m: &Model, sel: Sel) -> Range<usize> {
    let first = m.line_of(sel.start());
    let mut last = m.line_of(sel.end());
    if last > first && sel.end() == m.lines[last].start {
        last -= 1;
    }
    let block = |i: usize| m.blocks[m.lines[i].block].lines.clone();
    let whole = |i: usize| !m.lines[i].inline() && m.lines[i].role != Role::Blank;
    let start = if whole(first) { block(first).start } else { first };
    start..if whole(last) { block(last).end } else { last + 1 }
}

/// Finds what would become a note: the selection, or what the cursor is in.
pub fn find(doc: &Doc, sel: Sel) -> Option<Part> {
    let (m, text) = (doc.model(), doc.text());
    let l = &m.lines[m.line_of(sel.start())];
    let words = l.content..l.end;
    let inside = !sel.is_empty() && l.inline() && words.start <= sel.start() && sel.end() <= l.end;
    if inside && text[sel.range()].trim() != text[words].trim() {
        let picked = &text[sel.range()];
        let start = sel.start() + picked.len() - picked.trim_start().len();
        let picked = picked.trim();
        let (name, all) = name_of(picked);
        let link = start..start + picked.len();
        let text = if all { String::new() } else { format!("{picked}\n") };
        let below = link.end..link.end;
        return (!picked.is_empty()).then_some(Part { name, text, link, below, heading: None });
    }
    let mut lines = if sel.is_empty() { around(m, m.line_of(sel.head)) } else { selected(m, sel) };
    let nothing = |l: &Line| matches!(l.role, Role::Blank | Role::Front | Role::Property);
    while !lines.is_empty() && nothing(&m.lines[lines.start]) {
        lines.start += 1;
    }
    while !lines.is_empty() && nothing(&m.lines[lines.end - 1]) {
        lines.end -= 1;
    }
    if lines.is_empty() {
        return None;
    }
    let first = &m.lines[lines.start];
    let end = m.lines[lines.end - 1].end;
    let words = &text[first.content..first.end];
    let rest = text.get(first.end + 1..end).unwrap_or("");
    let alone = lines.end <= m.section(lines.start).end;
    if let (Role::Heading(level), 0) = (first.role, first.quote)
        && alone | (lines.len() == 1)
    {
        let (name, all) = name_of(words);
        // The title takes the place of the heading, so everything below it moves up.
        let up = |i: usize| match m.lines[i].role {
            Role::Heading(_) if all => {
                let l = &m.lines[i];
                format!(
                    "{}{}",
                    &text[l.start..l.marker],
                    &text[l.marker + level as usize - 1..l.end]
                )
            }
            _ => text[m.lines[i].range()].to_owned(),
        };
        let from = lines.start + usize::from(all);
        let body: Vec<String> = (from..lines.end).map(up).collect();
        let body = body.join("\n");
        return Some(Part {
            name,
            text: if body.trim().is_empty() {
                String::new()
            } else {
                body.trim_start_matches('\n').to_owned() + "\n"
            },
            link: first.start..first.end,
            below: first.end..end,
            heading: all.then(|| edit::plain(words)),
        });
    }
    if matches!(first.role, Role::Item(_)) {
        // The mark of the item stays in front of the link, and so does the date of a task.
        let task = tasks::words(words);
        let words = if task.is_empty() { words } else { task };
        let link = first.content..first.content + words.len();
        let (name, all) = name_of(words);
        let body = if alone || lines.len() == 1 {
            let head = if all { String::new() } else { format!("{words}\n") };
            head + &dedent(rest)
        } else {
            dedent(&text[first.start..end])
        };
        let text = if body.trim().is_empty() {
            body.trim().to_owned()
        } else {
            body.trim_end().to_owned() + "\n"
        };
        return Some(Part { name, text, link, below: first.end..end, heading: None });
    }
    let (name, all) = if first.inline() { name_of(words) } else { Default::default() };
    let start = if first.quote == 0 { first.marker } else { first.start };
    let whole = &text[start..end];
    let text = if all && rest.is_empty() { String::new() } else { dedent(whole) + "\n" };
    Some(Part { name, text, link: start..end, below: end..end, heading: None })
}

/// The source of a link once it leads to another note. The heading is left out if the note is
/// about nothing else.
fn redirect(vault: &Vault, span: &str, link: &Link, to: &Path, home: &Path, whole: bool) -> String {
    if !span.contains("[[") {
        // An address without a name is a place in the same note.
        let target = if link.target.is_empty() { ".md".to_owned() } else { link.target.clone() };
        let new = retarget(span, &Link { target, ..link.clone() }, to, home, &vault.index);
        return match new.split_once('#') {
            Some((address, _)) if whole => address.to_owned(),
            _ => new,
        };
    }
    let Some((open, inner)) = span.split_once("[[") else { return span.to_owned() };
    let end = inner.find('|').or(inner.find("]]")).unwrap_or(inner.len());
    let (dest, rest) = inner.split_at(end);
    // In a table, the line before other words has a backslash.
    let slash = if dest.ends_with('\\') { "\\" } else { "" };
    let place = dest.trim_end_matches('\\').split_once('#').filter(|_| !whole);
    let place = place.map_or(String::new(), |p| format!("#{}", p.1));
    format!("{open}[[{}{place}{slash}{rest}", vault.link_to(to))
}

impl Vault {
    /// Makes a part of a note a new note next to it, with a link in its place. Links to headings
    /// and blocks in it follow. Also returns where the link ends.
    pub fn split_off(&mut self, path: &Path, part: &Part) -> io::Result<(Change, usize)> {
        let _alone = alone();
        let gone = || io::Error::from(io::ErrorKind::NotFound);
        let before = self.notes.get(path).map(|n| n.text.clone()).ok_or_else(gone)?;
        let new = self.create(path.parent().unwrap_or(Path::new("")), &part.name, &part.text)?;
        let link = format!("[[{}]]", self.link_to(&new));
        let mut rest = before.clone();
        rest.replace_range(part.below.clone(), "");
        rest.replace_range(part.link.clone(), &link);
        let mut end = part.link.start + link.len();
        let (here, there) = (Doc::new(rest.clone()), Doc::new(part.text.clone()));
        let has = |doc: &Doc, place: &str| edit::part(doc, place).is_some();
        // Whether a place has moved, and whether it is all of the new note.
        let moved = |place: &str| {
            let last = place.rsplit('#').next().unwrap_or(place);
            let title = part.heading.as_ref().is_some_and(|h| same_heading(h, last));
            let moved = !has(&here, place) && (title || has(&there, place));
            moved.then_some(title && !has(&there, place))
        };
        let mut texts = Vec::new();
        let mut text = part.text.clone();
        for n in self.notes.values() {
            let (mut after, old) =
                if n.path == path { (rest.clone(), &before) } else { (n.text.clone(), &n.text) };
            let analyzed;
            let links = if n.path == path {
                analyzed = md::analyze(&after);
                &analyzed.links
            } else {
                &n.info.links
            };
            for l in links.iter().rev() {
                let Some(place) = l.heading.as_deref().filter(|h| !h.is_empty()) else { continue };
                let own = l.target.is_empty();
                let about = |p: &Path| match own {
                    true => n.path == p,
                    false => self.index.find(&l.target, &n.path).is_some_and(|x| x == p),
                };
                let (to, whole) = if own && n.path == new {
                    // It leads back to the note it was in, unless the place came along.
                    match has(&there, place) {
                        true => continue,
                        false if has(&here, place) => (path, false),
                        false => (new.as_path(), moved(place) == Some(true)),
                    }
                } else if let Some(whole) = moved(place).filter(|_| about(path)) {
                    (new.as_path(), whole)
                } else {
                    continue;
                };
                let span = redirect(self, &after[l.range.clone()], l, to, &n.path, whole);
                if n.path == path && l.range.end <= end {
                    end = end + span.len() - l.range.len();
                }
                after.replace_range(l.range.clone(), &span);
            }
            if n.path == new {
                text = after;
            } else if after != *old {
                texts.push(Text { path: n.path.clone(), before: old.clone(), after });
            }
        }
        if text != part.text {
            self.save(&new, &text)?;
        }
        let texts = self.write_texts(texts);
        self.refresh()?;
        Ok((Change::Create { path: new, text, made: Vec::new(), texts }, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;
    use std::fs;

    /// Moves what is between the `|` signs, or what is around one, and shows both notes.
    fn split(marked: &str) -> (String, String, String) {
        let at: Vec<usize> = marked.match_indices('|').map(|m| m.0).collect();
        let text = marked.replace('|', "");
        let sel = Sel::new(at[0], at.get(1).map_or(at[0], |i| i - 1));
        let part = find(&Doc::new(text.clone()), sel).expect("something to move");
        // Tests run at the same time, so each text needs a folder of its own.
        let folder = format!("extract-{}", crate::common::mix(marked));
        let (_d, mut v) = vault(&folder, &[("Old.md", &text)]);
        let name = if part.name.is_empty() { "-".into() } else { part.name.clone() };
        let part = Part { name, ..part };
        let (change, end) = v.split_off(Path::new("Old.md"), &part).unwrap();
        let read = |p: &Path| fs::read_to_string(v.abs(p)).unwrap();
        let Change::Create { path, .. } = &change else { panic!() };
        let (old, new) = (read(Path::new("Old.md")), read(path));
        assert!(old[..end].ends_with("]]"), "{old:?} {end}");
        v.undo(&change).unwrap();
        assert_eq!(fs::read_to_string(v.abs(Path::new("Old.md"))).unwrap(), text);
        assert!(!v.abs(path).exists());
        (crate::vault::slashed(path).trim_end_matches(".md").to_owned(), old, new)
    }

    fn check(marked: &str, name: &str, old: &str, new: &str) {
        assert_eq!(split(marked), (name.to_owned(), old.to_owned(), new.to_owned()), "{marked}");
    }

    #[test]
    fn sections_become_notes() {
        check(
            "# Top\n\ntext\n\n## So|il\n\nWet.\n\n### Clay\nx\n\n## Next\n",
            "Soil",
            "# Top\n\ntext\n\n[[Soil]]\n\n## Next\n",
            "Wet.\n\n## Clay\nx\n",
        );
        check("## A **bold** |one\nx", "A bold one", "[[A bold one]]", "## A **bold** one\nx\n");
        check("|# Only|\n", "Only", "[[Only]]\n", "");
    }

    #[test]
    fn items_keep_their_mark_and_their_date() {
        check(
            "- a\n  - Buy |soil\n    - ten bags\n\n      or more\n    - wet\n  - b\n",
            "Buy soil",
            "- a\n  - [[Buy soil]]\n  - b\n",
            "- ten bags\n\n  or more\n- wet\n",
        );
        check(
            "1. [ ] Call [[Ann]] now| \u{1f53c} \u{1f4c5} 2026-12-30\n   - her number\n",
            "Call Ann now",
            "1. [ ] [[Call Ann now]] \u{1f53c} \u{1f4c5} 2026-12-30\n",
            "Call [[Ann]] now\n- her number\n",
        );
        check("- one\n- |two\n- three|\n", "two", "- one\n- [[two]]\n", "- two\n- three\n");
    }

    #[test]
    fn text_becomes_a_note() {
        check("Some |words| here", "words", "Some [[words]] here", "");
        check(
            "Some | *two* words | here",
            "two words",
            "Some  [[two words]]  here",
            "*two* words\n",
        );
        let long = "A sentence that goes on and on, much longer than any name for a note, ever";
        check(
            &format!("a\n\n|{long}\nand on.\n\nb"),
            "A sentence that goes on and on, much longer than any name",
            "a\n\n[[A sentence that goes on and on, much longer than any name]]\n\nb",
            &format!("{long}\nand on.\n"),
        );
        check(
            "a\n\n```rust\nfn |main() {}\n```\nb",
            "-",
            "a\n\n[[-]]\nb",
            "```rust\nfn main() {}\n```\n",
        );
        check(
            "> [!tip] Water\n> of|ten\n\nb",
            "Water",
            "[[Water]]\n\nb",
            "> [!tip] Water\n> often\n",
        );
        assert!(find(&Doc::new("---\na: b\n---\n\ntext".into()), Sel::at(5)).is_none());
        assert!(find(&Doc::new("a\n\n\nb".into()), Sel::at(2)).is_none());
    }

    #[test]
    fn links_follow_what_has_moved() {
        let old = "[[#Soil]] [[#Top]] [w](#clay)\n# Top\n## Soil\nsee [[#Clay|c]] [[#Top]] [t](#top) [[Old#Clay]]\n### Clay\nx ^b1\n";
        let files = [
            ("d/Old.md", old),
            (
                "B.md",
                "[[Old#Soil]] ![[old#Clay|x]] [[Old#^b1]] [[Old#Top]] [[Old]] [m](d/Old.md#Clay)",
            ),
            ("T.md", "| [[Old#Soil\\|s]] | [[Old#Clay\\|c]] |"),
        ];
        let (_d, mut v) = vault("extract-links", &files);
        let part = find(&Doc::new(old.into()), Sel::at(old.find("## Soil").unwrap())).unwrap();
        let (change, end) = v.split_off(Path::new("d/Old.md"), &part).unwrap();
        let read = |p: &str| fs::read_to_string(v.abs(Path::new(p))).unwrap();
        let rest = "[[Soil]] [[#Top]] [w](Soil.md#clay)\n# Top\n[[Soil]]";
        assert_eq!(read("d/Old.md"), format!("{rest}\n"));
        assert_eq!(end, rest.len());
        assert_eq!(
            read("d/Soil.md"),
            "see [[#Clay|c]] [[Old#Top]] [t](Old.md#top) [[Soil#Clay]]\n## Clay\nx ^b1\n"
        );
        assert_eq!(
            read("B.md"),
            "[[Soil]] ![[Soil#Clay|x]] [[Soil#^b1]] [[Old#Top]] [[Old]] [m](d/Soil.md#Clay)"
        );
        assert_eq!(read("T.md"), "| [[Soil\\|s]] | [[Soil#Clay\\|c]] |");
        v.undo(&change).unwrap();
        for (path, text) in files {
            assert_eq!(fs::read_to_string(v.abs(Path::new(path))).unwrap(), text);
        }
    }
}
