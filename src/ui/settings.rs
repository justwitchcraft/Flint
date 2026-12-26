//! The settings, in parts that are chosen on the left.

use super::job;
use crate::app::App;
use crate::cmd::{self, COMMANDS, Cmd, Shortcut, also, shortcut_text};
use crate::edit::{Env, Inner, Look, Output};
use crate::fit::{GUESS, Query};
use crate::fonts;
use crate::theme::{self, Palette, Tone};
use crate::vault::Vault;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, Key, Layout, Margin, Modifiers, Popup,
    PopupCloseBehavior, Rect, RectAlign, Response, Role, ScrollArea, Sense, Slider, Stroke,
    TextEdit, Ui, UiBuilder, WidgetInfo, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

const HEIGHT: f32 = 470.0;

/// Shows what the settings do to a note. The accents tell whether a font has letters with them,
/// and the end of the code whether similar ones can be told apart.
const SAMPLE: &str = "\
## A walk in the garden

The quick **brown** fox jumps over the *lazy* dog and takes a train from Łódź to São Paulo. \
It is 2026-12-26, 09:41.

```rust
let notes = [\"plain\", \"files\"]; // 0O 1lI
```
";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Look,
    Text,
    Writing,
    Notes,
    Tasks,
    Sync,
    Keys,
    About,
}

const PARTS: [(Part, &str, &str); 8] = [
    (Part::Look, icon::PAINT_BRUSH, "Appearance"),
    (Part::Text, icon::TEXT_AA, "Text"),
    (Part::Writing, icon::PENCIL_LINE, "Writing"),
    (Part::Notes, icon::FOLDER_SIMPLE, "Notes and folders"),
    (Part::Tasks, icon::CHECK_SQUARE, "Tasks and days"),
    (Part::Sync, icon::CLOUD, "Sync"),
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
    fonts: FontList,
    /// When dictionaries were looked for.
    pub(super) looked: Option<Instant>,
    sample: Option<Box<Inner>>,
}

/// The list of fonts that is open, if there is one.
#[derive(Default)]
struct FontList {
    query: String,
    /// What was chosen when it was opened.
    before: Option<String>,
    /// The chosen font was not seen yet.
    scroll: bool,
}

/// A line with a name, what it is about and something to change it with.
pub(super) fn setting(
    ui: &mut Ui,
    p: &Palette,
    name: &str,
    about: &str,
    control: impl FnOnce(&mut Ui),
) {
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
    let mut inner = ui.new_child(UiBuilder::new().max_rect(room).layout(layout));
    control(&mut inner);
    let more = inner.min_rect().bottom() - rect.bottom();
    ui.add_space(12.0 + more.max(0.0));
}

/// Something that is either on or off.
pub(super) fn switch(ui: &mut Ui, p: &Palette, on: &mut bool, name: &str) -> Response {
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
pub(super) fn choice<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, all: &[(T, &str)]) -> bool {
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
        // All values are equally wide, so they end where everything else does.
        ui.spacing_mut().interact_size.x = 54.0;
        ui.add(slider);
    });
}

