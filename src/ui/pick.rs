//! The box that finds things by name: notes, headings, tags, commands, folders and templates.

use super::job;
use crate::app::{App, Overlay};
use crate::cmd::{COMMANDS, Cmd, also, shortcut_text};
use crate::common::many;
use crate::common::mix;
use crate::edit::{Look, headings};
use crate::fit::{GUESS, Query};
use crate::pdf::is_pdf;
use crate::render::same_heading;
use crate::theme;
use crate::vault::{self, stem};
use crate::workspace::To;
use eframe::egui::{
    self, Align2, CornerRadius, Event, Frame, Key, Margin, Modifiers, Response, RichText,
    ScrollArea, Sense, TextEdit, Ui, pos2, text::LayoutJob, text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

const MOST: usize = 60;
/// Commands that were chosen last and are offered first.
const USED: usize = 5;

/// What an entry stands for.
#[derive(Clone)]
enum Pick {
    Note(PathBuf),
    Heading(PathBuf, String, usize),
    Tag(String),
    Folder(PathBuf),
    Create(String),
    Search(String),
    Run(Cmd),
}

struct Entry {
    glyph: &'static str,
    label: String,
    /// Letters of the label that fit the query.
    marks: Vec<Range<usize>>,
    detail: String,
    indent: u8,
    pick: Pick,
}

impl Entry {
    fn new(glyph: &'static str, label: impl Into<String>, pick: Pick) -> Self {
        let label = label.into();
        Self { glyph, label, marks: Vec::new(), detail: String::new(), indent: 0, pick }
    }

    fn marks(self, marks: Vec<Range<usize>>) -> Self {
        Self { marks, ..self }
    }

    fn detail(self, detail: impl Into<String>) -> Self {
        Self { detail: detail.into(), ..self }
    }
}

/// An entry and how well it fits. Lower is better.
type Found = (usize, Entry);

/// What the box shows, and for which query.
#[derive(Default)]
pub struct Picks {
    key: u64,
    entries: Vec<Entry>,
}

#[cfg(test)]
impl Picks {
    pub fn labels(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.label.as_str()).collect()
    }
}

fn best(mut found: Vec<Found>, n: usize) -> Vec<Found> {
    found.sort_by_key(|f| f.0);
    found.truncate(n);
    found
}

impl App {
    /// Notes and PDF files whose name, other name or path fits, all of them or those in a folder.
    fn notes_like(&self, query: &Query, only: &Path) -> Vec<Found> {
        let Some(vault) = &self.vault else { return Vec::new() };
        let recent: HashMap<&Path, usize> =
            self.recent.iter().enumerate().map(|(i, p)| (p.as_path(), i)).collect();
        let with_path = self.query.contains('/');
        let mut out = Vec::new();
        let notes = vault.notes.values().map(|n| (&n.path, n.name(), &n.info.aliases[..]));
        // They have names with their ending, as in links.
        let papers = vault.files.iter().filter(|f| is_pdf(f)).map(|f| (f, vault::name(f), &[][..]));
        let all = notes.chain(papers).filter(|n| n.0.starts_with(only));
        for (k, (path, name, aliases)) in all.enumerate() {
            let at = recent.get(path.as_path()).copied();
            let dir = crate::vault::slashed(path.parent().unwrap_or(Path::new("")));
            let glyph = if vault::is_note(path) { icon::FILE_TEXT } else { icon::FILE_PDF };
            let entry =
                |label: &str| Entry::new(glyph, label, Pick::Note(path.clone())).detail(&*dir);
            if query.is_empty() {
                // Offer the notes that were open before the current one.
                let last = usize::from(self.current() == Some(path)) * 100;
                out.push((at.map_or(1000 + k, |i| i + last), entry(&name)));
                continue;
            }
            // Of names that fit equally well, the one that was used last is better.
            let bonus = 12 - at.unwrap_or(12).min(12);
            let mut fits: Vec<Found> = Vec::new();
            if !with_path {
                fits.extend(query.fit(&name).map(|f| (f.score, entry(&name).marks(f.marks))));
                fits.extend(aliases.iter().filter_map(|alias: &String| {
                    let f = query.fit(alias)?;
                    Some((f.score + 5, entry(alias).marks(f.marks).detail(&name)))
                }));
            }
            if fits.iter().all(|f| f.0 >= GUESS)
                && !dir.is_empty()
                && let Some(f) = query.fit(&format!("{dir}/{name}"))
            {
                let start = dir.len() + 1;
                let part = |r: Range<usize>| {
                    (r.end > start).then(|| r.start.saturating_sub(start)..r.end - start)
                };
                let marks = f.marks.into_iter().filter_map(part).collect();
                fits.push((f.score + 200, entry(&name).marks(marks)));
            }
            let choice = fits.into_iter().min_by_key(|f| f.0);
            out.extend(choice.map(|(score, e)| (score + 20 - bonus, e)));
        }
        out
    }

