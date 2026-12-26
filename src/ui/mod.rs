//! Window layout: side panels, panes and whatever floats above them.

pub mod bookmarks;
pub mod card;
pub mod complete;
pub mod dock;
pub mod due;
pub mod files;
pub mod find;
mod graph;
pub mod history;
mod menu;
pub mod month;
mod overlay;
mod pane;
pub mod paper;
pub mod pick;
pub mod search;
pub mod settings;
mod side;
mod spelling;
pub mod sync;
pub mod tags;
pub mod tasks;
#[cfg(test)]
mod tests;
pub mod viewer;

pub use side::{Links, Outline};

use crate::app::{App, Offer};
use crate::system;
use crate::theme;
use crate::workspace::To;
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, CornerRadius, CursorIcon, Frame, Layout, Margin,
    Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, ViewportCommand, vec2,
};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::time::Duration;

/// Height of the bar at the top of the window that holds the tabs. On a Mac, this puts them in line
/// with the buttons of the window.
const BAR: f32 = if MAC { 34.0 } else { 42.0 };

/// Something that is being dragged with the mouse.
#[derive(Clone, PartialEq, Debug)]
pub enum Drag {
    /// Pane and number of a tab.
    Tab(usize, usize),
    /// A note, file or folder from the file tree.
    Path(PathBuf),
    /// The number of a bookmark, and the file it leads to.
    Bookmark(usize, Option<PathBuf>),
}

impl Drag {
    /// The file that is dragged, if it is one.
    fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::Path(p) | Self::Bookmark(_, Some(p)) => Some(p),
            Self::Bookmark(_, None) | Self::Tab(..) => None,
        }
    }
}

