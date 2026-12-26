//! The search panel, and lists of places in notes.

use super::{Drag, menu::entry};
use crate::app::{App, Cmd, shortcut_text};
use crate::edit::mix;
use crate::search::{Found, HINTS, Query, Snippet, Sort};
use crate::theme::{self, Palette};
use crate::vault::{self, Vault};
use crate::workspace::To;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Id, Key, Label, Layout, Margin,
    Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    containers::menu::MenuButton, pos2, text::LayoutJob, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

/// Lines of a note that are listed before there is an entry to show the others.
const FEW: usize = 8;

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub case: bool,
    pub sort: Sort,
    pub focus: bool,
    /// Queries that led somewhere, the latest first.
    pub history: Vec<String>,
    pub list: List,
    pub error: Option<String>,
    /// Hash of all that the results depend on.
    key: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Note(usize),
    Line(usize, usize),
    /// Leads to the lines that were left out.
    More(usize),
}

/// Places in notes, grouped by note.
#[derive(Default)]
pub struct List {
    pub found: Vec<Found>,
    /// Notes whose places are hidden, and notes that show all of them.
    folded: HashSet<PathBuf>,
    long: HashSet<PathBuf>,
    rows: Vec<Row>,
    /// Height of each row. They are guesses until a row was shown.
    heights: Vec<f32>,
    /// The row chosen with the keyboard.
    pub chosen: Option<usize>,
    follow: bool,
}

/// A note that was clicked, or a place in it.
pub struct Pick {
    pub path: PathBuf,
    pub at: Option<Range<usize>>,
    pub to: To,
}

impl List {
    pub fn set(&mut self, found: Vec<Found>) {
        self.found = found;
        self.chosen = None;
        self.arrange();
    }

    fn arrange(&mut self) {
        self.rows.clear();
        for (i, f) in self.found.iter().enumerate() {
            self.rows.push(Row::Note(i));
            if self.folded.contains(&f.path) {
                continue;
            }
            let all = f.lines.len() <= FEW + 1 || self.long.contains(&f.path);
            let shown = if all { f.lines.len() } else { FEW };
            self.rows.extend((0..shown).map(|k| Row::Line(i, k)));
            if !all {
                self.rows.push(Row::More(i));
            }
        }
        let guess = |r: &Row| if matches!(r, Row::Line(..)) { 40.0 } else { 27.0 };
        self.heights = self.rows.iter().map(guess).collect();
        self.chosen = self.chosen.filter(|c| *c < self.rows.len());
    }

    /// Moves the choice with the keyboard.
    fn step(&mut self, back: bool) {
        let last = self.rows.len().saturating_sub(1);
        self.chosen = match self.chosen {
            _ if self.rows.is_empty() => None,
            Some(0) if back => None,
            Some(i) if back => Some(i - 1),
            None if back => None,
            Some(i) => Some((i + 1).min(last)),
            None => Some(0),
        };
        self.follow = true;
    }

    fn pick(&mut self, row: Row, to: To) -> Option<Pick> {
        let (Row::Note(i) | Row::Line(i, _) | Row::More(i)) = row;
        let found = self.found.get(i)?;
        let path = found.path.clone();
        match row {
            Row::Note(_) => Some(Pick { path, at: None, to }),
            Row::Line(_, k) => {
                let line = &found.lines[k];
                let at = line.marks.first().cloned().unwrap_or(line.start..line.start);
                Some(Pick { path, at: Some(at), to })
            }
            Row::More(_) => {
                self.long.insert(path);
                self.arrange();
                None
            }
        }
    }

