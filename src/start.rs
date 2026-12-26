//! What Flint is asked for on the command line.

use crate::sync::like_a_key;
use crate::vault::is_note;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

pub const HELP: &str = "\
Usage:
  flint [FOLDER | FILE.md]  Open a folder of notes, or one note
  flint today               Open today's note
  flint add [TEXT]          Write a line into today's note, or what is piped in
  flint task TEXT           Add a task, such as \"Call Ann @friday\"
  flint capture             Ask for a line or task in a small window

Notes on several devices:
  flint serve [FOLDER]      Offer a folder to your other devices, until Ctrl+C
      --port NUMBER         Listen on another port than 6683
      --new-key             Make a new key, which locks out all devices that have the old one
  flint connect SERVER [KEY] [FOLDER]
                            Keep a folder the same as the one of a server
      --yes                 Join both folders without asking if both have files
  flint sync [FOLDER]       Send and receive what is new, once
  flint disconnect [FOLDER] Forget the server. All files stay

Without a folder, Flint uses the one that was open last. A note that belongs to a known folder,
or to an Obsidian vault, opens there.";

/// What the window opens with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    /// The last folder is opened if there is none here.
    pub folder: Option<PathBuf>,
    /// A note in the folder.
    pub note: Option<PathBuf>,
    /// The folder is only there because of the note.
    pub alone: bool,
    /// The note of this day.
    pub today: bool,
}

/// What to do with the words after the name of the program.
#[derive(Debug, PartialEq)]
pub enum Ask {
    Open(Start),
    /// Writes this into today's note without opening a window. Without a text it is piped in.
    Add(Option<String>),
    Task(String),
    /// Asks for one of these in a small window.
    Capture,
    Share(Share),
    Help,
    /// This cannot be done, and why.
    Refuse(String),
}

/// What to do so that a folder is the same on several devices.
#[derive(Debug, PartialEq)]
pub struct Share {
    pub folder: PathBuf,
    pub how: How,
}

#[derive(Debug, PartialEq)]
pub enum How {
    Serve { port: u16, new_key: bool },
    Connect { address: String, key: Option<String>, yes: bool },
    Once { quiet: bool },
    Disconnect,
}

/// Reads what is asked for after `serve`, `connect`, `sync` and `disconnect`.
fn share(what: &str, words: &[OsString], last: Option<&Path>) -> Result<Share, String> {
    let (mut plain, mut options) = (Vec::new(), Vec::new());
    let mut port = None;
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.to_str() {
            Some("--port") if what == "serve" => {
                let number = words.next().and_then(|w| w.to_str()?.parse().ok());
                port = Some(number.filter(|n| *n > 0).ok_or("Which port? Try: --port 6683")?);
            }
            Some(option) if option.starts_with("--") => options.push(option),
            _ => plain.push(word),
        }
    }
    let known: &[&str] = match what {
        "serve" => &["--new-key"],
        "connect" => &["--yes"],
        "sync" => &["--quiet"],
        _ => &[],
    };
    if let Some(other) = options.iter().find(|o| !known.contains(o)) {
        return Err(format!("flint {what} does not know {other}. Try: flint --help"));
    }
    let on = !options.is_empty();
    let mut plain = plain.into_iter();
    let text =
        |p: &mut dyn Iterator<Item = &OsString>| p.next().map(|w| w.to_string_lossy().into_owned());
    let how = match what {
        "serve" => How::Serve { port: port.unwrap_or(crate::sync::PORT), new_key: on },
        "connect" => {
            let address =
                text(&mut plain).ok_or("Which server? Try: flint connect 192.168.1.20")?;
            How::Connect { address, key: None, yes: on }
        }
        "sync" => How::Once { quiet: on },
        _ => How::Disconnect,
    };
    let mut rest: Vec<&OsString> = plain.collect();
    let how = match how {
        How::Connect { address, yes, .. }
            if rest.len() > 1 || rest.first().is_some_and(|w| like_a_key(&w.to_string_lossy())) =>
        {
            let key = Some(rest.remove(0).to_string_lossy().into_owned());
            How::Connect { address, key, yes }
        }
        how => how,
    };
    if rest.len() > 1 {
        return Err(format!("There is a word too many. Try: flint {what} FOLDER"));
    }
    let folder = rest.first().map(|w| PathBuf::from(*w)).or(last.map(Path::to_owned));
    let folder =
        folder.ok_or_else(|| format!("Which folder? Try: flint {what} \u{2026} ~/notes"))?;
    // It may not exist yet.
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
    if folder.exists() && !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    Ok(Share { folder, how })
}

