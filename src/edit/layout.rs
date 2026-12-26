//! Works out how one line looks: its pieces of text, their styles, sizes and places.

use super::blocks::{Align, BlockKind, Line, Model, Paragraph, Role, cells};
use super::inline::{self, Elem, Kind};
use super::picture;
use super::shown::{self, Look, Map, Shown, Style};
use super::table::cell_text;
use crate::code::{self, Carry};
use crate::date;
use crate::diagram::{self, Diagram};
use crate::images::Images;
use crate::math::{self, Formula};
use crate::md::Dest;
use crate::props;
use crate::render::is_image;
use crate::spell::Spelling;
use crate::tasks::{Sign, Ticking, When};
use crate::theme::{self, Palette};
use crate::vault::Vault;
use eframe::egui::{Color32, Rect, Stroke, TextFormat, Ui, Vec2, pos2, text::LayoutJob, vec2};
use egui_phosphor::regular as icon;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Indentation of one list level.
pub const STEP: f32 = 26.0;
/// Room for the bar of a quote, and inside the edges of callouts and code.
pub const QUOTE: f32 = 18.0;
pub const PAD: f32 = 14.0;
/// Room above the title and below the text of a callout.
pub const CALLOUT: f32 = 9.0;
/// Column in which the values of properties start, unless there is little room.
const VALUES: f32 = 130.0;
/// Space around the text of a table cell.
const CELL: Vec2 = vec2(12.0, 7.0);

/// What is painted behind a stretch of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Code,
    Mark,
    Tag,
    Key,
}

/// Where the letters of a row stand. Rows with a tall formula have extra room.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feet {
    /// The extra room is above and below the text instead of only above it.
    center: bool,
    /// Height of an ordinary row, and the distance from its top to where the letters stand.
    row: f32,
    up: f32,
}

impl Feet {
    /// Where the letters stand in a row between `top` and `bottom`.
    pub fn level(&self, top: f32, bottom: f32) -> f32 {
        self.top(top, bottom) + self.up
    }

    /// Where an ordinary row with the same text would begin.
    fn top(&self, top: f32, bottom: f32) -> f32 {
        if self.center { (top + bottom - self.row) / 2.0 } else { bottom - self.row }
    }

    /// Height of a row that has room for a formula.
    fn room(&self, m: &Formula) -> f32 {
        let above = (m.up + 2.0 - self.up).max(0.0);
        let below = (m.down + 2.0 - (self.row - self.up)).max(0.0);
        self.row + if self.center { 2.0 * above.max(below) } else { above }
    }
}

/// A piece of text laid out on its own: a line, its raw markers, or one table cell.
pub struct Frag {
    pub job: LayoutJob,
    /// Positions are relative to the start of the line.
    pub map: Map,
    pub pos: Vec2,
    pub size: Vec2,
    pub fills: Vec<(Range<usize>, Fill)>,
    /// Formulas, by the number of the character they begin at.
    pub formulas: Vec<(usize, Formula)>,
    pub feet: Feet,
    /// Height of the first row.
    first: f32,
}

impl Frag {
    /// The middle of the letters in the first row.
    fn middle(&self) -> f32 {
        self.pos.y + self.feet.top(0.0, self.first) + self.feet.row / 2.0
    }
}

/// A formula on lines of its own.
pub struct Sheet {
    pub formula: Formula,
    /// Where its letters begin, relative to the start of the line.
    pub pos: Vec2,
    /// Where its number ends.
    pub right: f32,
    /// It was typeset before a mistake was made that is still there.
    pub old: bool,
}

impl Sheet {
    pub fn rect(&self) -> Rect {
        let f = &self.formula;
        let corner = (self.pos - vec2(0.0, f.up)).to_pos2();
        Rect::from_min_size(corner, vec2(f.width, f.height()))
    }
}

#[derive(Debug)]
pub struct Link {
    pub frag: usize,
    /// Bytes of the shown text.
    pub range: Range<usize>,
    pub dest: Dest,
    /// The cursor is in this link, so clicking places the cursor instead of following it.
    pub open: bool,
}

pub struct Picture {
    pub path: PathBuf,
    /// Where it is written, seen from the start of the line.
    pub at: usize,
    pub rect: Rect,
    /// Its width if the text does not say one.
    pub usual: f32,
    /// The largest width there is space for.
    pub room: f32,
}

/// Something with a height that is only known once it was drawn.
pub enum Embed {
    /// A note or a file, and the text that describes it.
    File(Dest, String),
    /// What a search finds.
    Results(String),
}

#[derive(Default)]
pub struct Laid {
    pub frags: Vec<Frag>,
    pub links: Vec<Link>,
    pub pictures: Vec<Picture>,
    pub sheet: Option<Sheet>,
    /// What is wrong with a formula and where to say it.
    pub mistake: Option<(String, f32)>,
    /// Formulas the cursor is in and their places in the line, to show how they turn out.
    pub drafts: Vec<(Range<usize>, Result<Formula, String>)>,
    /// Notes and other things that are shown inside this one, below the text.
    pub embeds: Vec<Embed>,
    pub height: f32,
    /// How much of the height is a picture instead of the source, or below it.
    pub below: f32,
    /// Left edge of the text.
    pub inset: f32,
    /// Middle of the first row, where bullets go.
    pub middle: f32,
    /// The markers are shown as text, so they must not be drawn as well.
    pub raw: bool,
    /// Edges of the columns, for table rows.
    pub columns: Option<Arc<Vec<f32>>>,
    /// Name of a property, shown beside the first of its values.
    pub label: Option<String>,
    /// Where a property is `true` or `false`, which is shown as a box.
    pub switch: Option<(usize, bool)>,
}

/// Everything outside the note that its looks depend on.
pub struct Env<'a> {
    pub vault: &'a Vault,
    pub images: &'a mut Images,
    pub palette: &'a Palette,
    pub size: f32,
    /// Widest the text may get.
    pub line_width: f32,
    pub note: &'a Path,
    pub look: Look,
    /// Changes whenever a link may lead somewhere else or an image has changed.
    pub revision: u64,
    /// Changes whenever the text of any note does.
    pub notes: u64,
    /// How many notes this one is shown in.
    pub depth: u8,
    pub ticking: Ticking,
    /// Knows which words are misspelled, where text is written.
    pub spelling: Option<&'a Spelling>,
}

impl Env<'_> {
    /// Hash of everything here that affects how lines look.
    pub fn key(&self) -> u64 {
        let p = self.palette;
        let prose = (p.prose.font, p.prose.slant, p.prose.spacing.to_bits());
        let looks = (self.size.to_bits(), p.dark, p.tone, p.accent.to_array(), prose, self.look);
        mix((looks, self.note, self.revision, self.ticking.today))
    }
}

