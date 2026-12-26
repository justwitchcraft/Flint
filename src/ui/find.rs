//! The bar that finds and replaces text in a note.

use crate::app::App;
use crate::buffer::{Change, Edit, Sel};
use crate::cmd::{Cmd, shortcut_text};
use crate::common::mix;
use crate::edit::Look;
use crate::find::{Options, Pattern};
use crate::workspace::Tab;
use eframe::egui::{
    Align, Area, Button, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Modifiers, Order,
    Rect, RichText, TextEdit, Ui, pos2, vec2,
};
use egui_phosphor::regular as icon;

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub with: String,
    pub options: Options,
    /// Shows the row for replacing.
    pub replacing: bool,
    focus: bool,
    /// Hash of the query, and of everything the matches depend on.
    pub(super) asked: u64,
    pub(super) key: u64,
    pub(super) error: Option<String>,
}

impl App {
    /// Opens the bar, or goes back to it. Selected text is what to look for.
    pub fn open_find(&mut self, replacing: bool) {
        if replacing {
            self.write();
        }
        let chosen = if self.on_pdf() {
            self.chosen_on_page()
        } else if let Some((tab, file)) = self.front() {
            match tab.view.sels[..] {
                [s] if !s.is_empty() => Some(file.doc.text()[s.range()].to_owned()),
                _ => None,
            }
        } else {
            return;
        };
        if let Some(text) = chosen.filter(|t| !t.contains('\n')) {
            self.find.query = text;
        }
        self.find.open = true;
        self.find.replacing |= replacing;
        self.find.focus = true;
    }

    pub fn close_find(&mut self) {
        self.forget_matches();
        self.find.open = false;
        (self.find.key, self.find.asked) = (0, 0);
        self.focus_editor = true;
    }

    pub(super) fn forget_matches(&mut self) {
        for t in self.panes.iter_mut().flat_map(|p| &mut p.tabs) {
            t.view.matches.clear();
            t.reader.found.clear();
        }
    }

    /// Keeps the matches in line with the query and the note in front.
    fn find_matches(&mut self) {
        if !self.find.open {
            return;
        }
        if self.on_pdf() {
            return self.find_on_pages();
        }
        let Some((tab, file)) = self.front() else { return };
        let (id, version) = (tab.id, file.doc.version());
        let asked = mix((&self.find.query, self.find.options));
        let key = mix((asked, id, version));
        if key == self.find.key {
            return;
        }
        let typed = self.find.asked != 0 && self.find.asked != asked;
        (self.find.key, self.find.asked) = (key, asked);
        let pattern = Pattern::new(&self.find.query, self.find.options);
        self.find.error = pattern.as_ref().err().cloned();
        self.forget_matches();
        let Some((tab, file)) = self.front() else { return };
        let found = pattern.ok().flatten().map(|p| p.all(file.doc.text())).unwrap_or_default();
        let from = tab.view.sels.last().map_or(0, |s| s.start());
        let current = found.iter().position(|m| m.start >= from);
        let current = current.or((!found.is_empty()).then_some(0));
        if typed && let Some(m) = current.map(|i| found[i].clone()) {
            tab.view.select(&file.doc, m);
        }
        tab.view.current = current;
        tab.view.matches = found;
    }

    /// Goes to the next or the previous match.
    pub fn find_next(&mut self, back: bool) {
        let left = |t: &Tab| !t.view.matches.is_empty() || t.reader.count().0 > 0;
        // A search in all notes may have left matches to go through.
        if !self.find.open && !self.tab().is_some_and(left) {
            // Go on with what was looked for the last time.
            if self.find.query.is_empty() {
                return self.open_find(false);
            }
            self.find.open = true;
        }
        let shown = self.tab().is_some_and(|t| t.reader.count().1.is_some());
        self.find_matches();
        if let Some(tab) = self.tab_mut().filter(|t| t.page.pdf().is_some()) {
            // The first match was just found and is shown already.
            if shown || back {
                tab.reader.step(back);
            }
            return;
        }
        let Some((tab, file)) = self.front() else { return };
        let at = tab.view.sels.last().copied().unwrap_or_default();
        let found = &tab.view.matches;
        let next = if back {
            found.iter().rposition(|m| m.end <= at.start()).or(found.len().checked_sub(1))
        } else {
            let next = found.iter().position(|m| m.start >= at.end());
            next.or((!found.is_empty()).then_some(0))
        };
        if let Some(m) = next.map(|i| found[i].clone()) {
            tab.view.select(&file.doc, m);
        }
        tab.view.current = next;
    }

    /// Replaces the current match, or goes to the next one if none is selected.
    pub fn replace_next(&mut self) {
        self.find_matches();
        let pattern = Pattern::new(&self.find.query, self.find.options);
        let (Ok(Some(pattern)), with, now) = (pattern, self.find.with.clone(), self.now) else {
            return;
        };
        let Some((tab, file)) = self.front() else { return };
        let at = tab.view.sels.last().map_or(0..0, |s| s.range());
        if tab.look != Look::Read && tab.view.matches.contains(&at) {
            let new = pattern.replacement(file.doc.text(), &at, &with);
            let end = Sel::at(at.start + new.len());
            tab.view.edit(&mut file.doc, now, |_, _| {
                Edit::new(vec![Change::replace(at, new)]).then(vec![end])
            });
            file.touch();
        }
        self.find_next(false);
    }

