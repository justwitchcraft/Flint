//! Hands files over to the desktop.

use std::path::Path;
use std::process::{Command, Stdio};

/// Kinds of files that are safe to open, because opening them never runs them.
const DOCUMENTS: &[&str] = &[
    "7z", "aac", "avif", "bib", "bmp", "csv", "doc", "docx", "epub", "flac", "gif", "gz", "heic",
    "ico", "jpeg", "jpg", "json", "log", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "odg", "odp",
    "ods", "odt", "ogg", "ogv", "opus", "pdf", "png", "ppt", "pptx", "psd", "rtf", "srt", "svg",
    "tar", "tex", "tif", "tiff", "tsv", "txt", "wav", "webm", "webp", "xcf", "xls", "xlsx", "xml",
    "xz", "yaml", "yml", "zip",
];

fn start(program: &str, target: &Path) -> std::io::Result<()> {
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

/// Opens the folder of a file.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    start(opener(), if path.is_dir() { path } else { path.parent().unwrap_or(path) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_never_opened() {
        assert!(is_document(Path::new("a/Report.PDF")));
        for name in ["run.sh", "app.desktop", "x.exe", "page.html", "noext", "a.jar", ".sh"] {
            assert!(!is_document(Path::new(name)), "{name}");
        }
        assert!(DOCUMENTS.is_sorted());
    }
}
