//! Panes next to each other, each with its tabs and the page of the active one.

use super::bookmarks::Bookmark;
use super::card::Over;
use super::files::{REFUSED, clean_name};
use super::menu::{entry, export_menu};
use super::{BAR, Drag, job};
use crate::app::App;
use crate::buffer::Sel;
use crate::cmd::{COMMANDS, Cmd, shortcut_text};
use crate::date;
use crate::edit::{Asked, Env, Look};
use crate::export::For;
use crate::graph::Kind;
use crate::render::{Dest, same_heading};
use crate::theme::{self, Palette};
use crate::vault::stem;
use crate::workspace::{Page, Tab, To};
use chrono::{Local, NaiveDate};
use eframe::egui::{
    self, Align, Align2, CornerRadius, CursorIcon, DragAndDrop, FontId, Frame, Key, Label, Layout,
    Margin, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
    UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Space between panes.
const GAP: f32 = 8.0;
/// Room below a note for the number of words.
const FOOT: f32 = 26.0;

/// What the user wants to do with a tab.
enum Act {
    Show(usize),
    Close(usize),
    Others(usize),
    Pin(usize),
    Split(usize),
    Bookmark(usize),
    Export(usize, For),
    Run(Cmd),
}

/// Whether something is dragged to where it opens beside the page.
fn at_side(page: Rect, pos: Pos2) -> bool {
    pos.x > page.right() - (page.width() * 0.25).min(180.0)
}

/// Finds the greatest width that lets all tabs fit into `room`.
fn cap(widths: &[f32], room: f32) -> f32 {
    let mut cap = room / widths.len().max(1) as f32;
    for _ in 0..8 {
        let (small, large): (Vec<f32>, Vec<f32>) = widths.iter().partition(|w| **w <= cap);
        if large.is_empty() {
            return f32::INFINITY;
        }
        cap = (room - small.iter().sum::<f32>()) / large.len() as f32;
    }
    cap
}

impl App {
    pub(super) fn panes(&mut self, ui: &mut Ui) {
        let mut area = ui.max_rect();
        // Leave some room at the edges of the window, unless a panel is there.
        area.min.x += if self.config.left { 0.0 } else { GAP };
        area.max.x -= if self.config.right { 0.0 } else { GAP };
        area.max.y -= GAP;
        let n = self.panes.len();
        let room = area.width() - GAP * (n - 1) as f32;
        let total: f32 = self.panes.iter().map(|p| p.share).sum();
        let mut x = area.left();
        for i in 0..n {
            // A tab may have been closed on the way, and its pane with it.
            let Some(pane) = self.panes.get(i) else { break };
            let width = (room * pane.share / total).round();
            let end = if i + 1 == n { area.right() } else { x + width };
            let rect = Rect::from_min_max(pos2(x, area.top()), pos2(end, area.bottom()));
            x = end + GAP;
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(("pane", i)));
            self.pane(&mut child, i, rect);
            if i + 1 < n {
                self.divider(
                    ui,
                    i,
                    Rect::from_min_size(rect.right_top(), vec2(GAP, rect.height())),
                    room,
                );
            }
        }
        self.ghost(ui.ctx());
    }

    /// The space between two panes, which changes their widths.
    fn divider(&mut self, ui: &mut Ui, i: usize, rect: Rect, room: f32) {
        let r = ui.interact(rect, ui.scope_id().with(("divider", i)), Sense::click_and_drag());
        if r.hovered() || r.dragged() {
            ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
            let line = Rect::from_center_size(rect.center(), vec2(3.0, 60.0));
            ui.painter().rect_filled(line, 2, self.palette.line);
        }
        let total: f32 = self.panes.iter().map(|p| p.share).sum();
        if i + 1 >= self.panes.len() {
            return;
        }
        let (a, b) = (self.panes[i].share, self.panes[i + 1].share);
        let least = (220.0 / room * total).min((a + b) / 2.0);
        if r.dragged() {
            let to = (a + r.drag_delta().x / room * total).clamp(least, a + b - least);
            (self.panes[i].share, self.panes[i + 1].share) = (to, a + b - to);
            self.remember();
        }
        if r.double_clicked() {
            (self.panes[i].share, self.panes[i + 1].share) = ((a + b) / 2.0, (a + b) / 2.0);
        }
    }

    /// What is being dragged follows the pointer.
    fn ghost(&self, ctx: &egui::Context) {
        let Some(drag) = DragAndDrop::payload::<Drag>(ctx) else { return };
        let Some(pos) = ctx.pointer_interact_pos() else { return };
        let name = match &*drag {
            Drag::Tab(p, i) => self.panes.get(*p).and_then(|p| Some(p.tabs.get(*i)?.page.name())),
            Drag::Path(p) if crate::vault::is_note(p) => Some(stem(p)),
            Drag::Path(p) => Some(crate::vault::name(p)),
            Drag::Bookmark(i, _) => self.bookmarks.get(*i).map(|b| b.name()),
        };
        egui::Area::new(egui::Id::unique("ghost"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos + vec2(12.0, 10.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(Margin::symmetric(10, 5)).show(ui, |ui| {
                    let name = name.unwrap_or_default();
                    ui.add(Label::new(job(&name, 13.0, 450.0, self.palette.text)).extend());
                });
            });
    }

    fn pane(&mut self, ui: &mut Ui, i: usize, rect: Rect) {
        if ui.input(|x| x.pointer.any_pressed()) && ui.rect_contains_pointer(rect) {
            self.focus = i;
        }
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));
        let act = self.bar(ui, bar, |app, ui| app.strip(ui, i, bar));
        let page = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
        let p = self.palette;
        let line = Stroke::new(1.0, p.line.gamma_multiply(0.6));
        ui.painter().rect(page, CornerRadius::same(12), p.page_fill(), line, StrokeKind::Inside);
        let mut child = ui.new_child(UiBuilder::new().max_rect(page).id_salt("page"));
        child.set_clip_rect(page.shrink(1.0));
        let shown = self.panes[i].tab().map(|t| t.page.clone());
        match &shown {
            None | Some(Page::Start) => self.start(&mut child),
            Some(Page::Note(path)) => self.note(&mut child, i, page, path),
            Some(Page::Graph) => self.graph_page(&mut child),
            Some(Page::Tasks) => self.tasks_page(&mut child, i),
        }
        self.drop_on_page(ui, i, page);
        match act {
            Some(Act::Show(k)) => {
                self.panes[i].active = k;
                self.focus_editor = true;
                self.remember();
            }
            Some(Act::Close(k)) => self.close_tab(i, k),
            Some(Act::Others(k)) => self.close_others(i, k),
            Some(Act::Pin(k)) => {
                let tab = &mut self.panes[i].tabs[k];
                tab.pinned = !tab.pinned;
                self.remember();
            }
            Some(Act::Split(k)) => self.split_tab((i, k), i),
            Some(Act::Bookmark(k)) => {
                if let Some(path) = self.panes[i].tabs[k].page.note().map(Path::to_owned) {
                    self.bookmark(Bookmark::File(path));
                }
            }
            Some(Act::Export(k, what)) => {
                if let Some(path) = self.panes[i].tabs[k].page.note().map(Path::to_owned) {
                    self.share(&path, what, ui.ctx());
                }
            }
            Some(Act::Run(cmd)) => {
                self.focus = i;
                self.run(cmd, ui.ctx());
            }
            None => {}
        }
    }

    /// The tabs of a pane and the buttons beside them.
    fn strip(&mut self, ui: &mut Ui, i: usize, bar: Rect) -> Option<Act> {
        let mut act = None;
        if i == 0 && !self.config.left {
            ui.add_space(4.0);
            if self.panel_button(ui, "Show left panel", false).clicked() {
                self.config.left = true;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if i + 1 == self.panes.len() && !self.config.right {
                self.window_buttons(ui);
                ui.add_space(8.0);
                if self.panel_button(ui, "Show right panel", true).clicked() {
                    self.config.right = true;
                }
            }
            let look = self.panes[i].tab().filter(|t| t.page.note().is_some()).map(|t| t.look);
            if let Some(look) = look {
                let read = look == Look::Read;
                let glyph = if read { icon::BOOK_OPEN } else { icon::PENCIL_SIMPLE };
                let tip = if read { "Reading, click to write" } else { "Writing, click to read" };
                let tip = format!("{tip} ({})", shortcut_text(Cmd::Read));
                if self.icon_button(ui, glyph, &tip, false).clicked() {
                    act = Some(Act::Run(Cmd::Read));
                }
            }
            let history = |back| self.panes[i].tab().is_some_and(|t| t.has_history(back));
            let (back, forward) = (history(true), history(false));
            if back || forward {
                for (cmd, glyph, tip, on) in [
                    (Cmd::Forward, icon::ARROW_RIGHT, "Forward", forward),
                    (Cmd::Back, icon::ARROW_LEFT, "Back", back),
                ] {
                    let tip = format!("{tip} ({})", shortcut_text(cmd));
                    ui.add_enabled_ui(on, |ui| {
                        if self.icon_button(ui, glyph, &tip, false).clicked() {
                            act = Some(Act::Run(cmd));
                        }
                    });
                }
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                self.tabs(ui, i, bar, &mut act);
            });
        });
        act
    }

    fn tabs(&mut self, ui: &mut Ui, i: usize, bar: Rect, act: &mut Option<Act>) {
        let p = self.palette;
        let pane = &self.panes[i];
        let front = self.focus == i;
        let mut shown: Vec<(Arc<egui::Galley>, f32)> = Vec::new();
        for (k, t) in pane.tabs.iter().enumerate() {
            let on = k == pane.active;
            let color = if on && front { p.text } else { p.muted };
            let mut j = job(&t.page.name(), 13.0, if on { 550.0 } else { 420.0 }, color);
            j.wrap = egui::text::TextWrapping::truncate_at_width(180.0);
            let galley = ui.fonts_mut(|f| f.layout_job(j));
            let width = galley.size().x + 40.0;
            shown.push((galley, width));
        }
        let widths: Vec<f32> = shown.iter().map(|s| s.1).collect();
        let room = ui.available_width() - 34.0 - 2.0 * widths.len() as f32;
        let most = cap(&widths, room).max(64.0);
        let mut rects = Vec::new();
        let area = ScrollArea::horizontal()
            .id_salt("tabs")
            .max_width((ui.available_width() - 32.0).max(40.0))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        area.show(ui, |ui| {
            for (k, (galley, width)) in shown.into_iter().enumerate() {
                let tab = &self.panes[i].tabs[k];
                let on = k == self.panes[i].active;
                let name = tab.page.name();
                let size = vec2(width.min(most), 28.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                rects.push(rect);
                let id = egui::Id::unique(("tab", tab.id));
                let r = ui.interact(rect, id, Sense::click_and_drag());
                r.widget_info(|| {
                    let label = format!("Tab {name}");
                    egui::WidgetInfo::selected(egui::Role::Button, true, on, label)
                });
                let end = rect.right_center() - vec2(14.0, 0.0);
                let cross = Rect::from_center_size(end, vec2(18.0, 18.0));
                let over = ui.rect_contains_pointer(rect);
                let on_cross = !tab.pinned && ui.rect_contains_pointer(cross);
                if on || over {
                    let fill = if on { p.inset } else { p.hover };
                    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                }
                let text = Rect::from_min_max(rect.min, pos2(cross.left(), rect.bottom()));
                let at = pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
                let clip = text.intersect(ui.clip_rect());
                ui.painter().with_clip_rect(clip).galley(at, galley, p.text);
                let font = theme::icons(12.0);
                let painter = ui.painter();
                if tab.pinned {
                    let icon = icon::PUSH_PIN;
                    painter.text(cross.center(), Align2::CENTER_CENTER, icon, font, p.faint);
                } else if over {
                    let color = if on_cross { p.text } else { p.faint };
                    painter.text(cross.center(), Align2::CENTER_CENTER, icon::X, font, color);
                }
                r.dnd_set_drag_payload(Drag::Tab(i, k));
                if r.middle_clicked() || r.clicked() && on_cross {
                    *act = Some(Act::Close(k));
                } else if r.is_pointer_button_down_on() && !on && !on_cross {
                    *act = Some(Act::Show(k));
                }
                if on && self.memory.scroll_to != Some(tab.id) {
                    self.memory.scroll_to = Some(tab.id);
                    ui.scroll_to_rect(rect, None);
                }
                r.context_menu(|ui| self.tab_menu(ui, i, k, act));
            }
        });
        if self.icon_button(ui, icon::PLUS, "New tab", false).clicked() {
            *act = Some(Act::Run(Cmd::NewTab));
        }
        self.drop_on_tabs(ui, i, bar, &rects);
    }

    fn tab_menu(&self, ui: &mut Ui, pane: usize, k: usize, act: &mut Option<Act>) {
        let tab = &self.panes[pane].tabs[k];
        let keys =
            |cmd| if k == self.panes[pane].active { shortcut_text(cmd) } else { String::new() };
        let pin = if tab.pinned { "Unpin" } else { "Pin" };
        for (glyph, label, keys, what) in [
            (icon::X, "Close", keys(Cmd::CloseTab), Act::Close(k)),
            (icon::X_SQUARE, "Close other tabs", String::new(), Act::Others(k)),
            (icon::PUSH_PIN, pin, String::new(), Act::Pin(k)),
            (icon::COLUMNS, "Move to a new pane", String::new(), Act::Split(k)),
        ] {
            if entry(ui, glyph, label, &keys).clicked() {
                *act = Some(what);
            }
        }
        if let Some(path) = tab.page.note() {
            ui.separator();
            let on = self.bookmarked(&Bookmark::File(path.to_owned()));
            let name = if on { "Remove bookmark" } else { "Bookmark" };
            let keys = keys(Cmd::Bookmark);
            if entry(ui, icon::BOOKMARK_SIMPLE, name, &keys).clicked() {
                *act = Some(Act::Bookmark(k));
            }
            if entry(ui, icon::LINK, "Copy link", "").clicked() {
                let link = self.vault.as_ref().map(|v| v.link_to(path)).unwrap_or_default();
                ui.copy_text(format!("[[{link}]]"));
            }
            if let Some(what) = export_menu(ui) {
                *act = Some(Act::Export(k, what));
            }
        }
    }

    /// Lets tabs and notes be dropped between the tabs.
    fn drop_on_tabs(&mut self, ui: &Ui, pane: usize, bar: Rect, rects: &[Rect]) {
        let Some(drag) = DragAndDrop::payload::<Drag>(ui.ctx()) else { return };
        let Some(pos) = ui.ctx().pointer_interact_pos().filter(|p| bar.contains(*p)) else {
            return;
        };
        let at = rects.iter().position(|r| pos.x < r.center().x).unwrap_or(rects.len());
        let x = match rects.get(at) {
            Some(r) => r.left() - 1.0,
            None => rects.last().map_or(bar.left(), |r| r.right() + 1.0),
        };
        let mark = Rect::from_center_size(pos2(x, bar.center().y), vec2(2.0, 24.0));
        ui.painter().rect_filled(mark, 1, self.palette.accent);
        if !ui.input(|i| i.pointer.any_released()) {
            return;
        }
        DragAndDrop::clear_payload(ui.ctx());
        match &*drag {
            Drag::Tab(p, i) => self.move_tab((*p, *i), (pane, at)),
            Drag::Path(path) | Drag::Bookmark(_, Some(path)) => {
                self.focus = pane;
                self.open_note(path, To::NewTab);
            }
            Drag::Bookmark(_, None) => {}
        }
    }

    /// Dropping something at the right edge of a page opens it beside the page.
    fn drop_on_page(&mut self, ui: &Ui, pane: usize, page: Rect) {
        let Some(drag) = DragAndDrop::payload::<Drag>(ui.ctx()) else { return };
        let Some(pos) = ui.ctx().pointer_interact_pos().filter(|p| page.contains(*p)) else {
            return;
        };
        let side = at_side(page, pos);
        if matches!(&*drag, Drag::Bookmark(_, None)) {
            return;
        }
        if let Some(p) = drag.path() {
            let text = self.panes[pane].tab();
            let text = text.is_some_and(|t| t.page.note().is_some() && t.look != Look::Read);
            // Over text it becomes a link.
            if !crate::vault::is_note(p) || text && !side {
                return;
            }
        }
        let zone = if side { page.split_left_right_at_fraction(0.5).1 } else { page };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop zone"),
        ));
        let fill = self.palette.accent.gamma_multiply(0.14);
        painter.rect_filled(zone.shrink(4.0), CornerRadius::same(10), fill);
        if !ui.input(|i| i.pointer.any_released()) {
            return;
        }
        DragAndDrop::clear_payload(ui.ctx());
        match &*drag {
            Drag::Tab(p, i) if side => self.split_tab((*p, *i), pane),
            Drag::Tab(p, i) if *p != pane => {
                let end = self.panes[pane].tabs.len();
                self.move_tab((*p, *i), (pane, end));
            }
            Drag::Tab(..) => {}
            Drag::Bookmark(_, None) => {}
            Drag::Path(path) | Drag::Bookmark(_, Some(path)) => {
                self.focus = pane;
                self.open_note(path, if side { To::Side } else { To::Reuse });
            }
        }
    }

    /// What a new tab shows: notes to go back to and a few commands.
    fn start(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let width = 380.0f32.min(ui.available_width() - 40.0);
        let side = (ui.available_width() - width) / 2.0;
        let height = ui.available_height();
        let recent: Vec<PathBuf> = self.recent.iter().take(8).cloned().collect();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space((height * 0.16).max(20.0));
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if !recent.is_empty() {
                        self.heading(ui, "Recent notes");
                    }
                    for path in recent {
                        let r = self.row(ui, icon::FILE_TEXT, &stem(&path), 0.0, false);
                        let dir = path.parent().unwrap_or(Path::new("")).to_string_lossy();
                        let at = r.rect.right_center() - vec2(10.0, 0.0);
                        let font = FontId::proportional(12.0);
                        ui.painter().text(at, Align2::RIGHT_CENTER, dir, font, p.faint);
                        if r.clicked() {
                            self.open_note(&path, To::Reuse);
                        }
                    }
                    ui.add_space(10.0);
                    self.heading(ui, "Start");
                    for (cmd, glyph) in [
                        (Cmd::NewNote, icon::NOTE_PENCIL),
                        (Cmd::QuickOpen, icon::MAGNIFYING_GLASS),
                        (Cmd::Daily, icon::CALENDAR_BLANK),
                        (Cmd::Tasks, icon::LIST_CHECKS),
                        (Cmd::Palette, icon::COMMAND),
                    ] {
                        let label = COMMANDS.iter().find(|c| c.0 == cmd).map_or("", |c| c.1);
                        let r = self.row(ui, glyph, label, 0.0, false);
                        let at = r.rect.right_center() - vec2(10.0, 0.0);
                        let font = FontId::proportional(12.0);
                        let keys = shortcut_text(cmd);
                        ui.painter().text(at, Align2::RIGHT_CENTER, keys, font, p.faint);
                        if r.clicked() {
                            self.run(cmd, ui.ctx());
                        }
                    }
                });
            });
        });
    }

    fn graph_page(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let area = ui.max_rect();
        let current = self.recent.first().cloned();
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
                    let filter = TextEdit::singleline(&mut o.filter);
                    ui.add(filter.hint_text("Filter by name").desired_width(170.0));
                    ui.checkbox(&mut o.tags, "Tags");
                    ui.checkbox(&mut o.missing, "Missing notes");
                    ui.checkbox(&mut o.orphans, "Unlinked notes");
                    let mut local = o.local.is_some();
                    ui.add_enabled_ui(current.is_some(), |ui| {
                        ui.checkbox(&mut local, "Only near last note");
                    });
                    o.local = local.then(|| o.local.unwrap_or(1));
                    if let Some(depth) = &mut o.local {
                        ui.add(egui::Slider::new(depth, 1..=5).text("Depth"));
                    }
                    let repel = egui::Slider::new(&mut o.repel, 0.2..=3.0);
                    ui.add(repel.show_value(false).text("Spread"));
                    let distance = egui::Slider::new(&mut o.distance, 40.0..=260.0);
                    ui.add(distance.show_value(false).text("Links"));
                    ui.label(RichText::new(self.graph.summary()).size(11.5).color(p.faint));
                });
        });
        // Notes open beside the graph if there is a pane for them.
        let beside = self.focus + 1 < self.panes.len();
        let new_tab = ui.input(|i| i.modifiers.command);
        let to = if beside {
            To::Side
        } else if new_tab {
            To::NewTab
        } else {
            To::Here
        };
        match clicked {
            Some(Kind::Note(path)) => _ = self.open_note(&path, to),
            Some(Kind::Missing(name)) => self.follow(&name, None, to),
            Some(Kind::Tag(tag)) => {
                let dest = Dest::Tag(tag);
                self.act(crate::render::Action::Open { dest, new_tab: false }, ui.ctx());
            }
            None => {}
        }
    }

    fn note(&mut self, ui: &mut Ui, pane: usize, page: Rect, path: &Path) {
        let front = pane == self.focus;
        if front {
            self.paste(ui);
            self.suggest(ui);
            let escape = |ui: &Ui| ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            // Escape also takes away what a search pointed out.
            let marked = |t: &Tab| self.find.open || !t.view.matches.is_empty();
            if self.tab().is_some_and(|t| marked(t) && ui.memory(|m| m.has_focus(t.view.id)))
                && escape(ui)
            {
                self.close_find();
            }
        }
        let p = self.palette;
        let body = Rect::from_min_max(page.min, page.max - vec2(0.0, FOOT));
        let day = self.day_of(path);
        if day.is_some() {
            self.find_days();
        }
        let mut strip = day.map(|day| (day, self.days_around(day)));
        let mut go = None;
        let ticking = self.ticking();
        let Some(vault) = &self.vault else { return };
        let Some(file) = self.files.get_mut(path) else { return };
        let view = &mut self.panes[pane];
        let Some(tab) = view.tabs.get_mut(view.active) else { return };
        // Nothing below a dialog can have the focus, even in the frame after it was closed.
        let free = ui.memory(|m| m.allows_interaction(ui.layer_id()));
        if front && self.focus_editor && free {
            self.focus_editor = false;
            if self.focus_title.is_none() {
                ui.memory_mut(|m| m.request_focus(tab.view.id));
            }
        } else if front && self.focus_editor {
            ui.ctx().request_repaint();
        }
        let mut env = Env {
            vault,
            images: &mut self.images,
            palette: &p,
            size: self.config.font_size,
            line_width: self.config.line_width,
            note: path,
            look: tab.look,
            revision: vault.names,
            depth: 0,
            ticking,
        };
        // A first heading that says the same as the title makes the title superfluous.
        let twice = file.doc.title().is_some_and(|t| same_heading(&t, &stem(path)));
        let mut title = Title {
            path,
            edited: &mut tab.title,
            focus: if front { &mut self.focus_title } else { &mut None },
            size: self.config.font_size * 2.0,
            palette: &p,
            locked: tab.look == Look::Read,
            down: false,
            name: None,
        };
        // Notes and files from the tree become links where they are dropped.
        let dragged = DragAndDrop::payload::<Drag>(ui.ctx()).filter(|_| tab.look != Look::Read);
        let over = ui.ctx().pointer_interact_pos().filter(|p| body.contains(*p));
        let over = over.filter(|p| !at_side(page, *p));
        tab.view.drop = match dragged.as_deref().and_then(Drag::path) {
            Some(p) if !p.extension().is_none_or(|e| e.is_empty()) => over,
            _ => None,
        };
        let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt(tab.view.id));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        let out = tab.view.show(&mut child, &mut file.doc, &mut env, |ui| {
            if let Some((day, around)) = strip.take() {
                go = days(ui, &p, day, around);
            }
            if !twice {
                title.show(ui);
            }
        });
        let (down, name) = (title.down, title.name);
        if out.edited {
            if !self.find.open {
                tab.view.matches.clear();
            }
            file.touch();
            // Suggestions follow the text in the next frame.
            ui.ctx().request_repaint();
        }
        if let Some((at, caret)) = out.landing {
            let line = Stroke::new(2.0, p.accent);
            ui.painter().vline(caret.center().x, caret.y_range(), line);
            if ui.input(|i| i.pointer.any_released())
                && let Some(from) = dragged.as_deref().and_then(Drag::path)
            {
                DragAndDrop::clear_payload(ui.ctx());
                let text = vault.mention(from);
                tab.view.sels = vec![Sel::at(at)];
                self.focus = pane;
                self.insert(&text);
                return;
            }
        }
        if front && out.above && !twice && tab.look != Look::Read {
            self.focus_title = Some(false);
        }
        if down {
            // The cursor went on to the text.
            tab.view.sels = vec![Default::default()];
            self.focus_editor = true;
            ui.ctx().request_repaint();
        }
        if let Some(name) = name {
            self.rename(path, &path.with_file_name(name).to_string_lossy());
        }
        if let Some(day) = go {
            self.focus = pane;
            self.open_daily(day, To::Reuse);
            return;
        }
        if let Some(r) = &out.response {
            r.context_menu(|ui| self.note_menu(ui));
        }
        if front && let Some(caret) = out.caret {
            self.suggestions(ui, caret);
            if std::mem::take(&mut self.ask_due)
                && let Some(at) = self.tab().and_then(|t| Some(t.view.sels.last()?.head))
            {
                let rule = std::mem::take(&mut self.ask_rule);
                self.pick_due(&Asked { path: path.to_owned(), at, rect: caret, rule });
            }
        }
        if let Some(asked) = out.asked {
            self.focus = pane;
            self.pick_due(&asked);
        }
        if front && let Some(r) = out.selection.filter(|_| self.config.format_bar) {
            self.format_bar(ui.ctx(), body, r.intersect(body));
        }
        if front {
            self.find_bar(ui.ctx(), page);
        }
        if let Some(image) = &out.image {
            self.focus = pane;
            self.attach_image(image);
        }
        if let Some((dest, rect)) = out.hover {
            let from = path.to_owned();
            self.cards.over(Over { dest, rect, from, pane, beside: false });
        }
        self.change_inside(out.texts);
        for a in out.actions {
            self.focus = pane;
            self.act(a, ui.ctx());
        }
        if let Some(file) = self.files.get_mut(path) {
            let at = page.right_bottom() - vec2(16.0, FOOT / 2.0 + 1.0);
            let font = FontId::proportional(11.5);
            ui.painter().text(at, Align2::RIGHT_CENTER, file.counts(), font, p.faint);
        }
    }
}