    /// Headings of all notes. Without a query, those of the current note.
    fn headings_like(&self, query: &Query) -> Vec<Found> {
        let Some(vault) = &self.vault else { return Vec::new() };
        let mut out = Vec::new();
        for note in vault.notes.values() {
            let own = self.current() == Some(&note.path);
            if query.is_empty() && !own {
                continue;
            }
            let name = note.name();
            for h in &note.info.headings {
                // The first one often repeats the name of the note.
                if !own && same_heading(&h.text, &name) {
                    continue;
                }
                let pick = || Pick::Heading(note.path.clone(), h.text.clone(), h.offset);
                let entry = || Entry::new(icon::TEXT_H, &h.text, pick());
                if query.is_empty() {
                    out.push((out.len(), Entry { indent: h.level - 1, ..entry() }));
                    continue;
                }
                // Some of the words may be in the name of the note.
                let Some(f) = query.fit(&format!("{}\n{name}", h.text)) else { continue };
                let marks: Vec<_> = f.marks.into_iter().filter(|m| m.end <= h.text.len()).collect();
                if f.score < GUESS && !marks.is_empty() {
                    let entry = entry().marks(marks).detail(&name);
                    out.push((f.score + if own { 30 } else { 80 }, entry));
                }
            }
        }
        out
    }

    fn tags_like(&self, query: &Query) -> Vec<Found> {
        let Some(vault) = &self.vault else { return Vec::new() };
        let fits = |(tag, n): (String, usize)| {
            let f = query.fit(&tag).filter(|f| f.score < GUESS)?;
            let detail = many(n, "note");
            let score = if query.is_empty() { 1000 } else { f.score + 90 };
            let entry = Entry::new(icon::HASH, &tag, Pick::Tag(tag.clone()));
            Some((score, entry.marks(f.marks).detail(detail)))
        };
        vault.tags().into_iter().filter_map(fits).collect()
    }

    fn commands_like(&self, query: &Query) -> Vec<Found> {
        let writing = self.tab().is_some_and(|t| t.page.note().is_some() && t.look != Look::Read);
        let fits = |(k, (cmd, label, _)): (usize, &(Cmd, &str, _))| {
            let used = self.used.iter().position(|c| c == cmd);
            // Other words for the same thing count a little less.
            let other = || query.fit(also(*cmd)).filter(|f| f.score < GUESS).map(|f| f.score + 60);
            let (score, marks) = match query.fit(label) {
                _ if query.is_empty() => (used.unwrap_or(USED + k), Vec::new()),
                Some(f) if f.score < GUESS => (f.score, f.marks),
                guess => match (other(), guess) {
                    (Some(score), _) => (score, Vec::new()),
                    (None, guess) => guess.map(|f| (f.score, f.marks))?,
                },
            };
            let bonus = if used.is_some() || query.is_empty() { 0 } else { 10 };
            let entry = Entry::new(icon::LIGHTNING, *label, Pick::Run(*cmd));
            Some((score + bonus, entry.marks(marks).detail(shortcut_text(*cmd))))
        };
        let book = self.tab().is_some_and(|t| t.page.pdf().is_some());
        let can = |c: Cmd| writing || !c.edits() || book && c == Cmd::Quote;
        COMMANDS.iter().enumerate().filter(|c| can(c.1.0)).filter_map(fits).collect()
    }