/// Draws keys one after another and ends at `right`. Returns where they begin.
fn caps(ui: &Ui, p: &Palette, keys: &[String], right: f32, y: f32, color: Color32) -> f32 {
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
        let look = |c: &crate::config::Config| {
            (c.dark, c.tone, c.accent, c.opacity, c.zoom, c.fonts(), c.spacing)
        };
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
                    Part::Text => self.text_part(ui),
                    Part::Writing => self.writing_part(ui),
                    Part::Notes => self.notes_part(ui),
                    Part::Tasks => self.tasks_part(ui),
                    Part::Sync => self.sync_part(ui),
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
        setting(ui, &p, "Page color", "", |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let pure = if p.dark { "Black" } else { "White" };
            let all = [Tone::Neutral, Tone::Warm, Tone::Cool, Tone::Pure];
            for (tone, name) in all.into_iter().zip(["Neutral", "Warm", "Cool", pure]).rev() {
                let on = c.tone == tone;
                let (rect, r) = ui.allocate_exact_size(vec2(38.0, 26.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
                let look = Palette::new(c.dark, c.accent, 1.0, tone);
                let edge = match () {
                    _ if on => Stroke::new(1.5, p.accent),
                    _ if r.hovered() => Stroke::new(1.5, p.faint),
                    _ => Stroke::new(1.0, p.line),
                };
                let round = CornerRadius::same(7);
                ui.painter().rect(rect, round, look.page, edge, egui::StrokeKind::Inside);
                let font = theme::text(12.5, 550.0, false, look.text).font_id;
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Aa", font, look.text);
                if r.on_hover_text(name).clicked() {
                    c.tone = tone;
                }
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
        // Windows has nothing like it for windows such as this one.
        if !cfg!(windows) {
            let about = "Blurs what is behind the window, if your desktop supports it";
            setting(ui, &p, "Background blur", about, |ui| {
                ui.add_enabled_ui(c.opacity < 1.0, |ui| {
                    switch(ui, &p, &mut c.blur, "Background blur")
                        .on_disabled_hover_text("Lower the window opacity first");
                });
            });
        }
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
    }

    fn text_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        self.sample(ui);
        ui.add_space(18.0);
        setting(ui, &p, "Font", "For everything in notes but code", |ui| self.font(ui, false));
        setting(ui, &p, "Font for code", "", |ui| self.font(ui, true));
        let c = &mut self.config;
        setting(ui, &p, "Size", "", |ui| {
            slider(ui, Slider::new(&mut c.font_size, 12.0..=24.0).step_by(0.5).fixed_decimals(1));
        });
        setting(ui, &p, "Line spacing", "", |ui| {
            slider(ui, Slider::new(&mut c.spacing, 1.3..=2.1).step_by(0.05).fixed_decimals(2));
        });
        setting(ui, &p, "Line width", "Shorter lines are easier to read", |ui| {
            slider(ui, Slider::new(&mut c.line_width, 480.0..=1200.0).step_by(20.0));
        });
    }

    /// A piece of a note. Its height stays the same, so nothing moves while a slider is dragged.
    fn sample(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 196.0), Sense::hover());
        let edge = Stroke::new(1.0, p.line);
        ui.painter().rect(rect, CornerRadius::same(10), p.page, edge, egui::StrokeKind::Inside);
        let area = rect.shrink2(vec2(18.0, 8.0));
        let ticking = self.ticking();
        let none = Vault::default();
        let mut env = Env {
            vault: &none,
            images: &mut self.images,
            palette: &p,
            size: self.config.font_size,
            line_width: area.width(),
            note: Path::new(""),
            look: Look::Read,
            revision: 0,
            notes: 0,
            depth: 0,
            ticking,
            spelling: None,
        };
        let id = egui::Id::unique("sample");
        let inner = self.settings.sample.get_or_insert_with(|| Inner::loose(id, SAMPLE).into());
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        let clip = rect.shrink(1.0).intersect(ui.clip_rect());
        ui.set_clip_rect(clip);
        inner.show(&mut ui, area, clip, &mut env, &mut Output::default());
    }

    /// A button with the name of a font that opens a list of them.
    fn font(&mut self, ui: &mut Ui, code: bool) {
        let p = self.palette;
        let usual = if code { fonts::CODE } else { fonts::TEXT };
        let now = if code { &self.config.code_font } else { &self.config.text_font };
        let now = if now.is_empty() { usual.to_owned() } else { now.clone() };
        let (rect, r) = ui.allocate_exact_size(vec2(212.0, 28.0), Sense::click());
        let what = if code { "Font for code" } else { "Font" };
        r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{what}: {now}")));
        let popup = Popup::from_toggle_button_response(&r);
        let open = popup.is_open();
        let fill = if open || r.hovered() { p.hover } else { p.inset };
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        let caret = pos2(rect.right() - 10.0, rect.center().y);
        ui.painter().text(
            caret,
            Align2::RIGHT_CENTER,
            icon::CARET_DOWN,
            theme::icons(12.0),
            p.faint,
        );
        let mut name = LayoutJob::default();
        let mut format = theme::prose(&p, 13.5, 450.0, false, p.text);
        if code {
            format = theme::mono(12.5, p.text);
        }
        format.line_height = None;
        name.append(&now, 0.0, format);
        name.wrap = TextWrapping::truncate_at_width(rect.width() - 40.0);
        let name = ui.fonts_mut(|f| f.layout_job(name));
        let at = pos2(rect.left() + 10.0, rect.center().y - name.size().y / 2.0);
        ui.painter().galley(at, name, p.text);
        let fresh = r.clicked() && !open;
        if fresh {
            self.settings.fonts =
                FontList { before: Some(now.clone()), scroll: true, ..FontList::default() };
        }
        let popup = popup.close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let popup = popup.align(RectAlign::BOTTOM_END).width(250.0);
        let chosen = popup.show(|ui| self.font_list(ui, code, usual, &now, fresh));
        if let Some(name) = chosen.and_then(|c| c.inner) {
            let name = if name == usual { String::new() } else { name };
            *(if code { &mut self.config.code_font } else { &mut self.config.text_font }) = name;
        }
    }

    /// Returns the font that was chosen.
    fn font_list(
        &mut self,
        ui: &mut Ui,
        code: bool,
        usual: &str,
        now: &str,
        fresh: bool,
    ) -> Option<String> {
        let p = self.palette;
        ui.set_width(250.0);
        let mut all = vec![(usual, "usual")];
        if !code {
            all.push((fonts::SERIF, "with serifs"));
        }
        let found = fonts::installed(ui.ctx());
        let installed = found.unwrap_or_default().iter().filter(|f| f.mono || !code);
        all.extend(installed.map(|f| (f.name.as_str(), "")));
        if all.iter().all(|f| f.0 != now) && found.is_some() {
            all.insert(0, (now, "not installed"));
        }
        let field = TextEdit::singleline(&mut self.settings.fonts.query)
            .hint_text("Find a font")
            .margin(Margin::symmetric(8, 6))
            .desired_width(f32::INFINITY);
        // The arrow keys try one font after another.
        let (mut step, mut chosen) = (0, None);
        ui.input_mut(|i| {
            step += i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize;
            step -= i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
        });
        let field = ui.add(field);
        if fresh {
            field.request_focus();
        }
        let typed = self.settings.fonts.query.trim().to_lowercase();
        all.retain(|(name, _)| name.to_lowercase().contains(&typed));
        let at = all.iter().position(|f| f.0 == now);
        if field.changed() && !typed.is_empty() && at.is_none() {
            chosen = all.first().map(|f| f.0.to_owned());
        }
        if step != 0 && !all.is_empty() {
            let last = all.len() as isize - 1;
            let to = at.map_or(0, |at| (at as isize + step).clamp(0, last));
            chosen = Some(all[to as usize].0.to_owned());
        }
        ui.add_space(4.0);
        // More fonts may be found while the list is open already.
        let area = ScrollArea::vertical().id_salt("fonts").max_height(230.0);
        let area = area.min_scrolled_height(230.0);
        area.auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (name, note) in &all {
                let r = self.row(ui, "", name, 0.0, *name == now);
                if !note.is_empty() {
                    let at = pos2(r.rect.right() - 8.0, r.rect.center().y);
                    let font = theme::text(11.5, 400.0, false, p.faint).font_id;
                    ui.painter().text(at, Align2::RIGHT_CENTER, note, font, p.faint);
                }
                if r.clicked() {
                    chosen = Some((*name).to_owned());
                }
                if *name == now && std::mem::take(&mut self.settings.fonts.scroll) {
                    r.scroll_to_me(Some(Align::Center));
                }
            }
            let none = if found.is_none() { "Looking for fonts\u{2026}" } else { "Nothing found" };
            if all.is_empty() || found.is_none() {
                ui.label(job(none, 12.5, 420.0, p.faint));
            }
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            chosen = self.settings.fonts.before.take();
        }
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            ui.close();
        }
        self.settings.fonts.scroll |= chosen.is_some();
        chosen
    }

    fn writing_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let c = &mut self.config;
        let about = &cmd::shown("Ctrl+E switches between reading and writing in any tab");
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
        self.spelling_part(ui);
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
        let kept = "Notes are files in your folder. Flint never writes to .obsidian, and it only \
                    connects to a server of your own, if you set one up under Sync. Links open in \
                    your browser.";
        say(ui, "Your notes", kept);
        if let Some(path) = &self.paths.config {
            say(ui, "These settings", &path.to_string_lossy());
        }
        let thanks = "The Inter, Lora and KaTeX typefaces, Phosphor icons, and Twemoji, \u{a9} Twitter, \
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
                Some(k) => format!("Back to {}", cmd::shown(&cmd::parts(k).join("+"))),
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
                caps(
                    ui,
                    &p,
                    &cmd::parts(keys).into_iter().map(cmd::shown).collect::<Vec<_>>(),
                    right,
                    y,
                    color,
                );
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
