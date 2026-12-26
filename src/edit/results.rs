//! What a search finds, shown inside of a note.
//!
//! A code block with the language `query` stands for the notes that its text finds. The list is
//! always up to date, and tasks in it can be ticked.

use super::embed::INDENT;
use super::layout::Env;
use super::paint::checkbox;
use super::view::{Output, View};
use crate::common::{many, mix};
use crate::md::{self, Dest};
use crate::moves::Text;
use crate::render::Action;
use crate::search::{Found, Query, Snippet, Sort};
use crate::tasks;
use crate::theme::{self, Palette};
use crate::ui::{job, search};
use crate::vault::{Note, Vault, stem};
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Sense, Ui, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// More would be a wall of text instead of an overview. The rest is in the search panel.
const NOTES: usize = 20;
const LINES: usize = 5;

/// A note that was found, with the lines that matter.
pub struct Hit {
    pub path: PathBuf,
    pub lines: Vec<Place>,
    /// How many lines were left out.
    pub more: usize,
}

pub struct Place {
    line: Range<usize>,
    /// What to select when the note is opened here.
    at: Range<usize>,
    /// The character in the box of a task.
    pub mark: Option<char>,
    pub snippet: Snippet,
}

/// What a search finds that is written in a note.
#[derive(Default)]
pub struct Answer {
    pub hits: Vec<Hit>,
    /// How many notes there are. Not all of them have to be in the list.
    pub count: usize,
    pub error: Option<String>,
}

/// It is kept for as long as no note changes.
pub(super) struct Kept {
    key: u64,
    /// The frame it was needed in last.
    pub frame: u64,
    height: f32,
    answer: Answer,
}

impl Hit {
    fn new(note: &Note, found: Found) -> Self {
        // Properties say what a note is, which is already known if it was found by them.
        let front = md::front_matter(&note.text).1;
        let mut lines: Vec<_> = found.lines.iter().filter(|l| l.start >= front).collect();
        let more = lines.len().saturating_sub(LINES + 1).min(lines.len());
        let more = if more > 0 { more + 1 } else { 0 };
        lines.truncate(lines.len() - more);
        let lines = lines.into_iter().map(|l| {
            let mut snippet = Snippet::new(&note.text, l);
            if matches!(&snippet.marks[..], [m] if m.len() == snippet.text.len()) {
                // Nothing stands out if everything does.
                snippet.marks.clear();
            }
            let mark = md::task_mark(&note.text[l.start..l.end]).map(|t| t.1);
            let at = l.marks.first().cloned().unwrap_or(l.start..l.start);
            Place { line: l.start..l.end, at, mark, snippet }
        });
        Self { lines: lines.collect(), path: found.path, more }
    }
}

impl Answer {
    pub fn new(vault: &Vault, query: &str, note: &Path) -> Self {
        let query = match Query::parse(query, false) {
            Ok(q) => q,
            Err(e) => return Self { error: Some(e), ..Default::default() },
        };
        let mut found = query.run(vault, Sort::Name);
        // The note that asks has the words in it, but that is not what it asks for.
        found.retain(|f| f.path != note);
        let count = found.len();
        // One more note takes no more room than the line that would say so.
        let shown = if count <= NOTES + 1 { count } else { NOTES };
        let hits = found.into_iter().take(shown);
        let hits = hits.filter_map(|f| Some(Hit::new(vault.notes.get(&f.path)?, f))).collect();
        Self { hits, count, error: None }
    }
}

/// Draws rows below each other.
struct Rows<'a> {
    ui: &'a Ui,
    p: &'a Palette,
    id: Id,
    left: f32,
    right: f32,
    y: f32,
    view: Rect,
}

impl Rows<'_> {
    /// A row with a text, which is as high as the text needs. Returns the place of the text too.
    fn row(
        &mut self,
        salt: impl egui::AsIdSalt,
        inset: f32,
        mut text: LayoutJob,
        rows: usize,
        gap: f32,
    ) -> (Response, Rect) {
        let left = self.left + inset;
        text.wrap = TextWrapping {
            max_width: (self.right - left).max(40.0),
            max_rows: rows,
            ..Default::default()
        };
        let label = text.text.clone();
        let galley = self.ui.fonts_mut(|f| f.layout_job(text));
        let at = Rect::from_min_size(pos2(left, self.y + gap), galley.size());
        let rect = at.expand2(vec2(4.0, gap)).intersect(self.view);
        let r = self.ui.interact(rect, self.id.with(salt), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &label));
        if at.intersects(self.view) {
            if r.hovered() {
                let fill = self.p.hover.gamma_multiply(0.7);
                self.ui.painter().rect_filled(rect, CornerRadius::same(5), fill);
            }
            self.ui.painter().galley(at.min, galley, self.p.text);
        }
        self.y = at.bottom() + gap;
        (r.on_hover_cursor(CursorIcon::PointingHand), at)
    }
}

