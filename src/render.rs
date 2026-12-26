//! What clicks on links ask for, and what their targets are.

use crate::vault::is_note;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub use crate::md::Dest;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Open {
        dest: Dest,
        new_tab: bool,
    },
    /// Opens a note and selects something in it.
    Place {
        path: PathBuf,
        at: Range<usize>,
        new_tab: bool,
    },
    Search(String),
    /// Shows one of the pictures in a note large.
    Look {
        all: Vec<Sight>,
        at: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sight {
    Picture(PathBuf),
    /// The source of a diagram.
    Diagram(String),
}

/// Compares headings loosely, since links often drop punctuation.
pub fn same_heading(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()
    };
    norm(a) == norm(b)
}

pub fn is_image(target: &str) -> bool {
    let ext = target.rsplit('.').next().unwrap_or("").to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"].contains(&ext.as_str())
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The page that a link such as `[[file.pdf#page=3]]` leads to, counted from zero.
pub fn page_in(heading: Option<&str>) -> usize {
    let find = |h: &str| h.split('&').find_map(|p| p.trim().strip_prefix("page=")?.parse().ok());
    heading.and_then(find).map_or(0, |n: usize| n.saturating_sub(1))
}

/// True when a link target names an attachment rather than a note.
pub fn is_attachment(target: &str) -> bool {
    let path = Path::new(target);
    path.extension().is_some_and(|e| e.len() <= 5 && !e.to_string_lossy().contains(' '))
        && !is_note(path)
}