    /// Shows the rows that are in view. Matches are painted in `mark`.
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, v: &Vault, mark: Mark) -> Option<Pick> {
        let (mut picked, mut fold) = (None, None);
        ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            let origin = ui.max_rect().min;
            let width = ui.available_width();
            let mut y = 0.0;
            for i in 0..self.rows.len() {
                let height = self.heights[i];
                let rect = Rect::from_min_size(origin + vec2(0.0, y), vec2(width, height));
                if self.follow && self.chosen == Some(i) {
                    ui.scroll_to_rect(rect.expand2(vec2(0.0, 40.0)), None);
                    self.follow = false;
                }
                if y + height >= view.top() && y <= view.bottom() {
                    let on = self.chosen == Some(i);
                    let row = Shown { row: self.rows[i], rect, on, mark };
                    let (height, clicked) = self.row(ui, p, v, &row);
                    self.heights[i] = height;
                    match clicked {
                        Some(Click::Fold(path)) => fold = Some(path),
                        Some(Click::Open(to)) => picked = Some((self.rows[i], to)),
                        None => {}
                    }
                }
                y += self.heights[i] + 1.0;
            }
            ui.set_height(y);
        });
        if let Some(path) = fold {
            if !self.folded.remove(&path) {
                self.folded.insert(path);
            }
            self.arrange();
        }
        picked.and_then(|(row, to)| self.pick(row, to))
    }

    /// Returns the height that the row needs and what was clicked.
    fn row(&self, ui: &mut Ui, p: &Palette, v: &Vault, s: &Shown) -> (f32, Option<Click>) {
        let (Row::Note(i) | Row::Line(i, _) | Row::More(i)) = s.row;
        let found = &self.found[i];
        let rect = s.rect;
        let id = ui.scope_id().with((&found.path, format!("{:?}", s.row)));
        let sense =
            if matches!(s.row, Row::Note(_)) { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(rect, id, sense);
        let hover = resp.hovered();
        if s.on || hover {
            let fill = if s.on { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        }
        let label = |text: &str| egui::WidgetInfo::selected(egui::Role::ListItem, true, s.on, text);
        let mut height = rect.height();
        let mut fold = false;
        match s.row {
            Row::Note(_) => {
                let name = vault::stem(&found.path);
                resp.widget_info(|| label(&name));
                resp.dnd_set_drag_payload(Drag::Path(found.path.clone()));
                let y = rect.center().y;
                let mut left = rect.left() + 5.0;
                if !found.lines.is_empty() {
                    let caret = Rect::from_center_size(pos2(left + 7.0, y), vec2(20.0, 24.0));
                    let arrow = ui.interact(caret, id.with("fold"), Sense::click());
                    let folded = self.folded.contains(&found.path);
                    let glyph = if folded { icon::CARET_RIGHT } else { icon::CARET_DOWN };
                    let color = if arrow.hovered() { p.text } else { p.faint };
                    let font = theme::icons(12.0);
                    ui.painter().text(caret.center(), Align2::CENTER_CENTER, glyph, font, color);
                    fold = arrow.clicked();
                }
                left += 18.0;
                let count = format!("{}{}", found.count, if found.more { "+" } else { "" });
                let count = if found.count > 0 { count.as_str() } else { "" };
                let r = ui.painter().text(
                    pos2(rect.right() - 8.0, y),
                    Align2::RIGHT_CENTER,
                    count,
                    egui::FontId::proportional(11.5),
                    p.faint,
                );
                let color = if hover || s.on { p.text } else { p.muted };
                let mut job = LayoutJob::default();
                pieces(&name, &found.name, |text, marked| {
                    let mut f = theme::text(13.5, 550.0, false, color);
                    s.mark.style(&mut f, marked, p);
                    job.append(text, 0.0, f);
                });
                if let Some(dir) = found.path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    let mut f = theme::text(11.5, 400.0, false, p.faint);
                    f.line_height = None;
                    job.append(&dir.to_string_lossy(), 8.0, f);
                }
                let room = (r.left() - left - 6.0).max(1.0);
                job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                ui.painter().galley(pos2(left, y - galley.size().y / 2.0), galley, color);
            }
            Row::Line(_, k) => {
                let Some(note) = v.notes.get(&found.path) else { return (height, None) };
                let snippet = Snippet::new(&note.text, &found.lines[k]);
                resp.widget_info(|| label(&snippet.text));
                let mut left = rect.left() + 23.0;
                let color = if hover || s.on { p.text } else { p.muted };
                if let Some(done) = snippet.task {
                    let at = Rect::from_min_size(pos2(left, rect.top() + 6.5), vec2(11.0, 11.0));
                    let edge = Stroke::new(1.0, if done { p.accent } else { p.faint });
                    ui.painter().rect_stroke(at, 3, edge, StrokeKind::Inside);
                    if done {
                        ui.painter().rect_filled(at.shrink(2.5), 1, p.accent);
                    }
                    left += 17.0;
                }
                let mut job = LayoutJob::default();
                pieces(&snippet.text, &snippet.marks, |text, marked| {
                    let weight = if snippet.heading { 600.0 } else { 400.0 };
                    let mut f = theme::text(12.5, weight, false, color);
                    s.mark.style(&mut f, marked, p);
                    f.line_height = Some(17.0);
                    job.append(text, 0.0, f);
                });
                job.wrap.max_width = (rect.right() - left - 8.0).max(1.0);
                job.wrap.max_rows = 2;
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                height = galley.size().y.max(17.0) + 7.0;
                ui.painter().galley(pos2(left, rect.top() + 3.5), galley, color);
            }
            Row::More(_) => {
                let more = found.lines.len() - FEW;
                let text = format!("{more} more lines");
                resp.widget_info(|| label(&text));
                let at = pos2(rect.left() + 23.0, rect.center().y);
                let color = if hover || s.on { p.accent } else { p.faint };
                let font = egui::FontId::proportional(12.0);
                ui.painter().text(at, Align2::LEFT_CENTER, text, font, color);
            }
        }
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let mut click = None;
        if fold {
            click = Some(Click::Fold(found.path.clone()));
        } else if resp.clicked() {
            click = Some(Click::Open(To::click(ui.input(|i| i.modifiers.command))));
        } else if resp.middle_clicked() {
            click = Some(Click::Open(To::NewTab));
        }
        resp.context_menu(|ui| {
            if entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                click = Some(Click::Open(To::NewTab));
            }
            if entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                click = Some(Click::Open(To::Side));
            }
            ui.separator();
            if entry(ui, icon::LINK, "Copy link", "").clicked() {
                ui.copy_text(v.mention(&found.path));
            }
        });
        (height, click)
    }
}

