//! A page with the tasks of all notes.

use super::card::Over;
use super::menu::entry;
use super::pane::title_size;
use super::{job, many};
use crate::app::App;
use crate::date;
use crate::edit::{Asked, blocks::list_marker, brief, checkbox, mix, side};
use crate::find::fold;
use crate::md;
use crate::moves::Text;
use crate::render::Dest;
use crate::tasks::{self, Changes, Group, Part, Said, Task};
use crate::theme;
use crate::vault::stem;
use crate::workspace::To;
use chrono::{Local, NaiveDate};
use eframe::egui::{
    self, Align, Align2, Button, CornerRadius, CursorIcon, Frame, Id, Key, Label, Layout, Margin,
    Modifiers, Rect, Response, ScrollArea, Sense, TextEdit, Ui, UiBuilder,
    containers::menu::MenuButton, pos2, text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Room above the title, as in a note.
const TOP: f32 = 30.0;
/// Least room beside the text.
const SIDE: f32 = 40.0;
/// Guesses for the heights of a title and of a task, until they were drawn once.
const TITLE: f32 = 44.0;
const TASK: f32 = 31.0;
/// How far nested tasks are moved to the right.
const STEP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Title(usize),
    /// A group and a task in the list of all of them.
    Task(usize, usize),
}

#[derive(Default)]
pub struct Tasks {
    /// The revision of the notes and the day this was made for.
    key: Option<(u64, NaiveDate)>,
    all: Vec<Task>,
    /// Days that have something to do.
    pub days: HashSet<NaiveDate>,
    groups: Vec<Group>,
    /// How many are open and done, of those that fit the filter.
    counts: (usize, usize),
    rows: Vec<Row>,
    heights: Vec<f32>,
    /// Whether some rows show a day, because their title does not say it.
    dated: bool,
    /// What the rows were made for, besides the tasks.
    shown: Option<u64>,
    /// The task that is being written, and what the others are filtered by.
    pub new: String,
    pub filter: String,
    pub focus_filter: bool,
    done: bool,
    /// Tasks that were ticked just now stay where they are, by note and place.
    just: HashSet<(PathBuf, usize)>,
    /// When the page was drawn last.
    pass: u64,
    /// The task chosen with the keyboard, by note and place, and its row.
    chosen: Option<(PathBuf, usize)>,
    row: Option<usize>,
    follow: bool,
}

/// What was clicked.
enum Click {
    Open(To),
    Tick,
    Pick(Rect),
    Set(Option<NaiveDate>),
}

/// A few words of which one is chosen. Returns the one that was clicked.
fn choice(ui: &mut Ui, p: &theme::Palette, words: &[(String, bool)]) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for (i, (word, on)) in words.iter().enumerate() {
            let (weight, color) = if *on { (600.0, p.text) } else { (450.0, p.faint) };
            let label = Label::new(job(word, 13.0, weight, color)).selectable(false);
            let r = ui.add(label.sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *on, word));
            if r.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

impl Tasks {
    /// Puts the tasks under their titles again if anything changed.
    fn arrange(&mut self, by_note: bool, today: NaiveDate) {
        let key = mix((&self.filter, self.done, by_note, today));
        if self.shown == Some(key) {
            return;
        }
        self.shown = Some(key);
        let filter = fold(&self.filter);
        let words: Vec<&str> = filter.split_whitespace().collect();
        let fits = |t: &Task| {
            let text = fold(&format!("{} {}", t.text, stem(&t.path)));
            words.iter().all(|w| text.contains(w))
        };
        let fits: Vec<bool> = self.all.iter().map(fits).collect();
        let count = |done| self.all.iter().zip(&fits).filter(|t| *t.1 && t.0.done == done).count();
        self.counts = (count(false), count(true));
        let shown = (0..fits.len()).filter(|i| {
            let t = &self.all[*i];
            fits[*i] && (t.done == self.done || self.just.contains(&(t.path.clone(), t.mark)))
        });
        self.groups = tasks::groups(&self.all, shown, self.done, by_note, today);
        let said = |p| {
            use Part::*;
            matches!(p, Today | Tomorrow | Yesterday | Open | Unknown)
        };
        self.dated = self.groups.iter().any(|g| !g.part.is_some_and(said));
        self.rows.clear();
        for (g, group) in self.groups.iter().enumerate() {
            self.rows.push(Row::Title(g));
            self.rows.extend(group.tasks.iter().map(|i| Row::Task(g, *i)));
        }
        let guess = |r: &Row| if matches!(r, Row::Title(_)) { TITLE } else { TASK };
        self.heights = self.rows.iter().map(guess).collect();
        if let Some((path, mark)) = &self.chosen {
            let same = |r: &Row| match r {
                Row::Task(_, i) => self.all[*i].mark == *mark && self.all[*i].path == *path,
                Row::Title(_) => false,
            };
            // When it leaves the list, the one that takes its place is next.
            let at = self.rows.iter().position(same).or(self.row);
            self.choose(at.map(|at| at.min(self.rows.len().saturating_sub(1))));
        }
    }

