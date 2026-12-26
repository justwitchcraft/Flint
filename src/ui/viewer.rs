//! The pictures and diagrams of a note, one at a time in the whole window.

use super::job;
use crate::app::App;
use crate::common::mix;
use crate::diagram::Style;
use crate::images::is_drawing;
use crate::render::Sight;
use crate::system;
use crate::vault::name;
use eframe::egui::{
    Align, Align2, Area, Color32, Context, CursorIcon, Event, Frame, Id, Key, Layout, Modal,
    Modifiers, MouseWheelSource as Source, Order, PointerButton, Rect, Sense, Ui, UiBuilder, Vec2,
    pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::path::PathBuf;

/// How long it takes to appear.
const FADE: f64 = 0.12;
/// Room around a picture that fits into the window.
const EDGE: Vec2 = vec2(60.0, 56.0);

pub struct Viewer {
    all: Vec<Sight>,
    at: usize,
    since: f64,
    /// How much larger the picture is than at first.
    zoom: f32,
    /// How far its middle is from the middle of the window.
    moved: Vec2,
}

/// What is shown right now.
struct Shown {
    path: PathBuf,
    /// Its size in points, before it is made larger or smaller.
    full: Vec2,
    name: String,
    detail: String,
}

impl Viewer {
    pub fn new(all: Vec<Sight>, at: usize, now: f64) -> Self {
        Self { all, at, since: now, zoom: 1.0, moved: Vec2::ZERO }
    }

    #[cfg(test)]
    pub fn state(&self) -> (usize, usize, f32) {
        (self.at, self.all.len(), self.zoom)
    }

    fn go(&mut self, to: Option<usize>) {
        if let Some(to) = to.filter(|t| *t < self.all.len()) {
            (self.at, self.zoom, self.moved) = (to, 1.0, Vec2::ZERO);
        }
    }

    /// Makes the picture larger or smaller, while the part of it at `middle` stays in place.
    fn scale(&mut self, zoom: f32, middle: Vec2) {
        self.moved = middle - (middle - self.moved) * (zoom / self.zoom);
        self.zoom = zoom;
    }
}

/// The page may let the desktop shine through, but a picture should have a calm background.
fn solid(c: Color32) -> Color32 {
    Color32::from_rgb(c.r(), c.g(), c.b())
}

impl App {
    pub(super) fn viewer(&mut self, ctx: &Context) {
        let Some(mut v) = self.viewer.take() else { return self.overlay = None };
        let p = self.palette;
        let shown = ((self.now - v.since) / FADE).clamp(0.0, 1.0) as f32;
        if shown < 1.0 {
            ctx.request_repaint();
        }
        let id = Id::unique("viewer");
        let screen = ctx.content_rect();
        let area = Area::new(id).order(Order::Foreground).fixed_pos(screen.min);
        let modal = Modal::new(id)
            .area(area.constrain(false).fade_in(false))
            .frame(Frame::NONE)
            .backdrop_color(solid(p.page).gamma_multiply(shown))
            .show(ctx, |ui| {
                ui.set_opacity(shown);
                self.picture(ui, &mut v, screen)
            });
        if modal.should_close() || modal.inner {
            self.overlay = None;
            self.focus_editor |= self.focus_title.is_none();
        } else {
            self.viewer = Some(v);
        }
    }

    fn find_sight(&self, ctx: &Context, sight: &Sight) -> Option<Shown> {
        match sight {
            Sight::Picture(path) => {
                let size = self.images.size(path)?;
                let detail = format!("{} × {}", size.x.round(), size.y.round());
                // A photo is as large as its pixels, and a drawing as large as it says.
                let full = if is_drawing(path) { size } else { size / ctx.pixels_per_point() };
                Some(Shown { path: path.clone(), full, name: name(path), detail })
            }
            Sight::Diagram(source) => {
                let size = (self.config.font_size * 0.92).round();
                let style = Style { palette: &self.palette, size, room: self.config.line_width };
                let (svg, full) = self.images.diagrams.whole(ctx, source, style)?;
                let path = PathBuf::from(format!("{:x}.svg", mix(&*svg)));
                self.images.add(&path, &svg, full);
                Some(Shown { path, full, name: "Diagram".to_owned(), detail: String::new() })
            }
        }
    }

    /// Shows a picture and what can be done with it. Returns true when it should be closed.
    fn picture(&mut self, ui: &mut Ui, v: &mut Viewer, screen: Rect) -> bool {
        let ctx = ui.ctx().clone();
        let p = self.palette;
        let key = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowRight) || key(Key::ArrowDown) || key(Key::PageDown) {
            v.go(Some(v.at + 1));
        }
        if key(Key::ArrowLeft) || key(Key::ArrowUp) || key(Key::PageUp) {
            v.go(v.at.checked_sub(1));
        }
        if key(Key::Home) {
            v.go(Some(0));
        }
        if key(Key::End) {
            v.go(Some(v.all.len() - 1));
        }
        let mut percent = 100.0;
        let mut close = key(Key::Enter) || key(Key::Space);
        let r = ui.allocate_rect(screen, Sense::click_and_drag());
        let sight = v.all[v.at].clone();
        let found = self.find_sight(&ctx, &sight);
        if let Some(s) = &found {
            let room = (screen.size() - EDGE * 2.0).max(vec2(40.0, 40.0));
            // Photos get blurry when they are larger than they are, but drawings do not.
            let most = if is_drawing(&s.path) { 2.0 } else { 1.0 };
            let first = (room / s.full).min_elem().min(most);
            let largest = (8.0 / first).max(4.0);
            let middle = screen.center();
            let pointer = r.hover_pos().unwrap_or(middle) - middle;
            let (scroll, pinch, wheel) = ctx.input(|i| {
                let fingers = |e: &Event| {
                    matches!(e, Event::MouseWheel { source, .. } if *source != Source::Wheel)
                };
                let wheel = !i.events.iter().any(fingers);
                (i.smooth_scroll_delta(), i.zoom_delta(), wheel)
            });
            if r.contains_pointer() {
                if pinch == 1.0 && !wheel && v.zoom > 1.001 {
                    v.moved += scroll;
                } else {
                    let factor = if pinch == 1.0 { (scroll.y / 240.0).exp() } else { pinch };
                    v.scale((v.zoom * factor).clamp(1.0, largest), pointer);
                }
            }
            let step = |on: bool, by: f32| if on { by } else { 1.0 };
            let by = step(key(Key::Plus) || key(Key::Equals), 1.25) * step(key(Key::Minus), 0.8);
            if by != 1.0 {
                v.scale((v.zoom * by).clamp(1.0, largest), Vec2::ZERO);
            }
            if key(Key::Num0) {
                v.scale(1.0, Vec2::ZERO);
            }
            let place =
                |v: &Viewer| Rect::from_center_size(middle + v.moved, s.full * first * v.zoom);
            let large = v.zoom > 1.001;
            let over = r.hover_pos().is_some_and(|at| place(v).contains(at));
            if r.clicked() {
                match () {
                    () if !over => close = true,
                    () if large => v.scale(1.0, Vec2::ZERO),
                    // Up to its full size, or at least so much that it makes a difference.
                    () if first < 0.95 => v.scale((1.0 / first).max(1.5), pointer),
                    () => close = true,
                }
            }
            if r.dragged_by(PointerButton::Primary) {
                v.moved += r.drag_delta();
            }
            if over {
                ui.set_cursor_icon(match () {
                    () if r.dragged() => CursorIcon::Grabbing,
                    () if large => CursorIcon::Grab,
                    () if first < 0.95 => CursorIcon::ZoomIn,
                    () => CursorIcon::Default,
                });
            }
            // It can only be moved as far as there is more of it to see.
            let more = ((s.full * first * v.zoom - room) / 2.0).max(Vec2::ZERO);
            v.moved = v.moved.clamp(-more, more);
            let rect = place(v);
            percent = first * v.zoom * 100.0;
            // Drawings are painted again when they become larger, but not for every step.
            let sharp = v.zoom.log2().ceil().exp2();
            let width = if is_drawing(&s.path) { s.full.x * first * sharp } else { rect.width() };
            self.images.paint(ui, &s.path, rect, width, &p);
        } else {
            close |= r.clicked();
        }

        let mut words = Vec::new();
        if let Some(s) = &found {
            words.extend([s.name.clone(), s.detail.clone()]);
        } else {
            words.push("This cannot be shown".to_owned());
        }
        if v.zoom > 1.001 {
            words.push(format!("{:.0}%", percent));
        }
        if v.all.len() > 1 {
            words.push(format!("{} of {}", v.at + 1, v.all.len()));
        }
        words.retain(|w| !w.is_empty());
        // A large picture can be behind the words and the buttons.
        let back = |ui: &Ui, rect: Rect| {
            ui.painter().rect_filled(rect, 9, solid(p.page).gamma_multiply(0.85));
        };
        let words = ui.painter().layout_job(job(&words.join("   ·   "), 12.5, 450.0, p.muted));
        let at = pos2(screen.center().x, screen.bottom() - 26.0);
        let rect = Align2::CENTER_CENTER.anchor_size(at, words.size());
        back(ui, rect.expand2(vec2(12.0, 6.0)));
        ui.painter().galley(rect.min, words, p.muted);

        let bar = Rect::from_min_size(screen.min, vec2(screen.width(), 48.0)).shrink(10.0);
        let from_right = Layout::right_to_left(Align::Center);
        let file = matches!(sight, Sight::Picture(_));
        let buttons = if found.is_none() { 1.0 } else { 2.0 + if file { 2.0 } else { 0.0 } };
        let width = buttons * 30.0 - 2.0;
        back(
            ui,
            Align2::RIGHT_CENTER.anchor_size(bar.right_center(), vec2(width, 28.0)).expand(3.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(bar).layout(from_right), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            close |= self.icon_button(ui, icon::X, "Close (Escape)", false).clicked();
            if found.is_none() {
                return;
            }
            if let Sight::Picture(path) = &sight {
                let tip = "Show in its folder";
                if self.icon_button(ui, icon::FOLDER_OPEN, tip, false).clicked() {
                    self.check("Could not open the folder", system::reveal(path));
                }
                let tip = "Open in another program";
                if self.icon_button(ui, icon::ARROW_SQUARE_OUT, tip, false).clicked() {
                    self.check("Could not open the picture", system::open(path));
                }
            }
            let asked = ui.input(|i| i.events.contains(&Event::Copy));
            if self
                .icon_button(ui, icon::COPY, &crate::cmd::shown("Copy picture (Ctrl+C)"), false)
                .clicked()
                || asked
            {
                self.copy_picture(&ctx, &sight);
            }
        });
        let (left, right) = (screen.left() + 28.0, screen.right() - 28.0);
        for (x, glyph, tip, to) in [
            (left, icon::CARET_LEFT, "Previous (←)", v.at.checked_sub(1)),
            (right, icon::CARET_RIGHT, "Next (→)", Some(v.at + 1)),
        ] {
            if to.is_none_or(|t| t >= v.all.len()) {
                continue;
            }
            let rect = Rect::from_center_size(pos2(x, screen.center().y), vec2(28.0, 28.0));
            back(ui, rect.expand(3.0));
            ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                if self.icon_button(ui, glyph, tip, false).clicked() {
                    v.go(to);
                }
            });
        }
        close
    }

    /// Copies a picture in its full size. A diagram gets the color of the page behind it.
    pub(super) fn copy_picture(&mut self, ctx: &Context, sight: &Sight) {
        let Some(shown) = self.find_sight(ctx, sight) else { return };
        let page = matches!(sight, Sight::Diagram(_)).then_some(self.palette.page);
        match self.images.whole(&shown.path, page) {
            Some(image) => {
                ctx.copy_image(image);
                self.say("Copied");
            }
            None => self.say("This picture cannot be copied"),
        }
    }
}
