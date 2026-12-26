//! Older versions of a note, and the trash.

use super::job;
use crate::app::{App, Overlay};
use crate::history::{self, Kind, Line, Version};
use crate::moves::Change;
use crate::theme::{self, Palette};
use crate::vault::{is_note, name, stem};
use chrono::{DateTime, Local, Utc};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Frame, Key, Label, Layout, Margin, Modifiers,
    RichText, ScrollArea, Sense, Ui, text::LayoutJob, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// How many files of a deleted folder are listed.
const MOST_NAMES: usize = 300;

/// Something in the trash.
struct Thrown {
    /// Its path in the vault now, and the one it had before, if that is known.
    kept: PathBuf,
    path: Option<PathBuf>,
    time: Option<DateTime<Utc>>,
}

/// What the dialogs for older versions and the trash show.
#[derive(Default)]
pub struct Past {
    versions: Vec<Version>,
    thrown: Vec<Thrown>,
    chosen: usize,
    /// Shows the whole text instead of what changed.
    whole: bool,
    /// The text of the chosen entry, and how the note differs from it.
    text: String,
    lines: Vec<Line>,
    /// What the text and the lines belong to.
    key: Option<(usize, u64)>,
    /// Deleting for good was asked for once and waits to be confirmed.
    sure: bool,
}

impl App {
    /// Keeps the text of a note that is about to be replaced.
    pub fn keep_version(&self, path: &Path, text: &str, time: DateTime<Utc>, always: bool) {
        if let Some(state) = self.state_dir().filter(|_| self.config.history) {
            // Notes matter more than their history, so this must not get in the way of saving.
            let _ = history::keep(&state, path, text, time, always);
        }
    }

    pub fn open_past(&mut self, overlay: &Overlay) {
        self.past = Past::default();
        let Some(state) = self.state_dir() else { return };
        match overlay {
            Overlay::History(path) => {
                self.save(path);
                self.past.versions = history::versions(&state, path);
            }
            _ => self.past.thrown = self.read_trash(),
        }
    }

    fn read_trash(&self) -> Vec<Thrown> {
        let Some(vault) = &self.vault else { return Vec::new() };
        let entries = std::fs::read_dir(vault.abs(Path::new(".trash"))).into_iter().flatten();
        let thrown = |entry: std::fs::DirEntry| {
            let kept = Path::new(".trash").join(entry.file_name());
            let known = self.trashed.iter().rev().find(|t| t.0 == kept);
            Thrown { path: known.map(|t| t.1.clone()), time: known.map(|t| t.2), kept }
        };
        let mut all: Vec<Thrown> = entries.filter_map(Result::ok).map(thrown).collect();
        all.sort_by_key(|t| (std::cmp::Reverse(t.time), t.kept.clone()));
        all
    }