/// The day of a daily note, with the ways to the ones around it. Returns the day to go to.
fn days(
    ui: &mut Ui,
    p: &theme::Palette,
    day: NaiveDate,
    around: (Option<NaiveDate>, Option<NaiveDate>),
) -> Option<NaiveDate> {
    let mut go = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut text = job(&date::long(day), 13.0, 500.0, p.muted);
        if let Some(distance) = date::distance(day, Local::now().date_naive()) {
            let mut grey = theme::text(13.0, 420.0, false, p.faint);
            grey.line_height = None;
            text.append(&distance, 9.0, grey);
        }
        ui.add(Label::new(text).selectable(false));
        ui.add_space(4.0);
        for (to, glyph) in [(around.0, icon::CARET_LEFT), (around.1, icon::CARET_RIGHT)] {
            let (rect, r) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let Some(to) = to else { continue };
            let name = date::long(to);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if r.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(6), p.hover);
            }
            let color = if r.hovered() { p.text } else { p.faint };
            let font = theme::icons(12.5);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, font, color);
            let r = r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name);
            if r.clicked() {
                go = Some(to);
            }
        }
    });
    ui.add_space(4.0);
    go
}

/// The name of a note above its text. Editing it renames the note.
struct Title<'a> {
    path: &'a Path,
    edited: &'a mut Option<String>,
    focus: &'a mut Option<bool>,
    size: f32,
    palette: &'a Palette,
    locked: bool,
    /// The cursor left for the text below.
    down: bool,
    /// The new name, once it is complete.
    name: Option<String>,
}

