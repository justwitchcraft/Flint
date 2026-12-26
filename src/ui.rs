//! Window layout: side panels, tabs, the page, the graph and overlays.

use crate::app::{App, COMMANDS, Cmd, Overlay, Side, floor, fuzzy, hash, shortcut_text};
use crate::config::Mode;
use crate::graph::Kind;
use crate::render::{self, Action, View};
use crate::theme;
use crate::{editor, md, vault};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, CornerRadius, CursorIcon, FontId, Frame, Key, Label,
    Layout, Margin, Modifiers, Panel, Rect, Response, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, UiBuilder, ViewportCommand, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let blur = self.config.blur && self.config.opacity < 1.0;
        if self.blurred != Some(blur)
            && let Some(window) = frame.winit_window()
        {
            window.set_blur(blur);
            #[cfg(target_os = "linux")]
            {
                if self.blurred.is_none() {
                    self.wayland_blur = crate::blur::Blur::new(&*frame);
                }
                if let Some(b) = &mut self.wayland_blur {
                    b.set(blur);
                }
            }
            self.blurred = Some(blur);
            ui.ctx().request_repaint();
        }
        self.draw(ui);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self) {
        self.save_all();
        self.save_config();
    }
}

fn dialog(ctx: &egui::Context) -> Frame {
    Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(18)
}

