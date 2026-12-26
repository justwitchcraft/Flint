//! Notes, parts of notes and files that are shown inside of a note.

use super::blocks::{Model, Role};
use super::doc::Doc;
use super::layout::{Embed, Env, Laid};
use super::shown::Look;
use super::view::{Cx, Output, View};
use crate::common::mix;
use crate::moves::Text;
use crate::render::{Action, is_image, same_heading};
use crate::theme;
use crate::vault::{Vault, name, stem};
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Sense, Ui, pos2,
    text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::md::Dest;

/// Notes can show notes that show notes, but not without end.
const DEEPEST: u8 = 3;
/// Space for the line at the left of an embedded note.
pub(super) const INDENT: f32 = 16.0;

/// The lines a name like `Heading`, `^block` or `[^footnote]` in a link stands for.
fn lines(doc: &Doc, name: &str) -> Option<Range<usize>> {
    let (m, text) = (doc.model(), doc.text());
    let name = name.rsplit('#').next().unwrap_or(name).trim();
    if name.starts_with("[^") {
        let about = |l: &super::blocks::Line| {
            let label = text[l.marker..l.content].trim().trim_end_matches(':');
            l.role == Role::Footnote && label.eq_ignore_ascii_case(name)
        };
        let i = m.lines.iter().position(about)?;
        // Paragraphs that are set in belong to the footnote as well.
        let more = |i: &usize| {
            let l = &m.lines[*i];
            l.role == Role::Blank || text[l.range()].starts_with([' ', '\t'])
        };
        let first = m.blocks[m.lines[i].block].lines.end;
        let end = (first..m.lines.len()).take_while(more).last().map_or(first, |i| i + 1);
        let last = (i..end).rev().find(|i| m.lines[*i].role != Role::Blank);
        return Some(i..last.unwrap_or(i) + 1);
    }
    let Some(id) = name.strip_prefix('^') else {
        let found = super::headings(doc).into_iter().find(|h| same_heading(&h.text, name))?;
        let i = m.line_of(found.pos);
        return Some(i..m.section(i).end.max(i + 1));
    };
    let mark = format!("^{id}");
    let ends = |l: &&super::blocks::Line| {
        let body = text[l.range()].trim_end();
        body.strip_suffix(&mark).is_some_and(|b| b.is_empty() || b.ends_with([' ', '\t', '>']))
    };
    let line = m.lines.iter().find(ends)?;
    let i = m.line_of(line.start);
    if text[line.content..line.end].trim() != mark {
        return Some(block(m, i));
    }
    // On a line of its own, the name belongs to everything right before it.
    let last = (0..i).rev().find(|i| m.lines[*i].role != Role::Blank)?;
    let list = |i: &usize| m.lines[*i].depth > 0 || m.lines[*i].role == Role::Blank;
    let first = match &m.lines[last] {
        l if l.quote != 0 => m.quotes[*m.quotes_of(last).first()?].lines.start,
        l if l.depth > 0 => (0..last).rev().take_while(list).last().unwrap_or(last),
        l => m.blocks[l.block].lines.start,
    };
    Some(first..last + 1)
}

/// The paragraph, table or list item with everything below it that a line belongs to.
pub fn block(m: &Model, i: usize) -> Range<usize> {
    let lines = m.blocks[m.lines[i].block].lines.clone();
    let first = lines.start;
    if matches!(m.lines[first].role, Role::Item(_)) {
        first..m.section(first).end.max(lines.end)
    } else {
        lines
    }
}

/// The part of a note that a link with a heading or the name of a block leads to.
pub fn part(doc: &Doc, name: &str) -> Option<Range<usize>> {
    let (lines, m) = (lines(doc, name)?, doc.model());
    Some(m.lines[lines.start].start..m.lines[lines.end - 1].end)
}

