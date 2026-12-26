//! Finds the notes and files that links lead to.

use crate::vault::{is_note, stem};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// All names in a vault.
#[derive(Default)]
pub struct Names {
    /// Lowercase names, those of notes without `.md`, and the paths that have them.
    all: HashMap<String, Vec<PathBuf>>,
}

/// A path the way links are compared with it: lowercase, with `/` and without `.md`.
pub fn key(path: &str) -> String {
    let path = path.replace('\\', "/").to_lowercase();
    path.strip_suffix(".md").map(str::to_owned).unwrap_or(path)
}

/// Resolves `.` and `..`. Returns `None` for a path that leaves the vault.
fn clean(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Characters that cannot be part of a name, or would break links to it.
pub const REFUSED: &str = "/\\[]#^|\n";

/// What was typed as a name, the way it can be used.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !REFUSED.contains(*c)).collect();
    let words: Vec<_> = kept.split_whitespace().collect();
    words.join(" ").trim_start_matches('.').trim().to_owned()
}

/// Whether a link is written from the folder of its note.
pub fn is_relative(target: &str) -> bool {
    target.starts_with("./") || target.starts_with("../")
}

/// The way from a note to a file.
pub fn relative(note: &Path, to: &Path) -> String {
    let dir: Vec<_> = note.parent().into_iter().flat_map(Path::components).collect();
    let to: Vec<_> = to.components().collect();
    let same = dir.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let down: PathBuf = to[same..].iter().collect();
    "../".repeat(dir.len() - same) + &down.to_string_lossy().replace('\\', "/")
}

impl Names {
    pub fn new<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Self {
        let mut all: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            let name = key(&p.file_name().unwrap_or_default().to_string_lossy());
            all.entry(name).or_default().push(p.clone());
        }
        Self { all }
    }

    /// The note or file that a link in the note `from` leads to. A whole path wins, then what is
    /// in the same folder, then what is nearest to the top of the vault. With a slash at the
    /// start, the path begins at the top of the vault.
    pub fn find(&self, target: &str, from: &Path) -> Option<&PathBuf> {
        let target = target.replace('\\', "/");
        let here = from.parent().unwrap_or(Path::new(""));
        let near = clean(&format!("{}/{target}", here.to_string_lossy())).map(|p| key(&p));
        let alone = is_relative(&target);
        let want = if alone { near.clone()? } else { key(&clean(&target)?) };
        let candidates = self.all.get(want.rsplit('/').next()?)?;
        if let [only] = &candidates[..]
            && !want.contains('/')
        {
            return Some(only);
        }
        let tail = format!("/{want}");
        let rank = |p: &&PathBuf| {
            let path = key(&p.to_string_lossy());
            let (same, beside) = (path == want, Some(&path) == near.as_ref());
            if !same && !beside && (alone || !path.ends_with(&tail)) {
                return None;
            }
            let whole = same && (want.contains('/') || target.starts_with('/'));
            Some((!whole, !beside, !is_note(p), p.components().count(), (*p).clone()))
        };
        candidates.iter().filter(|p| rank(p).is_some()).min_by_key(rank)
    }

    /// The shortest name that leads to a note from anywhere.
    pub fn shortest(&self, path: &Path) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let alone = self.all.get(&key(&name)).is_none_or(|all| all.len() < 2);
        match is_note(path) {
            true if alone => stem(path),
            true => path.with_extension("").to_string_lossy().replace('\\', "/"),
            false if alone => name.into_owned(),
            false => path.to_string_lossy().replace('\\', "/"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(paths: &[&str]) -> Names {
        Names::new(&paths.iter().map(PathBuf::from).collect::<Vec<_>>())
    }

    #[test]
    fn names_lose_what_breaks_links() {
        assert_eq!(clean_name(" ..a/b [c]#d|e "), "ab cde");
        assert_eq!(clean_name("  "), "");
    }

    #[test]
    fn links_find_the_closest_match() {
        let n = names(&["A.md", "x/B.md", "y/B.md", "y/C.md", "y/z/C.md", "img/p.PNG", "x/p.png"]);
        let find = |target: &str, from: &str| {
            n.find(target, Path::new(from)).map(|p| p.to_string_lossy().into_owned())
        };
        let want = |s: &str| Some(s.to_owned());
        assert_eq!(find("a", "y/C.md"), want("A.md"));
        assert_eq!(find("B", "y/C.md"), want("y/B.md"));
        assert_eq!(find("B.md", "A.md"), want("x/B.md"));
        assert_eq!(find("x/B", "y/C.md"), want("x/B.md"));
        assert_eq!(find("z/C", "A.md"), want("y/z/C.md"), "the start of a path can be left out");
        assert_eq!(find("p.png", "x/B.md"), want("x/p.png"));
        assert_eq!(find("img/P.png", "x/B.md"), want("img/p.PNG"));
        assert_eq!(find("nope", "A.md"), None);
        // Paths from the folder of the note.
        assert_eq!(find("../A.md", "y/C.md"), want("A.md"));
        assert_eq!(find("../x/B.md", "y/C.md"), want("x/B.md"));
        assert_eq!(find("./B", "x/D.md"), want("x/B.md"));
        assert_eq!(find("../B", "y/z/C.md"), want("y/B.md"));
        assert_eq!(find("../B", "A.md"), None, "this would leave the vault");
        assert_eq!(find("./A", "y/C.md"), None);
        assert_eq!(find("z/C.md", "y/B.md"), want("y/z/C.md"));
    }

    #[test]
    fn short_names_and_relative_paths() {
        let n = names(&["A.md", "x/B.md", "y/B.md", "img/p.png"]);
        assert_eq!(n.shortest(Path::new("A.md")), "A");
        assert_eq!(n.shortest(Path::new("x/B.md")), "x/B");
        assert_eq!(n.shortest(Path::new("img/p.png")), "p.png");
        assert_eq!(relative(Path::new("x/y/A.md"), Path::new("x/z/B.md")), "../z/B.md");
        assert_eq!(relative(Path::new("A.md"), Path::new("x/B.md")), "x/B.md");
        assert_eq!(relative(Path::new("x/A.md"), Path::new("B.md")), "../B.md");
    }
}