    /// Replaces every match in the note. This is undone in one step.
    pub fn replace_all(&mut self) {
        self.find_matches();
        let pattern = Pattern::new(&self.find.query, self.find.options);
        let (Ok(Some(pattern)), with, now) = (pattern, self.find.with.clone(), self.now) else {
            return;
        };
        let Some((tab, file)) = self.front() else { return };
        let n = tab.view.matches.len();
        if tab.look == Look::Read || n == 0 {
            return;
        }
        let text = file.doc.text();
        let new = |m| pattern.replacement(text, m, &with);
        let changes: Vec<Change> =
            tab.view.matches.iter().map(|m| Change::replace(m.clone(), new(m))).collect();
        tab.view.edit(&mut file.doc, now, |_, _| Edit::new(changes));
        file.touch();
        self.say(format!("Replaced {n} match{}", if n == 1 { "" } else { "es" }));
    }

    pub(super) fn find_bar(&mut self, ctx: &Context, page: Rect) {
        self.find_matches();
        if !self.find.open {
            return;
        }
        let p = self.palette;
        let read = self.tab().is_some_and(|t| t.look == Look::Read) || self.on_pdf();
        let width = 430.0f32.min(page.width() - 24.0);
        let mut close = false;
        Area::new(Id::unique("find"))
            .order(Order::Foreground)
            .fixed_pos(pos2(page.right() - width - 14.0, page.top() + 10.0))
            .show(ctx, |ui| {
                let frame = Frame::popup(ui.style()).corner_radius(10);
                frame.inner_margin(Margin::same(6)).show(ui, |ui| {
                    ui.set_width(width - 12.0);
                    ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
                    let enter = |ui: &Ui, m| ui.input_mut(|i| i.consume_key(m, Key::Enter));
                    ui.horizontal(|ui| {
                        let open = self.find.replacing && !read;
                        let glyph = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
                        let tip = format!("Replace ({})", shortcut_text(Cmd::Replace));
                        ui.add_enabled_ui(!read, |ui| {
                            if self.icon_button(ui, glyph, &tip, false).clicked() {
                                self.find.replacing = !open;
                            }
                        });
                        let id = Id::unique("find field");
                        let mut step = None;
                        if ui.memory(|m| m.has_focus(id)) {
                            step = enter(ui, Modifiers::SHIFT).then_some(true);
                            step = step.or(enter(ui, Modifiers::NONE).then_some(false));
                        }
                        let field = TextEdit::singleline(&mut self.find.query).id(id);
                        let field = field.hint_text("Find").margin(Margin::symmetric(8, 6));
                        let r = ui.add(field.desired_width(width - 300.0));
                        // It takes a frame until a dialog that was closed gives it away.
                        let free = ui.memory(|m| m.allows_interaction(ui.layer_id()));
                        if self.find.focus && free {
                            self.find.focus = false;
                            r.request_focus();
                            select_all(ui, id, &self.find.query);
                        }
                        let o = &mut self.find.options;
                        for (on, glyph, tip) in [
                            (&mut o.case, "Aa", "Match case"),
                            (&mut o.word, "ab", "Whole words"),
                            (&mut o.regex, ".*", "Regular expression"),
                        ] {
                            let color = if *on { p.accent } else { p.faint };
                            let text = RichText::new(glyph).size(12.5).color(color);
                            let fill = if *on { p.accent_soft } else { p.page };
                            let b =
                                Button::new(text).fill(fill).corner_radius(CornerRadius::same(6));
                            if ui.add(b.min_size(vec2(26.0, 26.0))).on_hover_text(tip).clicked() {
                                *on = !*on;
                                r.request_focus();
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close |=
                                self.icon_button(ui, icon::X, "Close (Escape)", false).clicked();
                            for (glyph, tip, back) in [
                                (icon::ARROW_DOWN, "Next (Enter)", false),
                                (icon::ARROW_UP, "Previous (Shift+Enter)", true),
                            ] {
                                if self.icon_button(ui, glyph, tip, false).clicked() {
                                    step = Some(back);
                                    r.request_focus();
                                }
                            }
                            let count = |t: &Tab| match t.page.pdf() {
                                Some(_) => t.reader.count(),
                                None => (t.view.matches.len(), t.view.current),
                            };
                            let (n, at) = self.tab().map(count).unwrap_or_default();
                            let count = match (&self.find.error, n, at) {
                                _ if self.find.query.is_empty() => String::new(),
                                (Some(_), ..) => "Incomplete".into(),
                                (_, 0, _) => "None".into(),
                                (_, n, Some(i)) => format!("{} of {n}", i + 1),
                                _ => n.to_string(),
                            };
                            let r = ui.label(RichText::new(count).size(12.0).color(p.faint));
                            if let Some(e) = &self.find.error {
                                r.on_hover_text(e);
                            }
                        });
                        if let Some(back) = step {
                            self.find_next(back);
                        }
                    });
                    if self.find.replacing && !read {
                        ui.horizontal(|ui| {
                            ui.add_space(30.0);
                            let id = Id::unique("replace field");
                            let mut next =
                                ui.memory(|m| m.has_focus(id)) && enter(ui, Modifiers::NONE);
                            let field = TextEdit::singleline(&mut self.find.with).id(id);
                            let field =
                                field.hint_text("Replace with").margin(Margin::symmetric(8, 6));
                            ui.add(field.desired_width(width - 300.0));
                            ui.add_space(4.0);
                            next |= ui.button("Replace").clicked();
                            let all = ui.button("Replace all").clicked();
                            if next {
                                self.replace_next();
                            }
                            if all {
                                self.replace_all();
                            }
                        });
                    }
                    let mine = ["find field", "replace field"].map(Id::unique);
                    let focused = ui.memory(|m| m.focused()).is_none_or(|f| mine.contains(&f));
                    close |=
                        focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
                });
            });
        if close {
            self.close_find();
        }
    }
}

pub fn select_all(ui: &Ui, id: Id, text: &str) {
    use eframe::egui::text::{CCursor, CCursorRange};
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
}
