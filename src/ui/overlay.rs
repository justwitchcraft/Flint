//! Dialogs: prompts and the frame around all the others.

use super::job;
use crate::app::{App, Overlay};
use crate::names::clean_name;
use eframe::egui::{self, Align2, Frame, Key, Margin, TextEdit, Ui, vec2};

fn dialog(ctx: &egui::Context) -> Frame {
    Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(18)
}

impl App {
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        let Some(overlay) = self.overlay.clone() else { return };
        if overlay == Overlay::Viewer {
            return self.viewer(ctx);
        }
        let area = egui::Modal::default_area(egui::Id::unique("overlay"))
            .anchor(Align2::CENTER_TOP, vec2(0.0, 90.0));
        let modal = egui::Modal::new(egui::Id::unique("overlay"))
            .area(area)
            .frame(dialog(ctx))
            .show(ctx, |ui| {
                let width: f32 = match overlay {
                    Overlay::History(_) | Overlay::Trash => 900.0,
                    Overlay::Rename(_) => 520.0,
                    Overlay::Settings => 740.0,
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
                    Overlay::Viewer => {}
                }
            });
        // Only close what was open before this frame, since a command may open another overlay.
        if modal.should_close() && self.overlay.as_ref() == Some(&overlay) {
            self.overlay = None;
        }
        if self.overlay.is_none() {
            // Go on writing where the overlay was opened, unless a command led to somewhere else.
            let elsewhere = self.focus_title.is_some() || self.search.focus || self.tree.focus;
            self.focus_editor |= !elsewhere;
            if overlay == Overlay::Settings {
                self.leave_settings();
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
}
