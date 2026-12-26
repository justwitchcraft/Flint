//! Pictures and diagrams in a note, for the mouse.

use super::blocks::Role;
use super::inline::{self, Kind};
use super::ops::{self, Note};
use super::view::{Cx, View};
use crate::buffer::{Change, Edit, Sel};
use crate::md::Dest;
use crate::render::{Action, Sight, is_image};
use eframe::egui::{Vec2, vec2};
use std::ops::Range;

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
                    if let Kind::Image { dest: Dest::Note { target, .. }, .. } = &e.kind
                        && is_image(target)
                        && let Some(file) = cx.env.vault.resolve_file(target, cx.env.note)
                        && let path = cx.env.vault.abs(&file)
                        && cx.env.images.size(&path).is_some()
                    {
                        all.push((para.to_note(e.range.start), Sight::Picture(path)));
                    }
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
