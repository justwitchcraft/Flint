//! Application state, commands and navigation. Drawing lives in `ui`.

use crate::buffer::{Edit, Sel};
use crate::clip;
use crate::config::{Config, Paths};
use crate::date;
use crate::edit::blocks::Role;
use crate::edit::ops::{self, Mark, Note, Turn};
use crate::edit::{Look, table};
use crate::graph::Graph;
use crate::html;
use crate::moves::{Change, Text};
use crate::obsidian::{self, Setup};
use crate::render::{Action, Dest, Images, is_attachment};
use crate::system;
use crate::tasks::Ticking;
use crate::theme::{self, Palette};
use crate::ui::bookmarks::{Bookmark, Shown};
use crate::ui::search::Search;
use crate::ui::{
    Links, Outline, card::Cards, complete::Complete, due::Due, files::Tree, find::Find,
    history::Past, month, pick::Picks, tasks::Tasks,
};
use crate::vault::{Vault, is_note, name, stem};
use crate::watch::Watch;
use crate::workspace::{File, Memory, Page, Pane, To};
use chrono::{DateTime, Local, NaiveDate, Utc};
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, ViewportCommand};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const RESCAN: Duration = Duration::from_secs(2);
/// The same if the system tells about changes. It may miss some, for example on network drives.
const RESCAN_WATCHED: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Files,
    Search,
    Tags,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Overlay {
    /// Finds notes, headings, tags and commands.
    Switcher,
    Commands,
    Headings,
    Templates,
    Rename(PathBuf),
    Move(PathBuf),
    History(PathBuf),
    Trash,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Cmd {
    NewNote,
    QuickOpen,
    Tasks,
    Calendar,
    DayBefore,
    DayAfter,
    Headings,
    Palette,
    Search,
    Files,
    Find,
    Replace,
    FindNext,
    FindPrevious,
    Daily,
    Graph,
    Read,
    Source,
    Save,
    Rename,
    Move,
    CopyNote,
    Bookmark,
    Trash,
    UndoFiles,
    History,
    OpenTrash,
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    PinTab,
    Split,
    OtherPane,
    Back,
    Forward,
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    Underline,
    Math,
    Comment,
    Link,
    Text,
    Heading(u8),
    Bullets,
    Numbers,
    Task,
    Due,
    Repeat,
    Quote,
    CodeBlock,
    Callout,
    Table,
    Divider,
    MoveUp,
    MoveDown,
    Duplicate,
    DeleteLine,
    SelectNext,
    FoldAll,
    UnfoldAll,
    Template,
    Attach,
    PastePlain,
    LeftPanel,
    RightPanel,
    Theme,
    Settings,
    OpenVault,
}

impl Cmd {
    /// Commands that change the text, so they need a note that is being edited.
    pub fn edits(self) -> bool {
        use Cmd::*;
        matches!(
            self,
            Bold | Italic
                | Strike
                | Highlight
                | Code
                | Link
                | Text
                | Heading(_)
                | Bullets
                | Due
                | Repeat
        ) || matches!(self, Underline | Math | Comment | Callout | Attach)
            || matches!(self, Numbers | Task | Quote | CodeBlock | Table | Divider | Template)
            || matches!(self, MoveUp | MoveDown | Duplicate | DeleteLine | SelectNext)
    }

    /// Commands that go on while their key is held down.
    fn repeats(self) -> bool {
        use Cmd::*;
        matches!(self, MoveUp | MoveDown | Duplicate | DeleteLine | SelectNext)
            || matches!(self, NextTab | PreviousTab | Back | Forward | FindNext | FindPrevious)
    }
}

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
const ALT: Modifiers = Modifiers::ALT;
const ALT_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::ALT };

type Shortcut = Option<(Modifiers, Key)>;