    /// Chooses the task in a row, or the next one if there is a title.
    fn choose(&mut self, row: Option<usize>) {
        let task = |i: &usize| matches!(self.rows[*i], Row::Task(..));
        self.row = row.and_then(|at| (at..self.rows.len()).chain((0..at).rev()).find(task));
        self.chosen = self.current().map(|i| (self.all[i].path.clone(), self.all[i].mark));
    }

    /// Keeps track of the tasks that were just ticked when the text before them changes.
    pub(super) fn follow_changes(&mut self, path: &Path, changes: &Changes) {
        let moved = |(p, at): (PathBuf, usize)| {
            let grown = |c: &&(Range<usize>, String)| p == path && c.0.end <= at;
            let more = |c: &(Range<usize>, String)| c.1.len() as isize - c.0.len() as isize;
            let by: isize = changes.iter().filter(grown).map(more).sum();
            (p, at.saturating_add_signed(by))
        };
        self.just = self.just.drain().map(moved).collect();
        self.chosen = self.chosen.take().map(moved);
    }

    /// Moves the choice to the next task. Above the first one there is none.
    fn step(&mut self, back: bool) {
        let task = |i: &usize| matches!(self.rows[*i], Row::Task(..));
        let row = match self.row {
            Some(at) if back => (0..at).rev().find(task),
            Some(at) => (at + 1..self.rows.len()).find(task).or(Some(at)),
            None if back => None,
            None => (0..self.rows.len()).find(task),
        };
        self.choose(row);
        self.follow = true;
    }

    /// The task that was chosen, by its place in the list of all of them.
    fn current(&self) -> Option<usize> {
        match self.rows.get(self.row?)? {
            Row::Task(_, i) => Some(*i),
            Row::Title(_) => None,
        }
    }
}

/// Adds something to the end of a note. One line becomes an item of a list, and anything else
/// stays the way it is.
fn append(note: &str, text: &str) -> String {
    let marked = |line: &str| {
        let line = line.trim_start();
        let block = list_marker(line).is_some() || md::heading_level(line).is_some();
        block || md::fence(line).is_some() || line.starts_with(['>', '|']) || line.starts_with("$$")
    };
    let item = !text.contains('\n') && !marked(text);
    let text = if item { format!("- {text}") } else { text.to_owned() };
    let note = note.trim_end();
    let list = |line: Option<&str>| line.is_some_and(|l| list_marker(l.trim_start()).is_some());
    let gap = match () {
        () if note.is_empty() => "",
        // Lists go on without a gap.
        () if list(note.lines().last()) && list(text.lines().next()) => "\n",
        () => "\n\n",
    };
    format!("{note}{gap}{text}\n")
}

impl App {
    /// Collects the tasks again if the notes changed or another day has begun.
    pub fn find_tasks(&mut self) {
        let today = Local::now().date_naive();
        let Some(vault) = &self.vault else { return };
        if self.tasks.key == Some((self.revision, today)) {
            return;
        }
        let all = tasks::all(vault, &self.template_folder(), |p| self.day_of(p));
        let open = all.iter().filter(|t| !t.done);
        self.tasks.days = open.filter_map(|t| t.part(false, today).1).collect();
        self.tasks.all = all;
        self.tasks.key = Some((self.revision, today));
        self.tasks.shown = None;
    }

