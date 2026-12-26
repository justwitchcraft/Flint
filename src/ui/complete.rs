//! Suggestions while writing: notes and headings to link to, tags, emoji and blocks to insert.

use crate::app::App;
use crate::buffer::{Change, Edit, Kind as How, Sel};
use crate::cmd::Cmd;
use crate::common::mix;
use crate::date;
use crate::edit::blocks::Role;
use crate::edit::ops::{self, Turn};
use crate::edit::{Doc, Look, headings, table};
use crate::emoji;
use crate::fit::{GUESS, Query};
use crate::props::{self, Value};
use crate::repeat::{COMMON, Rule};
use crate::search::HINTS;
use crate::tasks::{self, Said, When};
use crate::vault::{Note, Vault};
use chrono::{Days, Local, NaiveDate};
use eframe::egui::{
    self, Align2, Event, FontId, Frame, Key, Modifiers, Rect, ScrollArea, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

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
    /// A day after `@`, and where that is.
    Day(Within),
    /// The name of a property.
    Property,
    /// What is in the property with this name.
    Value(String),
    /// A part of a search, in a block that shows its results.
    Search(Wanted),
    /// A misspelled word.
    Typo,
    /// The name of an emoji after `:`.
    Emoji,
    /// `/` on an empty line or after a space.
    Slash,
}

/// In a task, a day becomes its due date, and in a property it is just that. Elsewhere it is a
/// link to a daily note.
#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Within {
    Task,
    Property,
    Text,
}

/// The parts of a search.
#[derive(Clone, Debug, PartialEq, Hash)]
enum Wanted {
    /// A word, or something that narrows the search down.
    Operator,
    Tag,
    Folder,
    Name,
    /// What is in the property with this name.
    Value(String),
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
    /// Begins a part of a search.
    Operator(String),
    /// Takes the place of a misspelled word.
    Correct(String),
    /// Adds a word to the dictionary.
    Learn(String),
    /// Begins a property, whose values can be a list.
    Property {
        name: String,
        list: bool,
    },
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
    /// A misspelled word that is selected to be corrected.
    pub typo: Option<Range<usize>>,
    /// What Enter puts into the text. Without it, Enter does what it always does.
    selected: Option<usize>,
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
    if l.role == Role::Code && m.asks(l.block) {
        let (wanted, from) = in_search(&doc.text()[l.start..at])?;
        return Some((Kind::Search(wanted), l.start + from, &doc.text()[l.start + from..at]));
    }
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
            let within = match l.role {
                Role::Item(m) if m.task.is_some() => Within::Task,
                Role::Property => Within::Property,
                _ => Within::Text,
            };
            return Some((Kind::Day(within), l.start + i + 1, typed));
        }
    }
    if l.role == Role::Property {
        return in_property(doc, m.line_of(at), before);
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
    let fits = word && !typed.starts_with(' ') && !l.table();
    fits.then_some((Kind::Slash, l.start + i + 1, typed))
}

/// The part of a search that is being typed at its end, and where that begins.
fn in_search(before: &str) -> Option<(Wanted, usize)> {
    if before.matches('"').count() % 2 == 1 {
        return None;
    }
    if let Some(i) = before.rfind('[').filter(|i| !before[*i..].contains(']')) {
        let name = &before[i + 1..];
        return Some(match name.split_once(':') {
            Some((name, value)) => (Wanted::Value(name.to_owned()), before.len() - value.len()),
            None => (Wanted::Name, i + 1),
        });
    }
    let word = before.rfind(|c: char| c.is_whitespace() || c == '(').map_or(before, |i| {
        let next = before[i..].chars().next().map_or(0, char::len_utf8);
        &before[i + next..]
    });
    let word = word.strip_prefix('-').unwrap_or(word);
    let end = |rest: &str| before.len() - rest.len();
    if let Some(tag) = word.strip_prefix("tag:") {
        return Some((Wanted::Tag, end(tag.trim_start_matches('#'))));
    }
    if let Some(folder) = word.strip_prefix("path:") {
        return Some((Wanted::Folder, end(folder)));
    }
    (!word.contains([':', '/'])).then(|| (Wanted::Operator, end(word)))
}

