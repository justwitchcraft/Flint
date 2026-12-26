//! The panels at both sides of the window.

use super::bookmarks::Bookmark;
use super::card::Over;
use super::dock::Edge;
use super::month::{self, Field, Marks, Month};
use super::search::{Clicked, List, Mark, Style, within};
use super::{BAR, job, many};
use crate::app::{App, Side};
use crate::cmd::{Cmd, shortcut_text};
use crate::edit::{self, Heading};
use crate::moves::Text;
use crate::render::Dest;
use crate::theme;
use crate::workspace::{Page, To};
use crate::{mentions, search};
use chrono::Local;
use eframe::egui::{
    Align, Button, CursorIcon, Frame, Label, Layout, Margin, Panel, Rect, RichText, ScrollArea,
    Sense, TextFormat, Ui, containers::menu::MenuButton, vec2,
};
use egui_phosphor::regular as icon;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The top of a panel, which lines up with the tabs.
fn top(ui: &Ui) -> Rect {
    Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), BAR))
}

impl App {
    pub(super) fn left(&mut self, ui: &mut Ui) {
        let bar = top(ui);
        self.bar(ui, bar, |app, ui| {
            if app.panel_button(ui, "Hide left panel", false).clicked() {
                app.hide_panel(Edge::Left);
            }
            for (side, glyph, tip) in [
                (Side::Files, icon::FOLDER_SIMPLE, "Files".to_owned()),
                (Side::Search, icon::MAGNIFYING_GLASS, super::search::tip()),
                (Side::Tags, icon::HASH, "Tags".to_owned()),
            ] {
                if app.icon_button(ui, glyph, &tip, app.side == side).clicked() {
                    app.side = side;
                    app.search.focus = side == Side::Search;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = format!("New note ({})", shortcut_text(Cmd::NewNote));
                if app.icon_button(ui, icon::NOTE_PENCIL, &tip, false).clicked() {
                    app.run(Cmd::NewNote, ui.ctx());
                }
                match app.side {
                    Side::Files => app.tree_menu(ui),
                    Side::Tags => app.tags_menu(ui),
                    Side::Search => {}
                }
            });
        });
        ui.add_space(BAR + 4.0);
        Panel::bottom("left-foot")
            .frame(Frame::new().inner_margin(Margin { top: 6, ..Margin::ZERO }))
            .show_separator_line(false)
            .show(ui, |ui| {
                if self.config.calendar {
                    self.calendar(ui);
                    ui.add_space(4.0);
                }
                self.foot(ui);
            });
        match self.side {
            Side::Files => self.files(ui),
            Side::Search => self.search_panel(ui),
            Side::Tags => self.tag_tree(ui),
        }
    }

    /// A month, to open the note of a day.
    fn calendar(&mut self, ui: &mut Ui) {
        self.find_days();
        let chosen = self.current().and_then(|p| self.day_of(p));
        // It follows the notes that are opened.
        if self.days.shown != chosen {
            self.days.shown = chosen;
            self.month = chosen.map_or(self.month, month::first);
        }
        let mut shown = self.month;
        self.find_tasks();
        let look = Month { palette: &self.palette, today: Local::now().date_naive(), chosen };
        let marks = |day| Marks {
            note: self.days.notes.contains_key(&day),
            tasks: self.tasks.days.contains(&day),
        };
        let found = look.show(ui, &mut shown, marks);
        self.month = shown;
        let Some(Field { day, response: r }) = found else { return };
        let (new_tab, middle) = (ui.input(|i| i.modifiers.command), r.middle_clicked());
        if r.clicked() || middle {
            let to = if new_tab || middle { To::NewTab } else { To::Reuse };
            self.open_daily(day, to);
        } else if let Some(path) = self.days.notes.get(&day) {
            let target = path.to_string_lossy().into_owned();
            let dest = Dest::Note { target, heading: None };
            let (from, pane) = (PathBuf::new(), self.focus);
            let rect = r.rect.with_max_x(ui.max_rect().right());
            self.cards.over(Over { dest, rect, from, pane, beside: true });
        }
    }