impl View {
    /// Shows what a query finds. Returns how high that is, and whether the query was clicked to
    /// change it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn results(
        &mut self,
        ui: &Ui,
        id: Id,
        at: Pos2,
        width: f32,
        view: Rect,
        query: &str,
        env: &Env,
        out: &mut Output,
    ) -> (f32, bool) {
        let key = mix((env.notes, env.note, &env.vault.root));
        let frame = self.frame();
        if self.answers.get(query).is_none_or(|a| a.key != key) {
            let answer = Answer::new(env.vault, query, env.note);
            // It is about as high as before.
            let height = self.answers.get(query).map_or(0.0, |k| k.height);
            self.answers.insert(query.to_owned(), Kept { key, frame, height, answer });
        }
        let Some(kept) = self.answers.get_mut(query) else { return (0.0, false) };
        kept.frame = frame;
        let answer = &kept.answer;

        let (p, size) = (env.palette, env.size);
        let small = size * 0.84;
        let new_tab = |r: &Response| r.middle_clicked() || ui.input(|i| i.modifiers.command);
        let clicked = |r: &Response| r.clicked() || r.middle_clicked();
        // Nothing here moves the cursor of the note around it. The height is that of the last
        // frame, which is as good as any for this.
        let whole = Rect::from_min_size(at, vec2(width, kept.height)).intersect(view);
        ui.interact(whole, id, Sense::click_and_drag());
        let mut rows = Rows { ui, p, id, left: at.x + INDENT, right: at.x + width, y: at.y, view };

        // What was asked for, and how much there is.
        let row = (small * 1.6).round();
        let one = query.split_whitespace().collect::<Vec<_>>().join(" ");
        let count = match &answer.error {
            None if answer.count > 0 => many(answer.count, "note"),
            _ => String::new(),
        };
        let count = ui.fonts_mut(|f| f.layout_job(job(&count, small, 450.0, p.faint)));
        let mut text = job(&one, small, 550.0, p.faint);
        let room = width - INDENT - small * 1.6 - count.size().x - 16.0;
        text.wrap = TextWrapping::truncate_at_width(room.max(1.0));
        let text = ui.fonts_mut(|f| f.layout_job(text));
        let y = at.y + row / 2.0;
        let head =
            Rect::from_min_size(pos2(rows.left, at.y), vec2(small * 1.6 + text.size().x, row));
        let edit = env.look == super::Look::Live && env.depth == 0;
        let r = ui.interact(head, id.with("query"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &one));
        let color = if r.hovered() { p.accent } else { p.faint };
        let font = theme::icons(small * 1.1);
        let glyph = icon::MAGNIFYING_GLASS;
        ui.painter().text(pos2(head.left(), y), Align2::LEFT_CENTER, glyph, font, color);
        let place = pos2(head.left() + small * 1.6, y - text.size().y / 2.0);
        ui.painter().galley_with_override_text_color(place, text, color);
        let about = if edit { "Change what is looked for" } else { "Show in the search panel" };
        let r = r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(about);
        let change = r.clicked() && edit;
        let mut panel = r.clicked() && !edit;
        let place = pos2(at.x + width - count.size().x, y - count.size().y / 2.0);
        let r = ui.interact(
            Rect::from_min_size(place, count.size()).expand2(vec2(6.0, 4.0)),
            id.with("count"),
            Sense::click(),
        );
        let color = if r.hovered() { p.accent } else { p.faint };
        ui.painter().galley_with_override_text_color(place, count, color);
        let r = r.on_hover_cursor(CursorIcon::PointingHand);
        panel |= r.on_hover_text("Show in the search panel").clicked();
        rows.y += row + 4.0;

        let faint = |text: &str| job(text, size * 0.9, 420.0, p.faint);
        if let Some(e) = &answer.error {
            rows.row("error", 0.0, faint(e), 2, 2.0);
        } else if answer.hits.is_empty() {
            rows.row("none", 0.0, faint("Nothing found"), 1, 2.0);
        }
        for (n, hit) in answer.hits.iter().enumerate() {
            if n > 0 && (!hit.lines.is_empty() || !answer.hits[n - 1].lines.is_empty()) {
                rows.y += 5.0;
            }
            let name = stem(&hit.path);
            let mut plain = theme::text(size * 0.97, 500.0, false, p.accent);
            // Names of folders are smaller and still stand on the same line.
            plain.line_height = None;
            let mut text = LayoutJob::default();
            theme::append(&mut text, &name, 0.0, plain);
            if let Some(dir) = hit.path.parent().filter(|d| !d.as_os_str().is_empty()) {
                let mut f = theme::text(small * 0.95, 400.0, false, p.faint);
                f.line_height = None;
                text.append(&crate::vault::slashed(dir), 10.0, f);
            }
            let (r, place) = rows.row((n, "note"), 0.0, text, 1, 3.0);
            let target = format!("/{}", hit.path.to_string_lossy());
            let dest = Dest::Note { target, heading: None };
            if r.hovered() {
                out.hover = Some((dest.clone(), place));
            }
            if clicked(&r) {
                out.actions.push(Action::Open { dest, new_tab: new_tab(&r) });
            }
            for (k, l) in hit.lines.iter().enumerate() {
                let done = l.mark.is_some_and(|m| m != ' ');
                let (usual, strong) = if done { (p.faint, p.faint) } else { (p.muted, p.text) };
                let mut text = LayoutJob::default();
                let snippet = l.snippet.clone().with_days(env.ticking.today);
                // What was looked for stands out only a little. This is a list to work with.
                search::pieces(&snippet.text, &snippet.marks, |piece, mark| {
                    let bold = mark.is_some() || snippet.heading;
                    let color = if mark.is_some() { strong } else { usual };
                    let weight = if bold { 600.0 } else { 420.0 };
                    let mut f = theme::text(size * 0.92, weight, false, color);
                    if done {
                        f.strikethrough = egui::Stroke::new(1.0, p.faint);
                    }
                    theme::append(&mut text, piece, 0.0, f);
                });
                let top = rows.y;
                let inset = if l.mark.is_some() { size * 1.55 } else { 0.0 };
                let (r, _) = rows.row((n, k), inset, text, 2, 2.0);
                if clicked(&r) {
                    let (path, at) = (hit.path.clone(), l.at.clone());
                    out.actions.push(Action::Place { path, at, new_tab: new_tab(&r) });
                }
                let Some(mark) = l.mark else { continue };
                let side = (size * 1.06).round();
                let middle = top + 2.0 + (size * 0.92 * 1.55).round() / 2.0;
                let square = Rect::from_center_size(
                    pos2(rows.left + side / 2.0, middle.round()),
                    vec2(side, side),
                );
                let near = square.expand(4.0).intersect(view);
                let r = ui.interact(near, id.with((n, k, "box")), Sense::click());
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, done, &snippet.text)
                });
                if square.intersects(view) {
                    checkbox(ui.painter(), square, mark, 1.0, r.hovered(), p);
                }
                if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    out.texts.extend(ticked(env, &hit.path, &l.line, !done));
                }
            }
            if hit.more > 0 {
                let text = faint(&many(hit.more, "more line"));
                let (r, _) = rows.row((n, "more"), 0.0, text, 1, 1.0);
                if clicked(&r) {
                    let target = format!("/{}", hit.path.to_string_lossy());
                    let dest = Dest::Note { target, heading: None };
                    out.actions.push(Action::Open { dest, new_tab: new_tab(&r) });
                }
            }
        }
        let rest = answer.count - answer.hits.len();
        if rest > 0 {
            rows.y += 5.0;
            let (r, _) = rows.row("rest", 0.0, faint(&many(rest, "more note")), 1, 1.0);
            panel |= r.clicked();
        }
        if panel {
            out.actions.push(Action::Search(one));
        }
        let height = rows.y - at.y;
        kept.height = height;
        let line = Rect::from_min_size(at, vec2(3.0, height));
        ui.painter().rect_filled(line, CornerRadius::same(2), p.accent.gamma_multiply(0.5));
        (height, change)
    }
}

/// The note of a task after ticking it, or after taking that back.
fn ticked(env: &Env, path: &Path, line: &Range<usize>, done: bool) -> Option<Text> {
    let before = &env.vault.notes.get(path)?.text;
    let (changes, _) = tasks::toggle(before.get(line.clone())?, done, env.ticking)?;
    let mut after = before.clone();
    after.replace_range(line.clone(), &tasks::apply(&before[line.clone()], &changes));
    Some(Text { path: path.to_owned(), before: before.clone(), after })
}