/// All of a note but its properties, and but a heading that only repeats its name.
fn body(doc: &Doc, title: &str) -> Range<usize> {
    let m = doc.model();
    let blank = |i: &usize| m.lines[*i].role == Role::Blank;
    let front = |i: &usize| matches!(m.lines[*i].role, Role::Front | Role::Property);
    let mut i = (0..m.lines.len()).take_while(front).count();
    i += (i..m.lines.len()).take_while(blank).count();
    let headed = m.lines.get(i).is_some_and(|l| matches!(l.role, Role::Heading(_)));
    if headed && doc.title().is_some_and(|t| same_heading(&t, title)) {
        i += 1;
        i += (i..m.lines.len()).take_while(blank).count();
    }
    // What has nothing else is shown as it is.
    m.lines.get(i).map_or(0, |l| l.start)..doc.len()
}

/// What is shown of a note, or of the part with a name, inside of another one. A name that is not
/// there any more does not hide the rest.
pub fn shown_part(whole: &Doc, path: &Path, name: Option<&str>) -> Range<usize> {
    name.and_then(|n| part(whole, n)).unwrap_or_else(|| body(whole, &stem(path)))
}

/// A note, or a part of one, with a view of its own.
pub struct Inner {
    pub path: PathBuf,
    /// The heading or block, if this is not about all of the note.
    name: Option<String>,
    /// The text of the whole note this was made from, and which part of it is shown.
    whole: String,
    part: Range<usize>,
    pub doc: Doc,
    pub view: View,
}

impl Inner {
    /// `None` if there is no such note.
    pub fn new(vault: &Vault, id: Id, path: &Path, name: Option<&str>) -> Option<Self> {
        let whole = vault.notes.get(path)?.text.clone();
        let doc = Doc::new(whole.clone());
        let part = shown_part(&doc, path, name);
        let doc = if part == (0..whole.len()) { doc } else { Doc::new(whole[part.clone()].into()) };
        let mut view = View::new(id, &doc);
        view.fold_marked(&doc);
        let name = name.map(str::to_owned);
        Some(Self { path: path.to_owned(), name, whole, part, doc, view })
    }

    /// Text that belongs to no note.
    pub fn loose(id: Id, text: &str) -> Self {
        let doc = Doc::new(text.to_owned());
        let view = View::new(id, &doc);
        let (whole, part) = (text.to_owned(), 0..text.len());
        Self { path: PathBuf::new(), name: None, whole, part, doc, view }
    }

    /// True if all of the note is shown because there is no part with the name in the link.
    pub fn lost(&self) -> bool {
        let part = self.name.as_deref().map(|n| part(&Doc::new(self.whole.clone()), n));
        matches!(part, Some(None))
    }

    /// Takes over a new text of the note. Returns false if the note is gone.
    pub fn refresh(&mut self, vault: &Vault, now: f64) -> bool {
        let Some(note) = vault.notes.get(&self.path) else { return false };
        if note.text != self.whole {
            let whole = Doc::new(note.text.clone());
            self.part = shown_part(&whole, &self.path, self.name.as_deref());
            self.whole = note.text.clone();
            self.doc.replace(&self.whole[self.part.clone()], now);
        }
        true
    }

    /// Draws all of it at a place inside of something else. Returns how high it is.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        view: Rect,
        env: &mut Env,
        out: &mut Output,
    ) -> f32 {
        let path = self.path.clone();
        let mut within = Env {
            vault: env.vault,
            images: env.images,
            palette: env.palette,
            size: env.size,
            line_width: env.line_width,
            note: &path,
            look: Look::Read,
            revision: env.revision,
            notes: env.notes,
            depth: env.depth + 1,
            ticking: env.ticking,
            spelling: None,
        };
        let mut found = Output::default();
        let height = self.view.inset(ui, area, view, &mut self.doc, &mut within, &mut found);
        if found.edited {
            out.texts.extend(self.changed());
        }
        // Links are read from the note they are in.
        out.actions.extend(found.actions.into_iter().map(|a| match a {
            Action::Open { dest, new_tab } => {
                Action::Open { dest: env.vault.rooted(dest, &path), new_tab }
            }
            a => a,
        }));
        if let Some((dest, link)) = found.hover {
            out.hover = Some((env.vault.rooted(dest, &path), link));
        }
        if let Some(mut asked) = found.asked {
            asked.at += if asked.path == path { self.part.start } else { 0 };
            out.asked = Some(asked);
        }
        out.texts.append(&mut found.texts);
        out.go = found.go.or(out.go.take());
        height
    }

    /// What the note has to become after something was changed here, such as a ticked box.
    fn changed(&mut self) -> Option<Text> {
        let text = self.doc.text();
        if text == &self.whole[self.part.clone()] {
            return None;
        }
        let (before, mut after) = (self.whole.clone(), self.whole.clone());
        after.replace_range(self.part.clone(), text);
        Some(Text { path: self.path.clone(), before, after })
    }
}

