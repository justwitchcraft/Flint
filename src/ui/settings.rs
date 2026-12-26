//! The settings, in parts that are chosen on the left.

use super::job;
use crate::app::App;
use crate::cmd::{self, COMMANDS, Cmd, Shortcut, also, shortcut_text};
use crate::edit::Look;
use crate::fit::{GUESS, Query};
use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, Key, Layout, Margin, Rect, Response, Role,
    ScrollArea, Sense, Slider, Stroke, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::BTreeMap;

const HEIGHT: f32 = 470.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Look,
    Writing,
    Notes,
    Tasks,
    Keys,
    About,
}

const PARTS: [(Part, &str, &str); 6] = [
    (Part::Look, icon::PAINT_BRUSH, "Appearance"),
    (Part::Writing, icon::PENCIL_LINE, "Writing"),
    (Part::Notes, icon::FOLDER_SIMPLE, "Notes and folders"),
    (Part::Tasks, icon::CHECK_SQUARE, "Tasks and days"),
    (Part::Keys, icon::KEYBOARD, "Shortcuts"),
    (Part::About, icon::INFO, "About Flint"),
];

#[derive(Default)]
pub struct Settings {
    pub part: Part,
    /// Finds a command in the list of shortcuts.
    query: String,
    /// The command that gets the next keys.
    waiting: Option<Cmd>,
    /// What changing the last shortcut did, and how all of them were before.
    said: Option<(String, Option<BTreeMap<String, String>>)>,
}

/// A line with a name, what it is about and something to change it with.
fn setting(ui: &mut Ui, p: &Palette, name: &str, about: &str, control: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let mut title = job(name, 13.5, 500.0, p.text);
    if !about.is_empty() {
        title.append(&format!("\n{about}"), 0.0, theme::text(12.0, 400.0, false, p.muted));
    }
    title.wrap.max_width = (width - 270.0).max(150.0);
    let title = ui.fonts_mut(|f| f.layout_job(title));
    let height = title.size().y.max(28.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let at = pos2(rect.left(), rect.center().y - title.size().y / 2.0);
    ui.painter().galley(at, title, p.text);
    let room = Rect::from_min_max(pos2(rect.right() - 260.0, rect.top()), rect.max);
    let layout = Layout::right_to_left(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(room).layout(layout), control);
    ui.add_space(12.0);
}

/// Something that is either on or off.
fn switch(ui: &mut Ui, p: &Palette, on: &mut bool, name: &str) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *on, name));
    let t = ui.ctx().animate_bool_responsive(r.id, *on);
    let off = p.page.lerp_to_gamma(p.faint, if r.hovered() { 0.75 } else { 0.55 });
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), off.lerp_to_gamma(p.accent, t));
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    painter.circle_filled(pos2(x, rect.center().y), 7.0, Color32::WHITE);
    if r.has_focus() {
        let ring = Stroke::new(1.5, p.accent);
        painter.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(13),
            ring,
            egui::StrokeKind::Inside,
        );
    }
    r
}

/// One of a few choices.
fn choice<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, all: &[(T, &str)]) -> bool {
    let before = *value;
    // The controls are laid out from the right.
    for (one, name) in all.iter().rev() {
        ui.selectable_value(value, *one, *name);
    }
    *value != before
}

/// A slider with its value after it.
fn slider(ui: &mut Ui, slider: Slider<'_>) {
    let size = vec2(ui.spacing().slider_width + 62.0, 24.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(size.x);
        ui.add(slider);
    });
}

/// Draws keys one after another and ends at `right`. Returns where they begin.
fn caps(ui: &Ui, p: &Palette, keys: &[&str], right: f32, y: f32, color: Color32) -> f32 {
    let mut x = right;
    for key in keys.iter().rev() {
        let text = ui.fonts_mut(|f| f.layout_job(job(key, 11.5, 550.0, color)));
        let size = vec2((text.size().x + 12.0).max(22.0), 20.0);
        let rect = Rect::from_center_size(pos2(x - size.x / 2.0, y), size);
        ui.painter().rect_filled(rect, CornerRadius::same(5), p.inset);
        let edge = Stroke::new(1.0, p.line);
        ui.painter().rect_stroke(rect, CornerRadius::same(5), edge, egui::StrokeKind::Inside);
        ui.painter().galley(rect.center() - text.size() / 2.0, text, color);
        x -= size.x + 4.0;
    }
    x
}

