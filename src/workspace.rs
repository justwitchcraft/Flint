//! Open notes, the tabs that show them and the panes that hold the tabs.

use crate::app::App;
use crate::cmd::Cmd;
use crate::edit::blocks::Role;
use crate::edit::{Doc, Look, Place, View};
use crate::graph::Options;
use crate::history;
use crate::merge::merge;
use crate::moves::follow;
use crate::pdf::is_pdf;
use crate::search::Sort;
use crate::ui::bookmarks::Bookmark;
use crate::ui::files::{Order, Tree};
use crate::ui::paper::Reader;
use crate::ui::search::Search;
use crate::ui::tags::Tags;
use crate::vault::{Vault, alone, name, stem};
use chrono::{DateTime, Utc};
use eframe::egui::Id;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Edits are saved once typing pauses for this long.
const PAUSE: Duration = Duration::from_millis(700);
/// Without a pause they are saved after this long anyway.
const LONGEST: Duration = Duration::from_secs(5);
/// Notes that stay in memory with their undo history after their last tab was closed.
const KEPT: usize = 40;
/// Panes narrower than this are of no use, so no more are added.
const MOST_PANES: usize = 4;
/// Files of which it is remembered how far they were read.
const BOOKS: usize = 200;

/// What a tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Page {
    /// Recent notes and a few commands, for new tabs.
    Start,
    Note(PathBuf),
    /// A PDF file.
    Pdf(PathBuf),
    Graph,
    Tasks,
}

impl Page {
    pub fn note(&self) -> Option<&Path> {
        match self {
            Page::Note(p) => Some(p),
            _ => None,
        }
    }

    pub fn pdf(&self) -> Option<&Path> {
        match self {
            Page::Pdf(p) => Some(p),
            _ => None,
        }
    }

    /// The file that is shown.
    pub fn path(&self) -> Option<&Path> {
        self.note().or(self.pdf())
    }

    pub fn name(&self) -> String {
        match self {
            Page::Start => "New tab".into(),
            Page::Note(p) => stem(p),
            Page::Pdf(p) => name(p),
            Page::Graph => "Graph".into(),
            Page::Tasks => "Tasks".into(),
        }
    }
}

/// Where a page opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum To {
    /// The current tab, which keeps what it showed in its history.
    Here,
    /// A tab that already shows the page, or else the current one.
    Reuse,
    /// A new tab, unless one already shows the page.
    NewTab,
    /// A new tab in the pane to the right.
    Side,
}

impl To {
    /// Clicks with Ctrl open a new tab.
    pub fn click(new_tab: bool) -> Self {
        if new_tab { To::NewTab } else { To::Reuse }
    }
}

/// A note that is open in any number of tabs.
pub struct File {
    pub doc: Doc,
    /// Text as last read from or written to disk.
    saved: String,
    /// Version of the text that is known to equal `saved`.
    clean: u64,
    /// Time of the first and the last edit that still has to be saved.
    edited: Option<(Instant, Instant)>,
    /// Grows with every use, to find the notes that were not used for the longest time.
    used: u64,
    /// The file was missing when the folder was read last.
    missing: bool,
    /// Numbers about the text and the version they belong to.
    counts: (u64, String),
}

impl File {
    fn new(text: String) -> Self {
        let doc = Doc::new(text.clone());
        let (clean, counts) = (doc.version(), (u64::MAX, String::new()));
        Self { clean, doc, saved: text, edited: None, used: 0, missing: false, counts }
    }

    /// Numbers of words and tasks.
    pub fn counts(&mut self) -> &str {
        let version = self.doc.version();
        if self.counts.0 != version {
            self.counts = (version, counts(&self.doc));
        }
        &self.counts.1
    }

    pub fn dirty(&self) -> bool {
        self.doc.version() != self.clean && self.doc.text() != self.saved
    }

    /// Has to be called after every edit, so that it gets saved.
    pub fn touch(&mut self) {
        let now = Instant::now();
        self.edited = Some((self.edited.map_or(now, |e| e.0), now));
    }

    /// The file was not there when the folder was read last.
    pub fn missing(&self) -> bool {
        self.missing
    }

    fn due(&self) -> bool {
        self.edited.is_some_and(|(a, b)| b.elapsed() >= PAUSE || a.elapsed() >= LONGEST)
    }
}

