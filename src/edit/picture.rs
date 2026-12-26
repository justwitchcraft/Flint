//! Pictures and diagrams in a note, for the mouse.

use super::blocks::{Line, Role};
use super::inline::{self, Kind};
use super::layout::Picture;
use super::ops::{self, Note};
use super::shown::Look;
use super::view::{Cx, Output, View};
use crate::buffer::{Change, Edit, Sel};
use crate::md::Dest;
use crate::pdf;
use crate::render::{Action, Sight, is_image};
use crate::vault::Vault;
use eframe::egui::{Align2, Color32, CursorIcon, Painter, Pos2, Rect, Response, Vec2, vec2};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Pictures cannot be made smaller than this with the mouse.
const SMALLEST: f32 = 24.0;
/// Where the mouse can take the edge of a picture.
const EDGE: f32 = 14.0;

/// The file of a picture that a note shows, or the page of a PDF.
pub fn file(vault: &Vault, target: &str, heading: &Option<String>, note: &Path) -> Option<PathBuf> {
    let paged = pdf::is_pdf(Path::new(target));
    let file = vault.resolve_file(target, note).filter(|_| paged || is_image(target))?;
    let path = vault.abs(&file);
    Some(if paged { pdf::page(&path, pdf::page_in(heading.as_deref())) } else { path })
}

/// Everything that is written for the picture that starts at a position.
pub fn written(n: &Note, pos: usize) -> Option<Range<usize>> {
    let (i, _) = n.line_at(pos);
    let para = n.model.paragraph(n.text, i);
    let elems = inline::parse(&para.text, &n.model.refs);
    let found = elems
        .iter()
        .find(|e| matches!(e.kind, Kind::Image { .. }) && para.to_note(e.range.start) == pos)?;
    // The end belongs to the last letter, which may be on another line than what follows.
    Some(pos..para.to_note(found.range.end - 1) + 1)
}

/// Where the cursor has to be to change the picture or the diagram that starts at a position.
pub fn within(n: &Note, pos: usize) -> usize {
    match written(n, pos) {
        Some(all) => all.end - n.text[all].bytes().rev().take_while(|b| b"])".contains(b)).count(),
        None => n.model.lines.get(n.line_at(pos).0 + 1).map_or(pos, |l| l.end),
    }
}

/// The width in what is written for a picture, such as `Some words|300` or `300x200`.
pub fn width_in(alt: &str) -> Option<f32> {
    let last = alt.rsplit('|').next()?.trim();
    let (width, height) = last.split_once('x').unwrap_or((last, "1"));
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<f32>().ok())?;
    number(height)?;
    number(width).filter(|w| *w >= 1.0)
}

/// Gives the picture that starts at a position another width, or the one it has by itself.
pub fn resize(n: &Note, pos: usize, width: Option<u32>) -> Edit {
    let change = || {
        let all = written(n, pos)?;
        let text = &n.text[all.clone()];
        let wiki = text.starts_with("![[");
        let part = if wiki {
            3..text.len() - 2
        } else {
            // The words in front of the address may have brackets of their own.
            let mut depth = 0;
            let mut before = b' ';
            let end = text.bytes().skip(2).position(|b| {
                let plain = before != b'\\';
                before = if plain { b } else { b' ' };
                depth += i32::from(plain && b == b'[') - i32::from(plain && b == b']');
                depth < 0
            })?;
            2..2 + end
        };
        let mut words: Vec<String> = text[part.clone()].split('|').map(str::to_owned).collect();
        let first = usize::from(wiki);
        if words.len() > first && width_in(words.last()?).is_some() {
            words.pop();
        }
        if let Some(width) = width {
            if !wiki && words.iter().all(|w| w.is_empty()) {
                words.clear();
            }
            words.push(width.to_string());
        }
        let range = pos + part.start..pos + part.end;
        Some(Change { range, text: words.join("|") }).filter(|c| c.text != n.text[c.range.clone()])
    };
    Edit::new(change().into_iter().collect())
}

/// Whether the text says how wide the picture at a position is.
pub fn is_resized(n: &Note, pos: usize) -> bool {
    !resize(n, pos, None).changes.is_empty()
}

/// A picture whose edge is being dragged.
pub(super) struct Sizing {
    /// Where it is written.
    pos: usize,
    width: f32,
    /// Its width before.
    from: f32,
    usual: f32,
    room: f32,
    /// Its left edge, and how far from its right edge it was taken.
    left: f32,
    off: f32,
}

impl Sizing {
    /// The place of the picture in a line, if it is in that line, and its width.
    pub fn on(&self, l: Line) -> Option<(usize, f32)> {
        (l.start <= self.pos && self.pos < l.end).then(|| (self.pos - l.start, self.width))
    }
}

