//! Everything that can be done with a key or by its name.

use eframe::egui::{self, Event, Key, Modifiers};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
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
    Export,
    Print,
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
    Extract,
    FoldAll,
    UnfoldAll,
    Template,
    Property,
    Spelling,
    Attach,
    CopyFormatted,
    PastePlain,
    LeftPanel,
    RightPanel,
    Map,
    Theme,
    DarkPages,
    Larger,
    Smaller,
    UsualSize,
    Settings,
    Sync,
    OpenVault,
}

impl Cmd {
    /// The name in the settings.
    pub fn id(self) -> String {
        format!("{self:?}")
    }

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
            || self == Property
            || matches!(self, MoveUp | MoveDown | Duplicate | DeleteLine | SelectNext | Extract)
    }

    /// Commands that go on while their key is held down.
    pub fn repeats(self) -> bool {
        use Cmd::*;
        matches!(self, MoveUp | MoveDown | Duplicate | DeleteLine | SelectNext)
            || matches!(self, NextTab | PreviousTab | Back | Forward | FindNext | FindPrevious)
            || matches!(self, Larger | Smaller)
    }
}

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
const ALT: Modifiers = Modifiers::ALT;
const ALT_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::ALT };

/// On a Mac, Option and a letter write another letter, such as `ć`, and some keys with Cmd belong to
/// the system. These commands have other shortcuts there.
const MAC: bool = cfg!(all(target_os = "macos", not(test)));

const fn on(mac: (Modifiers, Key), other: (Modifiers, Key)) -> Shortcut {
    Some(if MAC { mac } else { other })
}

pub type Shortcut = Option<(Modifiers, Key)>;