fn counts(doc: &Doc) -> String {
    let written = |w: &&str| w.contains(char::is_alphanumeric);
    let words = doc.text().split_whitespace().filter(written).count();
    let words = format!("{words} word{}", if words == 1 { "" } else { "s" });
    let (mut tasks, mut done) = (0, 0);
    for l in &doc.model().lines {
        if let Role::Item(m) = l.role
            && m.task.is_some()
        {
            tasks += 1;
            done += usize::from(m.done());
        }
    }
    if tasks == 0 { words } else { format!("{done} of {tasks} tasks done   {words}") }
}

/// A page and where it was scrolled to.
#[derive(Clone)]
struct Past {
    page: Page,
    place: Place,
}

pub struct Tab {
    pub id: u64,
    pub page: Page,
    pub look: Look,
    pub view: View,
    /// The place in a PDF, instead of a view of a note.
    pub reader: Reader,
    pub pinned: bool,
    /// The title while it is being edited.
    pub title: Option<String>,
    back: Vec<Past>,
    forward: Vec<Past>,
}

impl Tab {
    pub fn has_history(&self, back: bool) -> bool {
        !if back { &self.back } else { &self.forward }.is_empty()
    }
}

#[derive(Default)]
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Width compared to the other panes.
    pub share: f32,
}

impl Pane {
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
}

/// A closed tab that can be opened again.
struct Closed {
    tab: SavedTab,
    back: Vec<Past>,
    forward: Vec<Past>,
    pane: usize,
    at: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedTab {
    page: Page,
    look: Look,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    place: Place,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedPane {
    tabs: Vec<SavedTab>,
    active: usize,
    share: f32,
}

/// What is open in a vault, to go on where the user left off.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    panes: Vec<SavedPane>,
    focus: usize,
    recent: Vec<PathBuf>,
    expanded: Vec<PathBuf>,
    places: Vec<(PathBuf, Place)>,
    searches: Vec<String>,
    sort: Sort,
    order: Order,
    notes_only: bool,
    tags: Vec<String>,
    tags_by_notes: bool,
    trashed: Vec<(PathBuf, PathBuf, DateTime<Utc>)>,
    used: Vec<Cmd>,
    /// Nothing means that the ones made in Obsidian were not looked at yet.
    bookmarks: Option<Vec<Bookmark>>,
    graph: Options,
}

/// State of the workspace that the interface does not need to know about.
#[derive(Default)]
pub struct Memory {
    closed: Vec<Closed>,
    places: std::collections::HashMap<PathBuf, Place>,
    counter: u64,
    /// The active tab that was scrolled into view last.
    pub scroll_to: Option<u64>,
    /// The session changed at this time and was not written yet.
    changed: Option<Instant>,
}

impl App {
    pub fn tab(&self) -> Option<&Tab> {
        self.panes.get(self.focus)?.tab()
    }

    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        let pane = self.panes.get_mut(self.focus)?;
        pane.tabs.get_mut(pane.active)
    }

    /// Path of the note in front.
    pub fn current(&self) -> Option<&Path> {
        self.tab()?.page.note()
    }

    pub fn on_page(&self, page: &Page) -> bool {
        self.tab().is_some_and(|t| t.page == *page)
    }

    /// The tab in front together with its note.
    pub fn front(&mut self) -> Option<(&mut Tab, &mut File)> {
        let pane = self.panes.get_mut(self.focus)?;
        let tab = pane.tabs.get_mut(pane.active)?;
        let file = self.files.get_mut(tab.page.note()?)?;
        Some((tab, file))
    }

    fn number(&mut self) -> u64 {
        self.memory.counter += 1;
        self.memory.counter
    }

    /// Reads a note into memory. Returns false if there is no such note.
    fn load(&mut self, path: &Path) -> bool {
        let used = self.number();
        if !self.files.contains_key(path) {
            let Some(n) = self.vault.as_ref().and_then(|v| v.notes.get(path)) else { return false };
            self.files.insert(path.to_owned(), File::new(n.text.clone()));
        }
        if let Some(f) = self.files.get_mut(path) {
            f.used = used;
        }
        true
    }