/// Finds the folder of notes that a note belongs to. Its own folder is better than nothing.
pub fn home(note: &Path, known: &[PathBuf]) -> Start {
    let inside = |dir: &&Path| {
        let rest = note.strip_prefix(dir).unwrap_or(note);
        !rest.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    };
    let above = || note.ancestors().skip(1).filter(inside);
    let dir = above()
        .find(|d| known.iter().any(|k| k == d))
        .or_else(|| above().find(|d| d.join(".obsidian").is_dir()));
    let alone = dir.is_none();
    let dir = dir.or(note.parent()).unwrap_or(Path::new(""));
    Start {
        folder: Some(dir.to_owned()),
        note: note.strip_prefix(dir).ok().map(Path::to_owned),
        alone,
        today: false,
    }
}

pub fn read(words: &[OsString], known: &[PathBuf]) -> Ask {
    let Some(first) = words.first() else { return Ask::Open(Start::default()) };
    let rest: Vec<_> = words[1..].iter().map(|w| w.to_string_lossy()).collect();
    let rest = rest.join(" ").trim().to_owned();
    match first.to_str() {
        Some("--help" | "-h") => return Ask::Help,
        Some("today") => return Ask::Open(Start { today: true, ..Default::default() }),
        Some("add") => return Ask::Add(Some(rest).filter(|r| !r.is_empty())),
        Some("task") if rest.is_empty() => {
            return Ask::Refuse("What is the task? Try: flint task \"Call Ann @friday\"".into());
        }
        Some("task") => return Ask::Task(rest),
        Some("capture") => return Ask::Capture,
        Some(what @ ("serve" | "connect" | "sync" | "disconnect")) => {
            let last = known.first().map(PathBuf::as_path);
            return share(what, &words[1..], last).map_or_else(Ask::Refuse, Ask::Share);
        }
        _ => {}
    }
    let path = Path::new(first);
    let shown = path.display();
    if let Ok(real) = std::fs::canonicalize(path) {
        return match () {
            () if real.is_dir() => Ask::Open(Start { folder: Some(real), ..Default::default() }),
            () if is_note(&real) => Ask::Open(home(&real, known)),
            () => Ask::Refuse(format!("{shown} is neither a folder nor a Markdown file")),
        };
    }
    // A note that does not exist yet can be written.
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    match (std::fs::canonicalize(dir), path.file_name()) {
        (Ok(dir), Some(name)) if is_note(path) => Ask::Open(home(&dir.join(name), known)),
        _ => Ask::Refuse(format!("There is no {shown}")),
    }
}