/// How places are pointed out.
#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    /// As if somebody went over them with a marker.
    Match,
    /// Like links.
    Link,
}

impl Mark {
    fn style(self, f: &mut egui::TextFormat, marked: bool, p: &Palette) {
        f.line_height = None;
        match self {
            _ if !marked => {}
            Self::Match => (f.background, f.color) = (p.mark, p.text),
            Self::Link => f.color = p.accent,
        }
    }
}

struct Shown {
    row: Row,
    rect: Rect,
    on: bool,
    mark: Mark,
}

enum Click {
    Fold(PathBuf),
    Open(To),
}

/// Splits a text into the marked parts and those between them.
fn pieces(text: &str, marks: &[Range<usize>], mut add: impl FnMut(&str, bool)) {
    let mut at = 0;
    for m in marks {
        if m.start > at {
            add(&text[at..m.start], false);
        }
        add(&text[m.start.max(at)..m.end.max(at)], true);
        at = at.max(m.end);
    }
    if at < text.len() || text.is_empty() {
        add(&text[at..], false);
    }
}

impl App {
    /// Shows the search panel with a query.
    pub fn search_for(&mut self, query: impl Into<String>) {
        self.search.query = query.into();
        self.side = crate::app::Side::Search;
        self.config.left = true;
    }

    /// Runs the query again if it or the notes changed.
    pub fn find_everywhere(&mut self) {
        let Some(v) = &self.vault else { return };
        let s = &mut self.search;
        let key = mix((&s.query, s.case, s.sort, self.revision, &v.root));
        if s.key == key {
            return;
        }
        s.key = key;
        match Query::parse(&s.query, s.case) {
            Ok(q) => {
                s.error = None;
                s.list.set(q.run(v, s.sort));
            }
            Err(e) => s.error = Some(e),
        }
    }

    pub(super) fn search_panel(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let id = Id::unique("search field");
        let mut picked = None;
        if ui.memory(|m| m.has_focus(id)) {
            let press = |ui: &Ui, m, k| ui.input_mut(|i| i.consume_key(m, k));
            for (key, back) in [(Key::ArrowDown, false), (Key::ArrowUp, true)] {
                if press(ui, Modifiers::NONE, key) {
                    self.search.list.step(back);
                }
            }
            let to = if press(ui, Modifiers::COMMAND, Key::Enter) {
                Some(To::NewTab)
            } else {
                press(ui, Modifiers::NONE, Key::Enter).then_some(To::Here)
            };
            if let Some(to) = to {
                self.find_everywhere();
                let list = &mut self.search.list;
                // Without a choice this is about the first place that was found.
                let first = list.rows.get(1).filter(|r| matches!(r, Row::Line(..)));
                let row = match list.chosen {
                    Some(i) => list.rows.get(i),
                    None => first.or(list.rows.first()),
                };
                picked = row.copied().and_then(|r| list.pick(r, to));
            }
            if press(ui, Modifiers::NONE, Key::Escape) {
                if self.search.query.is_empty() {
                    self.focus_editor = true;
                } else {
                    self.search.query.clear();
                }
            }
        }
        let clear = !self.search.query.is_empty();
        let field = TextEdit::singleline(&mut self.search.query)
            .id(id)
            .hint_text("Search in all notes")
            .margin(Margin { left: 30, right: if clear { 28 } else { 10 }, top: 7, bottom: 7 })
            .desired_width(f32::INFINITY);
        let r = ui.add(field);
        let at = r.rect.left_center() + vec2(16.0, 0.0);
        let glyph = icon::MAGNIFYING_GLASS;
        ui.painter().text(at, Align2::CENTER_CENTER, glyph, theme::icons(15.0), p.faint);
        if std::mem::take(&mut self.search.focus) {
            r.request_focus();
            super::find::select_all(ui, id, &self.search.query);
        }
        if clear {
            let at =
                Rect::from_center_size(r.rect.right_center() - vec2(16.0, 0.0), vec2(28.0, 28.0));
            let mut corner = ui.new_child(UiBuilder::new().max_rect(at));
            if self.icon_button(&mut corner, icon::X_CIRCLE, "Clear", false).clicked() {
                self.search.query.clear();
                self.search.focus = true;
            }
        }
        self.find_everywhere();
        ui.add_space(2.0);
        if self.search.query.trim().is_empty() {
            self.search_help(ui);
        } else {
            self.search_summary(ui);
            let Some(v) = &self.vault else { return };
            let clicked = self.search.list.show(ui, &p, v, Mark::Match);
            picked = picked.or(clicked);
        }
        if let Some(pick) = picked {
            self.open_match(pick);
        }
    }