    /// A list at the left, and details about the chosen entry next to it.
    pub(super) fn past(&mut self, ui: &mut Ui, overlay: &Overlay) {
        let p = self.palette;
        let trash = *overlay == Overlay::Trash;
        let n = if trash { self.past.thrown.len() } else { self.past.versions.len() };
        let title = match overlay {
            Overlay::History(path) => format!("Older versions of \"{}\"", stem(path)),
            _ => "Trash".to_owned(),
        };
        ui.horizontal(|ui| {
            ui.label(job(&title, 16.0, 650.0, p.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.icon_button(ui, icon::X, "Close", false).clicked() {
                    self.overlay = None;
                }
                if trash && n > 0 {
                    self.empty_trash_button(ui);
                }
            });
        });
        ui.add_space(10.0);
        if n == 0 {
            let text = match trash {
                true => "Nothing here. Notes and files you delete can be found here again.",
                false if !self.config.history => {
                    "No versions are kept, because this is turned off in the settings."
                }
                false => {
                    "Nothing yet. While you write, Flint keeps a version every few minutes, \
                     and whenever something else changes the note."
                }
            };
            ui.add(Label::new(RichText::new(text).color(p.faint)).wrap());
            return;
        }
        let step = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (down, up) = (step(Key::ArrowDown), step(Key::ArrowUp));
        if down || up {
            let next = self.past.chosen + usize::from(down);
            self.choose(next.saturating_sub(usize::from(up)).min(n - 1));
        }
        self.past.chosen = self.past.chosen.min(n - 1);
        let height = (ui.ctx().content_rect().height() - 260.0).clamp(160.0, 520.0);
        ui.horizontal_top(|ui| {
            let list = vec2((ui.available_width() * 0.27).clamp(130.0, 230.0), height);
            ui.allocate_ui_with_layout(list, Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(list);
                self.past_list(ui, trash, down || up);
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                self.past_details(ui, overlay, height);
            });
        });
    }

    fn choose(&mut self, i: usize) {
        if self.past.chosen != i {
            self.past.chosen = i;
            self.past.sure = false;
        }
    }

    fn past_list(&mut self, ui: &mut Ui, trash: bool, follow: bool) {
        let now = Local::now();
        let mut chosen = None;
        ScrollArea::vertical().id_salt("past list").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let n = if trash { self.past.thrown.len() } else { self.past.versions.len() };
            for i in 0..n {
                let (label, detail) = match trash {
                    true => {
                        let t = &self.past.thrown[i];
                        let was = t.path.as_ref().unwrap_or(&t.kept);
                        let label = if is_note(was) { stem(was) } else { name(was) };
                        (label, t.time.map(|t| history::when(t, now)).unwrap_or_default())
                    }
                    false => (history::when(self.past.versions[i].time, now), String::new()),
                };
                let on = self.past.chosen == i;
                let r = ui.push_id(i, |ui| self.row(ui, "", &label, 0.0, on)).inner;
                let r = if detail.is_empty() { r } else { r.on_hover_text(detail) };
                if on && follow {
                    r.scroll_to_me(None);
                }
                if r.clicked() {
                    chosen = Some(i);
                }
            }
        });
        if let Some(i) = chosen {
            self.choose(i);
        }
    }

    /// Reads the chosen entry and compares it with the note as it is now.
    fn look_back(&mut self, overlay: &Overlay) {
        let now = match overlay {
            Overlay::History(path) => {
                let note = self.vault.as_ref().and_then(|v| v.notes.get(path));
                note.map(|n| n.text.clone())
            }
            _ => None,
        };
        let key = (self.past.chosen, crate::common::mix(&now));
        if self.past.key == Some(key) {
            return;
        }
        let file = match overlay {
            Overlay::History(_) => Some(self.past.versions[self.past.chosen].file.clone()),
            _ => self.vault.as_ref().map(|v| v.abs(&self.past.thrown[self.past.chosen].kept)),
        };
        self.past.text = match &file {
            Some(dir) if dir.is_dir() => contents(dir),
            Some(file) => std::fs::read_to_string(file).unwrap_or_default(),
            None => String::new(),
        };
        self.past.lines =
            now.map(|now| history::compare(&self.past.text, &now)).unwrap_or_default();
        self.past.key = Some(key);
    }

    fn past_details(&mut self, ui: &mut Ui, overlay: &Overlay, height: f32) {
        self.look_back(overlay);
        let p = self.palette;
        let trash = *overlay == Overlay::Trash;
        let whole = self.past.whole || trash;
        let tight = !trash && ui.available_width() < 480.0;
        let frame =
            Frame::new().fill(p.inset).corner_radius(8).inner_margin(Margin::symmetric(14, 10));
        frame.show(ui, |ui| {
            // The buttons below need two rows if there is little room.
            let size = vec2(ui.available_width(), height - if tight { 96.0 } else { 62.0 });
            ui.set_min_size(size);
            let area = ScrollArea::vertical().id_salt(("past", self.past.chosen, whole));
            area.max_height(size.y).auto_shrink(false).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                if whole {
                    let text = match self.past.text.as_str() {
                        "" => "There is no text to show",
                        text => text,
                    };
                    let text = RichText::new(text).monospace().size(12.5).color(p.muted);
                    ui.add(Label::new(text).wrap());
                } else if self.past.lines.is_empty() {
                    ui.label(RichText::new("The note is the same now").color(p.faint));
                } else {
                    changes(ui, &p, &self.past.lines);
                }
            });
        });
        ui.add_space(8.0);
        let views = |app: &mut Self, ui: &mut Ui| {
            ui.selectable_value(&mut app.past.whole, false, "Changes since then");
            ui.selectable_value(&mut app.past.whole, true, "Whole text");
        };
        if tight {
            ui.horizontal(|ui| views(self, ui));
        }
        ui.horizontal(|ui| {
            let main = |text: &str| {
                let text = RichText::new(text).color(p.page);
                Button::new(text).fill(p.accent).min_size(vec2(0.0, 30.0))
            };
            match overlay {
                Overlay::History(path) => {
                    if ui.add(main("Restore this version")).clicked() {
                        self.restore_version(path);
                    }
                    if ui.add(Button::new("Copy its text").min_size(vec2(0.0, 30.0))).clicked() {
                        ui.copy_text(self.past.text.clone());
                        self.say("Copied");
                    }
                    if !tight {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let size = vec2(210.0, ui.available_height());
                            let row = Layout::left_to_right(Align::Center);
                            ui.allocate_ui_with_layout(size, row, |ui| views(self, ui));
                        });
                    }
                }
                _ => {
                    let i = self.past.chosen;
                    if ui.add(main("Put back")).clicked() {
                        self.put_back(i);
                        return;
                    }
                    let text = if self.past.sure { "Really delete it?" } else { "Delete for good" };
                    let text =
                        RichText::new(text).color(if self.past.sure { p.red } else { p.text });
                    if ui.add(Button::new(text).min_size(vec2(0.0, 30.0))).clicked() {
                        if self.past.sure {
                            self.delete_for_good(&[i]);
                            return;
                        }
                        self.past.sure = true;
                    }
                    let from = self.past.thrown.get(i).and_then(|t| t.path.as_ref()?.parent());
                    if let Some(dir) = from {
                        let dir = crate::vault::slashed(dir);
                        let text = if dir.is_empty() { "the top of the vault" } else { &dir };
                        let text = RichText::new(format!("From {text}")).size(12.5).color(p.faint);
                        ui.add_space(6.0);
                        ui.add(Label::new(text).truncate());
                    }
                }
            }
        });
    }

    /// Replaces the text of a note with the chosen version. This can be undone like any edit.
    fn restore_version(&mut self, path: &Path) {
        let text = self.past.text.clone();
        if !self.open_note(path, crate::workspace::To::Reuse) {
            return;
        }
        let now = self.now;
        if let Some((_, file)) = self.front() {
            file.doc.replace(&text, now);
            file.touch();
        }
        // What is there now can be found among the versions as well.
        let current = self.vault.as_ref().and_then(|v| v.notes.get(path)).map(|n| n.text.clone());
        if let Some(current) = current {
            self.keep_version(path, &current, Utc::now(), true);
        }
        self.save(path);
        self.overlay = None;
        self.say(crate::cmd::shown("Restored. Ctrl+Z brings back the text from before"));
    }

    /// Moves something from the trash to where it was, or else to the top of the vault.
    fn put_back(&mut self, i: usize) {
        let Some(thrown) = self.past.thrown.get(i) else { return };
        let Some(vault) = self.vault.as_mut() else { return };
        let kept = thrown.kept.clone();
        let was = thrown.path.clone().unwrap_or_else(|| PathBuf::from(name(&kept)));
        // Something else may have this name by now.
        let other = |i: usize| match (i, was.extension().filter(|_| !vault.abs(&kept).is_dir())) {
            (0, _) => was.clone(),
            (_, Some(ext)) => {
                was.with_file_name(format!("{} {i}.{}", stem(&was), ext.to_string_lossy()))
            }
            (_, None) => was.with_file_name(format!("{} {i}", name(&was))),
        };
        let Some(path) = (0..).map(other).find(|p| !vault.abs(p).exists()) else { return };
        let result = vault.undo(&Change::Trash { path: path.clone(), kept: kept.clone() });
        self.revision += 1;
        if self.check("Could not put it back", result).is_some() {
            // It is no longer there to be taken back a second time.
            self.changes.retain(|c| !matches!(c, Change::Trash { kept: k, .. } if *k == kept));
            self.trashed.retain(|t| t.0 != kept);
            self.write_session();
            self.past = Past { thrown: self.read_trash(), ..Past::default() };
            self.say(format!("Put back to {}", path.with_extension("").display()));
            if self.past.thrown.is_empty() {
                self.overlay = None;
            }
            self.open_note(&path, crate::workspace::To::NewTab);
        }
    }

    fn delete_for_good(&mut self, which: &[usize]) {
        let Some(vault) = &self.vault else { return };
        let state = self.state_dir();
        let mut failed = None;
        for t in which.iter().filter_map(|i| self.past.thrown.get(*i)) {
            let path = vault.abs(&t.kept);
            let dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            let gone =
                if dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            if let Err(e) = gone {
                failed = Some(e);
                continue;
            }
            // Older versions would be a surprise after this, unless the name is in use again.
            let unused = t.path.as_ref().filter(|p| !vault.abs(p).exists());
            if let (Some(p), Some(state)) = (unused, &state) {
                let _ = history::forget(state, p);
            }
            let kept = &t.kept;
            self.changes.retain(|c| !matches!(c, Change::Trash { kept: k, .. } if k == kept));
            self.trashed.retain(|k| k.0 != *kept);
        }
        if let Some(e) = failed {
            self.say(format!("Could not delete everything: {e}"));
        }
        self.remember();
        self.past = Past { thrown: self.read_trash(), ..Past::default() };
    }

    fn empty_trash_button(&mut self, ui: &mut Ui) {
        let id = egui::Id::unique("empty trash");
        let sure = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let (text, color) = match sure {
            true => ("Really delete everything?", self.palette.red),
            false => ("Empty the trash", self.palette.muted),
        };
        let r = ui.add(Button::new(RichText::new(text).color(color)).frame_when_inactive(false));
        if r.clicked() && sure {
            let all: Vec<usize> = (0..self.past.thrown.len()).collect();
            self.delete_for_good(&all);
        }
        // The question goes away with the pointer.
        let ask = r.hovered() && (sure || r.clicked()) && !(sure && r.clicked());
        ui.data_mut(|d| d.insert_temp(id, ask));
    }
}