/// Every command with its label and shortcut. The palette and key handling both use this table.
pub const COMMANDS: &[(Cmd, &str, Shortcut)] = &[
    (Cmd::QuickOpen, "Go to a note, heading or command", Some((CTRL, Key::O))),
    (Cmd::Headings, "Go to a heading", Some((CTRL_SHIFT, Key::O))),
    (Cmd::NewNote, "New note", Some((CTRL, Key::N))),
    (Cmd::Daily, "Open today's note", Some((CTRL_SHIFT, Key::D))),
    (Cmd::DayBefore, "Go to the daily note before this one", None),
    (Cmd::DayAfter, "Go to the daily note after this one", None),
    (Cmd::Calendar, "Show or hide the calendar", None),
    (Cmd::Tasks, "Show the tasks of all notes", Some((CTRL_SHIFT, Key::A))),
    (Cmd::Search, "Search in all notes", Some((CTRL_SHIFT, Key::F))),
    (Cmd::Palette, "Show all commands", Some((CTRL, Key::P))),
    (Cmd::Files, "Go to the file tree", None),
    (Cmd::Find, "Find in note", Some((CTRL, Key::F))),
    (Cmd::Replace, "Find and replace in note", Some((CTRL, Key::H))),
    (Cmd::FindNext, "Next match", Some((Modifiers::NONE, Key::F3))),
    (Cmd::FindPrevious, "Previous match", Some((Modifiers::SHIFT, Key::F3))),
    (Cmd::Graph, "Open graph", Some((CTRL, Key::G))),
    (Cmd::Read, "Switch between reading and writing", Some((CTRL, Key::E))),
    (Cmd::Source, "Show or hide Markdown source", Some((CTRL_SHIFT, Key::E))),
    (Cmd::Back, "Go back", Some((ALT, Key::ArrowLeft))),
    (Cmd::Forward, "Go forward", Some((ALT, Key::ArrowRight))),
    (Cmd::NewTab, "New tab", Some((CTRL, Key::T))),
    (Cmd::CloseTab, "Close tab", Some((CTRL, Key::W))),
    (Cmd::ReopenTab, "Reopen closed tab", Some((CTRL_SHIFT, Key::T))),
    (Cmd::NextTab, "Next tab", Some((CTRL, Key::Tab))),
    (Cmd::PreviousTab, "Previous tab", Some((CTRL_SHIFT, Key::Tab))),
    (Cmd::PinTab, "Pin or unpin tab", None),
    (Cmd::Split, "Open to the side", Some((CTRL, Key::Backslash))),
    (Cmd::OtherPane, "Go to the next pane", Some((CTRL_SHIFT, Key::Backslash))),
    (Cmd::Save, "Save now", Some((CTRL, Key::S))),
    (Cmd::Rename, "Rename note", Some((Modifiers::NONE, Key::F2))),
    (Cmd::Move, "Move note to another folder", None),
    (Cmd::CopyNote, "Duplicate note", None),
    (Cmd::Bookmark, "Add or remove a bookmark for the note", Some((CTRL_SHIFT, Key::B))),
    (Cmd::Trash, "Move note to trash", None),
    (Cmd::UndoFiles, "Undo last move, rename or removal", None),
    (Cmd::History, "Show older versions of the note", None),
    (Cmd::OpenTrash, "Open the trash", None),
    (Cmd::Bold, "Bold", Some((CTRL, Key::B))),
    (Cmd::Italic, "Italic", Some((CTRL, Key::I))),
    (Cmd::Strike, "Strikethrough", Some((CTRL_SHIFT, Key::X))),
    (Cmd::Highlight, "Highlight", Some((CTRL_SHIFT, Key::H))),
    (Cmd::Code, "Code", Some((CTRL, Key::Backtick))),
    (Cmd::Underline, "Underline", Some((CTRL, Key::U))),
    (Cmd::Math, "Math", Some((CTRL, Key::M))),
    (Cmd::Comment, "Comment", Some((CTRL, Key::Slash))),
    (Cmd::Link, "Link to a note", Some((CTRL, Key::K))),
    (Cmd::Text, "Turn into plain text", Some((CTRL_ALT, Key::Num0))),
    (Cmd::Heading(1), "Heading 1", Some((CTRL, Key::Num1))),
    (Cmd::Heading(2), "Heading 2", Some((CTRL, Key::Num2))),
    (Cmd::Heading(3), "Heading 3", Some((CTRL, Key::Num3))),
    (Cmd::Heading(4), "Heading 4", Some((CTRL, Key::Num4))),
    (Cmd::Heading(5), "Heading 5", Some((CTRL, Key::Num5))),
    (Cmd::Heading(6), "Heading 6", Some((CTRL, Key::Num6))),
    (Cmd::Task, "Create or check task", Some((CTRL, Key::L))),
    (Cmd::Due, "Set the date a task is due", Some((ALT, Key::D))),
    (Cmd::Repeat, "Set how often a task comes back", None),
    (Cmd::Bullets, "Bulleted list", Some((CTRL_SHIFT, Key::Num8))),
    (Cmd::Numbers, "Numbered list", Some((CTRL_SHIFT, Key::Num7))),
    (Cmd::Quote, "Quote", Some((CTRL_SHIFT, Key::Num9))),
    (Cmd::CodeBlock, "Insert code block", Some((CTRL_SHIFT, Key::C))),
    (Cmd::Callout, "Insert callout", None),
    (Cmd::Table, "Insert table", None),
    (Cmd::Divider, "Insert divider", None),
    (Cmd::Template, "Insert template", Some((ALT, Key::T))),
    (Cmd::Attach, "Insert picture or file", None),
    (Cmd::PastePlain, "Paste without formatting", Some((CTRL_SHIFT, Key::V))),
    (Cmd::MoveUp, "Move lines up", Some((ALT, Key::ArrowUp))),
    (Cmd::MoveDown, "Move lines down", Some((ALT, Key::ArrowDown))),
    (Cmd::Duplicate, "Duplicate lines", Some((ALT_SHIFT, Key::ArrowDown))),
    (Cmd::DeleteLine, "Delete lines", Some((CTRL_SHIFT, Key::K))),
    (Cmd::SelectNext, "Select next occurrence", Some((CTRL, Key::D))),
    (Cmd::FoldAll, "Fold all sections", Some((CTRL_ALT, Key::OpenBracket))),
    (Cmd::UnfoldAll, "Unfold all sections", Some((CTRL_ALT, Key::CloseBracket))),
    (Cmd::LeftPanel, "Show or hide left panel", Some((CTRL_SHIFT, Key::L))),
    (Cmd::RightPanel, "Show or hide right panel", Some((CTRL_SHIFT, Key::R))),
    (Cmd::Theme, "Switch light and dark theme", None),
    (Cmd::Settings, "Settings", Some((CTRL, Key::Comma))),
    (Cmd::OpenVault, "Open another folder", None),
];

/// Other words people use for a command, to find it by.
pub fn also(cmd: Cmd) -> &'static str {
    match cmd {
        Cmd::QuickOpen => "open quick switcher",
        Cmd::NewNote => "create add",
        Cmd::Daily => "daily journal",
        Cmd::DayBefore => "previous yesterday journal",
        Cmd::DayAfter => "next tomorrow journal",
        Cmd::Calendar => "month journal days",
        Cmd::Tasks => "todo list agenda planner due",
        Cmd::Search => "find everywhere",
        Cmd::Bookmark => "pin star favorite favourite",
        Cmd::Palette => "palette actions",
        Cmd::Files => "explorer sidebar",
        Cmd::Replace => "substitute",
        Cmd::Graph => "map network links",
        Cmd::Read => "preview view mode edit",
        Cmd::Source => "raw code view mode",
        Cmd::Split | Cmd::OtherPane => "split window column pane",
        Cmd::PinTab => "lock keep",
        Cmd::Rename => "change name title",
        Cmd::Trash => "delete remove",
        Cmd::UndoFiles => "restore take back delete",
        Cmd::History => "versions recovery restore snapshots changes",
        Cmd::OpenTrash => "deleted removed restore bin recycle",
        Cmd::Highlight => "mark color",
        Cmd::Math => "formula equation latex",
        Cmd::Comment => "hide",
        Cmd::Heading(_) => "title section",
        Cmd::Task => "todo checkbox checklist",
        Cmd::Due => "deadline calendar schedule",
        Cmd::Repeat => "repeat recurring every week month",
        Cmd::Bullets => "unordered points",
        Cmd::Numbers => "ordered",
        Cmd::Callout => "box note tip warning",
        Cmd::Divider => "line rule separator",
        Cmd::Attach => "image embed attachment photo",
        Cmd::PastePlain => "plain text clipboard insert unformatted",
        Cmd::SelectNext => "multiple cursors",
        Cmd::FoldAll => "collapse close",
        Cmd::UnfoldAll => "expand open",
        Cmd::LeftPanel | Cmd::RightPanel => "sidebar toggle hide",
        Cmd::Theme => "dark mode appearance colors",
        Cmd::Settings => "preferences options configuration",
        Cmd::OpenVault => "vault switch change",
        _ => "",
    }
}

