//! The editor widget: knows where every line is, what is visible and how it scrolls.

use super::blocks::{BlockKind, Line, Role};
use super::doc::Doc;
use super::embed::{Held, Inner};
use super::input::Go;
use super::layout::{self, Env, Laid, Layouter, STEP, heading_scale, row_height};
use super::ops::{self, Note};
use super::picture::Sizing;
use super::results::Kept;
use super::shown::Look;
use super::{table, typos};
use crate::buffer::{self, Edit, Sel};
use crate::code::{self, Carry};
use crate::common::mix;
use crate::math::Formula;
use crate::md::Dest;
use crate::moves::Text;
use crate::props;
use crate::render::Action;
use crate::spell::Spelling;
use eframe::egui::{
    self, Galley, Id, Pos2, Rect, Response, ScrollArea, Sense, Ui, UiBuilder, Vec2, pos2,
    scroll_area::State as Scrolled,
    text::{CCursor, LayoutJob},
    vec2,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Room above the title.
const TOP: f32 = 30.0;
/// Least room beside the text, where heading marks and fold arrows go, and what is left of it on
/// narrow pages.
const SIDE: f32 = 52.0;
const SIDE_NARROW: f32 = 30.0;
/// Time spent per frame on measuring lines that are not visible yet.
const SPARE: Duration = Duration::from_millis(2);
/// Seconds a jump to another place takes.
const GLIDE: f64 = 0.22;

/// Keys are hashes already, so maps need not hash them again.
#[derive(Default)]
struct Same(u64);

impl Hasher for Same {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0 = mix(bytes);
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

type Keyed<T> = HashMap<u64, T, BuildHasherDefault<Same>>;

#[derive(Clone, Copy, Debug)]
struct Slot {
    /// Hash of everything the looks of the line depend on, except for the cursor.
    key: u64,
    height: f32,
    /// The height was measured, not estimated.
    exact: bool,
    /// Inside a folded section.
    hidden: bool,
}

/// Sizes and places of all lines.
#[derive(Default)]
struct Geo {
    /// The text version, surroundings and folds that everything here belongs to.
    key: (u64, u64, u64),
    shared: u64,
    width: f32,
    slots: Vec<Slot>,
    /// Top of every line, and the end of the text.
    tops: Vec<f32>,
    stale: bool,
    carry: HashMap<usize, Carry>,
    /// Finished layouts and the frame they were last used in.
    laid: Keyed<(Rc<Laid>, u64)>,
    known: Keyed<f32>,
    embeds: Keyed<f32>,
    tables: HashMap<u64, Arc<Vec<f32>>>,
    frame: u64,
    /// First line that may still need measuring.
    todo: usize,
}

/// Where a view was, to come back to later.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub anchor: usize,
    pub head: usize,
    /// First visible line and how far below the top edge it was.
    top: usize,
    y: f32,
    folds: Vec<usize>,
}

impl Place {
    /// A place in a file that has pages.
    pub fn on_page((page, y): (usize, f32)) -> Self {
        Self { top: page, y, ..Default::default() }
    }

    pub fn page(&self) -> (usize, f32) {
        (self.top, self.y)
    }
}

/// What keeps its place on the screen while things around it change size.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Mark {
    pub pos: usize,
    /// Top of the line at `pos`, from the top of the visible part.
    pub y: f32,
}

/// Where the view should go.
#[derive(Clone, Copy, Debug)]
pub(super) enum Aim {
    /// As far as needed to see the cursor.
    Cursor,
    /// To a position. Remembers when the movement began and how far away it was.
    Place(usize, Option<(f64, f32)>),
}

/// A position in the text that was found by its place on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub pos: usize,
    pub row_end: bool,
}

/// One view of a note, with its own cursors, scroll position and folded sections.
pub struct View {
    pub id: Id,
    pub sels: Vec<Sel>,
    /// Version of the text that all positions here refer to.
    seen: u64,
    /// Starts of the lines whose sections are folded.
    pub folds: Vec<usize>,
    /// Places where symbols are shown.
    pub(super) points: Vec<usize>,
    /// Nothing was done here yet, so the note looks finished even around the cursor.
    pub(super) calm: bool,
    /// The caret sits at the end of a wrapped row instead of the start of the next one.
    pub(super) row_end: bool,
    /// Column each cursor aims for while moving up and down.
    pub(super) goals: Vec<f32>,
    pub(super) press: Option<super::input::Press>,
    /// Time, place and number of the last clicks.
    pub(super) clicks: (f64, Pos2, u32),
    /// The selection was made with the mouse, so symbols stay hidden.
    pub(super) by_mouse: bool,
    /// The selection that was handed to the desktop last.
    pub(super) offered: Vec<Sel>,
    /// Time of the last activity, which keeps the caret from blinking.
    pub(super) active: f64,
    /// Text an input method is still composing.
    pub(super) preedit: String,
    /// The task that was clicked last and when.
    pub(super) toggled: (usize, f64),
    /// A place in the table that was edited last, until its columns are lined up.
    pub(super) table: Option<usize>,
    /// Tables are shown as tables.
    pub(super) live: bool,
    /// The code block that was copied last and when.
    pub(super) copied: Option<(usize, f64)>,
    /// Search results, painted behind the text, and the current one.
    pub matches: Vec<Range<usize>>,
    pub current: Option<usize>,
    /// Keeps the cursor in the middle of the window.
    pub typewriter: bool,
    /// The link that was under the last right click.
    pub clicked: Option<Dest>,
    /// The picture that was under it: where it is written, and all pictures of the note.
    pub sight: Option<(usize, Action)>,
    /// A picture whose edge is being dragged.
    pub(super) sizing: Option<Sizing>,
    /// When an edge was taken last.
    pub(super) sized: f64,
    /// Something is being dragged over the text and is here now.
    pub drop: Option<Pos2>,
    /// Buttons that float over the text. Pressing them leaves the caret where it is.
    pub guard: Option<Rect>,
    /// Part of another view, which does the scrolling.
    pub(super) flat: bool,
    /// Notes that are shown inside this one, by line and number on that line.
    pub(super) inner: HashMap<(usize, usize), Held>,
    /// What the searches in this note find.
    pub(super) answers: HashMap<String, Kept>,
    /// The formula that was written last, from before a mistake in it, and where it begins.
    good: Option<(usize, Formula)>,
    geo: Geo,
    pub(super) aim: Option<Aim>,
    pub(super) mark: Mark,
    /// Scroll area, and the change of its offset to make in the next frame.
    area: Option<Id>,
    shift: f32,
    expected: f32,
    header: f32,
    /// The part of the note that was visible in the last frame.
    visible: Range<usize>,
    /// Where the text began on the screen in the last frame.
    pub(super) origin: Pos2,
    /// Misspelled words in lines, by what these look like.
    pub(super) misspelled: HashMap<u64, Rc<[Range<usize>]>>,
    /// A position whose place on the screen is wanted, such as the start of a word.
    pub anchor: Option<usize>,
    /// Lets tests find a position on the screen.
    #[cfg(test)]
    pub probe: (usize, Rect),
}

