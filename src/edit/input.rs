//! Mouse and keyboard input of the editor.

use super::blocks::Role;
use super::doc::Doc;
use super::ops::{self, Unit};
use super::shown::Look;
use super::table::{self, Step};
use super::view::{Aim, Asked, Cx, Hit, Output, View, chars, spans};
use crate::buffer::{self, Change, Edit, Kind, Sel};
use crate::md::Dest;
use crate::render::Action;
use eframe::egui::{
    CursorIcon, Event, EventFilter, ImeEvent, Key, Modifiers, OutputCommand, PointerButton, Pos2,
    Rect, Response, Vec2, pos2, vec2,
};
use std::ops::Range;

/// A mouse button held down on the text.
pub(super) struct Press {
    /// 1 selects characters, 2 words and 3 lines.
    count: u32,
    /// What was pressed first. Dragging always keeps it selected.
    pub origin: Range<usize>,
    at: Pos2,
    link: Option<Found>,
    /// A picture that was pressed, as its place in the text.
    sight: Option<usize>,
    dragged: bool,
    /// Selected text was pressed. It moves if the pointer does.
    lifted: bool,
    /// Cursors that stay while another one is added.
    others: Vec<Sel>,
}

/// Movements of the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    BlockUp,
    BlockDown,
    Start,
    End,
}

/// A link that was found by its place on the screen.
pub(super) struct Found {
    pub dest: Dest,
    /// Its symbols are shown, so clicks are for editing.
    open: bool,
    /// The address itself is what one can read there.
    plain: bool,
    pub rect: Rect,
}

/// Keys that move and delete are other ones on a Mac: Option goes by words, and Cmd to the end of
/// the line or note. This says which ones they are elsewhere.
fn from_mac(key: Key, m: Modifiers) -> (Key, Modifiers) {
    let shift = Modifiers { shift: m.shift, ..Modifiers::NONE };
    let ctrl = Modifiers { shift: m.shift, ..Modifiers::COMMAND };
    match (key, m.command, m.alt) {
        (Key::ArrowLeft | Key::ArrowRight | Key::Backspace | Key::Delete, false, true) => (
            key,
            Modifiers { shift: m.shift && !matches!(key, Key::Backspace | Key::Delete), ..ctrl },
        ),
        (Key::ArrowLeft, true, false) => (Key::Home, shift),
        (Key::ArrowRight, true, false) => (Key::End, shift),
        (Key::ArrowUp, true, false) => (Key::Home, ctrl),
        (Key::ArrowDown, true, false) => (Key::End, ctrl),
        (Key::Backspace | Key::Delete, true, false) => (key, Modifiers { shift: true, ..ctrl }),
        _ => (key, m),
    }
}

#[test]
fn keys_of_a_mac_do_what_they_do_there() {
    let (cmd, alt, none) = (Modifiers::COMMAND, Modifiers::ALT, Modifiers::NONE);
    assert_eq!(from_mac(Key::ArrowLeft, alt), (Key::ArrowLeft, cmd));
    assert_eq!(from_mac(Key::ArrowLeft, alt | Modifiers::SHIFT).1, cmd | Modifiers::SHIFT);
    assert_eq!(from_mac(Key::ArrowRight, cmd), (Key::End, none));
    assert_eq!(from_mac(Key::ArrowUp, cmd), (Key::Home, cmd));
    assert_eq!(from_mac(Key::Backspace, alt), (Key::Backspace, cmd));
    assert_eq!(from_mac(Key::Backspace, cmd), (Key::Backspace, cmd | Modifiers::SHIFT));
    assert_eq!(from_mac(Key::ArrowUp, cmd | alt), (Key::ArrowUp, cmd | alt));
}

impl View {
    // Mouse

