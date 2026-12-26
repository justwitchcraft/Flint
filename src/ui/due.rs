//! Picks the day a task is due and how often it comes back, next to the task.

use super::job;
use super::month::{self, Marks, Month};
use crate::app::App;
use crate::buffer::{Change, Edit};
use crate::date;
use crate::edit::Asked;
use crate::moves::Text;
use crate::props;
use crate::repeat::{COMMON, Rule};
use crate::tasks::{self, Changes};
use crate::theme::{self, Palette};
use crate::workspace::Page;
use chrono::{Days, Local, NaiveDate};
use eframe::egui::{
    self, Area, Button, Context, Frame, Id, Key, Label, Margin, Modifiers, Order, PointerButton,
    Rect, RichText, TextEdit, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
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
    /// Where the day is written, if this is not about a task but about a property.
    property: Option<Range<usize>>,
    /// How often it comes back now.
    rule: Option<String>,
    /// Shows rules instead of days, with this one chosen.
    rules: Option<usize>,
    size: Option<Vec2>,
}

/// What was picked. Nothing removes what is there.
enum Answer {
    Day(Option<NaiveDate>),
    Rule(Option<String>),
}

impl Due {
    /// The rules to choose from. The first one is for tasks that do not come back.
    fn choices(&self) -> Vec<Option<String>> {
        let common = COMMON.iter().map(|c| Some((*c).to_owned()));
        let own = self.rule.clone().filter(|r| !COMMON.contains(&r.as_str()));
        std::iter::once(None).chain(own.map(Some)).chain(common).collect()
    }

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

    /// Whether a position is in the properties of a note.
    fn in_properties(&self, path: &Path, at: usize) -> bool {
        let text = match self.files.get(path) {
            Some(f) => f.doc.text(),
            None => self.vault.as_ref().and_then(|v| v.notes.get(path)).map_or("", |n| &n.text),
        };
        at < crate::md::front_matter(text).1
    }