/// Every command with its label and the shortcut it has at first.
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
    (Cmd::Replace, "Find and replace in note", on((CTRL_ALT, Key::F), (CTRL, Key::H))),
    (Cmd::FindNext, "Next match", Some((Modifiers::NONE, Key::F3))),
    (Cmd::FindPrevious, "Previous match", Some((Modifiers::SHIFT, Key::F3))),
    (Cmd::Graph, "Open graph", Some((CTRL, Key::G))),
    (Cmd::Read, "Switch between reading and writing", Some((CTRL, Key::E))),
    (Cmd::Source, "Show or hide Markdown source", Some((CTRL_SHIFT, Key::E))),
    (Cmd::Back, "Go back", on((CTRL, Key::OpenBracket), (ALT, Key::ArrowLeft))),
    (Cmd::Forward, "Go forward", on((CTRL, Key::CloseBracket), (ALT, Key::ArrowRight))),
    (Cmd::Export, "Export as a web page", None),
    (Cmd::Print, "Print or save as PDF", None),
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
    (Cmd::Due, "Set the date a task is due", on((CTRL, Key::J), (ALT, Key::D))),
    (Cmd::Repeat, "Set how often a task comes back", None),
    (Cmd::Bullets, "Bulleted list", Some((CTRL_SHIFT, Key::Num8))),
    (Cmd::Numbers, "Numbered list", Some((CTRL_SHIFT, Key::Num7))),
    (Cmd::Quote, "Quote", Some((CTRL_SHIFT, Key::Num9))),
    (Cmd::CodeBlock, "Insert code block", Some((CTRL_SHIFT, Key::C))),
    (Cmd::Callout, "Insert callout", None),
    (Cmd::Table, "Insert table", None),
    (Cmd::Divider, "Insert divider", None),
    (Cmd::Template, "Insert template", on((CTRL_ALT, Key::T), (ALT, Key::T))),
    (Cmd::Property, "Add a property", Some((CTRL, Key::Semicolon))),
    (Cmd::Attach, "Insert picture or file", None),
    (Cmd::Spelling, "Correct the next misspelled word", Some((Modifiers::NONE, Key::F7))),
    (Cmd::CopyFormatted, "Copy with formatting", on((CTRL_ALT, Key::C), (ALT, Key::C))),
    (Cmd::PastePlain, "Paste without formatting", Some((CTRL_SHIFT, Key::V))),
    (Cmd::MoveUp, "Move lines up", Some((ALT, Key::ArrowUp))),
    (Cmd::MoveDown, "Move lines down", Some((ALT, Key::ArrowDown))),
    (Cmd::Duplicate, "Duplicate lines", Some((ALT_SHIFT, Key::ArrowDown))),
    (Cmd::DeleteLine, "Delete lines", Some((CTRL_SHIFT, Key::K))),
    (Cmd::SelectNext, "Select next occurrence", Some((CTRL, Key::D))),
    (Cmd::Extract, "Move the text or section to a new note", Some((CTRL_SHIFT, Key::N))),
    (Cmd::FoldAll, "Fold all sections", Some((CTRL_ALT, Key::OpenBracket))),
    (Cmd::UnfoldAll, "Unfold all sections", Some((CTRL_ALT, Key::CloseBracket))),
    (Cmd::LeftPanel, "Show or hide left panel", Some((CTRL_SHIFT, Key::L))),
    (Cmd::RightPanel, "Show or hide right panel", Some((CTRL_SHIFT, Key::R))),
    (Cmd::Map, "Show or hide the map of links", None),
    (Cmd::Theme, "Switch light and dark theme", None),
    (Cmd::DarkPages, "Switch white and dark pages of PDF files", None),
    (Cmd::Larger, "Make everything larger", Some((CTRL, Key::Equals))),
    (Cmd::Smaller, "Make everything smaller", Some((CTRL, Key::Minus))),
    (Cmd::UsualSize, "Show everything in its usual size", Some((CTRL, Key::Num0))),
    (Cmd::Settings, "Settings", Some((CTRL, Key::Comma))),
    (Cmd::Sync, "Sync notes with other devices", None),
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
        Cmd::Extract => "extract split refactor selection own page",
        Cmd::Files => "explorer sidebar",
        Cmd::Replace => "substitute",
        Cmd::Graph => "map network links",
        Cmd::Map => "local graph neighbours around connected",
        Cmd::Read => "preview view mode edit",
        Cmd::Source => "raw code view mode",
        Cmd::Split | Cmd::OtherPane => "split window column pane",
        Cmd::PinTab => "lock keep",
        Cmd::Rename => "change name title",
        Cmd::Trash => "delete remove",
        Cmd::UndoFiles => "restore take back delete",
        Cmd::History => "versions recovery restore snapshots changes",
        Cmd::OpenTrash => "deleted removed restore bin recycle",
        Cmd::Export => "html save share publish",
        Cmd::Print => "paper printer export",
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
        Cmd::Property => "metadata yaml frontmatter field",
        Cmd::Attach => "image embed attachment photo",
        Cmd::Spelling => "spelling spell check typo dictionary",
        Cmd::CopyFormatted => "rich text html mail word document",
        Cmd::PastePlain => "plain text clipboard insert unformatted",
        Cmd::SelectNext => "multiple cursors",
        Cmd::FoldAll => "collapse close",
        Cmd::UnfoldAll => "expand open",
        Cmd::LeftPanel | Cmd::RightPanel => "sidebar toggle hide",
        Cmd::Theme => "dark mode appearance colors",
        Cmd::DarkPages => "invert night paper",
        Cmd::Larger | Cmd::Smaller | Cmd::UsualSize => "zoom scale interface",
        Cmd::Settings => "preferences options configuration keys shortcuts",
        Cmd::Sync => "server connect share cloud computer",
        Cmd::OpenVault => "vault switch change",
        _ => "",
    }
}

thread_local! {
    /// Shortcuts that were changed in the settings.
    static CHANGED: RefCell<HashMap<Cmd, Shortcut>> = RefCell::default();
}

/// Takes over the shortcuts from the settings. What is not known there is left out.
pub fn set_keys(changed: &BTreeMap<String, String>) {
    let known = |c: &(Cmd, &str, Shortcut)| Some((c.0, parse(changed.get(&c.0.id())?)?));
    let keys = COMMANDS.iter().filter_map(known).collect();
    CHANGED.with(|c| *c.borrow_mut() = keys);
}

/// The keys for a command, if it has any.
pub fn keys(cmd: Cmd) -> Shortcut {
    let changed = CHANGED.with(|c| c.borrow().get(&cmd).copied());
    changed.unwrap_or_else(|| usual_keys(cmd))
}

