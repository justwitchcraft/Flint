//! Changes to files of the vault that can be taken back.

use crate::md::Link;
use crate::names::{Names, is_relative, relative};
use crate::vault::{Vault, alone, occupied, safe, stem, write_atomic};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// A note with its text before and after a change.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Move {
        from: PathBuf,
        to: PathBuf,
        /// Notes whose links were updated, by their new paths.
        texts: Vec<Text>,
        /// Folders that were added on the way.
        made: Vec<PathBuf>,
    },
    Trash {
        path: PathBuf,
        /// Where it is now, below `.trash`.
        kept: PathBuf,
    },
    /// Texts were changed in several notes.
    Edit(Vec<Text>),
    /// A note was added with this text. Others may lead to it since then.
    Create { path: PathBuf, text: String, made: Vec<PathBuf>, texts: Vec<Text> },
}

impl Change {
    /// Notes whose text was changed.
    pub fn texts(&self) -> &[Text] {
        match self {
            Self::Move { texts, .. } | Self::Edit(texts) | Self::Create { texts, .. } => texts,
            Self::Trash { .. } => &[],
        }
    }
}

/// Where a path leads after something was moved.
pub fn follow(path: &Path, from: &Path, to: &Path) -> PathBuf {
    match path.strip_prefix(from) {
        Ok(rest) if rest.as_os_str().is_empty() => to.to_owned(),
        Ok(rest) => to.join(rest),
        Err(_) => path.to_owned(),
    }
}

fn taken() -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, "This name is already in use")
}

/// The source of a link that has to lead somewhere else. `home` is the note it is in.
pub fn retarget(span: &str, link: &Link, to: &Path, home: &Path, names: &Names) -> String {
    let near = is_relative(&link.target);
    let bare = |path: String| match path.strip_suffix(".md") {
        Some(name) if !link.target.ends_with(".md") => name.to_owned(),
        _ => path,
    };
    if span.contains("[[") {
        let name = if near {
            bare(relative(home, to))
        } else if link.target.contains('/') {
            bare(to.to_string_lossy().replace('\\', "/"))
        } else {
            names.shortest(to)
        };
        return span.replacen(&link.target, &name, 1);
    }
    // An address such as [text](address) can have no spaces or parentheses.
    let mut out = String::new();
    for c in bare(relative(home, to)).chars() {
        match c {
            ' ' | '(' | ')' | '%' | '#' | '?' | '<' | '>' => out += &format!("%{:02X}", c as u32),
            c => out.push(c),
        }
    }
    out + span.find('#').map_or("", |i| &span[i..])
}

/// Replaces the paths of files that a canvas shows.
fn canvas(text: &str, goes: impl Fn(&Path) -> PathBuf) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find("\"file\"") {
        let after = at + "\"file\"".len();
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        let value = rest.trim_start().strip_prefix(':').map(str::trim_start);
        let Some(value) = value.filter(|v| v.starts_with('"')) else { continue };
        let mut json = serde_json::Deserializer::from_str(value).into_iter::<String>();
        let Some(Ok(path)) = json.next() else { continue };
        let start = rest.len() - value.len();
        out.push_str(&rest[..start]);
        let new = goes(Path::new(&path)).to_string_lossy().replace('\\', "/");
        let old = &value[..json.byte_offset()];
        out.push_str(&if new == path {
            old.to_owned()
        } else {
            serde_json::json!(new).to_string()
        });
        rest = &value[json.byte_offset()..];
    }
    out + rest
}

/// A free place in the trash for a note, file or folder.
pub fn trash_place(root: &Path, path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().filter(|_| root.join(path).is_file());
    let ext = ext.map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    let bare = if ext.is_empty() { name.clone() } else { stem(path) };
    let names = (1..).map(|i| format!("{bare} {i}{ext}"));
    let mut free = std::iter::once(name).chain(names).map(|n| Path::new(".trash").join(n));
    free.find(|p| fs::symlink_metadata(root.join(p)).is_err()).unwrap_or_default()
}