fn job(text: &str, size: f32, weight: f32, color: egui::Color32) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::default();
    let mut f = theme::text(size, weight, false, color);
    f.line_height = None;
    j.append(text, 0.0, f);
    j
}

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        if self.overlay.is_none() && self.confirm_trash.is_none() {
            self.shortcuts(&ctx);
        }
        let margin = Margin::symmetric(10, 6);
        Panel::top("title")
            .frame(Frame::new().fill(self.palette.base_fill()).inner_margin(margin))
            .exact_size(40.0)
            .resizable(false)
            .show_separator_line(false)
            .show(ui, |ui| self.title_bar(ui));
        resize_edges(&ctx);
        if self.vault.is_none() {
            self.welcome(ui);
            self.toast(&ctx);
            return;
        }
        if self.config.left {
            let frame = Frame::new().fill(self.palette.base_fill()).inner_margin(Margin {
                left: 10,
                right: 10,
                top: 0,
                bottom: 10,
            });
            Panel::left("left")
                .frame(frame)
                .default_size(250.0)
                .size_range(190.0..=460.0)
                .show_separator_line(false)
                .show(ui, |ui| self.left(ui));
        }
        if self.config.right && !self.show_graph && !self.tabs.is_empty() {
            let frame = Frame::new().fill(self.palette.base_fill()).inner_margin(Margin {
                left: 12,
                right: 12,
                top: 0,
                bottom: 12,
            });
            Panel::right("right")
                .frame(frame)
                .default_size(230.0)
                .size_range(170.0..=420.0)
                .show_separator_line(false)
                .show(ui, |ui| self.right(ui));
        }
        let right = self.config.right && !self.show_graph && !self.tabs.is_empty();
        let gap = |open: bool| if open { 0 } else { 8 };
        let margin = Margin { left: gap(self.config.left), right: gap(right), top: 0, bottom: 8 };
        let frame = Frame::new().fill(self.palette.base_fill()).inner_margin(margin);
        CentralPanel::default().frame(frame).show(ui, |ui| self.center(ui));
        self.overlays(&ctx);
        self.toast(&ctx);
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let p = self.palette;
        CentralPanel::default().frame(Frame::new().fill(p.base_fill())).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.3);
                ui.label(RichText::new(icon::FIRE_SIMPLE).font(theme::icons(44.0)).color(p.accent));
                ui.label(job("Flint", 30.0, 700.0, p.text));
                ui.label(RichText::new("Open a folder of Markdown notes to start").color(p.muted));
                ui.add_space(16.0);
                let text = RichText::new("Open folder").color(p.page).size(15.0);
                let button = Button::new(text).fill(p.accent).min_size(vec2(140.0, 36.0));
                if ui.add(button).clicked() {
                    self.pick_folder(ui.ctx());
                }
                ui.add_space(16.0);
                for r in self.config.recent.clone() {
                    let text = RichText::new(r.to_string_lossy()).color(p.muted);
                    if ui.add(Button::new(text).frame(false)).clicked() {
                        self.open_vault(&r);
                    }
                }
            });
        });
    }

    fn icon_button(&self, ui: &mut Ui, glyph: &str, tip: &str, on: bool) -> Response {
        let p = &self.palette;
        let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        if resp.hovered() || on {
            let fill = if on { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        }
        let color = if on { p.accent } else { p.muted };
        let font = theme::icons(17.0);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, font, color);
        resp.on_hover_text(tip)
    }

    /// A full-width list row with an optional icon.
    fn row(&self, ui: &mut Ui, glyph: &str, text: &str, indent: f32, on: bool) -> Response {
        let p = &self.palette;
        let size = vec2(ui.available_width(), 27.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, text));
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        if on || resp.hovered() {
            let fill = if on { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        }
        let mut x = rect.left() + 8.0 + indent;
        if !glyph.is_empty() {
            let at = egui::pos2(x, rect.center().y);
            let color = if on { p.accent } else { p.faint };
            ui.painter().text(at, Align2::LEFT_CENTER, glyph, theme::icons(14.0), color);
            x += 21.0;
        }
        let color = if on || resp.hovered() { p.text } else { p.muted };
        let mut j = job(text, 13.5, if on { 550.0 } else { 420.0 }, color);
        j.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - x - 6.0).max(1.0));
        let galley = ui.fonts_mut(|f| f.layout_job(j));
        let at = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
        resp
    }

    fn heading(&self, ui: &mut Ui, text: &str) {
        ui.add_space(8.0);
        ui.label(job(text, 12.0, 600.0, self.palette.faint));
        ui.add_space(2.0);
    }

    fn left(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let root = self.vault.as_ref().map(|v| v.root.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (side, glyph, tip) in [
                (Side::Files, icon::FOLDER_SIMPLE, "Files"),
                (Side::Search, icon::MAGNIFYING_GLASS, "Search"),
                (Side::Tags, icon::HASH, "Tags"),
            ] {
                if self.icon_button(ui, glyph, tip, self.side == side).clicked() {
                    self.side = side;
                    self.focus_search = side == Side::Search;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.icon_button(ui, icon::NOTE_PENCIL, "New note", false).clicked() {
                    self.run(Cmd::NewNote, ui.ctx());
                }
                if self.icon_button(ui, icon::FOLDER_PLUS, "New folder", false).clicked() {
                    self.show(Overlay::NewFolder(PathBuf::new()));
                }
            });
        });
        ui.add_space(6.0);
        Panel::bottom("left-foot")
            .frame(Frame::new().inner_margin(Margin { top: 6, ..Margin::ZERO }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let menu = ui.menu_button(RichText::new(name).color(p.muted), |ui| {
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
                    menu.response.on_hover_text(root.to_string_lossy());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (cmd, glyph, tip) in [
                            (Cmd::Settings, icon::GEAR_SIX, "Settings"),
                            (Cmd::Daily, icon::CALENDAR_BLANK, "Today's note"),
                            (Cmd::Graph, icon::GRAPH, "Graph"),
                        ] {
                            let on = cmd == Cmd::Graph && self.show_graph;
                            if self.icon_button(ui, glyph, tip, on).clicked() {
                                self.run(cmd, ui.ctx());
                            }
                        }
                    });
                });
            });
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

    fn files(&mut self, ui: &mut Ui) {
        let Some(v) = &self.vault else { return };
        // Flatten the visible part of the tree first, so drawing can freely change state.
        let mut rows: Vec<(PathBuf, bool)> = Vec::new();
        fn walk(
            dir: &Path,
            v: &vault::Vault,
            open: &std::collections::HashSet<PathBuf>,
            out: &mut Vec<(PathBuf, bool)>,
        ) {
            let by_name = |p: &PathBuf| p.to_string_lossy().to_lowercase();
            let here = |p: &&PathBuf| p.parent() == Some(dir);
            let mut dirs: Vec<_> = v.folders.iter().filter(here).cloned().collect();
            dirs.sort_by_key(by_name);
            for d in dirs {
                out.push((d.clone(), true));
                if open.contains(&d) {
                    walk(&d, v, open, out);
                }
            }
            let mut files: Vec<_> = v.notes.keys().chain(&v.files).filter(here).cloned().collect();
            files.sort_by_key(by_name);
            out.extend(files.into_iter().map(|f| (f, false)));
        }
        walk(Path::new(""), v, &self.expanded, &mut rows);

        let current = self.current();
        let mut moved: Option<(PathBuf, PathBuf)> = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (path, is_dir) in rows {
                let indent = (path.components().count() - 1) as f32 * 14.0;
                let note = !is_dir && vault::is_note(&path);
                let name = if note {
                    vault::stem(&path)
                } else {
                    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
                };
                let glyph = match (is_dir, note) {
                    (true, _) if self.expanded.contains(&path) => icon::CARET_DOWN,
                    (true, _) => icon::CARET_RIGHT,
                    (_, true) => icon::FILE_TEXT,
                    _ => icon::PAPERCLIP,
                };
                let on = current.as_ref() == Some(&path) && !self.show_graph;
                let r = self.row(ui, glyph, &name, indent, on);
                if is_dir {
                    if r.clicked() && !self.expanded.remove(&path) {
                        self.expanded.insert(path.clone());
                    }
                    if r.dnd_hover_payload::<PathBuf>().is_some() {
                        let edge = Stroke::new(1.5, self.palette.accent);
                        let kind = egui::StrokeKind::Inside;
                        ui.painter().rect_stroke(r.rect, CornerRadius::same(6), edge, kind);
                    }
                    if let Some(from) = r.dnd_release_payload::<PathBuf>() {
                        moved = Some((from.as_ref().clone(), path.clone()));
                    }
                    r.context_menu(|ui| {
                        if ui.button("New note here").clicked() {
                            self.expanded.insert(path.clone());
                            self.new_note(&path);
                            ui.close();
                        }
                        if ui.button("New folder here").clicked() {
                            self.show(Overlay::NewFolder(path.clone()));
                            ui.close();
                        }
                    });
                } else if note {
                    r.dnd_set_drag_payload(path.clone());
                    if r.clicked() {
                        let new_tab = ui.input(|i| i.modifiers.command);
                        self.open_note(&path, new_tab);
                    } else if r.middle_clicked() {
                        self.open_note(&path, true);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Open in new tab").clicked() {
                            self.open_note(&path, true);
                            ui.close();
                        }
                        if ui.button("Rename or move").clicked() {
                            self.show(Overlay::Rename(path.clone()));
                            ui.close();
                        }
                        if ui.button("Copy link").clicked() {
                            ui.ctx().copy_text(format!("[[{name}]]"));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Move to trash").clicked() {
                            self.confirm_trash = Some(path.clone());
                            ui.close();
                        }
                    });
                }
            }
            // Dropping on the empty space below moves a note to the top level.
            let rest = ui.available_size().max(vec2(10.0, 40.0));
            let (_, r) = ui.allocate_exact_size(rest, Sense::hover());
            if let Some(from) = r.dnd_release_payload::<PathBuf>() {
                moved = Some((from.as_ref().clone(), PathBuf::new()));
            }
        });
        if let Some((from, dir)) = moved {
            let to = dir.join(vault::stem(&from));
            self.rename(&from, &to.to_string_lossy());
        }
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
        if let Some((path, offset)) = picked {
            self.open_hit(&path, offset);
        }
    }

    fn hit_list(&self, ui: &mut Ui, hits: &[vault::Hit]) -> Option<(PathBuf, usize)> {
        let p = &self.palette;
        let mut picked = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, h) in hits.iter().enumerate() {
                if i == 0 || hits[i - 1].path != h.path {
                    let name = vault::stem(&h.path);
                    if self.row(ui, icon::FILE_TEXT, &name, 0.0, false).clicked() {
                        picked = Some((h.path.clone(), 0));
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
                    picked = Some((h.path.clone(), h.offset));
                }
            }
        });
        picked
    }

    fn right(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(path) = self.current() else { return };
        let Some(v) = &self.vault else { return };
        if self.backlinks.0.as_ref() != Some(&path) || self.backlinks.1 != self.revision {
            self.backlinks = (Some(path.clone()), self.revision, v.backlinks(&path));
        }
        let headings = v.notes.get(&path).map(|n| n.info.headings.clone()).unwrap_or_default();
        let half = ui.available_height() * 0.5;
        self.heading(ui, "Outline");
        if headings.is_empty() {
            ui.label(RichText::new("No headings").size(12.5).color(p.faint));
        }
        let mut jump = None;
        ScrollArea::vertical().id_salt("outline").max_height(half).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, h) in headings.iter().enumerate() {
                ui.push_id(i, |ui| {
                    let indent = (h.level - 1) as f32 * 12.0;
                    if self.row(ui, "", &h.text, indent, false).clicked() {
                        jump = Some(h.text.clone());
                    }
                });
            }
        });
        if let Some(h) = jump {
            self.jump_to_heading(&h);
        }
        ui.add_space(10.0);
        let hits = std::mem::take(&mut self.backlinks.2);
        self.heading(ui, &format!("Linked from ({})", hits.len()));
        if hits.is_empty() {
            ui.label(RichText::new("No notes link here").size(12.5).color(p.faint));
        }
        let picked = ui.push_id("backlinks", |ui| self.hit_list(ui, &hits)).inner;
        self.backlinks.2 = hits;
        if let Some((path, offset)) = picked {
            self.open_hit(&path, offset);
        }
    }

    fn center(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let frame = Frame::new()
            .fill(p.page_fill())
            .corner_radius(12)
            .stroke(Stroke::new(1.0, p.line.gamma_multiply(0.6)));
        frame.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            if self.show_graph {
                self.graph_view(ui);
            } else if self.tabs.is_empty() {
                self.empty(ui);
            } else {
                self.note(ui);
            }
        });
    }

    /// Tabs, view buttons and window buttons in one bar. Its empty parts move the window.
    fn title_bar(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let ctx = ui.ctx().clone();
        let bar = ui.max_rect().expand2(vec2(10.0, 6.0));
        let drag = ui.interact(bar, ui.scope_id().with("drag"), Sense::click_and_drag());
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if self.vault.is_none() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.window_buttons(ui, maximized);
                });
                return;
            }
            if self.icon_button(ui, icon::SIDEBAR_SIMPLE, "Left panel", false).clicked() {
                self.config.left = !self.config.left;
            }
            let (mut open, mut close) = (None, None);
            let space = (ui.available_width() - 300.0).max(80.0);
            ScrollArea::horizontal().max_width(space).auto_shrink([true, true]).show(ui, |ui| {
                for (i, t) in self.tabs.iter().enumerate() {
                    let on = i == self.active && !self.show_graph;
                    let name = vault::stem(&t.path);
                    let color = if on { p.text } else { p.muted };
                    let mut j = job(&name, 13.0, if on { 550.0 } else { 420.0 }, color);
                    j.wrap = egui::text::TextWrapping::truncate_at_width(170.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(j));
                    let size = vec2(galley.size().x + 40.0, 28.0);
                    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                    r.widget_info(|| {
                        let label = format!("Tab {name}");
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, label)
                    });
                    let x = Rect::from_center_size(
                        rect.right_center() - vec2(14.0, 0.0),
                        vec2(18.0, 18.0),
                    );
                    let over = ui.rect_contains_pointer(rect);
                    let on_x = ui.rect_contains_pointer(x);
                    if on || over {
                        let fill = if on { p.inset } else { p.hover };
                        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                    }
                    let at =
                        egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
                    ui.painter().galley(at, galley, color);
                    let font = theme::icons(12.0);
                    if over {
                        let color = if on_x { p.text } else { p.faint };
                        ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::X, font, color);
                    } else if t.dirty() {
                        ui.painter().circle_filled(x.center(), 3.0, p.accent);
                    }
                    if r.middle_clicked() || (r.clicked() && on_x) {
                        close = Some(i);
                    } else if r.clicked() {
                        open = Some(i);
                    }
                }
            });
            if let Some(i) = open {
                self.active = i;
                self.show_graph = false;
            }
            if let Some(i) = close {
                self.close_tab(i);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                self.window_buttons(ui, maximized);
                ui.add_space(12.0);
                if self
                    .icon_button(ui, icon::LIST_DASHES, "Right panel", self.config.right)
                    .clicked()
                {
                    self.config.right = !self.config.right;
                }
                if self.show_graph || self.tabs.is_empty() {
                    return;
                }
                for (mode, glyph, tip) in [
                    (Mode::Split, icon::COLUMNS, "Edit and preview"),
                    (Mode::Edit, icon::PENCIL_SIMPLE, "Edit"),
                    (Mode::Read, icon::BOOK_OPEN, "Read"),
                ] {
                    if self.icon_button(ui, glyph, tip, self.config.mode == mode).clicked() {
                        self.config.mode = mode;
                        self.focus_editor = mode != Mode::Read;
                    }
                }
            });
        });
    }

    /// Adds close, maximize and minimize, from right to left.
    fn window_buttons(&self, ui: &mut Ui, maximized: bool) {
        let ctx = ui.ctx().clone();
        if self.icon_button(ui, icon::X, "Close", false).clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let (glyph, tip) =
            if maximized { (icon::CORNERS_IN, "Restore") } else { (icon::CORNERS_OUT, "Maximize") };
        if self.icon_button(ui, glyph, tip, false).clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        // niri has no minimized windows, so the button would do nothing there.
        if std::env::var_os("NIRI_SOCKET").is_none()
            && self.icon_button(ui, icon::MINUS, "Minimize", false).clicked()
        {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }

    fn empty(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            for cmd in [Cmd::QuickOpen, Cmd::NewNote, Cmd::Daily, Cmd::Palette] {
                let label = COMMANDS.iter().find(|c| c.0 == cmd).map_or("", |c| c.1);
                let text = RichText::new(format!("{label}   {}", shortcut_text(cmd)));
                if ui.add(Button::new(text.color(p.muted).size(14.0)).frame(false)).clicked() {
                    self.run(cmd, ui.ctx());
                }
                ui.add_space(6.0);
            }
        });
    }

    fn graph_view(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let area = ui.max_rect();
        let current = self.current();
        if let Some(v) = &self.vault {
            self.graph.build(v, self.revision, current.as_deref());
        }
        let clicked = self.graph.ui(ui, &p, current.as_deref());

        let corner = Rect::from_min_size(area.left_top() + vec2(14.0, 14.0), vec2(200.0, 300.0));
        ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
            Frame::new()
                .fill(p.page)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(10)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.spacing_mut().slider_width = 90.0;
                    let o = &mut self.graph.options;
                    let hint = "Filter by name";
                    ui.add(
                        TextEdit::singleline(&mut o.filter).hint_text(hint).desired_width(170.0),
                    );
                    ui.checkbox(&mut o.tags, "Tags");
                    ui.checkbox(&mut o.missing, "Missing notes");
                    ui.checkbox(&mut o.orphans, "Unlinked notes");
                    let mut local = o.local.is_some();
                    ui.add_enabled_ui(current.is_some(), |ui| {
                        ui.checkbox(&mut local, "Only near open note");
                    });
                    o.local = local.then(|| o.local.unwrap_or(1));
                    if let Some(depth) = &mut o.local {
                        ui.add(egui::Slider::new(depth, 1..=5).text("Depth"));
                    }
                    ui.add(
                        egui::Slider::new(&mut o.repel, 0.2..=3.0).show_value(false).text("Spread"),
                    );
                    ui.add(
                        egui::Slider::new(&mut o.distance, 40.0..=260.0)
                            .show_value(false)
                            .text("Links"),
                    );
                    ui.label(RichText::new(self.graph.summary()).size(11.5).color(p.faint));
                });
        });
        match clicked {
            Some(Kind::Note(path)) => self.open_note(&path, false),
            Some(Kind::Missing(name)) => self.follow(&name, None, false),
            Some(Kind::Tag(tag)) => {
                self.search = format!("#{tag}");
                self.side = Side::Search;
                self.config.left = true;
            }
            None => {}
        }
    }

    fn note(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        let foot = 26.0;
        let body = Rect::from_min_max(area.min, area.max - vec2(0.0, foot));
        match self.config.mode {
            Mode::Read => self.reader(ui, body),
            Mode::Edit => self.editor(ui, body),
            Mode::Split => {
                let (l, r) = body.split_left_right_at_fraction(0.5);
                self.editor(ui, l);
                let line = Stroke::new(1.0, self.palette.line);
                ui.painter().vline(l.right(), body.y_range().shrink(14.0), line);
                self.reader(ui, r);
            }
        }
        let Some(t) = self.tab() else { return };
        let key = hash(&t.text);
        if self.status.0 != key {
            self.status = (key, status(&t.text));
        }
        let status = &self.status.1;
        let at = area.right_bottom() - vec2(16.0, foot / 2.0 + 2.0);
        let font = FontId::proportional(11.5);
        ui.painter().text(at, Align2::RIGHT_CENTER, status, font, self.palette.faint);
    }

    /// Runs `f` in a scrolling, centered column of comfortable reading width.
    fn column<R>(&self, ui: &mut Ui, rect: Rect, salt: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
        let id = (salt, self.current());
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            ScrollArea::vertical()
                .id_salt(id)
                .auto_shrink(false)
                .show(ui, |ui| {
                    let full = ui.available_width();
                    let width = self.config.line_width.min(full - 48.0).max(120.0);
                    let side = ((full - width) / 2.0).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(side);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.add_space(28.0);
                            let r = f(ui);
                            ui.add_space(rect.height() * 0.4);
                            r
                        })
                        .inner
                    })
                    .inner
                })
                .inner
        })
        .inner
    }

    fn title(&self, ui: &mut Ui, path: &Path) {
        let size = self.config.font_size * 2.0;
        let title = job(&vault::stem(path), size, 720.0, self.palette.text);
        ui.add(Label::new(title).wrap());
        ui.add_space(10.0);
    }

    fn reader(&mut self, ui: &mut Ui, rect: Rect) {
        let i = self.active;
        let Some(tab) = self.tabs.get_mut(i) else { return };
        if tab.parsed.0 != tab.text || tab.parsed.1.is_empty() {
            tab.parsed = (tab.text.clone(), render::parse(&tab.text));
        }
        let path = tab.path.clone();
        let props = md::front_matter(&tab.text).0.map(md::properties).unwrap_or_default();
        let blocks = std::mem::take(&mut tab.parsed.1);
        let mut images = std::mem::take(&mut self.images);
        let mut scroll = self.scroll_heading.take();
        let mut actions = Vec::new();
        let p = self.palette;
        self.column(ui, rect, "read", |ui| {
            self.title(ui, &path);
            self.properties(ui, &props, &mut actions);
            let Some(vault) = &self.vault else { return };
            if blocks.is_empty() {
                ui.label(RichText::new("This note is empty").color(p.faint));
            }
            View {
                vault,
                images: &mut images,
                palette: &p,
                size: self.config.font_size,
                note: &path,
                actions: &mut actions,
                scroll: &mut scroll,
                depth: 0,
            }
            .show(ui, &blocks);
        });
        self.images = images;
        self.tabs[i].parsed.1 = blocks;
        for a in actions {
            self.act(a, ui.ctx());
        }
    }

    fn properties(&self, ui: &mut Ui, props: &[(String, Vec<String>)], out: &mut Vec<Action>) {
        if props.is_empty() {
            return;
        }
        let p = self.palette;
        egui::Grid::new("properties").num_columns(2).spacing(vec2(20.0, 6.0)).show(ui, |ui| {
            for (key, values) in props {
                ui.label(RichText::new(key).size(13.0).color(p.faint));
                ui.horizontal_wrapped(|ui| {
                    for v in values {
                        if key == "tags" || key == "tag" {
                            let tag = v.trim_start_matches('#');
                            let text = RichText::new(format!("#{tag}")).size(13.0).color(p.accent);
                            if ui.add(Button::new(text).small().fill(p.accent_soft)).clicked() {
                                let dest = render::Dest::Tag(tag.to_owned());
                                out.push(Action::Open { dest, new_tab: false });
                            }
                        } else {
                            ui.label(RichText::new(v).size(13.0).color(p.muted));
                        }
                    }
                });
                ui.end_row();
            }
        });
        ui.add_space(14.0);
    }

    fn editor(&mut self, ui: &mut Ui, rect: Rect) {
        let i = self.active;
        let Some(tab) = self.tabs.get_mut(i) else { return };
        let id = tab.id;
        let path = tab.path.clone();
        let mut text = std::mem::take(&mut tab.text);
        let before = text.len();
        let mut changed = false;
        let mut select = self.select.take();
        let focused = ui.memory(|m| m.has_focus(id)) && self.overlay.is_none();
        let cursor = floor(&text, self.cursor.start)..floor(&text, self.cursor.end);

        // Completion and list handling act on keys before the text field sees them.
        let matches = if focused && cursor.is_empty() && select.is_none() {
            self.completions(&text, cursor.end)
        } else {
            Vec::new()
        };
        if focused && select.is_none() {
            let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            if !matches.is_empty() {
                if key(Key::ArrowDown) {
                    self.completion += 1;
                }
                if key(Key::ArrowUp) {
                    self.completion = (self.completion + matches.len()).saturating_sub(1);
                }
                self.completion %= matches.len();
                if key(Key::Enter) || key(Key::Tab) {
                    select = complete(&mut text, cursor.end, &matches[self.completion]);
                    changed = true;
                }
            } else if cursor.is_empty()
                && ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none())
                && let Some(at) = editor::enter(&mut text, cursor.end)
            {
                key(Key::Enter);
                select = Some(at..at);
                changed = true;
            }
        }
        if let Some(sel) = &select {
            let at = |b: usize| egui::text::CCursor::new(text[..floor(&text, b)].chars().count());
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let range = egui::text::CCursorRange::two(at(sel.start), at(sel.end));
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), id);
        }
        if select.is_some() || std::mem::take(&mut self.focus_editor) {
            ui.memory_mut(|m| m.request_focus(id));
        }

        let p = self.palette;
        let size = self.config.font_size;
        let mut styled = std::mem::take(&mut self.styled);
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, width: f32| {
            let key = hash((buf.as_str(), size.to_bits(), p.dark));
            if styled.0 != key {
                styled = (key, editor::highlight(buf.as_str(), size, &p));
            }
            let mut job = styled.1.clone();
            job.wrap.max_width = width;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let mut follow = None;
        let mut picked = None;
        let highlighted = self.completion;
        let out = self.column(ui, rect, "edit", |ui| {
            self.title(ui, &path);
            let out = TextEdit::multiline(&mut text)
                .id(id)
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(f32::INFINITY)
                .desired_rows(12)
                .lock_focus(true)
                .hint_text("Start writing")
                .layouter(&mut layouter)
                .show(ui);
            let caret = out
                .cursor_range
                .map(|c| out.galley.pos_from_cursor(c.primary).translate(out.galley_pos.to_vec2()));
            if let Some(caret) = caret.filter(|_| select.is_some()) {
                ui.scroll_to_rect(caret.expand(40.0), None);
            }
            if let Some(caret) = caret.filter(|_| !matches.is_empty()) {
                picked = self.completion_popup(ui, caret, &matches, highlighted);
            }
            out
        });
        self.styled = styled;
        if let Some(name) = picked {
            select = complete(&mut text, cursor.end, &name);
            self.select = select;
            changed = true;
        }
        if let Some(c) = out.cursor_range {
            let byte = |c: egui::text::CCursor| {
                text.char_indices().nth(c.index.0).map_or(text.len(), |x| x.0)
            };
            let [a, b] = c.sorted_cursors();
            self.cursor = byte(a)..byte(b);
            if out.response.clicked() && ui.input(|i| i.modifiers.command) {
                follow = editor::link_at(&text, self.cursor.start);
            }
        }
        changed |= out.response.changed() || text.len() != before;
        let tab = &mut self.tabs[i];
        tab.text = text;
        if changed {
            tab.edited = Some(Instant::now());
            ui.ctx().request_repaint();
        }
        if let Some(l) = follow {
            self.follow(&l.target, l.heading, false);
        }
    }

    /// Note names matching an unfinished `[[link`.
    fn completions(&self, text: &str, at: usize) -> Vec<String> {
        let Some((_, query)) = editor::link_query(text, at) else { return Vec::new() };
        let Some(v) = &self.vault else { return Vec::new() };
        let mut found: Vec<_> =
            v.notes.values().filter_map(|n| Some((fuzzy(query, &n.name())?, n.name()))).collect();
        found.sort();
        found.dedup();
        found.into_iter().take(8).map(|f| f.1).collect()
    }

    fn completion_popup(&self, ui: &Ui, at: Rect, names: &[String], sel: usize) -> Option<String> {
        let mut picked = None;
        egui::Area::new(ui.scope_id().with("complete"))
            .order(egui::Order::Foreground)
            .fixed_pos(at.left_bottom() + vec2(0.0, 6.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(260.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (i, n) in names.iter().enumerate() {
                        let r = self.row(ui, icon::FILE_TEXT, n, 0.0, i == sel);
                        // React on press, before the editor loses focus.
                        if r.is_pointer_button_down_on() {
                            picked = Some(n.clone());
                        }
                    }
                });
            });
        picked
    }

    fn overlays(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.confirm_trash.clone() {
            let modal =
                egui::Modal::new(egui::Id::unique("trash")).frame(dialog(ctx)).show(ctx, |ui| {
                    ui.set_width(340.0);
                    let name = vault::stem(&path);
                    ui.label(RichText::new(format!("Move \"{name}\" to trash?")).size(16.0));
                    let note = "It stays in the .trash folder, so you can get it back.";
                    ui.label(RichText::new(note).color(self.palette.muted));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Move to trash").clicked() {
                            self.trash(&path);
                            self.confirm_trash = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_trash = None;
                        }
                    });
                });
            if modal.should_close() {
                self.confirm_trash = None;
            }
            return;
        }
        let Some(overlay) = self.overlay.clone() else { return };
        let area = egui::Modal::default_area(egui::Id::unique("overlay"))
            .anchor(Align2::CENTER_TOP, vec2(0.0, 90.0));
        let modal = egui::Modal::new(egui::Id::unique("overlay"))
            .area(area)
            .frame(dialog(ctx))
            .show(ctx, |ui| {
                ui.set_width(520.0f32.min(ctx.content_rect().width() - 60.0));
                match &overlay {
                    Overlay::Settings => self.settings(ui),
                    Overlay::Rename(path) => {
                        let hint = "Folder/Name";
                        if self.prompt(ui, "Rename or move note", hint) {
                            let name = self.query.clone();
                            self.rename(path, &name);
                            self.overlay = None;
                        }
                    }
                    Overlay::NewFolder(dir) => {
                        if self.prompt(ui, "New folder", "Name") {
                            let name = self.query.trim().to_owned();
                            if !name.is_empty() {
                                self.new_folder(&dir.join(name));
                            }
                            self.overlay = None;
                        }
                    }
                    Overlay::Switcher | Overlay::Commands | Overlay::Templates => {
                        self.picker_list(ui, &overlay);
                    }
                }
            });
        // Only close what was open before this frame, since a command may open another overlay.
        if modal.should_close() && self.overlay.as_ref() == Some(&overlay) {
            self.overlay = None;
        }
        if self.overlay.is_none() && overlay == Overlay::Settings {
            self.save_config();
        }
    }

    /// One-line input. Returns true when confirmed with Enter.
    fn prompt(&mut self, ui: &mut Ui, title: &str, hint: &str) -> bool {
        ui.label(job(title, 15.0, 600.0, self.palette.text));
        ui.add_space(6.0);
        let edit = TextEdit::singleline(&mut self.query)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 8))
            .desired_width(f32::INFINITY);
        let r = ui.add(edit);
        if std::mem::take(&mut self.focus_overlay) {
            r.request_focus();
        }
        r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    fn picker_list(&mut self, ui: &mut Ui, overlay: &Overlay) {
        let p = self.palette;
        let step = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (down, up, enter) = (step(Key::ArrowDown), step(Key::ArrowUp), step(Key::Enter));
        let hint = match overlay {
            Overlay::Switcher => "Find or create a note",
            Overlay::Commands => "Run a command",
            _ => "Choose a template",
        };
        let edit = TextEdit::singleline(&mut self.query)
            .hint_text(hint)
            .font(FontId::proportional(16.0))
            .margin(Margin::symmetric(12, 10))
            .desired_width(f32::INFINITY);
        let r = ui.add(edit);
        if std::mem::take(&mut self.focus_overlay) {
            r.request_focus();
        }
        if r.changed() {
            self.selected = 0;
        }

        enum Pick {
            Note(PathBuf),
            Create(String),
            Run(Cmd),
        }
        let query = self.query.trim().to_owned();
        let mut items: Vec<(usize, String, String, Pick)> = Vec::new();
        match overlay {
            Overlay::Commands => {
                for (cmd, label, _) in COMMANDS {
                    if let Some(score) = fuzzy(&query, label) {
                        let score = if query.is_empty() { 0 } else { score };
                        let keys = shortcut_text(*cmd);
                        items.push((score, label.to_string(), keys, Pick::Run(*cmd)));
                    }
                }
            }
            _ => {
                let paths: Vec<PathBuf> = match (overlay, &self.vault) {
                    (Overlay::Templates, _) => self.templates(),
                    (_, Some(v)) => v.notes.keys().cloned().collect(),
                    _ => Vec::new(),
                };
                for path in paths {
                    let name = vault::stem(&path);
                    let full = path.with_extension("").to_string_lossy().into_owned();
                    let score = fuzzy(&query, &name).or(fuzzy(&query, &full).map(|s| s + 9000));
                    if let Some(score) = score {
                        let dir = path.parent().unwrap_or(Path::new("")).to_string_lossy();
                        items.push((score, name, dir.into_owned(), Pick::Note(path.clone())));
                    }
                }
            }
        }
        items.sort_by_key(|i| i.0);
        items.truncate(60);
        let exact = items.iter().any(|i| i.1.to_lowercase() == query.to_lowercase());
        if *overlay == Overlay::Switcher && !query.is_empty() && !exact {
            items.push((0, format!("Create \"{query}\""), String::new(), Pick::Create(query)));
        }
        let n = items.len();
        if n == 0 {
            let text = match overlay {
                Overlay::Templates => format!(
                    "No templates. Put notes in the \"{}\" folder to use them here.",
                    self.config.template_folder
                ),
                _ => "No matches".to_owned(),
            };
            ui.add_space(8.0);
            ui.label(RichText::new(text).color(p.faint));
            return;
        }
        if down {
            self.selected += 1;
        }
        if up {
            self.selected += n - 1;
        }
        self.selected %= n;
        ui.add_space(6.0);
        let mut chosen = enter.then_some(self.selected);
        ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (i, (_, label, detail, pick)) in items.iter().enumerate() {
                let glyph = match pick {
                    Pick::Note(_) => icon::FILE_TEXT,
                    Pick::Create(_) => icon::PLUS,
                    Pick::Run(_) => "",
                };
                let r = self.row(ui, glyph, label, 0.0, i == self.selected);
                let at = r.rect.right_center() - vec2(10.0, 0.0);
                let font = FontId::proportional(12.0);
                ui.painter().text(at, Align2::RIGHT_CENTER, detail, font, p.faint);
                if i == self.selected && (up || down) {
                    r.scroll_to_me(None);
                }
                if r.clicked() {
                    chosen = Some(i);
                }
            }
        });
        let Some((.., pick)) = chosen.map(|i| items.swap_remove(i)) else { return };
        self.overlay = None;
        match pick {
            Pick::Note(path) if *overlay == Overlay::Templates => self.insert_template(&path),
            Pick::Note(path) => {
                let new_tab = ui.input(|i| i.modifiers.command);
                self.open_note(&path, new_tab);
            }
            Pick::Create(name) => {
                let path = PathBuf::from(&name);
                let dir = path.parent().unwrap_or(Path::new("")).to_owned();
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if let Some(path) = self.create(&dir, &name, "") {
                    self.open_note(&path, false);
                    self.config.mode = Mode::Edit;
                    self.focus_editor = true;
                }
            }
            Pick::Run(cmd) => self.run(cmd, ui.ctx()),
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let p = self.palette;
        ui.label(job("Settings", 18.0, 650.0, p.text));
        ui.add_space(10.0);
        let look = |c: &crate::config::Config| (c.dark, c.accent, c.opacity);
        let before = look(&self.config);
        egui::Grid::new("settings").num_columns(2).spacing(vec2(30.0, 12.0)).show(ui, |ui| {
            ui.label("Theme");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.config.dark, true, "Dark");
                ui.selectable_value(&mut self.config.dark, false, "Light");
            });
            ui.end_row();
            ui.label("Accent color");
            ui.horizontal(|ui| {
                for (name, color) in theme::ACCENTS {
                    let on = self.config.accent == color;
                    let (rect, r) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name)
                    });
                    let fill = egui::Color32::from_rgb(color[0], color[1], color[2]);
                    ui.painter().circle_filled(rect.center(), 8.0, fill);
                    if on || r.hovered() {
                        let edge = if on { p.text } else { p.faint };
                        ui.painter().circle_stroke(rect.center(), 11.0, Stroke::new(1.5, edge));
                    }
                    if r.on_hover_text(name).clicked() {
                        self.config.accent = color;
                    }
                }
                ui.color_edit_button_srgb(&mut self.config.accent).on_hover_text("Custom color");
            });
            ui.end_row();
            ui.label("Window opacity");
            let percent = egui::Slider::new(&mut self.config.opacity, 0.3..=1.0)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| {
                    let n: f64 = s.trim().trim_end_matches('%').trim().parse().ok()?;
                    Some(n / 100.0)
                });
            ui.add(percent);
            ui.end_row();
            ui.label("Background blur");
            ui.add_enabled_ui(self.config.opacity < 1.0, |ui| {
                ui.checkbox(&mut self.config.blur, "Blur what is behind the window")
                    .on_hover_text("Works if your desktop supports it")
                    .on_disabled_hover_text("Lower the window opacity first");
            });
            ui.end_row();
            ui.label("Text size");
            ui.add(egui::Slider::new(&mut self.config.font_size, 12.0..=24.0).step_by(0.5));
            ui.end_row();
            ui.label("Line width");
            ui.add(egui::Slider::new(&mut self.config.line_width, 480.0..=1200.0).step_by(20.0));
            ui.end_row();
            ui.label("Daily notes folder");
            ui.text_edit_singleline(&mut self.config.daily_folder);
            ui.end_row();
            ui.label("Templates folder");
            ui.text_edit_singleline(&mut self.config.template_folder);
            ui.end_row();
        });
        if look(&self.config) != before {
            self.restyle(ui.ctx());
        }
        ui.add_space(10.0);
        if ui.button("Done").clicked() {
            self.overlay = None;
        }
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((text, since)) = &self.toast else { return };
        if since.elapsed() > Duration::from_secs(5) {
            self.toast = None;
            return;
        }
        let p = &self.palette;
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -36.0))
            .interactable(false)
            .show(ctx, |ui| {
                let frame =
                    Frame::popup(ui.style()).fill(p.inset).inner_margin(Margin::symmetric(16, 10));
                frame.show(ui, |ui| ui.label(RichText::new(text).color(p.text)));
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// Lets the window be resized by its edges, which the desktop no longer draws.
fn resize_edges(ctx: &egui::Context) {
    use egui::ResizeDirection as D;
    let (pos, pressed, fixed) = ctx.input(|i| {
        let v = i.viewport();
        let fixed = v.maximized == Some(true) || v.fullscreen == Some(true);
        (i.pointer.latest_pos(), i.pointer.primary_pressed(), fixed)
    });
    let Some(pos) = pos.filter(|_| !fixed) else { return };
    let r = ctx.content_rect();
    let near = |a: f32, b: f32, size: f32| (a - b).abs() < size;
    let edge = near(pos.x, r.left(), 5.0)
        || near(pos.x, r.right(), 5.0)
        || near(pos.y, r.top(), 5.0)
        || near(pos.y, r.bottom(), 5.0);
    if !edge {
        return;
    }
    // Corners reach further along the edge, so they are easier to hit.
    let (w, e) = (near(pos.x, r.left(), 14.0), near(pos.x, r.right(), 14.0));
    let (n, s) = (near(pos.y, r.top(), 14.0), near(pos.y, r.bottom(), 14.0));
    let (direction, cursor) = match (n, s, w, e) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNorthWest),
        (true, _, _, true) => (D::NorthEast, CursorIcon::ResizeNorthEast),
        (_, true, true, _) => (D::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (D::North, CursorIcon::ResizeNorth),
        (_, true, ..) => (D::South, CursorIcon::ResizeSouth),
        (_, _, true, _) => (D::West, CursorIcon::ResizeWest),
        _ => (D::East, CursorIcon::ResizeEast),
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

fn status(text: &str) -> String {
    let words = text.split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).count();
    let tasks = md::analyze(text).tasks;
    let counts = format!("{words} words   {} characters", text.chars().count());
    if tasks.is_empty() {
        return counts;
    }
    let done = tasks.iter().filter(|t| t.done).count();
    format!("{done}/{} tasks   {counts}", tasks.len())
}

/// Finishes a `[[link` with `name` and returns the new cursor.
fn complete(text: &mut String, at: usize, name: &str) -> Option<std::ops::Range<usize>> {
    let (start, _) = editor::link_query(text, at)?;
    let close = if text[at..].starts_with("]]") { "" } else { "]]" };
    text.replace_range(start..at, &format!("{name}{close}"));
    let end = start + name.len() + 2;
    Some(end..end)
}
