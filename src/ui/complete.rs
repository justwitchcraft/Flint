//! Suggestions while writing: notes and headings to link to, tags, emoji and blocks to insert.

use crate::app::App;
use crate::buffer::{Change, Edit, Kind as How, Sel};
use crate::cmd::Cmd;
use crate::date;
use crate::edit::blocks::Role;
use crate::edit::ops::{self, Turn};
use crate::edit::{Doc, Look, headings, mix, table};
use crate::emoji;
use crate::fit::{GUESS, Query};
use crate::repeat::{COMMON, Rule};
use crate::tasks::{self, Said, When};
use crate::vault::{Note, Vault};
use chrono::{Days, Local, NaiveDate};
use eframe::egui::{
    self, Align2, Event, FontId, Frame, Key, Modifiers, Rect, ScrollArea, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::ops::Range;
use std::path::Path;

const ROWS: usize = 9;

/// How many of the emoji that were used last are remembered.
const USED: usize = 24;

/// What is being typed at the cursor.
#[derive(Clone, Debug, PartialEq, Hash)]
enum Kind {
    Link {
        embed: bool,
    },
    /// A heading of the note with this name, or of the same note if it is empty.
    Heading(String),
    Tag,
    /// A day after `@`. In a task it becomes its due date, elsewhere a link to a daily note.
    Day {
        task: bool,
    },
    /// The name of an emoji after `:`.
    Emoji,
    /// `/` on an empty line or after a space.
    Slash,
}

/// What choosing a suggestion does.
#[derive(Clone, Debug)]
enum Put {
    /// Finishes a link with this text.
    Link(String),
    Text(String),
    Emoji(&'static str),
    /// Shows all emoji to choose from.
    Emojis,
    Turn(Turn),
    /// A block and where in it the cursor goes.
    Block(String, usize),
    Run(Cmd),
    /// Makes the task come back by this rule.
    Repeat(String),
}

#[derive(Clone, Debug)]
struct Item {
    icon: &'static str,
    label: String,
    detail: String,
    put: Put,
}

#[derive(Default)]
pub struct Complete {
    kind: Option<Kind>,
    /// Where the text begins that is being completed.
    from: usize,
    /// Hash of everything the suggestions depend on.
    key: u64,
    items: Vec<Item>,
    selected: usize,
    /// Suggestions for this place were turned down with Escape.
    closed: Option<usize>,
    /// Emoji were asked for here, so they are shown before a letter is typed.
    asked: Option<usize>,
    /// The note and the version of its text in the last frame.
    seen: (u64, u64),
}

/// Finds out what is being typed. Returns its kind, where it starts and the text so far.
fn typing(doc: &Doc, at: usize) -> Option<(Kind, usize, &str)> {
    let m = doc.model();
    let l = m.lines[m.line_of(at)];
    if l.verbatim() || matches!(l.role, Role::Comment | Role::Front) {
        return None;
    }
    let before = &doc.text()[l.start..at];
    if before.matches('`').count() % 2 == 1 {
        // This is code.
        return None;
    }
    if let Some(i) = before.rfind("[[")
        && !before[i..].contains("]]")
    {
        let typed = &before[i + 2..];
        if typed.contains('|') {
            return None;
        }
        return Some(match typed.split_once('#') {
            Some((note, _)) => {
                let last = typed.rfind('#').map_or(0, |h| h + 1);
                (Kind::Heading(note.trim().to_owned()), l.start + i + 2 + last, &typed[last..])
            }
            None => (Kind::Link { embed: before[..i].ends_with('!') }, l.start + i + 2, typed),
        });
    }
    let free = |i: usize| before[..i].chars().next_back().is_none_or(|c| " \t([{>".contains(c));
    if let Some(i) = before.rfind('#').filter(|i| free(*i)) {
        let typed = &before[i + 1..];
        let word = typed.chars().all(|c| c.is_alphanumeric() || "_-/".contains(c));
        if word && !typed.is_empty() {
            return Some((Kind::Tag, l.start + i + 1, typed));
        }
    }
    if let Some(i) = before.rfind('@').filter(|i| free(*i) || l.start + i == l.content) {
        let typed = &before[i + 1..];
        let fits = |c: char| c.is_alphanumeric() || " .,-".contains(c);
        // Rules such as `every 2 weeks on friday` are longer than the words for a day.
        let room = if typed.starts_with("ev") { 48 } else { 24 };
        if typed.len() < room && !typed.starts_with(' ') && typed.chars().all(fits) {
            let task = matches!(l.role, Role::Item(m) if m.task.is_some());
            return Some((Kind::Day { task }, l.start + i + 1, typed));
        }
    }
    if let Some(i) = before.rfind(':').filter(|i| free(*i) || l.start + i == l.content) {
        let typed = &before[i + 1..];
        if typed.chars().all(|c| c.is_alphanumeric() || "_+-".contains(c)) {
            return Some((Kind::Emoji, l.start + i + 1, typed));
        }
    }
    let i = before.rfind('/').filter(|i| free(*i) || l.start + i == l.content)?;
    let typed = &before[i + 1..];
    let word = typed.chars().count() < 18 && typed.chars().all(|c| c.is_alphanumeric() || c == ' ');
    let fits = word && !typed.starts_with(' ') && !l.table() && l.role != Role::Property;
    fits.then_some((Kind::Slash, l.start + i + 1, typed))
}

/// Blocks that can be inserted, with other words they can be found by.
fn blocks() -> Vec<(Item, &'static str)> {
    let item = |icon, label: &str, put| {
        let (label, detail) = (label.to_owned(), String::new());
        Item { icon, label, detail, put }
    };
    let callout = |icon, label, kind: &str| {
        let text = format!("> [!{kind}] ");
        item(icon, label, Put::Block(text.clone() + "\n> ", text.len()))
    };
    let now = |pattern| crate::date::format(&chrono::Local::now(), pattern);
    let (date, time) = (now("YYYY-MM-DD"), now("HH:mm"));
    let (grid, at) = table::blank(3, 2);
    let diagram = "```mermaid\nflowchart LR\n    Start --> End\n```";
    let at_name = diagram.len() - "\n```".len();
    let search = "```query\n\n```".to_owned();
    vec![
        (item(icon::TEXT_H_ONE, "Heading 1", Put::Turn(Turn::Heading(1))), "h1 title"),
        (item(icon::TEXT_H_TWO, "Heading 2", Put::Turn(Turn::Heading(2))), "h2"),
        (item(icon::TEXT_H_THREE, "Heading 3", Put::Turn(Turn::Heading(3))), "h3"),
        (item(icon::CHECK_SQUARE, "Task list", Put::Turn(Turn::Task)), "todo checkbox"),
        (item(icon::LIST_BULLETS, "Bulleted list", Put::Turn(Turn::Bullet)), "unordered"),
        (item(icon::LIST_NUMBERS, "Numbered list", Put::Turn(Turn::Number)), "ordered"),
        (item(icon::TABLE, "Table", Put::Block(grid, at)), "grid"),
        (item(icon::CODE_BLOCK, "Code block", Put::Block("```\n\n```".into(), 3)), "fence"),
        (item(icon::QUOTES, "Quote", Put::Turn(Turn::Quote)), "blockquote"),
        (callout(icon::INFO, "Note callout", "note"), "box info"),
        (callout(icon::LIGHTBULB, "Tip callout", "tip"), "box hint"),
        (callout(icon::WARNING, "Warning callout", "warning"), "box caution"),
        (callout(icon::QUESTION, "Question callout", "question"), "box faq"),
        (item(icon::MINUS, "Divider", Put::Block("---\n".into(), 4)), "line rule hr"),
        (item(icon::LINK, "Link to a note", Put::Run(Cmd::Link)), "wikilink"),
        (item(icon::IMAGE, "Picture or file", Put::Run(Cmd::Attach)), "image attachment pdf"),
        (item(icon::FUNCTION, "Math block", Put::Block("$$\n\n$$".into(), 3)), "latex formula"),
        (
            item(icon::FLOW_ARROW, "Diagram", Put::Block(diagram.into(), at_name)),
            "mermaid flowchart",
        ),
        (item(icon::MAGNIFYING_GLASS, "Search results", Put::Block(search, 9)), "query embed list"),
        (item(icon::CALENDAR_CHECK, "Due date", Put::Run(Cmd::Due)), "deadline task"),
        (item(icon::ARROWS_CLOCKWISE, "Repeat", Put::Run(Cmd::Repeat)), "recurring task every"),
        (item(icon::SMILEY, "Emoji", Put::Emojis), "smiley face icon"),
        (item(icon::CALENDAR_BLANK, "Today's date", Put::Text(date)), "now"),
        (item(icon::CLOCK, "Current time", Put::Text(time)), "now"),
        (item(icon::FILE_DASHED, "Template", Put::Run(Cmd::Template)), "insert"),
    ]
}

/// Days that can be meant by a few letters, with their names.
fn days(typed: &str, today: NaiveDate) -> Vec<(String, NaiveDate)> {
    let known = |name: &str| Some((name.to_owned(), date::understand(name, today)?));
    let mut out: Vec<(String, NaiveDate)> = Vec::new();
    let typed = typed.trim();
    if let Some(day) = date::understand(typed, today) {
        out.push((date::short(day, today), day));
    }
    let query = Query::new(typed);
    let near = (2..=7).map(|n| date::format(&date::noon(today + Days::new(n)), "dddd"));
    let names = ["Today", "Tomorrow"].into_iter().map(str::to_owned).chain(near);
    let more = ["Next week", "Next month", "In 2 weeks", "Yesterday"].map(str::to_owned);
    let mut fits: Vec<(usize, (String, NaiveDate))> = Vec::new();
    for name in names.chain(more) {
        let score = if typed.is_empty() { Some(0) } else { query.fit(&name).map(|f| f.score) };
        // Letters from all over a word are not what somebody means by a day.
        fits.extend(score.filter(|s| *s < 60).and_then(|s| Some((s, known(&name)?))));
    }
    fits.sort_by_key(|f| f.0);
    for (_, (name, day)) in fits {
        if out.iter().all(|(_, d)| *d != day) {
            out.push((name, day));
        }
    }
    out
}

fn suggest(
    kind: &Kind,
    typed: &str,
    vault: &Vault,
    note: &Path,
    doc: &Doc,
    link: impl Fn(NaiveDate) -> String,
    used: &[String],
) -> Vec<Item> {
    let mut found: Vec<(usize, Item)> = Vec::new();
    let query = Query::new(typed);
    let fit = |text: &str| query.fit(text).map(|f| f.score);
    match kind {
        Kind::Link { embed } => {
            for n in vault.notes.values() {
                let (name, link) = (n.name(), vault.link_to(&n.path));
                let detail = n.path.parent().unwrap_or(Path::new("")).to_string_lossy().into();
                let item = |label: String, link: String| Item {
                    icon: icon::FILE_TEXT,
                    label,
                    detail,
                    put: Put::Link(link),
                };
                // The note itself comes last, as it is hardly ever what is looked for.
                let own = if n.path == note { 9 * GUESS } else { 0 };
                let alias = n.info.aliases.iter().filter_map(|a| Some((fit(a)?, a)));
                let score = fit(&name);
                match alias.min().filter(|a| score.is_none_or(|s| a.0 < s)) {
                    Some((a, alias)) => {
                        let text = format!("{link}|{alias}");
                        found.push((a + own, item(format!("{alias}  \u{2192}  {name}"), text)));
                    }
                    None => found.extend(score.map(|s| (s + own, item(name, link)))),
                }
            }
            // A note that does not exist yet comes before those that may not be meant.
            let same = |name: &str| name.to_lowercase() == typed.trim().to_lowercase();
            let known = |n: &Note| same(&n.name()) || n.info.aliases.iter().any(|a| same(a));
            if !embed && !typed.trim().is_empty() && !vault.notes.values().any(known) {
                let (label, detail) = (typed.trim().to_owned(), "new note".to_owned());
                let put = Put::Link(label.clone());
                found.push((GUESS - 1, Item { icon: icon::PLUS, label, detail, put }));
            }
            for f in &vault.files {
                let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let Some(score) = fit(&name) else { continue };
                let icon =
                    if crate::render::is_image(&name) { icon::IMAGE } else { icon::PAPERCLIP };
                let detail = f.parent().unwrap_or(Path::new("")).to_string_lossy().into();
                let put = Put::Link(name.clone());
                // Files are mostly embedded and notes mostly linked.
                let score = if *embed { score } else { score + 5 * GUESS };
                found.push((score, Item { icon, label: name, detail, put }));
            }
        }
        Kind::Heading(target) => {
            let path = vault.resolve(target, note).filter(|p| p != note);
            let list = match path {
                Some(p) => vault.notes.get(&p).map(|n| headings(&Doc::new(n.text.clone()))),
                None if target.is_empty() => Some(headings(doc)),
                None => None,
            };
            for h in list.unwrap_or_default() {
                let Some(score) = fit(&h.text) else { continue };
                // Symbols with a meaning in links would cut the link short.
                let link = h.text.replace(['#', '|', '^', '[', ']'], " ");
                let link = link.split_whitespace().collect::<Vec<_>>().join(" ");
                let score = if typed.is_empty() { 0 } else { score };
                let (icon, detail) = (icon::HASH, format!("H{}", h.level));
                found.push((score, Item { icon, label: h.text, detail, put: Put::Link(link) }));
            }
        }
        Kind::Tag => {
            for (tag, n) in vault.tags() {
                let Some(score) = fit(&tag).filter(|_| tag != typed) else { continue };
                let put = Put::Text(tag.clone());
                let detail = n.to_string();
                found.push((score, Item { icon: icon::HASH, label: tag, detail, put }));
            }
        }
        Kind::Day { task } => {
            let today = Local::now().date_naive();
            if *task && typed.to_lowercase().starts_with("ev") {
                let own = typed.trim().to_lowercase();
                let more = COMMON.iter().filter(|c| c.starts_with(&own) && **c != own);
                let own = Rule::read(&own).map(|_| own.as_str());
                for (k, words) in own.into_iter().chain(more.copied()).enumerate() {
                    let said = Said::new(&format!("@{words}"), today);
                    let detail = said.day.map(|d| date::format(&date::noon(d), "[from] ddd D MMM"));
                    let item = Item {
                        icon: icon::ARROWS_CLOCKWISE,
                        label: date::capital(words),
                        detail: detail.unwrap_or_default(),
                        put: Put::Repeat(words.to_owned()),
                    };
                    found.push((k, item));
                }
            }
            for (k, (label, day)) in days(typed, today).into_iter().enumerate() {
                let detail = date::format(&date::noon(day), "ddd D MMM YYYY");
                let due = Put::Text(tasks::stamp(When::Due, day));
                let link = Put::Text(format!("[[{}]]", link(day)));
                let (icon, put) =
                    if *task { (icon::CALENDAR_BLANK, due) } else { (icon::LINK, link.clone()) };
                found.push((
                    2 * k,
                    Item { icon, label: label.clone(), detail: detail.clone(), put },
                ));
                // The best one can be a link in a task, too.
                if *task && k == 0 && !typed.is_empty() {
                    let label = format!("Link to the note of {}", date::short(day, today));
                    found.push((90, Item { icon: icon::LINK, label, detail, put: link }));
                }
            }
        }
        Kind::Emoji => {
            for (k, e) in emoji::find(typed, used).into_iter().enumerate() {
                let detail =
                    if e.code.is_empty() { String::new() } else { format!(":{}:", e.code) };
                let (label, put) = (e.name.to_owned(), Put::Emoji(e.sign));
                found.push((k, Item { icon: e.sign, label, detail, put }));
            }
        }
        Kind::Slash => {
            for (k, (item, words)) in blocks().into_iter().enumerate() {
                let label = fit(&item.label).filter(|s| *s < GUESS);
                // Other words have to start like this.
                let other = fit(words).filter(|s| *s < 60);
                let score = label.into_iter().chain(other).min();
                let score = if typed.is_empty() { Some(k) } else { score };
                found.extend(score.map(|s| (s, item)));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
    found.truncate(60);
    found.into_iter().map(|f| f.1).collect()
}

impl App {
    /// Keeps the suggestions up to date and lets them have their keys before the text does.
    pub(super) fn suggest(&mut self, ui: &Ui) {
        let pane = &self.panes[self.focus];
        let front = pane.tab().and_then(|t| Some((t, t.page.note()?)));
        let Some((tab, path)) = front else { return self.complete.clear() };
        let (Some(file), Some(vault)) = (self.files.get(path), &self.vault) else { return };
        let seen = (mix(path), file.doc.version());
        let last = std::mem::replace(&mut self.complete.seen, seen);
        let wrote = last.0 == seen.0 && last.1 != seen.1;
        let (dir, format) = (self.daily().0, self.setup.daily_format());
        let link = |day: NaiveDate| {
            let path = dir.join(format!("{}.md", date::format(&date::noon(day), format)));
            match vault.notes.contains_key(&path) {
                true => vault.link_to(&path),
                false => crate::vault::stem(&path),
            }
        };
        let active = tab.look != Look::Read
            && self.overlay.is_none()
            && ui.memory(|m| m.has_focus(tab.view.id));
        let found = match tab.view.sels[..] {
            [s] if active && s.is_empty() && s.head <= file.doc.len() => typing(&file.doc, s.head),
            _ => None,
        };
        let c = &mut self.complete;
        let Some((kind, from, typed)) = found else { return c.clear() };
        if c.closed == Some(from) {
            return;
        }
        let asked = c.asked.filter(|a| *a == from);
        // A cursor that only comes by does not want to have its keys taken away.
        let goes_on = c.kind.is_some() && c.from == from;
        if !wrote && !goes_on && asked.is_none() {
            return c.clear();
        }
        // Faces such as `:D` and the end of a sentence are more likely than the name of an emoji.
        if kind == Kind::Emoji && asked.is_none() && typed.chars().count() < 2 {
            return c.clear();
        }
        let key = mix((&kind, from, typed, self.revision));
        if c.key != key {
            let used = &self.config.emoji;
            let items = suggest(&kind, typed, vault, path, &file.doc, link, used);
            let kind = Some(kind);
            *c = Complete { kind, from, key, items, selected: 0, closed: None, asked, seen };
        }
        if c.items.is_empty() {
            return;
        }
        let n = c.items.len();
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowDown) {
            c.selected = (c.selected + 1) % n;
        }
        if key(Key::ArrowUp) {
            c.selected = (c.selected + n - 1) % n;
        }
        if key(Key::Escape) {
            c.closed = Some(from);
            c.items.clear();
            return;
        }
        // Typing `#` goes on with the headings of the chosen note.
        let link = matches!(c.kind, Some(Kind::Link { .. })) && !typed.is_empty();
        let hash = |e: &Event| matches!(e, Event::Text(t) if t == "#");
        if link && ui.input(|i| i.events.iter().any(hash)) {
            if let Put::Link(name) = &c.items[c.selected].put {
                let (name, from) = (name.split('|').next().unwrap_or("").to_owned(), c.from);
                self.edit(|_, s| Edit::new(vec![Change::replace(from..s[0].head, name)]));
            }
            return;
        }
        // Another colon ends the short name of an emoji.
        let colon = |e: &Event| matches!(e, Event::Text(t) if t == ":");
        if c.kind == Some(Kind::Emoji)
            && let Some(sign) = emoji::by_code(typed)
            && ui.input(|i| i.events.iter().any(colon))
        {
            ui.input_mut(|i| i.events.retain(|e| !colon(e)));
            let from = c.from;
            c.clear();
            return self.put_emoji(from, sign);
        }
        if key(Key::Enter) || key(Key::Tab) {
            self.accept(self.complete.selected, ui.ctx());
        }
    }

    fn accept(&mut self, i: usize, ctx: &egui::Context) {
        let from = self.complete.from;
        let Some(item) = self.complete.items.get(i).cloned() else { return };
        self.complete.clear();
        let clear = |s: &[Sel]| Change::delete(from - 1..s[0].head);
        let chosen = self.link_text.take();
        match item.put {
            Put::Link(text) => self.edit(|n, s| {
                let typed = &n.text[from..s[0].head];
                let text = match text.split('|').next() {
                    Some(note) if chosen.as_deref() == Some(typed) && note != typed => {
                        format!("{note}|{typed}")
                    }
                    _ => text,
                };
                // In a table this symbol would start another cell.
                let cell = n.model.lines[n.model.line_of(from)].table();
                let text = if cell { text.replace('|', "\\|") } else { text };
                let rest = &n.text[s[0].head..];
                let word = rest.find(['|', '#', ']', '[', '\n']).unwrap_or(rest.len());
                // Finish the link, or only change the name in one that is complete already.
                let (end, close) = match &rest[word..] {
                    r if r.starts_with("]]") => (word + 2, "]]"),
                    r if r.starts_with(['|', '#']) => (word, ""),
                    _ => (0, "]]"),
                };
                let new = format!("{text}{close}");
                let at = Sel::at(from + new.len());
                Edit::new(vec![Change::replace(from..s[0].head + end, new)]).then(vec![at])
            }),
            Put::Text(text) => {
                let sign = self.complete_from_sign(from);
                self.edit(|_, s| {
                    let start = if sign { from - 1 } else { from };
                    Edit::new(vec![Change::replace(start..s[0].head, text)])
                });
            }
            Put::Emoji(sign) => self.put_emoji(from, sign),
            Put::Emojis => {
                self.edit(|_, s| Edit::new(vec![Change::replace(from - 1..s[0].head, ":")]));
                self.complete.asked = Some(from);
            }
            Put::Turn(turn) => {
                self.edit(|_, s| Edit::new(vec![clear(s)]));
                self.edit(|n, s| ops::turn(n, s, turn).kind(How::Follow));
            }
            Put::Block(text, at) => {
                self.edit(|_, s| Edit::new(vec![clear(s)]));
                self.edit(|n, s| ops::insert_block(n, s[0], &text, at).kind(How::Follow));
            }
            Put::Run(cmd) => {
                self.edit(|_, s| Edit::new(vec![clear(s)]));
                self.run(cmd, ctx);
            }
            Put::Repeat(rule) => {
                self.edit(|_, s| Edit::new(vec![clear(s)]));
                self.edit(|n, s| {
                    let line = n.model.lines[n.model.line_of(s[0].head)].range();
                    let today = Local::now().date_naive();
                    let changes = tasks::set_repeat(n.src(line.clone()), Some(&rule), today);
                    let at = |r: Range<usize>| line.start + r.start..line.start + r.end;
                    let changes = changes.into_iter().flatten();
                    let changes = changes.map(|(r, new)| Change::replace(at(r), new));
                    Edit::new(changes.collect()).kind(How::Follow)
                });
            }
        }
    }

    /// Puts an emoji in the place of its name and the colon before it.
    fn put_emoji(&mut self, from: usize, sign: &str) {
        self.edit(|_, s| Edit::new(vec![Change::replace(from - 1..s[0].head, sign)]));
        let used = &mut self.config.emoji;
        used.retain(|u| u != sign);
        used.insert(0, sign.to_owned());
        used.truncate(USED);
        self.save_config();
    }

    /// True if the suggestions were asked for with a sign that has to go as well.
    fn complete_from_sign(&mut self, from: usize) -> bool {
        self.front().is_some_and(|(_, f)| f.doc.text()[..from].ends_with(['/', '@']))
    }

    /// Shows the suggestions below the caret, or above it at the end of the window.
    pub(super) fn suggestions(&mut self, ui: &Ui, caret: Rect) {
        let n = self.complete.items.len();
        if n == 0 {
            return;
        }
        let height = n.min(ROWS) as f32 * 28.0 + 14.0;
        let room = ui.ctx().content_rect();
        let below = caret.bottom() + height + 8.0 < room.bottom();
        let (pivot, at) = if below {
            (Align2::LEFT_TOP, caret.left_bottom() + vec2(-12.0, 6.0))
        } else {
            (Align2::LEFT_BOTTOM, caret.left_top() + vec2(-12.0, -6.0))
        };
        let p = self.palette;
        let items = std::mem::take(&mut self.complete.items);
        let selected = self.complete.selected;
        let mut picked = None;
        egui::Area::new(egui::Id::unique("suggestions"))
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain_to(room.shrink(6.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(330.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let area = ScrollArea::vertical().max_height(ROWS as f32 * 28.0);
                    area.auto_shrink([false, true]).show(ui, |ui| {
                        for (i, item) in items.iter().enumerate() {
                            let r = self.row(ui, item.icon, &item.label, 0.0, i == selected);
                            let end = r.rect.right_center() - vec2(10.0, 0.0);
                            let font = FontId::proportional(11.5);
                            let painter = ui.painter();
                            painter.text(end, Align2::RIGHT_CENTER, &item.detail, font, p.faint);
                            if i == selected && !ui.is_rect_visible(r.rect.shrink(4.0)) {
                                r.scroll_to_me(None);
                            }
                            // React on press, before the text loses its focus.
                            if r.is_pointer_button_down_on() && !r.dragged() {
                                picked = Some(i);
                            }
                        }
                    });
                });
            });
        self.complete.items = items;
        if let Some(i) = picked {
            self.accept(i, ui.ctx());
        }
    }
}

impl Complete {
    fn clear(&mut self) {
        *self = Self { seen: self.seen, ..Self::default() };
    }
}

/// Names of the suggestions, for tests.
#[cfg(test)]
impl Complete {
    pub fn labels(&self) -> Vec<&str> {
        self.items.iter().map(|i| i.label.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Option<(Kind, String)> {
        let pos = s.find('¦').unwrap();
        let doc = Doc::new(s.replace('¦', ""));
        typing(&doc, pos).map(|(k, from, typed)| {
            assert_eq!(&doc.text()[from..pos], typed);
            (k, typed.to_owned())
        })
    }

    #[test]
    fn knows_what_is_being_typed() {
        let link = |embed| Kind::Link { embed };
        assert_eq!(at("see [[Gar¦]]"), Some((link(false), "Gar".into())));
        assert_eq!(at("![[¦"), Some((link(true), "".into())));
        assert_eq!(at("[[A#He¦]]"), Some((Kind::Heading("A".into()), "He".into())));
        assert_eq!(at("[[#¦"), Some((Kind::Heading("".into()), "".into())));
        assert_eq!(at("[[A|b¦"), None);
        assert_eq!(at("[[A]] b¦"), None);
        assert_eq!(at("text #ta/g¦"), Some((Kind::Tag, "ta/g".into())));
        let day = |task, typed: &str| Some((Kind::Day { task }, typed.to_owned()));
        assert_eq!(at("- [ ] call @in 2 w¦"), day(true, "in 2 w"));
        assert_eq!(at("met @¦"), day(false, ""));
        assert_eq!((at("me@home¦"), at("a @ b¦")), (None, None));
        assert_eq!(at("#¦"), None, "this may become a heading");
        assert_eq!(at("a#b¦"), None);
        assert_eq!(at("- /hea¦"), Some((Kind::Slash, "hea".into())));
        assert_eq!(at("and/or¦"), None);
        assert_eq!(at("1 / 2¦"), None);
        assert_eq!(at("so :hea¦"), Some((Kind::Emoji, "hea".into())));
        assert_eq!((at("at 10:30¦"), at("so: hea¦")), (None, None));
        assert_eq!((at("`ls /h¦`"), at("`a` /h¦")), (None, Some((Kind::Slash, "h".into()))));
        assert_eq!(at("```\n[[x¦\n```"), None);
    }

    #[test]
    fn blocks_are_found_by_other_names_too() {
        let v = Vault::default();
        let labels = |s: &str| -> Vec<String> {
            let found = suggest(
                &Kind::Slash,
                s,
                &v,
                Path::new("A.md"),
                &Doc::default(),
                |_| String::new(),
                &[],
            );
            found.into_iter().map(|i| i.label).collect()
        };
        assert_eq!(labels("todo"), ["Task list"]);
        assert_eq!(labels("tab")[0], "Table");
        assert_eq!(labels("h2"), ["Heading 2"]);
        assert!(labels("").len() > 15);
        assert!(labels("qqq").is_empty());
    }
}