    /// The folder that is open, and what concerns all of it.
    fn foot(&mut self, ui: &mut Ui) {
        let root = self.vault.as_ref().map(|v| v.root.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let mut label = job(&name, 13.5, 500.0, self.palette.muted);
            label.append(
                icon::CARET_UP_DOWN,
                5.0,
                TextFormat::simple(theme::icons(12.0), self.palette.faint),
            );
            let button = Button::new(label).frame_when_inactive(false);
            let menu = MenuButton::from_button(button).ui(ui, |ui| {
                for r in self.config.recent.clone() {
                    let name = r.file_name().unwrap_or_default().to_string_lossy();
                    if ui.button(name).clicked() {
                        self.open_vault(&r);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Open another folder").clicked() {
                    self.pick_folder(ui.ctx());
                    ui.close();
                }
            });
            menu.0.on_hover_text(root.to_string_lossy());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let calendar = self.config.calendar;
                for (cmd, glyph, tip, on) in [
                    (Cmd::Settings, icon::GEAR_SIX, "Settings", false),
                    (Cmd::Calendar, icon::CALENDAR_BLANK, "Calendar", calendar),
                    (Cmd::Tasks, icon::LIST_CHECKS, "Tasks", false),
                    (Cmd::Graph, icon::GRAPH, "Graph", false),
                ] {
                    if self.icon_button(ui, glyph, tip, on).clicked() {
                        self.run(cmd, ui.ctx());
                    }
                }
            });
        });
    }

    /// The note that the right panel is about.
    pub(super) fn subject(&self) -> Option<&Path> {
        // Other pages are about the note beside them, and most are about the one before as well.
        let beside = || self.panes.iter().find_map(|p| p.tab()?.page.note());
        let before = || self.recent.first().filter(|_| !self.on_page(&Page::Tasks));
        self.current().or_else(beside).or_else(|| before().map(PathBuf::as_path))
    }

    pub(super) fn right(&mut self, ui: &mut Ui) {
        let bar = top(ui);
        self.bar(ui, bar, |app, ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                app.window_buttons(ui);
                ui.add_space(8.0);
                if app.panel_button(ui, "Hide right panel", true).clicked() {
                    app.hide_panel(Edge::Right);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let on = app.config.map;
                    if app.icon_button(ui, icon::GRAPH, "Map of links", on).clicked() {
                        app.config.map = !on;
                    }
                });
            });
        });
        ui.add_space(BAR - 4.0);
        if let Some(path) = self.tab().and_then(|t| t.page.pdf()).map(Path::to_owned) {
            self.contents(ui);
            return self.links(ui, &path);
        }
        let Some(path) = self.subject().map(Path::to_owned) else { return };
        if self.config.map {
            self.map(ui, &path);
        }
        self.outline(ui, &path);
        self.links(ui, &path);
    }

    /// Notes that link to a note, or that only have its name in their text.
    fn links(&mut self, ui: &mut Ui, path: &Path) {
        let p = self.palette;
        let Some(v) = &self.vault else { return };
        let l = &mut self.links;
        if l.key.as_ref().is_none_or(|k| k.0 != path || k.1 != self.revision) {
            l.key = Some((path.to_owned(), self.revision));
            self.web.read(v, self.revision);
            l.from.set(search::backlinks(v, &self.web, path));
            l.mentions.set(mentions::mentions(v, path));
        }
        let mut all = false;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            for (on, name, list) in
                [(false, "Linked from", &l.from), (true, "Mentioned in", &l.mentions)]
            {
                let active = l.show_mentions == on;
                let (weight, color) = if active { (600.0, p.muted) } else { (450.0, p.faint) };
                let text = job(&format!("{name} ({})", list.found.len()), 12.0, weight, color);
                let label = Label::new(text).selectable(false).sense(Sense::click());
                let r = ui.add(label).on_hover_cursor(CursorIcon::PointingHand);
                let r = if on { r.on_hover_text("Has this name, but no link") } else { r };
                if r.clicked() {
                    l.show_mentions = on;
                }
            }
        });
        ui.add_space(2.0);
        let (list, act) = match l.show_mentions {
            true => (&mut l.mentions, Some((icon::LINK, "Make this a link"))),
            false => (&mut l.from, None),
        };
        if list.found.is_empty() {
            let text = match l.show_mentions {
                true => "No other note has this name in its text",
                false => "No notes link here",
            };
            ui.add(Label::new(RichText::new(text).size(12.5).color(p.faint)).wrap());
            return;
        }
        if l.show_mentions && list.found.len() > 1 {
            all = ui.button("Link all of them").clicked();
        }
        let style = Style { mark: Mark::Link, replace: None, act };
        let clicked = ui.push_id("links", |ui| list.show(ui, &p, v, style)).inner;
        match clicked {
            Some(Clicked::Pick(pick)) => self.open_pick(pick),
            Some(Clicked::Act(note, line)) => self.link_mentions(path, &[note], line),
            None if all => {
                let notes: Vec<_> = list.found.iter().map(|f| f.path.clone()).collect();
                self.link_mentions(path, &notes, None);
            }
            None => {}
        }
    }

    /// Turns the name of a note into links in some notes, or only in one line.
    fn link_mentions(&mut self, to: &Path, notes: &[PathBuf], line: Option<Range<usize>>) {
        if !self.settle(line.is_some()) {
            return;
        }
        let Some(v) = &self.vault else { return };
        let mut count = 0;
        let texts = notes.iter().filter_map(|path| {
            let note = v.notes.get(path)?;
            let (after, n) = mentions::link(v, to, note, |r| within(&line, r))?;
            count += n;
            Some(Text { path: path.clone(), before: note.text.clone(), after })
        });
        let texts: Vec<Text> = texts.collect();
        let text = |notes| format!("Linked {} in {}", many(count, "place"), many(notes, "note"));
        self.rewrite(texts, text);
    }

    /// The table of contents of a PDF.
    fn contents(&mut self, ui: &mut Ui) {
        self.heading(ui, "Contents");
        let Some(paper) = self.paper_in_front(ui.ctx()) else { return };
        if paper.parts.is_empty() {
            let text = RichText::new("This file has no table of contents").size(12.5);
            ui.add(Label::new(text.color(self.palette.faint)).wrap());
        }
        let here = self.tab().map_or((0, 0.0), |t| t.reader.place);
        // What is a little below the edge is what someone looks at.
        let here = (here.0, here.1 + 90.0);
        let current = paper.parts.iter().rposition(|p| p.place <= here);
        let mut go = None;
        let half = ui.available_height() * 0.65;
        ScrollArea::vertical().id_salt("contents").max_height(half).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, part) in paper.parts.iter().enumerate() {
                let indent = f32::from(part.level - 1) * 12.0;
                ui.push_id(i, |ui| {
                    if self.row(ui, "", &part.text, indent, current == Some(i)).clicked() {
                        go = Some(part.place);
                    }
                });
            }
        });
        if let Some(place) = go {
            self.turn_to(place);
        }
        ui.add_space(10.0);
    }

    /// Headings of a note. The one being read or written is marked.
    fn outline(&mut self, ui: &mut Ui, path: &Path) {
        self.heading(ui, "Outline");
        let Some(file) = self.files.get(path) else { return };
        let version = file.doc.version();
        if self.outline.0 != path || self.outline.1 != version {
            self.outline = (path.to_owned(), version, edit::headings(&file.doc));
        }
        let headings = std::mem::take(&mut self.outline.2);
        if headings.is_empty() {
            ui.label(RichText::new("No headings").size(12.5).color(self.palette.faint));
        }
        let least = headings.iter().map(|h| h.level).min().unwrap_or(1);
        let here = self.tab().map_or(0, |t| t.view.place_in_text());
        let current = headings.iter().rposition(|h| h.pos <= here);
        let mut jump = None;
        let half = ui.available_height() * 0.5;
        ScrollArea::vertical().id_salt("outline").max_height(half).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, h) in headings.iter().enumerate() {
                ui.push_id(i, |ui| {
                    let indent = f32::from(h.level - least) * 12.0;
                    let r = self.row(ui, "", &h.text, indent, current == Some(i));
                    r.context_menu(|ui| {
                        self.bookmark_entry(ui, Bookmark::Heading(path.to_owned(), h.text.clone()));
                    });
                    if r.clicked() {
                        jump = Some(h.pos);
                    }
                });
            }
        });
        self.outline.2 = headings;
        if let Some(at) = jump
            && let Some((tab, file)) = self.front()
        {
            tab.view.select(&file.doc, at..at);
            self.focus_editor = true;
        }
        ui.add_space(10.0);
    }
}

/// What the right panel knows about links to a note.
#[derive(Default)]
pub struct Links {
    /// The note, and the revision of all notes this was true for.
    key: Option<(PathBuf, u64)>,
    pub from: List,
    pub mentions: List,
    pub show_mentions: bool,
}

impl Links {
    /// Says that the next revision only changes the text of this note.
    pub fn keep(&mut self, path: &Path, revision: u64) {
        if let Some(k) = self.key.as_mut().filter(|k| k.0 == path && k.1 == revision) {
            k.1 += 1;
        }
    }
}

/// Headings of a note, the note's path and the version of its text.
pub type Outline = (PathBuf, u64, Vec<Heading>);