    /// The note that new tasks go to.
    fn inbox(&self) -> PathBuf {
        let chosen = self.config.inbox.trim().trim_matches('/');
        match chosen {
            "" => self.daily_path(Local::now().date_naive()),
            name if name.ends_with(".md") => PathBuf::from(name),
            name => PathBuf::from(format!("{name}.md")),
        }
    }

    /// Writes a task into the note for new ones, which is created if it does not exist.
    pub fn add_task(&mut self, text: &str) -> bool {
        // A task is always one line.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let said = Said::new(&text, Local::now().date_naive());
        if said.text.is_empty() {
            return false;
        }
        let text = said.markdown();
        self.write_into(self.inbox(), |note| tasks::add(note, &text))
    }

    /// Writes something at the end of today's note, which is created if it does not exist.
    pub fn add_text(&mut self, text: &str) -> bool {
        let text = text.trim_end();
        let path = self.daily_path(Local::now().date_naive());
        !text.trim().is_empty() && self.write_into(path, |note| append(note, text))
    }

    /// Changes a note that may have to be created. The one of today begins with its template.
    fn write_into(&mut self, path: PathBuf, change: impl Fn(&str) -> String) -> bool {
        if !self.save_all() {
            return false;
        }
        let Some(vault) = &self.vault else { return false };
        let name = stem(&path);
        if let Some(note) = vault.notes.get(&path) {
            let text = Text { after: change(&note.text), before: note.text.clone(), path };
            self.rewrite(vec![text], |_| format!("Added to \"{name}\""));
            return true;
        }
        let today = Local::now().date_naive();
        let daily = path == self.daily_path(today);
        let first = if daily { self.daily_text(today).0 } else { String::new() };
        let dir = path.parent().unwrap_or(Path::new("")).to_owned();
        self.add(&dir, &name, &change(&first), true).is_some()
    }

    /// Changes the line of a task in its note.
    fn change_task(&mut self, t: &Task, change: impl FnOnce(&str) -> Option<Changes>) {
        let Some((line, text)) = self.line_at(&t.path, t.mark) else { return };
        if let Some(changes) = change(&text) {
            self.change_line(&t.path, line.start, &text, changes);
        }
    }

    /// Ticks a task in its note, or takes that back.
    fn tick_task(&mut self, t: &Task) {
        let how = self.ticking();
        let mut next = None;
        self.tasks.just.insert((t.path.clone(), t.mark));
        self.change_task(t, |line| {
            let (changes, day) = tasks::toggle(line, !t.done, how)?;
            next = day;
            Some(changes)
        });
        // The one for the next time is somewhere else in the list.
        if let Some(day) = next {
            let name = date::short(day, how.today);
            let text = if day > how.today + chrono::Days::new(1) { "on " } else { "" };
            self.say(format!("Comes back {text}{name}"));
        }
    }

    /// Sets the day of several tasks at once.
    fn move_tasks(&mut self, list: &[usize], day: NaiveDate) {
        let mut notes: BTreeMap<PathBuf, Vec<&Task>> = BTreeMap::new();
        for t in list.iter().map(|i| &self.tasks.all[*i]).filter(|t| !t.done) {
            notes.entry(t.path.clone()).or_default().push(t);
        }
        let Some(vault) = &self.vault else { return };
        let mut count = 0;
        let texts = notes.into_iter().filter_map(|(path, mut tasks)| {
            let before = vault.notes.get(&path)?.text.clone();
            let mut after = before.clone();
            tasks.sort_by_key(|t| std::cmp::Reverse(t.line.start));
            for t in tasks {
                let line = before.get(t.line.clone())?;
                if let Some((r, new)) = tasks::set_due(line, Some(day)) {
                    after.replace_range(t.line.start + r.start..t.line.start + r.end, &new);
                    count += 1;
                }
            }
            Some(Text { path, before, after })
        });
        let texts: Vec<Text> = texts.collect();
        let name = date::short(day, Local::now().date_naive()).to_lowercase();
        self.rewrite(texts, |_| format!("Moved {} to {name}", many(count, "task")));
    }