/// Names of what is in a folder, one in each line.
fn contents(dir: &Path) -> String {
    let files = walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_map(Result::ok);
    let files = files.filter(|f| f.file_type().is_file());
    let mut names: Vec<String> = files
        .filter_map(|f| Some(crate::vault::slashed(f.path().strip_prefix(dir).ok()?).into_owned()))
        .collect();
    let rest = names.len().saturating_sub(MOST_NAMES);
    names.truncate(MOST_NAMES);
    match (names.is_empty(), rest) {
        (true, _) => "This folder is empty".to_owned(),
        (_, 0) => names.join("\n"),
        _ => format!("{}\nand {rest} more", names.join("\n")),
    }
}

/// Shows removed and added lines like a printed proof. Signs tell them apart without color.
fn changes(ui: &mut Ui, p: &Palette, lines: &[Line]) {
    let format = |color: Color32| {
        let mut f = theme::text(13.5, 400.0, false, color);
        f.line_height = Some(20.0);
        f
    };
    for line in lines {
        if line.kind == Kind::Gap {
            ui.add_space(6.0);
            ui.label(RichText::new(icon::DOTS_THREE).font(theme::icons(16.0)).color(p.faint));
            ui.add_space(6.0);
            continue;
        }
        let (sign, color, fill) = match line.kind {
            Kind::Removed => ("\u{2212}", p.red, p.red.gamma_multiply(0.08)),
            Kind::Added => ("+", p.green, p.green.gamma_multiply(0.08)),
            _ => ("", p.muted, Color32::TRANSPARENT),
        };
        let mut job = LayoutJob::default();
        for (changed, text) in &line.parts {
            let mut f = format(if line.kind == Kind::Same { p.muted } else { p.text });
            if *changed {
                f.background = color.gamma_multiply(0.28);
            }
            theme::append(&mut job, text, 0.0, f);
        }
        if line.parts.is_empty() {
            job.append(" ", 0.0, format(color));
        }
        Frame::new().fill(fill).inner_margin(Margin::symmetric(6, 0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) = ui.allocate_exact_size(vec2(16.0, 20.0), Sense::hover());
                let font = FontId::proportional(13.5);
                ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, sign, font, color);
                job.wrap.max_width = ui.available_width();
                ui.add(Label::new(job).wrap());
            });
        });
    }
}