/// Something about a task that is to be changed.
pub struct Asked {
    pub path: PathBuf,
    /// A position in its line.
    pub at: usize,
    /// Where it is on the screen.
    pub rect: Rect,
    /// This is about how often it comes back, not about its date.
    pub rule: bool,
}

/// What happened in a frame.
#[derive(Default)]
pub struct Output {
    pub actions: Vec<Action>,
    pub edited: bool,
    /// Place of the caret on the screen, if it is visible.
    pub caret: Option<Rect>,
    /// Place of the anchor.
    pub anchor: Option<Rect>,
    /// Bounds of the visible part of the selection.
    pub selection: Option<Rect>,
    /// A link under the pointer.
    pub hover: Option<(Dest, Rect)>,
    pub image: Option<Arc<egui::ColorImage>>,
    /// A date or a rule that was clicked.
    pub asked: Option<Asked>,
    /// Where something that is dragged over the text would go.
    pub landing: Option<(usize, Rect)>,
    /// The cursor was moved up from the first row, to whatever is above the text.
    pub above: bool,
    /// Other notes that were changed in the part that is shown here.
    pub texts: Vec<Text>,
    /// Where a key would have scrolled something that cannot scroll.
    pub(super) go: Option<Go>,
    pub response: Option<Response>,
}

/// Everything around the view during a frame.
pub(super) struct Cx<'a, 'b> {
    pub ui: &'a Ui,
    pub doc: &'a mut Doc,
    pub env: &'a mut Env<'b>,
    pub now: f64,
    /// Height of the visible part.
    pub room: f32,
}

impl Cx<'_, '_> {
    pub fn galley(&self, job: &LayoutJob) -> Arc<Galley> {
        self.ui.fonts_mut(|f| f.layout_job(job.clone()))
    }

    pub fn line(&self, i: usize) -> Line {
        self.doc.model().lines[i]
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.doc.model().line_of(pos)
    }
}

/// Number of characters before a byte.
pub(super) fn chars(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

pub(super) fn byte(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |c| c.0)
}

/// Rectangles behind a stretch of text, one for every row it is on. Tight ones leave out the
/// space between the last letter and whatever follows it.
pub(super) fn spans(galley: &Galley, range: Range<usize>, tight: bool) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut at = 0;
    for row in &galley.rows {
        let len = row.char_count_excluding_newline().0;
        let (a, b) = (range.start.max(at), range.end.min(at + len));
        if a < b {
            let left = row.pos.x + row.x_offset((a - at).into());
            let end = match row.glyphs.get(b - at - 1) {
                Some(last) if tight => last.max_x(),
                _ => row.x_offset((b - at).into()),
            };
            let right = row.pos.x + end;
            out.push(Rect::from_min_max(pos2(left, row.min_y()), pos2(right, row.max_y())));
        }
        at += row.char_count_including_newline().0;
    }
    out
}

/// The piece of a line that a position belongs to, counted from the start of the line.
pub(super) fn frag_at(laid: &Laid, at: usize) -> Option<usize> {
    let gap = |i: &usize| {
        let s = laid.frags[*i].map.source();
        s.start.saturating_sub(at).max(at.saturating_sub(s.end))
    };
    (0..laid.frags.len()).rev().min_by_key(gap)
}

/// The room beside the text of a page. Usually it is `most`.
pub fn side(page: f32, most: f32) -> f32 {
    ((page - 240.0) * 0.2).clamp(SIDE_NARROW, most)
}

impl View {
    pub fn new(id: Id, doc: &Doc) -> Self {
        // Writing starts below the properties.
        let lines = &doc.model().lines;
        let body = lines.iter().find(|l| !matches!(l.role, Role::Front | Role::Property));
        Self {
            id,
            sels: vec![Sel::at(body.map_or(doc.len(), |l| l.start))],
            calm: true,
            seen: doc.version(),
            folds: Vec::new(),
            points: Vec::new(),
            row_end: false,
            goals: Vec::new(),
            press: None,
            clicks: (-1.0, Pos2::ZERO, 0),
            by_mouse: false,
            offered: Vec::new(),
            active: 0.0,
            preedit: String::new(),
            toggled: (usize::MAX, 0.0),
            table: None,
            live: false,
            copied: None,
            matches: Vec::new(),
            current: None,
            typewriter: false,
            clicked: None,
            sight: None,
            sizing: None,
            sized: f64::NEG_INFINITY,
            drop: None,
            guard: None,
            flat: false,
            inner: HashMap::new(),
            answers: HashMap::new(),
            good: None,
            geo: Geo::default(),
            aim: None,
            mark: Mark { pos: 0, y: TOP },
            area: None,
            shift: 0.0,
            expected: 0.0,
            header: 0.0,
            visible: 0..0,
            origin: Pos2::ZERO,
            misspelled: HashMap::new(),
            anchor: None,
            #[cfg(test)]
            probe: (0, Rect::NOTHING),
        }
    }