    fn folders_like(&self, query: &Query, from: &Path) -> Vec<Found> {
        let Some(vault) = &self.vault else { return Vec::new() };
        let top = PathBuf::new();
        let mut out: Vec<Found> = Vec::new();
        for dir in std::iter::once(&top).chain(&vault.folders) {
            if from.parent() == Some(dir) || dir.starts_with(from) {
                continue;
            }
            let name = match crate::vault::slashed(dir).into_owned() {
                name if name.is_empty() => "Top of the vault".to_owned(),
                name => name,
            };
            let Some(f) = query.fit(&name) else { continue };
            // Folders that were used last come first.
            let used = || self.recent.iter().position(|p| p.parent() == Some(dir));
            let score = match query.is_empty() {
                true => used().unwrap_or(1000 + out.len()),
                false => f.score,
            };
            let entry = Entry::new(icon::FOLDER_SIMPLE, name, Pick::Folder(dir.clone()));
            out.push((score, entry.marks(f.marks)));
        }
        out
    }

    /// Everything that fits the query, best first.
    fn picks(&self, overlay: &Overlay) -> Vec<Entry> {
        let typed = self.query.trim();
        let query = Query::new(typed);
        let mut found = match overlay {
            Overlay::Commands => self.commands_like(&query),
            Overlay::Headings => {
                let mut all = self.headings_like(&query);
                all.extend(self.tags_like(&query));
                all
            }
            Overlay::Move(from) => self.folders_like(&query, from),
            Overlay::Templates => match self.template_folder() {
                dir if dir.as_os_str().is_empty() => Vec::new(),
                dir => self.notes_like(&query, &dir),
            },
            _ => {
                let mut all = best(self.notes_like(&query, Path::new("")), MOST);
                if typed.chars().count() > 1 {
                    all.extend(best(self.headings_like(&query), 8));
                    all.extend(best(self.tags_like(&query), 3));
                    // Notes are what this box is opened for most of the time.
                    let commands = best(self.commands_like(&query), 4).into_iter();
                    all.extend(commands.map(|(score, e)| (score + 40, e)));
                }
                all
            }
        };
        let commands = *overlay == Overlay::Commands;
        found = best(found, if commands { COMMANDS.len() } else { MOST });
        // A symbol only helps to tell different things apart.
        let plain = |e: Entry| if commands { Entry { glyph: "", ..e } } else { e };
        let mut entries: Vec<Entry> = found.into_iter().map(|f| plain(f.1)).collect();
        if typed.is_empty() {
            return entries;
        }
        let same = |s: &str| s.to_lowercase() == typed.trim_matches('/').to_lowercase();
        let new = Pick::Create(typed.to_owned());
        match (overlay, &self.vault) {
            (Overlay::Switcher, Some(vault)) => {
                let path = |p: &Path| p.with_extension("").to_string_lossy().into_owned();
                if !vault.notes.keys().any(|p| same(&stem(p)) || same(&path(p))) {
                    entries.push(Entry::new(icon::PLUS, format!("Create \"{typed}\""), new));
                }
                let label = format!("Search all notes for \"{typed}\"");
                let search = Pick::Search(typed.to_owned());
                entries.push(Entry::new(icon::MAGNIFYING_GLASS, label, search));
            }
            (Overlay::Move(_), Some(vault))
                if !vault.folders.iter().any(|d| same(&crate::vault::slashed(d))) =>
            {
                let label = format!("Create the folder \"{typed}\"");
                entries.push(Entry::new(icon::FOLDER_SIMPLE_PLUS, label, new));
            }
            _ => {}
        }
        entries
    }

