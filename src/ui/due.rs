//! Picks the day a task is due, next to the task.

use super::job;
use super::month::{self, Marks, Month};
use crate::app::App;
use crate::buffer::{Change, Edit};
use crate::date;
use crate::moves::Text;
use crate::tasks::{self, Changes};
use crate::workspace::Page;
use chrono::{Days, Local, NaiveDate};
use eframe::egui::{
    self, Area, Button, Context, Frame, Id, Key, Label, Margin, Modifiers, Order, PointerButton,
    Rect, TextEdit, Vec2, pos2, vec2,
};
use std::ops::Range;
use std::path::{Path, PathBuf};

const WIDTH: f32 = 224.0;

/// The task whose date is being picked.
pub struct Due {
    path: PathBuf,
    /// Where its line is, and what was there when this was opened.
    line: Range<usize>,
    text: String,
    /// Where the task is on the screen.
    anchor: Rect,
    known: Option<NaiveDate>,
    /// The day that Enter picks.
    day: NaiveDate,
    month: NaiveDate,
    typed: String,
    size: Option<Vec2>,
}

impl Due {
    /// What was typed, or the day that was chosen with the arrow keys.
    fn picked(&self, today: NaiveDate) -> Option<NaiveDate> {
        if self.typed.trim().is_empty() { Some(self.day) } else { understand(&self.typed, today) }
    }
}

/// Also takes the beginning of a word that is still being written.
fn understand(typed: &str, today: NaiveDate) -> Option<NaiveDate> {
    let word = typed.trim().to_lowercase();
    let begins = |full: &str| word.len() >= 2 && full.starts_with(&word);
    let full = ["today", "tomorrow", "next week", "next month"].into_iter().find(|f| begins(f));
    date::understand(&word, today).or_else(|| date::understand(full?, today))
}

impl App {
    /// The line of a note at a position, and its text.
    pub(super) fn line_at(&self, path: &Path, at: usize) -> Option<(Range<usize>, String)> {
        let text = match self.files.get(path) {
            Some(f) => f.doc.text(),
            None => &self.vault.as_ref()?.notes.get(path)?.text,
        };
        let before = text.get(..at)?;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        Some((start..end, text[start..end].to_owned()))
    }

    /// Asks for the day a task is due.
    pub fn pick_due(&mut self, path: &Path, at: usize, anchor: Rect) {
        let Some((line, text)) = self.line_at(path, at) else { return };
        let stamps = tasks::stamps(&text);
        let known = stamps.iter().find(|s| s.when == tasks::When::Due).map(|s| s.day);
        let day = known.unwrap_or(Local::now().date_naive());
        self.due = Some(Due {
            path: path.to_owned(),
            line,
            text,
            anchor,
            known,
            day,
            month: month::first(day),
            typed: String::new(),
            size: None,
        });
        self.focus_overlay = true;
    }

    /// Changes one line of a note, whether it is open or not.
    pub fn change_line(&mut self, path: &Path, line: usize, before: &str, changes: Changes) {
        // The list of all tasks shows what is in the files, and can take changes back there.
        let listed = self.on_page(&Page::Tasks);
        if listed && !self.save_all() {
            return;
        }
        let Some((place, now)) = self.line_at(path, line) else { return };
        if now != before || place.start != line {
            return self.say("The note has changed in the meantime");
        }
        let changes: Changes =
            changes.into_iter().map(|(r, new)| (line + r.start..line + r.end, new)).collect();
        let Some(file) = self.files.get_mut(path).filter(|_| !listed) else {
            let Some(note) = self.vault.as_ref().and_then(|v| v.notes.get(path)) else { return };
            let after = tasks::apply(&note.text, &changes);
            let text = Text { path: path.to_owned(), before: note.text.clone(), after };
            self.tasks.follow_changes(path, &changes);
            return self.rewrite(vec![text], |_| String::new());
        };
        let edit = Edit::new(changes.into_iter().map(|(r, new)| Change::replace(r, new)).collect());
        let mut tabs = self.panes.iter_mut().flat_map(|p| &mut p.tabs);
        match tabs.find(|t| t.page.note() == Some(path)) {
            Some(tab) => tab.view.quiet(&mut file.doc, self.now, edit),
            None => file.doc.apply(edit, &mut vec![Default::default()], self.now),
        }
        file.touch();
    }