    /// The link at a point, which is relative to the start of the text.
    fn link_at(&mut self, cx: &mut Cx, at: Vec2) -> Option<Found> {
        let i = self.line_under(at.y)?;
        let laid = self.laid(cx, i);
        let top = self.top_of(i);
        for l in &laid.links {
            let f = &laid.frags[l.frag];
            let text = &f.job.text;
            let range = chars(text, l.range.start)..chars(text, l.range.end);
            for r in spans(&cx.galley(&f.job), range, true) {
                let r = r.translate(f.pos + vec2(0.0, top));
                if r.contains(at.to_pos2()) {
                    let plain =
                        matches!(&l.dest, Dest::Url(u) if u.ends_with(&text[l.range.clone()]));
                    return Some(Found { dest: l.dest.clone(), open: l.open, plain, rect: r });
                }
            }
        }
        None
    }

    /// What a click with this number of repeats selects.
    fn unit(&self, cx: &Cx, pos: usize, count: u32) -> Range<usize> {
        match count {
            1 => pos..pos,
            2 => buffer::word_at(cx.doc.text(), pos),
            _ => {
                let i = cx.line_of(pos);
                let l = cx.line(i);
                let cell = |c: &Range<usize>| c.start <= pos && pos <= c.end;
                let cell = table::texts(&cx.doc.note(), i).into_iter().find(cell);
                cell.unwrap_or(l.content.min(pos)..l.end)
            }
        }
    }