    /// Folds the callouts that are written as folded.
    pub fn fold_marked(&mut self, doc: &Doc) {
        let m = doc.model();
        let marked = m.lines.iter().enumerate().filter(|(i, l)| {
            l.role == Role::Callout && m.callout(*i).is_some_and(|c| c.fold == Some(false))
        });
        self.folds = marked.map(|(_, l)| l.start).collect();
    }

    pub fn place(&mut self, doc: &Doc) -> Place {
        self.catch_up(doc);
        let s = self.sels.last().copied().unwrap_or_default();
        let folds = self.folds.clone();
        Place { anchor: s.anchor, head: s.head, top: self.mark.pos, y: self.mark.y, folds }
    }

    /// Goes back to a place. The note may have changed since then.
    pub fn restore(&mut self, doc: &Doc, p: &Place) {
        let m = doc.model();
        self.seen = doc.version();
        self.sels = vec![Sel::new(doc.floor(p.anchor), doc.floor(p.head))];
        self.folds =
            p.folds.iter().copied().filter(|f| m.lines[m.line_of(*f)].start == *f).collect();
        self.mark = Mark { pos: doc.floor(p.top), y: p.y };
        self.aim = None;
    }

    /// The newest cursor, or the last one in the text.
    pub fn head(&self) -> usize {
        self.sels.last().map_or(0, |s| s.head)
    }

    /// Selects a part of the note and scrolls to it.
    pub fn select(&mut self, doc: &Doc, range: Range<usize>) {
        self.catch_up(doc);
        let (a, b) = (range.start.min(doc.len()), range.end.min(doc.len()));
        self.sels = vec![Sel::new(a, b)];
        self.by_mouse = false;
        self.row_end = false;
        self.aim = Some(Aim::Place(a, None));
        self.unfold(doc);
    }

    /// Puts the cursor somewhere and shows what is written there.
    pub fn enter(&mut self, doc: &Doc, at: usize) {
        self.select(doc, at..at);
        self.calm = false;
    }

    /// True once the mouse has finished selecting.
    pub fn settled(&self) -> bool {
        self.by_mouse && self.press.is_none()
    }

    /// Treats the selection as if it had just been made with the mouse, so symbols stay hidden.
    pub fn settle_selection(&mut self) {
        self.by_mouse = true;
    }

    /// Cuts the selection out and returns it.
    pub fn take(&mut self, doc: &mut Doc, now: f64) -> String {
        self.catch_up(doc);
        let (text, ranges) = ops::copy(&doc.note(), &self.sels);
        self.remove(doc, now, ranges);
        text
    }

    /// Runs an editing command. Returns false if it changed nothing.
    pub fn edit(&mut self, doc: &mut Doc, now: f64, f: impl FnOnce(&Note, &[Sel]) -> Edit) -> bool {
        self.catch_up(doc);
        let before = doc.version();
        let edit = f(&doc.note(), &self.sels);
        doc.apply(edit, &mut self.sels, now);
        self.settle_edit(doc, now);
        let edited = doc.version() != before;
        if edited && self.live && table::spot(&doc.note(), self.head()).is_some() {
            self.table = Some(self.head());
        }
        edited
    }

    /// Lines up the columns of an edited table once the cursor has left it.
    fn tidy(&mut self, doc: &mut Doc, now: f64) {
        let m = doc.model();
        let block = |pos| m.lines[m.line_of(pos)].block;
        let Some(pos) = self.table else { return };
        if self.press.is_some() || self.sels.iter().any(|s| block(s.head) == block(pos)) {
            return;
        }
        self.table = None;
        if let Some(edit) = table::tidy(&doc.note(), pos) {
            self.quiet(doc, now, edit);
        }
    }

    /// Makes an edit somewhere else in the note, without moving the cursor or the view.
    pub fn quiet(&mut self, doc: &mut Doc, now: f64, edit: Edit) {
        self.catch_up(doc);
        doc.apply(edit, &mut self.sels, now);
        self.moved(doc);
    }

    pub fn undo(&mut self, doc: &mut Doc, now: f64, again: bool) -> bool {
        self.catch_up(doc);
        let done = if again { doc.redo(&mut self.sels) } else { doc.undo(&mut self.sels) };
        self.table = None;
        self.settle_edit(doc, now);
        done
    }

    fn settle_edit(&mut self, doc: &Doc, now: f64) {
        self.moved(doc);
        self.touch(now);
        self.unfold(doc);
    }

    /// Shows the cursor after it was moved.
    pub(super) fn touch(&mut self, now: f64) {
        self.active = now;
        self.calm = false;
        self.aim = Some(Aim::Cursor);
        self.by_mouse = false;
        self.row_end = false;
        self.goals.clear();
    }

    /// Opens folded sections that contain a cursor.
    pub(super) fn unfold(&mut self, doc: &Doc) {
        let m = doc.model();
        let heads: Vec<usize> = self.sels.iter().map(|s| m.line_of(s.head)).collect();
        self.folds.retain(|f| {
            let section = m.section(m.line_of(*f));
            !heads.iter().any(|h| section.contains(h))
        });
    }

    pub fn toggle_fold(&mut self, doc: &Doc, line: usize) {
        let m = doc.model();
        let section = m.section(line);
        if section.is_empty() {
            return;
        }
        let start = m.lines[line].start;
        if let Some(i) = self.folds.iter().position(|f| m.line_of(*f) == line) {
            self.folds.remove(i);
            return;
        }
        self.folds.push(start);
        // A cursor cannot stay where nothing is shown.
        let end = m.lines[line].end;
        for s in &mut self.sels {
            if section.contains(&m.line_of(s.head)) {
                *s = Sel::at(end);
            }
        }
        buffer::normalize(&mut self.sels, doc.len());
    }