/// A hash for keys that never leave memory.
pub fn mix(x: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

pub fn heading_scale(level: u8) -> f32 {
    [1.75, 1.45, 1.25, 1.12, 1.05, 1.0][(level.clamp(1, 6) - 1) as usize]
}

/// Height of a row of ordinary text.
pub fn row_height(size: f32, p: &Palette) -> f32 {
    (size * p.prose.spacing).round()
}

/// Left and right edge of a line's text, from the quotes and lists around it.
pub fn edges(m: &Model, line: usize, width: f32) -> (f32, f32) {
    let (mut x, mut right) = (0.0, width);
    for q in m.quotes_of(line) {
        let q = &m.quotes[q];
        x += q.base as f32 * STEP;
        if q.callout.is_some() {
            x += PAD;
            right -= PAD;
        } else {
            x += QUOTE;
        }
    }
    (x + m.lines[line].depth as f32 * STEP, right)
}

/// Extra room above the first and below the last line of callouts.
pub fn pads(m: &Model, line: usize) -> (f32, f32) {
    let (mut top, mut bottom) = (0.0, 0.0);
    for q in m.quotes_of(line) {
        let q = &m.quotes[q];
        if q.callout.is_some() {
            top += if q.lines.start == line { CALLOUT } else { 0.0 };
            bottom += if q.lines.end == line + 1 { CALLOUT } else { 0.0 };
        }
    }
    (top, bottom)
}

pub fn sign_icon(sign: Sign) -> &'static str {
    match sign {
        Sign::Rank(2..) => icon::CARET_DOUBLE_UP,
        Sign::Rank(1) => icon::CARET_UP,
        Sign::Rank(..-1) => icon::CARET_DOUBLE_DOWN,
        Sign::Rank(_) => icon::CARET_DOWN,
        Sign::Repeats => icon::ARROWS_CLOCKWISE,
    }
}

/// A text for a list, with its formatting but without the symbols.
pub fn brief(text: &str, size: f32, color: Color32, done: bool, p: &Palette) -> LayoutJob {
    let row = (size * 1.45).round();
    let base = Base { size, weight: 400.0, color, row, mono: false, done };
    let mut elems = inline::parse(text, &HashMap::new());
    for e in &mut elems {
        e.shown = match &e.kind {
            Kind::Sign(sign) => Some(sign_icon(*sign).to_owned()),
            Kind::Rule { text, .. } => Some(format!("{}{text}", icon::ARROWS_CLOCKWISE)),
            _ => e.shown.take(),
        };
    }
    let all = 0..text.len();
    let s = shown::show(Shown::default(), text, &elems, all, 0, Look::Read, |_| false);
    let mut job = LayoutJob::default();
    for (r, style) in &s.runs {
        let f = format(*style, &base, p);
        if style & shown::DATE != 0 {
            date(&mut job, &s.text[r.clone()], f);
        } else {
            theme::append(&mut job, &s.text[r.clone()], 0.0, f);
        }
    }
    job
}

/// Adds a date or a sign, whose icon comes from another font.
fn date(job: &mut LayoutJob, text: &str, mut f: TextFormat) {
    let own = |c: &char| ('\u{e000}'..='\u{f8ff}').contains(c);
    let end = text.chars().next().filter(own).map_or(0, char::len_utf8);
    if end > 0 {
        let icon = TextFormat {
            font_id: theme::icons(f.font_id.size),
            coords: Default::default(),
            ..f.clone()
        };
        job.append(&text[..end], 0.0, icon);
        f.font_id.size *= 0.92;
    }
    job.append(&text[end..], if end > 0 { 3.0 } else { 0.0 }, f);
}

fn format(s: Style, b: &Base, p: &Palette) -> TextFormat {
    let has = |x: Style| s & x != 0;
    let color = match () {
        _ if has(shown::FAINT) => p.faint,
        _ if has(shown::MISSING) => p.accent.gamma_multiply(0.6),
        _ if has(shown::LINK | shown::TAG) => p.accent,
        _ if b.done => p.faint,
        _ if has(shown::LATE) => p.red,
        _ if has(shown::SOON) => p.accent,
        _ if has(shown::DATE) && !has(shown::VALUE) => p.muted,
        _ => b.color,
    };
    let small = has(shown::SUB | shown::SUP);
    let size = if small { b.size * 0.72 } else { b.size };
    let mut f = if b.mono {
        theme::mono(size, color)
    } else if has(shown::CODE | shown::MATH | shown::KEY) {
        theme::mono(size * 0.88, color)
    } else {
        let weight = if has(shown::BOLD) { b.weight.max(700.0) } else { b.weight };
        theme::prose(p, size, weight, has(shown::ITALIC), color)
    };
    f.italics |= has(shown::MATH);
    f.line_height = Some(b.row);
    if has(shown::SUP) {
        f.valign = eframe::egui::Align::TOP;
        f.line_height = Some((b.row * 0.8).round());
    }
    if has(shown::SUB) {
        f.valign = eframe::egui::Align::BOTTOM;
        f.line_height = Some((b.row * 0.8).round());
    }
    if has(shown::STRIKE) || b.done && !has(shown::FAINT | shown::DATE) {
        f.strikethrough = Stroke::new(1.0, color);
    }
    if has(shown::UNDERLINE) {
        f.underline = Stroke::new(1.0, color);
    }
    f
}

/// Style shared by a whole piece of text.
#[derive(Clone, Copy)]
struct Base {
    size: f32,
    weight: f32,
    color: Color32,
    row: f32,
    mono: bool,
    done: bool,
}

pub struct Layouter<'a, 'b> {
    pub ui: &'a Ui,
    pub text: &'a str,
    pub model: &'a Model,
    pub env: &'a mut Env<'b>,
    pub width: f32,
    /// Places in the note where symbols are shown.
    pub points: &'a [usize],
    pub tables: &'a mut HashMap<u64, Arc<Vec<f32>>>,
    /// The last formula without a mistake, and where the block with it begins.
    pub good: &'a mut Option<(usize, Formula)>,
    /// What the code above leaves open.
    pub carry: Carry,
    /// The place in the line of a picture that is being resized, and its width.
    pub sizing: Option<(usize, f32)>,
    pub key: u64,
}

impl Layouter<'_, '_> {
    fn base(&self) -> Base {
        let (size, color) = (self.env.size, self.env.palette.text);
        Base {
            size,
            weight: 400.0,
            color,
            row: row_height(size, self.env.palette),
            mono: false,
            done: false,
        }
    }

    fn mono(&self) -> Base {
        let b = self.base();
        Base { size: b.size * 0.88, mono: true, row: (b.size * 1.45).round(), ..b }
    }

    fn src(&self, r: Range<usize>) -> &str {
        &self.text[r]
    }

    fn format(&self, s: Style, b: &Base) -> TextFormat {
        format(s, b, self.env.palette)
    }