/// Takes a picture out of the text, with its line if nothing else is there.
pub fn remove(n: &Note, pos: usize) -> Edit {
    let Some(all) = written(n, pos) else { return Edit::new(Vec::new()) };
    let (_, l) = n.line_at(pos);
    let alone = all.end <= l.end && n.text[l.content..all.start].trim().is_empty();
    if alone && n.text[all.end..l.end].trim().is_empty() && matches!(l.role, Role::Text) {
        return ops::delete_lines(n, &[Sel::at(pos)]);
    }
    Edit::new(vec![Change { range: all, text: String::new() }])
}

impl View {
    /// Where the picture under the pointer begins in the text, or the diagram, if those count.
    pub(super) fn sight_at(&mut self, cx: &mut Cx, at: Vec2, diagrams: bool) -> Option<usize> {
        let i = self.line_under(at.y)?;
        let laid = self.laid(cx, i);
        let at = (at - vec2(0.0, self.top_of(i))).to_pos2();
        let start = cx.line(i).start;
        if let Some(p) = laid.pictures.iter().find(|p| p.rect.contains(at)) {
            return Some(start + p.at);
        }
        let m = cx.doc.model();
        let block = m.lines[i].block;
        let sheet = laid.sheet.as_ref().filter(|_| diagrams && m.draws(block));
        sheet.filter(|s| s.rect().contains(at)).map(|_| m.lines[m.blocks[block].lines.start].start)
    }

    /// Lets the mouse drag the right edge of a picture. Returns true for as long as it does.
    pub(super) fn resize(
        &mut self,
        cx: &mut Cx,
        r: &Response,
        at: Vec2,
        pos: Pos2,
        view: Rect,
        out: &mut Output,
    ) -> bool {
        let ui = cx.ui;
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        if let Some(s) = &mut self.sizing {
            ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
            if down {
                let width = (at.x - s.left - s.off).round().clamp(SMALLEST.min(s.room), s.room);
                // It is easy to go back to the size it has by itself.
                s.width = if (width - s.usual).abs() < 8.0 { s.usual } else { width };
                return true;
            }
        }
        if let Some(s) = self.sizing.take() {
            if s.width != s.from {
                let width = (s.width != s.usual).then_some(s.width as u32);
                self.quiet(cx.doc, cx.now, resize(&cx.doc.note(), s.pos, width));
                out.edited = true;
            }
            return true;
        }
        if cx.env.look != Look::Live || !r.hovered() {
            return false;
        }
        let Some(i) = self.line_under(at.y) else { return false };
        let laid = self.laid(cx, i);
        let point = (at - vec2(0.0, self.top_of(i))).to_pos2();
        let edge = |p: &&Picture| {
            let r = p.rect;
            let near = r.right() - EDGE.min(r.width() / 3.0)..=r.right() + 4.0;
            r.y_range().contains(point.y) && near.contains(&point.x)
        };
        let Some(p) = laid.pictures.iter().find(edge) else { return false };
        ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
        if pressed && r.is_pointer_button_down_on() {
            r.request_focus();
            let l = cx.line(i);
            let written = l.start + p.at;
            let twice = cx.now - self.sized < 0.35;
            self.sized = cx.now;
            // Keep the picture where it is on the screen while it changes.
            self.mark.pos = l.start;
            self.mark.y = pos.y - at.y - view.top() + self.top_of(i);
            if twice {
                self.quiet(cx.doc, cx.now, resize(&cx.doc.note(), written, None));
                out.edited = true;
                return true;
            }
            let (width, left) = (p.rect.width(), p.rect.left());
            self.sizing = Some(Sizing {
                pos: written,
                width,
                from: width,
                usual: p.usual,
                room: p.room,
                left,
                off: at.x - p.rect.right(),
            });
        }
        true
    }

    /// Shows that the edge of a picture can be dragged, and how wide it is meanwhile.
    pub(super) fn grip(&self, cx: &Cx, painter: &Painter, line: usize, p: &Picture, rect: Rect) {
        if cx.env.look != Look::Live {
            return;
        }
        let on = self.sizing.as_ref().and_then(|s| Some((s, s.on(cx.line(line))?)));
        let on = on.filter(|(_, (at, _))| *at == p.at).map(|(s, _)| s);
        let over = self.sizing.is_none() && cx.ui.rect_contains_pointer(rect.expand(4.0));
        if on.is_none() && !over {
            return;
        }
        let size = vec2(4.0, (rect.height() * 0.5).min(36.0));
        let grip = Rect::from_center_size(rect.right_center() - vec2(7.0, 0.0), size);
        painter.rect_filled(grip.expand(1.5), 4, Color32::from_black_alpha(90));
        painter.rect_filled(grip, 2, Color32::from_white_alpha(230));
        if let Some(s) = on {
            let size = format!("{} × {}", rect.width().round(), rect.height().round());
            let text = if s.width == s.usual { "Original size".to_owned() } else { size };
            let color = Color32::from_white_alpha(240);
            let text = cx.galley(&crate::ui::job(&text, 11.5, 500.0, color));
            let at = Align2::RIGHT_BOTTOM
                .anchor_size(rect.right_bottom() - vec2(16.0, 10.0), text.size());
            painter.rect_filled(at.expand2(vec2(7.0, 3.0)), 5, Color32::from_black_alpha(150));
            painter.galley(at.min, text, color);
        }
    }