    /// Asks for the day a task is due, or for the one in a property.
    pub fn pick_due(&mut self, asked: &Asked) {
        let Some((line, text)) = self.line_at(&asked.path, asked.at) else { return };
        let stamps = tasks::stamps(&text);
        let mut known = stamps.iter().find(|s| s.when == tasks::When::Due).map(|s| s.day);
        let mut property = None;
        if self.in_properties(&asked.path, line.start) {
            let found = props::day_at(&text, asked.at - line.start);
            // A property that says something else already is left alone.
            if found.is_none() && !props::is_empty(&text) {
                return;
            }
            known = found.as_ref().map(|f| f.1);
            property = Some(found.map_or(text.len()..text.len(), |f| f.0));
        }
        let day = known.unwrap_or(Local::now().date_naive());
        let rule = tasks::rule_text(&text).map(str::to_lowercase);
        let mut due = Due {
            path: asked.path.clone(),
            line,
            text,
            anchor: asked.rect,
            known,
            day,
            month: month::first(day),
            typed: String::new(),
            property,
            rule,
            rules: None,
            size: None,
        };
        if asked.rule {
            due.rules = due.choices().iter().position(|c| *c == due.rule);
        }
        self.due = Some(due);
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
        let choices = due.choices();
        let mut done: Option<Answer> = None;
        if !due.typed.is_empty() {
            due.rules = None;
        } else if let Some(at) = &mut due.rules {
            let n = choices.len();
            if key(Key::ArrowDown) {
                *at = (*at + 1) % n;
            }
            if key(Key::ArrowUp) {
                *at = (*at + n - 1) % n;
            }
        } else {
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
        let typed = due.typed.trim().to_lowercase();
        let rule = Rule::read(&typed).filter(|_| due.property.is_none());
        if key(Key::Enter) {
            done = match due.rules {
                Some(at) => choices.get(at).cloned().map(Answer::Rule),
                None if rule.is_some() => Some(Answer::Rule(Some(typed.clone()))),
                None => due.picked(today).map(|day| Answer::Day(Some(day))),
            };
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
                let hint = match due.rules {
                    Some(_) => "every 3 days, every friday",
                    None => "friday, 5 jan, in 2 weeks",
                };
                let hint = job(hint, 13.0, 400.0, p.faint);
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
                if let Some(at) = due.rules {
                    ui.add_space(6.0);
                    done = rules(ui, &p, &choices, at, due.day).map(Answer::Rule).or(done.take());
                    return;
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
                            done = Some(Answer::Day(Some(day)));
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
                    done = Some(Answer::Day(Some(f.day)));
                }
                ui.horizontal(|ui| {
                    let day = |d| date::format(&date::noon(d), "ddd, D MMM YYYY");
                    let next = rule.as_ref().and_then(|r| r.next(due.day, due.day));
                    let begins = typed.len() > 1 && "every ".starts_with(&typed);
                    let begins = begins || typed.starts_with("every ");
                    let begins = begins && due.property.is_none();
                    let (text, color) = match picked {
                        _ if next.is_some() => {
                            (next.map(|d| format!("Then on {}", day(d))), p.text)
                        }
                        // These are the words that a rule begins with.
                        _ if begins => (Some("Such as every 2 weeks on friday".into()), p.muted),
                        Some(d) => (Some(day(d)), p.muted),
                        None => (Some("This is not a day".to_owned()), p.red),
                    };
                    let text = text.unwrap_or_default();
                    ui.add_space(6.0);
                    ui.add(Label::new(job(&text, 11.5, 450.0, color)).selectable(false));
                    if due.known.is_some() && typed.is_empty() {
                        let layout = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(layout, |ui| {
                            let text = job("Remove", 11.5, 500.0, p.muted);
                            let button = Button::new(text).frame_when_inactive(false);
                            if ui.add(button).clicked() {
                                done = Some(Answer::Day(None));
                            }
                        });
                    }
                });
                if due.property.is_some() {
                    return;
                }
                ui.add_space(2.0);
                let name = match &due.rule {
                    Some(rule) => date::capital(rule),
                    None => "Does not repeat".to_owned(),
                };
                let glyph = RichText::new(icon::ARROWS_CLOCKWISE).font(theme::icons(13.0));
                let arrow = RichText::new(icon::CARET_RIGHT).font(theme::icons(11.0));
                let button = Button::new((glyph, job(&name, 11.5, 450.0, p.muted)))
                    .right_text(arrow.color(p.faint))
                    .min_size(vec2(WIDTH, 24.0))
                    .frame_when_inactive(false);
                let r = ui.add(button);
                r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name.as_str()));
                if r.clicked() {
                    due.rules = choices.iter().position(|c| *c == due.rule);
                    self.focus_overlay = true;
                }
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
        if let Some(answer) = done {
            let changes = match answer {
                Answer::Day(day) if let Some(place) = due.property.clone() => {
                    let mut day = day.map_or(String::new(), |d| d.format("%Y-%m-%d").to_string());
                    if due.text[..place.start].ends_with(':') {
                        day.insert(0, ' ');
                    }
                    // The time belongs to the day.
                    let end =
                        if day.is_empty() { props::end(&due.text, place.end) } else { place.end };
                    Some(vec![(place.start..end, day)])
                }
                Answer::Day(day) => tasks::set_due(&due.text, day).map(|c| vec![c]),
                Answer::Rule(rule) => tasks::set_repeat(&due.text, rule.as_deref(), today),
            };
            if let Some(changes) = changes {
                self.change_line(&due.path, due.line.start, &due.text, changes);
            }
            self.focus_editor = true;
        } else if known && outside {
            // Whatever was clicked gets the attention.
        } else {
            self.due = Some(due);
        }
    }
}

/// A list of rules, each with the day after which a task would come back.
fn rules(
    ui: &mut Ui,
    p: &Palette,
    choices: &[Option<String>],
    at: usize,
    day: NaiveDate,
) -> Option<Option<String>> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 1.0;
    for (i, choice) in choices.iter().enumerate() {
        let name = match choice {
            Some(rule) => date::capital(rule),
            None => "Does not repeat".to_owned(),
        };
        let next = choice.as_deref().and_then(Rule::read).and_then(|r| r.next(day, day));
        let next = next.map(|d| date::short(d, day)).unwrap_or_default();
        let color = if i == at { p.text } else { p.muted };
        let button = Button::new(job(&name, 12.5, 460.0, color))
            .right_text(job(&next, 11.5, 400.0, p.faint))
            .min_size(vec2(WIDTH, 28.0))
            .selected(i == at)
            .frame_when_inactive(i == at);
        let r = ui.add(button);
        r.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, i == at, name.as_str()));
        if r.clicked() {
            picked = Some(choice.clone());
        }
    }
    picked
}