    fn frag(&self, s: Shown, base: &Base, pos: Vec2, wrap: f32) -> Frag {
        let mut job = LayoutJob::default();
        let mut fills: Vec<(Range<usize>, Fill)> = Vec::new();
        let (formulas, feet) = self.formulas(&s, base, wrap);
        let mut set = formulas.iter();
        let mut next = set.next();
        let boxed = |s: Style| s & (shown::CODE | shown::TAG | shown::KEY);
        let mut last = 0;
        for (r, style) in &s.runs {
            // Text in a box needs some room on both sides.
            let gap = if boxed(*style) != boxed(last) && r.start > 0 { 4.0 } else { 0.0 };
            last = *style;
            let mut from = r.start;
            while let Some((place, m)) = next.filter(|n| n.0.end <= r.end) {
                if from < place.start {
                    let text = &s.text[from..place.start];
                    theme::append(&mut job, text, 0.0, self.format(*style, base));
                }
                let mut f = self.format(*style & !shown::MATH, base);
                f.line_height = Some(feet.room(m));
                let mut size = LayoutJob::default();
                size.append("\u{a0}", 0.0, f.clone());
                let galley = self.ui.fonts_mut(|fonts| fonts.layout_job(size));
                let own = galley.rows.first().and_then(|r| r.glyphs.first());
                let own = own.map_or(0.0, |g| g.advance_width);
                let half = place.start + shown::PLACE.len() / 2;
                job.append(&s.text[place.start..half], 0.0, f.clone());
                job.append(&s.text[half..place.end], m.width - 2.0 * own, f);
                from = place.end;
                next = set.next();
            }
            if from < r.end && style & shown::DATE != 0 {
                date(&mut job, &s.text[from..r.end], self.format(*style, base));
            } else if from < r.end {
                theme::append(&mut job, &s.text[from..r.end], gap, self.format(*style, base));
            }
            for (flag, fill) in [
                (shown::CODE, Fill::Code),
                (shown::MARK, Fill::Mark),
                (shown::TAG, Fill::Tag),
                (shown::KEY, Fill::Key),
            ] {
                if style & flag == 0 {
                    continue;
                }
                match fills.iter_mut().rev().find(|f| f.1 == fill) {
                    Some(f) if f.0.end == r.start => f.0.end = r.end,
                    _ => fills.push((r.clone(), fill)),
                }
            }
        }
        if s.runs.is_empty() {
            job.append("", 0.0, self.format(0, base));
        }
        if feet.center {
            job.sections.iter_mut().for_each(|s| s.format.valign = eframe::egui::Align::Center);
        }
        let mut f = self.place(job, s.map, fills, pos, wrap);
        let count = |at: usize| s.text[..at].chars().count();
        f.formulas = formulas.into_iter().map(|(r, m)| (count(r.start), m)).collect();
        f.feet = feet;
        f
    }

    /// Dates are shown by how near they are, and signs as icons.
    fn day(&self, e: &mut Elem, done: bool) {
        if self.env.look == Look::Source {
            return;
        }
        let today = self.env.ticking.today;
        e.shown = match &mut e.kind {
            Kind::Day { when, day, tone } => {
                *tone = match (*when, (*day - today).num_days()) {
                    _ if done => 0,
                    (When::Due, ..0) => shown::LATE,
                    (When::Due | When::Planned, 0) => shown::SOON,
                    _ => 0,
                };
                let icon = match when {
                    When::Due => icon::CALENDAR_BLANK,
                    When::Planned => icon::HOURGLASS_MEDIUM,
                    When::Start => icon::FLAG,
                    When::Added => icon::PLUS,
                    When::Done => icon::CHECK,
                    When::Dropped => icon::X,
                };
                Some(format!("{icon}{}", date::short(*day, today)))
            }
            Kind::Sign(sign) => Some(sign_icon(*sign).to_owned()),
            Kind::Rule { text, .. } => Some(format!("{}{text}", icon::ARROWS_CLOCKWISE)),
            _ => return,
        };
    }

    /// Typesets the formulas in a text and finds out how much room the rows need for them.
    fn formulas(&self, s: &Shown, base: &Base, room: f32) -> (Vec<(Range<usize>, Formula)>, Feet) {
        let mut feet = Feet { center: false, row: base.row, up: 0.0 };
        if s.formulas.is_empty() {
            return (Vec::new(), feet);
        }
        let set = s.formulas.iter().filter_map(|p| {
            Some((p.range.clone(), self.formula(&p.tex, p.display, base, room).ok()?))
        });
        let set: Vec<_> = set.collect();
        let mut letter = LayoutJob::default();
        letter.append("x", 0.0, self.format(0, base));
        feet.up = self.baseline(&letter);
        feet.center = set.iter().any(|m| m.1.down + 2.0 > base.row - feet.up);
        (set, feet)
    }

    fn formula(&self, tex: &str, display: bool, base: &Base, room: f32) -> Result<Formula, String> {
        let color = if base.done { self.env.palette.faint } else { base.color };
        let style = math::Style { display, size: base.size, color, room: room.max(40.0) };
        self.env.images.formulas.get(self.ui.ctx(), tex, style)
    }

    fn place(
        &self,
        mut job: LayoutJob,
        map: Map,
        fills: Vec<(Range<usize>, Fill)>,
        pos: Vec2,
        wrap: f32,
    ) -> Frag {
        job.wrap.max_width = wrap.max(40.0);
        let galley = self.ui.fonts_mut(|f| f.layout_job(job.clone()));
        let row = job.sections.first().and_then(|s| s.format.line_height).unwrap_or(0.0);
        let first = galley.rows.first().map_or(row, |r| r.height());
        let feet = Feet { center: false, row, up: 0.0 };
        Frag { job, map, pos, size: galley.size(), fills, formulas: Vec::new(), feet, first }
    }

    /// True when a point is within the given part of the note, or at its edges.
    fn at(&self, r: Range<usize>) -> bool {
        self.points.iter().any(|p| r.start <= *p && *p <= r.end)
    }

    pub fn line(&mut self, i: usize) -> Laid {
        if self.env.look == Look::Source {
            return self.source(i);
        }
        let l = &self.model.lines[i];
        let (inset, right) = edges(self.model, i, self.width);
        let (top, bottom) = pads(self.model, i);
        let mut laid = match l.role {
            Role::Text | Role::Heading(_) | Role::Item(_) | Role::Callout | Role::Footnote => {
                self.inline(i, inset, right, top)
            }
            Role::Blank => self.blank(l, inset, right, top),
            Role::Fence | Role::Code if self.model.draws(l.block) => {
                self.diagram(i, inset, right, top)
            }
            Role::Fence | Role::Code if self.model.asks(l.block) => {
                self.search(i, inset, right, top)
            }
            Role::Fence | Role::Code => self.code(i, inset, right, top),
            Role::TableHead | Role::TableRule | Role::TableRow => self.row(i, inset, right, top),
            Role::Front | Role::Property => self.property(i, right),
            Role::Math => self.math(i, inset, right, top),
            _ => self.raw(i, inset, right, top),
        };
        laid.height += bottom;
        laid
    }