    /// Folds the sections of all headings, or opens everything.
    pub fn fold_all(&mut self, doc: &Doc, fold: bool) {
        self.catch_up(doc);
        let m = doc.model();
        self.folds.clear();
        if !fold {
            return;
        }
        let heading = |(i, l): &(usize, &Line)| {
            matches!(l.role, Role::Heading(_)) && !m.section(*i).is_empty()
        };
        let found: Vec<usize> = m.lines.iter().enumerate().filter(heading).map(|h| h.0).collect();
        self.folds = found.iter().map(|i| m.lines[*i].start).collect();
        // A cursor goes to the outermost heading that is still visible.
        for s in &mut self.sels {
            let line = m.line_of(s.head);
            if let Some(i) = found.iter().find(|i| m.section(**i).contains(&line)) {
                *s = Sel::at(m.lines[*i].end);
            }
        }
        buffer::normalize(&mut self.sels, doc.len());
        self.aim = Some(Aim::Cursor);
    }

    /// Adds the next place where the selected text occurs to the selection.
    pub fn select_next(&mut self, doc: &Doc) {
        self.catch_up(doc);
        if let Some(sels) = ops::select_next(doc.text(), &self.sels) {
            self.sels = sels;
            self.by_mouse = false;
            self.aim = Some(Aim::Cursor);
            self.unfold(doc);
        }
    }

    /// What the user is probably looking at: the cursor, or the top if that is out of sight.
    pub fn place_in_text(&self) -> usize {
        let head = self.head();
        if self.visible.contains(&head) { head } else { self.visible.start }
    }

    pub fn folded(&self, doc: &Doc, line: usize) -> bool {
        self.folds.iter().any(|f| doc.model().line_of(*f) == line)
    }

    /// Follows edits that were made elsewhere.
    pub(super) fn catch_up(&mut self, doc: &Doc) {
        if self.seen == doc.version() {
            return;
        }
        let to = |p| doc.follow(self.seen, p, buffer::map);
        for s in &mut self.sels {
            *s = Sel::new(to(s.anchor), to(s.head));
        }
        self.moved(doc);
    }

    /// Moves everything but the cursors along with recent edits.
    fn moved(&mut self, doc: &Doc) {
        let seen = std::mem::replace(&mut self.seen, doc.version());
        let to = |p: &mut usize| *p = doc.follow(seen, *p, buffer::map);
        self.folds.iter_mut().for_each(to);
        self.points.iter_mut().for_each(to);
        self.table.iter_mut().for_each(to);
        self.good.iter_mut().for_each(|g| to(&mut g.0));
        to(&mut self.mark.pos);
        for m in &mut self.matches {
            *m =
                doc.follow(seen, m.start, buffer::map)..doc.follow(seen, m.end, buffer::map_before);
        }
        self.matches.retain(|m| m.start < m.end);
        if let Some(Aim::Place(p, _)) = &mut self.aim {
            to(p);
        }
        if let Some(p) = &mut self.press {
            p.origin = doc.follow(seen, p.origin.start, buffer::map)
                ..doc.follow(seen, p.origin.end, buffer::map);
        }
    }

    // Geometry

    /// Brings all sizes up to date with the text and its surroundings.
    fn sync(&mut self, cx: &Cx, width: f32) {
        self.catch_up(cx.doc);
        let scale = cx.ui.pixels_per_point().to_bits();
        let looks = mix((width.to_bits(), scale, cx.env.key()));
        let m = cx.doc.model();
        for f in &mut self.folds {
            *f = m.lines[m.line_of(*f)].start;
        }
        let news = cx.env.images.news(cx.ui.ctx());
        let key = (cx.doc.version(), looks, mix((&self.folds, news)));
        if self.geo.key != key || self.geo.slots.is_empty() {
            self.geo.key = key;
            self.geo.width = width;
            self.index(cx, looks, news);
        }
    }

    fn index(&mut self, cx: &Cx, looks: u64, news: u64) {
        let (text, m) = (cx.doc.text(), cx.doc.model());
        let mut hidden = vec![false; m.lines.len()];
        self.folds.retain(|f| {
            let section = m.section(m.line_of(*f));
            hidden[section.clone()].fill(true);
            !section.is_empty()
        });
        let mut refs: Vec<_> = m.refs.iter().collect();
        refs.sort_unstable();
        let shared = mix((looks, refs));
        let geo = &mut self.geo;
        geo.shared = shared;
        geo.carry.clear();
        geo.slots.clear();
        geo.todo = 0;
        let mut span = (0..0, 0);
        let mut carry: Carry = None;
        let mut owner = "";
        let folded: Vec<usize> = self.folds.iter().map(|f| m.line_of(*f)).collect();
        for (i, l) in m.lines.iter().enumerate() {
            let body = &text[l.range()];
            let block = &m.blocks[l.block];
            let mut h = DefaultHasher::new();
            (shared, l.role, l.depth, i == 0).hash(&mut h);
            (l.lead - l.start, l.marker - l.start, l.content - l.start).hash(&mut h);
            if l.quote != 0 {
                for q in m.quotes_of(i) {
                    let q = &m.quotes[q];
                    let kind = q.callout.as_ref().map(|c| &c.kind);
                    (q.base, kind, q.lines.start == i, q.lines.end == i + 1).hash(&mut h);
                }
            }
            if m.draws(l.block) || body.contains("![") {
                news.hash(&mut h);
            }
            if l.inline() || l.table() || m.stands(l.block) {
                if !span.0.contains(&i) {
                    let lines = m.span(i);
                    let (a, b) = (m.lines[lines.start].start, m.lines[lines.end - 1].end);
                    span = (lines.clone(), mix((&text[a..b], m.lines[lines.start].role)));
                }
                (span.1, i - span.0.start).hash(&mut h);
            } else {
                body.hash(&mut h);
            }
            match l.role {
                Role::Fence | Role::Code => {
                    let ends = (block.lines.start == i, block.lines.end == i + 1);
                    if ends.0 {
                        carry = None;
                    }
                    let fenced = m.lines[block.lines.start].role == Role::Fence;
                    (ends, fenced, carry).hash(&mut h);
                    if let BlockKind::Code { lang } = &block.kind
                        && l.role == Role::Code
                    {
                        lang.hash(&mut h);
                        if carry.is_some() {
                            geo.carry.insert(i, carry);
                        }
                        code::follow(&text[l.content..l.end], lang, &mut carry);
                    }
                }
                Role::Callout => folded.contains(&i).hash(&mut h),
                Role::Property => {
                    let list = |i: usize| {
                        let line = m.lines.get(i).map_or("", |l| &text[l.range()]);
                        line.trim_start().starts_with("- ")
                    };
                    if let Some(k) = props::name(body) {
                        owner = &body[..k];
                        list(i + 1).hash(&mut h);
                    }
                    // The first item of a list is beside its name.
                    let above = i.checked_sub(1).is_some_and(list);
                    (owner, above).hash(&mut h);
                }
                _ => {}
            }
            let key = h.finish();
            let hidden = hidden[i];
            let known = geo.known.get(&key).copied();
            let guess = || estimate(l, geo.width, cx.env);
            let height = if hidden { 0.0 } else { known.unwrap_or_else(guess) };
            geo.slots.push(Slot { key, height, exact: known.is_some() || hidden, hidden });
        }
        geo.stale = true;
        self.settle();
    }