/// A path without `.` and `..`, as far as that is possible without looking at the disk.
pub fn straight(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    #[test]
    fn notes_open_in_the_folder_they_belong_to() {
        let files = [
            ("a/b/N.md", ""),
            ("a/.obsidian/app.json", "{}"),
            ("c/M.md", ""),
            ("c/.x/H.md", ""),
            ("p.png", ""),
        ];
        let (d, _) = vault("start", &files);
        let at = |p: &str| std::fs::canonicalize(&d.0).unwrap().join(p);
        let open = |folder: &str, note: Option<&str>, alone| {
            let note = note.map(PathBuf::from);
            Ask::Open(Start { folder: Some(at(folder)), note, alone, today: false })
        };
        let ask = |p: &str, known: &[PathBuf]| read(&[at(p).into_os_string()], known);
        assert_eq!(ask("a", &[]), open("a", None, false));
        assert_eq!(ask("a/b/N.md", &[]), open("a", Some("b/N.md"), false));
        assert_eq!(ask("a/b/N.md", &[at("a/b")]), open("a/b", Some("N.md"), false));
        assert_eq!(ask("c/M.md", &[]), open("c", Some("M.md"), true));
        assert_eq!(ask("c/M.md", &[at("c")]), open("c", Some("M.md"), false));
        assert_eq!(ask("c/New.md", &[]), open("c", Some("New.md"), true));
        // Notes in hidden folders are not part of the folder around them.
        assert_eq!(ask("c/.x/H.md", &[at("c")]), open("c/.x", Some("H.md"), true));
        assert!(matches!(ask("p.png", &[]), Ask::Refuse(_)));
        assert!(matches!(ask("nowhere/N.md", &[]), Ask::Refuse(_)));
        assert_eq!(read(&[], &[]), Ask::Open(Start::default()));
        assert_eq!(read(&["--help".into()], &[]), Ask::Help);
    }

    #[test]
    fn words_can_be_written_down() {
        let ask = |words: &[&str]| read(&words.iter().map(OsString::from).collect::<Vec<_>>(), &[]);
        assert_eq!(ask(&["add", "two", "words "]), Ask::Add(Some("two words".into())));
        assert_eq!(ask(&["add"]), Ask::Add(None));
        assert_eq!(ask(&["task", "Call @friday"]), Ask::Task("Call @friday".into()));
        assert!(matches!(ask(&["task", " "]), Ask::Refuse(_)));
        assert_eq!(ask(&["capture"]), Ask::Capture);
        assert_eq!(ask(&["today"]), Ask::Open(Start { today: true, ..Default::default() }));
    }

    #[test]
    fn folders_can_be_shared() {
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let key = crate::sync::Key::random().unwrap().to_string();
        let ask = |words: &[&str], known: &[PathBuf]| {
            read(&words.iter().map(OsString::from).collect::<Vec<_>>(), known)
        };
        let share = |how| Ask::Share(Share { folder: dir.clone(), how });
        let known = std::slice::from_ref(&dir);
        let here = dir.to_str().unwrap();
        let usual = How::Serve { port: 6683, new_key: false };
        assert_eq!(ask(&["serve", here], &[]), share(usual));
        let other = How::Serve { port: 7000, new_key: true };
        assert_eq!(ask(&["serve", "--port", "7000", "--new-key"], known), share(other));
        let connect = |key: Option<&str>, yes| {
            share(How::Connect { address: "home".into(), key: key.map(str::to_owned), yes })
        };
        assert_eq!(ask(&["connect", "home", &key], known), connect(Some(&key), false));
        assert_eq!(ask(&["connect", "home", here, "--yes"], &[]), connect(None, true));
        assert_eq!(ask(&["connect", "home", &key, here], &[]), connect(Some(&key), false));
        assert_eq!(ask(&["connect", "home"], known), connect(None, false));
        assert_eq!(ask(&["sync"], known), share(How::Once { quiet: false }));
        assert_eq!(ask(&["disconnect", here], &[]), share(How::Disconnect));
        for wrong in [
            &["serve"][..],
            &["serve", here, "--port"],
            &["serve", here, "--port", "x"],
            &["serve", here, "--fast"],
            &["connect"],
            &["connect", "home"],
            &["sync", here, here],
        ] {
            assert!(matches!(ask(wrong, &[]), Ask::Refuse(_)), "{wrong:?}");
        }
    }

    #[test]
    fn paths_become_straight() {
        let check = |a: &str, b: &str| assert_eq!(straight(Path::new(a)), Path::new(b));
        check("./a/../b/./c.md", "b/c.md");
        check("a/../../b", "../b");
        check("../a", "../a");
    }
}