impl Vault {
    /// Moves or renames a note, file or folder. Links that would lead somewhere else afterwards
    /// are updated, also those inside the notes that move.
    pub fn relocate(&mut self, from: &Path, to: &Path) -> io::Result<Change> {
        safe(from)?;
        safe(to)?;
        let _alone = alone();
        // Syncing may have changed a note a moment ago.
        self.refresh()?;
        let inside = to.starts_with(from) && to != from;
        if inside {
            return Err(io::Error::other("A folder cannot be moved into itself"));
        }
        if occupied(&self.abs(from), &self.abs(to)) {
            return Err(taken());
        }
        let goes = |p: &Path| follow(p, from, to);
        let all: Vec<PathBuf> = self.notes.keys().chain(&self.files).map(|p| goes(p)).collect();
        let after = Names::new(&all);
        let mut texts = Vec::new();
        for n in self.notes.values() {
            let home = goes(&n.path);
            let mut text = n.text.clone();
            for l in n.info.links.iter().rev().filter(|l| !l.target.is_empty()) {
                let Some(target) = self.index.find(&l.target, &n.path) else { continue };
                let target = goes(target);
                if after.find(&l.target, &home) != Some(&target) {
                    let new = retarget(&n.text[l.range.clone()], l, &target, &home, &after);
                    text.replace_range(l.range.clone(), &new);
                }
            }
            if text != n.text {
                texts.push(Text { path: home, before: n.text.clone(), after: text });
            }
        }
        for path in self.files.iter().filter(|p| p.extension().is_some_and(|e| e == "canvas")) {
            let Ok(before) = fs::read_to_string(self.abs(path)) else { continue };
            let after = canvas(&before, goes);
            if after != before {
                texts.push(Text { path: goes(path), before, after });
            }
        }
        let made = self.make_room(to)?;
        fs::rename(self.abs(from), self.abs(to))?;
        let texts = self.write_texts(texts);
        self.reread(&texts);
        self.refresh()?;
        Ok(Change::Move { from: from.to_owned(), to: to.to_owned(), texts, made })
    }