    /// Markdown as it was written, with colors only.
    fn source(&mut self, i: usize) -> Laid {
        let l = &self.model.lines[i];
        let at = l.content - l.start;
        let mut base = self.base();
        let shown = if l.inline() {
            if let Role::Heading(n) = l.role {
                base = heading(&base, n);
            }
            let start = Shown::plain(self.src(l.start..l.content), 0, shown::FAINT);
            let (p, elems) = self.paragraph(i);
            shown::show(start, &p.text, &elems, p.part(i), at, Look::Source, |_| true)
        } else {
            let faint = !matches!(l.role, Role::Code | Role::Math | Role::Blank) && !l.table();
            if l.role != Role::Blank {
                base = self.mono();
            }
            Shown::plain(self.src(l.range()), 0, if faint { shown::FAINT } else { 0 })
        };
        let frag = self.frag(shown, &base, Vec2::ZERO, self.width);
        Laid {
            height: frag.size.y,
            middle: base.row / 2.0,
            frags: vec![frag],
            ..Default::default()
        }
    }

    fn paragraph(&self, line: usize) -> (Paragraph, Vec<Elem>) {
        let p = self.model.paragraph(self.text, line);
        let mut elems = inline::parse(&p.text, &self.model.refs);
        let done = matches!(self.model.lines[line].role, Role::Item(m) if m.done());
        for e in &mut elems {
            self.set(e, &p.text);
            self.day(e, done);
            let before = p.text[..e.range.start].rsplit('\n').next().unwrap_or_default();
            let after = p.text[e.range.end..].split('\n').next().unwrap_or_default();
            if !(before.trim().is_empty() && after.trim().is_empty()) {
                self.settle(e);
            }
        }
        (p, elems)
    }

    /// Formulas without a mistake are shown instead of their source.
    fn set(&self, e: &mut Elem, text: &str) {
        if e.kind != Kind::Math || self.env.look == Look::Source {
            return;
        }
        let display = text[e.range.clone()].starts_with("$$");
        if self.formula(&text[e.inner.clone()], display, &self.base(), self.width).is_ok() {
            e.shown = Some(shown::PLACE.to_owned());
        }
    }

    /// Files that cannot be shown become links when they are part of a sentence.
    fn settle(&self, e: &mut Elem) {
        let Kind::Image { dest, alt } = &e.kind else { return };
        let label = match dest {
            // Showing it would need the network, which opening a note must never use.
            Dest::Url(url) => Some(if alt.is_empty() { url.clone() } else { alt.clone() }),
            Dest::Note { target, .. } => {
                let file = self.env.vault.resolve_file(target, self.env.note);
                let note = self.env.vault.resolve(target, self.env.note);
                let visible =
                    file.is_some() && is_image(target) || note.is_some_and(|n| n != self.env.note);
                (!visible).then(|| target.clone())
            }
            Dest::Tag(_) | Dest::Day(_) | Dest::Rule { .. } => None,
        };
        if let Some(label) = label {
            e.kind = Kind::Link(dest.clone());
            e.inner = e.range.clone();
            e.shown = Some(label);
        }
    }

    fn missing(&self, dest: &Dest) -> bool {
        let Dest::Note { target, .. } = dest else { return false };
        self.env.vault.resolve(target, self.env.note).is_none()
            && self.env.vault.resolve_file(target, self.env.note).is_none()
    }

    /// Collects the links of a piece of text and dims the ones that lead nowhere yet.
    fn links(
        &self,
        s: &mut Shown,
        elems: &[Elem],
        frag: usize,
        out: &mut Vec<Link>,
        open: &[bool],
    ) {
        for (range, i) in &s.links {
            let Some(dest) = elems[*i].dest() else { continue };
            if self.missing(&dest) {
                for run in s.runs.iter_mut().filter(|r| r.1 & shown::LINK != 0) {
                    if range.start <= run.0.start && run.0.end <= range.end {
                        run.1 |= shown::MISSING;
                    }
                }
            }
            out.push(Link { frag, range: range.clone(), dest, open: open[*i] });
        }
    }

    fn inline(&mut self, i: usize, mut inset: f32, right: f32, top: f32) -> Laid {
        let p = *self.env.palette;
        let l = &self.model.lines[i];
        let live = self.env.look == Look::Live;
        let mut base = self.base();
        let (mut above, mut below) = (0.0, 0.0);
        // Heading marks show up whenever the cursor is on the line, others only when it is in them.
        let mut raw = live && self.points.iter().any(|x| l.start <= *x && *x < l.content);
        let mut prefix = l.start..l.content;
        match l.role {
            Role::Heading(n) => {
                base = heading(&base, n);
                if i > 0 {
                    above =
                        (self.env.size * [0.9, 0.8, 0.6, 0.5, 0.4, 0.4][n as usize - 1]).round();
                }
                below = (self.env.size * 0.2).round();
                if live && self.at(l.range()) && !raw {
                    raw = true;
                    prefix.start = l.marker;
                }
            }
            Role::Item(m) => {
                base.done = m.done();
                (above, below) = (1.0, 2.0);
                if m.number.is_some() && m.task.is_some() {
                    inset += STEP - 4.0;
                }
            }
            Role::Callout => {
                base.weight = 650.0;
                base.color = self.model.callout(i).map_or(p.text, |c| p.callout(&c.kind));
                inset += 24.0;
            }
            Role::Footnote => {
                base.size *= 0.92;
                base.color = p.muted;
                inset += STEP;
            }
            _ if l.quote != 0 && self.model.quotes[l.quote].callout.is_none() => {
                base.color = p.muted;
            }
            Role::Text => {
                // The rest of a finished item is finished as well.
                let first = &self.model.lines[self.model.blocks[l.block].lines.start];
                base.done = matches!(first.role, Role::Item(m) if m.done());
            }
            _ => {}
        }
        let (para, elems) = self.paragraph(i);
        let open: Vec<bool> = elems
            .iter()
            .map(|e| {
                let touched = |x: &usize| {
                    para.locate(*x).is_some_and(|x| e.range.start <= x && x <= e.range.end)
                };
                live && self.points.iter().any(touched)
            })
            .collect();
        let is_open =
            |e: &Elem| elems.iter().position(|x| std::ptr::eq(x, e)).is_some_and(|i| open[i]);
        let part = para.part(i);
        let at = l.content - l.start;
        let mut text = shown::show(
            Shown::default(),
            &para.text,
            &elems,
            part.clone(),
            at,
            self.env.look,
            is_open,
        );
        let mut laid = Laid { inset, raw, ..Default::default() };
        self.links(&mut text, &elems, 0, &mut laid.links, &open);
        for (e, _) in elems.iter().zip(&open).filter(|(e, open)| **open && e.kind == Kind::Math) {
            let (from, to) = (e.range.start.max(part.start), e.range.end.min(part.end));
            if from < to {
                let display = para.text[e.range.clone()].starts_with("$$");
                let draft =
                    self.formula(&para.text[e.inner.clone()], display, &base, right - inset);
                laid.drafts.push((at + from - part.start..at + to - part.start, draft));
            }
        }
        let images: Vec<&Elem> = text.images.iter().map(|i| &elems[*i]).collect();
        let bare = !images.is_empty() && text.text.trim().is_empty();
        let y = top + above;
        let frag = self.frag(text, &base, vec2(inset, y), right - inset);
        laid.middle = frag.middle();
        let mut bottom = y + if bare { 0.0 } else { frag.size.y };
        laid.frags.push(frag);
        if raw && !prefix.is_empty() {
            // Raw markers end where the text starts, so showing them never moves the text.
            let mut b = Base { size: base.size * 0.72, weight: 400.0, color: p.faint, ..base };
            b.done = false;
            let s = Shown::plain(self.src(prefix.clone()), prefix.start - l.start, shown::FAINT);
            let mut f = self.frag(s, &b, vec2(0.0, y), f32::INFINITY);
            f.pos.x = inset - f.size.x;
            f.pos.y += self.baseline(&laid.frags[0].job) - self.baseline(&f.job);
            laid.frags.insert(0, f);
            for link in &mut laid.links {
                link.frag += 1;
            }
        }
        self.pictures(&images, (part.start, at), &mut laid, &mut bottom, inset..right);
        laid.height = bottom + below;
        laid
    }