    /// A view of a page, at the given place or where the note was left the last time.
    fn fresh_view(&mut self, page: &Page, place: Option<&Place>) -> View {
        let id = Id::unique(("view", self.number()));
        let Some((path, file)) = page.note().and_then(|p| Some((p, self.files.get(p)?))) else {
            return View::new(id, &Doc::default());
        };
        let mut view = View::new(id, &file.doc);
        match place.or(self.memory.places.get(path)) {
            Some(p) => view.restore(&file.doc, p),
            None => view.fold_marked(&file.doc),
        }
        view
    }

    fn fresh_reader(&self, page: &Page, place: Option<&Place>) -> Reader {
        let place = place.or_else(|| self.memory.places.get(page.pdf()?));
        Reader::new(place.map(Place::page).unwrap_or_default())
    }

    fn fresh_tab(&mut self, page: Page, look: Look, place: Option<&Place>) -> Tab {
        let (id, view) = (self.number(), self.fresh_view(&page, place));
        let reader = self.fresh_reader(&page, place);
        let (back, forward) = Default::default();
        Tab { id, page, look, view, reader, pinned: false, title: None, back, forward }
    }

    /// Makes sure that a page can be shown. Notes and files may be gone.
    fn ready(&mut self, page: &Page) -> bool {
        match page {
            Page::Note(path) => self.load(path),
            Page::Pdf(path) => self.vault.as_ref().is_some_and(|v| v.abs(path).is_file()),
            _ => true,
        }
    }

    /// Shows a page. Returns false if it is a note or a file that does not exist.
    pub fn open(&mut self, page: Page, to: To) -> bool {
        if !self.ready(&page) {
            return false;
        }
        if let Page::Note(path) = &page {
            self.used(path);
        }
        if to == To::Side {
            // The new view starts at the same place as the current one.
            self.leave(self.focus);
            self.focus = self.side();
        }
        self.focus_editor = true;
        self.dock.leave();
        self.remember();
        let look = self.tab().map_or(self.config.look, |t| t.look);
        let pane = &mut self.panes[self.focus];
        let known = pane.tabs.iter().position(|t| t.page == page);
        if let Some(i) = known.filter(|i| to != To::Here || *i == pane.active) {
            pane.active = i;
            return true;
        }
        let stay = matches!(to, To::Here | To::Reuse);
        // Empty tabs are there to be filled, pinned ones keep what they show.
        if pane.tab().is_some_and(|t| t.page == Page::Start || stay && !t.pinned) {
            let past = self.leave(self.focus);
            let (view, reader) = (self.fresh_view(&page, None), self.fresh_reader(&page, None));
            let Some(tab) = self.tab_mut() else { return false };
            tab.back.extend(past.filter(|p| p.page != Page::Start));
            tab.forward.clear();
            (tab.page, tab.view, tab.reader, tab.title) = (page, view, reader, None);
        } else {
            let tab = self.fresh_tab(page, look, None);
            let pane = &mut self.panes[self.focus];
            pane.active = (pane.active + 1).min(pane.tabs.len());
            pane.tabs.insert(pane.active, tab);
        }
        self.forget_old();
        true
    }