    /// Folders that something would be in and that do not exist yet, the innermost first.
    pub fn missing_folders(&self, path: &Path) -> Vec<PathBuf> {
        let dirs = path.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty());
        dirs.filter(|d| !self.abs(d).exists()).map(Path::to_owned).collect()
    }

    /// Adds the folders that something will be in. Returns those that were missing.
    fn make_room(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let missing = self.missing_folders(path);
        if let Some(dir) = self.abs(path).parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(missing)
    }

    /// Writes texts and returns the ones that worked, so that the others are not taken back. Notes
    /// that are different on disk by now are left alone.
    pub fn write_texts(&self, texts: Vec<Text>) -> Vec<Text> {
        let same = |t: &Text| fs::read_to_string(self.abs(&t.path)).is_ok_and(|n| n == t.before);
        let written = |t: &Text| same(t) && write_atomic(&self.abs(&t.path), &t.after).is_ok();
        texts.into_iter().filter(written).collect()
    }

    /// Makes sure that notes are read again after they were written. Two changes that follow each
    /// other quickly can have the same time, and the second one would go unnoticed.
    fn reread(&mut self, texts: &[Text]) {
        for t in texts {
            if let Some(note) = self.notes.get_mut(&t.path) {
                note.modified = None;
            }
        }
    }

    /// Changes several notes at once.
    pub fn rewrite(&mut self, texts: Vec<Text>) -> io::Result<Change> {
        let _alone = alone();
        let texts = self.write_texts(texts);
        self.reread(&texts);
        self.refresh()?;
        Ok(Change::Edit(texts))
    }

    /// Moves a note, file or folder to `.trash` inside the vault. Nothing is deleted for good.
    pub fn trash(&mut self, path: &Path) -> io::Result<Change> {
        let _alone = alone();
        self.throw(path)
    }

    fn throw(&mut self, path: &Path) -> io::Result<Change> {
        safe(path)?;
        fs::create_dir_all(self.root.join(".trash"))?;
        let kept = trash_place(&self.root, path);
        fs::rename(self.abs(path), self.abs(&kept))?;
        self.refresh()?;
        Ok(Change::Trash { path: path.to_owned(), kept })
    }

    /// Takes a change back. Texts that were changed again since then stay as they are, and the
    /// number of those is returned.
    pub fn undo(&mut self, change: &Change) -> io::Result<usize> {
        let _alone = alone();
        let texts: Vec<Text> = match change {
            Change::Move { from, to, texts, made } => {
                if occupied(&self.abs(to), &self.abs(from)) {
                    return Err(taken());
                }
                self.make_room(from)?;
                fs::rename(self.abs(to), self.abs(from))?;
                // Folders with something else in them by now cannot be removed this way.
                made.iter().for_each(|dir| _ = fs::remove_dir(self.abs(dir)));
                let back = |t: &Text| Text { path: follow(&t.path, to, from), ..t.clone() };
                texts.iter().map(back).collect()
            }
            Change::Trash { path, kept } => {
                if occupied(&self.abs(kept), &self.abs(path)) {
                    return Err(taken());
                }
                self.make_room(path)?;
                fs::rename(self.abs(kept), self.abs(path))?;
                Vec::new()
            }
            Change::Edit(texts) => texts.clone(),
            Change::Create { path, text, made, texts } => {
                // Only what nobody wrote may go without a trace.
                if fs::read_to_string(self.abs(path)).is_ok_and(|now| now == *text) {
                    fs::remove_file(self.abs(path))?;
                } else {
                    self.throw(path)?;
                }
                made.iter().for_each(|dir| _ = fs::remove_dir(self.abs(dir)));
                texts.clone()
            }
        };
        let mut left = 0;
        for t in &texts {
            let path = self.abs(&t.path);
            let same = fs::read_to_string(&path).is_ok_and(|now| now == t.after);
            left += usize::from(!same || write_atomic(&path, &t.before).is_err());
        }
        self.reread(&texts);
        self.refresh()?;
        Ok(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    /// All files with their contents.
    fn files(v: &Vault) -> Vec<(String, String)> {
        let walk = walkdir::WalkDir::new(&v.root).sort_by_file_name().into_iter();
        let all = walk.filter_map(Result::ok).map(|e| {
            let name = crate::vault::slashed(e.path().strip_prefix(&v.root).unwrap()).into_owned();
            (name, fs::read_to_string(e.path()).unwrap_or_default())
        });
        all.filter(|(name, _)| !name.starts_with(".trash")).collect()
    }

    fn text(v: &Vault, path: &str) -> String {
        fs::read_to_string(v.abs(Path::new(path))).unwrap()
    }

    #[test]
    fn changes_right_after_each_other_are_all_noticed() {
        let (_d, mut v) = vault("quick", &[("N.md", "0")]);
        let path = PathBuf::from("N.md");
        for i in 0..200 {
            let (before, after) = (i.to_string(), (i + 1).to_string());
            v.rewrite(vec![Text { path: path.clone(), before, after: after.clone() }]).unwrap();
            assert_eq!(v.notes[&path].text, after);
        }
    }

    #[test]
    fn links_follow_a_renamed_note() {
        let (_d, mut v) = vault(
            "rename",
            &[
                ("Old.md", "self [[Old#Top]]"),
                (
                    "d/L.md",
                    "---\nup: \"[[Old]]\"\n---\n[[Old|o]] ![[old]] [m](../Old.md#H) `[[Old]]`",
                ),
                ("U.md", "untouched"),
                ("c.canvas", "{\"nodes\":[{\"file\": \"Old.md\",\"file\":3},{\"file\":\"U.md\"}]}"),
            ],
        );
        let before = files(&v);
        let change = v.relocate(Path::new("Old.md"), Path::new("New (1) Name.md")).unwrap();
        assert_eq!(text(&v, "New (1) Name.md"), "self [[New (1) Name#Top]]");
        let want = "---\nup: \"[[New (1) Name]]\"\n---\n[[New (1) Name|o]] ![[New (1) Name]] [m](../New%20%281%29%20Name.md#H) `[[Old]]`";
        assert_eq!(text(&v, "d/L.md"), want);
        let want = "{\"nodes\":[{\"file\": \"New (1) Name.md\",\"file\":3},{\"file\":\"U.md\"}]}";
        assert_eq!(text(&v, "c.canvas"), want);
        // The new links work, so renaming again changes them back.
        v.relocate(Path::new("New (1) Name.md"), Path::new("Old.md")).unwrap();
        assert_eq!(
            text(&v, "d/L.md"),
            before.iter().find(|f| f.0 == "d/L.md").unwrap().1.replace("old", "Old")
        );
        v.relocate(Path::new("Old.md"), Path::new("x/y/New.md")).unwrap();
        assert!(v.undo(&change).is_err(), "it is no longer where it was moved to");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn names_with_other_capital_letters_belong_to_other_notes() {
        let (_d, mut v) = vault("capitals", &[("note.md", "a"), ("Note.md", "b")]);
        let [low, high, top] = ["note.md", "Note.md", "NOTE.md"].map(Path::new);
        assert!(v.relocate(low, high).is_err());
        assert_eq!((text(&v, "note.md"), text(&v, "Note.md")), ("a".into(), "b".into()));
        // This one is free, but its old name is not for long.
        let change = v.relocate(low, top).unwrap();
        fs::write(v.abs(low), "c").unwrap();
        assert!(v.undo(&change).is_err());
        assert_eq!((text(&v, "note.md"), text(&v, "NOTE.md")), ("c".into(), "a".into()));
        fs::remove_file(v.abs(low)).unwrap();
        v.undo(&change).unwrap();
        assert_eq!((text(&v, "note.md"), v.abs(top).exists()), ("a".into(), false));
    }

    #[test]
    fn everything_in_a_moved_folder_keeps_its_links() {
        let (_d, mut v) = vault(
            "folder",
            &[
                ("a/b/N.md", "[up](../../Top.md) [side](M.md) ![](p.png) [[Top]] [[a/b/M|m]]"),
                ("a/b/M.md", ""),
                ("a/b/p.png", "png"),
                ("Top.md", "[[a/b/N]] [n](a/b/N.md) ![[p.png]] ![x](a/b/p.png \"title\") [[N]]"),
                ("a/Other.md", "[n](b/N.md)"),
            ],
        );
        let before = files(&v);
        let change = v.relocate(Path::new("a/b"), Path::new("new/c d")).unwrap();
        assert_eq!(
            text(&v, "new/c d/N.md"),
            "[up](../../Top.md) [side](M.md) ![](p.png) [[Top]] [[new/c d/M|m]]"
        );
        assert_eq!(
            text(&v, "Top.md"),
            "[[new/c d/N]] [n](new/c%20d/N.md) ![[p.png]] ![x](new/c%20d/p.png \"title\") [[N]]"
        );
        assert_eq!(text(&v, "a/Other.md"), "[n](../new/c%20d/N.md)");
        assert!(v.folders.contains(&"new/c d".into()));
        assert_eq!(v.undo(&change).unwrap(), 0);
        assert_eq!(files(&v), before, "everything is as it was, without new folders");
        assert!(v.relocate(Path::new("a"), Path::new("a/b/a")).is_err());
        assert!(v.relocate(Path::new("a/b/M.md"), Path::new("Top.md")).is_err());
        assert!(v.relocate(Path::new("Top.md"), Path::new("../Top.md")).is_err());
        assert_eq!(files(&v), before);
    }

    #[test]
    fn moving_keeps_links_apart_that_have_the_same_name() {
        let (_d, mut v) = vault(
            "apart",
            &[("x/A.md", "x"), ("y/A.md", "y"), ("x/L.md", "[[A]]"), ("y/L2.md", "[[A]]")],
        );
        // From its new place, the same name would lead to the other note.
        v.relocate(Path::new("x/L.md"), Path::new("y/L.md")).unwrap();
        assert_eq!(text(&v, "y/L.md"), "[[x/A]]");
        assert_eq!(text(&v, "y/L2.md"), "[[A]]");
        v.relocate(Path::new("y/A.md"), Path::new("y/B.md")).unwrap();
        assert_eq!((text(&v, "y/L2.md"), text(&v, "y/L.md")), ("[[B]]".into(), "[[x/A]]".into()));
    }

    #[test]
    fn undo_leaves_newer_changes_alone() {
        let (_d, mut v) = vault("undo", &[("A.md", "a"), ("B.md", "[[A]]"), ("C.md", "[[A]]")]);
        let change = v.relocate(Path::new("A.md"), Path::new("Z.md")).unwrap();
        v.save(Path::new("C.md"), "[[Z]] and more").unwrap();
        assert_eq!(v.undo(&change).unwrap(), 1);
        assert_eq!((text(&v, "B.md"), text(&v, "C.md")), ("[[A]]".into(), "[[Z]] and more".into()));
        let edit = |path: &str, before: &str, after: &str| Text {
            path: path.into(),
            before: before.into(),
            after: after.into(),
        };
        let change = v.rewrite(vec![edit("A.md", "a", "b"), edit("B.md", "old", "new")]).unwrap();
        assert_eq!(change, Change::Edit(vec![edit("A.md", "a", "b")]));
        assert_eq!((text(&v, "A.md"), text(&v, "B.md")), ("b".into(), "[[A]]".into()));
        assert_eq!(v.undo(&change).unwrap(), 0);
        assert_eq!(text(&v, "A.md"), "a");
    }

    #[test]
    fn trash_takes_anything_and_gives_it_back() {
        let (_d, mut v) =
            vault("trash", &[("d/N.md", "keep"), ("d/v1.2/M.md", "m"), ("N.md", "2")]);
        let before = files(&v);
        let first = v.trash(Path::new("d/N.md")).unwrap();
        let second = v.trash(Path::new("N.md")).unwrap();
        let folder = v.trash(Path::new("d/v1.2")).unwrap();
        assert!(v.notes.is_empty());
        let Change::Trash { kept, .. } = &second else { unreachable!() };
        assert_eq!(kept, Path::new(".trash/N 1.md"));
        assert_eq!(text(&v, ".trash/v1.2/M.md"), "m");
        for change in [folder, second, first] {
            v.undo(&change).unwrap();
        }
        assert_eq!(files(&v), before);
        assert!(v.trash(Path::new(".obsidian")).is_err());
    }
}