    /// Adds up the heights of all lines. Returns whether any of them had changed.
    pub(super) fn settle(&mut self) -> bool {
        let geo = &mut self.geo;
        if !std::mem::take(&mut geo.stale) {
            return false;
        }
        geo.tops.clear();
        geo.tops.push(0.0);
        let mut y = 0.0;
        geo.tops.extend(geo.slots.iter().map(|p| {
            y += p.height;
            y
        }));
        true
    }

    pub(super) fn width(&self) -> f32 {
        self.geo.width
    }

    /// The line at a height, if there is one.
    pub(super) fn line_under(&self, y: f32) -> Option<usize> {
        (y >= 0.0 && y < self.text_height()).then(|| self.line_at(y))
    }

    pub(super) fn text_height(&self) -> f32 {
        self.geo.tops.last().copied().unwrap_or(0.0)
    }

    pub(super) fn top_of(&self, line: usize) -> f32 {
        self.geo.tops[line.min(self.geo.tops.len() - 1)]
    }

    /// True for lines that take no space, such as those in a folded section.
    pub(super) fn gone(&self, line: usize) -> bool {
        self.geo.slots[line].height <= 0.0
    }

    pub(super) fn below(&self, line: usize) -> Option<usize> {
        (line + 1..self.geo.slots.len()).find(|i| !self.gone(*i))
    }

    pub(super) fn above(&self, line: usize) -> Option<usize> {
        (0..line).rev().find(|i| !self.gone(*i))
    }

    /// The line at a height, or the nearest one.
    pub(super) fn line_at(&self, y: f32) -> usize {
        let i = self.geo.tops.partition_point(|t| *t <= y).saturating_sub(1);
        let i = i.min(self.geo.slots.len() - 1);
        if self.gone(i) { self.above(i).or(self.below(i)).unwrap_or(i) } else { i }
    }

    /// Hash of the places near a line where symbols are shown, or zero.
    fn reveal(&self, cx: &Cx, i: usize) -> u64 {
        if self.points.is_empty() {
            return 0;
        }
        let m = cx.doc.model();
        let l = &m.lines[i];
        let on_line = |p: &&usize| l.start <= **p && **p <= l.end;
        let lines = m.span(i);
        let area = m.lines[lines.start].start..m.lines[lines.end - 1].end + 1;
        let near = self.points.iter().filter(|p| area.contains(*p));
        match l.role {
            // All of a formula or a diagram is either written or drawn.
            _ if m.stands(l.block) => (near.count() > 0).into(),
            Role::Code | Role::Html => 0,
            Role::Property => {
                // The name of a list is shown beside its first item, unless the cursor is there.
                let above = i.checked_sub(1).map_or(0..0, |i| m.lines[i].range());
                let above = self.points.iter().any(|p| above.start <= *p && *p <= above.end);
                let here: Vec<_> = self.points.iter().filter(on_line).collect();
                if here.is_empty() && !above { 0 } else { mix((here, above)) | 1 }
            }
            Role::Fence | Role::Front => match near.count() {
                0 => 0,
                _ => mix(self.points.iter().filter(on_line).collect::<Vec<_>>()) | 1,
            },
            _ => near.fold(0, |h, p| mix((h, p - area.start))),
        }
    }

    /// The finished layout of a line.
    /// Misspelled words in a line, from where it starts.
    pub(super) fn typos(&mut self, cx: &Cx, i: usize, spelling: &Spelling) -> Rc<[Range<usize>]> {
        if self.misspelled.len() > 5000 {
            self.misspelled.clear();
        }
        let key = mix((self.geo.slots[i].key, spelling.version));
        let start = cx.line(i).start;
        let find = || {
            let found = typos::find(&cx.doc.note(), i, spelling).into_iter();
            found.map(|r| r.start - start..r.end - start).collect()
        };
        self.misspelled.entry(key).or_insert_with(find).clone()
    }

    pub(super) fn laid(&mut self, cx: &mut Cx, i: usize) -> Rc<Laid> {
        let reveal = self.reveal(cx, i);
        let base = self.geo.slots[i].key;
        let mut key = if reveal == 0 { base } else { mix((base, reveal)) };
        let sizing = self.sizing.as_ref().and_then(|s| s.on(cx.line(i)));
        if let Some((_, width)) = sizing {
            key = mix((key, width.to_bits()));
        }
        let frame = self.geo.frame;
        let laid = match self.geo.laid.get_mut(&key) {
            Some(l) => {
                l.1 = frame;
                l.0.clone()
            }
            None => {
                let m = cx.doc.model();
                let l = &m.lines[i];
                let table = if l.table() {
                    let lines = &m.blocks[l.block].lines;
                    let (a, b) = (m.lines[lines.start].start, m.lines[lines.end - 1].end);
                    mix((self.geo.shared, &cx.doc.text()[a..b], m.quotes_of(i), l.depth, reveal))
                } else {
                    0
                };
                let laid = Layouter {
                    ui: cx.ui,
                    text: cx.doc.text(),
                    model: m,
                    env: cx.env,
                    width: self.geo.width,
                    points: &self.points,
                    tables: &mut self.geo.tables,
                    good: &mut self.good,
                    carry: self.geo.carry.get(&i).copied().flatten(),
                    sizing,
                    key: table,
                }
                .line(i);
                let laid = Rc::new(laid);
                self.geo.laid.insert(key, (laid.clone(), frame));
                laid
            }
        };
        let mut height = laid.height;
        if cx.line(i).role == Role::Callout && self.folded(cx.doc, i) {
            height += layout::CALLOUT;
        }
        for n in 0..laid.embeds.len() {
            height += self.geo.embeds.get(&mix((base, n))).copied().unwrap_or(40.0);
        }
        let place = &mut self.geo.slots[i];
        if !place.hidden && (!place.exact || place.height != height) {
            place.height = height;
            place.exact = true;
            self.geo.known.insert(key, height);
            self.geo.stale = true;
        }
        laid
    }