impl Title<'_> {
    fn show(&mut self, ui: &mut Ui) {
        let (p, size) = (self.palette, self.size);
        let look = |text: &str, color, width: f32| {
            let mut f = theme::prose(p, size, 720.0, false, color);
            f.line_height = None;
            let mut j = egui::text::LayoutJob::default();
            theme::append(&mut j, text, 0.0, f);
            j.wrap.max_width = width;
            j
        };
        if self.locked {
            *self.edited = None;
            ui.add(Label::new(look(&stem(self.path), p.text, ui.available_width())).wrap());
            ui.add_space(12.0);
            return;
        }
        let id = ui.scope_id().with("title");
        let mut name = self.edited.clone().unwrap_or_else(|| stem(self.path));
        // The focus may be gone already while the text is still waiting to be used.
        let focused = ui.memory(|m| m.has_focus(id));
        let before = focused || self.edited.is_some();
        if focused {
            let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            self.down = key(Key::Enter) || key(Key::ArrowDown) || key(Key::Tab);
        }
        // Escape takes the focus away before this is reached.
        if before && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            name = stem(self.path);
            self.down = true;
        }
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            ui.fonts_mut(|f| f.layout_job(look(text.as_str(), p.text, width)))
        };
        let out = TextEdit::multiline(&mut name)
            .id(id)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .desired_rows(1)
            .desired_width(f32::INFINITY)
            .return_key(None)
            .hint_text(look("Untitled", p.text.gamma_multiply(0.3), f32::INFINITY))
            .layouter(&mut layouter)
            .show(ui);
        if let Some(all) = self.focus.take() {
            let end = egui::text::CCursor::new(name.chars().count());
            let start = if all { egui::text::CCursor::new(0) } else { end };
            let mut state = out.state;
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(start, end)));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
        name.retain(|c| !REFUSED.contains(c));
        if self.down {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        let editing = !self.down && ui.memory(|m| m.has_focus(id));
        let clean = clean_name(&name);
        *self.edited = editing.then_some(name);
        if before && !editing && !clean.is_empty() && clean != stem(self.path) {
            self.name = Some(clean);
        }
        ui.add_space(12.0);
    }
}