pub fn shortcut_text(cmd: Cmd) -> String {
    let found = COMMANDS.iter().find(|c| c.0 == cmd).and_then(|c| c.2);
    found.map_or(String::new(), |(m, k)| {
        let mut parts = Vec::new();
        for (on, name) in [(m.command || m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")] {
            parts.extend(on.then_some(name));
        }
        parts.push(match k {
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            Key::Backslash => "\\",
            Key::Backtick => "`",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            Key::Comma => ",",
            Key::Slash => "/",
            k => k.name(),
        });
        parts.join("+")
    })
}

/// Takes a key press out of the input. Unlike egui, this wants exactly these modifiers.
/// Returns whether the key was pressed and whether it was only being held down.
fn take(input: &mut egui::InputState, m: Modifiers, k: Key) -> Option<bool> {
    let mut found = None;
    input.events.retain(|e| {
        let Event::Key { key, physical_key, pressed: true, modifiers: x, repeat } = e else {
            return true;
        };
        let ctrl = |m: &Modifiers| m.command || m.ctrl;
        // Shift turns symbols into others, such as `\` into `|`. Letters and digits have short names.
        let symbol = m.shift && k.name().len() > 1 && *physical_key == Some(k);
        let same =
            (*key == k || symbol) && x.alt == m.alt && x.shift == m.shift && ctrl(x) == ctrl(&m);
        if same {
            found = Some(*repeat);
        }
        !same
    });
    found
}

pub struct App {
    pub config: Config,
    pub paths: Paths,
    pub palette: Palette,
    pub vault: Option<Vault>,
    /// What was set up for this vault in Obsidian.
    pub setup: Setup,
    /// Increases whenever the index changes, to invalidate derived views.
    pub revision: u64,
    /// Notes in memory, whether or not a tab shows them.
    pub files: HashMap<PathBuf, File>,
    /// Never empty.
    pub panes: Vec<Pane>,
    /// The pane that commands act on.
    pub focus: usize,
    pub memory: Memory,
    /// Notes that were opened, the latest first.
    pub recent: Vec<PathBuf>,
    /// Time of the current frame in seconds.
    pub now: f64,
    pub graph: Graph,
    pub images: Images,
    pub side: Side,
    pub expanded: HashSet<PathBuf>,
    pub tree: Tree,
    pub bookmarks: Vec<Bookmark>,
    pub shown_bookmarks: Shown,
    pub search: Search,
    pub links: Links,
    pub outline: Outline,
    pub days: Days,
    /// The month in the calendar, by its first day.
    pub month: NaiveDate,
    pub overlay: Option<Overlay>,
    pub query: String,
    pub selected: usize,
    pub focus_overlay: bool,
    /// When pasting without formatting was asked for. The clipboard answers a little later.
    pub plain_paste: Option<f64>,
    pub focus_editor: bool,
    /// Starts editing the title. All of it is selected if this holds true.
    pub focus_title: Option<bool>,
    pub complete: Complete,
    pub find: Find,
    /// Text that was just turned into a link. It stays visible when another note is chosen.
    pub link_text: Option<String>,
    pub cards: Cards,
    pub due: Option<Due>,
    pub tasks: Tasks,
    /// Asks for the date of the task at the cursor in the next frame.
    pub ask_due: bool,
    /// The question is how often it comes back.
    pub ask_rule: bool,
    pub toast: Option<Toast>,
    /// Changes to files that can be taken back, the last one at the end.
    pub changes: Vec<Change>,
    /// Where things in the trash are, where they were, and since when they are there.
    pub trashed: Vec<(PathBuf, PathBuf, DateTime<Utc>)>,
    pub past: Past,
    pub picks: Picks,
    /// Commands that were chosen from a list, the last one first.
    pub used: Vec<Cmd>,
    /// Blur state last requested from the desktop.
    pub blurred: Option<bool>,
    #[cfg(target_os = "linux")]
    pub wayland_blur: Option<crate::blur::Blur>,
    scanned: Instant,
    /// The vault that is being watched. There is nothing next to it if this does not work.
    watch: Option<(PathBuf, Option<Watch>)>,
    /// Off in tests, which want to know when files are looked at.
    pub watching: bool,
    picker: Option<mpsc::Receiver<Picked>>,
}

/// Notes that belong to a day.
#[derive(Default)]
pub struct Days {
    /// What this was found with: the names of the notes and how daily notes are named.
    key: Option<(u64, PathBuf, String)>,
    pub notes: BTreeMap<NaiveDate, PathBuf>,
    /// The day whose note was open the last time the calendar was drawn.
    pub shown: Option<NaiveDate>,
}

/// A short message at the bottom of the window.
pub struct Toast {
    pub text: String,
    pub since: Instant,
    /// Offers to take back the last change to files.
    pub undo: bool,
}

/// What was chosen in a file dialog, if it was not cancelled.
enum Picked {
    Folder(Option<PathBuf>),
    Files(Option<Vec<PathBuf>>),
}

impl App {
    pub fn new(ctx: &egui::Context, config: Config, paths: Paths) -> Self {
        let palette = Palette::new(config.dark, config.accent, config.opacity);
        theme::install_fonts(ctx);
        theme::apply(ctx, &palette);
        date::start_on_sunday(config.sunday);
        let mut app = Self {
            config,
            paths,
            palette,
            vault: None,
            setup: Setup::default(),
            revision: 0,
            files: HashMap::new(),
            panes: Vec::new(),
            focus: 0,
            memory: Memory::default(),
            recent: Vec::new(),
            now: 0.0,
            graph: Graph::default(),
            images: Images::default(),
            side: Side::Files,
            expanded: HashSet::new(),
            tree: Tree::default(),
            bookmarks: Vec::new(),
            shown_bookmarks: Shown::default(),
            search: Search::default(),
            links: Links::default(),
            outline: Outline::default(),
            days: Days::default(),
            month: month::first(Local::now().date_naive()),
            overlay: None,
            query: String::new(),
            selected: 0,
            focus_overlay: false,
            plain_paste: None,
            focus_editor: false,
            focus_title: None,
            complete: Complete::default(),
            find: Find::default(),
            link_text: None,
            cards: Cards::default(),
            due: None,
            tasks: Tasks::default(),
            ask_due: false,
            ask_rule: false,
            toast: None,
            changes: Vec::new(),
            trashed: Vec::new(),
            past: Past::default(),
            picks: Picks::default(),
            used: Vec::new(),
            blurred: None,
            #[cfg(target_os = "linux")]
            wayland_blur: None,
            scanned: Instant::now(),
            watch: None,
            watching: !cfg!(test),
            picker: None,
        };
        app.clear_workspace();
        if let Some(root) = app.config.vault.clone() {
            app.open_vault(&root);
        }
        app
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), since: Instant::now(), undo: false });
    }

    /// Reports a failed file operation and returns the value of a successful one.
    pub fn check<T>(&mut self, what: &str, r: std::io::Result<T>) -> Option<T> {
        r.map_err(|e| self.say(format!("{what}: {e}"))).ok()
    }

    pub fn open_vault(&mut self, root: &Path) {
        if !self.save_all() {
            return;
        }
        let opened = Vault::open(root);
        let Some(v) = self.check("Could not open the folder", opened) else { return };
        if self.vault.is_some() {
            self.write_session();
        }
        self.config.recent.retain(|r| *r != v.root);
        self.config.recent.insert(0, v.root.clone());
        self.config.recent.truncate(8);
        self.config.vault = Some(v.root.clone());
        self.setup = Setup::read(&v.root);
        self.vault = Some(v);
        self.clear_workspace();
        self.images.clear();
        self.graph = Graph::default();
        self.tasks = Tasks::default();
        self.revision += 1;
        if !self.read_session() {
            for path in std::mem::take(&mut self.config.open) {
                self.open(Page::Note(path), To::NewTab);
            }
        }
        self.save_config();
    }

    /// Where things about the open vault are kept that do not belong into it.
    pub fn state_dir(&self) -> Option<PathBuf> {
        let (state, vault) = (self.paths.state.as_ref()?, self.vault.as_ref()?);
        let bytes = vault.root.as_os_str().as_encoded_bytes();
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
        let name = vault.root.file_name().unwrap_or_default().to_string_lossy();
        Some(state.join(format!("{name}-{hash:016x}")))
    }

    pub fn save_config(&mut self) {
        if let Some(p) = self.paths.config.clone() {
            let saved = self.config.save(&p);
            self.check("Could not save settings", saved);
        }
    }

    /// Opens a note by its path.
    pub fn open_note(&mut self, path: &Path, to: To) -> bool {
        self.open(Page::Note(path.to_owned()), to)
    }

    /// Picks up changes made by other programs and saves edits once typing pauses.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.now = ctx.input(|i| i.time);
        if let Some(wait) = self.save_due() {
            ctx.request_repaint_after(wait);
        }
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Ok(picked) => {
                    self.picker = None;
                    match picked {
                        Picked::Folder(Some(path)) => self.open_vault(&path),
                        Picked::Files(Some(paths)) => self.attach_files(&paths),
                        Picked::Folder(None) | Picked::Files(None) => {}
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.picker = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        let dropped: Vec<PathBuf> = dropped.into_iter().map(|f| f.path().to_owned()).collect();
        self.attach_files(&dropped);
        let wait = self.look_for_changes(ctx);
        ctx.request_repaint_after(wait);
    }

    /// Takes over what other programs changed. Returns how long to wait until the next look.
    fn look_for_changes(&mut self, ctx: &egui::Context) -> Duration {
        let Some(vault) = &self.vault else { return RESCAN };
        if self.watching && self.watch.as_ref().is_none_or(|w| w.0 != vault.root) {
            let ctx = ctx.clone();
            let watch = Watch::new(&vault.root, move || ctx.request_repaint());
            self.watch = Some((vault.root.clone(), watch));
        }
        let mut pause = RESCAN;
        if let Some(watch) = self.watch.as_mut().and_then(|w| w.1.as_mut()) {
            let all = watch.folders(vault.names, &vault.folders);
            pause = if all { RESCAN_WATCHED } else { RESCAN };
            match watch.changes() {
                Err(wait) => return wait,
                Ok(paths) if !paths.is_empty() => self.take_changes(&paths),
                Ok(_) => {}
            }
        }
        // Programs may replace a file in two steps. A note that is gone gets a second look soon.
        if self.files.values().any(|f| f.missing()) {
            pause = RESCAN;
        }
        if self.scanned.elapsed() >= pause {
            self.rescan();
        }
        pause.saturating_sub(self.scanned.elapsed())
    }

    fn take_changes(&mut self, paths: &[PathBuf]) {
        let Some(vault) = self.vault.as_mut() else { return };
        for path in paths.iter().filter(|p| !is_note(p)) {
            self.images.forget(&vault.abs(path));
        }
        // An unreachable folder, such as an unmounted drive, must not close the open notes.
        if vault.update(paths).is_ok_and(|different| different) {
            self.revision += 1;
            self.reload();
        }
    }

    pub fn rescan(&mut self) {
        self.scanned = Instant::now();
        let Some(vault) = self.vault.as_mut() else { return };
        let before = vault.names;
        // An unreachable folder, such as an unmounted drive, must not close the open notes.
        let Ok(changed) = vault.refresh() else { return };
        if !changed.is_empty() || before != vault.names {
            self.revision += 1;
        }
        self.reload();
    }

    pub fn act(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Open { dest: Dest::Url(url), .. } => {
                // Notes can come from anywhere, so only hand web and mail links to the system.
                if ["http://", "https://", "mailto:"].iter().any(|s| url.starts_with(s)) {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                } else {
                    self.say("This kind of link is not supported");
                }
            }
            Action::Open { dest: Dest::Tag(tag), .. } => self.search_for(format!("#{tag}")),
            Action::Open { dest: Dest::Day(day), .. } => self.open_daily(day, To::NewTab),
            Action::Open { dest: Dest::Rule { .. }, .. } => {}
            Action::Open { dest: Dest::Note { target, heading }, new_tab } => {
                self.follow(&target, heading, if new_tab { To::NewTab } else { To::Here });
            }
        }
    }

    /// Opens a linked note, creating it when it does not exist yet.
    pub fn follow(&mut self, target: &str, heading: Option<String>, to: To) {
        let from = self.current().or(self.recent.first().map(|p| p.as_path()));
        let from = from.map(Path::to_owned).unwrap_or_default();
        let Some(vault) = &self.vault else { return };
        let path = match vault.resolve(target, &from) {
            Some(p) => p,
            None if let Some(file) = vault.resolve_file(target, &from) => {
                return self.open_file(&file);
            }
            None if is_attachment(target) => return self.say(format!("There is no {target}")),
            // The note of a day belongs with the others, wherever the link to it is.
            None if let Some(day) = self.named_day(target) => return self.open_daily(day, to),
            None => {
                let path = PathBuf::from(target.trim_start_matches('/'));
                let dir = match path.parent() {
                    Some(d) if !d.as_os_str().is_empty() || target.starts_with('/') => d.to_owned(),
                    _ => from.parent().unwrap_or(Path::new("")).to_owned(),
                };
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let Some(p) = self.add(&dir, &name, "", true) else { return };
                p
            }
        };
        self.open_note(&path, to);
        if let Some(h) = heading.filter(|h| !h.is_empty()) {
            self.jump_to_heading(&h);
        }
    }

    pub fn jump_to_heading(&mut self, heading: &str) {
        let Some((tab, file)) = self.front() else { return };
        if let Some(part) = crate::edit::part(&file.doc, heading) {
            tab.view.select(&file.doc, part.start..part.start);
        }
    }

    /// Opens a search result and selects it.
    pub fn open_hit(&mut self, path: &Path, at: std::ops::Range<usize>, to: To) {
        if !self.open_note(path, to) {
            return;
        }
        if let Some((tab, file)) = self.front() {
            tab.view.select(&file.doc, at);
        }
    }

    /// Shows a file in the file manager.
    pub fn reveal(&mut self, path: &Path) {
        let Some(vault) = &self.vault else { return };
        let shown = system::reveal(&vault.abs(path));
        self.check("Could not open the folder", shown);
    }

    /// Writes text at the cursor, as if it was pasted.
    pub fn insert(&mut self, text: &str) {
        self.edit(|n, s| ops::paste(n, s, text));
    }

    /// Adds a file to the vault and shows it at the cursor.
    pub fn attach(&mut self, name: &str, bytes: &[u8]) {
        let Some(note) = self.current().map(Path::to_owned) else {
            return self.say("Open a note first, the file will be added to it");
        };
        let (chosen, setup) = (&self.config.attachments, &self.setup.attachments);
        let dir = self.folder(chosen, setup, "Attachments", &note);
        let Some(vault) = &mut self.vault else { return };
        let added = vault.attach(&dir, name, bytes);
        self.revision += 1;
        if let Some(path) = self.check("Could not add the file", added) {
            let text = self.vault.as_ref().map(|v| v.mention(&path)).unwrap_or_default();
            self.write();
            self.insert(&text);
        }
    }

    /// Adds a picture from the clipboard, named after the note.
    pub fn attach_image(&mut self, image: &egui::ColorImage) {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let Some(name) = self.current().map(stem) else { return };
        let pixels: Vec<u8> =
            image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
        let (w, h) = (image.resolution()[0] as u32, image.resolution()[1] as u32);
        let mut png = Vec::new();
        let writer = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Up);
        let color = image::ExtendedColorType::Rgba8;
        match image::ImageEncoder::write_image(writer, &pixels, w, h, color) {
            Ok(()) => self.attach(&format!("{name}.png"), &png),
            Err(e) => self.say(format!("Could not add the picture: {e}")),
        }
    }

    /// Adds files from elsewhere. Files that are in the vault already are only linked.
    pub fn attach_files(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let known = self.vault.as_ref().and_then(|v| {
                let rel = path.canonicalize().ok()?.strip_prefix(&v.root).ok()?.to_owned();
                (v.files.contains(&rel) || v.notes.contains_key(&rel)).then(|| v.mention(&rel))
            });
            if let Some(text) = known {
                self.write();
                self.insert(&text);
                continue;
            }
            let read = std::fs::read(path);
            let Some(bytes) = self.check("Could not read the file", read) else { continue };
            self.attach(&path.file_name().unwrap_or_default().to_string_lossy(), &bytes);
        }
    }

    pub fn create(&mut self, dir: &Path, name: &str, text: &str) -> Option<PathBuf> {
        let created = self.vault.as_mut()?.create(dir, name, text);
        self.revision += 1;
        self.check("Could not create the note", created)
    }

    /// Creates a note that nobody asked for directly, so it can be taken back.
    pub fn add(&mut self, dir: &Path, name: &str, text: &str, say: bool) -> Option<PathBuf> {
        let made = self.vault.as_ref()?.missing_folders(&dir.join(name));
        let path = self.create(dir, name, text)?;
        let words = if say { format!("Created \"{}\"", stem(&path)) } else { String::new() };
        self.done(Change::Create { path: path.clone(), text: text.to_owned(), made }, &words);
        Some(path)
    }

    pub fn new_note(&mut self, dir: &Path) {
        if let Some(p) = self.create(dir, "Untitled", "") {
            self.open_note(&p, To::NewTab);
            self.write();
            self.focus_title = Some(true);
        }
    }

    /// Makes sure that the note in front can be edited.
    pub fn write(&mut self) {
        if let Some(tab) = self.tab_mut().filter(|t| t.look == Look::Read) {
            tab.look = Look::Live;
        }
        self.focus_editor = true;
    }

    /// The folder for something: what the user chose here, or else in Obsidian, or a default.
    fn folder(&self, chosen: &str, setup: &Option<String>, default: &str, note: &Path) -> PathBuf {
        let chosen = Some(chosen.trim()).filter(|c| !c.is_empty());
        obsidian::folder(chosen.or(setup.as_deref()).unwrap_or(default), note)
    }

    pub fn template_folder(&self) -> PathBuf {
        let chosen = &self.config.templates;
        self.folder(chosen, &self.setup.templates, "Templates", Path::new(""))
    }

    pub fn ticking(&self) -> Ticking {
        let dated = self.config.dated_tasks.unwrap_or(self.setup.dated_tasks);
        Ticking { today: Local::now().date_naive(), dated }
    }

    /// The folder for daily notes and the pattern of their names.
    pub fn daily(&self) -> (PathBuf, &str) {
        let chosen = &self.config.daily_notes;
        let dir = self.folder(chosen, &self.setup.daily_folder, "Daily", Path::new(""));
        (dir, self.setup.daily_format())
    }

    /// Where the daily note of a day is or would be.
    pub fn daily_path(&self, day: NaiveDate) -> PathBuf {
        let (dir, format) = self.daily();
        dir.join(format!("{}.md", date::format(&date::noon(day), format)))
    }

    /// The day that a daily note is for.
    pub fn day_of(&self, path: &Path) -> Option<NaiveDate> {
        let (dir, format) = self.daily();
        let name = path.strip_prefix(dir).ok()?.to_str()?.strip_suffix(".md")?;
        date::read(&name.replace('\\', "/"), format)
    }

    /// The day that a link to a daily note means, also if there is no such note yet.
    fn named_day(&self, target: &str) -> Option<NaiveDate> {
        let format = self.daily().1;
        let last = format.rsplit('/').next().unwrap_or(format);
        self.day_of(&PathBuf::from(format!("{target}.md"))).or_else(|| date::read(target, last))
    }

    /// Finds all daily notes again if the names of notes or the settings changed.
    pub fn find_days(&mut self) {
        let Some(vault) = &self.vault else { return };
        let (dir, format) = self.daily();
        let known = self.days.key.as_ref();
        if known.is_some_and(|k| k.0 == vault.names && k.1 == dir && k.2 == format) {
            return;
        }
        let key = Some((vault.names, dir, format.to_owned()));
        let notes = vault.notes.keys().filter_map(|p| Some((self.day_of(p)?, p.clone())));
        self.days = Days { notes: notes.collect(), key, ..self.days };
    }

    /// The daily notes next to a day. After the last one comes today.
    pub fn days_around(&self, day: NaiveDate) -> (Option<NaiveDate>, Option<NaiveDate>) {
        let today = Local::now().date_naive();
        let before = self.days.notes.range(..day).next_back().map(|d| *d.0);
        let after = self.days.notes.range(day.succ_opt().unwrap_or(day)..).next().map(|d| *d.0);
        (before, after.or((day < today).then_some(today)))
    }

    /// What the note of a day starts with, and where the cursor goes.
    pub fn daily_text(&self, day: NaiveDate) -> (String, Option<usize>) {
        let named = self.setup.daily_template.as_ref().map(|t| {
            let t = t.trim().trim_matches('/');
            PathBuf::from(if t.ends_with(".md") { t.to_owned() } else { format!("{t}.md") })
        });
        let template = named.unwrap_or_else(|| self.template_folder().join("Daily.md"));
        let template = self.vault.as_ref().and_then(|v| v.notes.get(&template));
        let when = if day == Local::now().date_naive() { Local::now() } else { date::noon(day) };
        let text = template.map_or("", |n| n.text.as_str());
        self.fill(text, &stem(&self.daily_path(day)), &when)
    }

    pub fn open_daily(&mut self, day: NaiveDate, to: To) {
        let path = self.daily_path(day);
        let Some(vault) = &self.vault else { return };
        if vault.notes.contains_key(&path) {
            self.open_note(&path, to);
            return;
        }
        let (text, cursor) = self.daily_text(day);
        let dir = path.parent().unwrap_or(Path::new("")).to_owned();
        let today = day == Local::now().date_naive();
        let Some(p) = self.add(&dir, &stem(&path), &text, !today) else { return };
        self.open_note(&p, to);
        self.write();
        if let Some((tab, file)) = self.front() {
            let end = cursor.unwrap_or(file.doc.len());
            tab.view.select(&file.doc, end..end);
        }
    }

    fn fill(&self, text: &str, title: &str, when: &DateTime<Local>) -> (String, Option<usize>) {
        let formats = (
            self.setup.date_format.as_deref().unwrap_or("YYYY-MM-DD"),
            self.setup.time_format.as_deref().unwrap_or("HH:mm"),
        );
        date::fill(text, title, when, formats)
    }

    pub fn insert_template(&mut self, path: &Path) {
        let Some(note) = self.vault.as_ref().and_then(|v| v.notes.get(path)) else { return };
        let Some(title) = self.current().map(stem) else { return };
        let (text, cursor) = self.fill(&note.text, &title, &Local::now());
        self.write();
        let before = self.front().map_or(0, |(t, _)| t.view.sels.last().map_or(0, |s| s.start()));
        self.edit(|n, s| ops::paste(n, s, &text));
        if let Some((tab, file)) = self.front()
            && let Some(at) = cursor
        {
            let at = before + at;
            tab.view.select(&file.doc, at..at);
        }
    }

    /// Renames something, or moves it if the name has folders. Files keep their kind.
    pub fn rename(&mut self, from: &Path, name: &str) {
        let name = name.trim().trim_matches('/');
        let Some(vault) = self.vault.as_ref().filter(|_| !name.is_empty()) else { return };
        let mut to = PathBuf::from(name);
        let same = |ext: &OsStr| to.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        if let Some(ext) = from.extension().filter(|e| !same(e))
            && !vault.folders.iter().any(|f| f == from)
        {
            to = PathBuf::from(format!("{name}.{}", ext.to_string_lossy()));
        }
        self.relocate(from, &to);
    }

    /// Moves a note, file or folder to another path.
    pub fn relocate(&mut self, from: &Path, to: &Path) {
        if to == from || !self.save_all() {
            return;
        }
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.relocate(from, to);
        self.revision += 1;
        if let Some(change) = self.check("Could not move it", result) {
            self.moved(from, to);
            let links = change.texts().len();
            let mut text = match to.parent().filter(|dir| from.parent() != Some(dir)) {
                Some(dir) if dir.as_os_str().is_empty() => "Moved to the top".to_owned(),
                Some(dir) => format!("Moved to {}", dir.display()),
                None => String::new(),
            };
            if links > 0 {
                let and = if text.is_empty() { "Updated" } else { ", updated" };
                let notes = if links == 1 { "note" } else { "notes" };
                text += &format!("{and} links in {links} {notes}");
            }
            // Nobody needs to be told that a name is the one just typed.
            self.done(change, &text);
        }
        self.reload();
        self.remember();
    }

    /// Remembers a change to files, and offers to take it back if there is a text to say.
    fn done(&mut self, change: Change, text: &str) {
        for t in change.texts().iter().filter(|t| is_note(&t.path)) {
            self.keep_version(&t.path, &t.before, Utc::now(), true);
        }
        if let Change::Trash { path, kept } = &change {
            self.trashed.retain(|t| t.0 != *kept);
            self.trashed.push((kept.clone(), path.clone(), Utc::now()));
            self.remember();
        }
        self.changes.push(change);
        if self.changes.len() > 30 {
            self.changes.remove(0);
        }
        if !text.is_empty() {
            self.say(text);
            self.toast.iter_mut().for_each(|t| t.undo = true);
        }
    }

    /// Changes several notes at once.
    pub fn rewrite(&mut self, texts: Vec<Text>, say: impl FnOnce(usize) -> String) {
        let Some(vault) = self.vault.as_mut().filter(|_| !texts.is_empty()) else { return };
        let result = vault.rewrite(texts);
        self.revision += 1;
        if let Some(change) = self.check("Could not change the notes", result) {
            let text = say(change.texts().len());
            self.done(change, &text);
        }
        self.reload();
    }

    /// Writes what was changed in notes that are shown inside of another one.
    pub fn change_inside(&mut self, texts: Vec<Text>) {
        if texts.is_empty() || !self.save_all() {
            return;
        }
        let Some(vault) = &self.vault else { return };
        // They may have been changed somewhere else as well.
        let same = |t: &Text| vault.notes.get(&t.path).is_some_and(|n| n.text == t.before);
        let texts: Vec<Text> = texts.into_iter().filter(same).collect();
        let name = texts.first().map(|t| stem(&t.path)).unwrap_or_default();
        self.rewrite(texts, |_| format!("Changed \"{name}\""));
    }

    /// Takes back the last change to files.
    pub fn undo_files(&mut self) {
        if !self.save_all() {
            return;
        }
        let Some(change) = self.changes.pop() else { return self.say("Nothing to undo") };
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.undo(&change);
        self.revision += 1;
        let Some(left) = self.check("Could not undo this", result) else { return };
        match &change {
            Change::Move { from, to, .. } => self.moved(to, from),
            Change::Trash { path, kept } => {
                self.trashed.retain(|t| t.0 != *kept);
                self.open_note(path, To::NewTab);
            }
            Change::Create { path, .. } => self.forget(path),
            Change::Edit(_) => {}
        }
        self.reload();
        self.remember();
        match left {
            0 => self.say("Undone"),
            1 => self.say("Undone, except in a note that changed since"),
            n => self.say(format!("Undone, except in {n} notes that changed since")),
        }
    }

    /// Renames the note if its title was changed and nobody has noticed yet.
    pub fn finish_title(&mut self) {
        let Some(tab) = self.tab_mut() else { return };
        let (Some(name), Some(path)) = (tab.title.take(), tab.page.note()) else { return };
        let path = path.to_owned();
        let name = name.trim().trim_start_matches('.');
        if !name.is_empty() && name != stem(&path) {
            self.rename(&path, &path.with_file_name(name).to_string_lossy());
        }
    }

    pub fn trash(&mut self, path: &Path) {
        if !self.save_all() {
            return;
        }
        let Some(vault) = self.vault.as_mut() else { return };
        let result = vault.trash(path);
        self.revision += 1;
        if let Some(change) = self.check("Could not move it to the trash", result) {
            let name = if is_note(path) { stem(path) } else { name(path) };
            self.done(change, &format!("Moved \"{name}\" to the trash"));
            self.forget(path);
        }
    }

    /// Creates a copy of a note next to it.
    pub fn duplicate_note(&mut self, path: &Path) {
        if !self.save_all() {
            return;
        }
        let note = self.vault.as_ref().and_then(|v| v.notes.get(path));
        let Some(text) = note.map(|n| n.text.clone()) else { return };
        let dir = path.parent().unwrap_or(Path::new(""));
        if let Some(copy) = self.create(dir, &stem(path), &text) {
            self.open_note(&copy, To::NewTab);
        }
    }

    /// Opens a file that is not a note with the application the desktop has for it.
    pub fn open_file(&mut self, path: &Path) {
        let Some(vault) = &self.vault else { return };
        let opened = system::open(&vault.abs(path));
        self.check("Could not open the file", opened);
    }

    pub fn show(&mut self, overlay: Overlay) {
        if matches!(overlay, Overlay::History(_) | Overlay::Trash) {
            self.open_past(&overlay);
        }
        self.query = match &overlay {
            Overlay::Rename(p) => stem(p),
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
        self.pick(ctx, |dialog| {
            Picked::Folder(dialog.set_title("Open a folder of notes").pick_folder())
        });
    }

    /// Shows a file dialog without blocking the window.
    fn pick(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce(rfd::FileDialog) -> Picked + Send + 'static,
    ) {
        if self.picker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.picker = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f(rfd::FileDialog::new()));
            ctx.request_repaint();
        });
    }

    /// Runs an editing command on the note in front.
    pub fn edit(&mut self, f: impl FnOnce(&Note, &[Sel]) -> Edit) {
        let now = self.now;
        let Some((tab, file)) = self.front() else { return };
        if tab.look == Look::Read {
            return;
        }
        if tab.view.edit(&mut file.doc, now, f) {
            file.touch();
        }
        self.focus_editor = true;
    }

    /// Pastes text with the formatting it was copied with. The editor pastes everything else.
    pub fn paste(&mut self, ui: &egui::Ui) {
        let pasted = |e: &Event| matches!(e, Event::Paste(_));
        if self.overlay.is_some() || !ui.input(|i| i.events.iter().any(pasted)) {
            return;
        }
        let wanted = self.plain_paste.take().is_some_and(|t| self.now - t < 1.0);
        let waiting = wanted || self.focus_editor;
        let Some((tab, file)) = self.front() else { return };
        let focused = ui.memory(|m| m.focused());
        let ready = focused == Some(tab.view.id) || focused.is_none() && waiting;
        if tab.look == Look::Read || !ready {
            return;
        }
        let text = ui.input(|i| {
            i.events
                .iter()
                .find_map(|e| if let Event::Paste(t) = e { Some(t.clone()) } else { None })
        });
        let Some(text) = text else { return };
        let mut rich = None;
        if let [s] = tab.view.sels[..]
            && !wanted
        {
            let model = file.doc.model();
            let code = model.lines[model.line_of(s.start())].verbatim();
            let html = if code { None } else { clip::html() };
            // Cells of a spreadsheet have their own way into a table, unless there are links.
            let cells = table::from_cells(&text).is_some();
            let html = html.filter(|h| !cells || h.contains("href="));
            rich = html.filter(|h| html::same_text(h, &text)).and_then(|h| html::to_markdown(&h));
        }
        if !wanted && rich.is_none() {
            return;
        }
        ui.input_mut(|i| i.events.retain(|e| !pasted(e)));
        self.edit(|n, s| match (&rich, s) {
            (Some(rich), [s]) => ops::paste_blocks(n, *s, rich),
            _ => ops::paste_plain(s, &text),
        });
    }

    /// Changes the table the cursor is in.
    pub fn reshape(&mut self, shape: table::Shape) {
        self.edit(|n, s| {
            let at = s.last().map_or(0, |s| s.head);
            table::reshape(n, at, shape).unwrap_or(Edit::new(Vec::new()))
        });
    }

    /// Inserts a block on lines of its own, with the cursor `at` bytes into it.
    pub fn insert_block(&mut self, block: &str, at: usize) {
        self.edit(|n, s| ops::insert_block(n, s.last().copied().unwrap_or_default(), block, at));
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        let view = self.tab().map(|t| t.view.id);
        // Text fields outside the note keep the keys that would change the note.
        let elsewhere = ctx.memory(|m| m.focused()).is_some_and(|f| Some(f) != view);
        for (cmd, _, keys) in COMMANDS {
            let Some((m, k)) = keys.filter(|_| !(elsewhere && cmd.edits())) else { continue };
            if let Some(held) = ctx.input_mut(|i| take(i, m, k))
                && (!held || cmd.repeats())
            {
                self.run(*cmd, ctx);
            }
        }
        for (button, back) in [(PointerButton::Extra1, true), (PointerButton::Extra2, false)] {
            if ctx.input(|i| i.pointer.button_pressed(button)) {
                self.travel(back);
            }
        }
        for (i, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6]
            .into_iter()
            .chain([Key::Num7, Key::Num8, Key::Num9])
            .enumerate()
        {
            let n = self.panes[self.focus].tabs.len();
            if ctx.input_mut(|x| take(x, ALT, key)).is_some() && i < n {
                self.panes[self.focus].active = i;
                self.focus_editor = true;
            }
        }
    }

    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        if self.vault.is_none() && !matches!(cmd, Cmd::OpenVault | Cmd::Theme) {
            return;
        }
        self.finish_title();
        let current = self.current().map(Path::to_owned);
        match cmd {
            Cmd::NewNote => {
                let last = current.or_else(|| self.recent.first().cloned()).unwrap_or_default();
                let dir = match self.setup.new_notes.as_deref() {
                    Some("root") => PathBuf::new(),
                    Some("folder") => {
                        let folder = self.setup.new_notes_folder.as_deref().unwrap_or("/");
                        obsidian::folder(folder, &last)
                    }
                    _ => last.parent().unwrap_or(Path::new("")).to_owned(),
                };
                self.new_note(&dir);
            }
            Cmd::QuickOpen => self.show(Overlay::Switcher),
            Cmd::Headings => self.show(Overlay::Headings),
            Cmd::Palette => self.show(Overlay::Commands),
            Cmd::Template => self.show(Overlay::Templates),
            Cmd::Settings => self.show(Overlay::Settings),
            Cmd::Search => {
                self.config.left = true;
                self.side = Side::Search;
                self.search.focus = true;
            }
            Cmd::Find if self.on_page(&Page::Tasks) => {
                self.tasks.focus_filter = true;
            }
            Cmd::Find | Cmd::Replace => self.open_find(cmd == Cmd::Replace),
            Cmd::FindNext | Cmd::FindPrevious => self.find_next(cmd == Cmd::FindPrevious),
            Cmd::Daily => self.open_daily(Local::now().date_naive(), To::Reuse),
            Cmd::DayBefore | Cmd::DayAfter => {
                self.find_days();
                let day = current.and_then(|p| self.day_of(&p));
                let (before, after) = self.days_around(day.unwrap_or(Local::now().date_naive()));
                match if cmd == Cmd::DayBefore { before } else { after } {
                    Some(day) => self.open_daily(day, To::Reuse),
                    None => self.say("There is no other daily note"),
                }
            }
            Cmd::Calendar => {
                self.config.calendar = !(self.config.calendar && self.config.left);
                self.config.left |= self.config.calendar;
            }
            Cmd::Graph | Cmd::Tasks => {
                let page = if cmd == Cmd::Graph { Page::Graph } else { Page::Tasks };
                // The same key goes back to the note.
                if self.on_page(&page) {
                    self.close_tab(self.focus, self.panes[self.focus].active);
                } else {
                    self.open(page, To::NewTab);
                }
            }
            // New tabs look like the one before, so this is also remembered for the first one.
            Cmd::Read | Cmd::Source => {
                let Some(tab) = self.tab_mut() else { return };
                let look = if cmd == Cmd::Read { Look::Read } else { Look::Source };
                tab.look = if tab.look == look { Look::Live } else { look };
                self.config.look = tab.look;
                self.focus_editor = true;
            }
            Cmd::Save => {
                if self.save_all() {
                    self.say("Saved");
                }
            }
            Cmd::Rename => {
                if let Some(p) = self.chosen_in_tree(ctx) {
                    self.rename_in_tree(&p);
                } else if let Some(p) = current {
                    self.show(Overlay::Rename(p));
                }
            }
            Cmd::Move => {
                if let Some(p) = self.chosen_in_tree(ctx).or(current) {
                    self.show(Overlay::Move(p));
                }
            }
            Cmd::Bookmark => {
                let Some(path) = current else { return };
                self.bookmark(Bookmark::File(path.clone()));
                let on = self.bookmarked(&Bookmark::File(path));
                self.say(if on { "Bookmark added" } else { "Bookmark removed" });
            }
            Cmd::CopyNote => {
                if let Some(p) = current {
                    self.duplicate_note(&p);
                }
            }
            Cmd::Files => self.enter_tree(ctx),
            Cmd::Trash => {
                if let Some(p) = current {
                    self.trash(&p);
                }
            }
            Cmd::UndoFiles => self.undo_files(),
            Cmd::History => {
                if let Some(p) = current {
                    self.show(Overlay::History(p));
                }
            }
            Cmd::OpenTrash => self.show(Overlay::Trash),
            Cmd::NewTab => _ = self.open(Page::Start, To::NewTab),
            Cmd::CloseTab => self.close_tab(self.focus, self.panes[self.focus].active),
            Cmd::ReopenTab => self.reopen_tab(),
            Cmd::NextTab | Cmd::PreviousTab => self.step_tab(cmd == Cmd::PreviousTab),
            Cmd::PinTab => {
                if let Some(t) = self.tab_mut() {
                    t.pinned = !t.pinned;
                }
                self.remember();
            }
            Cmd::Split => {
                if let Some(page) = self.tab().map(|t| t.page.clone()) {
                    self.open(page, To::Side);
                }
            }
            Cmd::OtherPane => {
                self.focus = (self.focus + 1) % self.panes.len();
                self.focus_editor = true;
            }
            Cmd::Back => self.travel(true),
            Cmd::Forward => self.travel(false),
            Cmd::Bold => self.edit(|n, s| ops::toggle(n, s, Mark::Bold)),
            Cmd::Italic => self.edit(|n, s| ops::toggle(n, s, Mark::Italic)),
            Cmd::Strike => self.edit(|n, s| ops::toggle(n, s, Mark::Strike)),
            Cmd::Highlight => self.edit(|n, s| ops::toggle(n, s, Mark::Highlight)),
            Cmd::Code => self.edit(|n, s| ops::toggle(n, s, Mark::Code)),
            Cmd::Underline => self.edit(|n, s| ops::toggle(n, s, Mark::Underline)),
            Cmd::Math => self.edit(|n, s| ops::toggle(n, s, Mark::Math)),
            Cmd::Comment => self.edit(|n, s| ops::toggle(n, s, Mark::Comment)),
            Cmd::Link => {
                let chosen = self.front().and_then(|(t, f)| match t.view.sels[..] {
                    [s] if !s.is_empty() => Some(f.doc.text()[s.range()].to_owned()),
                    _ => None,
                });
                self.edit(ops::link);
                self.link_text = chosen;
            }
            Cmd::Text => self.edit(|n, s| ops::turn(n, s, Turn::Text)),
            Cmd::Heading(k) => self.edit(|n, s| ops::turn(n, s, Turn::Heading(k))),
            Cmd::Bullets => self.edit(|n, s| ops::turn(n, s, Turn::Bullet)),
            Cmd::Numbers => self.edit(|n, s| ops::turn(n, s, Turn::Number)),
            Cmd::Quote => self.edit(|n, s| ops::turn(n, s, Turn::Quote)),
            Cmd::Task => {
                let how = self.ticking();
                self.edit(|n, s| ops::toggle_task(n, s, how));
            }
            Cmd::Due | Cmd::Repeat => {
                self.ask_rule = cmd == Cmd::Repeat;
                if current.is_some() {
                    self.write();
                }
                self.edit(|n, s| match s.last().map(|s| n.model.line_of(s.head)) {
                    Some(i) if !matches!(n.model.lines[i].role, Role::Item(m) if m.task.is_some()) => {
                        ops::turn(n, s, Turn::Task)
                    }
                    _ => Edit::new(Vec::new()),
                });
                let page = self.tab().map(|t| &t.page);
                self.ask_due = page.is_some_and(|p| matches!(p, Page::Note(_) | Page::Tasks));
            }
            Cmd::CodeBlock => self.edit(ops::code_block),
            Cmd::Callout => self.insert_block("> [!note] \n> ", 10),
            Cmd::Table => {
                let (text, at) = table::blank(3, 2);
                self.insert_block(&text, at);
            }
            Cmd::Divider => self.insert_block("---\n", 4),
            Cmd::MoveUp | Cmd::MoveDown => self.edit(|n, s| {
                let sel = s.last().copied().unwrap_or_default();
                ops::move_lines(n, sel, cmd == Cmd::MoveDown).unwrap_or(Edit::new(Vec::new()))
            }),
            Cmd::Duplicate => self.edit(ops::duplicate),
            Cmd::DeleteLine => self.edit(ops::delete_lines),
            Cmd::SelectNext => {
                if let Some((tab, file)) = self.front() {
                    tab.view.select_next(&file.doc);
                }
            }
            Cmd::FoldAll | Cmd::UnfoldAll => {
                if let Some((tab, file)) = self.front() {
                    tab.view.fold_all(&file.doc, cmd == Cmd::FoldAll);
                }
            }
            Cmd::PastePlain => {
                self.plain_paste = Some(self.now);
                self.focus_editor |= ctx.memory(|m| m.focused().is_none());
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            Cmd::Attach => self.pick(ctx, |dialog| {
                Picked::Files(dialog.set_title("Insert a picture or file").pick_files())
            }),
            Cmd::LeftPanel => self.config.left = !self.config.left,
            Cmd::RightPanel => self.config.right = !self.config.right,
            Cmd::Theme => self.set_theme(ctx, !self.config.dark),
            Cmd::OpenVault => self.pick_folder(ctx),
        }
    }
}