    /// Places images side by side, and remembers notes that are shown inside this one.
    fn pictures(
        &mut self,
        images: &[&Elem],
        (from, to): (usize, usize),
        laid: &mut Laid,
        y: &mut f32,
        Range { start: left, end: right }: Range<f32>,
    ) {
        let (mut x, mut row) = (left, 0.0f32);
        for e in images {
            let Kind::Image { dest, alt } = &e.kind else { continue };
            let picture = match dest {
                Dest::Note { target, .. } if is_image(target) => {
                    let file = self.env.vault.resolve_file(target, self.env.note);
                    let path = file.map(|f| self.env.vault.abs(&f));
                    path.and_then(|p| Some((self.env.images.size(&p)?, p)))
                }
                _ => None,
            };
            let Some((full, path)) = picture else {
                laid.embeds.push(Embed::File(dest.clone(), alt.clone()));
                continue;
            };
            let at = to + e.range.start.saturating_sub(from);
            let room = (right - left).max(1.0);
            let usual = ((640.0 / full.y.max(1.0)).min(1.0) * full.x).min(room);
            let dragged = self.sizing.filter(|s| s.0 == at).map(|s| s.1);
            let wanted = dragged.or_else(|| picture::width_in(alt));
            let width = wanted.unwrap_or(usual).clamp(1.0, room);
            let size = vec2(width, (full.y * width / full.x.max(1.0)).round());
            if x > left && x + size.x > right {
                *y += row;
                (x, row) = (left, 0.0);
            }
            let rect = Rect::from_min_size(pos2(x, *y + 6.0), size);
            laid.pictures.push(Picture { path, at, rect, usual, room });
            x += size.x + 8.0;
            row = row.max(size.y + 12.0);
        }
        *y += row;
    }

    /// Distance from the top of a piece of text to the baseline of its first row.
    fn baseline(&self, job: &LayoutJob) -> f32 {
        let galley = self.ui.fonts_mut(|f| f.layout_job(job.clone()));
        let row = galley.rows.first();
        match row.and_then(|r| r.glyphs.first()) {
            Some(g) => g.pos.y,
            None => {
                // An empty line still has a style. Measure a letter in it.
                let mut probe = LayoutJob::default();
                if let Some(s) = job.sections.first() {
                    probe.append("x", 0.0, s.format.clone());
                }
                let galley = self.ui.fonts_mut(|f| f.layout_job(probe));
                galley.rows.first().and_then(|r| r.glyphs.first()).map_or(0.0, |g| g.pos.y)
            }
        }
    }

    fn blank(&self, l: &Line, inset: f32, right: f32, top: f32) -> Laid {
        let base = self.base();
        let height = (base.row * 0.6).round();
        let y = top + ((height - base.row) / 2.0).round();
        let raw = self.env.look == Look::Live
            && self.points.iter().any(|x| l.start <= *x && *x < l.content);
        let size = l.content - l.start;
        let s = if raw {
            Shown::plain(self.src(l.start..l.content), 0, shown::FAINT)
        } else {
            Shown::hidden(0, size)
        };
        let mut frag = self.frag(s, &base, vec2(inset, y), right - inset);
        if raw {
            frag.pos.x = inset - frag.size.x;
        }
        Laid {
            frags: vec![frag],
            height: top + height,
            inset,
            middle: top + height / 2.0,
            raw,
            ..Default::default()
        }
    }

    fn code(&self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let lines = &self.model.blocks[l.block].lines;
        let base = self.mono();
        let (start, wrap) = (inset + PAD, right - inset - 2.0 * PAD);
        let at = l.content - l.start;
        let body = self.src(l.content..l.end);
        if l.role == Role::Fence {
            let last = self.model.lines[lines.end - 1].end;
            let open =
                self.env.look == Look::Live && self.at(self.model.lines[lines.start].start..last);
            let s = if open {
                Shown::plain(body, at, shown::FAINT)
            } else {
                Shown::hidden(at, body.len())
            };
            let scale = if i == lines.start { 1.35 } else { 0.85 };
            let height = (self.env.size * scale).round();
            let base = Base { size: self.env.size * 0.72, row: height, ..base };
            let frag = self.frag(s, &base, vec2(start, top), wrap);
            let middle = top + height / 2.0;
            return Laid {
                frags: vec![frag],
                height: top + height,
                inset,
                middle,
                ..Default::default()
            };
        }
        let mut job = LayoutJob::default();
        let mut carry = self.carry;
        let lang = match &self.model.blocks[l.block].kind {
            BlockKind::Code { lang } => lang.as_str(),
            _ => "",
        };
        for (r, t) in code::tokens(body, lang, &mut carry) {
            let mut f = theme::mono(base.size, t.color(self.env.palette));
            f.line_height = Some(base.row);
            theme::append(&mut job, &body[r], 0.0, f);
        }
        if body.is_empty() {
            job.append("", 0.0, self.format(0, &base));
        }
        // Fences give code its room above and below. Without them it needs some of its own.
        let above = if lines.start == i { 8.0 } else { 0.0 };
        let below = if lines.end == i + 1 { 8.0 } else { 0.0 };
        let map = Shown::plain(body, at, 0).map;
        let y = top + above;
        let frag = self.place(job, map, Vec::new(), vec2(start, y), wrap);
        let height = y + frag.size.y + below;
        Laid { frags: vec![frag], height, inset, middle: y + base.row / 2.0, ..Default::default() }
    }