/// An embedded note that belongs to a place in the note around it.
pub(super) struct Held {
    pub about: u64,
    /// The frame it was drawn in last.
    pub frame: u64,
    pub inner: Box<Inner>,
}

/// What stands for things that cannot be shown.
struct Chip<'a> {
    glyph: &'a str,
    text: &'a str,
    detail: &'a str,
}

impl Chip<'_> {
    fn show(&self, ui: &Ui, id: Id, at: Pos2, width: f32, env: &Env) -> (Response, f32) {
        let (p, size) = (env.palette, env.size * 0.92);
        let layout = |text: &str, size: f32, color, room: f32| {
            let mut job = crate::ui::job(text, size, 450.0, color);
            job.wrap = TextWrapping::truncate_at_width(room.max(1.0));
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let detail = layout(self.detail, size * 0.85, p.faint, width * 0.4);
        let gap = if self.detail.is_empty() { 0.0 } else { 12.0 };
        let around = 12.0 + size * 1.6 + gap + detail.size().x + 14.0;
        let text = layout(self.text, size, p.text, width - around);
        let size = vec2(around + text.size().x, (size * 2.3).round());
        let rect = Rect::from_min_size(at, size);
        let r = ui.interact(rect, id, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, self.text));
        let fill = if r.hovered() { p.hover } else { p.inset };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        let y = rect.center().y;
        let font = theme::icons(env.size * 1.05);
        let at = pos2(rect.left() + 12.0, y);
        ui.painter().text(at, Align2::LEFT_CENTER, self.glyph, font, p.accent);
        let x = rect.left() + 12.0 + env.size * 0.92 * 1.6;
        ui.painter().galley(pos2(x, y - text.size().y / 2.0), text, p.text);
        let at = pos2(rect.right() - 14.0 - detail.size().x, y - detail.size().y / 2.0);
        ui.painter().galley(at, detail, p.faint);
        (r.on_hover_cursor(CursorIcon::PointingHand), rect.height())
    }
}

/// Symbol and kind of a file that is not shown.
pub fn file_kind(target: &str) -> (&'static str, String) {
    let ext = target.rsplit_once('.').map_or(String::new(), |e| e.1.to_uppercase());
    let glyph = match ext.as_str() {
        "PDF" => icon::FILE_PDF,
        "MP3" | "WAV" | "M4A" | "OGG" | "FLAC" | "3GP" | "OPUS" => icon::MUSIC_NOTE,
        "MP4" | "WEBM" | "OGV" | "MOV" | "MKV" => icon::FILM_STRIP,
        _ => icon::PAPERCLIP,
    };
    (glyph, ext)
}

impl View {
    /// Draws what is shown inside this note below the lines that ask for it. Returns the line of
    /// a search that is to be changed.
    pub(super) fn embeds(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        origin: Pos2,
        lines: &[(usize, Rc<Laid>)],
        env: &mut Env,
        out: &mut Output,
    ) -> Option<usize> {
        let mut change = None;
        for (i, laid) in lines {
            let mut y = origin.y + self.top_of(*i) + laid.height;
            for (n, what) in laid.embeds.iter().enumerate() {
                let at = pos2(origin.x + laid.inset, y + 4.0);
                let width = self.width() - laid.inset;
                let height = match what {
                    Embed::File(dest, alt) => {
                        self.embed(ui, (*i, n), at, width, view, (dest, alt), env, out)
                    }
                    Embed::Results(query) => {
                        let id = self.id.with((*i, n));
                        let shown = self.results(ui, id, at, width, view, query, env, out);
                        change = change.or(shown.1.then_some(*i));
                        shown.0
                    }
                };
                let height = (height + 8.0).ceil();
                if self.embed_height(*i, n, height) {
                    ui.request_repaint();
                }
                y += height;
            }
        }
        change
    }