    /// How much was found, and how the results are sorted.
    fn search_summary(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let s = &self.search;
            let found = &s.list.found;
            let (notes, count) = (found.len(), found.iter().map(|f| f.count).sum());
            let more = if found.iter().any(|f| f.more) { "Over " } else { "" };
            let many =
                |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
            let text = match &s.error {
                Some(_) => "Incomplete expression".to_owned(),
                None if notes == 0 => "Nothing found".to_owned(),
                None if count == 0 => many(notes, "note"),
                None => format!("{more}{} in {}", many(count, "place"), many(notes, "note")),
            };
            ui.add_space(4.0);
            let r = ui.add(Label::new(RichText::new(text).size(12.0).color(p.faint)).truncate());
            if let Some(e) = &s.error {
                r.on_hover_text(e);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let glyph = RichText::new(icon::SORT_ASCENDING).font(theme::icons(15.0));
                let button = egui::Button::new(glyph.color(p.muted)).frame_when_inactive(false);
                let menu = MenuButton::from_button(button).ui(ui, |ui| {
                    for (sort, label) in [
                        (Sort::Best, "Best match first"),
                        (Sort::Changed, "Last changed first"),
                        (Sort::Name, "By name"),
                    ] {
                        let on = self.search.sort == sort;
                        if entry(ui, if on { icon::CHECK } else { " " }, label, "").clicked() {
                            self.search.sort = sort;
                        }
                    }
                });
                menu.0.on_hover_text("Order");
                let color = if self.search.case { p.accent } else { p.faint };
                let fill = if self.search.case { p.accent_soft } else { Color32::TRANSPARENT };
                let text = RichText::new("Aa").size(12.5).color(color);
                let r = ui.add(egui::Button::new(text).fill(fill).corner_radius(6));
                if r.on_hover_text("Match case").clicked() {
                    self.search.case = !self.search.case;
                }
            });
        });
        ui.add_space(2.0);
    }

    /// What can be typed, for as long as nothing is.
    fn search_help(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut chosen = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if !self.search.history.is_empty() {
                self.heading(ui, "Recent");
                for q in &self.search.history {
                    if self.row(ui, icon::CLOCK_COUNTER_CLOCKWISE, q, 0.0, false).clicked() {
                        chosen = Some(q.clone());
                    }
                }
            }
            self.heading(ui, "Search more precisely");
            for (query, text) in HINTS {
                let mut job = super::job(query, 12.5, 500.0, p.muted);
                let mut faint = theme::text(12.5, 400.0, false, p.faint);
                faint.line_height = None;
                job.append(text, 8.0, faint);
                job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width());
                let r = ui.add(egui::Button::new(job).frame_when_inactive(false));
                if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    chosen = Some((*query).to_owned());
                }
            }
        });
        if let Some(query) = chosen {
            self.search.query = query;
            self.search.focus = true;
        }
    }

    /// Opens a search result and points out everything that matched in this note.
    fn open_match(&mut self, pick: Pick) {
        let query = self.search.query.trim().to_owned();
        self.search.history.retain(|q| *q != query);
        self.search.history.insert(0, query.clone());
        self.search.history.truncate(8);
        let places = Query::parse(&query, self.search.case).ok().and_then(|q| {
            let note = self.vault.as_ref()?.notes.get(&pick.path)?;
            Some((q.places(note), note.text.clone()))
        });
        let at = pick.at.clone();
        self.open_pick(pick);
        let Some((tab, file)) = self.front() else { return };
        // The note may have changed since it was saved the last time.
        if let Some((places, text)) = places
            && file.doc.text() == text
        {
            tab.view.current = at.and_then(|at| places.iter().position(|m| m.start >= at.start));
            tab.view.matches = places;
        }
    }

    pub(super) fn open_pick(&mut self, pick: Pick) {
        match pick.at {
            Some(at) => self.open_hit(&pick.path, at, pick.to),
            None => _ = self.open_note(&pick.path, pick.to),
        }
    }
}

/// Keys that lead to the panel, for its button.
pub(super) fn tip() -> String {
    format!("Search ({})", shortcut_text(Cmd::Search))
}