    /// A line of a formula that has lines of its own. Without a cursor in it, its first line
    /// shows the finished formula and the others take no space.
    fn math(&mut self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let lines = self.model.blocks[l.block].lines.clone();
        let (start, end) =
            (self.model.lines[lines.start].start, self.model.lines[lines.end - 1].end);
        let open = self.env.look == Look::Live && self.at(start..end);
        let Some(tex) = self.model.formula(self.text, l.block) else {
            return self.raw(i, inset, right, top);
        };
        let set = self.formula(&tex, true, &self.base(), right - inset);
        let space = (self.env.size * 0.6).round();
        if !open && let Ok(formula) = set {
            let body = l.end - l.marker;
            let hidden = Shown::hidden(l.marker - l.start, body);
            let frag = self.frag(hidden, &self.mono(), vec2(inset, top), right - inset);
            let mut laid = Laid { frags: vec![frag], inset, ..Default::default() };
            if i == lines.start {
                laid.height = top + space;
                self.sheet(&mut laid, formula, right, false);
                laid.height += space;
                laid.middle = laid.height / 2.0;
            }
            return laid;
        }
        let mut laid = self.tex(i, inset, right, top);
        if i + 1 < lines.end {
            return laid;
        }
        // While it is being written, the formula is below its source.
        let (formula, old) = match set {
            Ok(m) => {
                *self.good = Some((start, m.clone()));
                (Some(m), false)
            }
            Err(e) => {
                laid.mistake = Some((e, laid.height + 4.0));
                laid.height += (self.env.size * 1.5).round() + 4.0;
                let good = self.good.as_ref().filter(|g| open && g.0 == start);
                (good.map(|g| g.1.clone()), true)
            }
        };
        if let Some(m) = formula {
            laid.height += space;
            self.sheet(&mut laid, m, right, old);
        }
        laid.height += space;
        laid
    }

    /// A line of a search. The results are below the last one, or in place of all of them.
    fn search(&mut self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let lines = self.model.blocks[l.block].lines.clone();
        let area = self.model.lines[lines.start].start..self.model.lines[lines.end - 1].end;
        let query = self.model.query(self.text, l.block);
        let open = self.env.look == Look::Live && self.at(area) || query.is_none();
        let mut laid = if open {
            self.code(i, inset, right, top)
        } else {
            let hidden = Shown::hidden(l.content - l.start, l.end - l.content);
            let frag = self.frag(hidden, &self.mono(), vec2(inset, top), right - inset);
            Laid { frags: vec![frag], inset, ..Default::default() }
        };
        if i + 1 == lines.end {
            laid.embeds.extend(query.map(Embed::Results));
        }
        laid
    }

    /// A line of a diagram, which works like a formula with lines of its own.
    fn diagram(&mut self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let lines = self.model.blocks[l.block].lines.clone();
        let (start, end) =
            (self.model.lines[lines.start].start, self.model.lines[lines.end - 1].end);
        let open = self.env.look == Look::Live && self.at(start..end);
        let Some(source) = self.model.diagram(self.text, l.block) else {
            return self.code(i, inset, right, top);
        };
        let (palette, size) = (self.env.palette, (self.env.size * 0.92).round());
        let style = diagram::Style { palette, size, room: (right - inset).max(40.0) };
        let drawn = self.env.images.diagrams.get(self.ui.ctx(), &source, style);
        let space = (self.env.size * 0.6).round();
        if !open && !matches!(drawn, Diagram::Wrong(_)) {
            let hidden = Shown::hidden(l.content - l.start, l.end - l.content);
            let frag = self.frag(hidden, &self.mono(), vec2(inset, top), right - inset);
            let mut laid = Laid { frags: vec![frag], inset, ..Default::default() };
            if i == lines.start {
                laid.height = top + space;
                match drawn {
                    Diagram::Ready(picture) => self.sheet(&mut laid, picture, right, false),
                    // Its source is as good a guess as any for how high it will be.
                    _ => laid.height += self.mono().row * lines.len() as f32,
                }
                laid.height += space;
                laid.middle = laid.height / 2.0;
                laid.below = laid.height;
            }
            return laid;
        }
        let mut laid = self.code(i, inset, right, top);
        if i + 1 < lines.end {
            return laid;
        }
        // While it is being written, the diagram is below its source.
        let source = laid.height;
        let good = self.good.as_ref().filter(|g| open && g.0 == start).map(|g| g.1.clone());
        let (picture, old) = match drawn {
            Diagram::Ready(m) => {
                *self.good = Some((start, m.clone()));
                (Some(m), false)
            }
            Diagram::Soon => (good, false),
            Diagram::Wrong(e) => {
                laid.mistake = Some((e, laid.height + 6.0));
                laid.height += (self.env.size * 1.5).round() + 6.0;
                (good, true)
            }
        };
        if let Some(m) = picture {
            laid.height += space;
            self.sheet(&mut laid, m, right, old);
            laid.height += space;
        }
        laid.below = laid.height - source;
        laid
    }

    /// A line of a formula as it is written, with colors.
    fn tex(&self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let (l, base, p) = (&self.model.lines[i], self.mono(), self.env.palette);
        let body = self.src(l.marker..l.end);
        let mut job = LayoutJob::default();
        for (r, t) in code::tokens(body, "tex", &mut None) {
            let dollars = body[r.clone()].trim_matches('$').is_empty();
            let mut f = theme::mono(base.size, if dollars { p.faint } else { t.color(p) });
            f.line_height = Some(base.row);
            theme::append(&mut job, &body[r], 0.0, f);
        }
        if body.is_empty() {
            job.append("", 0.0, self.format(0, &base));
        }
        let map = Shown::plain(body, l.marker - l.start, 0).map;
        let frag = self.place(job, map, Vec::new(), vec2(inset, top), right - inset);
        let (height, middle) = (top + frag.size.y, top + base.row / 2.0);
        Laid { frags: vec![frag], height, inset, middle, raw: true, ..Default::default() }
    }

    /// Puts a formula in the middle of the page, below what is there already.
    fn sheet(&self, laid: &mut Laid, formula: Formula, right: f32, old: bool) {
        let room = right - laid.inset;
        // The number at the right edge moves the formula if there is not enough space for both.
        let tag = formula.tag.as_ref().map_or(0.0, |t| t.width + self.env.size);
        let x = ((room - formula.width) / 2.0).min(room - tag - formula.width).max(0.0);
        let pos = vec2(laid.inset + x, laid.height + formula.up);
        laid.height += formula.height().ceil();
        laid.sheet = Some(Sheet { formula, pos, right, old });
    }

