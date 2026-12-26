//! Correcting misspelled words, and the choice of dictionaries.

use super::menu::entry;
use super::settings::{setting, switch};
use crate::app::{App, Offer};
use crate::buffer::{Change, Edit, Sel};
use crate::edit::{Look, typos};
use crate::spell::{self, Found};
use eframe::egui::{self, Button, Label, Ui, vec2};
use egui_phosphor::regular as icon;
use std::ops::Range;
use std::time::{Duration, Instant};

impl App {
    /// Reads the dictionaries that are wanted, unless they are in use already.
    pub fn read_dictionaries(&mut self, ctx: &egui::Context) {
        self.dictionaries = spell::found(&self.paths.dictionaries);
        let there = |code: &String| self.dictionaries.iter().any(|f| f.code == *code);
        let codes = match &self.config.dictionaries {
            _ if !self.config.spelling => Vec::new(),
            Some(chosen) => chosen.iter().filter(|c| there(c)).cloned().collect(),
            None => spell::usual(&self.dictionaries, &spell::desktop()),
        };
        let ctx = ctx.clone();
        self.spelling.choose(&self.dictionaries, codes, move || ctx.request_repaint());
    }

    /// Selects the next misspelled word and offers what it may have been meant to be.
    pub fn next_typo(&mut self) {
        if !self.spelling.ready() {
            return self.say(match () {
                () if !self.config.spelling => "Spelling is turned off in the settings",
                () if self.spelling.reading() => "The dictionaries are still being read",
                () => "There is no dictionary. The settings for writing tell how to get one",
            });
        }
        self.write();
        let shown = self.complete.typo.take();
        let pane = &mut self.panes[self.focus];
        let Some(tab) = pane.tabs.get_mut(pane.active) else { return };
        let Some(file) = tab.page.note().and_then(|p| self.files.get(p)) else { return };
        let (note, head) = (file.doc.note(), tab.view.head());
        let here = || typos::at(&note, head, &self.spelling).map_or(head, |r| r.start);
        let from = shown.map_or_else(here, |r| r.end);
        let Some(r) = typos::next(&note, from, &self.spelling) else {
            return self.say("There are no misspelled words in this note");
        };
        tab.view.select(&file.doc, r.clone());
        self.complete.typo = Some(r);
        self.focus_editor = true;
    }

    /// Adds a word to the ones that are never misspelled, or takes it away again.
    pub(super) fn learn(&mut self, word: &str, known: bool) {
        let done = self.spelling.learn(word, known);
        if self.check("Could not keep the word", done).is_some() && known {
            self.say(format!("\u{201c}{word}\u{201d} is known from now on"));
            self.offer(Offer::Unlearn(word.to_owned()));
        }
    }

    /// The word at the cursor, if it is misspelled or was added by hand.
    pub(super) fn doubtful(&mut self) -> Option<(Range<usize>, String)> {
        let pane = &self.panes[self.focus];
        let tab = pane.tab().filter(|t| t.look != Look::Read && self.spelling.ready())?;
        let doc = &self.files.get(tab.page.note()?)?.doc;
        let head = tab.view.head();
        let word = crate::buffer::word_at(doc.text(), head);
        let added = self.spelling.added(&doc.text()[word.clone()]).then_some(word);
        let r = typos::at(&doc.note(), head, &self.spelling).or(added)?;
        Some((r.clone(), doc.text()[r].to_owned()))
    }

    /// The top of the menu for a word that is misspelled.
    pub(super) fn typo_menu(&mut self, ui: &mut Ui, at: Range<usize>, word: &str) {
        if self.spelling.added(word) {
            if entry(ui, icon::MINUS, "Remove from the dictionary", "").clicked() {
                self.learn(word, false);
            }
            ui.separator();
            return;
        }
        let ctx = ui.ctx().clone();
        match self.spelling.ideas(word, move || ctx.request_repaint()) {
            None => _ = ui.add_enabled(false, Button::new("Looking for words\u{2026}")),
            Some(ideas) => {
                for idea in &ideas {
                    if entry(ui, icon::CHECK, idea, "").clicked() {
                        self.correct(at.clone(), idea);
                    }
                }
            }
        }
        if entry(ui, icon::PLUS, "Add to the dictionary", "").clicked() {
            self.learn(word, true);
            self.focus_editor = true;
        }
        ui.separator();
    }

    pub(super) fn correct(&mut self, at: Range<usize>, word: &str) {
        let end = Sel::at(at.start + word.len());
        self.edit(|_, _| Edit::new(vec![Change::replace(at, word)]).then(vec![end]));
    }

    /// Settings for spelling.
    pub(super) fn spelling_part(&mut self, ui: &mut Ui) {
        let p = self.palette;
        // Someone may have installed a dictionary just now.
        if self.settings.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.settings.looked = Some(Instant::now());
            self.read_dictionaries(ui.ctx());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        let before = self.config.spelling;
        let about = "Puts dots under words that no dictionary knows. F7 leads to the next one, \
                     and a right click offers corrections.";
        setting(ui, &p, "Spelling", about, |ui| {
            switch(ui, &p, &mut self.config.spelling, "Spelling");
        });
        let mut changed = before != self.config.spelling;
        let small = |text: String| super::job(&text, 12.0, 400.0, p.muted);
        if self.config.spelling && self.dictionaries.is_empty() {
            let own = self.paths.dictionaries.first().map(|f| f.display().to_string());
            let own =
                own.map(|f| format!(", or put the two files of one (.aff and .dic) into {f}"));
            ui.add(Label::new(small(format!(
                "There is no dictionary on this computer yet. Install one from the packages of \
                 your system, such as hunspell-pl or hunspell-en_us{}.",
                own.unwrap_or_default()
            ))));
            ui.add_space(12.0);
        } else if self.config.spelling {
            let mut used = self.spelling.used.clone();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for Found { code, name, .. } in &self.dictionaries {
                    let on = used.contains(code);
                    if ui.selectable_label(on, name).clicked() {
                        used.retain(|c| c != code);
                        if !on {
                            used.push(code.clone());
                        }
                        changed = true;
                    }
                }
            });
            if changed && before {
                self.config.dictionaries = Some(used);
            }
            ui.add_space(12.0);
        }
        if changed {
            self.read_dictionaries(ui.ctx());
        }
    }
}
