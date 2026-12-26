//! Where the side panels are: beside the notes, or over them if the window is too narrow.

use crate::app::App;
use eframe::egui::{
    Area, Context, Frame, Id, Key, Margin, Modifiers, Order, Panel, Popup, Rect, Sense, Ui,
    UiBuilder, pos2, vec2,
};

/// One of the panels at the sides.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Edge {
    Left,
    Right,
}

/// The least room for notes next to panels: for one alone, and for each of several.
const ALONE: f32 = 460.0;
const EACH: f32 = 300.0;
/// Widths that a panel can have. The buttons of a Mac need room beside those of the left one.
const LEAST: [f32; 2] = [if super::MAC { 284.0 } else { 210.0 }, 190.0];
const MOST: f32 = 480.0;
/// Seconds until a panel is all the way over the notes.
const SLIDE: f32 = 0.12;

#[derive(Default)]
pub struct Dock {
    /// The panel that lies over the notes.
    over: Option<Edge>,
    /// Whether there is no room for the panel at the left and at the right.
    tight: [bool; 2],
}

impl Dock {
    /// Goes back to the notes.
    pub fn leave(&mut self) {
        self.over = None;
    }
}

/// Room around the content of a panel.
const MARGIN: Margin = Margin { left: 10, right: 10, top: 0, bottom: 8 };

impl App {
    fn wanted(&mut self, edge: Edge) -> &mut bool {
        match edge {
            Edge::Left => &mut self.config.left,
            Edge::Right => &mut self.config.right,
        }
    }

    /// Whether a panel stands beside the notes.
    pub(super) fn docked(&self, edge: Edge) -> bool {
        let wanted = [self.config.left, self.config.right][edge as usize];
        wanted && !self.dock.tight[edge as usize] && !self.empty(edge)
    }

    /// Whether a panel has nothing to show on this page.
    pub(super) fn empty(&self, edge: Edge) -> bool {
        let book = self.tab().is_some_and(|t| t.page.pdf().is_some());
        edge == Edge::Right && self.subject().is_none() && !book
    }

    /// Whether a panel can be seen, beside the notes or over them.
    pub fn panel_shown(&self, edge: Edge) -> bool {
        self.docked(edge) || self.dock.over == Some(edge)
    }

    pub fn show_panel(&mut self, edge: Edge) {
        if self.dock.tight[edge as usize] && !self.empty(edge) {
            self.dock.over = Some(edge);
        } else {
            *self.wanted(edge) = true;
        }
    }

    pub fn hide_panel(&mut self, edge: Edge) {
        if self.dock.over == Some(edge) {
            self.dock.over = None;
        } else {
            *self.wanted(edge) = false;
        }
    }

    pub fn toggle_panel(&mut self, edge: Edge) {
        if self.panel_shown(edge) { self.hide_panel(edge) } else { self.show_panel(edge) }
    }

    fn panel(&mut self, ui: &mut Ui, edge: Edge) {
        match edge {
            Edge::Left => self.left(ui),
            Edge::Right => self.right(ui),
        }
    }

    /// Shows the panels that have room beside the notes.
    pub(super) fn docked_panels(&mut self, ui: &mut Ui) {
        let n = self.panes.len();
        let least = if n > 1 { EACH * n as f32 } else { ALONE };
        let room = ui.max_rect().width() - least;
        for (width, least) in self.config.panels.iter_mut().zip(LEAST) {
            *width = width.clamp(least, MOST);
        }
        let [left, right] = self.config.panels;
        self.dock.tight[0] = room < left;
        // The one with the files stays longer.
        let taken = if self.docked(Edge::Left) { left } else { 0.0 };
        self.dock.tight[1] = room - taken < right;
        // What lies over the notes stays in sight when there is room for it.
        if let Some(edge) = self.dock.over.filter(|e| !self.dock.tight[*e as usize]) {
            self.dock.over = None;
            *self.wanted(edge) = true;
        }
        let frame = Frame::new().fill(self.palette.base_fill()).inner_margin(MARGIN);
        for edge in [Edge::Left, Edge::Right] {
            if !self.docked(edge) {
                continue;
            }
            let (i, other) = (edge as usize, [Edge::Right, Edge::Left][edge as usize]);
            let taken = if self.docked(other) { self.config.panels[other as usize] } else { 0.0 };
            let most = (room - taken).clamp(LEAST[i], MOST);
            let panel = match edge {
                Edge::Left => Panel::left("left"),
                Edge::Right => Panel::right("right"),
            };
            let panel = panel.frame(frame).show_separator_line(false);
            let panel = panel.default_size(self.config.panels[i]).size_range(LEAST[i]..=most);
            let shown = panel.show(ui, |ui| self.panel(ui, edge));
            self.config.panels[i] = shown.response.rect.width();
        }
    }

    /// Shows a panel over the notes, until something else is clicked.
    pub(super) fn floating_panels(&mut self, ctx: &Context) {
        for edge in [Edge::Left, Edge::Right] {
            let id = Id::unique(("panel over notes", edge));
            let open = self.dock.over == Some(edge);
            let time = if self.docked(edge) { 0.0 } else { SLIDE };
            let t = ctx.animate_bool_with_time(id, open, time);
            if t > 0.0 {
                self.floating_panel(ctx, edge, id, open, t);
            }
        }
    }

    fn floating_panel(&mut self, ctx: &Context, edge: Edge, id: Id, open: bool, t: f32) {
        let p = self.palette;
        let window = ctx.content_rect();
        let width = self.config.panels[edge as usize].min(window.width() - 60.0);
        let away = (1.0 - t).powi(2) * (width + 20.0);
        let x = match edge {
            Edge::Left => window.left() - away,
            Edge::Right => window.right() - width + away,
        };
        let rect = Rect::from_min_size(pos2(x, window.top()), vec2(width, window.height()));
        let menu = Popup::is_any_open(ctx);
        let before = std::mem::take(&mut self.focus_editor);
        let area = Area::new(id).order(Order::Middle).fixed_pos(rect.min).constrain(false);
        area.interactable(open).show(ctx, |ui| {
            ui.allocate_exact_size(rect.size(), Sense::click_and_drag());
            ui.painter().add(ui.visuals().popup_shadow.as_shape(rect, 0));
            ui.painter().rect_filled(rect, 0, p.base);
            let mut inner = ui.new_child(UiBuilder::new().max_rect(rect - MARGIN));
            inner.set_clip_rect(rect);
            self.panel(&mut inner, edge);
        });
        // Whatever leads to a note is also done with the panel.
        let done = std::mem::replace(&mut self.focus_editor, before);
        self.focus_editor |= done;
        if !open {
            return;
        }
        let outside = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_pressed()));
        let outside = outside.filter(|at| !rect.contains(*at));
        // Its menus can reach over the notes.
        let notes = |at| ctx.layer_id_at(at).is_none_or(|l| l.order == Order::Background);
        let free = !menu && self.overlay.is_none();
        let escape = free && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        self.focus_editor |= escape;
        if done || escape || outside.is_some_and(notes) {
            self.dock.over = None;
        }
    }
}