    /// Lines that are shown as they are written, in the background.
    fn raw(&self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let read = self.env.look == Look::Read;
        if read && matches!(l.role, Role::Comment | Role::Definition)
            || l.role == Role::Underline && read
        {
            return Laid { height: top, inset, ..Default::default() };
        }
        let mut base = Base { color: self.env.palette.muted, ..self.mono() };
        if l.role == Role::Math {
            base.color = self.env.palette.text;
        }
        let at = l.marker - l.start;
        let body = self.src(l.marker..l.end);
        let faint =
            matches!(l.role, Role::Comment | Role::Definition | Role::Underline | Role::Rule);
        let hide = l.role == Role::Rule && !self.at(l.range());
        let s = if hide {
            Shown::hidden(at, body.len())
        } else {
            Shown::plain(body, at, if faint { shown::FAINT } else { 0 })
        };
        let frag = self.frag(s, &base, vec2(inset, top), right - inset);
        let height = top + if l.role == Role::Rule { base.row } else { frag.size.y };
        Laid {
            frags: vec![frag],
            height,
            inset,
            middle: top + base.row / 2.0,
            raw: !hide,
            ..Default::default()
        }
    }

    fn property(&self, i: usize, right: f32) -> Laid {
        let size = self.env.size * 0.92;
        let base = Base { size, row: (size * 1.6).round(), ..self.base() };
        let values = VALUES.min((right * 0.36).round());
        let line = |x: usize| self.src(self.model.lines[x].range());
        let l = &self.model.lines[i];
        let block = self.model.blocks[l.block].lines.clone();
        let all = self.model.lines[block.start].start..self.model.lines[block.end - 1].end;
        let live = self.env.look == Look::Live && self.at(all);
        let body = line(i);
        if l.role == Role::Front {
            let row = (self.env.size * 0.7).round();
            // The text below keeps some distance.
            let height = if i + 1 == block.end { row * 2.0 } else { row };
            let s = if live {
                Shown::plain(body, 0, shown::FAINT)
            } else {
                Shown::hidden(0, body.len())
            };
            let b = Base { size: self.env.size * 0.72, row, mono: true, ..base };
            let frag = self.frag(s, &b, Vec2::ZERO, right);
            return Laid { frags: vec![frag], height, ..Default::default() };
        }
        let mut laid = Laid { middle: base.row / 2.0, ..Default::default() };
        let blank = |x: usize, k: usize| line(x)[k + 1..].trim().is_empty();
        let owner = (block.start + 1..=i).rev().find_map(|x| Some((x, props::name(line(x))?)));
        let name = owner.map_or("", |(x, k)| &line(x)[..k]);
        let writing =
            |x: usize| self.env.look == Look::Live && self.at(self.model.lines[x].range());
        let mut from = props::start(body);
        // A name without a colon is still being written.
        if props::name(body).is_none() && !body.starts_with([' ', '\t', '-', '#']) {
            let muted = Base { color: self.env.palette.muted, ..base };
            let frag = self.frag(Shown::plain(body, 0, 0), &muted, Vec2::ZERO, right);
            laid.height = frag.size.y.max(base.row);
            laid.frags.push(frag);
            return laid;
        }
        if let Some(k) = props::name(body) {
            // A list shows its name beside the first item instead of above it.
            let list = i + 1 < block.end && line(i + 1).trim_start().starts_with("- ");
            if list && blank(i, k) && !writing(i) {
                return Laid::default();
            }
            let muted = Base { color: self.env.palette.muted, ..base };
            let name = Shown::plain(&body[..k], 0, 0);
            laid.frags.push(self.frag(name, &muted, Vec2::ZERO, values - 10.0));
        } else {
            // The dash of a list stays out of the way until the cursor is at it.
            if self.points.iter().any(|x| l.start <= *x && *x < l.start + from) {
                from = 0;
            }
            if owner.is_some_and(|(x, k)| x + 1 == i && blank(x, k) && !writing(x)) {
                laid.label = Some(name.to_owned());
            }
        }
        let value = &body[from..];
        let start = l.start + from;
        let mut s = Shown::default();
        if from > 0 && laid.frags.is_empty() {
            s = Shown::hidden(0, from);
        }
        let near = self.env.look == Look::Live && self.at(start..start + value.len());
        let tags = props::has_tags(name);
        let items = props::items(body, tags);
        let switch = match &items[..] {
            [props::Item { value: props::Value::Switch(on), whole, .. }] => {
                Some((whole.start, *on))
            }
            _ => None,
        };
        if let Some(switch) = switch.filter(|_| !near) {
            laid.switch = Some(switch);
            s.hide(from, value.len());
        } else {
            let elems = self.values(value, from, &items, tags);
            let open: Vec<bool> = elems
                .iter()
                .map(|e| {
                    let r = start + e.range.start..start + e.range.end;
                    // Brackets and quotes come and go together.
                    if e.inner.is_empty() { near } else { self.at(r) }
                })
                .collect();
            let is = |e: &Elem| elems.iter().position(|x| x == e).is_some_and(|i| open[i]);
            s = shown::show(s, value, &elems, 0..value.len(), from, self.env.look, is);
            self.links(&mut s, &elems, laid.frags.len(), &mut laid.links, &open);
        }
        let frag = self.frag(s, &base, vec2(values, 0.0), right - values);
        laid.height = frag.size.y.max(base.row);
        laid.frags.push(frag);
        laid
    }

