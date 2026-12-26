//! Names of notes that stand in other notes without being links.

use crate::edit::Doc;
use crate::edit::blocks::{Line, Role};
use crate::edit::inline::{self, Elem, Kind};
use crate::find::{Options, Pattern};
use crate::graph::Web;
use crate::md;
use crate::search::{Found, everywhere};
use crate::vault::{Note, Vault, is_note};
use std::ops::Range;
use std::path::Path;

/// Finds what a note is called: its name and its other names. Single letters are left out.
fn patterns(vault: &Vault, path: &Path) -> Vec<Pattern> {
    let Some(note) = vault.notes.get(path) else { return Vec::new() };
    let names = std::iter::once(note.name()).chain(note.info.aliases.iter().cloned());
    let names = names.filter(|n| n.trim().chars().count() > 1);
    let whole = Options { word: true, ..Default::default() };
    names.filter_map(|n| Pattern::new(n.trim(), whole).ok().flatten()).collect()
}

/// Whether text on a line can be made a link.
fn takes_links(line: &Line) -> bool {
    line.inline() || matches!(line.role, Role::TableHead | Role::TableRow)
}

/// Whether a link inside of this would not work, or be a link in another link.
fn closed(elem: &Elem) -> bool {
    use Kind::*;
    match elem.kind {
        Kind::Day { .. } | Kind::Rule { .. } | Kind::Sign(_) => true,
        Strong | Emph | Strike | Mark | Underline | Sub | Sup | Break | Entity | Escape => false,
        Key
        | Code
        | Math
        | Comment
        | Link(_)
        | Image { .. }
        | Tag(_)
        | Url(_)
        | Footnote(_)
        | BlockId
        | Html => true,
    }
}

/// Where a text has one of the names and could have a link.
fn places(text: &str, names: &[Pattern]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = names.iter().flat_map(|p| p.all(text)).collect();
    if found.is_empty() {
        return found;
    }
    // Of names that overlap, the first and longest one counts.
    found.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    found.dedup_by(|next, last| next.start < last.end);
    let doc = Doc::new(text.to_owned());
    let model = doc.model();
    let mut parsed: (usize, Vec<Elem>) = (usize::MAX, Vec::new());
    found.retain(|r| {
        let i = model.line_of(r.start);
        let line = &model.lines[i];
        if !takes_links(line) || r.start < line.content || r.end > line.end {
            return false;
        }
        if parsed.0 != i {
            parsed = (i, inline::parse(&text[line.content..line.end], &model.refs));
        }
        let (start, end) = (r.start - line.content, r.end - line.content);
        !parsed.1.iter().any(|e| closed(e) && e.range.start < end && start < e.range.end)
    });
    found
}

/// Notes that have the name of `path` in their text without linking to it there.
pub fn mentions(vault: &Vault, path: &Path) -> Vec<Found> {
    let names = patterns(vault, path);
    if names.is_empty() {
        return Vec::new();
    }
    everywhere(vault, |n| {
        let marks = if n.path == path { Vec::new() } else { places(&n.text, &names) };
        (!marks.is_empty()).then(|| Found::new(n, marks))
    })
}

/// The text of a note with the names of `path` turned into links where `only` allows it, and how
/// many there were.
pub fn link(
    vault: &Vault,
    path: &Path,
    note: &Note,
    only: impl Fn(&Range<usize>) -> bool,
) -> Option<(String, usize)> {
    let mut places = places(&note.text, &patterns(vault, path));
    places.retain(only);
    let target = vault.link_to(path);
    let doc = Doc::new(note.text.clone());
    let mut text = note.text.clone();
    for r in places.iter().rev() {
        let written = &note.text[r.clone()];
        let line = &doc.model().lines[doc.model().line_of(r.start)];
        // The text stays as it reads. In a table, a bar would start another cell.
        let bar = if line.table() { "\\|" } else { "|" };
        let link = match written.to_lowercase() == target.to_lowercase() {
            true => format!("[[{written}]]"),
            false => format!("[[{target}{bar}{written}]]"),
        };
        text.replace_range(r.clone(), &link);
    }
    (!places.is_empty()).then_some((text, places.len()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    #[test]
    fn names_become_links_only_where_links_work() {
        let text = "Garden plan and garden plan.\n\n\
                    [[Garden plan]] `Garden plan` #garden_plan [x](Garden%20plan.md) %%Garden plan%%\n\
                    > **Garden plan** in the allotment, not in allotments\n\n\
                    | Garden plan | x |\n|---|---|\n| the Allotment | y |\n\n\
                    ```\nGarden plan\n```\n\n## Garden plan\n$Garden plan$ <b>Garden plan</b>";
        let files = [
            ("Garden plan.md", "---\naliases: [Allotment, x]\n---\nGarden plan"),
            ("a/Notes.md", text),
            ("Other.md", "Gardenplan, Garden planning"),
        ];
        let (_d, v) = vault("mentions", &files);
        let path = Path::new("Garden plan.md");
        let found = mentions(&v, path);
        assert_eq!(found.len(), 1);
        assert_eq!((&*found[0].path, found[0].count), (Path::new("a/Notes.md"), 8));
        let note = &v.notes[Path::new("a/Notes.md")];
        let (linked, n) = link(&v, path, note, |_| true).unwrap();
        assert_eq!(n, 8);
        let want = "[[Garden plan]] and [[garden plan]].\n\n\
                    [[Garden plan]] `Garden plan` #garden_plan [x](Garden%20plan.md) %%Garden plan%%\n\
                    > **[[Garden plan]]** in the [[Garden plan|allotment]], not in allotments\n\n\
                    | [[Garden plan]] | x |\n|---|---|\n| the [[Garden plan\\|Allotment]] | y |\n\n\
                    ```\nGarden plan\n```\n\n## [[Garden plan]]\n$Garden plan$ <b>[[Garden plan]]</b>";
        assert_eq!(linked, want);
        // One line only, and nothing is left to do after that.
        let first = |r: &Range<usize>| r.end < text.find('\n').unwrap();
        assert_eq!(link(&v, path, note, first).unwrap().1, 2);
        let info = crate::md::analyze(&linked);
        let done = Note { path: note.path.clone(), text: linked, info, modified: None };
        assert_eq!(link(&v, path, &done, |_| true), None);
    }

    #[test]
    fn accents_and_folders_are_kept_in_mind() {
        let files = [
            ("a/\u{17b}\u{f3}\u{142}w.md", ""),
            ("b/\u{17b}\u{f3}\u{142}w.md", ""),
            ("N.md", "zolw i \u{17b}\u{d3}\u{141}W"),
        ];
        let (_d, v) = vault("mentions2", &files);
        let path = Path::new("a/\u{17b}\u{f3}\u{142}w.md");
        let (text, n) = link(&v, path, &v.notes[Path::new("N.md")], |_| true).unwrap();
        // A name with accents does not stand for a word without them.
        assert_eq!(n, 1);
        assert_eq!(text, "zolw i [[a/\u{17b}\u{f3}\u{142}w|\u{17b}\u{d3}\u{141}W]]");
    }
}