    pub(super) fn pointer(
        &mut self,
        cx: &mut Cx,
        r: &Response,
        origin: Pos2,
        view: Rect,
        out: &mut Output,
    ) {
        let ui = cx.ui;
        let (pos, pressed, second, down, m, dt) = ui.input(|i| {
            let p = &i.pointer;
            let second = p.button_pressed(PointerButton::Secondary);
            (
                p.latest_pos(),
                p.primary_pressed(),
                second,
                p.primary_down(),
                i.modifiers,
                i.stable_dt,
            )
        });
        let Some(pos) = pos else { return };
        let at = pos - origin;
        let read = cx.env.look == Look::Read;
        if self.press.is_none() && self.resize(cx, r, at, pos, view, out) {
            return;
        }

        if r.hovered() || self.press.is_some() {
            let found = self.link_at(cx, at).filter(|_| r.hovered());
            let follows = found.filter(|l| self.follows(l, read, m));
            let dragging = self.press.as_ref().is_some_and(|p| p.dragged);
            if let Some(l) = follows.filter(|_| !dragging) {
                ui.set_cursor_icon(CursorIcon::PointingHand);
                if !l.plain {
                    out.hover = Some((l.dest, l.rect.translate(origin.to_vec2())));
                }
            } else if !dragging && r.hovered() && self.sight_at(cx, at, read).is_some() {
                ui.set_cursor_icon(CursorIcon::ZoomIn);
            } else if !read && self.press.is_none() && self.on_selected(cx, at) {
                ui.set_cursor_icon(CursorIcon::Default);
            } else if at.y >= 0.0 {
                ui.set_cursor_icon(CursorIcon::Text);
            }
        }

        if second && r.hovered() {
            self.clicked = self.link_at(cx, at).map(|l| l.dest);
            let sight = self.sight_at(cx, at, true);
            self.sight = sight.and_then(|pos| Some((pos, self.look_at(cx, pos)?)));
            // A menu is about to open. It should be about what was clicked.
            let hit = self.hit(cx, at);
            let within = |s: &Sel| s.start() <= hit.pos && hit.pos <= s.end();
            if self.sight.is_none() && !self.sels.iter().any(within) {
                self.put(cx.now, vec![Sel::at(hit.pos)]);
            }
            r.request_focus();
        }
        if r.middle_clicked()
            && let Some(l) = self.link_at(cx, at)
        {
            out.actions.push(Action::Open { dest: l.dest, new_tab: true });
        } else if !read {
            let pasted = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::MiddleClickPaste { pos, text } => Some((*pos, text.clone())),
                    _ => None,
                })
            });
            if let Some((pos, text)) = pasted.filter(|_| r.contains_pointer()) {
                let hit = self.hit(cx, pos - origin);
                self.put(cx.now, vec![Sel::at(hit.pos)]);
                self.edit(cx.doc, cx.now, |n, s| ops::paste(n, s, &text));
                r.request_focus();
            }
        }

        if pressed && r.is_pointer_button_down_on() {
            r.request_focus();
            let (time, place, count) = self.clicks;
            let again = cx.now - time < 0.35 && place.distance(pos) < 5.0;
            let count = if again { count % 3 + 1 } else { 1 };
            self.clicks = (cx.now, pos, count);
            let hit = self.hit(cx, at);
            let link = self.link_at(cx, at).filter(|l| self.follows(l, read, m));
            let plain = !m.shift && !m.alt;
            let link = link.filter(|_| count == 1 && plain);
            // While writing, a click on a diagram leads to its source.
            let sight = self.sight_at(cx, at, read).filter(|_| link.is_none() && plain);
            let mut others = if m.alt && !read { self.sels.clone() } else { Vec::new() };
            let mut origin = self.unit(cx, hit.pos, count);
            if m.shift {
                let s = self.sels.last().copied().unwrap_or_default();
                origin = s.anchor..s.anchor;
            } else if m.alt && others.len() > 1 && others.contains(&Sel::at(hit.pos)) {
                // Clicking an extra cursor again removes it.
                others.retain(|s| *s != Sel::at(hit.pos));
                self.put(cx.now, others);
                return;
            }
            let lifted = !read && count == 1 && plain && self.on_selected(cx, at);
            let stay = link.is_some() || sight.is_some() || lifted;
            self.calm = false;
            let dragged = m.shift;
            let press = Press { count, origin, at: pos, link, sight, dragged, lifted, others };
            self.press = Some(press);
            if !stay {
                self.drag(cx, hit);
            }
            // Keep the line under the pointer in place while symbols appear and disappear.
            let i = cx.line_of(hit.pos);
            self.mark.pos = cx.line(i).start;
            self.mark.y = origin_y(at, pos, view) + self.top_of(i);
        }

        if down && let Some(p) = &mut self.press {
            if !p.dragged && p.at.distance(pos) > 4.0 {
                p.dragged = true;
                (p.link, p.sight) = (None, None);
            }
            let (dragged, lifted) = (p.dragged, p.lifted);
            if dragged {
                if lifted {
                    // The page shows where the text would go.
                    self.drop = view.contains(pos).then_some(pos);
                    ui.set_cursor_icon(match self.drop {
                        None => CursorIcon::NoDrop,
                        Some(_) if m.command => CursorIcon::Copy,
                        Some(_) => CursorIcon::Grabbing,
                    });
                } else {
                    let hit = self.hit(cx, at);
                    self.drag(cx, hit);
                }
                // Scroll when the pointer leaves the visible part.
                let over = (pos.y - view.bottom()).max(0.0) + (pos.y - view.top()).min(0.0);
                if over != 0.0 {
                    self.mark.y -= over * 10.0 * dt.min(0.1);
                    ui.request_repaint();
                }
            }
        }
        if !down && let Some(p) = self.press.take() {
            if p.lifted && p.dragged {
                let to = self.hit(cx, at).pos;
                let edit = ops::carry(&cx.doc.note(), &self.sels, to, m.command);
                if let Some(edit) = edit.filter(|_| view.contains(pos)) {
                    self.edit(cx.doc, cx.now, |_, _| edit);
                }
            } else if let Some(l) = p.link {
                let rule = matches!(l.dest, Dest::Rule { .. });
                if rule || matches!(l.dest, Dest::Day(_)) && !m.command {
                    let rect = l.rect.translate(origin.to_vec2());
                    let (path, at) = (cx.env.note.to_owned(), p.origin.start);
                    out.asked = Some(Asked { path, at, rect, rule });
                } else {
                    out.actions.push(Action::Open { dest: l.dest, new_tab: m.command });
                }
            } else if let Some(pos) = p.sight {
                out.actions.extend(self.look_at(cx, pos));
            } else if p.lifted {
                // It was only a click.
                self.put(cx.now, vec![Sel::at(p.origin.start)]);
                self.by_mouse = true;
            }
        }
    }

    /// True if there is selected text at a point, which is relative to the start of the text.
    fn on_selected(&mut self, cx: &mut Cx, at: Vec2) -> bool {
        if self.sels.iter().all(Sel::is_empty) {
            return false;
        }
        let Some(i) = self.line_under(at.y) else { return false };
        let line = [(i, self.laid(cx, i))];
        let full = self.sels.iter().filter(|s| !s.is_empty());
        let on = |s: &Sel| self.areas(cx, Pos2::ZERO, &line, s.range());
        full.flat_map(on).any(|r| r.contains(at.to_pos2()))
    }

    /// Hands selected text to the desktop, where a click with the middle button inserts it.
    pub(super) fn offer(&mut self, cx: &Cx) {
        if self.offered == self.sels || cx.ui.input(|i| i.pointer.any_down()) {
            return;
        }
        self.offered.clone_from(&self.sels);
        if self.sels.iter().any(|s| !s.is_empty()) {
            let text = ops::copy(&cx.doc.note(), &self.sels).0;
            cx.ui.send_cmd(OutputCommand::TextSelectionSettled(text));
        }
    }

    /// Whether a click on a link opens it instead of placing the cursor.
    fn follows(&self, l: &Found, read: bool, m: Modifiers) -> bool {
        // Tags are part of the sentence, so while writing they need Ctrl.
        read || m.command || !l.open && !matches!(l.dest, Dest::Tag(_))
    }

    /// Selects from where the mouse was pressed to where it is now.
    fn drag(&mut self, cx: &Cx, hit: Hit) {
        let Some(p) = &self.press else { return };
        let to = self.unit(cx, hit.pos, p.count);
        let sel = if hit.pos < p.origin.start {
            Sel::new(p.origin.end, to.start)
        } else {
            Sel::new(p.origin.start, to.end.max(p.origin.end))
        };
        let mut sels = p.others.clone();
        sels.push(sel);
        self.put(cx.now, sels);
        self.row_end = hit.row_end && sel.is_empty();
        self.by_mouse = true;
    }

    /// Sets the selections without scrolling.
    pub(super) fn put(&mut self, now: f64, mut sels: Vec<Sel>) {
        buffer::normalize(&mut sels, usize::MAX);
        self.touch(now);
        self.aim = None;
        self.sels = sels;
    }

    // Keyboard

    pub(super) fn keyboard(&mut self, cx: &mut Cx, r: &Response, out: &mut Output) {
        let ui = cx.ui;
        if !r.has_focus() {
            self.preedit.clear();
            return;
        }
        let read = cx.env.look == Look::Read;
        let filter = EventFilter {
            tab: !read,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(self.id, filter));
        let now = cx.now;
        for event in ui.input(|i| i.filtered_events(&filter)) {
            match event {
                Event::Copy | Event::Cut => {
                    if read && self.sels.iter().all(Sel::is_empty) {
                        continue;
                    }
                    let (text, ranges) = ops::copy(&cx.doc.note(), &self.sels);
                    ui.copy_text(text);
                    if matches!(event, Event::Cut) && !read {
                        self.remove(cx.doc, now, ranges);
                    }
                }
                Event::Key { key, pressed: true, modifiers, .. } => {
                    self.key(cx, key, modifiers, read, out);
                }
                _ if read => {}
                Event::Paste(text) => {
                    self.edit(cx.doc, now, |n, s| ops::paste(n, s, &text));
                }
                Event::PasteImage(image) => out.image = Some(image),
                Event::Text(text) if !matches!(text.as_str(), "" | "\n" | "\r") => {
                    self.type_text(cx, &text);
                }
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    self.preedit = text;
                    self.active = now;
                }
                Event::Ime(ImeEvent::Commit(text)) => {
                    self.preedit.clear();
                    if !text.is_empty() {
                        self.type_text(cx, &text);
                    }
                }
                _ => {}
            }
        }
    }

    fn type_text(&mut self, cx: &mut Cx, text: &str) {
        // Typing over several cells must leave the table standing.
        if let [sel] = self.sels[..]
            && !sel.is_empty()
            && let Some(edit) = table::clear(&cx.doc.note(), sel)
        {
            self.edit(cx.doc, cx.now, |_, _| edit);
        }
        self.edit(cx.doc, cx.now, |n, s| ops::insert(n, s, text));
    }

    pub(super) fn remove(&mut self, doc: &mut Doc, now: f64, ranges: Vec<Range<usize>>) {
        self.edit(doc, now, |n, s| {
            if let [sel] = s
                && let Some(edit) = table::clear(n, *sel).filter(|_| !sel.is_empty())
            {
                return edit;
            }
            Edit::new(ranges.into_iter().map(Change::delete).collect())
        });
    }

    /// Runs what a key does in a table. Returns false outside of tables.
    fn in_table(&mut self, cx: &mut Cx, step: Option<Step>) -> bool {
        match step {
            None => return false,
            Some(Step::Edit(edit)) => _ = self.edit(cx.doc, cx.now, |_, _| edit),
            Some(Step::Go(pos)) => {
                self.sels = vec![Sel::at(pos)];
                self.touch(cx.now);
            }
            Some(Step::Nothing) => {}
        }
        true
    }

    fn key(&mut self, cx: &mut Cx, key: Key, m: Modifiers, read: bool, out: &mut Output) {
        let mac = cfg!(all(target_os = "macos", not(test)));
        let (key, m) = if mac { from_mac(key, m) } else { (key, m) };
        let (shift, ctrl) = (m.shift, m.command);
        let now = cx.now;
        let grid = cx.env.look == Look::Live && self.sels.len() == 1;
        let sel = self.sels.last().copied().unwrap_or_default();
        let go = match key {
            Key::ArrowLeft if m.alt => return,
            Key::ArrowRight if m.alt => return,
            Key::ArrowUp | Key::ArrowDown if m.alt && !ctrl => return,
            Key::ArrowUp | Key::ArrowDown if m.alt => {
                return self.add_cursor(cx, key == Key::ArrowDown);
            }
            Key::ArrowLeft if ctrl => Go::WordLeft,
            Key::ArrowLeft => Go::Left,
            Key::ArrowRight if ctrl => Go::WordRight,
            Key::ArrowRight => Go::Right,
            Key::ArrowUp if ctrl => Go::BlockUp,
            Key::ArrowUp => Go::Up,
            Key::ArrowDown if ctrl => Go::BlockDown,
            Key::ArrowDown => Go::Down,
            Key::PageUp => Go::PageUp,
            Key::PageDown => Go::PageDown,
            Key::Home if ctrl => Go::Start,
            Key::Home => Go::RowStart,
            Key::End if ctrl => Go::End,
            Key::End => Go::RowEnd,
            Key::Space if read => {
                if shift {
                    Go::PageUp
                } else {
                    Go::PageDown
                }
            }
            Key::A if ctrl => {
                self.sels = vec![Sel::new(0, cx.doc.len())];
                self.active = now;
                self.by_mouse = true;
                return;
            }
            Key::Escape if self.press.as_ref().is_some_and(|p| p.lifted && p.dragged) => {
                self.press = None;
                return;
            }
            Key::Escape => {
                if self.sels.len() > 1 {
                    self.sels = vec![sel];
                } else if !sel.is_empty() {
                    self.sels = vec![Sel::at(sel.head)];
                }
                self.by_mouse = false;
                return;
            }
            _ if read => return,
            Key::Backspace | Key::Delete => {
                let forward = key == Key::Delete;
                let unit = match (ctrl, shift) {
                    (true, true) => Unit::Line,
                    (true, false) => Unit::Word,
                    _ => Unit::Char,
                };
                let step = table::delete(&cx.doc.note(), sel, unit, forward).filter(|_| grid);
                if !self.in_table(cx, step) {
                    self.edit(cx.doc, now, |n, s| ops::delete(n, s, unit, forward));
                }
                return;
            }
            Key::Enter if ctrl => {
                let how = cx.env.ticking;
                self.edit(cx.doc, now, |n, s| ops::toggle_task(n, s, how));
                return;
            }
            Key::Enter if m.alt => {
                let elems = cx.doc.note().elements(sel.head);
                let here = |r: &Range<usize>| r.start <= sel.head && sel.head <= r.end;
                let dest = elems.iter().filter(|e| here(&e.range)).find_map(|e| e.dest());
                out.actions.extend(dest.map(|dest| Action::Open { dest, new_tab: false }));
                return;
            }
            Key::Enter => {
                let note = cx.doc.note();
                let in_cell = grid && table::spot(&note, sel.head).is_some();
                if in_cell && shift {
                    let br = Change::replace(sel.range(), "<br>");
                    self.edit(cx.doc, now, |_, _| Edit::new(vec![br]).kind(Kind::Other));
                    return;
                }
                let step = if in_cell { table::enter(&note, sel.head) } else { None };
                if !self.in_table(cx, step) {
                    self.edit(cx.doc, now, |n, s| ops::newline(n, s, shift));
                }
                return;
            }
            Key::Tab if !ctrl => {
                let step = table::tab(&cx.doc.note(), sel.head, shift).filter(|_| grid);
                if !self.in_table(cx, step)
                    && let Some(edit) = ops::indent(&cx.doc.note(), &self.sels, !shift)
                {
                    self.edit(cx.doc, now, |_, _| edit);
                }
                return;
            }
            Key::Z if ctrl => {
                self.undo(cx.doc, now, shift);
                return;
            }
            Key::Y if ctrl => {
                self.undo(cx.doc, now, true);
                return;
            }
            _ => return,
        };
        if read && !shift && self.flat {
            out.go = Some(go);
            return;
        }
        if read && !shift {
            return self.scroll(cx, go);
        }
        // Leaving a table at the end of the note needs a line to go to.
        let last = go == Go::Down && grid && !shift;
        if last && self.below(cx.line_of(sel.head)).is_none() {
            let row = self.locate(cx, sel.head).map(|l| l.2);
            let caret = self.caret(cx, sel.head);
            let stays = self.vertical(cx, sel.head, caret.left(), true).pos;
            let same = self.locate(cx, stays).map(|l| l.2) == row;
            if let Some(edit) = table::leave(&cx.doc.note(), sel.head).filter(|_| same) {
                self.edit(cx.doc, now, |_, _| edit);
                return;
            }
        }
        if go == Go::Up
            && !shift
            && self.sels.len() == 1
            && self.above(cx.line_of(sel.head)).is_none()
        {
            out.above = self.locate(cx, sel.head).is_none_or(|l| l.2 == 0);
        }
        self.go(cx, go, shift);
    }

    /// Scrolling with the keyboard, for reading.
    pub(super) fn scroll(&mut self, cx: &mut Cx, go: Go) {
        let page = cx.room - 70.0;
        match go {
            Go::Up => self.mark.y += 60.0,
            Go::Down => self.mark.y -= 60.0,
            Go::PageUp => self.mark.y += page,
            Go::PageDown => self.mark.y -= page,
            Go::Start | Go::RowStart => self.aim = Some(Aim::Place(0, None)),
            Go::End | Go::RowEnd => self.aim = Some(Aim::Place(cx.doc.len(), None)),
            _ => {}
        }
    }

    /// Adds a cursor on the row above or below the others.
    fn add_cursor(&mut self, cx: &mut Cx, down: bool) {
        let edge = if down { self.sels.last() } else { self.sels.first() };
        let from = edge.map_or(0, |s| s.head);
        let caret = self.caret(cx, from);
        let x = self.goals.first().copied().unwrap_or(caret.left());
        let to = self.vertical(cx, from, x, down).pos;
        let mut sels = self.sels.clone();
        sels.push(Sel::at(to));
        buffer::normalize(&mut sels, cx.doc.len());
        self.touch(cx.now);
        self.goals = vec![x];
        self.sels = sels;
    }

    pub(super) fn go(&mut self, cx: &mut Cx, to: Go, extend: bool) {
        let vertical = matches!(to, Go::Up | Go::Down | Go::PageUp | Go::PageDown);
        let mut sels = self.sels.clone();
        let goals = if vertical && self.goals.len() == sels.len() {
            std::mem::take(&mut self.goals)
        } else {
            Vec::new()
        };
        let (mut kept, mut row_end) = (Vec::new(), false);
        for (k, s) in sels.iter_mut().enumerate() {
            let collapse = !extend && !s.is_empty();
            let head = match to {
                Go::Left if collapse => s.start(),
                Go::Right if collapse => s.end(),
                Go::Left | Go::WordLeft => self.back(cx, s.head, to == Go::WordLeft),
                Go::Right | Go::WordRight => self.ahead(cx, s.head, to == Go::WordRight),
                Go::Start => 0,
                Go::End => cx.doc.len(),
                Go::BlockUp | Go::BlockDown => self.block(cx, s.head, to == Go::BlockDown),
                Go::RowStart | Go::RowEnd => {
                    let hit = self.edge(cx, s.head, to == Go::RowEnd);
                    row_end = hit.row_end;
                    hit.pos
                }
                Go::Up | Go::Down | Go::PageUp | Go::PageDown => {
                    let down = matches!(to, Go::Down | Go::PageDown);
                    let from = match collapse {
                        true if down => s.end(),
                        true => s.start(),
                        false => s.head,
                    };
                    let caret = self.caret(cx, from);
                    let x = goals.get(k).copied().unwrap_or(caret.left());
                    kept.push(x);
                    let hit = if matches!(to, Go::Up | Go::Down) {
                        self.vertical(cx, from, x, down)
                    } else {
                        let page = (cx.room - 80.0).max(40.0);
                        let y = caret.center().y + if down { page } else { -page };
                        self.hit(cx, vec2(x, y.max(0.0)))
                    };
                    row_end = hit.row_end;
                    hit.pos
                }
            };
            *s = if extend { Sel::new(s.anchor, head) } else { Sel::at(head) };
        }
        buffer::normalize(&mut sels, cx.doc.len());
        self.touch(cx.now);
        self.sels = sels;
        self.row_end = row_end && self.sels.len() == 1;
        self.goals = kept;
        self.unfold(cx.doc);
    }

    /// Text of the cells on a line, or nothing outside of tables.
    fn cells(&self, cx: &Cx, line: usize) -> Vec<Range<usize>> {
        if cx.env.look == Look::Source {
            return Vec::new();
        }
        table::texts(&cx.doc.note(), line)
    }

    /// Where the text of a line begins. Markers before it are skipped as one.
    fn first(&self, cx: &Cx, line: usize) -> usize {
        let l = cx.line(line);
        match self.cells(cx, line).first() {
            _ if cx.env.look == Look::Source => l.start,
            Some(c) => c.start,
            None => l.content,
        }
    }

    fn last(&self, cx: &Cx, line: usize) -> usize {
        self.cells(cx, line).last().map_or(cx.line(line).end, |c| c.end)
    }

    fn ahead(&self, cx: &Cx, pos: usize, word: bool) -> usize {
        let text = cx.doc.text();
        let i = cx.line_of(pos);
        let step = |end: usize| {
            let to = if word { buffer::next_word(text, pos) } else { buffer::next_char(text, pos) };
            to.min(end)
        };
        let cells = self.cells(cx, i);
        if let Some(c) = cells.iter().rposition(|c| c.start <= pos) {
            if pos < cells[c].end {
                return step(cells[c].end);
            }
            if let Some(next) = cells.get(c + 1) {
                return next.start;
            }
        } else if pos < cx.line(i).end {
            return step(cx.line(i).end);
        }
        self.below(i).map_or(pos, |j| self.first(cx, j))
    }

    fn back(&self, cx: &Cx, pos: usize, word: bool) -> usize {
        let text = cx.doc.text();
        let i = cx.line_of(pos);
        let l = cx.line(i);
        let step = |start: usize| {
            let to = if word { buffer::prev_word(text, pos) } else { buffer::prev_char(text, pos) };
            to.max(start)
        };
        let first = self.first(cx, i);
        let cells = self.cells(cx, i);
        if let Some(c) = cells.iter().rposition(|c| c.start <= pos) {
            if pos > cells[c].start {
                return step(cells[c].start);
            }
            if c > 0 {
                return cells[c - 1].end;
            }
        } else if pos > first {
            return step(first);
        } else if l.start < pos && pos < first {
            return step(l.start);
        }
        self.over(cx, i).map_or(pos, |j| self.last(cx, j))
    }

    /// The line above, for a cursor. A finished formula or diagram looks like one line, but is
    /// entered from below at its last one.
    fn over(&self, cx: &Cx, i: usize) -> Option<usize> {
        let j = self.above(i)?;
        let l = cx.line(j);
        let m = cx.doc.model();
        Some(if m.stands(l.block) { (m.blocks[l.block].lines.end - 1).min(i - 1) } else { j })
    }

    /// The row above or below, as close to `x` as possible.
    pub(super) fn vertical(&mut self, cx: &mut Cx, pos: usize, x: f32, down: bool) -> Hit {
        let i = cx.line_of(pos);
        if let Some((_, f, row)) = self.locate(cx, pos) {
            let laid = self.laid(cx, i);
            let rows = cx.galley(&laid.frags[f].job).rows.len();
            if down && row + 1 < rows {
                return self.in_row(cx, i, f, row + 1, x);
            }
            if !down && row > 0 {
                return self.in_row(cx, i, f, row - 1, x);
            }
        }
        let Some(j) = (if down { self.below(i) } else { self.over(cx, i) }) else {
            let pos = if down { self.last(cx, i) } else { self.first(cx, i) };
            return Hit { pos, row_end: false };
        };
        let laid = self.laid(cx, j);
        let Some(f) = super::view::column(&laid, x) else {
            return Hit { pos: self.first(cx, j), row_end: false };
        };
        let rows = cx.galley(&laid.frags[f].job).rows.len();
        self.in_row(cx, j, f, if down { 0 } else { rows.saturating_sub(1) }, x)
    }

    /// Home and End. Pressed again they go on to the markers of the line or its outer cells.
    fn edge(&mut self, cx: &mut Cx, pos: usize, end: bool) -> Hit {
        let i = cx.line_of(pos);
        let l = cx.line(i);
        let there = |pos| Hit { pos, row_end: false };
        let Some((_, f, row)) = self.locate(cx, pos) else {
            return there(if end { l.end } else { l.start });
        };
        let laid = self.laid(cx, i);
        let rows = cx.galley(&laid.frags[f].job).rows.len();
        if end {
            if row + 1 < rows {
                return self.in_row(cx, i, f, row, f32::INFINITY);
            }
            let cell = self.cells(cx, i).into_iter().rfind(|c| c.start <= pos);
            let cell = cell.map(|c| c.end).filter(|e| *e > pos);
            return there(cell.unwrap_or_else(|| self.last(cx, i)));
        }
        if row > 0 {
            return self.in_row(cx, i, f, row, f32::NEG_INFINITY);
        }
        let first = self.first(cx, i);
        let cell = self.cells(cx, i).into_iter().rfind(|c| c.start < pos).map(|c| c.start);
        there(match cell {
            Some(c) => c,
            None if pos != first => first,
            None if l.role == Role::TableHead || l.role == Role::TableRow => first,
            None => l.start,
        })
    }

    /// Start of the next or previous paragraph, list item or other block.
    fn block(&self, cx: &Cx, pos: usize, down: bool) -> usize {
        let m = cx.doc.model();
        let i = cx.line_of(pos);
        let begins = |j: &usize| {
            let first = m.blocks[m.lines[*j].block].lines.start == *j;
            first && m.lines[*j].role != Role::Blank && !self.gone(*j)
        };
        let found = if down {
            (i + 1..m.lines.len()).find(begins)
        } else {
            (0..=i).rev().find(|j| begins(j) && self.first(cx, *j) < pos)
        };
        match found {
            Some(j) => self.first(cx, j),
            None if down => cx.doc.len(),
            None => 0,
        }
    }
}

/// Distance from the top of the visible part to the start of the text.
fn origin_y(at: Vec2, pos: Pos2, view: Rect) -> f32 {
    pos2(0.0, pos.y - at.y).y - view.top()
}