    /// What there is in the values of a property, which begin at `from` in their line.
    fn values(&self, text: &str, from: usize, items: &[props::Item], tags: bool) -> Vec<Elem> {
        let today = self.env.ticking.today;
        let near = |r: &Range<usize>| r.start - from..r.end - from;
        let mut out = Vec::new();
        let mut add = |kind, range: Range<usize>, inner, shown| {
            if !range.is_empty() {
                out.push(Elem { kind, range, inner, shown });
            }
        };
        let mut last = 0;
        for item in items {
            let (whole, inner) = (near(&item.whole), near(&item.inner));
            // Brackets, and what is between the values.
            let gap = &text[last..whole.start];
            for (k, c) in gap.char_indices().filter(|(_, c)| "[,".contains(*c)) {
                let at = last + k..last + k + 1;
                // Between tags, the space is enough.
                match c {
                    ',' if !tags => {}
                    ',' => add(Kind::Escape, at.clone(), at, Some(" ".to_owned())),
                    _ => add(Kind::Escape, at.clone(), at.start..at.start, None),
                }
            }
            last = whole.end;
            for quote in [whole.start..inner.start, inner.end..whole.end] {
                let at = quote.start;
                add(Kind::Escape, quote, at..at, None);
            }
            let word = &text[inner.clone()];
            match &item.value {
                _ if tags => {
                    let name = word.trim_start_matches('#').to_owned();
                    add(Kind::Tag(name), inner.clone(), inner, None);
                }
                props::Value::Day(day) => {
                    let mut shown = date::format(&date::noon(*day), "ddd, D MMM YYYY");
                    if *day == today {
                        shown = "Today".to_owned();
                    }
                    if let Some(time) = word.get(11..) {
                        shown = format!("{shown}, {time}");
                    }
                    let shown = Some(format!("{}{shown}", icon::CALENDAR_BLANK));
                    let kind = Kind::Day { when: When::Due, day: *day, tone: shown::VALUE };
                    add(kind, inner.clone(), inner, shown);
                }
                props::Value::Web(url) => {
                    add(Kind::Url(url.clone()), inner.clone(), inner, None);
                }
                _ if word.contains("[[") => {
                    for e in inline::parse(word, &self.model.refs) {
                        let to = |r: Range<usize>| inner.start + r.start..inner.start + r.end;
                        if matches!(e.kind, Kind::Link(_))
                            && word[e.range.clone()].starts_with("[[")
                        {
                            add(e.kind, to(e.range), to(e.inner), e.shown);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(k) = text[last..].find(']') {
            let at = last + k;
            add(Kind::Escape, at..at + 1, at..at, None);
        }
        out
    }

    /// The text of a table cell with formatting, and whether it is a heading.
    fn cell(&self, line: usize, cell: Range<usize>) -> (Shown, Vec<Elem>, Vec<bool>) {
        let l = &self.model.lines[line];
        let row = self.src(l.content..l.end);
        let mut text = cell_text(row, cell.clone());
        // A space just typed at the end belongs to the text while the cursor is there.
        for p in self.points.iter().filter(|p| **p >= l.content) {
            let p = p - l.content;
            if cell.contains(&p) || p == cell.end {
                text.end = text.end.max(p);
                text.start = text.start.min(p);
            }
        }
        let mut elems = inline::parse(&row[text.clone()], &self.model.refs);
        for e in &mut elems {
            self.set(e, &row[text.clone()]);
            self.day(e, false);
            self.settle(e);
            // Pictures do not fit the rows of a table, so show their names.
            if let Kind::Image { dest: Dest::Note { target, .. }, .. } = &e.kind {
                e.shown = Some(target.clone());
                e.kind = Kind::Link(Dest::Note { target: target.clone(), heading: None });
                e.inner = e.range.clone();
            }
        }
        let live = self.env.look == Look::Live;
        let start = l.content + text.start;
        let open: Vec<bool> = elems
            .iter()
            .map(|e| live && self.at(start + e.range.start..start + e.range.end))
            .collect();
        let is = |e: &Elem| elems.iter().position(|x| x == e).is_some_and(|i| open[i]);
        let body = &row[text.clone()];
        let s = shown::show(
            Shown::default(),
            body,
            &elems,
            0..body.len(),
            l.content - l.start + text.start,
            self.env.look,
            is,
        );
        (s, elems, open)
    }

    fn row(&mut self, i: usize, inset: f32, right: f32, top: f32) -> Laid {
        let l = &self.model.lines[i];
        let block = &self.model.blocks[l.block];
        let BlockKind::Table(align) = &block.kind else { return Laid::default() };
        if l.role == Role::TableRule {
            return Laid { inset, ..Default::default() };
        }
        let columns = self.columns(l.block, align.len(), right - inset);
        let mut base = Base { size: self.env.size * 0.95, ..self.base() };
        if l.role == Role::TableHead {
            base.weight = 650.0;
        }
        let first = if block.lines.start == i { 4.0 } else { 0.0 };
        let mut laid =
            Laid { inset, middle: top + first + CELL.y + base.row / 2.0, ..Default::default() };
        let mut height = base.row;
        let row = self.src(l.content..l.end);
        for (c, cell) in cells(row).into_iter().enumerate().take(align.len()) {
            let (mut s, elems, open) = self.cell(i, cell);
            self.links(&mut s, &elems, laid.frags.len(), &mut laid.links, &open);
            let (a, b) = (columns[c], columns[c + 1]);
            let wide = b - a - 2.0 * CELL.x;
            let mut f = self.frag(s, &base, vec2(inset + a + CELL.x, top + first + CELL.y), wide);
            let spare = (wide - f.size.x).max(0.0);
            f.pos.x += match align[c] {
                Align::Left => 0.0,
                Align::Center => (spare / 2.0).round(),
                Align::Right => spare.round(),
            };
            height = height.max(f.size.y);
            laid.frags.push(f);
        }
        let last = if block.lines.end == i + 1 { 4.0 } else { 0.0 };
        laid.height = top + first + height + 2.0 * CELL.y + last;
        laid.columns = Some(columns);
        laid
    }

    /// Edges of the columns: as wide as their text, or shared out fairly when that is too much.
    fn columns(&mut self, block: usize, count: usize, room: f32) -> Arc<Vec<f32>> {
        if let Some(c) = self.tables.get(&self.key) {
            return c.clone();
        }
        let (mut full, mut least) = (vec![44.0f32; count], vec![44.0f32; count]);
        for i in self.model.blocks[block].lines.clone() {
            let l = &self.model.lines[i];
            if l.role == Role::TableRule {
                continue;
            }
            let mut base = Base { size: self.env.size * 0.95, ..self.base() };
            if l.role == Role::TableHead {
                base.weight = 650.0;
            }
            let row = self.src(l.content..l.end);
            for (c, cell) in cells(row).into_iter().enumerate().take(count) {
                let (s, ..) = self.cell(i, cell);
                let longest =
                    s.text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0);
                let f = self.frag(s, &base, Vec2::ZERO, f32::INFINITY);
                let chars = f.job.text.chars().count().max(1) as f32;
                let word = f.size.x * longest as f32 / chars * 1.1;
                full[c] = full[c].max(f.size.x + 2.0 * CELL.x + 1.0);
                least[c] = least[c].max(word.min(180.0) + 2.0 * CELL.x + 1.0);
            }
        }
        let (want, need): (f32, f32) = (full.iter().sum(), least.iter().sum());
        let widths: Vec<f32> = if want <= room {
            full
        } else if need >= room {
            least.iter().map(|w| w * room / need).collect()
        } else {
            let share = (room - need) / (want - need);
            full.iter().zip(&least).map(|(f, l)| l + (f - l) * share).collect()
        };
        let mut edges = vec![0.0];
        for w in widths {
            edges.push(edges[edges.len() - 1] + w.floor());
        }
        let edges = Arc::new(edges);
        self.tables.insert(self.key, edges.clone());
        edges
    }
}

fn heading(b: &Base, level: u8) -> Base {
    let size = b.size * heading_scale(level);
    Base { size, weight: 680.0, row: (size * 1.35).round().max(b.row), ..*b }
}
