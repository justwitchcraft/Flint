//! A vault is a plain folder. This module indexes it and performs all file operations.

use crate::md::{self, Analysis, Dest, Link};
use crate::names::{Names, key};
use crate::start::straight;
use crate::system;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;
use std::{fs, io};

pub struct Note {
    /// Path relative to the vault root.
    pub path: PathBuf,
    pub text: String,
    pub info: Analysis,
    pub modified: Option<SystemTime>,
}

impl Note {
    pub fn name(&self) -> String {
        stem(&self.path)
    }
}

#[derive(Default)]
pub struct Vault {
    pub root: PathBuf,
    pub notes: BTreeMap<PathBuf, Note>,
    pub folders: Vec<PathBuf>,
    /// Files that are not notes, such as images.
    pub files: Vec<PathBuf>,
    /// Hash of the names of all notes, files and folders, to notice when any of them changes.
    pub names: u64,
    /// Finds notes and files by their names.
    pub index: Names,
    /// The folder is only open because of one note. It can be any folder, with anything in it, so
    /// what is in folders below it is only read when a link leads there.
    pub alone: bool,
    /// Notes in such folders that were read.
    near: BTreeSet<PathBuf>,
}

pub fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// The name of a file or folder.
pub fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn is_note(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// Accepts only relative paths that stay inside the vault.
pub fn safe(rel: &Path) -> io::Result<()> {
    let ok = !rel.as_os_str().is_empty()
        && rel.components().all(|c| matches!(c, Component::Normal(n) if !hidden(n)));
    ok.then_some(()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid name"))
}

/// Files that syncing gave another name, by their old and new paths, and that Flint does not know
/// about yet.
pub type Renamed = Vec<(PathBuf, PathBuf)>;

/// Has to be held while a file is compared with what it should be and then changed, so that
/// syncing cannot change it in between.
pub fn alone() -> MutexGuard<'static, Renamed> {
    static WRITING: Mutex<Renamed> = Mutex::new(Vec::new());
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A path in the vault as people read and search it, which is the same on every system.
pub fn slashed(path: &Path) -> Cow<'_, str> {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/").into() } else { text }
}

/// Whether a file cannot get another name because something has it already. Some systems do not
/// tell capital letters apart, and there it must not be in its own way.
pub fn occupied(from: &Path, to: &Path) -> bool {
    let Ok(there) = fs::symlink_metadata(to) else { return false };
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let itself = |own: fs::Metadata| same_file(&own, &there);
    lower(from) != lower(to) || !fs::symlink_metadata(from).is_ok_and(itself)
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// Other systems do not tell, but capital letters make no difference there.
#[cfg(not(unix))]
fn same_file(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    true
}

/// Writes through a temporary file so a crash cannot leave a half-written note.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    // Follow symlinks so that saving updates the target instead of replacing the link.
    let path = system::real(path).unwrap_or_else(|_| path.to_owned());
    // A long name would be too long for the system with something added to it.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name: String = name.chars().take(60).collect();
    let tmp = path.with_file_name(format!(".{name}.flint-tmp"));
    fs::write(&tmp, text)?;
    if let Ok(meta) = fs::metadata(&path) {
        fs::set_permissions(&tmp, meta.permissions())?;
    }
    fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

impl Vault {
    pub fn open(root: &Path) -> io::Result<Self> {
        let mut v = Self { root: system::real(root)?, ..Default::default() };
        v.refresh()?;
        Ok(v)
    }

    /// Opens a folder because of one note in it.
    pub fn open_alone(root: &Path) -> io::Result<Self> {
        let mut v = Self { root: system::real(root)?, alone: true, ..Default::default() };
        v.refresh()?;
        Ok(v)
    }

    /// Reads a note that is in a folder below one that was opened alone.
    pub fn bring(&mut self, rel: &Path) -> io::Result<()> {
        safe(rel)?;
        self.near.insert(rel.to_owned());
        self.refresh().map(drop)
    }

    /// A file that a link leads to and that is not listed, because the folder was opened alone.
    fn nearby(&self, target: &str, from: &Path) -> Option<PathBuf> {
        if !self.alone || target.is_empty() {
            return None;
        }
        let path = straight(&from.with_file_name("").join(target));
        let named = PathBuf::from(format!("{}.md", path.display()));
        [path, named].into_iter().find(|p| self.abs(p).is_file())
    }

    pub fn abs(&self, rel: &Path) -> PathBuf {
        self.root.join(rel)
    }

    /// Rescans the folder, rereading only files whose modification time changed.
    /// Returns the notes whose text changed on disk.
    pub fn refresh(&mut self) -> io::Result<Vec<PathBuf>> {
        fs::read_dir(&self.root)?;
        let (mut notes, mut changed) = (BTreeMap::new(), Vec::new());
        self.folders.clear();
        self.files.clear();
        let walk = walkdir::WalkDir::new(&self.root)
            .min_depth(1)
            .max_depth(if self.alone { 1 } else { usize::MAX })
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !hidden(e.file_name()));
        let near: Vec<PathBuf> = self.near.iter().map(|p| self.abs(p)).collect();
        let near = near.into_iter().filter(|p| p.is_file());
        for path in walk.filter_map(Result::ok).map(|e| e.into_path()).chain(near) {
            let Ok(rel) = path.strip_prefix(&self.root).map(Path::to_owned) else {
                continue;
            };
            if path.is_dir() {
                if !self.alone {
                    self.folders.push(rel);
                }
                continue;
            }
            if !is_note(&rel) {
                self.files.push(rel);
                continue;
            }
            let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
            let old = self.notes.remove(&rel);
            let old = match old {
                Some(n) if modified.is_some() && n.modified == modified => {
                    notes.insert(rel, n);
                    continue;
                }
                other => other,
            };
            // Notes that are not valid UTF-8 are listed as files so they are never rewritten.
            let Ok(text) = fs::read_to_string(&path) else {
                self.files.push(rel);
                continue;
            };
            if old.is_none_or(|o| o.text != text) {
                changed.push(rel.clone());
            }
            let info = md::analyze(&text);
            notes.insert(rel.clone(), Note { path: rel, text, info, modified });
        }
        self.notes = notes;
        self.reindex();
        Ok(changed)
    }

    /// Looks at files that seem to have changed, and at the whole folder only if some of them
    /// are new or gone. Returns whether anything is different now.
    pub fn update(&mut self, paths: &[PathBuf]) -> io::Result<bool> {
        let mut different = false;
        for path in paths {
            if path.components().any(|c| hidden(c.as_os_str())) {
                continue;
            }
            let meta = fs::metadata(self.abs(path)).ok();
            let file = meta.as_ref().is_some_and(fs::Metadata::is_file);
            let known = self.notes.contains_key(path)
                || self.files.contains(path)
                || self.folders.contains(path);
            let Some(note) = self.notes.get_mut(path).filter(|_| file) else {
                // Nothing to do for files that came and went, and for others that only changed.
                if known == meta.is_some() && (file || !known) {
                    continue;
                }
                let before = self.names;
                return Ok(!self.refresh()?.is_empty() || different || before != self.names);
            };
            let modified = meta.and_then(|m| m.modified().ok());
            // Flint itself has written the others.
            if modified.is_some() && note.modified == modified {
                continue;
            }
            let Ok(text) = fs::read_to_string(self.root.join(path)) else {
                let before = self.names;
                return Ok(!self.refresh()?.is_empty() || different || before != self.names);
            };
            note.modified = modified;
            if note.text != text {
                (note.info, note.text) = (md::analyze(&text), text);
                different = true;
            }
        }
        Ok(different)
    }

    fn reindex(&mut self) {
        self.index = Names::new(self.notes.keys().chain(&self.files));
        let paths: Vec<_> = self.notes.keys().chain(&self.files).chain(&self.folders).collect();
        self.names = crate::common::mix((paths, self.notes.len(), self.files.len()));
    }

    /// The note that a link in the note `from` leads to.
    pub fn resolve(&self, target: &str, from: &Path) -> Option<PathBuf> {
        if target.is_empty() {
            return Some(from.to_owned());
        }
        self.index.find(target, from).filter(|p| self.notes.contains_key(*p)).cloned()
    }

    /// The file that a link leads to, such as a picture.
    pub fn resolve_file(&self, target: &str, from: &Path) -> Option<PathBuf> {
        let listed = self.index.find(target, from).filter(|p| !self.notes.contains_key(*p));
        listed.cloned().or_else(|| self.nearby(target, from))
    }

    /// Whether a link in a note leads to a file that is not a note.
    pub fn leads_to(&self, link: &Link, from: &Path, file: &Path) -> bool {
        // Most links have another name, which is faster to see than where they lead.
        let name = |p: &str| key(p.rsplit('/').next().unwrap_or(p));
        name(&link.target) == name(&file.to_string_lossy())
            && self.resolve_file(&link.target, from).as_deref() == Some(file)
    }

    /// The same destination, written so that it does not matter which note the link is in.
    pub fn rooted(&self, dest: Dest, from: &Path) -> Dest {
        let Dest::Note { target, heading } = dest else { return dest };
        let found = self.resolve(&target, from).or_else(|| self.resolve_file(&target, from));
        let target = match found {
            Some(path) => format!("/{}", path.to_string_lossy()),
            None if target.contains('/') => target,
            // This is where a new note would go.
            None => format!("/{}", from.with_file_name(target).to_string_lossy()),
        };
        Dest::Note { target, heading }
    }

    /// The shortest link that leads to a note from anywhere.
    pub fn link_to(&self, path: &Path) -> String {
        self.index.shortest(path)
    }

    pub fn tags(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for t in self.notes.values().flat_map(|n| &n.info.tags) {
            *out.entry(t.to_lowercase()).or_insert(0) += 1;
        }
        out
    }

    pub fn save(&mut self, rel: &Path, text: &str) -> io::Result<()> {
        safe(rel)?;
        let abs = self.abs(rel);
        write_atomic(&abs, text)?;
        let modified = fs::metadata(&abs).and_then(|m| m.modified()).ok();
        let note = Note { path: rel.into(), text: text.into(), info: md::analyze(text), modified };
        if self.notes.insert(rel.into(), note).is_none() {
            self.reindex();
        }
        Ok(())
    }

    /// Creates a note, adding a number when the name is taken. Returns its path.
    pub fn create(&mut self, dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
        let name = name.trim().trim_end_matches(".md");
        for i in 0..1000 {
            let file = if i == 0 { format!("{name}.md") } else { format!("{name} {i}.md") };
            let rel = dir.join(file);
            safe(&rel)?;
            let abs = self.abs(&rel);
            fs::create_dir_all(abs.parent().unwrap_or(&self.root))?;
            match fs::OpenOptions::new().write(true).create_new(true).open(&abs) {
                Ok(_) => {
                    self.save(&rel, text)?;
                    self.refresh()?;
                    return Ok(rel);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("Too many notes with this name"))
    }

    /// Adds a file that is not a note, with a number when the name is taken. Returns its path.
    pub fn attach(&mut self, dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        // Some characters have a meaning in links, others are not allowed in file names.
        let clean = |s: &str| s.replace(|c| "[]#^|\\/:*?\"<>".contains(c), " ");
        let name = PathBuf::from(clean(name).split_whitespace().collect::<Vec<_>>().join(" "));
        let ext = name.extension().map(|e| format!(".{}", e.to_string_lossy()));
        let (stem, ext) = (stem(&name), ext.unwrap_or_default());
        for i in 0..10_000 {
            let file = if i == 0 { format!("{stem}{ext}") } else { format!("{stem} {i}{ext}") };
            let rel = dir.join(file);
            safe(&rel)?;
            let abs = self.abs(&rel);
            fs::create_dir_all(abs.parent().unwrap_or(&self.root))?;
            match fs::OpenOptions::new().write(true).create_new(true).open(&abs) {
                Ok(mut f) => {
                    io::Write::write_all(&mut f, bytes).inspect_err(|_| {
                        let _ = fs::remove_file(&abs);
                    })?;
                    self.refresh()?;
                    return Ok(rel);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("Too many files with this name"))
    }

    /// The link that shows a file or note at the place where it is written.
    pub fn mention(&self, path: &Path) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match name {
            _ if is_note(path) => format!("[[{}]]", self.link_to(path)),
            n if crate::render::is_image(&n) => format!("![[{n}]]"),
            n => format!("[[{n}]]"),
        }
    }

    pub fn create_folder(&mut self, rel: &Path) -> io::Result<()> {
        safe(rel)?;
        fs::create_dir_all(self.abs(rel))?;
        self.refresh().map(drop)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Dir(pub PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A vault with these files, which are removed with the first value.
    pub fn vault(name: &str, files: &[(&str, &str)]) -> (Dir, Vault) {
        let root = std::env::temp_dir().join(format!("flint-{}-vault-{name}", std::process::id()));
        for (p, t) in files {
            let p = root.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, t).unwrap();
        }
        let v = Vault::open(&root).unwrap();
        (Dir(root), v)
    }

    #[test]
    fn create_never_overwrites() {
        let (d, mut v) = vault("create", &[("N.md", "keep")]);
        assert_eq!(v.create(Path::new(""), "N", "").unwrap(), Path::new("N 1.md"));
        assert!(v.create(Path::new(""), "../evil", "").is_err());
        assert_eq!(fs::read_to_string(d.0.join("N.md")).unwrap(), "keep");
    }

    #[test]
    fn notes_with_the_longest_names_can_be_saved() {
        let name = "\u{17c}".repeat(126) + ".md";
        let (d, mut v) = vault("long", &[(&name, "a")]);
        v.save(Path::new(&name), "b").unwrap();
        assert_eq!(fs::read_to_string(d.0.join(&name)).unwrap(), "b");
    }

    #[test]
    fn attachments_get_a_free_and_clean_name() {
        let (d, mut v) = vault("attach", &[("N.md", "")]);
        let dir = Path::new("Files");
        assert_eq!(v.attach(dir, "a [b]/c.png", b"1").unwrap(), Path::new("Files/a b c.png"));
        assert_eq!(v.attach(dir, "a b c.png", b"2").unwrap(), Path::new("Files/a b c 1.png"));
        assert_eq!(fs::read(d.0.join("Files/a b c.png")).unwrap(), b"1");
        assert_eq!(v.mention(Path::new("Files/a b c.png")), "![[a b c.png]]");
        assert_eq!(v.mention(Path::new("x/r.pdf")), "[[r.pdf]]");
        assert!(v.attach(Path::new("../out"), "x.png", b"").is_err());
        assert_eq!(v.files.len(), 2);
    }
}