/// The name or the value of a property that ends at the cursor, after this part of its line.
fn in_property<'a>(doc: &'a Doc, line: usize, before: &'a str) -> Option<(Kind, usize, &'a str)> {
    let (m, text) = (doc.model(), doc.text());
    let l = &m.lines[line];
    let whole = &text[l.range()];
    let after = whole[before.len()..].trim_start();
    let named = props::name(whole).map(|k| &whole[..k]);
    let item = whole.trim_start().starts_with("- ");
    if !item && named.is_none_or(|name| before.len() <= name.len()) {
        let fits = !before.starts_with([' ', '\t', '#', '-']) && !before.contains(':');
        return (fits && after.is_empty()).then_some((Kind::Property, l.start, before));
    }
    let above = (0..line).rev().map(|i| &text[m.lines[i].range()]);
    let above = above.filter_map(|line| Some(&line[..props::name(line)?]));
    let name = named.or_else(|| above.into_iter().next().filter(|_| item))?;
    if before.trim_end() == before && before.ends_with([':', '-']) {
        // The space after the name is still missing.
        return None;
    }
    let from = props::begin(before, props::has_tags(name));
    let ends = after.is_empty() || after.starts_with([',', ']']);
    ends.then(|| (Kind::Value(name.to_owned()), l.start + from, &before[from..]))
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
        (item(icon::LIST_DASHES, "Property", Put::Run(Cmd::Property)), "metadata yaml frontmatter"),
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

/// Properties of other notes that this one does not have yet, the most common ones first.
fn names(typed: &str, vault: &Vault, doc: &Doc) -> Vec<(usize, Item)> {
    #[derive(Default)]
    struct Use {
        notes: usize,
        lists: usize,
        switches: usize,
        days: usize,
        links: usize,
    }
    let query = Query::new(typed);
    let mut known: BTreeMap<&str, Use> = BTreeMap::new();
    // Obsidian knows these as well.
    for name in ["tags", "aliases"] {
        known.insert(name, Use { lists: 1, ..Default::default() });
    }
    let all: Vec<_> = vault.notes.values().map(|n| props::all(&n.text)).collect();
    for p in all.iter().flatten() {
        let u = known.entry(p.name).or_default();
        u.notes += 1;
        u.lists += usize::from(p.list);
        match p.values.first() {
            Some((_, Value::Switch(_))) => u.switches += 1,
            Some((_, Value::Day(_))) => u.days += 1,
            Some((text, Value::Web(_) | Value::Text)) => {
                u.links += usize::from(text.contains("[[") || text.contains("://"));
            }
            None => {}
        }
    }
    let here = props::all(doc.text());
    let fits = known.into_iter().filter(|(name, _)| here.iter().all(|p| p.name != *name));
    let items = fits.filter_map(|(name, u)| {
        let score = query.fit(name)?.score;
        let most = |n: usize| n * 2 > u.notes;
        let list = most(u.lists) || props::has_tags(name);
        let icon = match () {
            () if props::has_tags(name) => icon::HASH,
            () if list => icon::LIST_BULLETS,
            () if most(u.switches) => icon::CHECK_SQUARE,
            () if most(u.days) => icon::CALENDAR_BLANK,
            () if most(u.links) => icon::LINK,
            () => icon::TEXT_ALIGN_LEFT,
        };
        let put = Put::Property { name: name.to_owned(), list };
        let detail = if u.notes > 0 { u.notes.to_string() } else { String::new() };
        // Of names that fit as well, the one that is used more often comes first.
        let rank = score * 10_000 + (9_999 - u.notes.min(9_999));
        Some((rank, Item { icon, label: name.to_owned(), detail, put }))
    });
    items.collect()
}

/// What other notes have in a property, and whether one of these is likely to be meant.
fn values(
    name: &str,
    typed: &str,
    vault: &Vault,
    note: &Path,
    doc: &Doc,
) -> (Vec<(usize, Item)>, bool) {
    let query = Query::new(typed);
    let here = props::all(doc.text()).into_iter().filter(|p| p.name == name);
    let here: Vec<&str> = here.flat_map(|p| p.values).map(|v| v.0).collect();
    let rank = |label: &str, n: usize| {
        let score = query.fit(label)?.score;
        Some(score * 10_000 + (9_999 - n.min(9_999)))
    };
    if props::has_tags(name) {
        let tags = vault.tags();
        let sure = !typed.is_empty() && !tags.contains_key(&typed.to_lowercase());
        let tags = tags.into_iter().filter(|(tag, _)| !here.contains(&tag.as_str()));
        let item = |(tag, n): (String, usize)| {
            let put = Put::Text(tag.clone());
            Some((
                rank(&tag, n)?,
                Item { icon: icon::HASH, label: tag, detail: n.to_string(), put },
            ))
        };
        return (tags.filter_map(item).collect(), sure);
    }
    let mut known: BTreeMap<String, (usize, Value)> = BTreeMap::new();
    for n in vault.notes.values().filter(|n| n.path != note) {
        for p in props::all(&n.text).into_iter().filter(|p| p.name == name) {
            for (text, value) in p.values {
                known.entry(text.to_owned()).or_insert((0, value)).0 += 1;
            }
        }
    }
    let count = |f: fn(&Value) -> bool| known.values().filter(|v| f(&v.1)).count();
    let (days, switches) =
        (count(|v| matches!(v, Value::Day(_))), count(|v| matches!(v, Value::Switch(_))));
    let today = Local::now().date_naive();
    let mut out = Vec::new();
    if switches > 0 {
        for text in ["true", "false"] {
            known.entry(text.to_owned()).or_insert((0, Value::Switch(text == "true")));
        }
    }
    // Days that were typed as words, and the usual ones where others have a day.
    let word = date::understand(typed, today).is_some() && !typed.contains('-');
    if word || days > 0 && days * 2 > known.len() {
        let days = self::days(typed, today).into_iter().filter(|d| d.1.to_string() != typed);
        for (k, (label, day)) in days.enumerate() {
            let detail = date::format(&date::noon(day), "ddd D MMM YYYY");
            let put = Put::Text(day.to_string());
            out.push((k, Item { icon: icon::CALENDAR_BLANK, label, detail, put }));
        }
        return (out, !typed.is_empty());
    }
    // Where every note says something else, nothing is worth to be offered before it is typed.
    let total: usize = known.values().map(|v| v.0).sum();
    let common = total >= 2 * known.len();
    // Longer ones must not take the place of a value that is complete.
    let sure = (common || switches > 0) && !typed.is_empty() && !known.contains_key(typed);
    for (text, (n, value)) in known {
        let label = text.trim_matches(['"', '\'']).trim_start_matches("[[").trim_end_matches("]]");
        let switch = matches!(value, Value::Switch(_));
        let offered = !typed.is_empty() || common || switch || n > 1;
        if here.contains(&text.as_str()) || label.len() > 80 || !offered {
            continue;
        }
        let icon = match value {
            Value::Switch(_) => icon::CHECK_SQUARE,
            _ if text.contains("[[") => icon::LINK,
            _ => icon::TEXT_ALIGN_LEFT,
        };
        let (label, detail) = (label.to_owned(), if n > 0 { n.to_string() } else { "".into() });
        out.extend(
            rank(&label, n).map(|r| (r, Item { icon, label, detail, put: Put::Text(text) })),
        );
    }
    (out, sure)
}

/// What can go on in a search.
fn wanted(wanted: &Wanted, typed: &str, vault: &Vault) -> Vec<(usize, Item)> {
    let query = Query::new(typed);
    // All notes are searched, so nothing is left out because this one has it already.
    let (none, nowhere) = (Doc::default(), Path::new(""));
    match wanted {
        Wanted::Operator => {
            let begins = |text: &&(&str, &str)| {
                let word = text.0.trim_start_matches(|c: char| !c.is_alphanumeric());
                typed.is_empty() || text.0.contains([':', '[']) && word.starts_with(typed)
            };
            let item = |(i, (text, detail)): (usize, &(&str, &str))| {
                // Of the examples in the help, only the part that is always the same is useful.
                let cut = text.find([':', '[']).map_or(0, |k| k + 1);
                let cut = if text[cut..].starts_with('(') { cut + 1 } else { cut };
                let put = Put::Operator(text[..cut].to_owned());
                let put = if cut == 0 { Put::Text((*text).to_owned()) } else { put };
                let (label, detail) = ((*text).to_owned(), (*detail).to_owned());
                (i, Item { icon: icon::MAGNIFYING_GLASS, label, detail, put })
            };
            HINTS.iter().filter(begins).enumerate().map(item).collect()
        }
        Wanted::Tag => values("tags", typed, vault, nowhere, &none).0,
        Wanted::Folder => {
            let item = |folder: &PathBuf| {
                let label = crate::vault::slashed(folder).into_owned();
                let score = query.fit(&label)?.score;
                let new = if label.contains(' ') { format!("\"{label}\"") } else { label.clone() };
                let put = Put::Text(new);
                Some((score, Item { icon: icon::FOLDER, label, detail: String::new(), put }))
            };
            vault.folders.iter().filter_map(item).collect()
        }
        Wanted::Name => {
            let named = names(typed, vault, &none).into_iter();
            let begin = |(score, mut item): (usize, Item)| {
                item.put = Put::Operator(format!("{}:", item.label));
                (score, item)
            };
            named.map(begin).collect()
        }
        Wanted::Value(name) => {
            let found = values(name, typed, vault, nowhere, &none).0;
            let close = |(score, mut item): (usize, Item)| {
                if let Put::Text(text) = &mut item.put {
                    text.push(']');
                }
                (score, item)
            };
            found.into_iter().map(close).collect()
        }
    }
}

/// What can be done about a misspelled word.
fn corrections(ideas: Vec<String>, word: &str) -> Vec<Item> {
    let item = |icon, label: &str, put| {
        let (label, detail) = (label.to_owned(), String::new());
        Item { icon, label, detail, put }
    };
    let mut out: Vec<_> =
        ideas.into_iter().map(|i| item(icon::CHECK, &i, Put::Correct(i.clone()))).collect();
    out.push(item(icon::PLUS, "Add to the dictionary", Put::Learn(word.to_owned())));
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
) -> (Vec<Item>, bool) {
    // Whether the first one is likely to be meant, so that Enter can put it into the text.
    let mut sure = true;
    let mut found: Vec<(usize, Item)> = Vec::new();
    let query = Query::new(typed);
    let fit = |text: &str| query.fit(text).map(|f| f.score);
    match kind {
        Kind::Link { embed } => {
            for n in vault.notes.values() {
                let (name, link) = (n.name(), vault.link_to(&n.path));
                let detail = crate::vault::slashed(n.path.parent().unwrap_or(Path::new(""))).into();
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
                let detail = crate::vault::slashed(f.parent().unwrap_or(Path::new(""))).into();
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
            let tags = vault.tags();
            // A tag can end here, even if there are longer ones.
            sure = !tags.contains_key(&typed.to_lowercase());
            for (tag, n) in tags {
                let Some(score) = fit(&tag).filter(|_| tag != typed) else { continue };
                let put = Put::Text(tag.clone());
                let detail = n.to_string();
                found.push((score, Item { icon: icon::HASH, label: tag, detail, put }));
            }
        }
        Kind::Property => {
            found = names(typed, vault, doc);
            sure = !typed.is_empty();
        }
        Kind::Typo => {}
        Kind::Search(part) => {
            found = wanted(part, typed, vault);
            sure = !typed.is_empty();
        }
        Kind::Value(name) => (found, sure) = values(name, typed, vault, note, doc),
        Kind::Day(within) => {
            let today = Local::now().date_naive();
            let task = *within == Within::Task;
            if task && typed.to_lowercase().starts_with("ev") {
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
                let (icon, put) = match within {
                    Within::Task => (icon::CALENDAR_BLANK, due),
                    Within::Property => (icon::CALENDAR_BLANK, Put::Text(day.to_string())),
                    Within::Text => (icon::LINK, link.clone()),
                };
                found.push((
                    2 * k,
                    Item { icon, label: label.clone(), detail: detail.clone(), put },
                ));
                // The best one can be a link in a task, too.
                if task && k == 0 && !typed.is_empty() {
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
    (found.into_iter().map(|f| f.1).collect(), sure)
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
        if self.focus_editor && (self.complete.typo.is_some() || self.complete.asked.is_some()) {
            // The text is about to get the keys back, for example from the list of commands.
            self.complete.seen = last;
            return;
        }
        let active = tab.look != Look::Read
            && self.overlay.is_none()
            && ui.memory(|m| m.has_focus(tab.view.id));
        let found = match tab.view.sels[..] {
            [s] if active && s.is_empty() && s.head <= file.doc.len() => typing(&file.doc, s.head),
            _ => None,
        };
        let c = &mut self.complete;
        let typo = c.typo.clone().filter(|r| active && tab.view.sels == [Sel::new(r.start, r.end)]);
        let typo = typo.map(|r| (Kind::Typo, r.start, &file.doc.text()[r]));
        let Some((kind, from, typed)) = typo.or(found) else { return c.clear() };
        if c.closed == Some(from) {
            return;
        }
        let asked = c.asked.filter(|a| *a == from);
        // A cursor that only comes by does not want to have its keys taken away.
        let goes_on = c.kind.is_some() && c.from == from;
        if !wrote && !goes_on && asked.is_none() && kind != Kind::Typo {
            return c.clear();
        }
        // A search is made of words first of all.
        if kind == Kind::Search(Wanted::Operator) && asked.is_none() && typed.is_empty() {
            return c.clear();
        }
        // Faces such as `:D` and the end of a sentence are more likely than the name of an emoji.
        if kind == Kind::Emoji && asked.is_none() && typed.chars().count() < 2 {
            return c.clear();
        }
        let ideas = if kind == Kind::Typo {
            let ctx = ui.ctx().clone();
            let Some(ideas) = self.spelling.ideas(typed, move || ctx.request_repaint()) else {
                return c.items.clear();
            };
            Some(ideas)
        } else {
            None
        };
        let key = mix((&kind, from, typed, self.revision));
        if c.key != key || c.items.is_empty() && ideas.is_some() {
            let used = &self.config.emoji;
            let (items, sure) = match ideas {
                Some(ideas) => {
                    let sure = !ideas.is_empty();
                    (corrections(ideas, typed), sure)
                }
                None => suggest(&kind, typed, vault, path, &file.doc, link, used),
            };
            let (kind, selected, typo) = (Some(kind), sure.then_some(0), c.typo.take());
            *c = Complete { kind, from, key, items, typo, selected, closed: None, asked, seen };
        }
        if c.items.is_empty() {
            return;
        }
        let n = c.items.len();
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowDown) {
            c.selected = Some(c.selected.map_or(0, |i| (i + 1) % n));
        }
        if key(Key::ArrowUp) {
            c.selected = Some(c.selected.map_or(n - 1, |i| (i + n - 1) % n));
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
            if let Some(Put::Link(name)) = c.selected.map(|i| &c.items[i].put) {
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
        let chosen = c.selected;
        if let Some(i) = chosen.filter(|_| key(Key::Enter)) {
            self.accept(i, ui.ctx());
        } else if key(Key::Tab) {
            self.accept(chosen.unwrap_or(0), ui.ctx());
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
                self.edit(|n, s| {
                    let start = if sign { from - 1 } else { from };
                    // The bracket at the end is there already if it came with the first one.
                    let there = text.ends_with(']') && n.text[s[0].head..].starts_with(']');
                    let end = s[0].head + usize::from(there);
                    let at = Sel::at(start + text.len());
                    Edit::new(vec![Change::replace(start..end, text)]).then(vec![at])
                });
            }
            Put::Correct(word) => {
                if let Some(tab) = self.tab() {
                    let at = tab.view.sels[0].range();
                    self.correct(at, &word);
                }
            }
            Put::Learn(word) => {
                self.learn(&word, true);
                if let Some(tab) = self.tab_mut() {
                    tab.view.sels = vec![Sel::at(from + word.len())];
                }
            }
            Put::Operator(text) => {
                let asked = from + text.len();
                self.edit(|_, s| Edit::new(vec![Change::replace(from..s[0].head, text)]));
                self.complete.asked = Some(asked);
            }
            Put::Property { name, list } => {
                let new = if list { format!("{name}:\n  - ") } else { format!("{name}: ") };
                let asked = from + new.len();
                self.edit(|_, s| Edit::new(vec![Change::replace(from..s[0].head, new)]));
                // What others have there comes next.
                self.complete.asked = Some(asked);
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
                let search = text.starts_with("```query");
                self.edit(|n, s| ops::insert_block(n, s[0], &text, at).kind(How::Follow));
                if search {
                    let at = self.tab().and_then(|t| t.view.sels.last()).map(|s| s.head);
                    self.complete.ask(at);
                }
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

    /// Shows the suggestions below a place, or above it at the end of the window.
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
                    // It has to grow again after there was less to show.
                    let area = ScrollArea::vertical()
                        .max_height(ROWS as f32 * 28.0)
                        .min_scrolled_height(n.min(ROWS) as f32 * 28.0);
                    area.auto_shrink([false, true]).show(ui, |ui| {
                        for (i, item) in items.iter().enumerate() {
                            let on = selected == Some(i);
                            let r = self.row(ui, item.icon, &item.label, 0.0, on);
                            let end = r.rect.right_center() - vec2(10.0, 0.0);
                            let font = FontId::proportional(11.5);
                            let painter = ui.painter();
                            painter.text(end, Align2::RIGHT_CENTER, &item.detail, font, p.faint);
                            if on && !ui.is_rect_visible(r.rect.shrink(4.0)) {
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

    /// Where the text begins that is being completed.
    pub fn start(&self) -> Option<usize> {
        (!self.items.is_empty()).then_some(self.from)
    }

    /// Shows what fits at a place, even before something is typed there.
    pub fn ask(&mut self, at: Option<usize>) {
        (self.asked, self.closed) = (at, None);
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
        let day = |within, typed: &str| Some((Kind::Day(within), typed.to_owned()));
        assert_eq!(at("- [ ] call @in 2 w¦"), day(Within::Task, "in 2 w"));
        assert_eq!(at("met @¦"), day(Within::Text, ""));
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
    fn knows_the_parts_of_searches() {
        let at = |s: &str| at(&format!("```query\n{s}\n```"));
        let part = |wanted, s: &str| Some((Kind::Search(wanted), s.to_owned()));
        assert_eq!(at("li¦"), part(Wanted::Operator, "li"));
        assert_eq!(at("bed -(one ta¦"), part(Wanted::Operator, "ta"));
        assert_eq!(at("bed -tag:#gar¦"), part(Wanted::Tag, "gar"));
        assert_eq!(at("line:(tag:¦)"), part(Wanted::Tag, ""));
        assert_eq!(at("path:Ga¦"), part(Wanted::Folder, "Ga"));
        assert_eq!((at("[st¦"), at("[a:b] [st¦")), (part(Wanted::Name, "st"), at("[st¦")));
        assert_eq!(at("[status:do ne¦"), part(Wanted::Value("status".into()), "do ne"));
        assert_eq!((at("\"tag:¦"), at("file:x¦"), at("/a¦")), (None, None, None));
    }

    #[test]
    fn knows_the_parts_of_properties() {
        let at = |s: &str| at(&format!("---\n{s}\n---\nText"));
        let name = |s: &str| Some((Kind::Property, s.to_owned()));
        let value = |k: &str, s: &str| Some((Kind::Value(k.into()), s.to_owned()));
        assert_eq!((at("¦"), at("sta¦")), (name(""), name("sta")));
        assert_eq!((at("st¦atus: x"), at("- ¦")), (None, None));
        assert_eq!((at("a:¦"), at("a: ¦")), (None, value("a", "")));
        assert_eq!((at("a: one t¦"), at("a: o¦ne")), (value("a", "one t"), None));
        assert_eq!(at("tags: one, t¦"), value("tags", "t"));
        assert_eq!(at("a: [one, t¦]"), value("a", "t"));
        assert_eq!(at("a:\n  - x\n  - ¦\nb: c"), value("a", ""));
        assert_eq!(at("a: [[N¦"), Some((Kind::Link { embed: false }, "N".into())));
        assert_eq!(at("a: @tom¦"), Some((Kind::Day(Within::Property), "tom".into())));
        assert_eq!(at("a: 10:30¦"), value("a", "10:30"));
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
            found.0.into_iter().map(|i| i.label).collect()
        };
        assert_eq!(labels("todo"), ["Task list"]);
        assert_eq!(labels("tab")[0], "Table");
        assert_eq!(labels("h2"), ["Heading 2"]);
        assert!(labels("").len() > 15);
        assert!(labels("qqq").is_empty());
    }
}
