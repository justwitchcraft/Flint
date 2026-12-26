//! Application state: tabs, saving, commands and navigation. Drawing lives in `ui.rs`.

use crate::config::{Config, Mode};
use crate::editor;
use crate::graph::Graph;
use crate::md;
use crate::render::{Action, Block, Dest, Images, is_attachment};
use crate::theme::{self, Palette};
use crate::vault::{Hit, Vault};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SAVE_DELAY: Duration = Duration::from_millis(700);
const RESCAN: Duration = Duration::from_secs(2);

/// An open note and its editing buffer.
pub struct Tab {
    pub path: PathBuf,
    pub text: String,
    /// Text as last read from or written to disk.
    pub saved: String,
    pub edited: Option<Instant>,
    pub id: egui::Id,
    /// Parsed blocks and the text they came from.
    pub parsed: (String, Vec<Block>),
}

impl Tab {
    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Files,
    Search,
    Tags,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Overlay {
    Switcher,
    Commands,
    Templates,
    Rename(PathBuf),
    NewFolder(PathBuf),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    NewNote,
    QuickOpen,
    Palette,
    Search,
    Daily,
    Graph,
    ToggleMode,
    Split,
    Save,
    Rename,
    Trash,
    CloseTab,
    NextTab,
    Back,
    Forward,
    Bold,
    Italic,
    Highlight,
    Link,
    Task,
    Template,
    LeftPanel,
    RightPanel,
    Theme,
    Settings,
    OpenVault,
}

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const ALT: Modifiers = Modifiers::ALT;

type Shortcut = Option<(Modifiers, Key)>;

/// Every command with its label and shortcut. The palette and key handling both use this table.
pub const COMMANDS: &[(Cmd, &str, Shortcut)] = &[
    (Cmd::NewNote, "New note", Some((CTRL, Key::N))),
    (Cmd::QuickOpen, "Open note", Some((CTRL, Key::O))),
    (Cmd::Palette, "Show all commands", Some((CTRL, Key::P))),
    (Cmd::Search, "Search in all notes", Some((CTRL_SHIFT, Key::F))),
    (Cmd::Daily, "Open today's note", Some((CTRL, Key::D))),
    (Cmd::Graph, "Open graph", Some((CTRL, Key::G))),
    (Cmd::ToggleMode, "Switch between reading and editing", Some((CTRL, Key::E))),
    (Cmd::Split, "Edit and preview side by side", Some((CTRL, Key::Backslash))),
    (Cmd::Save, "Save now", Some((CTRL, Key::S))),
    (Cmd::Rename, "Rename or move note", Some((Modifiers::NONE, Key::F2))),
    (Cmd::Trash, "Move note to trash", None),
    (Cmd::CloseTab, "Close tab", Some((CTRL, Key::W))),
    (Cmd::NextTab, "Next tab", Some((Modifiers::CTRL, Key::Tab))),
    (Cmd::Back, "Go back", Some((ALT, Key::ArrowLeft))),
    (Cmd::Forward, "Go forward", Some((ALT, Key::ArrowRight))),
    (Cmd::Bold, "Bold", Some((CTRL, Key::B))),
    (Cmd::Italic, "Italic", Some((CTRL, Key::I))),
    (Cmd::Highlight, "Highlight", Some((CTRL_SHIFT, Key::H))),
    (Cmd::Link, "Insert link", Some((CTRL, Key::K))),
    (Cmd::Task, "Create or toggle task", Some((CTRL, Key::L))),
    (Cmd::Template, "Insert template", Some((CTRL, Key::T))),
    (Cmd::LeftPanel, "Toggle left panel", Some((CTRL_SHIFT, Key::L))),
    (Cmd::RightPanel, "Toggle right panel", Some((CTRL_SHIFT, Key::R))),
    (Cmd::Theme, "Switch light and dark theme", None),
    (Cmd::Settings, "Settings", Some((CTRL, Key::Comma))),
    (Cmd::OpenVault, "Open another folder", None),
];

pub fn shortcut_text(cmd: Cmd) -> String {
    let found = COMMANDS.iter().find(|c| c.0 == cmd).and_then(|c| c.2);
    found.map_or(String::new(), |(m, k)| {
        let mut parts = Vec::new();
        if m.command || m.ctrl {
            parts.push("Ctrl");
        }
        if m.alt {
            parts.push("Alt");
        }
        if m.shift {
            parts.push("Shift");
        }
        parts.push(match k {
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::Backslash => "\\",
            Key::Comma => ",",
            k => k.name(),
        });
        parts.join("+")
    })
}

pub struct App {
    pub config: Config,
    config_path: Option<PathBuf>,
    pub palette: Palette,
    pub vault: Option<Vault>,
    /// Increases whenever the index changes, to invalidate derived views.
    pub revision: u64,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub show_graph: bool,
    pub graph: Graph,
    pub images: Images,
    pub side: Side,
    pub expanded: HashSet<PathBuf>,
    pub search: String,
    /// Results and the query and revision they were computed for.
    pub hits: (String, u64, Vec<Hit>),
    pub backlinks: (Option<PathBuf>, u64, Vec<Hit>),
    pub overlay: Option<Overlay>,
    pub query: String,
    pub selected: usize,
    pub focus_overlay: bool,
    pub focus_search: bool,
    pub focus_editor: bool,
    /// Heading to scroll the reading view to.
    pub scroll_heading: Option<String>,
    /// Selection to apply to the editor, in bytes.
    pub select: Option<Range<usize>>,
    /// Editor cursor in bytes, as of the last frame.
    pub cursor: Range<usize>,
    pub completion: usize,
    /// Styled editor text, keyed by a hash of everything it depends on.
    pub styled: (u64, egui::text::LayoutJob),
    /// Status line, keyed by a hash of the note text.
    pub status: (u64, String),
    pub toast: Option<(String, Instant)>,
    pub confirm_trash: Option<PathBuf>,
    /// Blur state last requested from the desktop.
    pub blurred: Option<bool>,
    #[cfg(target_os = "linux")]
    pub wayland_blur: Option<crate::blur::Blur>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    scanned: Instant,
    picker: Option<mpsc::Receiver<Option<PathBuf>>>,
}

impl App {
    pub fn new(ctx: &egui::Context, config: Config, config_path: Option<PathBuf>) -> Self {
        let palette = Palette::new(config.dark, config.accent, config.opacity);
        theme::install_fonts(ctx);
        theme::apply(ctx, &palette);
        let mut app = Self {
            config,
            config_path,
            palette,
            vault: None,
            revision: 0,
            tabs: Vec::new(),
            active: 0,
            show_graph: false,
            graph: Graph::default(),
            images: Images::default(),
            side: Side::Files,
            expanded: HashSet::new(),
            search: String::new(),
            hits: (String::new(), 0, Vec::new()),
            backlinks: (None, 0, Vec::new()),
            overlay: None,
            query: String::new(),
            selected: 0,
            focus_overlay: false,
            focus_search: false,
            focus_editor: false,
            scroll_heading: None,
            select: None,
            cursor: 0..0,
            completion: 0,
            styled: Default::default(),
            status: Default::default(),
            toast: None,
            confirm_trash: None,
            blurred: None,
            #[cfg(target_os = "linux")]
            wayland_blur: None,
            back: Vec::new(),
            forward: Vec::new(),
            scanned: Instant::now(),
            picker: None,
        };
        if let Some(root) = app.config.vault.clone() {
            let open = app.config.open.clone();
            app.open_vault(&root);
            for p in open {
                app.open_note(&p, true);
            }
        }
        app
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// Reports a failed file operation and returns the value of a successful one.
    fn check<T>(&mut self, what: &str, r: std::io::Result<T>) -> Option<T> {
        r.map_err(|e| self.say(format!("{what}: {e}"))).ok()
    }

    pub fn open_vault(&mut self, root: &Path) {
        if !self.save_all() {
            return;
        }
        let opened = Vault::open(root);
        let Some(v) = self.check("Could not open the folder", opened) else { return };
        self.config.recent.retain(|r| *r != v.root);
        self.config.recent.insert(0, v.root.clone());
        self.config.recent.truncate(8);
        self.config.vault = Some(v.root.clone());
        self.vault = Some(v);
        self.tabs.clear();
        self.active = 0;
        self.back.clear();
        self.forward.clear();
        self.expanded.clear();
        self.images.clear();
        self.graph = Graph::default();
        self.show_graph = false;
        self.revision += 1;
        self.save_config();
    }

    pub fn save_config(&mut self) {
        self.config.open = self.tabs.iter().map(|t| t.path.clone()).collect();
        if let Some(p) = self.config_path.clone() {
            let saved = self.config.save(&p);
            self.check("Could not save settings", saved);
        }
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active).filter(|_| !self.show_graph)
    }