/// The keys a command has if nobody changes them.
pub fn usual_keys(cmd: Cmd) -> Shortcut {
    COMMANDS.iter().find(|c| c.0 == cmd).and_then(|c| c.2)
}

/// What is held to go to a tab by its number.
pub const TAB: Modifiers = if MAC { CTRL_ALT } else { ALT };

pub fn shortcut_text(cmd: Cmd) -> String {
    keys(cmd).map_or(String::new(), |k| shown(&parts(k).join("+")))
}

/// Names keys as they are named on the keyboard. The settings call them the same everywhere.
pub fn shown(keys: &str) -> String {
    if MAC { mac(keys) } else { keys.to_owned() }
}

fn mac(keys: &str) -> String {
    keys.replace("Ctrl", "Cmd").replace("Alt", "Option")
}

/// Symbols are easier to recognize than their names.
const SYMBOLS: [(Key, &str); 15] = [
    (Key::ArrowLeft, "Left"),
    (Key::ArrowRight, "Right"),
    (Key::ArrowUp, "Up"),
    (Key::ArrowDown, "Down"),
    (Key::Backslash, "\\"),
    (Key::Backtick, "`"),
    (Key::OpenBracket, "["),
    (Key::CloseBracket, "]"),
    (Key::Comma, ","),
    (Key::Period, "."),
    (Key::Slash, "/"),
    (Key::Semicolon, ";"),
    (Key::Quote, "'"),
    (Key::Minus, "-"),
    (Key::Equals, "="),
];

/// The names of the keys that are pressed together.
pub fn parts((m, k): (Modifiers, Key)) -> Vec<&'static str> {
    let held = [(m.command || m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")];
    let mut parts: Vec<&str> = held.into_iter().filter(|h| h.0).map(|h| h.1).collect();
    parts.push(SYMBOLS.iter().find(|s| s.0 == k).map_or(k.name(), |s| s.1));
    parts
}

/// Reads what `parts` joined with `+` looks like. An empty text means that there are no keys.
pub fn parse(text: &str) -> Option<Shortcut> {
    if text.is_empty() {
        return Some(None);
    }
    let mut m = Modifiers::NONE;
    let mut rest = text;
    while let Some((name, more)) = rest.split_once('+').filter(|r| !r.1.is_empty()) {
        match name {
            "Ctrl" => m |= CTRL,
            "Alt" => m |= ALT,
            "Shift" => m |= Modifiers::SHIFT,
            _ => return None,
        }
        rest = more;
    }
    let symbol = SYMBOLS.iter().find(|s| s.1 == rest).map(|s| s.0);
    Some(Some((m, symbol.or_else(|| Key::from_name(rest))?)))
}

/// What was pressed, if a command can have it. Keys for typing and moving stay as they are.
pub fn pressed(e: &Event) -> Option<Result<(Modifiers, Key), &'static str>> {
    let Event::Key { key, physical_key, pressed: true, modifiers: m, .. } = *e else {
        // These arrive as something else.
        let taken = matches!(e, Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_));
        return taken.then_some(Err("These keys copy and paste"));
    };
    // With Shift some keys stand for another symbol.
    let letter = |k: Key| k.name().len() == 1;
    let key = physical_key.filter(|p| m.shift && !letter(key) && !letter(*p)).unwrap_or(key);
    let ctrl = m.command || m.ctrl;
    let mut held = if ctrl { CTRL } else { Modifiers::NONE };
    (held.alt, held.shift) = (m.alt, m.shift);
    let function = key.name().len() > 1 && key.name().starts_with('F') && key != Key::F;
    let moves = matches!(
        key,
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End
    ) || matches!(key, Key::Backspace | Key::Delete | Key::Enter | Key::Space);
    Some(if !ctrl && !m.alt && !function {
        Err(if MAC {
            "Keys that write need Cmd or Option"
        } else {
            "Keys that write need Ctrl or Alt"
        })
    } else if ctrl && !m.alt && (moves || matches!(key, Key::Z | Key::Y | Key::A)) {
        Err("These keys are needed for writing")
    } else if key == Key::Escape {
        Err("Escape always closes something")
    } else {
        Ok((held, key))
    })
}