    #[allow(clippy::too_many_arguments)]
    fn embed(
        &mut self,
        ui: &mut Ui,
        spot: (usize, usize),
        at: Pos2,
        width: f32,
        view: Rect,
        (dest, alt): (&Dest, &str),
        env: &mut Env,
        out: &mut Output,
    ) -> f32 {
        let id = self.id.with(spot);
        let open = |r: &Response, out: &mut Output| {
            let new_tab = r.middle_clicked() || ui.input(|i| i.modifiers.command);
            if r.clicked() || r.middle_clicked() {
                out.actions.push(Action::Open { dest: dest.clone(), new_tab });
            }
        };
        let Dest::Note { target, heading } = dest else {
            // Opening a note never loads anything from the internet.
            let Dest::Url(url) = dest else { return 0.0 };
            let host = url.split("://").nth(1).and_then(|u| u.split('/').next()).unwrap_or("");
            let text = if alt.trim().is_empty() { url } else { alt };
            let chip = Chip { glyph: icon::IMAGE, text, detail: host };
            let (r, height) = chip.show(ui, id, at, width, env);
            open(&r, out);
            r.on_hover_text(url);
            return height;
        };
        let note = env.vault.resolve(target, env.note);
        // A note cannot be in itself, but one of its sections can.
        let note = note.filter(|n| n != env.note || heading.is_some());
        let Some(path) = note.filter(|_| env.depth < DEEPEST) else {
            let file = env.vault.resolve_file(target, env.note);
            let (glyph, ext) = file_kind(target);
            let shown = file.as_deref().map_or(target.clone(), name);
            let chip = match &file {
                Some(_) if is_image(target) => {
                    Chip { glyph: icon::IMAGE_BROKEN, text: &shown, detail: "Cannot be shown" }
                }
                Some(_) => Chip { glyph, text: &shown, detail: &ext },
                None => Chip { glyph: icon::FILE_DASHED, text: &shown, detail: "Not found" },
            };
            let (r, height) = chip.show(ui, id, at, width, env);
            open(&r, out);
            return height;
        };

        let now = ui.input(|i| i.time);
        let (name, about) = (heading.as_deref(), mix((&path, heading)));
        // The view inside is taken out for as long as it is drawn.
        let held = self.inner.remove(&spot).filter(|h| h.about == about);
        let inner = held.map(|h| h.inner);
        let inner = inner.or_else(|| Inner::new(env.vault, id, &path, name).map(Box::new));
        let Some(mut inner) = inner else { return 0.0 };
        inner.refresh(env.vault, now);

        let p = env.palette;
        let size = env.size * 0.84;
        let row = (size * 1.6).round();
        let (left, title) = (at.x + INDENT, stem(&path));
        let bar = Rect::from_min_size(pos2(left, at.y), vec2(width - INDENT, row));
        let mut job = crate::ui::job(&title, size, 550.0, p.faint);
        job.wrap = TextWrapping::truncate_at_width((bar.width() - size * 1.6).max(1.0));
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let text = Rect::from_min_size(bar.min, vec2(size * 1.6 + galley.size().x, row));
        let r = ui.interact(text, id.with("title"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &title));
        let r = r.on_hover_cursor(CursorIcon::PointingHand);
        let color = if r.hovered() { p.accent } else { p.faint };
        let y = text.center().y;
        let (font, glyph) = (theme::icons(size * 1.1), icon::FILE_TEXT);
        ui.painter().text(pos2(left, y), Align2::LEFT_CENTER, glyph, font, color);
        let at_text = pos2(left + size * 1.6, y - galley.size().y / 2.0);
        ui.painter().galley_with_override_text_color(at_text, galley, color);
        open(&r, out);

        let begin = pos2(left, at.y + row + 2.0);
        let area = Rect::from_min_size(begin, vec2(width - INDENT, 0.0));
        let height = inner.show(ui, area, view, env, out);
        self.hold(spot, about, inner);

        let height = row + 2.0 + height;
        let line = Rect::from_min_size(at, vec2(3.0, height));
        ui.painter().rect_filled(line, CornerRadius::same(2), p.accent.gamma_multiply(0.5));
        height
    }

