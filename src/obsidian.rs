//! Reads what was set up in Obsidian, so a vault works the same way here.
//! Nothing is ever written to its folder.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Something that is kept at hand above the files.
#[derive(Clone, Debug, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bookmark {
    /// A note or another file.
    File(PathBuf),
    /// A heading of a note, or a block in it.
    Heading(PathBuf, String),
    Folder(PathBuf),
    Search(String),
}

/// Choices that Obsidian keeps with a vault. What was never changed there is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setup {
    pub daily_folder: Option<String>,
    pub daily_format: Option<String>,
    pub daily_template: Option<String>,
    pub templates: Option<String>,
    pub date_format: Option<String>,
    pub time_format: Option<String>,
    pub attachments: Option<String>,
    /// Where new notes go: `root`, `current` or `folder`.
    pub new_notes: Option<String>,
    pub new_notes_folder: Option<String>,
    /// The Tasks plugin writes the day into tasks that are done.
    pub dated_tasks: bool,
    pub bookmarks: Vec<Bookmark>,
}

/// Collects bookmarks, also from inside of groups.
fn bookmarks(items: &Value, out: &mut Vec<Bookmark>) {
    for item in items.as_array().into_iter().flatten() {
        let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
        let path = text("path").map(PathBuf::from);
        let new = match (item.get("type").and_then(Value::as_str), path) {
            (Some("group"), _) => {
                bookmarks(&item["items"], out);
                None
            }
            (Some("file"), Some(path)) => Some(match text("subpath") {
                Some(part) if part.len() > 1 => {
                    Bookmark::Heading(path, part.trim_start_matches('#').to_owned())
                }
                _ => Bookmark::File(path),
            }),
            (Some("folder"), Some(path)) => Some(Bookmark::Folder(path)),
            (Some("search"), _) => text("query").map(Bookmark::Search),
            _ => None,
        };
        out.extend(new.filter(|b| !out.contains(b)));
    }
}

impl Setup {
    /// The pattern for the names of daily notes.
    pub fn daily_format(&self) -> &str {
        self.daily_format.as_deref().unwrap_or("YYYY-MM-DD")
    }

    pub fn read(vault: &Path) -> Self {
        let dir = vault.join(".obsidian");
        let file = |name: &str| -> Value {
            let text = std::fs::read(dir.join(name)).unwrap_or_default();
            serde_json::from_slice(&text).unwrap_or_default()
        };
        let text = |v: &Value, key: &str| {
            let s = v.get(key)?.as_str()?.trim();
            (!s.is_empty()).then(|| s.to_owned())
        };
        let on = |id: &str| {
            let list = file("community-plugins.json");
            list.as_array().is_some_and(|l| l.iter().any(|p| p.as_str() == Some(id)))
        };
        let plugin = "obsidian-tasks-plugin";
        let chosen = || file(&format!("plugins/{plugin}/data.json")).get("setDoneDate")?.as_bool();
        let (app, daily, templates) =
            (file("app.json"), file("daily-notes.json"), file("templates.json"));
        Self {
            daily_folder: text(&daily, "folder"),
            daily_format: text(&daily, "format"),
            daily_template: text(&daily, "template"),
            templates: text(&templates, "folder"),
            date_format: text(&templates, "dateFormat"),
            time_format: text(&templates, "timeFormat"),
            attachments: text(&app, "attachmentFolderPath"),
            new_notes: text(&app, "newFileLocation"),
            new_notes_folder: text(&app, "newFileFolderPath"),
            dated_tasks: on(plugin) && chosen().unwrap_or(true),
            bookmarks: {
                let mut out = Vec::new();
                bookmarks(&file("bookmarks.json")["items"], &mut out);
                out
            },
        }
    }
}

/// A folder as it is written in the settings. `/` is the vault itself, and what begins with `./`
/// is relative to the folder of the note.
pub fn folder(setting: &str, note: &Path) -> PathBuf {
    let s = setting.trim().replace('\\', "/");
    let here = note.parent().unwrap_or(Path::new(""));
    match s.strip_prefix("./") {
        Some(rest) => here.join(rest.trim_matches('/')),
        None if s == "." => here.to_owned(),
        None => PathBuf::from(s.trim_matches('/')),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_and_bad_files_ignored() {
        let dir = std::env::temp_dir().join(format!("flint-obsidian-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".obsidian")).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(dir.join(".obsidian").join(name), text).unwrap();
        };
        write(
            "daily-notes.json",
            r#"{"folder": "Journal", "format": "YYYY/MM-DD", "template": ""}"#,
        );
        write("app.json", r#"{"attachmentFolderPath": "./files"}"#);
        write("templates.json", "not json");
        write(
            "bookmarks.json",
            r##"{"items": [
                {"type": "group", "title": "G", "items": [{"type": "file", "path": "a/B.md"}]},
                {"type": "file", "path": "a/B.md", "subpath": "#One"},
                {"type": "folder", "path": "a"}, {"type": "search", "query": "tag:#x"},
                {"type": "file", "path": "a/B.md"}, {"type": "graph"}, 5
            ]}"##,
        );
        assert!(!Setup::read(&dir).dated_tasks);
        write("community-plugins.json", r#"["dataview", "obsidian-tasks-plugin"]"#);
        assert!(Setup::read(&dir).dated_tasks, "this is what the plugin does by default");
        std::fs::create_dir_all(dir.join(".obsidian/plugins/obsidian-tasks-plugin")).unwrap();
        write("plugins/obsidian-tasks-plugin/data.json", r#"{"setDoneDate": false}"#);
        let s = Setup::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            s.bookmarks,
            [
                Bookmark::File("a/B.md".into()),
                Bookmark::Heading("a/B.md".into(), "One".into()),
                Bookmark::Folder("a".into()),
                Bookmark::Search("tag:#x".into()),
            ]
        );
        assert_eq!(s.daily_folder.as_deref(), Some("Journal"));
        assert_eq!((s.daily_template, s.templates), (None, None));
        assert_eq!(s.attachments.as_deref(), Some("./files"));
        assert!(!s.dated_tasks);
        assert_eq!(Setup::read(Path::new("/nowhere")), Setup::default());
    }

    #[test]
    fn folders_can_depend_on_the_note() {
        let f = |s| folder(s, Path::new("a/b/Note.md"));
        assert_eq!(f("/"), Path::new(""));
        assert_eq!(f("./"), Path::new("a/b"));
        assert_eq!(f("./img"), Path::new("a/b/img"));
        assert_eq!(f("Files/"), Path::new("Files"));
    }
}