impl App {
    pub(super) fn settings(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let look = |c: &crate::config::Config| (c.dark, c.accent, c.opacity, c.zoom);
        let before = look(&self.config);
        let height = HEIGHT.min(ui.ctx().content_rect().height() - 190.0).max(200.0);
        let parts = Rect::from_min_size(ui.cursor().min, vec2(170.0, height));
        let page = Rect::from_min_size(
            parts.right_top() + vec2(26.0, 0.0),
            vec2(ui.available_width() - parts.width() - 26.0, height),
        );
        ui.scope_builder(UiBuilder::new().max_rect(parts), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(job("Settings", 17.0, 650.0, p.text));
            ui.add_space(10.0);
            for (part, glyph, name) in PARTS {
                if self.row(ui, glyph, name, -4.0, self.settings.part == part).clicked() {
                    self.settings.part = part;
                    (self.settings.waiting, self.settings.said) = (None, None);
                }
            }
        });
        let part = self.settings.part;
        ui.scope_builder(UiBuilder::new().max_rect(page), |ui| {
            if part == Part::Keys {
                return self.keys_part(ui);
            }
            ScrollArea::vertical().id_salt("settings").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().slider_width = 150.0;
                ui.add_space(4.0);
                match part {
                    Part::Look => self.look_part(ui),
                    Part::Writing => self.writing_part(ui),
                    Part::Notes => self.notes_part(ui),
                    Part::Tasks => self.tasks_part(ui),
                    Part::Keys | Part::About => self.about_part(ui),
                }
            });
        });
        ui.advance_cursor_after_rect(parts.union(page));
        if look(&self.config) != before {
            self.restyle(ui.ctx());
        }
    }

    /// Forgets what was going on in the settings, but not which part was open.
    pub(super) fn leave_settings(&mut self) {
        self.settings = Settings { part: self.settings.part, ..Settings::default() };
        self.save_config();
    }

    fn look_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let c = &mut self.config;
        setting(ui, &p, "Theme", "", |ui| {
            let mut now = (!c.follow).then_some(c.dark);
            let all = [(None, "Same as the desktop"), (Some(false), "Light"), (Some(true), "Dark")];
            if choice(ui, &mut now, &all) {
                c.follow = now.is_none();
                c.dark = now.unwrap_or(c.dark);
            }
        });
        setting(ui, &p, "Accent color", "Links, the cursor and whatever is chosen", |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.color_edit_button_srgb(&mut c.accent).on_hover_text("Custom color");
            for (name, color) in theme::ACCENTS.into_iter().rev() {
                let on = c.accent == color;
                let (rect, r) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
                let fill = Color32::from_rgb(color[0], color[1], color[2]);
                ui.painter().circle_filled(rect.center(), 8.0, fill);
                if on || r.hovered() {
                    let edge = if on { p.text } else { p.faint };
                    ui.painter().circle_stroke(rect.center(), 11.0, Stroke::new(1.5, edge));
                }
                if r.on_hover_text(name).clicked() {
                    c.accent = color;
                }
            }
        });
        setting(ui, &p, "Window opacity", "Lets the desktop shine through", |ui| {
            let percent = Slider::new(&mut c.opacity, 0.3..=1.0)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .custom_parser(|s| {
                    let n: f64 = s.trim().trim_end_matches('%').trim().parse().ok()?;
                    Some(n / 100.0)
                });
            slider(ui, percent);
        });
        let about = "Blurs what is behind the window, if your desktop supports it";
        setting(ui, &p, "Background blur", about, |ui| {
            ui.add_enabled_ui(c.opacity < 1.0, |ui| {
                switch(ui, &p, &mut c.blur, "Background blur")
                    .on_disabled_hover_text("Lower the window opacity first");
            });
        });
        let keys = [Cmd::Larger, Cmd::Smaller].map(shortcut_text);
        let about = format!("Also with {} and {}", keys[0], keys[1]);
        let about = if keys.iter().any(String::is_empty) { "" } else { &about };
        setting(ui, &p, "Size of everything", about, |ui| {
            let percent = (c.zoom * 100.0).round() as i32;
            let button = |ui: &mut Ui, glyph, name: &str, on| {
                let text = egui::RichText::new(glyph).font(theme::icons(13.0));
                let r = ui.add_enabled(on, egui::Button::new(text));
                r.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
                r.clicked()
            };
            if button(ui, icon::PLUS, "Larger", percent < 200) {
                c.zoom = (percent + 10) as f32 / 100.0;
            }
            let (rect, r) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
            let text = format!("{percent}%");
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                theme::text(12.5, 450.0, false, p.text).font_id,
                p.text,
            );
            if r.on_hover_text("Click for the usual size").clicked() {
                c.zoom = 1.0;
            }
            if button(ui, icon::MINUS, "Smaller", percent > 60) {
                c.zoom = (percent - 10) as f32 / 100.0;
            }
        });
        setting(ui, &p, "Text size", "In notes", |ui| {
            slider(ui, Slider::new(&mut c.font_size, 12.0..=24.0).step_by(0.5).fixed_decimals(1));
        });
        setting(ui, &p, "Line width", "Shorter lines are easier to read", |ui| {
            slider(ui, Slider::new(&mut c.line_width, 480.0..=1200.0).step_by(20.0));
        });
    }

    fn writing_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let c = &mut self.config;
        let about = "Ctrl+E switches between reading and writing in any tab";
        setting(ui, &p, "Open notes for", about, |ui| {
            choice(ui, &mut c.look, &[(Look::Live, "Writing"), (Look::Read, "Reading")]);
        });
        setting(
            ui,
            &p,
            "Formatting bar",
            "Buttons above text that was selected with the mouse",
            |ui| {
                switch(ui, &p, &mut c.format_bar, "Formatting bar");
            },
        );
        let about = "Shows what a link leads to when the pointer rests on it";
        setting(ui, &p, "Previews", about, |ui| {
            switch(ui, &p, &mut c.previews, "Previews");
        });
    }

    fn notes_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let c = &mut self.config;
        let about = "Kept on this computer while notes change, outside of the vault. \
                     A right click on a note opens them.";
        setting(ui, &p, "Older versions", about, |ui| {
            switch(ui, &p, &mut c.history, "Older versions");
        });
        // An empty field follows Obsidian, and the hint tells what that means.
        let s = &self.setup;
        for (name, about, value, set, default) in [
            ("Daily notes", "Folder in this vault", &mut c.daily_notes, &s.daily_folder, "Daily"),
            ("Templates", "Folder in this vault", &mut c.templates, &s.templates, "Templates"),
            (
                "Pictures and files",
                "Where they go when they are pasted or dropped",
                &mut c.attachments,
                &s.attachments,
                "Attachments",
            ),
        ] {
            let hint = match set {
                Some(folder) => format!("{folder} (as in Obsidian)"),
                None => default.to_owned(),
            };
            setting(ui, &p, name, about, |ui| {
                let field = TextEdit::singleline(value).hint_text(hint);
                ui.add(field.margin(Margin::symmetric(8, 5)).desired_width(210.0));
            });
        }
    }

    fn tasks_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut dated = self.config.dated_tasks.unwrap_or(self.setup.dated_tasks);
        let about = "Writes the day they were done into the note";
        setting(ui, &p, "Finished tasks", about, |ui| {
            if switch(ui, &p, &mut dated, "Finished tasks").changed() {
                self.config.dated_tasks = Some(dated);
            }
        });
        setting(ui, &p, "Weeks begin on", "", |ui| {
            let mut sunday = crate::date::sunday_first();
            if choice(ui, &mut sunday, &[(false, "Monday"), (true, "Sunday")]) {
                self.config.sunday = Some(sunday);
                crate::date::start_on_sunday(Some(sunday));
            }
        });
        setting(ui, &p, "Calendar", "Below the file tree, with a dot for every note", |ui| {
            switch(ui, &p, &mut self.config.calendar, "Calendar");
        });
    }

    fn about_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let version = format!("Flint {}", env!("CARGO_PKG_VERSION"));
        ui.label(job(&version, 20.0, 680.0, p.text));
        ui.label(job("A quiet place for plain Markdown notes", 13.5, 420.0, p.muted));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            for (name, page) in [("Source code", ""), ("What is new", "/blob/main/CHANGELOG.md")] {
                let url = format!("{}{page}", env!("CARGO_PKG_REPOSITORY"));
                if ui.button(name).on_hover_text(&url).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
        });
        ui.add_space(18.0);
        let say = |ui: &mut Ui, name: &str, text: &str| {
            ui.label(job(name, 13.5, 500.0, p.text));
            ui.label(job(text, 12.5, 400.0, p.muted));
            ui.add_space(12.0);
        };
        let kept = "Notes are files in your folder and nowhere else. Flint never writes to \
                    .obsidian and never connects to the internet. Links open in your browser.";
        say(ui, "Your notes", kept);
        if let Some(path) = &self.paths.config {
            say(ui, "These settings", &path.to_string_lossy());
        }
        let thanks = "The Inter and KaTeX typefaces, Phosphor icons, and Twemoji, \u{a9} Twitter, \
                      Inc and other contributors, CC BY 4.0. Everything else that helps is listed \
                      with the source code.";
        say(ui, "Made with", thanks);
    }

    fn keys_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        if let Some(cmd) = self.settings.waiting {
            self.listen(ui, cmd);
        }
        ui.horizontal(|ui| {
            let changed = !self.config.keys.is_empty();
            let room = if changed { 80.0 } else { 0.0 };
            let field = TextEdit::singleline(&mut self.settings.query)
                .hint_text("Find a command or its keys")
                .margin(Margin::symmetric(10, 7))
                .desired_width(ui.available_width() - room - 24.0);
            ui.add_enabled(self.settings.waiting.is_none(), field);
            if changed && ui.button("Reset all").clicked() {
                let before = std::mem::take(&mut self.config.keys);
                cmd::set_keys(&self.config.keys);
                let said = "All commands have their usual keys again".to_owned();
                self.settings.said = Some((said, Some(before)));
            }
        });
        ui.add_space(8.0);
        let query = Query::new(&self.settings.query);
        let typed = self.settings.query.trim().to_lowercase();
        let fits = |c: &&(Cmd, &str, Shortcut)| {
            let good = |text: &str| query.fit(text).is_some_and(|f| f.score < GUESS);
            typed.is_empty()
                || good(c.1)
                || good(also(c.0))
                || shortcut_text(c.0).to_lowercase().contains(&typed)
        };
        let list: Vec<_> = COMMANDS.iter().filter(fits).collect();
        let foot = 30.0;
        let area = ScrollArea::vertical().id_salt("keys").auto_shrink(false);
        area.max_height(ui.available_height() - foot).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (cmd, name, _) in list {
                self.key_row(ui, *cmd, name);
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let hint = if self.settings.waiting.is_some() {
                "Press the new keys. Escape keeps the old ones, Backspace takes them away."
            } else {
                match &self.settings.said {
                    Some((said, _)) => said,
                    None => "Click a command to change its keys",
                }
            };
            ui.label(job(hint, 12.0, 420.0, p.muted));
            let back = self.settings.said.as_ref().and_then(|s| s.1.clone());
            if let Some(before) = back.filter(|_| self.settings.waiting.is_none())
                && ui.small_button("Undo").clicked()
            {
                self.config.keys = before;
                cmd::set_keys(&self.config.keys);
                self.settings.said = None;
            }
        });
    }

    fn key_row(&mut self, ui: &mut Ui, cmd: Cmd, name: &str) {
        let p = self.palette;
        let size = vec2(ui.available_width() - 12.0, 29.0);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let waiting = self.settings.waiting == Some(cmd);
        r.widget_info(|| WidgetInfo::selected(Role::ListItem, true, waiting, name));
        if !ui.is_rect_visible(rect) {
            return;
        }
        if waiting || r.hovered() {
            let fill = if waiting { p.accent_soft } else { p.hover };
            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        }
        let color = if waiting || r.hovered() { p.text } else { p.muted };
        let y = rect.center().y;
        let title = ui.fonts_mut(|f| f.layout_job(job(name, 13.5, 420.0, color)));
        ui.painter().galley(pos2(rect.left() + 10.0, y - title.size().y / 2.0), title, color);
        let mut right = rect.right() - 8.0;
        let usual = cmd::usual_keys(cmd);
        if self.config.keys.contains_key(&cmd.id()) && !waiting {
            // Shows that this was changed, and changes it back.
            let at = Rect::from_center_size(pos2(right - 9.0, y), vec2(20.0, 20.0));
            let tip = match usual {
                Some(k) => format!("Back to {}", cmd::parts(k).join("+")),
                None => "Without keys, as usual".to_owned(),
            };
            let back = ui.interact(at, r.id.with("back"), Sense::click()).on_hover_text(tip);
            back.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Reset {name}")));
            let color = if back.hovered() { p.text } else { p.faint };
            let glyph = icon::ARROW_COUNTER_CLOCKWISE;
            ui.painter().text(at.center(), Align2::CENTER_CENTER, glyph, theme::icons(13.0), color);
            if back.clicked() {
                self.settings.said = None;
                return self.assign(cmd, usual);
            }
            right -= 26.0;
        }
        match cmd::keys(cmd) {
            _ if waiting => {
                let text = ui.fonts_mut(|f| f.layout_job(job("Press keys", 12.5, 500.0, p.accent)));
                ui.painter().galley(
                    pos2(right - text.size().x, y - text.size().y / 2.0),
                    text,
                    p.accent,
                );
            }
            Some(keys) => {
                caps(ui, &p, &cmd::parts(keys), right, y, color);
            }
            None if r.hovered() => {
                let text = ui.fonts_mut(|f| f.layout_job(job("Add keys", 12.5, 420.0, p.faint)));
                ui.painter().galley(
                    pos2(right - text.size().x, y - text.size().y / 2.0),
                    text,
                    p.faint,
                );
            }
            None => {}
        }
        if r.clicked() {
            self.settings.waiting = (!waiting).then_some(cmd);
            self.settings.said = None;
            ui.memory_mut(|m| m.stop_text_input());
        }
    }

    /// Takes the next keys for a command, before anything else gets them.
    fn listen(&mut self, ui: &Ui, cmd: Cmd) {
        let events = ui.input_mut(|i| {
            let typed = |e: &Event| {
                matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut)
                    || matches!(e, Event::Paste(_) | Event::PasteImage(_))
            };
            let events: Vec<Event> = i.events.iter().filter(|e| typed(e)).cloned().collect();
            i.events.retain(|e| !typed(e));
            events
        });
        for e in events {
            if let Event::Key { key, pressed: true, modifiers, .. } = e
                && modifiers.is_none()
                && matches!(key, Key::Escape | Key::Backspace | Key::Delete)
            {
                self.settings.waiting = None;
                if key != Key::Escape {
                    self.assign(cmd, None);
                }
                return;
            }
            match cmd::pressed(&e) {
                Some(Ok(keys)) => {
                    self.settings.waiting = None;
                    return self.assign(cmd, Some(keys));
                }
                Some(Err(why)) => {
                    self.settings.waiting = None;
                    self.settings.said = Some((why.to_owned(), None));
                    return;
                }
                None => {}
            }
        }
    }

    /// Gives keys to a command, and takes them from the one that had them.
    fn assign(&mut self, cmd: Cmd, keys: Shortcut) {
        let before = self.config.keys.clone();
        let other =
            COMMANDS.iter().find(|c| c.0 != cmd && keys.is_some() && cmd::keys(c.0) == keys);
        if let Some((other, name, usual)) = other {
            if usual.is_none() {
                self.config.keys.remove(&other.id());
            } else {
                self.config.keys.insert(other.id(), String::new());
            }
            let said = format!("\u{201c}{name}\u{201d} had these keys and has none now");
            self.settings.said = Some((said, Some(before)));
        }
        if keys == cmd::usual_keys(cmd) {
            self.config.keys.remove(&cmd.id());
        } else {
            let text = keys.map_or(String::new(), |k| cmd::parts(k).join("+"));
            self.config.keys.insert(cmd.id(), text);
        }
        cmd::set_keys(&self.config.keys);
    }
}
