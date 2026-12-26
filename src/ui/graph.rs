//! The page with the graph, and the small map of what is around a note.

use super::card::Over;
use super::menu::entry;
use super::settings::{choice, switch};
use super::{job, many, pane::FOOT};
use crate::app::App;
use crate::graph::{Colors, Kind, Options};
use crate::render::{Action, Dest};
use crate::theme::Palette;
use crate::ui::bookmarks::Bookmark;
use crate::workspace::{Page, To};
use eframe::egui::{
    self, Align, Align2, CornerRadius, FontId, Frame, Key, Layout, Margin, Modifiers, Panel, Popup,
    PopupCloseBehavior, Rect, RectAlign, Sense, Slider, TextEdit, Ui, UiBuilder, Vec2, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// Height of the map in the right panel.
const MAP: f32 = 200.0;

/// One line of the options.
fn option(ui: &mut Ui, p: &Palette, name: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(26.0);
        ui.label(job(name, 13.0, 450.0, p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn options(ui: &mut Ui, p: &Palette, o: &mut Options, has_note: bool) {
    ui.set_width(280.0);
    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
    ui.spacing_mut().slider_width = 130.0;
    option(ui, p, "Tags", |ui| _ = switch(ui, p, &mut o.tags, "Tags"));
    option(ui, p, "Notes that do not exist yet", |ui| {
        switch(ui, p, &mut o.missing, "Notes that do not exist yet");
    });
    option(ui, p, "Notes without links", |ui| {
        switch(ui, p, &mut o.orphans, "Notes without links");
    });
    let mut near = o.near.is_some();
    ui.add_enabled_ui(has_note, |ui| {
        option(ui, p, "Only around the open note", |ui| {
            switch(ui, p, &mut near, "Only around the open note");
        });
    });
    o.near = near.then(|| o.near.unwrap_or(2));
    if let Some(depth) = &mut o.near {
        option(ui, p, "Links away from it", |ui| {
            choice(ui, depth, &[(1, "1"), (2, "2"), (3, "3"), (4, "4")]);
        });
    }
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    option(ui, p, "Colors", |ui| {
        let all = [(Colors::Folders, "Folders"), (Colors::Tags, "Tags"), (Colors::None, "None")];
        choice(ui, &mut o.colors, &all);
    });
    option(ui, p, "Room between notes", |ui| {
        let slider = Slider::new(&mut o.repel, 0.2..=5.0).logarithmic(true);
        ui.add(slider.show_value(false));
    });
    option(ui, p, "Length of links", |ui| {
        ui.add(Slider::new(&mut o.distance, 30.0..=300.0).logarithmic(true).show_value(false));
    });
    let usual = Options { filter: o.filter.clone(), ..Options::default() };
    if *o != usual {
        ui.add_space(4.0);
        if ui.button("Usual settings").clicked() {
            *o = usual;
        }
    }
}

impl App {
    pub(super) fn graph_page(&mut self, ui: &mut Ui, pane: usize) {
        let p = self.palette;
        let area = ui.max_rect();
        let ctx = ui.ctx().clone();
        let current = self.recent.first().cloned();
        self.graph.templates = self.template_folder();
        if let Some(v) = &self.vault {
            self.web.read(v, self.revision);
            // Opening a note is a choice too, and the later one counts.
            if self.graph.around.as_ref().is_some_and(|a| a.1 != current) {
                self.graph.around = None;
            }
            let center = self.graph.around.as_ref().map(|a| a.0.clone()).or(current.clone());
            self.graph.build(&ctx, v, &self.web, center.as_deref());
        }
        let open = current.clone().map(Kind::Note);
        let (resp, asked) = self.graph.show(ui, &p, open.as_ref(), false);
        if self.graph.len() == 0 {
            let text = if self.graph.options == Options::default() {
                "Notes appear here together with the links between them"
            } else {
                "Nothing fits these options"
            };
            let font = FontId::proportional(14.0);
            ui.painter().text(area.center(), Align2::CENTER_CENTER, text, font, p.faint);
        }
        if resp.secondary_clicked() {
            self.graph.menu = asked.over.as_ref().map(|o| o.0.clone());
        }
        if let Some(kind) = self.graph.menu.clone() {
            resp.context_menu(|ui| self.node_menu(ui, &kind));
        }
        if let Some((Kind::Note(path), rect)) = &asked.over {
            let target = path.to_string_lossy().into_owned();
            let dest = Dest::Note { target, heading: None };
            let (rect, from) = (*rect, PathBuf::new());
            self.cards.over(Over { dest, rect, from, pane, beside: true });
        }
        self.graph_filter(ui, area, current.is_some());
        self.graph_legend(ui, area);
        let at = area.right_bottom() - vec2(16.0, FOOT / 2.0);
        let font = FontId::proportional(12.0);
        ui.painter().text(at, Align2::RIGHT_CENTER, self.graph.summary(), font, p.faint);
        if let Some((kind, new_tab)) = asked.open {
            // Notes open beside the graph if there is a pane for them.
            let beside = pane + 1 < self.panes.len();
            let to = match (beside, new_tab) {
                (true, _) => To::Side,
                (_, true) => To::NewTab,
                _ => To::Here,
            };
            self.open_node(&kind, to, &ctx);
        }
    }

    fn open_node(&mut self, kind: &Kind, to: To, ctx: &egui::Context) {
        match kind {
            Kind::Note(path) => _ = self.open_note(path, to),
            Kind::Missing(name) => self.follow(name, None, to),
            Kind::Tag(tag) => {
                let dest = Dest::Tag(tag.clone());
                self.act(Action::Open { dest, new_tab: false }, ctx);
            }
        }
    }

    fn node_menu(&mut self, ui: &mut Ui, kind: &Kind) {
        let ctx = ui.ctx().clone();
        match kind {
            Kind::Note(path) => {
                for (glyph, label, to) in [
                    (icon::ARROW_SQUARE_OUT, "Open", To::Here),
                    (icon::TABS, "Open in new tab", To::NewTab),
                    (icon::COLUMNS, "Open to the side", To::Side),
                ] {
                    if entry(ui, glyph, label, "").clicked() {
                        self.open_node(kind, to, &ctx);
                    }
                }
                ui.separator();
                if entry(ui, icon::CROSSHAIR, "Show only what is around it", "").clicked() {
                    self.graph.around = Some((path.clone(), self.recent.first().cloned()));
                    self.graph.options.near.get_or_insert(2);
                }
                self.bookmark_entry(ui, Bookmark::File(path.clone()));
                if entry(ui, icon::LINK, "Copy link", "").clicked() {
                    let link = self.vault.as_ref().map(|v| v.link_to(path)).unwrap_or_default();
                    ui.copy_text(format!("[[{link}]]"));
                }
            }
            Kind::Missing(_) => {
                if entry(ui, icon::NOTE_PENCIL, "Create this note", "").clicked() {
                    self.open_node(kind, To::Here, &ctx);
                }
            }
            Kind::Tag(tag) => {
                if entry(ui, icon::MAGNIFYING_GLASS, &format!("Find #{tag}"), "").clicked() {
                    self.open_node(kind, To::Here, &ctx);
                }
            }
        }
    }

    /// What is shown, at the top of the page.
    fn graph_filter(&mut self, ui: &mut Ui, area: Rect, has_note: bool) {
        let p = self.palette;
        let bar = Rect::from_min_size(area.min + vec2(14.0, 14.0), vec2(262.0, 30.0));
        let mut ui = ui
            .new_child(UiBuilder::new().max_rect(bar).layout(Layout::left_to_right(Align::Center)));
        ui.spacing_mut().item_spacing.x = 6.0;
        let id = egui::Id::unique("graph filter");
        let filter = &mut self.graph.options.filter;
        let field = TextEdit::singleline(filter)
            .id(id)
            .hint_text("Filter, such as tag:idea")
            .margin(Margin::symmetric(10, 6))
            .desired_width(206.0);
        let r = ui.add(field);
        if std::mem::take(&mut self.graph.focus_filter) {
            r.request_focus();
        }
        // Escape has already taken the focus away.
        let left = r.has_focus() || r.lost_focus();
        if left && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            filter.clear();
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        if let Some(e) = &self.graph.error {
            let at = bar.left_bottom() + vec2(10.0, 6.0);
            ui.painter().text(at, Align2::LEFT_TOP, e, FontId::proportional(12.0), p.red);
        }
        let changed = Options { filter: String::new(), ..self.graph.options.clone() };
        let changed = changed != Options::default();
        let r = self.icon_button(&mut ui, icon::SLIDERS_HORIZONTAL, "What to show", changed);
        let popup = Popup::from_toggle_button_response(&r)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(RectAlign::BOTTOM_END);
        let before = self.graph.options.clone();
        popup.show(|ui| {
            Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                options(ui, &p, &mut self.graph.options, has_note);
            });
        });
        if self.graph.options != before {
            self.remember();
        }
        if ui.input(|i| i.pointer.any_down()) {
            // Whoever drags or clicks the graph does not want to write here any more.
            let outside = ui.input(|i| i.pointer.press_origin()).is_some_and(|o| !bar.contains(o));
            if outside {
                ui.memory_mut(|m| m.surrender_focus(id));
            }
        }
    }

    /// The colors and what they stand for. Pointing at one shows where its notes are.
    fn graph_legend(&mut self, ui: &mut Ui, area: Rect) {
        let p = self.palette;
        let mut shown = None;
        let mut only = None;
        let groups = self.graph.groups.iter().enumerate().filter(|(_, g)| g.count > 0);
        let groups: Vec<_> = groups.collect();
        let top = area.bottom() - 14.0 - groups.len() as f32 * 21.0;
        let some = groups.len() > 1;
        for (k, (i, g)) in groups.into_iter().enumerate().filter(|_| some) {
            let text = job(&g.name, 12.0, 450.0, p.muted);
            let galley = ui.fonts_mut(|f| f.layout_job(text));
            let at = egui::pos2(area.left() + 16.0, top + k as f32 * 21.0);
            let rect = Rect::from_min_size(at, vec2(galley.size().x.min(220.0) + 24.0, 21.0));
            let r = ui.interact(rect, ui.scope_id().with(("group", i)), Sense::click());
            let enabled = ui.is_enabled();
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &g.name));
            let painter = ui.painter();
            if r.hovered() {
                shown = Some(i);
                painter.rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(6), p.hover);
            }
            painter.circle_filled(rect.left_center() + vec2(6.0, 0.0), 4.0, p.group(i));
            let at = rect.left_center() + vec2(18.0, -galley.size().y / 2.0);
            painter.galley(at, galley, p.muted);
            let about = format!("{}. Click to see nothing else", many(g.count, "note"));
            if r.on_hover_text(about).clicked() {
                only = Some(g.name.clone());
            }
        }
        self.graph.shown_group = shown;
        if let Some(name) = only {
            let filter = match self.graph.options.colors {
                Colors::Tags => format!("tag:{name}"),
                _ => format!("path:\"{name}/\""),
            };
            self.graph.options.filter = filter;
        }
    }

    /// What a note is connected with, at the foot of the right panel.
    pub(super) fn map(&mut self, ui: &mut Ui, path: &Path) {
        let p = self.palette;
        self.map.templates = self.template_folder();
        let Some(v) = &self.vault else { return };
        self.web.read(v, self.revision);
        let colors = self.graph.options.colors;
        self.map.options =
            Options { near: Some(1), repel: 0.8, distance: 70.0, colors, ..Options::default() };
        self.map.build(ui.ctx(), v, &self.web, Some(path));
        // A note without links would be a lonely dot.
        if self.map.len() < 2 {
            return;
        }
        let frame = Frame::new().inner_margin(Margin { top: 8, ..Margin::ZERO });
        let panel = Panel::bottom("right-foot").frame(frame).show_separator_line(false);
        let open = Kind::Note(path.to_owned());
        let height = MAP.min(ui.available_height() * 0.4);
        let shown = panel.show(ui, |ui| {
            let size = vec2(ui.available_width(), height);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let mut inner = ui.new_child(UiBuilder::new().max_rect(rect));
            let (resp, asked) = self.map.show(&mut inner, &p, Some(&open), true);
            // The button is only there while the pointer is.
            let corner = Rect::from_min_size(rect.right_top() - vec2(28.0, 0.0), Vec2::splat(28.0));
            let over = ui.rect_contains_pointer(rect);
            let mut inner = ui.new_child(UiBuilder::new().max_rect(corner));
            let large = over
                && self
                    .icon_button(&mut inner, icon::ARROWS_OUT_SIMPLE, "Open in the graph", false)
                    .clicked();
            (resp, asked, large)
        });
        let (_, asked, large) = shown.inner;
        let ctx = ui.ctx().clone();
        if large {
            self.graph.around = Some((path.to_owned(), self.recent.first().cloned()));
            self.graph.options.near.get_or_insert(2);
            self.open(Page::Graph, To::NewTab);
            return;
        }
        if let Some((Kind::Note(path), rect)) = &asked.over
            && asked.over.as_ref().is_some_and(|o| o.0 != open)
        {
            let target = path.to_string_lossy().into_owned();
            let dest = Dest::Note { target, heading: None };
            let (rect, from, pane) = (*rect, PathBuf::new(), self.focus);
            self.cards.over(Over { dest, rect, from, pane, beside: false });
        }
        if let Some((kind, new_tab)) = asked.open.filter(|o| o.0 != open) {
            self.open_node(&kind, To::click(new_tab), &ctx);
        }
    }
}
