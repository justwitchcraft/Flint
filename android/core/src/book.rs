//! The folder of notes that is open, and everything that the screens can ask about it.

use crate::common::many;
use crate::date;
use crate::edit::outline;
use crate::history;
use crate::look::{self, Thing};
use crate::md::{self, Dest};
use crate::merge::merge;
use crate::moves::{Change, Text};
use crate::names::clean_name;
use crate::obsidian::{self, Setup};
use crate::render::{is_attachment, same_heading};
use crate::search::{Found, Line, Query, Snippet, Sort};
use crate::sync::{self, Link, News, Question, Reply, State, Syncing};
use crate::tasks::{self, Said, Task, Ticking};
use crate::vault::{Vault, alone, name, stem};
use crate::write;
use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

type Answer = Result<Value, String>;

/// How many results are listed.
const MOST: usize = 200;

struct Book {
    vault: Vault,
    state: PathBuf,
    setup: Setup,
    syncing: Option<Syncing>,
    /// The last change to files, to take it back.
    last: Option<Change>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

/// Counts what happens while syncing, so that a thread of the screens can wait for it.
static NEWS: Mutex<u64> = Mutex::new(0);
static BELL: Condvar = Condvar::new();

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ring() {
    *lock(&NEWS) += 1;
    BELL.notify_all();
}

fn wrong(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// What was asked for, with short ways to get to it.
struct Ask(Value);

impl Ask {
    fn text(&self, key: &str) -> &str {
        self.0[key].as_str().unwrap_or_default()
    }

    fn path(&self, key: &str) -> PathBuf {
        PathBuf::from(self.text(key))
    }

    fn number(&self, key: &str) -> usize {
        self.0[key].as_u64().unwrap_or_default() as usize
    }

    fn on(&self, key: &str) -> bool {
        self.0[key].as_bool().unwrap_or_default()
    }
}

/// Answers a JSON object with `do` in it. If something went wrong, the answer has an `error`.
pub fn call(ask: &str) -> String {
    let ask = Ask(serde_json::from_str(ask).unwrap_or_default());
    let answer = answer(&ask).unwrap_or_else(|why| json!({ "error": why }));
    answer.to_string()
}

fn answer(ask: &Ask) -> Answer {
    match ask.text("do") {
        "open" => return open(ask),
        "leave" => return leave(ask),
        "wait" => return Ok(wait(ask.number("since") as u64)),
        "once" => return once(ask),
        "connect" => return connect(ask),
        "edit" => return Ok(edit(ask)),
        _ => {}
    }
    let mut book = lock(&BOOK);
    let book = book.as_mut().ok_or("No folder is open")?;
    match ask.text("do") {
        "refresh" => book.refresh(),
        "folder" => book.folder(&ask.path("path")),
        "read" => book.read(&ask.path("path")),
        "save" => book.save(&ask.path("path"), ask.text("base"), ask.text("text")),
        "create" => book.create(&ask.path("folder"), ask.text("name"), ask.text("text")),
        "make" => book.make(&ask.path("path")),
        "today" => book.today(),
        "add" => book.add(ask.text("text")),
        "task" => book.task(ask.text("text")),
        "move" => book.relocate(&ask.path("path"), &ask.path("to")),
        "rename" => book.rename(&ask.path("path"), ask.text("name")),
        "trash" => book.trash(&ask.path("path")),
        "undo" => book.undo(),
        "search" => book.search(ask.text("text")),
        "tags" => book.tags(),
        "tasks" => book.tasks(ask.on("done")),
        "tick" => book.tick(ask),
        "due" => book.due(ask),
        "backlinks" => book.backlinks(&ask.path("path")),
        "versions" => book.versions(&ask.path("path")),
        "names" => book.names(ask.text("text")),
        "thing" => book.thing(ask),
        "picture" => book.picture(ask),
        "attach" => book.attach(ask),
        "status" => Ok(book.status()),
        "now" => {
            book.syncing.iter().for_each(Syncing::now);
            Ok(json!({}))
        }
        "reply" => {
            let reply = if ask.on("back") { Reply::Back } else { Reply::Go };
            book.syncing.iter().for_each(|s| s.answer(reply));
            Ok(json!({}))
        }
        "disconnect" => book.disconnect(),
        other => Err(format!("Flint does not know \"{other}\"")),
    }
}

// Opening and syncing

fn begin(root: &Path, state: &Path) -> Option<Syncing> {
    Link::load(state).map(|link| Syncing::start(root, state, link, true, ring))
}

/// Opens a folder, or goes on with the one that is open.
fn open(ask: &Ask) -> Answer {
    if !ask.text("device").is_empty() {
        let _ = sync::NAME.set(ask.text("device").to_owned());
    }
    let (root, state) = (ask.path("root"), ask.path("state"));
    let mut book = lock(&BOOK);
    if let Some(book) = book.as_mut().filter(|b| b.vault.root == root) {
        book.vault.refresh().map_err(wrong)?;
        book.setup = Setup::read(&book.vault.root);
        if book.syncing.is_none() {
            book.syncing = begin(&book.vault.root, &book.state);
        }
        return Ok(book.status());
    }
    if ask.on("make") {
        std::fs::create_dir_all(&root).map_err(wrong)?;
    }
    std::fs::create_dir_all(&state).map_err(wrong)?;
    // Only one folder at a time is open, and only one may be synced.
    if let Some(Book { syncing: Some(old), .. }) = book.take() {
        std::thread::spawn(move || old.close(Duration::from_secs(20)));
    }
    let vault = Vault::open(&root).map_err(|e| format!("The folder cannot be opened: {e}"))?;
    let syncing = begin(&vault.root, &state);
    let setup = Setup::read(&vault.root);
    let new = Book { vault, state, setup, syncing, last: None };
    let status = new.status();
    *book = Some(new);
    Ok(status)
}

/// Sends what was written last and stops syncing, because Android stops the whole program soon.
/// Nobody waits for this. What is left is up to the job that Android starts later.
fn leave(ask: &Ask) -> Answer {
    let syncing = lock(&BOOK).as_mut().and_then(|b| b.syncing.take());
    let connected = syncing.is_some();
    if let Some(syncing) = syncing {
        let most = Duration::from_secs(ask.number("seconds").max(1) as u64);
        std::thread::spawn(move || syncing.close(most));
    }
    Ok(json!({ "connected": connected }))
}

/// Compares a folder with its server once, while no screen is open.
fn once(ask: &Ask) -> Answer {
    if lock(&BOOK).as_ref().is_some_and(|b| b.syncing.is_some()) {
        return Ok(json!({}));
    }
    if !ask.text("device").is_empty() {
        let _ = sync::NAME.set(ask.text("device").to_owned());
    }
    let state = ask.path("state");
    if Link::load(&state).is_some() {
        sync::sync(&ask.path("root"), Some(&state), true, true)?;
    }
    Ok(json!({}))
}

/// Waits until something happens, but not forever.
fn wait(since: u64) -> Value {
    let news = lock(&NEWS);
    let quiet = |n: &mut u64| *n == since;
    let news = BELL.wait_timeout_while(news, Duration::from_secs(25), quiet);
    json!({ "news": *news.unwrap_or_else(PoisonError::into_inner).0 })
}

/// Connects the open folder to a server. Without a key, the one from before is used.
fn connect(ask: &Ask) -> Answer {
    let state = lock(&BOOK).as_ref().map(|b| b.state.clone()).ok_or("No folder is open")?;
    let old = Link::load(&state).filter(|_| ask.text("key").trim().is_empty());
    let key = old.map_or_else(|| ask.text("key").to_owned(), |l| l.key.to_string());
    let link = Link::new(ask.text("address"), &key)?;
    // This can take a while, and the notes can be used in the meantime.
    sync::try_link(&link).map_err(wrong)?;
    let mut book = lock(&BOOK);
    let book = book.as_mut().filter(|b| b.state == state).ok_or("Another folder is open now")?;
    book.syncing = None;
    link.save(&state).map_err(|e| format!("The key cannot be written: {e}"))?;
    book.syncing = begin(&book.vault.root, &state);
    Ok(book.status())
}

fn edit(ask: &Ask) -> Value {
    let how = Ticking { today: today(), dated: ask.on("dated") };
    let (from, to) = (ask.number("from"), ask.number("to"));
    write::edit(ask.text("text"), from, to, ask.text("what"), how).unwrap_or_else(|| json!({}))
}

fn told(news: &News) -> Option<String> {
    let (path, copy) = news.doubled.last()?;
    Some(match news.doubled.len() {
        1 => format!(
            "\"{}\" was changed on two devices. The other version is \"{}\"",
            stem(path),
            stem(copy)
        ),
        n => format!("{} were changed on two devices. Both versions stay", many(n, "file")),
    })
}

// Notes

fn millis(time: Option<SystemTime>) -> u64 {
    let since = time.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    since.map_or(0, |d| d.as_millis() as u64)
}

/// The first words of a note, without the heading that only repeats its name.
fn beginning(text: &str, name: &str) -> String {
    let (_, start) = md::front_matter(text);
    let mut out = String::new();
    let mut at = start;
    for line in text[start..].split_inclusive('\n').take(30) {
        let range = Line { start: at, end: at + line.trim_end().len(), marks: Vec::new() };
        at += line.len();
        let read = Snippet::new(text, &range);
        let words = read.text.trim();
        let symbols = !words.chars().any(char::is_alphanumeric);
        if words.is_empty() || symbols || read.heading && same_heading(words, name) {
            continue;
        }
        if !out.is_empty() {
            out.push_str("  ");
        }
        out.push_str(words);
        if out.len() > 120 {
            break;
        }
    }
    out.chars().take(140).collect()
}

impl Book {
    fn refresh(&mut self) -> Answer {
        self.vault.refresh().map_err(wrong)?;
        Ok(json!({}))
    }

    /// Takes over the names that syncing gave to files, and says where one of them is now.
    fn follow(&self, renamed: &[(PathBuf, PathBuf)], path: &Path) -> PathBuf {
        let mut path = path.to_owned();
        let root = self.vault.root.clone();
        for (from, to) in renamed.iter() {
            // By now there can be another note with the old name.
            if let (Ok(from), Ok(to)) = (from.strip_prefix(&root), to.strip_prefix(&root))
                && !root.join(&path).exists()
            {
                path = crate::moves::follow(&path, from, to);
            }
        }
        path
    }

    fn listed(&self, path: &Path) -> Value {
        let note = &self.vault.notes[path];
        let folder = path.parent().unwrap_or(Path::new(""));
        json!({
            "path": path,
            "name": note.name(),
            "folder": folder,
            "text": beginning(&note.text, &note.name()),
            "time": millis(note.modified),
        })
    }

    /// What is in a folder: folders by name, then the notes that changed last, then other files.
    fn folder(&self, dir: &Path) -> Answer {
        let inside = |p: &&PathBuf| p.parent() == Some(dir);
        let count = |f: &Path| self.vault.notes.keys().filter(|p| p.starts_with(f)).count();
        let folders = self.vault.folders.iter().filter(inside);
        let folders: Vec<Value> =
            folders.map(|f| json!({ "path": f, "name": name(f), "count": count(f) })).collect();
        let mut notes: Vec<&PathBuf> = self.vault.notes.keys().filter(inside).collect();
        notes.sort_by_key(|p| std::cmp::Reverse(self.vault.notes[*p].modified));
        let notes: Vec<Value> = notes.into_iter().map(|p| self.listed(p)).collect();
        let files = self.vault.files.iter().filter(inside);
        let files: Vec<Value> = files.map(|f| json!({ "path": f, "name": name(f) })).collect();
        let all: Vec<&PathBuf> = self.vault.folders.iter().collect();
        Ok(json!({ "folders": folders, "notes": notes, "files": files, "all": all }))
    }

    fn read(&self, path: &Path) -> Answer {
        let note = self.vault.notes.get(path).ok_or("This note is gone")?;
        Ok(json!({ "path": path, "name": note.name(), "text": note.text }))
    }

    /// Writes a note. `base` is its text when it was read. If something else changed it since
    /// then, both changes are joined, or the other version gets a note of its own.
    fn save(&mut self, path: &Path, base: &str, text: &str) -> Answer {
        let renamed = alone();
        let path = self.follow(&renamed, path);
        let disk = match std::fs::read(self.vault.abs(&path)) {
            Ok(disk) => disk,
            Err(e) if e.kind() == ErrorKind::NotFound => base.as_bytes().to_vec(),
            Err(e) => return Err(format!("Not saved, the file cannot be read: {e}")),
        };
        // Somebody deleted it, and nothing was written here since.
        let gone = text == base && !self.vault.abs(&path).exists();
        let (mut text, mut say) = (text.to_owned(), None);
        if disk != base.as_bytes() && disk != text.as_bytes() {
            let theirs = std::str::from_utf8(&disk).ok();
            if let Some(joined) = theirs.and_then(|t| merge(base, &text, t)) {
                text = joined;
            } else {
                let dir = path.parent().unwrap_or(Path::new("")).to_owned();
                let name = format!("{} (other version)", stem(&path));
                let kept = match theirs {
                    Some(text) => self.vault.create(&dir, &name, text),
                    None => self.vault.attach(&dir, &(name + ".md"), &disk),
                };
                let kept = kept.map_err(|e| format!("Not saved, the file changed: {e}"))?;
                let name = stem(&kept);
                say = Some(format!("The note changed elsewhere. That version is \"{name}\""));
            }
        }
        if disk != text.as_bytes() {
            let written = self.vault.notes.get(&path).and_then(|n| n.modified);
            self.vault.save(&path, &text).map_err(|e| format!("Not saved: {e}"))?;
            let time = written.map_or_else(Utc::now, DateTime::from);
            // Notes matter more than their history, so this must not get in the way.
            let _ = history::keep(&self.state, &path, base, time, false);
        }
        Ok(json!({ "path": path, "name": stem(&path), "text": text, "say": say, "gone": gone }))
    }

    fn create(&mut self, dir: &Path, name: &str, text: &str) -> Answer {
        let name = clean_name(name);
        let name = if name.is_empty() { "Untitled".to_owned() } else { name };
        let path = self.vault.create(dir, &name, text).map_err(wrong)?;
        self.read(&path)
    }

    fn make(&mut self, path: &Path) -> Answer {
        self.vault.create_folder(path).map_err(wrong)?;
        Ok(json!({}))
    }

    // Daily notes

    /// The folder for daily notes and the pattern of their names, as set up in Obsidian.
    fn daily(&self) -> (PathBuf, &str) {
        let dir = self.setup.daily_folder.as_deref().unwrap_or("Daily");
        (obsidian::folder(dir, Path::new("")), self.setup.daily_format())
    }

    fn templates(&self) -> PathBuf {
        let dir = self.setup.templates.as_deref().unwrap_or("Templates");
        obsidian::folder(dir, Path::new(""))
    }

    fn day_of(&self, path: &Path) -> Option<NaiveDate> {
        let (dir, format) = self.daily();
        date::read(path.strip_prefix(dir).ok()?.to_str()?.strip_suffix(".md")?, format)
    }

    fn today_path(&self) -> PathBuf {
        let (dir, format) = self.daily();
        dir.join(format!("{}.md", date::format(&Local::now(), format)))
    }

    /// What the note of today begins with.
    fn today_text(&self) -> String {
        let named = self.setup.daily_template.as_ref().map(|t| {
            let t = t.trim().trim_matches('/');
            PathBuf::from(if t.ends_with(".md") { t.to_owned() } else { format!("{t}.md") })
        });
        let template = named.unwrap_or_else(|| self.templates().join("Daily.md"));
        let Some(template) = self.vault.notes.get(&template) else { return String::new() };
        let formats = (
            self.setup.date_format.as_deref().unwrap_or("YYYY-MM-DD"),
            self.setup.time_format.as_deref().unwrap_or("HH:mm"),
        );
        date::fill(&template.text, &stem(&self.today_path()), &Local::now(), formats).0
    }

    fn today(&mut self) -> Answer {
        let path = self.today_path();
        if self.vault.notes.contains_key(&path) {
            return self.read(&path);
        }
        let (dir, text) = (path.parent().unwrap_or(Path::new("")).to_owned(), self.today_text());
        self.vault.create(&dir, &stem(&path), &text).map_err(wrong).and_then(|p| self.read(&p))
    }

    /// Changes the note of today, which may have to be created first.
    fn write_into_today(&mut self, change: impl Fn(&str) -> String) -> Answer {
        let path = self.today_path();
        self.vault.refresh().map_err(wrong)?;
        if let Some(note) = self.vault.notes.get(&path) {
            let before = note.text.clone();
            let text = Text { after: change(&before), before, path: path.clone() };
            self.rewrite(text)?;
        } else {
            let dir = path.parent().unwrap_or(Path::new("")).to_owned();
            let text = change(&self.today_text());
            self.vault.create(&dir, &stem(&path), &text).map_err(wrong)?;
        }
        Ok(json!({ "path": path, "say": format!("Added to \"{}\"", stem(&path)) }))
    }

    fn rewrite(&mut self, text: Text) -> Result<(), String> {
        match self.vault.rewrite(vec![text]).map_err(wrong)? {
            change if change.texts().is_empty() => {
                Err("The note changed a moment ago. Try again".to_owned())
            }
            change => {
                self.last = Some(change);
                Ok(())
            }
        }
    }

    fn add(&mut self, text: &str) -> Answer {
        let text = text.trim_end();
        if text.trim().is_empty() {
            return Err("There is nothing to write".into());
        }
        self.write_into_today(|note| tasks::append(note, text))
    }

    fn task(&mut self, text: &str) -> Answer {
        let said = Said::new(&text.split_whitespace().collect::<Vec<_>>().join(" "), today());
        if said.text.is_empty() {
            return Err("There is nothing to do".into());
        }
        let text = said.markdown();
        self.write_into_today(|note| tasks::add(note, &text))
    }

    // Files

    fn relocate(&mut self, from: &Path, to: &Path) -> Answer {
        let change = self.vault.relocate(from, to).map_err(wrong)?;
        let _ = history::moved(&self.state, from, to);
        let links = change.texts().len();
        self.last = Some(change);
        let say = (links > 0).then(|| format!("Links in {} were updated", many(links, "note")));
        Ok(json!({ "path": to, "name": stem(to), "say": say }))
    }

    fn rename(&mut self, from: &Path, new: &str) -> Answer {
        let new = clean_name(new);
        if new.is_empty() {
            return Err("A name is needed".into());
        }
        let ext = from.extension().filter(|_| !self.vault.folders.iter().any(|f| f == from));
        let ext = ext.map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        self.relocate(from, &from.with_file_name(new + &ext))
    }

    fn trash(&mut self, path: &Path) -> Answer {
        self.last = Some(self.vault.trash(path).map_err(wrong)?);
        Ok(json!({ "say": format!("\"{}\" is in the trash", stem(path)) }))
    }

    fn undo(&mut self) -> Answer {
        let change = self.last.take().ok_or("There is nothing to take back")?;
        self.vault.undo(&change).map_err(wrong)?;
        if let Change::Move { from, to, .. } = &change {
            let _ = history::moved(&self.state, to, from);
        }
        Ok(json!({}))
    }

    /// Takes a picture or another file from outside into the folder.
    fn attach(&mut self, ask: &Ask) -> Answer {
        let bytes = std::fs::read(ask.path("file")).map_err(wrong)?;
        let dir = self.setup.attachments.as_deref().unwrap_or("Attachments");
        let dir = obsidian::folder(dir, &ask.path("note"));
        let path = self.vault.attach(&dir, ask.text("name"), &bytes).map_err(wrong)?;
        Ok(json!({ "path": path, "link": self.vault.mention(&path) }))
    }

    // Finding

    fn found(&self, all: Vec<Found>) -> Answer {
        let more = all.len() > MOST;
        let hit = |f: Found| {
            let note = &self.vault.notes[&f.path];
            let units = look::Units::new(&note.text);
            let line = |l: &Line| {
                let read = Snippet::new(&note.text, l).with_days(today());
                let inner = look::Units::new(&read.text);
                let marks = read.marks.iter().map(|m| [inner.of(m.start), inner.of(m.end)]);
                let marks: Vec<[i32; 2]> = marks.collect();
                let at = l.marks.first().map_or(l.start, |m| m.start);
                json!({ "text": read.text, "marks": marks, "at": units.of(at) })
            };
            let lines: Vec<Value> = f.lines.iter().take(3).map(line).collect();
            let folder = f.path.parent().unwrap_or(Path::new(""));
            json!({ "path": f.path, "name": note.name(), "folder": folder,
                "lines": lines, "count": f.count })
        };
        let hits: Vec<Value> = all.into_iter().take(MOST).map(hit).collect();
        Ok(json!({ "notes": hits, "more": more }))
    }

    fn search(&self, text: &str) -> Answer {
        let query = Query::parse(text, false)?;
        self.found(if query.is_empty() { Vec::new() } else { query.run(&self.vault, Sort::Best) })
    }

    fn tags(&self) -> Answer {
        let mut tags: Vec<(String, usize)> = self.vault.tags().into_iter().collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(json!({ "tags": tags }))
    }

    fn backlinks(&self, path: &Path) -> Answer {
        let from = |n: &crate::vault::Note| {
            let to =
                |l: &&md::Link| self.vault.resolve(&l.target, &n.path).as_deref() == Some(path);
            let links = n.info.links.iter().filter(|l| !l.target.is_empty()).filter(to);
            let marks: Vec<_> = links.map(|l| l.range.clone()).collect();
            (!marks.is_empty() && n.path != path).then(|| Found::new(n, marks))
        };
        self.found(self.vault.notes.values().filter_map(from).collect())
    }

    /// Notes whose names fit to what was typed, for links to them.
    fn names(&self, text: &str) -> Answer {
        let query = crate::fit::Query::new(text);
        let mut all: Vec<_> = (self.vault.notes.values())
            .filter_map(|n| Some((query.fit(&n.name())?.score, n)))
            .collect();
        all.sort_by_key(|(score, n)| (*score, std::cmp::Reverse(n.modified)));
        let all = all.into_iter().take(20);
        let names =
            all.map(|(_, n)| json!({ "name": n.name(), "link": self.vault.link_to(&n.path) }));
        Ok(json!({ "names": names.collect::<Vec<_>>() }))
    }

    /// Where something in a note leads that was tapped.
    fn thing(&self, ask: &Ask) -> Answer {
        let text = ask.text("text");
        let units = look::Units::new(text);
        let from = ask.path("path");
        Ok(match look::thing(text, units.byte(ask.number("at"))) {
            None | Some(Thing::Picture(Dest::Day(_) | Dest::Rule { .. } | Dest::Tag(_))) => {
                json!({})
            }
            Some(Thing::Box(line)) => json!({ "box": units.of(line) }),
            Some(Thing::Link(dest) | Thing::Picture(dest)) => self.lead(dest, &from, text),
        })
    }

    fn lead(&self, dest: Dest, from: &Path, own: &str) -> Value {
        match dest {
            Dest::Url(url) => json!({ "url": url }),
            Dest::Tag(tag) => json!({ "search": format!("tag:{}", tag.trim_start_matches('#')) }),
            Dest::Day(_) | Dest::Rule { .. } => json!({}),
            Dest::Note { target, heading } => match self.vault.resolve(&target, from) {
                Some(path) => {
                    let text = if path == from { own } else { &self.vault.notes[&path].text };
                    let units = look::Units::new(text);
                    let at = heading.and_then(|h| place(text, &h)).map(|b| units.of(b));
                    json!({ "path": path, "at": at })
                }
                None => match self.vault.resolve_file(&target, from) {
                    Some(file) => json!({ "file": self.vault.abs(&file) }),
                    None if is_attachment(&target) => json!({ "say": "This file is missing" }),
                    None => json!({ "missing": target }),
                },
            },
        }
    }

    /// The file of a picture, from the way it is written in a note.
    fn picture(&self, ask: &Ask) -> Answer {
        let from = ask.path("path");
        Ok(match look::thing(ask.text("text"), 0) {
            Some(Thing::Picture(Dest::Note { target, .. })) => {
                let file = self.vault.resolve_file(&target, &from);
                json!({ "file": file.map(|f| self.vault.abs(&f)) })
            }
            _ => json!({}),
        })
    }

    // Tasks

    fn tasks(&self, done: bool) -> Answer {
        let all = tasks::all(&self.vault, &self.templates(), |p| self.day_of(p));
        let today = today();
        let shown = all.iter().enumerate().filter(|(_, t)| t.done == done).map(|(i, _)| i);
        let task = |t: &Task| {
            let text = &self.vault.notes[&t.path].text;
            let day = t.due.map(|d| date::short(d, today));
            // How often it comes back is told apart from the rest.
            let mut words = t.text.clone();
            if let Some((rule, _)) = tasks::rule(&words) {
                words.replace_range(rule, "");
            }
            json!({
                "path": t.path,
                "note": stem(&t.path),
                "line": &text[t.line.clone()],
                "start": t.line.start,
                "at": look::Units::new(text).of(t.line.end),
                "text": outline::plain(&words),
                "day": day,
                "due": t.due,
                "late": t.due.is_some_and(|d| d < today),
                "repeats": tasks::rule_text(&text[t.line.clone()]),
                "done": t.done,
            })
        };
        let groups = tasks::groups(&all, shown, done, false, today).into_iter().map(|g| {
            let list: Vec<Value> = g.tasks.iter().take(MOST).map(|i| task(&all[*i])).collect();
            json!({ "title": g.title(), "late": g.part.is_some_and(|p| p.late()), "tasks": list })
        });
        Ok(json!({ "groups": groups.collect::<Vec<_>>() }))
    }

    /// Changes the line of a task, if it is still the one that was shown.
    fn change_task(
        &mut self,
        ask: &Ask,
        change: impl FnOnce(&str) -> Option<tasks::Changes>,
    ) -> Result<(), String> {
        self.vault.refresh().map_err(wrong)?;
        let (path, start, line) = (ask.path("path"), ask.number("start"), ask.text("line"));
        let before = self.vault.notes.get(&path).ok_or("This note is gone")?.text.clone();
        if before.get(start..start + line.len()) != Some(line) {
            return Err("The note changed a moment ago. Try again".into());
        }
        let Some(changes) = change(line) else { return Ok(()) };
        let mut after = before.clone();
        after.replace_range(start..start + line.len(), &tasks::apply(line, &changes));
        self.rewrite(Text { path, before, after })
    }

    fn tick(&mut self, ask: &Ask) -> Answer {
        let how = Ticking { today: today(), dated: self.setup.dated_tasks };
        let mut next = None;
        self.change_task(ask, |line| {
            let (changes, day) = tasks::toggle(line, ask.on("done"), how)?;
            next = day;
            Some(changes)
        })?;
        let say = next.map(|d| format!("Comes back: {}", date::short(d, how.today)));
        Ok(json!({ "say": say }))
    }

    fn due(&mut self, ask: &Ask) -> Answer {
        let day = NaiveDate::parse_from_str(ask.text("day"), "%Y-%m-%d").ok();
        self.change_task(ask, |line| tasks::set_due(line, day).map(|c| vec![c]))?;
        Ok(json!({}))
    }

    // Older versions

    fn versions(&self, path: &Path) -> Answer {
        let now = Local::now();
        let all = history::versions(&self.state, path).into_iter();
        let all = all.map(|v| json!({ "when": history::when(v.time, now), "file": v.file }));
        Ok(json!({ "versions": all.collect::<Vec<_>>() }))
    }

    // Syncing

    fn status(&self) -> Value {
        let link = self.syncing.as_ref().map(|s| s.link.address.clone());
        let status = self.syncing.as_ref().map(Syncing::status).unwrap_or_default();
        let news = self.syncing.as_ref().and_then(Syncing::news);
        let (state, text) = match (&link, &status.state) {
            (None, _) => ("off", "Not connected".to_owned()),
            (_, State::Looking) => ("busy", "Comparing".to_owned()),
            (_, State::Busy(done, all)) => ("busy", format!("{done} of {all}")),
            (_, State::Done) => ("done", "Up to date".to_owned()),
            (_, State::Trouble(why)) => ("trouble", why.clone()),
            (_, State::Elsewhere) => ("busy", "Finishing the last changes".to_owned()),
        };
        let changed = news.as_ref().is_some_and(News::anything);
        let ask = status.ask.as_ref().map(|q| {
            let gone = matches!(q, Question::Gone { .. });
            json!({ "text": sync::explained(q), "gone": gone })
        });
        json!({
            "address": link,
            "state": state,
            "text": text,
            "ask": ask,
            "changed": changed,
            "say": news.as_ref().and_then(told),
            "problems": status.problems,
            "dated": self.setup.dated_tasks,
            "notes": self.vault.notes.len(),
        })
    }

    fn disconnect(&mut self) -> Answer {
        self.syncing = None;
        Link::forget(&self.state).map_err(wrong)?;
        Ok(self.status())
    }
}

/// Where a heading or a named block is.
fn place(text: &str, heading: &str) -> Option<usize> {
    if let Some(id) = heading.strip_prefix('^') {
        let sign = format!(" ^{id}");
        let mut at = 0;
        return text.split_inclusive('\n').find_map(|line| {
            let start = at;
            at += line.len();
            line.trim_end().ends_with(&sign).then_some(start)
        });
    }
    let last = heading.rsplit('#').next().unwrap_or(heading);
    md::analyze(text).headings.iter().find(|h| same_heading(&h.text, last)).map(|h| h.offset)
}

#[cfg(test)]
mod tests;