    pub(super) fn due(&mut self, ctx: &Context) {
        let Some(mut due) = self.due.take() else { return };
        let today = Local::now().date_naive();
        let p = self.palette;
        // A dialog that opens takes its place.
        if self.overlay.is_some() {
            return;
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            self.focus_editor = true;
            return;
        }
        let mut done: Option<Option<NaiveDate>> = None;
        if due.typed.is_empty() {
            for (k, days) in [
                (Key::ArrowLeft, -1),
                (Key::ArrowRight, 1),
                (Key::ArrowUp, -7),
                (Key::ArrowDown, 7),
            ] {
                if key(k) {
                    due.day += chrono::Duration::days(days);
                    due.month = month::first(due.day);
                }
            }
        }
        if key(Key::Enter) {
            done = due.picked(today).map(Some);
        }

        self.find_days();
        self.find_tasks();
        let screen = ctx.content_rect().shrink(8.0);
        let size = due.size.unwrap_or(vec2(WIDTH, 0.0));
        let below = due.anchor.bottom() + 6.0 + size.y <= screen.bottom();
        let y = match due.size {
            None => screen.top(),
            _ if below => due.anchor.bottom() + 6.0,
            _ => (due.anchor.top() - 6.0 - size.y).max(screen.top()),
        };
        let x = (due.anchor.left() - 10.0).min(screen.right() - size.x).max(screen.left());
        let area = Area::new(Id::unique("due"))
            .order(Order::Foreground)
            .fixed_pos(pos2(x, y).round())
            .constrain(false)
            .fade_in(false);
        let area = area.show(ctx, |ui| {
            if due.size.is_none() {
                ui.set_opacity(0.0);
            }
            let frame = Frame::popup(ui.style()).corner_radius(12).inner_margin(12);
            frame.show(ui, |ui| {
                ui.set_width(WIDTH);
                let hint = job("friday, 5 jan, in 2 weeks", 13.0, 400.0, p.faint);
                let field = TextEdit::singleline(&mut due.typed)
                    .hint_text(hint)
                    .margin(Margin::symmetric(9, 7))
                    .desired_width(f32::INFINITY);
                let r = ui.add(field);
                if std::mem::take(&mut self.focus_overlay) {
                    r.request_focus();
                }
                if r.changed()
                    && let Some(day) = understand(&due.typed, today)
                {
                    due.day = day;
                    due.month = month::first(day);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let week = date::understand("next week", today).unwrap_or(today);
                    for (name, day) in
                        [("Today", today), ("Tomorrow", today + Days::new(1)), ("Monday", week)]
                    {
                        let text = job(name, 12.0, 480.0, p.muted);
                        if ui.add(Button::new(text)).clicked() {
                            done = Some(Some(day));
                        }
                    }
                });
                ui.add_space(4.0);
                let picked = due.picked(today);
                let look = Month { palette: &p, today, chosen: picked };
                let marks = |day| Marks {
                    note: self.days.notes.contains_key(&day),
                    tasks: self.tasks.days.contains(&day),
                };
                if let Some(f) = look.show(ui, &mut due.month, marks)
                    && f.response.clicked()
                {
                    done = Some(Some(f.day));
                }
                ui.horizontal(|ui| {
                    let (text, color) = match picked {
                        Some(day) => (date::format(&date::noon(day), "ddd, D MMM YYYY"), p.muted),
                        None => ("This is not a day".to_owned(), p.red),
                    };
                    ui.add_space(6.0);
                    ui.add(Label::new(job(&text, 11.5, 450.0, color)).selectable(false));
                    if due.known.is_some() {
                        let layout = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(layout, |ui| {
                            let text = job("Remove", 11.5, 500.0, p.muted);
                            let button = Button::new(text).frame_when_inactive(false);
                            if ui.add(button).clicked() {
                                done = Some(None);
                            }
                        });
                    }
                });
            });
        });
        let rect = area.response.rect;
        let known = due.size == Some(rect.size());
        due.size = Some(rect.size());
        if !known {
            ctx.request_repaint();
        }
        let outside = ctx.input(|i| {
            let pressed = [PointerButton::Primary, PointerButton::Secondary];
            let at = i.pointer.interact_pos().filter(|p| !rect.contains(*p));
            at.is_some() && pressed.iter().any(|b| i.pointer.button_pressed(*b))
        });
        if let Some(day) = done {
            if let Some(change) = tasks::set_due(&due.text, day) {
                self.change_line(&due.path, due.line.start, &due.text, vec![change]);
            }
            self.focus_editor = true;
        } else if known && outside {
            // Whatever was clicked gets the attention.
        } else {
            self.due = Some(due);
        }
    }
}
