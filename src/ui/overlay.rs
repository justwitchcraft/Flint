//! Dialogs: the note switcher, the command list, prompts and settings.

use super::{files::clean_name, job};
use crate::app::{App, COMMANDS, Cmd, Overlay, fuzzy, shortcut_text};
use crate::edit::Look;
use crate::theme;
use crate::vault::{self, stem};
use crate::workspace::To;
use eframe::egui::{
    self, Align2, FontId, Frame, Key, Margin, Modifiers, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

fn dialog(ctx: &egui::Context) -> Frame {
    Frame::popup(&ctx.global_style()).corner_radius(12).inner_margin(18)
}

/// What an entry of a list stands for.
enum Pick {
    Note(PathBuf),
    Folder(PathBuf),
    Create(String),
    Run(Cmd),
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
                let wide = matches!(overlay, Overlay::History(_) | Overlay::Trash);
                let width: f32 = if wide { 900.0 } else { 520.0 };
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
                    | Overlay::Templates
                    | Overlay::Move(_) => {
                        self.picker_list(ui, &overlay);
                    }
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

    /// Entries of a list that fit the query, best first: label, detail and meaning.
    fn picks(&self, overlay: &Overlay) -> Vec<(String, String, Pick)> {
        let query = self.query.trim();
        let mut items: Vec<(usize, String, String, Pick)> = Vec::new();
        if *overlay == Overlay::Commands {
            let writing =
                self.tab().is_some_and(|t| t.page.note().is_some() && t.look != Look::Read);
            for (cmd, label, _) in COMMANDS {
                if cmd.edits() && !writing {
                    continue;
                }
                if let Some(score) = fuzzy(query, label) {
                    let score = if query.is_empty() { 0 } else { score };
                    items.push((score, label.to_string(), shortcut_text(*cmd), Pick::Run(*cmd)));
                }
            }
        } else if let (Overlay::Move(from), Some(v)) = (overlay, &self.vault) {
            let top = PathBuf::new();
            for dir in std::iter::once(&top).chain(&v.folders) {
                if from.parent() == Some(dir) || dir.starts_with(from) {
                    continue;
                }
                let name = match dir.to_string_lossy().into_owned() {
                    name if name.is_empty() => "Top of the vault".to_owned(),
                    name => name,
                };
                let Some(mut score) = fuzzy(query, &name) else { continue };
                if query.is_empty() {
                    // Folders that were used last come first.
                    let at = self.recent.iter().position(|p| p.parent() == Some(dir));
                    score = at.unwrap_or(1000 + items.len());
                }
                items.push((score, name, String::new(), Pick::Folder(dir.clone())));
            }
        } else {
            let paths: Vec<PathBuf> = match (overlay, &self.vault) {
                (Overlay::Templates, _) => self.templates(),
                (_, Some(v)) => v.notes.keys().cloned().collect(),
                _ => Vec::new(),
            };
            for path in paths {
                let name = stem(&path);
                let full = path.with_extension("").to_string_lossy().into_owned();
                let score = fuzzy(query, &name).or(fuzzy(query, &full).map(|s| s + 9000));
                let Some(mut score) = score else { continue };
                if query.is_empty() {
                    // Without a query, offer the notes that were open before the current one.
                    let at = self.recent.iter().position(|p| *p == path);
                    let last = usize::from(self.current() == Some(&path)) * 100;
                    score = at.map_or(1000 + score, |i| i + last);
                }
                let dir = path.parent().unwrap_or(Path::new("")).to_string_lossy();
                items.push((score, name, dir.into_owned(), Pick::Note(path.clone())));
            }
        }
        items.sort_by_key(|i| i.0);
        items.truncate(60);
        let exact = items.iter().any(|i| i.1.to_lowercase() == query.to_lowercase());
        let mut items: Vec<_> = items.into_iter().map(|(_, a, b, c)| (a, b, c)).collect();
        let creates = matches!(overlay, Overlay::Switcher | Overlay::Move(_));
        if creates && !query.is_empty() && !exact {
            let new = Pick::Create(query.to_owned());
            items.push((format!("Create \"{query}\""), String::new(), new));
        }
        items
    }

    fn picker_list(&mut self, ui: &mut Ui, overlay: &Overlay) {
        let p = self.palette;
        let step = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (down, up) = (step(Key::ArrowDown), step(Key::ArrowUp));
        let ctrl = ui.input(|i| i.modifiers.command);
        let enter = ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Enter)
                || i.consume_key(Modifiers::COMMAND, Key::Enter)
        });
        let hint = match overlay {
            Overlay::Switcher => "Find or create a note",
            Overlay::Commands => "Run a command",
            Overlay::Move(_) => "Move to a folder",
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
        let mut items = self.picks(overlay);
        let n = items.len();
        if n == 0 {
            let text = match overlay {
                Overlay::Templates => format!(
                    "No templates. Put notes in the \"{}\" folder to use them here.",
                    self.template_folder().display()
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
            for (i, (label, detail, pick)) in items.iter().enumerate() {
                let glyph = match pick {
                    Pick::Note(_) => icon::FILE_TEXT,
                    Pick::Folder(_) => icon::FOLDER_SIMPLE,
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
            Pick::Note(path) => _ = self.open_note(&path, To::click(ctrl)),
            Pick::Folder(dir) => self.move_to(overlay, &dir),
            Pick::Create(name) if matches!(overlay, Overlay::Move(_)) => {
                self.move_to(overlay, Path::new(name.trim_matches('/')));
            }
            Pick::Create(name) => {
                let path = PathBuf::from(&name);
                let dir = path.parent().unwrap_or(Path::new("")).to_owned();
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if let Some(path) = self.create(&dir, &name, "") {
                    self.open_note(&path, To::click(ctrl));
                    self.write();
                }
            }
            Pick::Run(cmd) => self.run(cmd, ui.ctx()),
        }
    }

    fn move_to(&mut self, overlay: &Overlay, dir: &Path) {
        if let Overlay::Move(from) = overlay {
            self.relocate(from, &dir.join(vault::name(from)));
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
            ui.label("Formatting bar");
            ui.checkbox(&mut self.config.format_bar, "Show buttons above selected text");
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
