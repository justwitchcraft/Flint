//! A note that is being edited, shared by every view that shows it.

use super::blocks::{self, Model, Role};
use super::ops::{self, Note};
use crate::buffer::{Buffer, Change, Edit, Kind, Sel};

#[derive(Debug, Default)]
pub struct Doc {
    buffer: Buffer,
    model: Model,
}

impl Doc {
    pub fn new(text: String) -> Self {
        let mut doc = Self { buffer: Buffer::new(text), model: Model::default() };
        doc.scan();
        doc
    }

    fn scan(&mut self) {
        self.model = blocks::scan(self.buffer.text(), self.buffer.line_starts());
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn version(&self) -> u64 {
        self.buffer.version()
    }

    pub fn note(&self) -> Note<'_> {
        Note { text: self.buffer.text(), model: &self.model }
    }

    /// Text of a main heading at the very top, which many notes have as their title.
    pub fn title(&self) -> Option<String> {
        let above = |r| matches!(r, Role::Blank | Role::Front | Role::Property);
        let first = self.model.lines.iter().find(|l| !above(l.role))?;
        super::outline::heading(self, first).filter(|h| h.level == 1).map(|h| h.text)
    }

    /// The nearest place at or before `pos` where a cursor can be.
    pub fn floor(&self, pos: usize) -> usize {
        self.buffer.floor(pos)
    }

    /// Moves a position from an older version of the text to where it is now.
    pub fn follow(&self, version: u64, pos: usize, to: fn(&[Change], usize) -> usize) -> usize {
        let pos = match self.buffer.since(version) {
            Some(edits) => edits.fold(pos, |p, e| to(e, p)),
            None => pos,
        };
        self.buffer.floor(pos)
    }

    /// Makes an edit, then puts the numbers of the lists it touched back in order.
    pub fn apply(&mut self, edit: Edit, sels: &mut Vec<Sel>, now: f64) {
        let lines = self.buffer.line_count();
        let typed = edit.kind == Kind::Type;
        self.buffer.apply(edit, sels, now);
        self.scan();
        // While a number is being typed, leave it alone.
        if typed && self.buffer.line_count() == lines {
            return;
        }
        let edited: Vec<usize> = sels.iter().map(|s| self.model.line_of(s.head)).collect();
        let fix = ops::renumber(&self.note(), &edited);
        if !fix.is_empty() {
            self.buffer.apply(Edit::new(fix).kind(Kind::Follow), sels, now);
            self.scan();
        }
    }

    pub fn undo(&mut self, sels: &mut Vec<Sel>) -> bool {
        let done = self.buffer.undo(sels);
        self.scan();
        done
    }

    pub fn redo(&mut self, sels: &mut Vec<Sel>) -> bool {
        let done = self.buffer.redo(sels);
        self.scan();
        done
    }

    /// Takes over text that another program wrote. This can be undone.
    pub fn replace(&mut self, text: &str, now: f64) {
        self.buffer.replace_all(text, &mut vec![Sel::default()], now);
        self.scan();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_in_order_and_undo_together() {
        let mut doc = Doc::new("1. a\n2. b".into());
        let mut sels = vec![Sel::at(4)];
        let edit = ops::newline(&doc.note(), &sels, false);
        doc.apply(edit, &mut sels, 0.0);
        assert_eq!(doc.text(), "1. a\n2. \n3. b");
        assert!(doc.undo(&mut sels));
        assert_eq!((doc.text(), sels[0]), ("1. a\n2. b", Sel::at(4)));
    }

    #[test]
    fn typing_a_number_does_not_fight_back() {
        let mut doc = Doc::new("1. a\n2. b".into());
        let mut sels = vec![Sel::at(6)];
        doc.apply(ops::insert(&doc.note(), &sels, "0"), &mut sels, 0.0);
        assert_eq!(doc.text(), "1. a\n20. b");
    }

    #[test]
    fn positions_follow_edits_from_elsewhere() {
        let mut doc = Doc::new("one two".into());
        let before = doc.version();
        doc.apply(Edit::new(vec![Change::insert(0, "> ")]), &mut vec![Sel::at(0)], 0.0);
        assert_eq!(doc.follow(before, 4, crate::buffer::map), 6);
        doc.replace("> 1 two", 1.0);
        assert_eq!(doc.follow(before, 4, crate::buffer::map), 4);
    }
}