    /// Moves a note to the front of the recent ones and shows it in the file tree.
    fn used(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(60);
        for dir in path.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()) {
            self.expanded.insert(dir.to_owned());
        }
    }

    /// Remembers where the active tab of a pane is, before it shows something else.
    fn leave(&mut self, pane: usize) -> Option<Past> {
        let pane = &mut self.panes[pane];
        let tab = pane.tabs.get_mut(pane.active)?;
        let page = tab.page.clone();
        let mut place = Place::default();
        if let Some(path) = page.note().map(Path::to_owned) {
            if let Some(f) = self.files.get(&path) {
                place = tab.view.place(&f.doc);
                self.memory.places.insert(path.clone(), place.clone());
            }
            self.save(&path);
        } else if let Some(path) = page.pdf() {
            place = Place::on_page(tab.reader.place);
            self.memory.places.insert(path.to_owned(), place.clone());
        }
        Some(Past { page, place })
    }

    /// Lets the way back lead to the place that is shown now.
    pub fn step_from(&mut self) {
        let past = self.leave(self.focus);
        if let Some(tab) = self.tab_mut() {
            tab.back.extend(past);
            tab.forward.clear();
        }
    }

    /// The pane to the right of the current one, which is added if necessary.
    fn side(&mut self) -> usize {
        if self.focus + 1 == self.panes.len() && self.panes.len() < MOST_PANES {
            let share = self.panes[self.focus].share / 2.0;
            self.panes[self.focus].share = share;
            self.panes.push(Pane { share, ..Default::default() });
        }
        (self.focus + 1).min(self.panes.len() - 1)
    }

    pub fn travel(&mut self, back: bool) {
        loop {
            let Some(tab) = self.tab_mut() else { return };
            let from = if back { &mut tab.back } else { &mut tab.forward };
            let Some(past) = from.pop() else { return };
            if !self.ready(&past.page) {
                continue;
            }
            let here = self.leave(self.focus);
            let view = self.fresh_view(&past.page, Some(&past.place));
            let reader = self.fresh_reader(&past.page, Some(&past.place));
            if let Some(p) = past.page.note() {
                self.used(p);
            }
            let Some(tab) = self.tab_mut() else { return };
            if back { &mut tab.forward } else { &mut tab.back }.extend(here);
            (tab.page, tab.view, tab.reader, tab.title) = (past.page, view, reader, None);
            self.focus_editor = true;
            return self.remember();
        }
    }

    pub fn close_tab(&mut self, pane: usize, i: usize) {
        let Some(tab) = self.panes.get(pane).and_then(|p| p.tabs.get(i)) else { return };
        if let Some(path) = tab.page.note().map(Path::to_owned)
            && !self.save(&path)
        {
            return;
        }
        let active = std::mem::replace(&mut self.panes[pane].active, i);
        let past = self.leave(pane);
        self.panes[pane].active = active;
        let Tab { page, look, pinned, back, forward, .. } = self.panes[pane].tabs.remove(i);
        if page != Page::Start {
            let place = past.map(|p| p.place).unwrap_or_default();
            let tab = SavedTab { page, look, pinned, place };
            self.memory.closed.push(Closed { tab, back, forward, pane, at: i });
            if self.memory.closed.len() > 40 {
                self.memory.closed.remove(0);
            }
        }
        self.closed_at(pane, i);
    }

    /// Settles what is in front after a tab was taken out of a pane.
    fn closed_at(&mut self, pane: usize, i: usize) {
        let p = &mut self.panes[pane];
        if p.active > i || p.active >= p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        if p.tabs.is_empty() && self.panes.len() > 1 {
            let share = self.panes.remove(pane).share;
            self.panes[pane.saturating_sub(1)].share += share;
            if self.focus > pane || self.focus == self.panes.len() {
                self.focus -= 1;
            }
        }
        self.focus_editor = true;
        self.remember();
    }

    pub fn close_others(&mut self, pane: usize, i: usize) {
        let keep = self.panes[pane].tabs.get(i).map(|t| t.id);
        for k in (0..self.panes[pane].tabs.len()).rev() {
            let t = &self.panes[pane].tabs[k];
            if Some(t.id) != keep && !t.pinned {
                self.close_tab(pane, k);
            }
        }
        let tabs = &self.panes[pane].tabs;
        self.panes[pane].active = tabs.iter().position(|t| Some(t.id) == keep).unwrap_or(0);
    }

    pub fn reopen_tab(&mut self) {
        while let Some(c) = self.memory.closed.pop() {
            if !self.ready(&c.tab.page) {
                continue;
            }
            let mut tab = self.fresh_tab(c.tab.page, c.tab.look, Some(&c.tab.place));
            (tab.back, tab.forward, tab.pinned) = (c.back, c.forward, c.tab.pinned);
            self.focus = c.pane.min(self.panes.len() - 1);
            let pane = &mut self.panes[self.focus];
            pane.active = c.at.min(pane.tabs.len());
            pane.tabs.insert(pane.active, tab);
            self.focus_editor = true;
            return self.remember();
        }
    }

    pub fn step_tab(&mut self, back: bool) {
        let pane = &mut self.panes[self.focus];
        let n = pane.tabs.len().max(1);
        pane.active = (pane.active + if back { n - 1 } else { 1 }) % n;
        self.focus_editor = true;
    }

    /// Moves a tab within its pane or to another one.
    pub fn move_tab(&mut self, from: (usize, usize), to: (usize, usize)) {
        if self.panes.get(from.0).is_none_or(|p| from.1 >= p.tabs.len()) || from == to {
            return;
        }
        let tab = self.panes[from.0].tabs.remove(from.1);
        let mut at = to.1;
        if from.0 == to.0 && from.1 < to.1 {
            at -= 1;
        }
        let pane = &mut self.panes[to.0];
        pane.active = at.min(pane.tabs.len());
        pane.tabs.insert(pane.active, tab);
        self.focus = to.0;
        if from.0 != to.0 {
            self.closed_at(from.0, from.1);
        }
        self.focus_editor = true;
        self.remember();
    }

    /// Moves a tab into a new pane to the right of pane `at`.
    pub fn split_tab(&mut self, from: (usize, usize), at: usize) {
        let alone = self.panes[from.0].tabs.len() < 2 && from.0 == at;
        if self.panes.len() >= MOST_PANES || alone {
            return;
        }
        let share = self.panes[at].share / 2.0;
        self.panes[at].share = share;
        self.panes.insert(at + 1, Pane { share, ..Default::default() });
        let from = (if from.0 > at { from.0 + 1 } else { from.0 }, from.1);
        self.move_tab(from, (at + 1, 0));
    }

    // Files

    /// Writes a note if needed. Returns false if its text could not be saved.
    pub fn save(&mut self, path: &Path) -> bool {
        // Syncing must not change the file from here on, and may have given it another name.
        let mut renamed = alone();
        let path = &self.follow_sync(&mut renamed, path);
        let (Some(file), Some(vault)) = (self.files.get_mut(path), self.vault.as_mut()) else {
            return true;
        };
        if !file.dirty() {
            file.edited = None;
            return true;
        }
        let mut note = None;
        // Another program may have changed the file, and this must not get lost.
        let disk = match std::fs::read(vault.abs(path)) {
            Ok(disk) => disk,
            Err(e) if e.kind() == ErrorKind::NotFound => file.saved.clone().into_bytes(),
            Err(e) => {
                file.touch(); // Try again after the usual delay.
                self.say(format!("Not saved, the file cannot be read: {e}"));
                return false;
            }
        };
        if disk != file.saved.as_bytes() && disk != file.doc.text().as_bytes() {
            let text = std::str::from_utf8(&disk).ok();
            if let Some(joined) = text.and_then(|t| merge(&file.saved, file.doc.text(), t)) {
                file.doc.replace(&joined, self.now);
            } else {
                let dir = path.parent().unwrap_or(Path::new("")).to_owned();
                let name = format!("{} (other version)", stem(path));
                let kept = match text {
                    Some(text) => vault.create(&dir, &name, text),
                    None => vault.attach(&dir, &(name + ".md"), &disk),
                };
                match kept {
                    Ok(p) => {
                        let name = stem(&p);
                        let what = "The file changed on disk. That version is in";
                        note = Some(format!("{what} \"{name}\""));
                    }
                    Err(e) => {
                        file.touch();
                        self.say(format!("Not saved, the file changed on disk: {e}"));
                        return false;
                    }
                }
            }
        }
        let aliases = |v: &Vault| v.notes.get(path).map(|n| n.info.aliases.clone());
        let names = aliases(vault);
        let written = vault.notes.get(path).and_then(|n| n.modified);
        let result = vault.save(path, file.doc.text());
        // What other notes say about this one stays the same unless it gets other names.
        if names.is_some() && names == aliases(vault) {
            self.links.keep(path, self.revision);
            self.web.keep(vault, path, self.revision);
        }
        let mut before = None;
        if result.is_ok() {
            before = Some(std::mem::replace(&mut file.saved, file.doc.text().to_owned()));
            file.clean = file.doc.version();
            file.edited = None;
        } else {
            file.touch(); // Try again after the usual delay.
        }
        self.revision += 1;
        if let (Some(text), Some(time)) = (before, written) {
            self.keep_version(path, &text, time.into(), false);
        }
        if let Some(note) = note {
            self.say(note);
        }
        self.check("Could not save", result).is_some()
    }

    pub fn save_all(&mut self) -> bool {
        // Names may change while this goes on, so look whether all of them were found.
        for _ in 0..3 {
            let dirty = self.files.iter().filter(|(_, f)| f.dirty() || f.edited.is_some());
            let paths: Vec<PathBuf> = dirty.map(|(p, _)| p.clone()).collect();
            // Try every note, even after one fails.
            if paths.iter().filter(|p| !self.save(p)).count() > 0 {
                return false;
            }
            if paths.is_empty() {
                break;
            }
        }
        true
    }

    /// Saves what is due. Returns how long to wait until something may be due again.
    pub fn save_due(&mut self) -> Option<Duration> {
        let due: Vec<_> = self.files.iter().filter(|f| f.1.due()).map(|f| f.0.clone()).collect();
        for path in due {
            self.save(&path);
        }
        if self.memory.changed.is_some_and(|t| t.elapsed() >= Duration::from_secs(2)) {
            self.write_session();
        }
        self.files.values().any(|f| f.edited.is_some()).then_some(PAUSE)
    }

    /// Brings open notes in line with the index. Unsaved text is left alone.
    pub fn reload(&mut self) {
        let Some(vault) = &self.vault else { return };
        let (mut gone, mut before) = (Vec::new(), Vec::new());
        for (path, f) in &mut self.files {
            match vault.notes.get(path) {
                Some(n) if !f.dirty() && n.text != f.saved => {
                    f.doc.replace(&n.text, self.now);
                    before.push((path.clone(), std::mem::replace(&mut f.saved, n.text.clone())));
                    f.clean = f.doc.version();
                }
                None if f.missing && !f.dirty() => gone.push(path.clone()),
                _ => {}
            }
            // Programs that sync folders may replace a file in two steps, so look twice.
            f.missing = !vault.notes.contains_key(path);
        }
        for path in gone {
            self.forget(&path);
        }
        for (path, text) in before {
            self.keep_version(&path, &text, Utc::now(), true);
        }
    }

    /// Closes everything that belongs to a note or folder that is gone.
    pub fn forget(&mut self, path: &Path) {
        self.files.retain(|p, _| !p.starts_with(path));
        self.recent.retain(|p| !p.starts_with(path));
        for pane in (0..self.panes.len()).rev() {
            for i in (0..self.panes[pane].tabs.len()).rev() {
                let Some(p) = self.panes[pane].tabs[i].page.path() else { continue };
                if p.starts_with(path) {
                    self.panes[pane].tabs.remove(i);
                    let before = self.panes.len();
                    self.closed_at(pane, i);
                    if self.panes.len() != before {
                        break;
                    }
                }
            }
        }
    }

    /// Follows a note or folder that was moved.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        if let Some(state) = self.state_dir() {
            let _ = history::moved(&state, from, to);
        }
        let fix = |p: &mut PathBuf| *p = follow(p, from, to);
        let page = |p: &mut Page| {
            if let Page::Note(p) | Page::Pdf(p) = p {
                fix(p);
            }
        };
        for t in self.panes.iter_mut().flat_map(|p| &mut p.tabs) {
            page(&mut t.page);
            t.back.iter_mut().chain(&mut t.forward).for_each(|p| page(&mut p.page));
        }
        for c in &mut self.memory.closed {
            page(&mut c.tab.page);
            c.back.iter_mut().chain(&mut c.forward).for_each(|p| page(&mut p.page));
        }
        self.recent.iter_mut().for_each(fix);
        self.bookmarks.iter_mut().filter_map(Bookmark::path_mut).for_each(fix);
        let fixed = |mut p: PathBuf| {
            fix(&mut p);
            p
        };
        let files = std::mem::take(&mut self.files);
        self.files = files.into_iter().map(|(p, f)| (fixed(p), f)).collect();
        let places = std::mem::take(&mut self.memory.places);
        self.memory.places = places.into_iter().map(|(p, x)| (fixed(p), x)).collect();
        self.expanded = self.expanded.drain().map(fixed).collect();
    }

    /// Lets go of notes that have not been shown for long.
    fn forget_old(&mut self) {
        if self.files.len() <= KEPT {
            return;
        }
        let shown = |p: &Path| {
            self.panes.iter().flat_map(|x| &x.tabs).any(|t| t.page.note().is_some_and(|n| n == p))
        };
        let old = self.files.iter().filter(|(p, f)| !f.dirty() && !shown(p));
        if let Some(path) = old.min_by_key(|(_, f)| f.used).map(|(p, _)| p.clone()) {
            self.files.remove(&path);
        }
    }

    // Sessions

    /// Notes that the session changed. It is written a moment later.
    pub fn remember(&mut self) {
        self.memory.changed.get_or_insert_with(Instant::now);
    }

    fn session_file(&self) -> Option<PathBuf> {
        // A note that was opened alone leaves everything else as it was.
        let known = self.vault.as_ref().is_some_and(|v| !v.alone);
        Some(self.state_dir().filter(|_| known)?.join("session.json"))
    }

    pub fn write_session(&mut self) {
        self.memory.changed = None;
        let Some(path) = self.session_file() else { return };
        let mut panes = Vec::new();
        for pane in &mut self.panes {
            let mut tabs = Vec::new();
            for t in &mut pane.tabs {
                let file = t.page.note().and_then(|p| self.files.get(p));
                let place = match file {
                    Some(f) => t.view.place(&f.doc),
                    None => Place::on_page(t.reader.place),
                };
                if let Some(p) = t.page.path() {
                    self.memory.places.insert(p.to_owned(), place.clone());
                }
                tabs.push(SavedTab { page: t.page.clone(), look: t.look, pinned: t.pinned, place });
            }
            panes.push(SavedPane { tabs, active: pane.active, share: pane.share });
        }
        // Only the places of recent notes are worth keeping, but books take longer to read.
        let place = |p: &PathBuf| Some((p.clone(), self.memory.places.get(p)?.clone()));
        let books = self.memory.places.keys().filter(|p| is_pdf(p)).take(BOOKS);
        let session = Session {
            panes,
            focus: self.focus,
            places: self.recent.iter().chain(books).filter_map(place).collect(),
            recent: self.recent.clone(),
            expanded: self.expanded.iter().cloned().collect(),
            searches: self.search.history.clone(),
            sort: self.search.sort,
            order: self.tree.order,
            notes_only: self.tree.notes_only,
            tags: self.tags.open.iter().cloned().collect(),
            tags_by_notes: self.tags.by_notes,
            trashed: self.trashed.clone(),
            used: self.used.clone(),
            bookmarks: Some(self.bookmarks.clone()),
            graph: self.graph.options.clone(),
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| crate::vault::write_atomic(&path, &serde_json::to_string(&session)?));
        self.check("Could not remember the open tabs", written);
    }

    /// Opens what was open the last time. Returns false if nothing is known about it.
    pub fn read_session(&mut self) -> bool {
        let text = self.session_file().and_then(|p| std::fs::read(p).ok());
        let Some(s) = text.and_then(|t| serde_json::from_slice::<Session>(&t).ok()) else {
            return false;
        };
        self.memory.places = s.places.into_iter().collect();
        self.recent = s.recent;
        self.expanded = s.expanded.into_iter().collect();
        (self.search.history, self.search.sort) = (s.searches, s.sort);
        (self.tree.order, self.tree.notes_only) = (s.order, s.notes_only);
        (self.tags.open, self.tags.by_notes) = (s.tags.into_iter().collect(), s.tags_by_notes);
        (self.trashed, self.used) = (s.trashed, s.used);
        self.bookmarks = s.bookmarks.unwrap_or_else(|| self.setup.bookmarks.clone());
        self.graph.options = s.graph;
        let mut panes = Vec::new();
        for (k, saved) in s.panes.into_iter().enumerate() {
            let mut pane = Pane { share: saved.share.clamp(0.05, 1.0), ..Default::default() };
            for (i, t) in saved.tabs.into_iter().enumerate() {
                if !self.ready(&t.page) {
                    continue;
                }
                if i <= saved.active {
                    pane.active = pane.tabs.len();
                }
                let mut tab = self.fresh_tab(t.page, t.look, Some(&t.place));
                tab.pinned = t.pinned;
                pane.tabs.push(tab);
            }
            if !pane.tabs.is_empty() {
                if k <= s.focus {
                    self.focus = panes.len();
                }
                panes.push(pane);
            }
        }
        if panes.is_empty() {
            self.focus = 0;
            return true;
        }
        self.panes = panes;
        true
    }

    /// Forgets everything that belongs to the vault that was open.
    pub fn clear_workspace(&mut self) {
        self.files.clear();
        self.panes = vec![Pane { share: 1.0, ..Default::default() }];
        self.focus = 0;
        self.recent.clear();
        self.expanded.clear();
        self.tree = Tree::default();
        self.tags = Tags::default();
        self.search = Search::default();
        self.changes.clear();
        self.trashed.clear();
        self.bookmarks = self.setup.bookmarks.clone();
        self.memory = Memory { counter: self.memory.counter, ..Default::default() };
    }
}
