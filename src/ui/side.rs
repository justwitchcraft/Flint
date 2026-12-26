//! The panels at both sides of the window.

use super::{BAR, job};
use crate::app::{App, Cmd, Overlay, Side};
use crate::edit::{self, Heading};
use crate::theme;
use crate::vault::{self, Hit};
use crate::workspace::To;
use eframe::egui::{
    Align, Button, CursorIcon, Frame, Label, Layout, Margin, Panel, Rect, RichText, ScrollArea,
    Sense, TextEdit, TextFormat, Ui, containers::menu::MenuButton, vec2,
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
        let p = self.palette;
        let bar = top(ui);
        self.bar(ui, bar, |app, ui| {
            if app.panel_button(ui, "Hide left panel", false).clicked() {
                app.config.left = false;
            }
            for (side, glyph, tip) in [
                (Side::Files, icon::FOLDER_SIMPLE, "Files"),
                (Side::Search, icon::MAGNIFYING_GLASS, "Search"),
                (Side::Tags, icon::HASH, "Tags"),
            ] {
                if app.icon_button(ui, glyph, tip, app.side == side).clicked() {
                    app.side = side;
                    app.focus_search = side == Side::Search;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if app.icon_button(ui, icon::NOTE_PENCIL, "New note", false).clicked() {
                    app.run(Cmd::NewNote, ui.ctx());
                }
                if app.icon_button(ui, icon::FOLDER_PLUS, "New folder", false).clicked() {
                    app.show(Overlay::NewFolder(PathBuf::new()));
                }
            });
        });
        ui.add_space(BAR + 4.0);
        Panel::bottom("left-foot")
            .frame(Frame::new().inner_margin(Margin { top: 6, ..Margin::ZERO }))
            .show_separator_line(false)
            .show(ui, |ui| self.foot(ui));
        match self.side {
            Side::Files => self.files(ui),
            Side::Search => self.search_panel(ui),
            Side::Tags => {
                let tags = self.vault.as_ref().map(|v| v.tags()).unwrap_or_default();
                if tags.is_empty() {
                    ui.label(RichText::new("No tags yet").color(p.faint));
                }
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (tag, n) in tags {
                        if self.row(ui, icon::HASH, &format!("{tag}  {n}"), 0.0, false).clicked() {
                            self.search = format!("#{tag}");
                            self.side = Side::Search;
                        }
                    }
                });
            }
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
                for (cmd, glyph, tip) in [
                    (Cmd::Settings, icon::GEAR_SIX, "Settings"),
                    (Cmd::Daily, icon::CALENDAR_BLANK, "Today's note"),
                    (Cmd::Graph, icon::GRAPH, "Graph"),
                ] {
                    if self.icon_button(ui, glyph, tip, false).clicked() {
                        self.run(cmd, ui.ctx());
                    }
                }
            });
        });
    }

    fn search_panel(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let edit = TextEdit::singleline(&mut self.search)
            .hint_text("Search words or #tag")
            .margin(Margin::symmetric(10, 7))
            .desired_width(f32::INFINITY);
        let r = ui.add(edit);
        if std::mem::take(&mut self.focus_search) {
            r.request_focus();
        }
        if let Some(v) = &self.vault
            && (self.hits.0 != self.search || self.hits.1 != self.revision)
        {
            self.hits = (self.search.clone(), self.revision, v.search(&self.search, 200));
        }
        ui.add_space(4.0);
        if self.hits.2.is_empty() && !self.search.trim().is_empty() {
            ui.label(RichText::new("No matches").color(p.faint));
        }
        let hits = std::mem::take(&mut self.hits.2);
        let picked = self.hit_list(ui, &hits);
        self.hits.2 = hits;
        self.pick_hit(ui, picked);
    }

    fn pick_hit(&mut self, ui: &Ui, picked: Option<(PathBuf, Option<Range<usize>>)>) {
        let Some((path, at)) = picked else { return };
        let to = To::click(ui.input(|i| i.modifiers.command));
        match at {
            Some(at) => self.open_hit(&path, at, to),
            None => _ = self.open_note(&path, to),
        }
    }

    /// Shows search results by note. Returns what was clicked: a note, or a place in it.
    fn hit_list(&self, ui: &mut Ui, hits: &[Hit]) -> Option<(PathBuf, Option<Range<usize>>)> {
        let p = &self.palette;
        let mut picked = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, h) in hits.iter().enumerate() {
                if i == 0 || hits[i - 1].path != h.path {
                    let name = vault::stem(&h.path);
                    if self.row(ui, icon::FILE_TEXT, &name, 0.0, false).clicked() {
                        picked = Some((h.path.clone(), None));
                    }
                }
                let line = h.text.trim_start_matches(['#', '-', '>', ' ']);
                if line.is_empty() {
                    continue;
                }
                let text = RichText::new(line).size(12.0).color(p.faint);
                let frame =
                    Frame::new().inner_margin(Margin { left: 29, right: 6, top: 0, bottom: 5 });
                let r = frame.show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(text).truncate().sense(Sense::click()))
                });
                if r.inner.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    picked = Some((h.path.clone(), Some(h.offset..h.offset)));
                }
            }
        });
        picked
    }

    pub(super) fn right(&mut self, ui: &mut Ui) {
        let bar = top(ui);
        self.bar(ui, bar, |app, ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                app.window_buttons(ui);
                ui.add_space(8.0);
                if app.panel_button(ui, "Hide right panel", true).clicked() {
                    app.config.right = false;
                }
            });
        });
        ui.add_space(BAR - 4.0);
        // Other pages are about the note that was open before.
        let path = self.current().or(self.recent.first().map(PathBuf::as_path));
        let Some(path) = path.map(Path::to_owned) else { return };
        self.outline(ui, &path);
        let Some(v) = &self.vault else { return };
        if self.backlinks.0.as_ref() != Some(&path) || self.backlinks.1 != self.revision {
            self.backlinks = (Some(path.clone()), self.revision, v.backlinks(&path));
        }
        let hits = std::mem::take(&mut self.backlinks.2);
        self.heading(ui, &format!("Linked from ({})", hits.len()));
        if hits.is_empty() {
            ui.label(RichText::new("No notes link here").size(12.5).color(self.palette.faint));
        }
        let picked = ui.push_id("backlinks", |ui| self.hit_list(ui, &hits)).inner;
        self.backlinks.2 = hits;
        self.pick_hit(ui, picked);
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
                    if self.row(ui, "", &h.text, indent, current == Some(i)).clicked() {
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

/// Headings of a note, the note's path and the version of its text.
pub type Outline = (PathBuf, u64, Vec<Heading>);