    pub(super) fn picker_list(&mut self, ui: &mut Ui, overlay: &Overlay) {
        let p = self.palette;
        let step = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (down, up) = (step(Key::ArrowDown), step(Key::ArrowUp));
        let page = [Key::PageDown, Key::PageUp].map(step);
        let enter = ui.input_mut(|i| {
            let mut found = None;
            i.events.retain(|e| match e {
                Event::Key { key: Key::Enter, pressed: true, modifiers, .. } => {
                    found = Some(*modifiers);
                    false
                }
                _ => true,
            });
            found
        });
        // An empty box for commands or headings goes back to the one for everything.
        let part = matches!(overlay, Overlay::Commands | Overlay::Headings);
        if part && self.query.is_empty() && ui.input(|i| i.key_pressed(Key::Backspace)) {
            self.overlay = Some(Overlay::Switcher);
            self.selected = 0;
            return ui.ctx().request_repaint();
        }
        let (glyph, hint) = match overlay {
            Overlay::Commands => (icon::LIGHTNING, "Run a command"),
            Overlay::Headings => (icon::HASH, "Go to a heading or tag"),
            Overlay::Move(_) => (icon::FOLDER_SIMPLE, "Move to a folder"),
            Overlay::Templates => (icon::FILE_DASHED, "Insert a template"),
            _ => (icon::MAGNIFYING_GLASS, "Go to a note, heading or command"),
        };
        let field =
            Frame::new().fill(p.inset).corner_radius(8).inner_margin(Margin::symmetric(12, 9));
        let r = field.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).font(theme::icons(17.0)).color(p.faint));
                let edit = TextEdit::singleline(&mut self.query)
                    .hint_text(RichText::new(hint).size(16.0))
                    .font(egui::FontId::proportional(16.0))
                    .frame(Frame::NONE)
                    .margin(Margin::ZERO)
                    .desired_width(f32::INFINITY);
                ui.add(edit)
            })
        });
        let r = r.inner.inner;
        if std::mem::take(&mut self.focus_overlay) {
            r.request_focus();
        }
        if r.changed() {
            self.selected = 0;
            // These signs choose what to look for.
            let part = match self.query.chars().next() {
                Some('>') => Some(Overlay::Commands),
                Some('#') => Some(Overlay::Headings),
                _ => None,
            };
            if let Some(part) = part.filter(|_| *overlay == Overlay::Switcher) {
                self.query.remove(0);
                self.overlay = Some(part);
                return ui.ctx().request_repaint();
            }
        }
        let key = mix((overlay, self.query.trim(), self.revision));
        if self.picks.key != key {
            self.picks = Picks { key, entries: self.picks(overlay) };
        }
        let n = self.picks.entries.len();
        if n == 0 {
            let text = match overlay {
                Overlay::Templates if self.query.is_empty() => format!(
                    "No templates. Put notes in the \"{}\" folder to use them here.",
                    self.template_folder().display()
                ),
                Overlay::Headings if self.query.is_empty() => {
                    "This note has no headings. Type to find those of other notes.".to_owned()
                }
                _ => "No matches".to_owned(),
            };
            ui.add_space(8.0);
            ui.label(RichText::new(text).color(p.faint));
            return;
        }
        self.selected = match self.selected.min(n - 1) {
            i if down => (i + 1) % n,
            i if up => (i + n - 1) % n,
            i if page[0] => (i + 10).min(n - 1),
            i if page[1] => i.saturating_sub(10),
            i => i,
        };
        let follow = down || up || page[0] || page[1] || r.changed();
        ui.add_space(6.0);
        let mut chosen = enter.map(|m| (self.selected, m));
        let height = (ui.ctx().content_rect().height() - 260.0).clamp(120.0, 420.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (i, entry) in self.picks.entries.iter().enumerate() {
                let r = self.entry_row(ui, entry, i == self.selected);
                if i == self.selected && follow {
                    r.scroll_to_me(None);
                }
                if r.clicked() {
                    chosen = Some((i, ui.input(|i| i.modifiers)));
                }
            }
        });
        if *overlay == Overlay::Switcher {
            self.key_hints(ui);
        }
        let Some((i, keys)) = chosen else { return };
        let typed = self.query.trim();
        let pick = match overlay {
            Overlay::Switcher if keys.shift && enter.is_some() && !typed.is_empty() => {
                Pick::Create(typed.to_owned())
            }
            _ => self.picks.entries[i].pick.clone(),
        };
        self.overlay = None;
        self.choose_pick(overlay, pick, keys, ui.ctx());
    }

    fn choose_pick(&mut self, overlay: &Overlay, pick: Pick, keys: Modifiers, ctx: &egui::Context) {
        let to = if keys.alt { To::Side } else { To::click(keys.command) };
        match pick {
            Pick::Note(path) if is_pdf(&path) => _ = self.open_page(&path, 0, to),
            Pick::Note(path) if *overlay == Overlay::Templates => self.insert_template(&path),
            Pick::Note(path) => _ = self.open_note(&path, to),
            Pick::Heading(path, text, at) => self.open_heading(&path, &text, at, to),
            Pick::Tag(tag) => self.search_for(format!("tag:#{tag}")),
            Pick::Search(text) => {
                self.search_for(text);
                self.search.focus = true;
            }
            Pick::Folder(dir) => self.move_to(overlay, &dir),
            Pick::Create(name) if matches!(overlay, Overlay::Move(_)) => {
                self.move_to(overlay, Path::new(name.trim_matches('/')));
            }
            Pick::Create(name) => {
                let path = PathBuf::from(&name);
                let dir = path.parent().unwrap_or(Path::new("")).to_owned();
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if let Some(path) = self.create(&dir, &name, "") {
                    self.open_note(&path, to);
                    self.write();
                }
            }
            Pick::Run(cmd) => {
                self.used.retain(|c| *c != cmd);
                self.used.insert(0, cmd);
                self.used.truncate(USED);
                self.remember();
                self.run(cmd, ctx);
            }
        }
    }

    fn move_to(&mut self, overlay: &Overlay, dir: &Path) {
        if let Overlay::Move(from) = overlay {
            self.relocate(from, &dir.join(vault::name(from)));
        }
    }

    /// Opens a note at a heading. The position only tells headings with the same text apart, as
    /// the note may have changed.
    fn open_heading(&mut self, path: &Path, text: &str, at: usize, to: To) {
        if !self.open_note(path, to) {
            return;
        }
        let Some((tab, file)) = self.front() else { return };
        let same = headings(&file.doc).into_iter().filter(|h| same_heading(&h.text, text));
        if let Some(h) = same.min_by_key(|h| h.pos.abs_diff(at)) {
            tab.view.select(&file.doc, h.pos..h.pos);
        }
    }

    /// A row with the letters marked that fit the query.
    fn entry_row(&self, ui: &mut Ui, e: &Entry, on: bool) -> Response {
        let p = &self.palette;
        let size = vec2(ui.available_width(), 30.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &e.label));
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        if on || resp.hovered() {
            let fill = if on { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        }
        let draw = |mut job: LayoutJob, width: f32, right: bool, x: f32| {
            job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let size = galley.size();
            let x = if right { x - size.x } else { x };
            ui.painter().galley(pos2(x, rect.center().y - size.y / 2.0), galley, p.text);
            size.x
        };
        let mut x = rect.left() + 10.0 + 14.0 * f32::from(e.indent);
        if !e.glyph.is_empty() {
            let color = if on { p.accent } else { p.faint };
            let at = pos2(x, rect.center().y);
            ui.painter().text(at, Align2::LEFT_CENTER, e.glyph, theme::icons(15.0), color);
            x += 24.0;
        }
        let mut right = rect.right() - 10.0;
        if !e.detail.is_empty() {
            let detail = job(&e.detail, 12.0, 420.0, p.faint);
            right -= draw(detail, rect.width() * 0.4, true, right) + 12.0;
        }
        let color = if on || resp.hovered() { p.text } else { p.muted };
        let plain = theme::text(14.0, if on { 520.0 } else { 420.0 }, false, color);
        let strong = theme::text(14.0, 680.0, false, if on { p.accent } else { p.text });
        let (mut label, mut done) = (LayoutJob::default(), 0);
        for r in &e.marks {
            label.append(&e.label[done..r.start], 0.0, plain.clone());
            label.append(&e.label[r.clone()], 0.0, strong.clone());
            done = r.end;
        }
        label.append(&e.label[done..], 0.0, plain);
        draw(label, right - x, false, x);
        resp
    }

    /// What else the box can do, in small print.
    fn key_hints(&self, ui: &mut Ui) {
        let p = &self.palette;
        let mut line = LayoutJob::default();
        for (i, (key, what)) in [
            ("Ctrl+Enter", "new tab"),
            ("Alt+Enter", "to the side"),
            ("Shift+Enter", "create"),
            (">", "commands"),
            ("#", "headings"),
        ]
        .into_iter()
        .enumerate()
        {
            let space = if i == 0 { 0.0 } else { 16.0 };
            line.append(&crate::cmd::shown(key), space, theme::text(11.5, 550.0, false, p.muted));
            line.append(what, 5.0, theme::text(11.5, 400.0, false, p.faint));
        }
        ui.add_space(8.0);
        ui.label(line);
    }
}
