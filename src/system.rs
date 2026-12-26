//! Hands files over to the desktop.

use std::path::{Path, PathBuf};

/// The full path of something that exists, without links on the way. Windows puts `\\?\` in
/// front of it, which neither people nor other programs understand.
pub fn real(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::fs::canonicalize(path)?;
    Ok(if cfg!(windows) { path.to_str().map_or(path.clone(), plain) } else { path })
}

fn plain(path: &str) -> PathBuf {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.into(),
        Some(rest) => rest.strip_prefix(r"UNC\").map_or(path.into(), |r| format!(r"\\{r}").into()),
        None => path.into(),
    }
}

/// Kinds of files that are safe to open, because opening them never runs them.
const DOCUMENTS: &[&str] = &[
    "7z", "aac", "avif", "bib", "bmp", "csv", "doc", "docx", "epub", "flac", "gif", "gz", "heic",
    "ico", "jpeg", "jpg", "json", "log", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "odg", "odp",
    "ods", "odt", "ogg", "ogv", "opus", "pdf", "png", "ppt", "pptx", "psd", "rtf", "srt", "svg",
    "tar", "tex", "tif", "tiff", "tsv", "txt", "wav", "webm", "webp", "xcf", "xls", "xlsx", "xml",
    "xz", "yaml", "yml", "zip",
];

/// Lets what is printed appear in the terminal that Flint was started from. On Windows, programs
/// with a window are not connected to it.
pub fn use_terminal() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        const PARENT: u32 = u32::MAX;
        // SAFETY: This takes no pointers. Without a terminal it fails, and nothing is printed.
        unsafe { AttachConsole(PARENT) };
    }
}

#[cfg(test)]
thread_local! {
    /// Tests only note what they would have opened.
    pub static OPENED: std::cell::RefCell<Vec<std::path::PathBuf>> = Default::default();
}

#[cfg(test)]
fn start(_: &str, target: &Path) -> std::io::Result<()> {
    OPENED.with(|o| o.borrow_mut().push(target.to_owned()));
    Ok(())
}

#[cfg(not(test))]
fn start(program: &str, target: &Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Wait for it elsewhere, or it would stay around as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    }
}

pub fn is_document(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    DOCUMENTS.contains(&ext.as_str())
}

/// Opens a document with the application the desktop has for it. Anything else, which might be a
/// program, is only shown in its folder.
pub fn open(path: &Path) -> std::io::Result<()> {
    if is_document(path) { start(opener(), path) } else { reveal(path) }
}

/// Opens a page in the browser. This is only for pages that Flint has written.
pub fn browse(page: &Path) -> std::io::Result<()> {
    start(opener(), page)
}

/// Opens the folder of a file.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    start(opener(), if path.is_dir() { path } else { path.parent().unwrap_or(path) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_written_as_people_know_them() {
        for (path, shown) in [
            (r"\\?\C:\Notes\A.md", r"C:\Notes\A.md"),
            (r"\\?\UNC\home\notes", r"\\home\notes"),
            (r"\\?\Volume{1}\a", r"\\?\Volume{1}\a"),
            ("/home/notes", "/home/notes"),
        ] {
            assert_eq!(plain(path), PathBuf::from(shown));
        }
    }

    #[test]
    fn programs_are_never_opened() {
        assert!(is_document(Path::new("a/Report.PDF")));
        for name in ["run.sh", "app.desktop", "x.exe", "page.html", "noext", "a.jar", ".sh"] {
            assert!(!is_document(Path::new(name)), "{name}");
        }
        assert!(DOCUMENTS.is_sorted());
    }
}