    /// The position nearest to a point, which is relative to the start of the text.
    pub(super) fn hit(&mut self, cx: &mut Cx, at: Vec2) -> Hit {
        if at.y >= self.text_height() {
            return Hit { pos: cx.doc.len(), row_end: false };
        }
        let i = self.line_at(at.y);
        let laid = self.laid(cx, i);
        let y = at.y - self.top_of(i);
        let Some(f) = column(&laid, at.x) else {
            return Hit { pos: cx.line(i).end, row_end: false };
        };
        let frag = &laid.frags[f];
        let galley = cx.galley(&frag.job);
        let y = (y - frag.pos.y).clamp(0.0, (galley.size().y - 1.0).max(0.0));
        let row = galley.rows.iter().rposition(|r| r.min_y() <= y).unwrap_or(0);
        self.in_row(cx, i, f, row, at.x)
    }

    /// The position nearest to `x` in a row of a piece of a line.
    pub(super) fn in_row(&mut self, cx: &mut Cx, i: usize, f: usize, row: usize, x: f32) -> Hit {
        let laid = self.laid(cx, i);
        let frag = &laid.frags[f];
        let galley = cx.galley(&frag.job);
        let start = cx.line(i).start;
        let Some(r) = galley.rows.get(row) else {
            return Hit { pos: start + frag.map.source().start, row_end: false };
        };
        let x = x - frag.pos.x - r.pos.x;
        let column = r.char_at(x);
        let before: usize =
            galley.rows[..row].iter().map(|r| r.char_count_including_newline().0).sum();
        let at = byte(&frag.job.text, before + column.0);
        let after = x >= r.x_offset(column);
        let last = row + 1 == galley.rows.len();
        let row_end = !last && column >= r.char_count_excluding_newline();
        Hit { pos: start + frag.map.to_source(at, after), row_end }
    }

    /// The piece of text and its row that a position is in.
    pub(super) fn locate(&mut self, cx: &mut Cx, pos: usize) -> Option<(usize, usize, usize)> {
        let i = cx.line_of(pos);
        let laid = self.laid(cx, i);
        let at = pos - cx.line(i).start;
        let f = frag_at(&laid, at)?;
        let frag = &laid.frags[f];
        let index = chars(&frag.job.text, frag.map.to_shown(at));
        let cursor = CCursor { index: index.into(), prefer_next_row: !self.row_end };
        let row = cx.galley(&frag.job).layout_from_cursor(cursor).row;
        Some((i, f, row))
    }

    /// Where the caret is drawn, relative to the start of the text.
    pub(super) fn caret(&mut self, cx: &mut Cx, pos: usize) -> Rect {
        let i = cx.line_of(pos);
        let laid = self.laid(cx, i);
        self.settle();
        let top = self.top_of(i);
        let at = pos - cx.line(i).start;
        let Some(f) = frag_at(&laid, at) else {
            let size = vec2(0.0, laid.height.max(1.0));
            return Rect::from_min_size(pos2(laid.inset, top), size);
        };
        let frag = &laid.frags[f];
        let index = chars(&frag.job.text, frag.map.to_shown(at));
        let cursor = CCursor { index: index.into(), prefer_next_row: !self.row_end };
        let r = cx.galley(&frag.job).pos_from_cursor(cursor);
        let r = r.translate(frag.pos + vec2(0.0, top));
        // Rows are taller than letters, so a caret as tall as a row looks clumsy.
        let size = frag.job.sections.first().map_or(cx.env.size, |s| s.format.font_id.size);
        Rect::from_center_size(r.center(), vec2(0.0, (size * 1.32).min(r.height())))
    }

    // Frames

