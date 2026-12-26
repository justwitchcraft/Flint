//! Dialogs: prompts, settings and the frame around all the others.

use super::{files::clean_name, job};
use crate::app::{App, Overlay};
use crate::theme;
use eframe::egui::{self, Align2, Frame, Key, Margin, Sense, Stroke, TextEdit, Ui, vec2};

fn dialog(ctx: &egui::Context) -> Frame {
    Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(18)
}

impl App {
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        let Some(overlay) = self.overlay.clone() else { return };
        let area = egui::Modal::default_area(egui::Id::unique("overlay"))
            .anchor(Align2::CENTER_TOP, vec2(0.0, 90.0));
        let modal = egui::Modal::new(egui::Id::unique("overlay"))
            .area(area)
            .frame(dialog(ctx))
            .show(ctx, |ui| {
                let width: f32 = match overlay {
                    Overlay::History(_) | Overlay::Trash => 900.0,
                    Overlay::Rename(_) | Overlay::Settings => 520.0,
                    _ => 600.0,
                };
                ui.set_width(width.min(ctx.content_rect().width() - 60.0));
                match &overlay {
                    Overlay::History(_) | Overlay::Trash => self.past(ui, &overlay),
                    Overlay::Settings => self.settings(ui),
                    Overlay::Rename(path) => {
                        if self.prompt(ui, "Rename", "Name") {
                            let name = clean_name(&self.query);
                            if !name.is_empty() {
                                let to = path.with_file_name(name);
                                self.rename(path, &to.to_string_lossy());
                            }
                            self.overlay = None;
                        }
                    }
                    Overlay::Switcher
                    | Overlay::Commands
                    | Overlay::Headings
                    | Overlay::Templates
                    | Overlay::Move(_) => self.picker_list(ui, &overlay),
                }
            });
        // Only close what was open before this frame, since a command may open another overlay.
        if modal.should_close() && self.overlay.as_ref() == Some(&overlay) {
            self.overlay = None;
        }
        if self.overlay.is_none() {
            // Go on writing where the overlay was opened.
            self.focus_editor |= self.focus_title.is_none();
            if overlay == Overlay::Settings {
                self.save_config();
            }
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
            ui.label("Formatting bar");
            ui.checkbox(&mut self.config.format_bar, "Show buttons above selected text");
            ui.end_row();
            ui.label("Previews");
            ui.checkbox(&mut self.config.previews, "Show where a link leads under the pointer");
            ui.end_row();
            ui.label("Weeks begin on");
            ui.horizontal(|ui| {
                let sunday = crate::date::sunday_first();
                for (name, on) in [("Monday", false), ("Sunday", true)] {
                    if ui.selectable_label(sunday == on, name).clicked() {
                        self.config.sunday = Some(on);
                        crate::date::start_on_sunday(Some(on));
                    }
                }
            });
            ui.end_row();
            ui.label("Finished tasks");
            let mut dated = self.config.dated_tasks.unwrap_or(self.setup.dated_tasks);
            if ui.checkbox(&mut dated, "Write down the day they were done").changed() {
                self.config.dated_tasks = Some(dated);
            }
            ui.end_row();
            ui.label("Older versions");
            ui.checkbox(&mut self.config.history, "Keep them while notes change").on_hover_text(
                "They are kept on this computer, outside of the vault.\n\
                 Open them with a right click on a note.",
            );
            ui.end_row();
            // An empty field follows Obsidian, and the hint tells what that means.
            let s = &self.setup;
            for (label, value, set, default) in [
                ("Daily notes", &mut self.config.daily_notes, &s.daily_folder, "Daily"),
                ("Templates", &mut self.config.templates, &s.templates, "Templates"),
                ("Pictures and files", &mut self.config.attachments, &s.attachments, "Attachments"),
            ] {
                ui.label(label);
                let hint = match set {
                    Some(folder) => format!("{folder} (as in Obsidian)"),
                    None => default.to_owned(),
                };
                let field = TextEdit::singleline(value).hint_text(hint);
                ui.add(field.desired_width(260.0)).on_hover_text("Folder in this vault");
                ui.end_row();
            }
        });
        if look(&self.config) != before {
            self.restyle(ui.ctx());
        }
        ui.add_space(10.0);
        if ui.button("Done").clicked() {
            self.overlay = None;
        }
    }
}