impl eframe::App for App {
    /// Runs before every frame, and also if there are none, such as behind a locked screen.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.go_on(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let blur = self.config.blur && self.config.opacity < 1.0;
        if self.blurred != Some(blur)
            && let Some(window) = frame.winit_window()
        {
            window.set_blur(blur);
            #[cfg(windows)]
            if self.blurred.is_none() {
                use winit::platform::windows::{CornerPreference, WindowExtWindows};
                window.set_corner_preference(CornerPreference::Round);
            }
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
        #[cfg(target_os = "macos")]
        if let Some(window) = frame.winit_window() {
            let free = ui.ctx().data_mut(|d| d.remove_temp(egui::Id::unique("free bar")));
            movable(window, free.unwrap_or(false));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self) {
        self.finish_title();
        self.save_all();
        self.write_session();
        self.save_config();
        if let Ok(mut leaves) = self.leaves.lock() {
            *leaves = self.sharing.syncing.take();
        }
    }
}

/// A number of things in words.
pub fn many(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub fn job(text: &str, size: f32, weight: f32, color: egui::Color32) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::default();
    let mut f = theme::text(size, weight, false, color);
    f.line_height = None;
    theme::append(&mut j, text, 0.0, f);
    j
}

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        if self.overlay.is_none() {
            self.shortcuts(&ctx);
        }
        resize_edges(&ctx);
        self.remember_window(&ctx);
        if self.vault.is_none() {
            self.welcome(ui);
            self.toast(&ctx);
            return;
        }
        let base = self.palette.base_fill();
        self.docked_panels(ui);
        CentralPanel::default().frame(Frame::new().fill(base)).show(ui, |ui| self.panes(ui));
        self.floating_panels(&ctx);
        self.card(&ctx);
        self.due(&ctx);
        self.overlays(&ctx);
        self.toast(&ctx);
    }

    /// The window opens in the size it had the last time.
    fn remember_window(&mut self, ctx: &egui::Context) {
        let full = ctx.input(|i| i.viewport().fullscreen == Some(true));
        self.config.maximized = maximized(ctx);
        if !full && !self.config.maximized {
            self.config.window = (ctx.content_rect().size() * ctx.zoom_factor()).into();
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let p = self.palette;
        CentralPanel::default().frame(Frame::new().fill(p.base_fill())).show(ui, |ui| {
            let bar = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), BAR));
            self.bar(ui, bar, |app, ui| {
                lights(ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| app.window_buttons(ui));
            });
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.3);
                ui.label(RichText::new(icon::FIRE_SIMPLE).font(theme::icons(44.0)).color(p.accent));
                ui.label(job("Flint", 30.0, 700.0, p.text));
                ui.label(RichText::new("Open a folder of Markdown notes to start").color(p.muted));
                ui.add_space(16.0);
                let text = RichText::new("Open folder").color(p.page).size(15.0);
                let button = Button::new(text).fill(p.accent).min_size(vec2(140.0, 36.0));
                if ui.add(button).clicked() {
                    self.sharing.wanted = false;
                    self.pick_folder(ui.ctx());
                }
                ui.add_space(4.0);
                let text = RichText::new("Get notes from another device").color(p.muted);
                let tip = "Choose a folder for them, and then the server they come from";
                if ui.add(Button::new(text).frame(false)).on_hover_text(tip).clicked() {
                    self.sharing.wanted = true;
                    self.pick_folder(ui.ctx());
                }
                ui.add_space(12.0);
                for r in self.config.recent.clone() {
                    let text = RichText::new(r.to_string_lossy()).color(p.muted);
                    if ui.add(Button::new(text).frame(false)).clicked() {
                        self.open_vault(&r);
                    }
                }
            });
        });
    }

    /// Part of the bar at the top of the window. Where nothing else is, it moves the window.
    fn bar<R>(&mut self, ui: &mut Ui, rect: Rect, f: impl FnOnce(&mut Self, &mut Ui) -> R) -> R {
        let ctx = ui.ctx().clone();
        let grip = ui.interact(rect, ui.scope_id().with("grip"), Sense::click_and_drag());
        if MAC && (grip.hovered() || grip.dragged()) {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("free bar"), true));
        }
        if grip.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized(&ctx)));
        } else if grip.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let layout = Layout::left_to_right(Align::Center);
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout).id_salt("bar"));
        child.spacing_mut().item_spacing.x = 2.0;
        f(self, &mut child)
    }

    /// Adds close, maximize and minimize, from right to left.
    fn window_buttons(&self, ui: &mut Ui) {
        if MAC {
            return;
        }
        let ctx = ui.ctx().clone();
        let maximized = maximized(&ctx);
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

    fn icon_button(&self, ui: &mut Ui, glyph: &str, tip: &str, on: bool) -> Response {
        let p = &self.palette;
        let enabled = ui.is_enabled();
        let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
        if resp.hovered() || on {
            let fill = if on { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
        }
        let color = if on { p.accent } else { p.muted };
        let (font, at) = (theme::icons(17.0), rect.center());
        ui.painter().text(at, Align2::CENTER_CENTER, glyph, font, color);
        resp.on_hover_text(tip)
    }

    /// Shows or hides the panel at one side, which its picture tells.
    fn panel_button(&self, ui: &mut Ui, tip: &str, right: bool) -> Response {
        let resp = self.icon_button(ui, "", tip, false);
        let edge = Stroke::new(1.2, self.palette.muted);
        let r = Rect::from_center_size(resp.rect.center() - vec2(0.0, 0.5), vec2(14.0, 11.5));
        ui.painter().rect_stroke(r, 2, edge, StrokeKind::Middle);
        let x = if right { r.right() - 4.5 } else { r.left() + 4.5 };
        ui.painter().vline(x, r.y_range(), edge);
        resp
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

    fn toast(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else { return };
        let long = if toast.offer.is_some() { 9 } else { 5 };
        if toast.since.elapsed() > Duration::from_secs(long) {
            self.toast = None;
            return;
        }
        let p = &self.palette;
        let mut taken = None;
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -36.0))
            .interactable(toast.offer.is_some())
            .show(ctx, |ui| {
                let frame =
                    Frame::popup(ui.style()).fill(p.inset).inner_margin(Margin::symmetric(16, 10));
                frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&toast.text).color(p.text));
                        if let Some(offer) = &toast.offer {
                            ui.add_space(6.0);
                            let label = match offer {
                                Offer::Undo | Offer::Unlearn(_) => "Undo",
                                Offer::Open(_) | Offer::File(_) => "Open",
                                Offer::Sync => "Show",
                            };
                            let text = RichText::new(label).color(p.accent).strong();
                            if ui.add(Button::new(text).frame_when_inactive(false)).clicked() {
                                taken = Some(offer.clone());
                            }
                        }
                    });
                });
            });
        ctx.request_repaint_after(Duration::from_millis(500));
        match taken {
            Some(Offer::Undo) => self.undo_files(),
            Some(Offer::Unlearn(word)) => {
                self.toast = None;
                self.learn(&word, false);
            }
            Some(Offer::Open(page)) => {
                self.toast = None;
                self.check("Could not open the page", system::browse(&page));
            }
            Some(Offer::File(path)) => {
                self.toast = None;
                // It may be too new for the list of notes.
                self.rescan();
                self.open_path(&path, To::NewTab);
            }
            Some(Offer::Sync) => {
                self.toast = None;
                self.show_sync();
            }
            None => {}
        }
    }
}

/// Whether the system draws the buttons of the window, at its top left.
const MAC: bool = cfg!(all(target_os = "macos", not(test)));

/// A Mac moves the window with everything at its top, even with a tab that is dragged somewhere
/// else. So this is only allowed where nothing else is.
#[cfg(target_os = "macos")]
fn movable(window: &winit::window::Window, yes: bool) {
    use objc2::{msg_send, runtime::AnyObject};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    // SAFETY: The view belongs to the window, which is there during a frame, and frames are drawn
    // by the main thread. Both methods exist on all versions of macOS.
    unsafe {
        let view: &AnyObject = handle.ns_view.cast().as_ref();
        let window: *mut AnyObject = msg_send![view, window];
        if let Some(window) = window.as_ref() {
            let _: () = msg_send![window, setMovable: yes];
        }
    }
}

/// Leaves room for the buttons that a Mac draws.
fn lights(ui: &mut Ui) {
    if MAC && ui.input(|i| i.viewport().fullscreen != Some(true)) {
        ui.add_space(68.0 / ui.ctx().zoom_factor());
    }
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Lets the window be resized by its edges, which the desktop no longer draws.
fn resize_edges(ctx: &egui::Context) {
    use egui::ResizeDirection as D;
    let (pos, pressed, fixed) = ctx.input(|i| {
        let v = i.viewport();
        let fixed = v.maximized == Some(true) || v.fullscreen == Some(true);
        (i.pointer.latest_pos(), i.pointer.primary_pressed(), fixed)
    });
    // A Mac does this by itself.
    let Some(pos) = pos.filter(|_| !fixed && !MAC) else { return };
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