    /// Shows what is at a position large. All other pictures of the note are next to it.
    pub(super) fn look_at(&self, cx: &Cx, pos: usize) -> Option<Action> {
        let (text, m) = (cx.doc.text(), cx.doc.model());
        let mut all = Vec::new();
        let mut i = 0;
        while let Some(l) = m.lines.get(i) {
            let block = &m.blocks[l.block].lines;
            if m.draws(l.block) {
                let source = m.diagram(text, l.block);
                all.extend(source.map(|s| (m.lines[block.start].start, Sight::Diagram(s))));
                i = block.end;
                continue;
            }
            let span = if l.inline() { m.span(i) } else { i..i + 1 };
            let (from, to) = (m.lines[span.start].start, m.lines[span.end - 1].end);
            if l.inline() && text[from..to].contains("![") {
                let para = m.paragraph(text, i);
                for e in inline::parse(&para.text, &m.refs) {
                    let Kind::Image { dest, .. } = &e.kind else { continue };
                    let Dest::Note { target, heading } = dest else { continue };
                    let path = file(cx.env.vault, target, heading, cx.env.note);
                    let Some(path) = path.filter(|p| cx.env.images.size(p).is_some()) else {
                        continue;
                    };
                    let at = para.to_note(e.range.start);
                    // There is more to a file than the page that is shown of it.
                    if at == pos && pdf::split(&path).is_some() {
                        let new_tab = cx.ui.input(|i| i.modifiers.command);
                        return Some(Action::Open { dest: dest.clone(), new_tab });
                    }
                    all.push((at, Sight::Picture(path)));
                }
            }
            i = span.end.max(i + 1);
        }
        let at = all.iter().position(|a| a.0 == pos)?;
        Some(Action::Look { all: all.into_iter().map(|a| a.1).collect(), at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Doc;

    #[test]
    fn pictures_are_found_and_removed() {
        let without = |text: &str| {
            let doc = Doc::new(text.to_owned());
            let pos = text.find("![").unwrap();
            let n = doc.note();
            let mut text = text.to_owned();
            for c in remove(&n, pos).changes.into_iter().rev() {
                text.replace_range(c.range, &c.text);
            }
            text
        };
        assert_eq!(without("a\n\n![[p.png|300]]\n\nb"), "a\n\n\nb");
        assert_eq!(without("a\n![Some words](p.png)"), "a");
        assert_eq!(without("see ![[p.png]] here"), "see  here");
        assert_eq!(without("- ![[p.png]]\n- b"), "- \n- b");
        assert_eq!(without("![[a.png]] ![[b.png]]"), " ![[b.png]]");
    }

    #[test]
    fn sizes_are_written_like_in_obsidian() {
        let sized = |text: &str, width| {
            let doc = Doc::new(text.to_owned());
            let edit = resize(&doc.note(), text.find("![").unwrap(), width);
            let mut text = text.to_owned();
            for c in edit.changes {
                text.replace_range(c.range, &c.text);
            }
            text
        };
        for (before, with, without) in [
            ("a ![[p.png]] b", "a ![[p.png|200]] b", "a ![[p.png]] b"),
            ("![[p.png|50]]", "![[p.png|200]]", "![[p.png]]"),
            (
                "![[d/p.png|Some words|50x40]]",
                "![[d/p.png|Some words|200]]",
                "![[d/p.png|Some words]]",
            ),
            ("![[p.png|Words]]", "![[p.png|Words|200]]", "![[p.png|Words]]"),
            ("![](p.png)", "![200](p.png)", "![](p.png)"),
            ("![50](p.png)", "![200](p.png)", "![](p.png)"),
            ("![a [b] \\] c](p.png)", "![a [b] \\] c|200](p.png)", "![a [b] \\] c](p.png)"),
            ("![a|50](<p q.png> \"t\")", "![a|200](<p q.png> \"t\")", "![a](<p q.png> \"t\")"),
        ] {
            assert_eq!(sized(before, Some(200)), with);
            assert_eq!(sized(before, None), without);
        }
        assert_eq!(width_in("Words|300"), Some(300.0));
        assert_eq!(width_in("300 x 200"), None);
        assert_eq!(width_in("300x200"), Some(300.0));
        for no in ["p.png", "5x3 grid", "", "x", "0", "-3", "1e3"] {
            assert_eq!(width_in(no), None, "{no}");
        }
    }

    #[test]
    fn a_picture_is_edited_at_its_end() {
        let at = |text: &str| {
            let doc = Doc::new(text.to_owned());
            let at = within(&doc.note(), text.find(['!', '`']).unwrap());
            format!("{}|{}", &text[..at], &text[at..])
        };
        assert_eq!(at("x ![[p.png]] y"), "x ![[p.png|]] y");
        assert_eq!(at("![a](p.png)"), "![a](p.png|)");
        assert_eq!(at("```mermaid\npie\n\"a\": 1\n```"), "```mermaid\npie|\n\"a\": 1\n```");
    }
}