/// Takes a key press out of the input. Unlike egui, this wants exactly these modifiers.
/// Returns whether the key was pressed and whether it was only being held down.
pub fn take(input: &mut egui::InputState, m: Modifiers, k: Key) -> Option<bool> {
    let mut found = None;
    input.events.retain(|e| {
        let Event::Key { key, physical_key, pressed: true, modifiers: x, repeat } = e else {
            return true;
        };
        let ctrl = |m: &Modifiers| m.command || m.ctrl;
        // Shift turns symbols into others, such as `\` into `|`. Letters and digits have short names.
        let symbol = m.shift && k.name().len() > 1 && *physical_key == Some(k);
        // On most keyboards plus and equals are one key.
        let plus = k == Key::Equals && *key == Key::Plus;
        let same = (*key == k || symbol || plus)
            && x.alt == m.alt
            && (x.shift == m.shift || plus)
            && ctrl(x) == ctrl(&m);
        if same {
            found = Some(*repeat);
        }
        !same
    });
    if MAC && m.alt && found.is_some() {
        // The letter that these keys write is not wanted.
        input.events.retain(|e| !matches!(e, Event::Text(_)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_can_be_written_down_and_read() {
        for (cmd, _, keys) in COMMANDS {
            let text = keys.map_or(String::new(), |k| parts(k).join("+"));
            assert_eq!(parse(&text), Some(*keys), "{cmd:?} {text}");
        }
        assert_eq!(parse("Ctrl++"), Some(Some((CTRL, Key::Plus))));
        assert_eq!(parse("Ctrl+"), None);
        assert_eq!(parse("Strg+A"), None);
        assert_eq!(parse("Ctrl+Nothing"), None);
        let ids: std::collections::HashSet<_> = COMMANDS.iter().map(|c| c.0.id()).collect();
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn keys_have_the_names_that_are_on_them() {
        assert_eq!(mac("Ctrl+Alt+F"), "Cmd+Option+F");
        assert_eq!(shown("Ctrl+Alt+F"), "Ctrl+Alt+F");
    }

    #[test]
    fn no_two_commands_have_the_same_keys() {
        let mut seen = HashMap::new();
        for (cmd, _, keys) in COMMANDS {
            if let Some(keys) = keys {
                let text = parts(*keys).join("+");
                assert_eq!(seen.insert(text.clone(), *cmd), None, "{text}");
            }
        }
    }

    #[test]
    fn keys_for_writing_cannot_be_taken() {
        let press = |modifiers, key, physical| {
            let physical_key = Some(physical);
            let e = Event::Key { key, physical_key, pressed: true, repeat: false, modifiers };
            pressed(&e).unwrap().map(|k| parts(k).join("+"))
        };
        assert_eq!(press(CTRL_SHIFT, Key::Pipe, Key::Backslash), Ok("Ctrl+Shift+\\".into()));
        assert_eq!(press(Modifiers::NONE, Key::F5, Key::F5), Ok("F5".into()));
        assert_eq!(press(ALT, Key::ArrowUp, Key::ArrowUp), Ok("Alt+Up".into()));
        assert!(press(Modifiers::NONE, Key::A, Key::A).is_err());
        assert!(press(Modifiers::SHIFT, Key::F, Key::F).is_err());
        assert!(press(CTRL, Key::Z, Key::Z).is_err());
        assert!(press(CTRL, Key::ArrowLeft, Key::ArrowLeft).is_err());
        assert!(pressed(&Event::Copy).unwrap().is_err());
        assert!(pressed(&Event::Text("a".into())).is_none());
    }

    #[test]
    fn changed_shortcuts_replace_the_usual_ones() {
        let changed = [("Bold", "Ctrl+Shift+Y"), ("Italic", ""), ("Gone", "F9"), ("Table", "F?")];
        set_keys(&changed.map(|(a, b)| (a.to_owned(), b.to_owned())).into());
        assert_eq!(shortcut_text(Cmd::Bold), "Ctrl+Shift+Y");
        assert_eq!((keys(Cmd::Italic), keys(Cmd::Table)), (None, None));
        assert_eq!(shortcut_text(Cmd::Link), "Ctrl+K");
        set_keys(&BTreeMap::new());
        assert_eq!(shortcut_text(Cmd::Bold), "Ctrl+B");
    }
}
