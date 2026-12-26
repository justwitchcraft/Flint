//! A vault is a plain folder. This module indexes it and performs all file operations.

use crate::md::{self, Analysis};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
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
    /// Lowercase note name to the paths carrying it.
    by_name: HashMap<String, Vec<PathBuf>>,
}

pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub offset: usize,
    pub text: String,
}

pub fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn is_note(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

fn key(s: &str) -> String {
    let s = s.replace('\\', "/").to_lowercase();
    s.strip_suffix(".md").map(str::to_owned).unwrap_or(s)
}

/// Accepts only relative paths that stay inside the vault.
fn safe(rel: &Path) -> io::Result<()> {
    let ok = !rel.as_os_str().is_empty()
        && rel.components().all(|c| matches!(c, Component::Normal(n) if !hidden(n)));
    ok.then_some(()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid name"))
}

/// Writes through a temporary file so a crash cannot leave a half-written note.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    // Follow symlinks so that saving updates the target instead of replacing the link.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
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
        let mut v = Self { root: fs::canonicalize(root)?, ..Default::default() };
        v.refresh()?;
        Ok(v)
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
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !hidden(e.file_name()));
        for entry in walk.filter_map(Result::ok) {
            let Ok(rel) = entry.path().strip_prefix(&self.root).map(Path::to_owned) else {
                continue;
            };
            if entry.path().is_dir() {
                self.folders.push(rel);
                continue;
            }
            if !is_note(&rel) {
                self.files.push(rel);
                continue;
            }
            let modified = fs::metadata(entry.path()).and_then(|m| m.modified()).ok();
            let old = self.notes.remove(&rel);
            let old = match old {
                Some(n) if modified.is_some() && n.modified == modified => {
                    notes.insert(rel, n);
                    continue;
                }
                other => other,
            };
            // Notes that are not valid UTF-8 are listed as files so they are never rewritten.
            let Ok(text) = fs::read_to_string(entry.path()) else {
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

    fn reindex(&mut self) {
        self.by_name.clear();
        for p in self.notes.keys() {
            self.by_name.entry(stem(p).to_lowercase()).or_default().push(p.clone());
        }
        let paths: Vec<_> = self.notes.keys().chain(&self.files).chain(&self.folders).collect();
        self.names = crate::edit::mix((paths, self.notes.len(), self.files.len()));
    }

    /// Resolves a link target the way vault apps do: exact path first, then the closest name match.
    pub fn resolve(&self, target: &str, from: &Path) -> Option<PathBuf> {
        if target.is_empty() {
            return Some(from.to_owned());
        }
        let want = key(target.trim_start_matches("./").trim_start_matches('/'));
        let name = want.rsplit('/').next()?;
        let here = from.parent().unwrap_or(Path::new(""));
        let candidates = self.by_name.get(name)?;
        let matches = |p: &&PathBuf| {
            let k = key(&p.to_string_lossy());
            k == want || k.ends_with(&format!("/{want}"))
        };
        candidates
            .iter()
            .filter(matches)
            .min_by_key(|p| {
                let exact = key(&p.to_string_lossy()) == want && want.contains('/');
                (!exact, p.parent() != Some(here), p.components().count(), (*p).clone())
            })
            .cloned()
    }

    /// The shortest link that leads to a note from anywhere.
    pub fn link_to(&self, path: &Path) -> String {
        let name = stem(path);
        match self.by_name.get(&name.to_lowercase()) {
            Some(all) if all.len() > 1 => path.with_extension("").to_string_lossy().into_owned(),
            _ => name,
        }
    }

    /// Resolves an attachment such as an image by relative path or by file name.
    pub fn resolve_file(&self, target: &str, from: &Path) -> Option<PathBuf> {
        let want = target.trim_start_matches("./").to_lowercase();
        let near = from.parent().map(|d| d.join(&want).to_string_lossy().to_lowercase());
        let lower = |p: &PathBuf| p.to_string_lossy().to_lowercase();
        self.files
            .iter()
            .find(|p| Some(lower(p)) == near)
            .or_else(|| self.files.iter().find(|p| lower(p) == want))
            .or_else(|| self.files.iter().find(|p| lower(p).ends_with(&format!("/{want}"))))
            .cloned()
    }

    /// Notes linking to `path`, with the line each link appears on.
    pub fn backlinks(&self, path: &Path) -> Vec<Hit> {
        let mut out = Vec::new();
        for n in self.notes.values().filter(|n| n.path != path) {
            for l in &n.info.links {
                if self.resolve(&l.target, &n.path).as_deref() == Some(path) {
                    out.push(hit(n, l.range.start));
                }
            }
        }
        out.dedup_by(|a, b| a.path == b.path && a.line == b.line);
        out
    }

    pub fn tags(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for t in self.notes.values().flat_map(|n| &n.info.tags) {
            *out.entry(t.to_lowercase()).or_insert(0) += 1;
        }
        out
    }

    /// Case-insensitive search. Every word must appear in the note; `#tag` matches tags.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut out = Vec::new();
        if words.is_empty() {
            return out;
        }
        for n in self.notes.values() {
            let name = n.name().to_lowercase();
            let all = words.iter().all(|w| match w.strip_prefix('#') {
                Some(t) if !t.is_empty() => n.info.tags.iter().any(|x| {
                    let x = x.to_lowercase();
                    x == t || x.starts_with(&format!("{t}/"))
                }),
                _ => name.contains(w.as_str()) || contains_ci(&n.text, w),
            });
            if !all {
                continue;
            }
            let (mut pos, mut found) = (0, 0);
            for line in n.text.split_inclusive('\n') {
                if found < 5 && words.iter().any(|w| contains_ci(line, w)) {
                    out.push(hit(n, pos));
                    found += 1;
                }
                pos += line.len();
            }
            if found == 0 {
                out.push(hit(n, 0));
            }
            if out.len() >= limit {
                break;
            }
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

    /// Renames or moves a note and updates links pointing to it. Returns how many notes were edited.
    pub fn rename(&mut self, from: &Path, to: &Path) -> io::Result<usize> {
        safe(from)?;
        safe(to)?;
        let case_only = key(&from.to_string_lossy()) == key(&to.to_string_lossy());
        if self.abs(to).exists() && !case_only {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A note with this name exists",
            ));
        }
        // Collect the edits before moving, while the old name still resolves.
        let mut edits: Vec<(PathBuf, String)> = Vec::new();
        for n in self.notes.values() {
            let mut text = n.text.clone();
            for l in n.info.links.iter().rev() {
                if l.target.is_empty() || self.resolve(&l.target, &n.path).as_deref() != Some(from)
                {
                    continue;
                }
                let span = &n.text[l.range.clone()];
                let new = if span.contains("[[") {
                    let full = to.with_extension("").to_string_lossy().into_owned();
                    let name = if l.target.contains('/') { full } else { stem(to) };
                    span.replacen(&l.target, &name, 1)
                } else {
                    let up = "../".repeat(n.path.components().count() - 1);
                    let path = format!("{up}{}", to.to_string_lossy()).replace(' ', "%20");
                    let tail = span.find('#').map_or("", |i| &span[i..]);
                    format!("{path}{tail}")
                };
                text.replace_range(l.range.clone(), &new);
            }
            if text != n.text {
                edits.push((n.path.clone(), text));
            }
        }
        if let Some(dir) = self.abs(to).parent() {
            fs::create_dir_all(dir)?;
        }
        fs::rename(self.abs(from), self.abs(to))?;
        let count = edits.len();
        for (path, text) in edits {
            let path = if path == from { to.to_owned() } else { path };
            write_atomic(&self.abs(&path), &text)?;
        }
        self.refresh()?;
        Ok(count)
    }

    /// Moves a note to `.trash` inside the vault. Nothing is deleted permanently.
    pub fn trash(&mut self, rel: &Path) -> io::Result<()> {
        safe(rel)?;
        let dir = self.root.join(".trash");
        fs::create_dir_all(&dir)?;
        let ext = rel.extension().unwrap_or_default().to_string_lossy().into_owned();
        let mut dest = dir.join(rel.file_name().unwrap_or_default());
        let mut i = 1;
        while dest.exists() {
            dest = dir.join(format!("{} {i}.{ext}", stem(rel)));
            i += 1;
        }
        fs::rename(self.abs(rel), dest)?;
        self.refresh().map(drop)
    }
}

fn contains_ci(hay: &str, lower: &str) -> bool {
    hay.to_lowercase().contains(lower)
}

fn hit(n: &Note, offset: usize) -> Hit {
    let start = n.text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let end = n.text[offset..].find('\n').map_or(n.text.len(), |i| offset + i);
    Hit {
        path: n.path.clone(),
        line: n.text[..start].matches('\n').count(),
        offset: start,
        text: n.text[start..end].trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn vault(name: &str, files: &[(&str, &str)]) -> (Dir, Vault) {
        let root = std::env::temp_dir().join(format!("flint-{}-{name}", std::process::id()));
        for (p, t) in files {
            let p = root.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, t).unwrap();
        }
        let v = Vault::open(&root).unwrap();
        (Dir(root), v)
    }

    #[test]
    fn resolves_by_name_path_and_proximity() {
        let (_d, v) =
            vault("resolve", &[("A.md", ""), ("x/B.md", ""), ("y/B.md", ""), ("y/C.md", "")]);
        let r =
            |t: &str, f: &str| v.resolve(t, Path::new(f)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(r("a", "y/C.md").as_deref(), Some("A.md"));
        assert_eq!(r("B", "y/C.md").as_deref(), Some("y/B.md"));
        assert_eq!(r("x/B", "y/C.md").as_deref(), Some("x/B.md"));
        assert_eq!(r("nope", "A.md"), None);
    }

    #[test]
    fn rename_updates_links_only_where_needed() {
        let (_d, mut v) = vault(
            "rename",
            &[
                ("Old.md", "self [[Old#Top]]"),
                ("d/L.md", "[[Old|o]] ![[old]] [m](../Old.md#H) `[[Old]]`"),
                ("U.md", "untouched"),
            ],
        );
        assert_eq!(v.rename(Path::new("Old.md"), Path::new("New Name.md")).unwrap(), 2);
        let text = |p: &str| v.notes[Path::new(p)].text.clone();
        assert_eq!(text("New Name.md"), "self [[New Name#Top]]");
        assert!(text("d/L.md").starts_with("[[New Name|o]] ![[New Name]]"));
        assert!(text("d/L.md").ends_with("`[[Old]]`"));
        assert_eq!(v.backlinks(Path::new("New Name.md")).len(), 1);
    }

    #[test]
    fn create_never_overwrites_and_trash_keeps_files() {
        let (d, mut v) = vault("create", &[("N.md", "keep")]);
        assert_eq!(v.create(Path::new(""), "N", "").unwrap(), Path::new("N 1.md"));
        assert!(v.create(Path::new(""), "../evil", "").is_err());
        v.trash(Path::new("N.md")).unwrap();
        assert_eq!(fs::read_to_string(d.0.join(".trash/N.md")).unwrap(), "keep");
        assert!(!v.notes.contains_key(Path::new("N.md")));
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

    #[test]
    fn search_matches_all_words_and_nested_tags() {
        let (_d, v) = vault("search", &[("A.md", "Alpha\nbeta #work/x"), ("B.md", "alpha")]);
        assert_eq!(v.search("ALPHA beta", 50).len(), 2);
        assert!(v.search("#work", 50).iter().all(|h| h.path == Path::new("A.md")));
        assert!(v.search("  ", 50).is_empty());
    }
}