    pub(super) fn tasks_page(&mut self, ui: &mut Ui, pane: usize) {
        let front = pane == self.focus;
        let page = ui.max_rect();
        let pass = ui.ctx().cumulative_pass_nr();
        let opened = self.tasks.pass + 1 < pass;
        self.tasks.pass = pass;
        // The list shows what is in the files, so nothing may be waiting to be saved.
        let touched = front && ui.input(|i| !i.events.is_empty());
        if (opened || touched) && self.files.values().any(|f| f.dirty()) {
            self.save_all();
        }
        self.find_tasks();
        if opened {
            self.tasks.just.clear();
            self.tasks.shown = None;
            self.tasks.choose(None);
        }
        if front && self.focus_editor && self.tasks.focus_filter {
            self.focus_editor = false;
        }

        let width = self.config.line_width.min(page.width() - 2.0 * side(page.width(), SIDE));
        let width = width.max(120.0);
        let left = (page.center().x - width / 2.0).round();
        let head = Rect::from_min_size(pos2(left, page.top() + TOP), vec2(width, 0.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(head).id_salt("tasks head"));
        self.tasks_head(&mut child, front);
        let top = child.min_rect().bottom() + 6.0;
        self.tasks.arrange(self.config.tasks_by_note, Local::now().date_naive());
        if front {
            self.tasks_keys(ui);
        }
        let body = Rect::from_min_max(pos2(page.left(), top), page.max - vec2(2.0, 6.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt("tasks list"));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        self.task_list(&mut child, left, width);
    }

    fn tasks_head(&mut self, ui: &mut Ui, front: bool) {
        let p = self.palette;
        let today = Local::now().date_naive();
        let size = self.config.font_size * title_size(ui.available_width());
        ui.add(Label::new(job("Tasks", size, 720.0, p.text)).selectable(false));
        ui.add_space(8.0);
        let mut add = false;
        let frame = Frame::new().fill(p.inset).corner_radius(10).inner_margin(Margin {
            left: 12,
            right: 6,
            top: 5,
            bottom: 5,
        });
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.inbox_menu(ui);
                    let said = Said::new(&self.tasks.new, today);
                    if let Some(day) = said.day {
                        let name = match &said.rule {
                            Some(rule) => format!("{}, {rule}", date::short(day, today)),
                            None => date::short(day, today),
                        };
                        ui.add(Label::new(job(&name, 12.5, 500.0, p.accent)).selectable(false));
                        let glyph = egui::RichText::new(icon::CALENDAR_BLANK);
                        let glyph = glyph.font(theme::icons(14.0)).color(p.accent);
                        ui.add(Label::new(glyph).selectable(false));
                    }
                    let hint = job("New task, such as Call Ann @friday", 14.0, 400.0, p.faint);
                    let field = TextEdit::singleline(&mut self.tasks.new)
                        .id(Id::unique("new task"))
                        .hint_text(hint)
                        .font(egui::FontId::proportional(14.0))
                        .frame(Frame::NONE)
                        .margin(Margin { top: 6, bottom: 4, ..Margin::ZERO })
                        .desired_width(ui.available_width());
                    let r = ui.add(field);
                    let free = ui.memory(|m| m.allows_interaction(ui.layer_id()));
                    if front && self.focus_editor && free {
                        self.focus_editor = false;
                        // The keys stay with a task that was chosen.
                        if self.tasks.row.is_none() {
                            r.request_focus();
                        }
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        add = true;
                        r.request_focus();
                    }
                });
            });
        });
        if add {
            let text = std::mem::take(&mut self.tasks.new);
            if !text.trim().is_empty() && !self.add_task(&text) {
                self.tasks.new = text;
            }
            self.find_tasks();
        }
        ui.add_space(8.0);
        let row = vec2(ui.available_width(), 22.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            self.tasks.arrange(self.config.tasks_by_note, today);
            let (open, done) = self.tasks.counts;
            let name = |name: &str, n| format!("{name} {n}");
            let words =
                [(name("Open", open), !self.tasks.done), (name("Done", done), self.tasks.done)];
            if let Some(i) = choice(ui, &p, &words) {
                self.tasks.done = i == 1;
                self.tasks.just.clear();
                self.tasks.shown = None;
            }
            ui.add_space(if ui.available_width() < 280.0 { 8.0 } else { 26.0 });
            let by_note = self.config.tasks_by_note;
            let words = [("By date".to_owned(), !by_note), ("By note".to_owned(), by_note)];
            if let Some(i) = choice(ui, &p, &words) {
                self.config.tasks_by_note = i == 1;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = job("Filter", 13.0, 400.0, p.faint);
                // It only takes room while it is used.
                let id = Id::unique("filter tasks");
                let used = !self.tasks.filter.is_empty() || ui.memory(|m| m.has_focus(id));
                let used = used || self.tasks.focus_filter;
                let width = if used { 170.0f32 } else { 36.0 };
                let width = width.min(ui.available_width() - 24.0);
                if width < 30.0 {
                    return;
                }
                let field = TextEdit::singleline(&mut self.tasks.filter)
                    .id(id)
                    .font(egui::FontId::proportional(13.0))
                    .align(Align2::LEFT_CENTER)
                    .margin(Margin::ZERO)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(width);
                let r = ui.add(field);
                if std::mem::take(&mut self.tasks.focus_filter) {
                    r.request_focus();
                }
                let glyph = egui::RichText::new(icon::FUNNEL).font(theme::icons(14.0));
                let color = if self.tasks.filter.is_empty() { p.faint } else { p.accent };
                let glyph = Label::new(glyph.color(color)).selectable(false);
                if ui.add(glyph.sense(Sense::click())).clicked() {
                    r.request_focus();
                }
            });
        });
    }

    /// Where new tasks go, and a few other notes for them.
    fn inbox_menu(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let daily = self.config.inbox.trim().is_empty();
        let name = if daily { "Today's note".to_owned() } else { stem(&self.inbox()) };
        let mut text = job(&name, 12.5, 450.0, p.muted);
        text.wrap = TextWrapping::truncate_at_width(140.0);
        text.append(icon::CARET_DOWN, 4.0, egui::TextFormat::simple(theme::icons(11.0), p.faint));
        let button = Button::new(text).frame_when_inactive(false);
        let menu = MenuButton::from_button(button).ui(ui, |ui| {
            ui.set_min_width(180.0);
            if entry(ui, icon::CALENDAR_BLANK, "Today's note", "").clicked() {
                self.config.inbox.clear();
            }
            ui.separator();
            for path in self.recent.iter().take(8) {
                if self.day_of(path).is_none()
                    && entry(ui, icon::FILE_TEXT, &stem(path), "").clicked()
                {
                    self.config.inbox = path.with_extension("").to_string_lossy().into_owned();
                }
            }
        });
        menu.0.on_hover_text("Where new tasks go");
    }

    fn tasks_keys(&mut self, ui: &Ui) {
        let focused = ui.memory(|m| m.focused());
        let field = Id::unique("new task");
        if self.overlay.is_some() || self.due.is_some() || focused.is_some_and(|f| f != field) {
            return;
        }
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowDown) {
            ui.memory_mut(|m| m.surrender_focus(field));
            self.tasks.step(false);
            return;
        }
        if focused.is_some() {
            self.tasks.choose(None);
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            return self.undo_files();
        }
        if key(Key::ArrowUp) {
            self.tasks.step(true);
            self.focus_editor |= self.tasks.row.is_none();
        }
        let Some(i) = self.tasks.current() else { return };
        let task = self.tasks.all[i].clone();
        if key(Key::Space) {
            self.tick_task(&task);
        } else if key(Key::Enter) {
            self.open_hit(&task.path, task.line.end..task.line.end, To::Here);
        }
    }

    fn task_list(&mut self, ui: &mut Ui, left: f32, width: f32) {
        let p = self.palette;
        if self.tasks.rows.is_empty() {
            let text = match () {
                _ if !self.tasks.filter.trim().is_empty() => "No task has this in its text",
                _ if self.tasks.done => "Nothing is done yet",
                _ => "Nothing to do. Tasks from all notes show up here.",
            };
            let at = pos2(left, ui.max_rect().top() + 26.0);
            let font = egui::FontId::proportional(13.5);
            ui.painter().text(at, Align2::LEFT_TOP, text, font, p.faint);
            return;
        }
        let mut clicked = None;
        let mut late: Option<usize> = None;
        let ask = std::mem::take(&mut self.ask_due);
        ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            let origin = pos2(left, ui.max_rect().top());
            let mut y = 0.0;
            for k in 0..self.tasks.rows.len() {
                let height = self.tasks.heights[k];
                let rect = Rect::from_min_size(origin + vec2(0.0, y), vec2(width, height));
                if self.tasks.follow && self.tasks.row == Some(k) {
                    ui.scroll_to_rect(rect.expand2(vec2(0.0, 50.0)), None);
                    self.tasks.follow = false;
                }
                if y + height >= view.top() && y <= view.bottom() {
                    match self.tasks.rows[k] {
                        Row::Title(g) => {
                            if self.task_title(ui, rect, g) {
                                late = Some(g);
                            }
                        }
                        Row::Task(g, i) => {
                            let (height, click) = self.task_row(ui, rect, k, (g, i));
                            self.tasks.heights[k] = height;
                            if ask && self.tasks.row == Some(k) {
                                clicked =
                                    Some((k, i, Click::Pick(rect.with_min_x(rect.left() + 32.0))));
                            }
                            clicked = click.map(|c| (k, i, c)).or(clicked.take());
                        }
                    }
                }
                y += self.tasks.heights[k];
            }
            ui.set_height(y + 40.0);
        });
        if let Some(g) = late {
            let list = self.tasks.groups[g].tasks.clone();
            match self.tasks.groups[g].note.clone() {
                Some(path) => _ = self.open_note(&path, To::Here),
                None => self.move_tasks(&list, Local::now().date_naive()),
            }
            return;
        }
        let Some((k, i, click)) = clicked else { return };
        self.tasks.choose(Some(k));
        let task = self.tasks.all[i].clone();
        match click {
            Click::Tick => self.tick_task(&task),
            Click::Open(to) => {
                // Notes open beside the list if there is a pane for them.
                let beside = to == To::Here && self.focus + 1 < self.panes.len();
                let to = if beside { To::Side } else { to };
                self.open_hit(&task.path, task.line.end..task.line.end, to);
            }
            Click::Pick(rect) => {
                let rule = std::mem::take(&mut self.ask_rule);
                self.pick_due(&Asked { path: task.path, at: task.mark, rect, rule });
            }
            Click::Set(day) => {
                self.change_task(&task, |line| Some(vec![tasks::set_due(line, day)?]));
            }
        }
    }

    /// The title of a group. Returns whether what it offers was clicked.
    fn task_title(&self, ui: &mut Ui, rect: Rect, g: usize) -> bool {
        let p = &self.palette;
        let group = &self.tasks.groups[g];
        let (title, late) = (group.title(), group.part.is_some_and(Part::late));
        let y = rect.bottom() - 14.0;
        let color = if group.part == Some(Part::Overdue) { p.red } else { p.muted };
        let name = ui.fonts_mut(|f| f.layout_job(job(&title, 13.0, 650.0, color)));
        let at = pos2(rect.left(), y - name.size().y / 2.0);
        let mut end = at.x + name.size().x;
        let place = Rect::from_min_size(at, name.size());
        ui.painter().galley(at, name, color);
        let font = egui::FontId::proportional(12.0);
        if let Some(path) = &group.note {
            let r =
                ui.interact(place.expand(4.0), ui.scope_id().with(("title", g)), Sense::click());
            let r = r.on_hover_cursor(CursorIcon::PointingHand);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, title.as_str()));
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                let at = pos2(end + 8.0, y);
                let dir = crate::vault::slashed(dir);
                let r = ui.painter().text(at, Align2::LEFT_CENTER, dir, font.clone(), p.faint);
                end = r.right();
            }
            let n = group.tasks.len().to_string();
            ui.painter().text(pos2(end + 8.0, y), Align2::LEFT_CENTER, n, font, p.faint);
            return r.clicked();
        }
        let n = group.tasks.len().to_string();
        ui.painter().text(pos2(end + 8.0, y), Align2::LEFT_CENTER, n, font, p.faint);
        if !late {
            return false;
        }
        let area = Rect::from_min_max(
            pos2(rect.right() - 130.0, y - 13.0),
            pos2(rect.right() + 8.0, y + 13.0),
        );
        let layout = Layout::right_to_left(Align::Center);
        let mut child = ui.new_child(UiBuilder::new().max_rect(area).layout(layout));
        let text = job("Move to today", 12.5, 500.0, p.muted);
        child.add(Button::new(text).frame_when_inactive(false)).clicked()
    }

    /// Returns the height that the row needs and what was clicked.
    fn task_row(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        k: usize,
        (g, i): (usize, usize),
    ) -> (f32, Option<Click>) {
        let p = self.palette;
        let today = Local::now().date_naive();
        let by_note = self.config.tasks_by_note;
        let t = &self.tasks.all[i];
        let title = self.tasks.groups[g].part.map_or("", Part::title);
        let id = ui.scope_id().with(("task", &t.path, t.mark));
        let row = ui.interact(rect.expand2(vec2(8.0, 0.0)), id, Sense::click());
        let over = ui.rect_contains_pointer(row.rect);
        let on = self.tasks.row == Some(k);
        if over || on {
            let fill =
                if on { p.accent_soft.gamma_multiply(0.7) } else { p.hover.gamma_multiply(0.55) };
            ui.painter().rect_filled(row.rect, CornerRadius::same(7), fill);
        }
        let mut click = None;

        // The day, or a button to choose one.
        let depth = if by_note { t.depth } else { 0 };
        let (part, day) = t.part(self.tasks.done, today);
        // The title may say it already.
        let day = day.filter(|d| date::short(*d, today) != title);
        // Names of notes and days are below each other, unless there is hardly room for the text.
        let names = !by_note && rect.width() > 430.0;
        let column = self.tasks.dated && (by_note || names);
        let slot = if day.is_some() || column { 88.0 } else { 28.0 };
        let middle = rect.top() + TASK / 2.0;
        let place = Rect::from_min_max(
            pos2(rect.right() - slot, rect.top() + 2.0),
            pos2(rect.right(), rect.top() + TASK - 2.0),
        );
        if day.is_some() || over || on {
            let r = ui.interact(place, id.with("day"), Sense::click());
            let r = r.on_hover_cursor(CursorIcon::PointingHand);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Set the date"));
            match day {
                Some(day) => {
                    let color = match part {
                        _ if r.hovered() => p.text,
                        Part::Overdue => p.red,
                        Part::Today if !t.done => p.accent,
                        _ if t.done => p.faint,
                        _ => p.muted,
                    };
                    let text = job(&date::short(day, today), 12.5, 450.0, color);
                    let text = ui.fonts_mut(|f| f.layout_job(text));
                    let at = pos2(rect.right() - text.size().x, middle - text.size().y / 2.0);
                    ui.painter().galley(at, text, color);
                }
                None => {
                    let color = if r.hovered() { p.text } else { p.faint };
                    let at = pos2(rect.right() - 7.0, middle);
                    let font = theme::icons(15.0);
                    ui.painter().text(at, Align2::CENTER_CENTER, icon::CALENDAR_PLUS, font, color);
                }
            }
            if r.clicked() {
                click = Some(Click::Pick(place));
            }
        }

        // The note it is in.
        let mut end = rect.right() - slot - 10.0;
        if names {
            let mut name = job(&stem(&t.path), 12.5, 400.0, p.faint);
            name.wrap = TextWrapping::truncate_at_width((rect.width() * 0.24).min(170.0));
            let name = ui.fonts_mut(|f| f.layout_job(name));
            let at = pos2(end - name.size().x, middle - name.size().y / 2.0);
            let place = Rect::from_min_size(at, name.size());
            ui.painter().galley(at, name, p.faint);
            end = at.x - 14.0;
            if ui.rect_contains_pointer(place) {
                let target = t.path.to_string_lossy().into_owned();
                let dest = Dest::Note { target, heading: None };
                let (from, pane) = (PathBuf::new(), self.focus);
                self.cards.over(Over { dest, rect: place, from, pane, beside: false });
            }
        }

        let start = rect.left() + depth as f32 * STEP;
        let mut text = brief(&t.text, 14.5, p.text, t.done, &p);
        text.wrap.max_width = (end - start - 27.0).max(60.0);
        let text = ui.fonts_mut(|f| f.layout_job(text));
        let rows = text.rows.len().max(1);
        let one = text.size().y / rows as f32;
        let at = pos2(start + 27.0, middle - one / 2.0);
        let height = (TASK - one + text.size().y).max(TASK);
        ui.painter().galley(at, text, p.text);

        let square = Rect::from_center_size(pos2(start + 9.0, middle), vec2(16.0, 16.0));
        let r = ui.interact(square.expand(5.0), id.with("box"), Sense::click());
        let r = r.on_hover_cursor(CursorIcon::PointingHand);
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, t.done, t.text.as_str())
        });
        let mark = if t.done { 'x' } else { ' ' };
        let moved = ui.ctx().animate_bool_with_time(id.with("tick"), t.done, 0.14);
        checkbox(ui.painter(), square, mark, moved, r.hovered(), &p);
        if r.clicked() {
            click = Some(Click::Tick);
        }

        let row = row.on_hover_cursor(CursorIcon::PointingHand);
        row.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::ListItem, true, on, t.text.as_str())
        });
        if click.is_none() && row.clicked() {
            let new_tab = ui.input(|i| i.modifiers.command);
            click = Some(Click::Open(if new_tab { To::NewTab } else { To::Here }));
        } else if row.middle_clicked() {
            click = Some(Click::Open(To::NewTab));
        }
        let menu = self.task_menu(&row, t, today);
        (height, click.or(menu))
    }

    fn task_menu(&self, row: &Response, t: &Task, today: NaiveDate) -> Option<Click> {
        let mut click = None;
        row.context_menu(|ui| {
            for (glyph, name, to) in [
                (icon::ARROW_SQUARE_OUT, "Open the note", To::Here),
                (icon::TABS, "Open in new tab", To::NewTab),
                (icon::COLUMNS, "Open to the side", To::Side),
            ] {
                if entry(ui, glyph, name, "").clicked() {
                    click = Some(Click::Open(to));
                }
            }
            ui.separator();
            for (glyph, name, day) in [
                (icon::SUN, "Today", Some(today)),
                (icon::SUN_HORIZON, "Tomorrow", today.succ_opt()),
                (icon::CALENDAR_X, "No date", None),
            ] {
                if day != t.due && entry(ui, glyph, name, "").clicked() {
                    click = Some(Click::Set(day));
                }
            }
            if entry(ui, icon::CALENDAR_BLANK, "Another day", "").clicked() {
                click = Some(Click::Pick(row.rect));
            }
        });
        click
    }
}

#[cfg(test)]
mod tests {
    use super::append;

    #[test]
    fn lines_are_added_to_the_end() {
        let check = |note: &str, text: &str, want: &str| assert_eq!(append(note, text), want);
        check("", "Buy soil", "- Buy soil\n");
        check("# Day\n\n", "#idea words", "# Day\n\n- #idea words\n");
        check("- a\n  - b\n", "c", "- a\n  - b\n- c\n");
        check("text", "- [ ] task", "text\n\n- [ ] task\n");
        check("- a", "two\nlines", "- a\n\ntwo\nlines\n");
        check("- a", "## More", "- a\n\n## More\n");
        check("- a", "- b\n- c", "- a\n- b\n- c\n");
    }
}