    /// Shows all of a text at a place inside of something else, without scrolling. Returns how
    /// high it is.
    fn inset(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        view: Rect,
        doc: &mut Doc,
        env: &mut Env,
        out: &mut Output,
    ) -> f32 {
        let (at, width) = (area.min, area.width());
        let area = Rect::from_min_size(at, vec2(width, self.text_height())).intersect(view);
        let response = ui.interact(area, self.id, Sense::click_and_drag());
        let version = doc.version();
        let now = ui.input(|i| i.time);
        let mut cx = Cx { ui, doc, env, now, room: view.height() };
        self.flat = true;
        self.begin(&cx, width);
        self.pointer(&mut cx, &response, at, view, out);
        self.keyboard(&mut cx, &response, out);
        self.aim = None;
        let mut lines = Vec::new();
        for _ in 0..4 {
            lines.clear();
            let first = self.line_at((view.top() - at.y).max(0.0));
            let mut y = at.y + self.top_of(first);
            for i in first..cx.doc.model().lines.len() {
                if y >= view.bottom() {
                    break;
                }
                if !self.gone(i) {
                    let laid = self.laid(&mut cx, i);
                    y = at.y + self.top_of(i) + self.line_height(i);
                    lines.push((i, laid));
                }
            }
            if !self.settle() {
                break;
            }
        }
        self.paint(&mut cx, at, view, &lines, false, out);
        out.edited |= cx.doc.version() != version;
        self.begin(&cx, width);
        self.refine(&mut cx);
        self.embeds(ui, view, at, &lines, env, out);
        self.tidy_up();
        self.text_height()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stand_for_parts_of_a_note() {
        let text = "---\na: b\n---\nTop ^top\n\n# One\ntext\nmore ^two\n\n## Deep\n- a\n- b ^item\n    - c\n\n  d\n- e\n\n^list\n\n# Two\n| a |\n|---|\n| b |\n\n^table\n\n> q\n> r\n\n^quote\n\nlast ^x-1";
        let doc = Doc::new(text.to_owned());
        let part = |name: &str| part(&doc, name).map(|r| &text[r]);
        assert_eq!(part("^top"), Some("Top ^top"));
        assert_eq!(part("^two"), Some("text\nmore ^two"));
        assert_eq!(part("^item"), Some("- b ^item\n    - c\n\n  d"));
        assert_eq!(part("^list"), Some("- a\n- b ^item\n    - c\n\n  d\n- e"));
        assert_eq!(part("^table"), Some("| a |\n|---|\n| b |"));
        assert_eq!(part("^quote"), Some("> q\n> r"));
        assert_eq!(part("^x-1"), Some("last ^x-1"));
        assert_eq!(part("One#Deep").unwrap().lines().next(), Some("## Deep"));
        assert!(part("one").unwrap().ends_with("^list"));
        assert_eq!(part("^wo"), None);
        assert_eq!(part("Three"), None);
        let text = "a[^1]\n\n[^1]: One\ntwo\n\n    three\n\n[^b]: four\n\nfive";
        let doc = Doc::new(text.to_owned());
        let part = |name: &str| super::part(&doc, name).map(|r| &text[r]);
        assert_eq!(part("[^1]"), Some("[^1]: One\ntwo\n\n    three"));
        assert_eq!(part("[^B]"), Some("[^b]: four"));
        assert_eq!(part("[^2]"), None);
        let body = |text: &str| {
            let doc = Doc::new(text.to_owned());
            text[super::body(&doc, "Beds")].to_owned()
        };
        assert_eq!(body("---\na: b\n---\n\n# Beds\n\ntext"), "text");
        assert_eq!(body("# Other\ntext"), "# Other\ntext");
        assert_eq!(body("---\na: b\n---"), "---\na: b\n---");
        assert_eq!(body(""), "");
    }
}