    /// Shows the note. `header` draws the title above the text.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        doc: &mut Doc,
        env: &mut Env,
        header: impl FnOnce(&mut Ui),
    ) -> Output {
        let outer = ui.available_rect_before_wrap();
        let mut area = ScrollArea::vertical().id_salt(self.id).auto_shrink(false);
        let state = self.area.and_then(|a| Scrolled::load(ui.ctx(), a));
        if let Some(s) = state.filter(|_| self.shift != 0.0) {
            area = area.vertical_scroll_offset((s.unclamped_offset().y + self.shift).max(0.0));
        }
        self.shift = 0.0;
        let out = area.show_viewport(ui, |ui, viewport| {
            let view = Rect::from_min_size(outer.min, viewport.size());
            self.body(ui, view, viewport.min.y, doc, env, header)
        });
        self.area = Some(out.id);
        out.inner
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        offset: f32,
        doc: &mut Doc,
        env: &mut Env,
        header: impl FnOnce(&mut Ui),
    ) -> Output {
        let mut out = Output::default();
        let width =
            env.line_width.min(view.width() - 2.0 * side(view.width(), SIDE)).max(140.0).round();
        let left = (view.left() + (view.width() - width) / 2.0).round();
        let head = TOP + self.header;
        let focused = |ui: &Ui, id: Id| ui.memory(|m| m.has_focus(id));
        let had = focused(ui, self.id);
        let response = ui.interact(view, self.id, Sense::click_and_drag());
        if had && !focused(ui, self.id) {
            // A box, button or menu over the text was pressed. That leaves the caret in place.
            let over = ui.ctx().pointer_latest_pos().zip(self.guard);
            if ui.rect_contains_pointer(view)
                || over.is_some_and(|(p, r)| r.contains(p))
                || egui::Popup::is_any_open(ui.ctx())
            {
                response.request_focus();
            }
        }
        let (now, room) = (ui.input(|i| i.time), view.height());
        let mut cx = Cx { ui, doc, env, now, room };

        // Start from what was on the screen, moved by however far the user has scrolled since.
        self.begin(&cx, width);
        let scrolled = offset - self.expected;
        if scrolled != 0.0 && !matches!(self.aim, Some(Aim::Cursor)) {
            self.aim = None;
        }
        self.mark.y -= scrolled;
        let start = self.mark.y - self.top_of(cx.line_of(self.mark.pos));
        let first = self.line_at(-start);
        self.mark = Mark { pos: cx.line(first).start, y: start + self.top_of(first) };

        let origin = pos2(left, view.top() + start);
        let version = cx.doc.version();
        self.live = cx.env.look == Look::Live;
        self.pointer(&mut cx, &response, origin, view, &mut out);
        self.keyboard(&mut cx, &response, &mut out);
        self.tidy(cx.doc, now);
        out.edited = cx.doc.version() != version;
        let focused = cx.ui.memory(|m| m.has_focus(self.id));
        if focused {
            self.offer(&cx);
        }
        if cx.env.look != Look::Live || !focused || self.calm {
            self.points.clear();
        } else if self.press.is_none()
            && !(self.by_mouse && self.sels.iter().any(|s| !s.is_empty()))
        {
            self.points = self.sels.iter().map(|s| s.head).collect();
        }
        self.sync(&cx, width);

        let (scroll, lines) = self.arrange(&mut cx, head);
        let origin = pos2(left, (view.top() + head - scroll).round());
        self.origin = origin;
        self.paint(&mut cx, origin, view, &lines, focused, &mut out);
        self.sync(&cx, width);
        #[cfg(test)]
        {
            let at = self.probe.0.min(cx.doc.len());
            self.probe.1 = self.caret(&mut cx, at).translate(origin.to_vec2());
        }
        if let Some(at) = self.anchor.take() {
            let at = at.min(cx.doc.len());
            out.anchor = Some(self.caret(&mut cx, at).translate(origin.to_vec2()));
        }
        if let Some(at) = self.drop.take() {
            let pos = self.hit(&mut cx, at - origin).pos;
            let caret = self.caret(&mut cx, pos).translate(origin.to_vec2());
            out.landing = Some((pos, caret));
        }
        self.visible = match (lines.first(), lines.last()) {
            (Some(a), Some(b)) => cx.line(a.0).start..cx.line(b.0).end + 1,
            _ => 0..0,
        };
        self.refine(&mut cx);
        if let Some(i) = self.embeds(ui, view, origin, &lines, env, &mut out) {
            // The end of what is written in the block is above its last line.
            let pos = doc.model().lines[i].start.saturating_sub(1);
            self.put(now, vec![Sel::at(pos)]);
            ui.memory_mut(|m| m.request_focus(self.id));
        }
        if let Some(go) = out.go.take() {
            // An embedded note has the focus, but it cannot scroll.
            self.scroll(&mut Cx { ui, doc, env, now, room }, go);
        }
        if scroll < head || self.header == 0.0 {
            let at = pos2(left, view.top() + TOP - scroll);
            let room = Rect::from_min_size(at.round(), vec2(width, room));
            let mut child = ui.new_child(UiBuilder::new().max_rect(room).id_salt("header"));
            header(&mut child);
            let height = child.min_rect().height();
            if (height - self.header).abs() > 0.5 {
                // The text moves down when the title grows, unless the title is out of sight.
                if scroll < head {
                    self.mark.y += height - self.header;
                }
                self.header = height;
                ui.ctx().request_discard("the title changed its height");
            }
        }

        // The scroll area learns about all this in the next frame.
        let head = TOP + self.header;
        let line = doc.model().line_of(self.mark.pos);
        self.expected = head + self.top_of(line) - self.mark.y;
        self.shift = self.expected - offset;
        let mut total = head + self.text_height() + room * 0.5;
        if self.shift.abs() > 0.01 {
            // Until then it must not cut the old offset short.
            total = total.max(offset + room);
            ui.request_repaint();
        } else {
            self.shift = 0.0;
            self.expected = offset;
        }
        ui.set_height(total);
        self.tidy_up();
        out.response = Some(response);
        out
    }

    /// Decides what is visible. Returns how far the view is scrolled and the visible lines.
    #[allow(clippy::type_complexity)]
    fn arrange(&mut self, cx: &mut Cx, head: f32) -> (f32, Vec<(usize, Rc<Laid>)>) {
        let room = cx.room;
        let n = self.geo.slots.len();
        let mut line = cx.line_of(self.mark.pos);
        if self.gone(line) {
            line = self.above(line).or(self.below(line)).unwrap_or(line);
        }
        let mut y = self.mark.y;
        let scrolled = head + self.top_of(line) - y;
        let mut arrived = true;
        match self.aim {
            Some(Aim::Cursor) => {
                // Bring a cursor that is far away to the edge where it would come in.
                let i = cx.line_of(self.head());
                let top = head + self.top_of(i) - scrolled;
                if top < 0.0 || top > room {
                    line = i;
                    y = if top < 0.0 { 40.0 } else { room - 40.0 - self.geo.slots[i].height };
                }
            }
            Some(Aim::Place(pos, begun)) => {
                line = cx.line_of(pos);
                let goal = (room * 0.2).round();
                let (since, from) = begun.unwrap_or_else(|| {
                    let far = head + self.top_of(line) - scrolled - goal;
                    // The first frame shows the right place at once.
                    let far = if self.area.is_none() { 0.0 } else { far.clamp(-room, room) };
                    (cx.now, far)
                });
                let t = ((cx.now - since) / GLIDE).clamp(0.0, 1.0) as f32;
                y = goal + from * (1.0 - t).powi(3);
                if t < 1.0 && from != 0.0 {
                    self.aim = Some(Aim::Place(pos, Some((since, from))));
                    arrived = false;
                    cx.ui.request_repaint();
                }
            }
            None => {}
        }
        let mut scroll = 0.0;
        for _ in 0..5 {
            // Measure what is visible, starting from the line that stays in place.
            let (mut at, mut i) = (y, line);
            while i < n && at < room {
                self.laid(cx, i);
                at += self.geo.slots[i].height;
                i += 1;
            }
            let (mut at, mut i) = (y, line);
            while i > 0 && at > 0.0 {
                i -= 1;
                self.laid(cx, i);
                at -= self.geo.slots[i].height;
            }
            self.settle();
            scroll = head + self.top_of(line) - y;
            let most = (head + self.text_height() - room * 0.5).max(0.0);
            let mut to = scroll.clamp(0.0, most);
            if matches!(self.aim, Some(Aim::Cursor)) {
                let c = self.caret(cx, self.head()).translate(vec2(0.0, head));
                if self.typewriter {
                    to = c.center().y - room * 0.45;
                } else {
                    let margin = 34.0f32.min(room * 0.25);
                    to = to.max(c.bottom() + margin - room).min(c.top() - margin);
                }
                to = to.clamp(0.0, most);
            }
            if (to - scroll).abs() < 0.5 {
                break;
            }
            scroll = to;
            let first = self.line_at(to - head);
            line = first;
            y = head + self.top_of(first) - to;
        }
        if arrived {
            self.aim = None;
        }
        let mut lines = Vec::new();
        let first = self.line_at(scroll - head);
        self.mark = Mark { pos: cx.line(first).start, y: head + self.top_of(first) - scroll };
        let mut i = first;
        while i < n && head + self.top_of(i) - scroll < room {
            if !self.gone(i) {
                let laid = self.laid(cx, i);
                lines.push((i, laid));
            }
            i += 1;
        }
        (scroll, lines)
    }

    /// Uses spare time to replace estimated heights, so the scroll bar becomes exact.
    pub(super) fn refine(&mut self, cx: &mut Cx) {
        let n = self.geo.slots.len();
        let begun = Instant::now();
        while self.geo.todo < n {
            let i = self.geo.todo;
            if !self.geo.slots[i].exact {
                if begun.elapsed() > SPARE {
                    cx.ui.request_repaint();
                    break;
                }
                let kept = self.geo.laid.len();
                self.laid(cx, i);
                if self.geo.laid.len() > kept {
                    self.geo.laid.remove(&self.geo.slots[i].key);
                }
            }
            self.geo.todo += 1;
        }
        self.settle();
    }

    pub(super) fn line_height(&self, line: usize) -> f32 {
        self.geo.slots[line].height
    }

    /// Remembers how high something embedded is. Returns whether that is new.
    pub(super) fn embed_height(&mut self, line: usize, n: usize, height: f32) -> bool {
        let key = mix((self.geo.slots[line].key, n));
        self.geo.embeds.insert(key, height) != Some(height)
    }

    pub(super) fn frame(&self) -> u64 {
        self.geo.frame
    }

    pub(super) fn hold(&mut self, spot: (usize, usize), about: u64, inner: Box<Inner>) {
        self.inner.insert(spot, Held { about, frame: self.geo.frame, inner });
    }

    /// Forgets layouts that are not needed any more.
    pub(super) fn tidy_up(&mut self) {
        let frame = self.geo.frame;
        if self.geo.laid.len() > 800 {
            self.geo.laid.retain(|_, l| l.1 + 2 > frame);
        }
        if self.geo.known.len() > 200_000 {
            self.geo.known.clear();
        }
        if self.geo.tables.len() > 100 {
            self.geo.tables.clear();
        }
        if self.inner.len() > 50 {
            self.inner.retain(|_, h| h.frame + 2 > frame);
        }
        if self.answers.len() > 10 {
            self.answers.retain(|_, a| a.frame + 2 > frame);
        }
    }

    /// Starts a frame.
    pub(super) fn begin(&mut self, cx: &Cx, width: f32) {
        self.geo.frame += 1;
        self.sync(cx, width);
    }
}