    /// Path of the current note, also while the graph is shown.
    pub fn current(&self) -> Option<PathBuf> {
        self.tabs.get(self.active).map(|t| t.path.clone())
    }

    pub fn open_note(&mut self, path: &Path, new_tab: bool) {
        let Some(text) =
            self.vault.as_ref().and_then(|v| v.notes.get(path)).map(|n| n.text.clone())
        else {
            return;
        };
        let current = self.current();
        if current.as_deref() != Some(path) {
            self.back.extend(current);
            self.forward.clear();
        }
        self.goto(path, text, new_tab);
    }

    fn goto(&mut self, path: &Path, text: String, new_tab: bool) {
        self.show_graph = false;
        self.completion = 0;
        self.scroll_heading = None;
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.active = i;
            return;
        }
        let tab = Tab {
            path: path.to_owned(),
            saved: text.clone(),
            text,
            edited: None,
            id: egui::Id::unique(("editor", path)),
            parsed: Default::default(),
        };
        // Reuse the current tab only when nothing in it is waiting to be saved.
        if new_tab || self.tabs.is_empty() || !self.save_tab(self.active) {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        } else {
            self.tabs[self.active] = tab;
        }
        for dir in path.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()) {
            self.expanded.insert(dir.to_owned());
        }
    }

    fn travel(&mut self, back: bool) {
        let from = if back { &mut self.back } else { &mut self.forward };
        while let Some(path) = from.pop() {
            let text = self.vault.as_ref().and_then(|v| v.notes.get(&path)).map(|n| n.text.clone());
            let Some(text) = text else { continue };
            let here = self.tabs.get(self.active).map(|t| t.path.clone());
            let to = if back { &mut self.forward } else { &mut self.back };
            to.extend(here);
            self.goto(&path, text, false);
            return;
        }
    }

    /// Writes a tab if needed. Returns false if its text could not be saved.
    pub fn save_tab(&mut self, i: usize) -> bool {
        let (Some(tab), Some(vault)) = (self.tabs.get_mut(i), self.vault.as_mut()) else {
            return true;
        };
        if !tab.dirty() {
            tab.edited = None;
            return true;
        }
        let mut note = None;
        // Another program may have changed the file. Keep its version instead of overwriting it.
        if let Ok(disk) = std::fs::read_to_string(vault.abs(&tab.path))
            && disk != tab.saved
            && disk != tab.text
        {
            let dir = tab.path.parent().unwrap_or(Path::new("")).to_owned();
            let name = format!("{} (other version)", crate::vault::stem(&tab.path));
            match vault.create(&dir, &name, &disk) {
                Ok(p) => {
                    let name = crate::vault::stem(&p);
                    note = Some(format!("The file changed on disk. That version is in \"{name}\""));
                }
                Err(e) => {
                    self.say(format!("Not saved, the file changed on disk: {e}"));
                    return false;
                }
            }
        }
        let result = vault.save(&tab.path, &tab.text);
        if result.is_ok() {
            tab.saved = tab.text.clone();
            tab.edited = None;
        } else {
            tab.edited = Some(Instant::now()); // Try again after the usual delay.
        }
        self.revision += 1;
        if let Some(note) = note {
            self.say(note);
        }
        self.check("Could not save", result).is_some()
    }

    pub fn save_all(&mut self) -> bool {
        // Try every tab, even after one fails.
        let failed = (0..self.tabs.len()).filter(|i| !self.save_tab(*i)).count();
        failed == 0
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || !self.save_tab(i) {
            return;
        }
        self.tabs.remove(i);
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.save_config();
    }

    /// Picks up changes made by other programs and saves edits once typing pauses.
    pub fn tick(&mut self, ctx: &egui::Context) {
        let due = |t: &Tab| t.edited.is_some_and(|e| e.elapsed() >= SAVE_DELAY);
        for i in 0..self.tabs.len() {
            if due(&self.tabs[i]) {
                self.save_tab(i);
            }
        }
        if self.tabs.iter().any(|t| t.edited.is_some()) {
            ctx.request_repaint_after(SAVE_DELAY);
        }
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.picker = None;
                    self.open_vault(&path);
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.picker = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.scanned.elapsed() >= RESCAN {
            self.rescan();
        }
        ctx.request_repaint_after(RESCAN);
    }

    pub fn rescan(&mut self) {
        self.scanned = Instant::now();
        let Some(vault) = self.vault.as_mut() else { return };
        let before = (vault.notes.len(), vault.files.len(), vault.folders.len());
        // An unreachable folder, such as an unmounted drive, must not close the open notes.
        let Ok(changed) = vault.refresh() else { return };
        let after = (vault.notes.len(), vault.files.len(), vault.folders.len());
        if changed.is_empty() && before == after {
            return;
        }
        self.revision += 1;
        self.reload_tabs();
    }

    /// Brings clean tabs in line with the index. Tabs with unsaved text are left alone.
    fn reload_tabs(&mut self) {
        let Some(vault) = &self.vault else { return };
        let current = self.tabs.get(self.active).map(|t| t.path.clone());
        self.tabs.retain_mut(|t| {
            if t.dirty() {
                return true;
            }
            let Some(n) = vault.notes.get(&t.path) else { return false };
            if n.text != t.text {
                t.text = n.text.clone();
                t.saved = n.text.clone();
            }
            true
        });
        let kept = self.tabs.iter().position(|t| Some(&t.path) == current.as_ref());
        self.active = kept.unwrap_or(self.active.min(self.tabs.len().saturating_sub(1)));
    }

    pub fn act(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Toggle(at) => {
                if let Some(t) = self.tabs.get_mut(self.active)
                    && md::toggle_task(&mut t.text, at)
                {
                    self.save_tab(self.active);
                }
            }
            Action::Open { dest: Dest::Url(url), .. } => {
                // Notes can come from anywhere, so only hand web and mail links to the system.
                if ["http://", "https://", "mailto:"].iter().any(|s| url.starts_with(s)) {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                } else {
                    self.say("This kind of link is not supported");
                }
            }
            Action::Open { dest: Dest::Tag(tag), .. } => {
                self.search = format!("#{tag}");
                self.side = Side::Search;
                self.config.left = true;
            }
            Action::Open { dest: Dest::Note { target, heading }, new_tab } => {
                self.follow(&target, heading, new_tab);
            }
        }
    }

    /// Opens a linked note, creating it when it does not exist yet.
    pub fn follow(&mut self, target: &str, heading: Option<String>, new_tab: bool) {
        let from = self.current().unwrap_or_default();
        let Some(vault) = &self.vault else { return };
        let path = match vault.resolve(target, &from) {
            Some(p) => p,
            None if vault.resolve_file(target, &from).is_some() || is_attachment(target) => {
                self.say("Flint only opens notes and shows images");
                return;
            }
            None => {
                let path = PathBuf::from(target);
                let dir = match path.parent() {
                    Some(d) if !d.as_os_str().is_empty() => d.to_owned(),
                    _ => from.parent().unwrap_or(Path::new("")).to_owned(),
                };
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let Some(p) = self.create(&dir, &name, "") else { return };
                p
            }
        };
        self.open_note(&path, new_tab);
        if let Some(h) = heading.filter(|h| !h.is_empty()) {
            self.jump_to_heading(&h);
        }
    }

    pub fn jump_to_heading(&mut self, heading: &str) {
        let last = heading.rsplit('#').next().unwrap_or(heading);
        if self.config.mode != Mode::Read
            && let Some(t) = self.tabs.get(self.active)
        {
            let info = md::analyze(&t.text);
            let found = info.headings.iter().find(|h| crate::render::same_heading(&h.text, last));
            self.select = found.map(|h| h.offset..h.offset);
        }
        if self.config.mode != Mode::Edit {
            self.scroll_heading = Some(last.to_owned());
        }
    }

    /// Opens a search result at its line.
    pub fn open_hit(&mut self, path: &Path, offset: usize) {
        self.open_note(path, false);
        if self.config.mode != Mode::Read {
            self.select = Some(offset..offset);
        }
    }

    pub fn create(&mut self, dir: &Path, name: &str, text: &str) -> Option<PathBuf> {
        let created = self.vault.as_mut()?.create(dir, name, text);
        self.revision += 1;
        self.check("Could not create the note", created)
    }

    pub fn new_note(&mut self, dir: &Path) {
        if let Some(p) = self.create(dir, "Untitled", "") {
            self.open_note(&p, true);
            if self.config.mode == Mode::Read {
                self.config.mode = Mode::Edit;
            }
            self.focus_editor = true;
        }
    }

    fn daily(&mut self) {
        let (date, _) = now();
        let dir = PathBuf::from(self.config.daily_folder.trim().trim_matches('/'));
        let path = dir.join(format!("{date}.md"));
        let exists = self.vault.as_ref().is_some_and(|v| v.notes.contains_key(&path));
        let path = if exists {
            Some(path)
        } else {
            let template = self.vault.as_ref().and_then(|v| {
                let t = Path::new(self.config.template_folder.trim()).join("Daily.md");
                v.notes.get(&t).map(|n| n.text.clone())
            });
            let text = template.map_or(String::new(), |t| fill_template(&t, &date));
            self.create(&dir, &date, &text)
        };
        if let Some(p) = path {
            self.open_note(&p, true);
        }
    }

    pub fn templates(&self) -> Vec<PathBuf> {
        let dir = Path::new(self.config.template_folder.trim());
        let Some(v) = &self.vault else { return Vec::new() };
        if dir.as_os_str().is_empty() {
            return Vec::new();
        }
        v.notes.keys().filter(|p| p.starts_with(dir)).cloned().collect()
    }

    pub fn insert_template(&mut self, path: &Path) {
        let Some(text) = self.vault.as_ref().and_then(|v| v.notes.get(path)).map(|n| &n.text)
        else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let text = fill_template(text, &crate::vault::stem(&tab.path));
        let at = if self.config.mode == Mode::Read { tab.text.len() } else { self.cursor.end };
        let at = floor(&tab.text, at);
        tab.text.insert_str(at, &text);
        tab.edited = Some(Instant::now());
        self.select = Some(at + text.len()..at + text.len());
    }

    pub fn rename(&mut self, from: &Path, name: &str) {
        let name = name.trim().trim_matches('/').trim_end_matches(".md");
        let to = PathBuf::from(format!("{name}.md"));
        if name.is_empty() || to == from || !self.save_all() {
            return;
        }
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.rename(from, &to);
        self.revision += 1;
        if let Some(n) = self.check("Could not rename", result) {
            for t in self.tabs.iter_mut().filter(|t| t.path == from) {
                t.path = to.clone();
            }
            for p in self.back.iter_mut().chain(&mut self.forward).filter(|p| *p == from) {
                *p = to.clone();
            }
            if n > 0 {
                self.say(format!("Updated links in {n} note{}", if n == 1 { "" } else { "s" }));
            }
        }
        self.reload_tabs();
        self.save_config();
    }

    pub fn trash(&mut self, path: &Path) {
        if !self.save_all() {
            return;
        }
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.trash(path);
        self.revision += 1;
        if self.check("Could not move to trash", result).is_some() {
            self.say("Moved to .trash in this folder");
        }
        self.reload_tabs();
        self.save_config();
    }

    pub fn new_folder(&mut self, path: &Path) {
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.create_folder(path);
        self.revision += 1;
        self.check("Could not create the folder", result);
        self.expanded.insert(path.to_owned());
    }

    pub fn show(&mut self, overlay: Overlay) {
        self.query = match &overlay {
            Overlay::Rename(p) => p.with_extension("").to_string_lossy().into_owned(),
            _ => String::new(),
        };
        self.selected = 0;
        self.focus_overlay = true;
        self.overlay = Some(overlay);
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, dark: bool) {
        self.config.dark = dark;
        self.restyle(ctx);
    }

    /// Applies the appearance settings.
    pub fn restyle(&mut self, ctx: &egui::Context) {
        let c = &self.config;
        self.palette = Palette::new(c.dark, c.accent, c.opacity);
        theme::apply(ctx, &self.palette);
    }

    pub fn pick_folder(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.picker = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new().set_title("Open a folder of notes").pick_folder();
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
    }

    /// Edits the buffer of the current tab and moves the selection.
    fn edit(&mut self, f: impl FnOnce(&mut String, Range<usize>) -> Range<usize>) {
        if self.config.mode == Mode::Read || self.show_graph {
            return;
        }
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let sel = floor(&t.text, self.cursor.start)..floor(&t.text, self.cursor.end);
        self.select = Some(f(&mut t.text, sel));
        t.edited = Some(Instant::now());
        self.focus_editor = true;
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        // Check longer combinations first, because matching ignores extra Shift.
        let mut list: Vec<_> = COMMANDS.iter().filter_map(|c| Some((c.0, c.2?))).collect();
        list.sort_by_key(|(_, (m, _))| !m.shift);
        for (cmd, (m, k)) in list {
            if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k))) {
                self.run(cmd, ctx);
            }
        }
    }

    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        if self.vault.is_none() && !matches!(cmd, Cmd::OpenVault | Cmd::Theme) {
            return;
        }
        let current = self.current();
        match cmd {
            Cmd::NewNote => {
                let dir = current.as_deref().and_then(Path::parent).unwrap_or(Path::new(""));
                self.new_note(dir);
            }
            Cmd::QuickOpen => self.show(Overlay::Switcher),
            Cmd::Palette => self.show(Overlay::Commands),
            Cmd::Template => self.show(Overlay::Templates),
            Cmd::Settings => self.show(Overlay::Settings),
            Cmd::Search => {
                self.config.left = true;
                self.side = Side::Search;
                self.focus_search = true;
            }
            Cmd::Daily => self.daily(),
            Cmd::Graph => self.show_graph = !self.show_graph,
            Cmd::ToggleMode => {
                let read = self.config.mode == Mode::Read;
                self.config.mode = if read { Mode::Edit } else { Mode::Read };
                self.focus_editor = read;
            }
            Cmd::Split => {
                let split = self.config.mode == Mode::Split;
                self.config.mode = if split { Mode::Edit } else { Mode::Split };
            }
            Cmd::Save => {
                if self.save_all() {
                    self.say("Saved");
                }
            }
            Cmd::Rename => {
                if let Some(p) = current {
                    self.show(Overlay::Rename(p));
                }
            }
            Cmd::Trash => self.confirm_trash = current,
            Cmd::CloseTab if self.show_graph => self.show_graph = false,
            Cmd::CloseTab => self.close_tab(self.active),
            Cmd::NextTab => {
                self.show_graph = false;
                self.active = (self.active + 1) % self.tabs.len().max(1);
            }
            Cmd::Back => self.travel(true),
            Cmd::Forward => self.travel(false),
            Cmd::Bold => self.edit(|t, s| editor::wrap(t, s, "**")),
            Cmd::Italic => self.edit(|t, s| editor::wrap(t, s, "*")),
            Cmd::Highlight => self.edit(|t, s| editor::wrap(t, s, "==")),
            Cmd::Link => self.edit(|t, s| {
                t.insert_str(s.end, "]]");
                t.insert_str(s.start, "[[");
                s.start + 2..s.end + 2
            }),
            Cmd::Task => self.edit(|t, s| {
                let at = editor::toggle_line_task(t, s.end);
                at..at
            }),
            Cmd::LeftPanel => self.config.left = !self.config.left,
            Cmd::RightPanel => self.config.right = !self.config.right,
            Cmd::Theme => self.set_theme(ctx, !self.config.dark),
            Cmd::OpenVault => self.pick_folder(ctx),
        }
    }
}

pub fn hash(x: impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(x)
}

/// Largest character boundary at or below `at`.
pub fn floor(s: &str, at: usize) -> usize {
    let at = at.min(s.len());
    (0..=at).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0)
}

/// Local date and time as `YYYY-MM-DD` and `HH:MM`.
pub fn now() -> (String, String) {
    let t = chrono::Local::now();
    (t.format("%Y-%m-%d").to_string(), t.format("%H:%M").to_string())
}

fn fill_template(text: &str, title: &str) -> String {
    let (date, time) = now();
    text.replace("{{title}}", title).replace("{{date}}", &date).replace("{{time}}", &time)
}

/// Ranks fuzzy matches: prefix, then substring, then scattered letters. Lower is better.
pub fn fuzzy(query: &str, text: &str) -> Option<usize> {
    let (q, t) = (query.trim().to_lowercase(), text.to_lowercase());
    if let Some(i) = t.find(&q) {
        return Some(if i == 0 { t.len() } else { 1000 + i + t.len() });
    }
    let mut letters = t.char_indices();
    let mut last = 0;
    for c in q.chars().filter(|c| !c.is_whitespace()) {
        last = letters.find(|(_, x)| *x == c)?.0;
    }
    Some(5000 + last)
}
