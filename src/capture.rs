//! A small window that asks for something to write down, for a shortcut of the desktop.

use crate::config::Config;
use crate::date;
use crate::tasks::Said;
use crate::theme::{self, Palette};
use crate::ui::job;
use chrono::Local;
use eframe::egui::{
    self, CentralPanel, EventFilter, FontId, Frame, Id, Key, Label, Layout, Margin, Modifiers,
    ScrollArea, Stroke, TextEdit, Ui, ViewportBuilder, ViewportCommand, vec2,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Windows that cannot change their size are not tiled by desktops that would do so with others.
const SIZE: [f32; 2] = [580.0, 128.0];

/// What was typed, and what for.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Line(String),
    Task(String),
    /// It was left with Escape, and is there again the next time.
    Later(String),
}

pub struct Capture {
    palette: Palette,
    pub text: String,
    pub wish: Rc<RefCell<Wish>>,
    fresh: bool,
}

impl Capture {
    pub fn new(ctx: &egui::Context, config: &Config, draft: String) -> Self {
        let slant = theme::install_fonts(ctx, &config.text_font, &config.code_font);
        let palette = Palette { opacity: 1.0, ..config.palette(slant) };
        theme::apply(ctx, &palette);
        ctx.set_zoom_factor(config.zoom.clamp(0.6, 2.0));
        let wish = Rc::new(RefCell::new(Wish::Later(draft.clone())));
        Self { palette, text: draft, wish, fresh: true }
    }

    /// Draws the window. Returns true once it can be closed.
    pub fn draw(&mut self, ui: &mut Ui) -> bool {
        let p = self.palette;
        let press = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        let task = press(Modifiers::COMMAND, Key::Enter);
        // With Shift, the text goes on in the next line.
        let line = !ui.input(|i| i.modifiers.shift) && press(Modifiers::NONE, Key::Enter);
        let away = press(Modifiers::NONE, Key::Escape);
        let edge = Stroke::new(1.0, p.line);
        let frame = Frame::new().fill(p.page).stroke(edge).corner_radius(12).inner_margin(16);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            let room = ui.available_height() - 26.0;
            ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                let field = Id::unique("capture");
                let edit = TextEdit::multiline(&mut self.text)
                    .id(field)
                    .hint_text(job("Write something down", 16.0, 400.0, p.faint))
                    .font(FontId::proportional(16.0))
                    .text_color(p.text)
                    .frame(Frame::NONE)
                    .margin(Margin::ZERO)
                    .desired_rows(1)
                    .event_filter(EventFilter { escape: true, ..Default::default() })
                    .desired_width(f32::INFINITY);
                let r = ui.add(edit);
                if self.fresh {
                    // What was left behind the last time can be replaced or gone on with.
                    crate::ui::find::select_all(ui, field, &self.text);
                    self.fresh = !r.has_focus();
                    r.request_focus();
                    ui.ctx().request_repaint();
                }
            });
            ui.with_layout(Layout::bottom_up(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mut hint = |key: &str, what: &str| {
                        ui.add(Label::new(job(key, 12.0, 550.0, p.muted)).selectable(false));
                        ui.add(Label::new(job(what, 12.0, 400.0, p.faint)).selectable(false));
                        ui.add_space(12.0);
                    };
                    hint("Enter", "into today's note");
                    let today = Local::now().date_naive();
                    let when = match Said::new(&self.text, today).day {
                        Some(day) if (day - today).num_days().abs() < 2 => {
                            format!("a task for {}", date::short(day, today).to_lowercase())
                        }
                        Some(day) => format!("a task for {}", date::short(day, today)),
                        None => "a task".to_owned(),
                    };
                    hint(&crate::cmd::shown("Ctrl+Enter"), &when);
                    hint("Shift+Enter", "a new line");
                });
            });
        });
        let text = self.text.trim().to_owned();
        let said = match () {
            () if away => Wish::Later(text),
            () if text.is_empty() => return false,
            () if task => Wish::Task(text),
            () if line => Wish::Line(text),
            () => {
                // The window may be closed in some other way.
                self.wish.replace(Wish::Later(text));
                return false;
            }
        };
        self.wish.replace(said);
        true
    }
}

impl eframe::App for Capture {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if self.draw(ui) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

/// Shows the window until something was typed or it is closed.
pub fn ask(config: &Config, draft: String) -> eframe::Result<Wish> {
    let viewport = ViewportBuilder::default()
        .with_title("Write something down")
        .with_app_id("flint-capture")
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        .with_inner_size(vec2(SIZE[0], SIZE[1]) * config.zoom.clamp(0.6, 2.0));
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let wish = Rc::new(RefCell::new(Wish::Later(draft.clone())));
    let (shared, config) = (wish.clone(), config.clone());
    eframe::run_native(
        "flint-capture",
        options,
        Box::new(move |cc| {
            let mut window = Capture::new(&cc.egui_ctx, &config, draft);
            window.wish = shared;
            Ok(Box::new(window))
        }),
    )?;
    Ok(wish.borrow().clone())
}