/// The piece of a line at a horizontal position.
pub(super) fn column(laid: &Laid, x: f32) -> Option<usize> {
    let last = laid.frags.len().checked_sub(1)?;
    if let Some(edges) = &laid.columns {
        let c = edges.partition_point(|e| *e <= x - laid.inset).saturating_sub(1);
        return Some(c.min(last));
    }
    Some((0..=last).rev().find(|f| laid.frags[*f].pos.x <= x).unwrap_or(0))
}

/// A guess at the height of a line, good enough for the scroll bar.
fn estimate(l: &Line, width: f32, env: &Env) -> f32 {
    let (size, look) = (env.size, env.look);
    let row = row_height(size, env.palette);
    let rows = |len: usize, size: f32, width: f32| {
        (len as f32 * size * 0.5 / width.max(60.0)).ceil().max(1.0)
    };
    let len = l.end - l.content;
    if look == Look::Source {
        return row * rows(l.end - l.start, size, width);
    }
    let room = width - l.depth as f32 * STEP;
    match l.role {
        Role::Blank => (row * 0.6).round(),
        Role::TableRule => 0.0,
        Role::Comment | Role::Definition | Role::Underline if look == Look::Read => 0.0,
        Role::Heading(n) => {
            let size = size * heading_scale(n);
            (size * 1.35).round().max(row) * rows(len, size, room) + size * 0.6
        }
        Role::Fence => (size * 1.35).round(),
        Role::Code => (size * 1.45).round() * rows(len, size * 1.1, room - 28.0),
        Role::TableHead | Role::TableRow => row + 14.0,
        Role::Front => (size * 0.7).round(),
        _ => row * rows(len, size, room),
    }
}
