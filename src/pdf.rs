//! PDF files: what their pages look like, what is written on them and where their links lead.

use crate::find::Pattern;
use eframe::egui::{ColorImage, Pos2, Rect, Vec2, pos2, vec2};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Object};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::kurbo::{self, Affine, BezPath, Point};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use std::collections::HashMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// How many files stay open.
const KEPT: usize = 8;
/// Pages can have parts in parts, which takes a lot of stack.
const STACK: usize = 64 << 20;
/// What a page is taken for until its file was read.
const USUAL: Vec2 = vec2(595.0, 842.0);
/// No table of contents needs more entries than this, and none is deeper.
const PARTS: usize = 5000;
const DEEPEST: u8 = 8;
/// How far letters reach below and above the line they stand on, in thousandths of their size.
const REACH: (f64, f64) = (-215.0, 800.0);
/// How many letters at both ends of a quote have to be the same as on the page.
const ENDS: usize = 32;
/// What lists begin their lines with.
pub const BULLETS: [char; 7] = ['•', '▪', '◦', '–', '‣', '∙', '●'];

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The name that the picture of a page goes by. It looks like a file inside of the PDF.
pub fn page(file: &Path, n: usize) -> PathBuf {
    file.join(n.to_string())
}

/// The file and the number of the page in such a name.
pub fn split(path: &Path) -> Option<(&Path, usize)> {
    let file = path.parent().filter(|f| is_pdf(f))?;
    Some((file, path.file_name()?.to_str()?.parse().ok()?))
}

/// The page that a link such as `[[file.pdf#page=3]]` leads to, counted from zero.
pub fn page_in(heading: Option<&str>) -> usize {
    let find = |h: &str| h.split('&').find_map(|p| p.trim().strip_prefix("page=")?.parse().ok());
    heading.and_then(find).map_or(0, |n: usize| n.saturating_sub(1))
}

/// Why a file cannot be shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    Missing,
    Locked,
    Broken,
}

/// An entry in the table of contents, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub text: String,
    pub level: u8,
    pub place: Place,
}

/// A page, and a distance from its top in points.
pub type Place = (usize, f32);

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Page(Place),
    Web(String),
}

/// What can be read and followed on a page.
#[derive(Debug, Default)]
pub struct Written {
    pub text: Text,
    pub links: Vec<(Rect, To)>,
}

/// An open PDF file.
pub struct Paper {
    pdf: Pdf,
    /// The sizes of its pages in points.
    pub pages: Vec<Vec2>,
    /// Its table of contents.
    pub parts: Vec<Part>,
    /// Places that have a name.
    names: OnceLock<HashMap<Vec<u8>, Place>>,
    written: Vec<OnceLock<Written>>,
    /// Whether all pages are being read, or were.
    asked: AtomicBool,
}

type Opened = Result<Arc<Paper>, Trouble>;
type Slot = Arc<OnceLock<Opened>>;

/// The files that were read last. All threads share them.
#[derive(Clone, Default)]
pub struct Papers(Arc<Mutex<Vec<(PathBuf, Slot)>>>);

impl Papers {
    fn slot(&self, file: &Path) -> Slot {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = all.iter().position(|f| f.0 == file).map(|i| all.remove(i));
        let found = found.unwrap_or_else(|| (file.to_owned(), Slot::default()));
        let slot = found.1.clone();
        all.insert(0, found);
        all.truncate(KEPT);
        slot
    }

    /// Reads a file, unless that was done already.
    pub fn read(&self, file: &Path) -> Opened {
        let open = || catch_unwind(|| Paper::open(file)).unwrap_or(Err(Trouble::Broken));
        self.slot(file).get_or_init(open).clone()
    }

    /// A file that was read. This never waits.
    pub fn known(&self, file: &Path) -> Option<Opened> {
        self.slot(file).get().cloned()
    }

    /// The size of a page, which is a guess until the file was read.
    pub fn size(&self, file: &Path, n: usize) -> Option<Vec2> {
        match self.known(file) {
            Some(paper) => paper.ok()?.pages.get(n).copied(),
            None => file.is_file().then_some(USUAL),
        }
    }

    pub fn forget(&self, file: &Path) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).retain(|f| f.0 != file);
    }
}

impl Paper {
    fn open(file: &Path) -> Opened {
        let bytes = std::fs::read(file).map_err(|_| Trouble::Missing)?;
        Self::new(bytes).map(Arc::new)
    }

    pub fn new(bytes: Vec<u8>) -> Result<Self, Trouble> {
        let pdf = Pdf::new(bytes).map_err(|e| match e {
            LoadPdfError::Decryption(_) => Trouble::Locked,
            LoadPdfError::Invalid => Trouble::Broken,
        })?;
        let size = |p: &Page| {
            let (w, h) = p.render_dimensions();
            if w.min(h) >= 1.0 { vec2(w, h) } else { USUAL }
        };
        let pages: Vec<Vec2> = pdf.pages().iter().map(size).collect();
        if pages.is_empty() {
            return Err(Trouble::Broken);
        }
        let written = pages.iter().map(|_| OnceLock::new()).collect();
        let (parts, names, asked) = Default::default();
        let mut paper = Self { pdf, pages, parts, names, written, asked };
        // A broken table of contents does not make the pages useless.
        paper.parts = catch_unwind(AssertUnwindSafe(|| paper.contents())).unwrap_or_default();
        Ok(paper)
    }

    /// A picture of a page with a width in pixels.
    pub fn paint(&self, n: usize, width: u32) -> Option<ColorImage> {
        let (page, size) = (self.pdf.pages().get(n)?, self.pages.get(n)?);
        let scale = width as f32 / size.x;
        let shape = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let settings = RenderSettings::default();
        let interpreter = InterpreterSettings::default();
        let map = render(page, &RenderCache::new(), &interpreter, &settings, &shape);
        let pixels = [usize::from(map.width()), usize::from(map.height())];
        Some(ColorImage::from_rgba_premultiplied(pixels, map.data_as_u8_slice()))
    }

    /// What is written on a page, if that was read already.
    pub fn written(&self, n: usize) -> Option<&Written> {
        self.written.get(n)?.get()
    }

    /// Reads what is written on a page.
    pub fn write_out(&self, n: usize) -> Option<&Written> {
        let read = || Some(Written { text: self.text(n)?, links: self.links(n) });
        let read = AssertUnwindSafe(read);
        Some(
            self.written
                .get(n)?
                .get_or_init(|| catch_unwind(read).ok().flatten().unwrap_or_default()),
        )
    }

    /// Reads all pages in the background, and calls `news` whenever there are more.
    pub fn read_all(self: &Arc<Self>, news: impl Fn() + Send + 'static) {
        if self.asked.swap(true, Relaxed) {
            return;
        }
        let paper = self.clone();
        let work = move || {
            for n in 0..paper.pages.len() {
                paper.write_out(n);
                if n % 16 == 15 || n + 1 == paper.pages.len() {
                    news();
                }
            }
        };
        let thread = std::thread::Builder::new().name("pages".into()).stack_size(STACK);
        // Without a thread, only the pages that were seen are searched.
        let running = thread.spawn(work);
        if cfg!(test) {
            running.unwrap().join().unwrap();
        }
    }

    fn text(&self, n: usize) -> Option<Text> {
        let (page, size) = (self.pdf.pages().get(n)?, self.pages.get(n)?);
        let turn = page.initial_transform(true).to_kurbo();
        let area = kurbo::Rect::new(0.0, 0.0, size.x.into(), size.y.into());
        let (cache, settings) = (InterpreterCache::new(), InterpreterSettings::default());
        let mut context = Context::new(turn, area, &cache, self.pdf.xref(), settings);
        let mut pen = Pen::default();
        interpret_page(page, &mut context, &mut pen);
        Some(pen.finish())
    }

    fn links(&self, n: usize) -> Vec<(Rect, To)> {
        let Some(page) = self.pdf.pages().get(n) else { return Vec::new() };
        let turn = page.initial_transform(true).to_kurbo();
        let Some(all) = page.raw().get::<Array<'_>>("Annots") else { return Vec::new() };
        let link = |a: Dict<'_>| {
            let kind = a.get::<Object<'_>>("Subtype")?.into_name()?;
            let area = a.get::<hayro::hayro_syntax::object::Rect>("Rect")?;
            let corners = [Point::new(area.x0, area.y0), Point::new(area.x1, area.y1)];
            let [a0, b0] = corners.map(|c| spot(turn * c));
            let to = (kind.as_str() == "Link").then(|| self.target(&a))??;
            Some((Rect::from_two_pos(a0, b0), to))
        };
        all.filter_iter::<Dict<'_>>().filter_map(link).collect()
    }

    /// Where a link or an entry in the table of contents leads.
    fn target(&self, from: &Dict<'_>) -> Option<To> {
        if let Some(dest) = from.get::<Object<'_>>("Dest") {
            return self.place(dest).map(To::Page);
        }
        let action = from.get::<Dict<'_>>("A")?;
        if let Some(url) = action.get::<Object<'_>>("URI")
            && let Object::String(url) = url
        {
            let url = String::from_utf8_lossy(url.as_bytes()).trim().to_owned();
            let safe = ["https://", "http://", "mailto:"];
            let safe = safe.iter().any(|s| url.to_lowercase().starts_with(s));
            return safe.then_some(To::Web(url));
        }
        let here = action.get::<Object<'_>>("S")?.into_name()?.as_str() == "GoTo";
        here.then(|| action.get::<Object<'_>>("D").and_then(|d| self.place(d)))?.map(To::Page)
    }

    fn place(&self, dest: Object<'_>) -> Option<Place> {
        let name = match &dest {
            Object::Name(n) => n.as_str().as_bytes().to_vec(),
            Object::String(s) => s.as_bytes().to_vec(),
            _ => return self.spelled_out(dest),
        };
        self.names.get_or_init(|| self.named()).get(&name).copied()
    }

    /// A place that is given by a page and what to see of it.
    fn spelled_out(&self, dest: Object<'_>) -> Option<Place> {
        let all = match dest {
            Object::Array(all) => all,
            Object::Dict(d) => d.get::<Array<'_>>("D")?,
            _ => return None,
        };
        let pages = self.pdf.pages();
        let mut items = all.raw_iter();
        let n = match items.next()? {
            MaybeRef::Ref(r) => pages.iter().position(|p| p.raw().obj_id() == Some(r.into()))?,
            MaybeRef::NotRef(Object::Number(n)) => n.as_f64() as usize,
            MaybeRef::NotRef(_) => return None,
        };
        let page = pages.get(n)?;
        let how = match items.next() {
            Some(MaybeRef::NotRef(Object::Name(how))) => how.as_str().to_owned(),
            _ => String::new(),
        };
        let numbers: Vec<Option<f64>> = items
            .map(|x| match x {
                MaybeRef::NotRef(Object::Number(n)) => Some(n.as_f64()),
                _ => None,
            })
            .collect();
        let top = match how.as_str() {
            "XYZ" => numbers.get(1),
            "FitH" | "FitBH" => numbers.first(),
            "FitR" => numbers.get(3),
            _ => None,
        };
        let turn = page.initial_transform(true).to_kurbo();
        let y = top.copied().flatten().map_or(0.0, |y| (turn * Point::new(0.0, y)).y as f32);
        Some((n, y.clamp(0.0, self.pages[n].y)))
    }

    fn catalog(&self) -> Option<Dict<'_>> {
        let xref = self.pdf.xref();
        xref.get::<Dict<'_>>(xref.root_id())
    }

    fn named(&self) -> HashMap<Vec<u8>, Place> {
        let mut out = HashMap::new();
        let Some(catalog) = self.catalog() else { return out };
        if let Some(old) = catalog.get::<Dict<'_>>("Dests") {
            for key in old.keys() {
                let place = old.get::<Object<'_>>(key.as_str()).and_then(|o| self.spelled_out(o));
                out.extend(place.map(|p| (key.as_str().as_bytes().to_vec(), p)));
            }
        }
        let tree = catalog.get::<Dict<'_>>("Names").and_then(|n| n.get::<Dict<'_>>("Dests"));
        let mut open: Vec<(Dict<'_>, u8)> = tree.map(|t| (t, 0)).into_iter().collect();
        while let Some((node, depth)) = open.pop() {
            if let Some(names) = node.get::<Array<'_>>("Names") {
                let mut items = names.iter::<Object<'_>>();
                while let (Some(name), Some(dest)) = (items.next(), items.next()) {
                    if let Object::String(name) = name
                        && let Some(place) = self.spelled_out(dest)
                    {
                        out.insert(name.as_bytes().to_vec(), place);
                    }
                }
            }
            if let Some(kids) = node.get::<Array<'_>>("Kids").filter(|_| depth < 20) {
                open.extend(kids.filter_iter::<Dict<'_>>().map(|k| (k, depth + 1)));
            }
        }
        out
    }

    fn contents(&self) -> Vec<Part> {
        let mut out = Vec::new();
        let first = self.catalog().and_then(|c| c.get::<Dict<'_>>("Outlines"));
        let first = first.and_then(|o| o.get::<Dict<'_>>("First"));
        let mut open: Vec<(Dict<'_>, u8)> = first.map(|f| (f, 1)).into_iter().collect();
        // Entries may point at each other in circles.
        for _ in 0..PARTS {
            let Some((entry, level)) = open.pop() else { break };
            let title = match entry.get::<Object<'_>>("Title") {
                Some(Object::String(s)) => words(s.as_bytes()),
                _ => String::new(),
            };
            let text = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some(To::Page(place)) = self.target(&entry).filter(|_| !text.is_empty()) {
                out.push(Part { text, level, place });
            }
            open.extend(entry.get::<Dict<'_>>("Next").map(|n| (n, level)));
            let inside = entry.get::<Dict<'_>>("First").filter(|_| level < DEEPEST);
            open.extend(inside.map(|n| (n, level + 1)));
        }
        out
    }
}

fn spot(p: Point) -> Pos2 {
    pos2(p.x as f32, p.y as f32)
}

/// Text in a file, which has one of two encodings.
fn words(bytes: &[u8]) -> String {
    const MORE: [char; 31] = [
        '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚',
        '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł', 'œ', 'š', 'ž',
    ];
    if let Some(wide) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units: Vec<u16> =
            wide.as_chunks().0.iter().map(|b: &[u8; 2]| u16::from_be_bytes(*b)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(text) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(text).into_owned();
    }
    let letter = |b: &u8| match b {
        0x80..=0x9e => MORE[usize::from(b - 0x80)],
        0xa0 => '€',
        _ => char::from(*b),
    };
    bytes.iter().map(letter).collect()
}

/// What is written on a page, in the order in which it was written.
#[derive(Debug, Default)]
pub struct Text {
    /// Everything, with breaks between the lines.
    pub all: String,
    /// Where each letter begins in it, and its place on the page in points.
    letters: Vec<(usize, Rect)>,
    lines: Vec<Row>,
    /// Only the letters and digits, all of them small, and where each is in the text. This is only
    /// needed for pages with quotes.
    bare: OnceLock<(String, Vec<(usize, usize)>)>,
}

#[derive(Debug)]
struct Row {
    /// Its part of the text, without the break.
    text: Range<usize>,
    /// Which letters are in it.
    letters: Range<usize>,
    rect: Rect,
    /// How high most of its letters are, and where they end.
    high: f32,
    base: f32,
    /// The width of all letters if they have the same one, like those of code.
    even: Option<f32>,
}

/// What is between two lines.
#[derive(PartialEq)]
enum Between {
    Nothing,
    /// The next line stands for itself, but belongs to what is around it.
    Line,
    Paragraph,
}

impl Text {
    /// The place between two letters that is closest to a point.
    pub fn at(&self, pos: Pos2) -> Option<usize> {
        let far = |r: &Row| {
            let away = pos - r.rect.clamp(pos);
            // A line at the same height is meant rather than one above or below.
            away.x.abs() + away.y.abs() * 4.0
        };
        let row = self.lines.iter().min_by(|a, b| far(a).total_cmp(&far(b)))?;
        let letters = &self.letters[row.letters.clone()];
        let near = |r: &Rect| (r.center().x - pos.x).abs();
        let (at, rect) = letters.iter().min_by(|a, b| near(&a.1).total_cmp(&near(&b.1)))?;
        if pos.x < rect.center().x {
            return Some(*at);
        }
        Some(at + self.all[*at..].chars().next().map_or(0, char::len_utf8))
    }

    /// Whether there is text at a point.
    pub fn is_at(&self, pos: Pos2) -> bool {
        self.lines.iter().any(|l| l.rect.contains(pos))
    }

    pub fn word(&self, at: usize) -> Range<usize> {
        let part = |c: &char| c.is_alphanumeric() || "'’-".contains(*c);
        let before =
            self.all[..at].chars().rev().take_while(part).map(char::len_utf8).sum::<usize>();
        let after = self.all[at..].chars().take_while(part).map(char::len_utf8).sum::<usize>();
        at - before..at + after
    }

    pub fn line(&self, at: usize) -> Range<usize> {
        let found = self.lines.iter().find(|l| l.text.start <= at && at <= l.text.end);
        found.map_or(at..at, |l| l.text.clone())
    }

    /// The part of the text that a quote was taken from, and whether it goes on on the next page.
    pub fn quoted(&self, written: &str) -> Option<(Range<usize>, bool)> {
        let (all, places) = self.bare.get_or_init(|| {
            let (mut all, mut places) = (String::new(), Vec::new());
            for (at, c) in self.all.char_indices() {
                if let Some(c) = bare(c) {
                    places.push((all.len(), at));
                    all.push(c);
                }
            }
            (all, places)
        });
        let quote: String = written.chars().filter_map(bare).collect();
        // Everything between the first and the last words belongs to it, even a changed word.
        let ends = quote.char_indices().nth(ENDS).map_or(quote.len(), |c| c.0);
        let last = quote.char_indices().rev().nth(ENDS).map_or(0, |c| c.0);
        let from = all.find(&quote[..ends]).filter(|_| quote.len() > 1);
        let end = |from: usize| Some(from + all[from..].find(&quote[last..])? + quote.len() - last);
        let to = from.and_then(end);
        let more = from.is_some() && to.is_none();
        let (from, to) = match from {
            Some(from) => (from, to.unwrap_or(all.len())),
            None if quote.len() > 1 => (0, end(0)?),
            None => return None,
        };
        // The same words far away from each other are not what was meant.
        if to - from > quote.len() * 2 + ENDS {
            return None;
        }
        let place = |at: usize| places[places.partition_point(|p| p.0 <= at) - 1].1;
        let (start, last) = (place(from), place(all[..to].char_indices().next_back()?.0));
        let end = last + self.all[last..].chars().next().map_or(0, char::len_utf8);
        // Brackets and full stops at its ends belong to it too.
        let head = written.trim_start().split(char::is_alphanumeric).next()?;
        let tail = written.trim_end().rsplit(char::is_alphanumeric).next()?;
        let head = if self.all[..start].ends_with(head) { head.len() } else { 0 };
        let tail = if self.all[end..].starts_with(tail) { tail.len() } else { 0 };
        Some((start - head..end + tail, more))
    }

    /// The places of a part of the text, one for each line.
    pub fn areas(&self, part: &Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        for row in &self.lines {
            if row.text.end <= part.start || row.text.start >= part.end {
                continue;
            }
            let letters = self.letters[row.letters.clone()].iter();
            let inside = letters.filter(|l| part.contains(&l.0)).map(|l| l.1);
            let Some(area) = inside.reduce(|a, b| a.union(b)) else { continue };
            // All of a line has the same height.
            let (top, bottom) = (row.rect.top(), row.rect.bottom());
            out.push(Rect::from_x_y_ranges(area.x_range(), top..=bottom));
        }
        out
    }

    /// A part of the text as someone would have typed it: lines only end with their paragraph, and
    /// words that were divided are whole again.
    pub fn copy(&self, part: &Range<usize>) -> String {
        let mut out = String::new();
        let mut last: Option<&Row> = None;
        for row in &self.lines {
            let (from, to) = (row.text.start.max(part.start), row.text.end.min(part.end));
            if from >= to {
                continue;
            }
            let text = &self.all[from..to];
            if let Some(last) = last.replace(row) {
                let hyphen = hyphen(&out).is_some();
                match self.between(last, row) {
                    Between::Paragraph => out.push_str("\n\n"),
                    Between::Line => {
                        out.push('\n');
                        let width = row.even.unwrap_or(f32::INFINITY);
                        let edge = self.lines.iter().filter(|l| l.even.is_some());
                        let edge = edge.map(|l| l.rect.left()).fold(f32::INFINITY, f32::min);
                        let far = ((row.rect.left() - edge) / width).round().max(0.0) as usize;
                        out.push_str(&" ".repeat(far.min(80)));
                    }
                    Between::Nothing if hyphen && text.starts_with(char::is_lowercase) => {
                        out.pop();
                    }
                    Between::Nothing if hyphen || out.ends_with(' ') => {}
                    Between::Nothing => out.push(' '),
                }
            }
            out.push_str(text);
        }
        out.trim().replace('\u{ad}', "")
    }

    /// Everything that a pattern finds. That may go on in the next line, even with a word that is
    /// divided there.
    pub fn find(&self, pattern: &Pattern) -> Vec<Range<usize>> {
        let mut flat = String::with_capacity(self.all.len());
        // Where something was left out, and how much that is up to there.
        let mut cuts = vec![(0, 0)];
        for (i, line) in self.all.split('\n').enumerate() {
            let gone = match hyphen(&flat) {
                Some(n) if line.starts_with(char::is_lowercase) => {
                    flat.truncate(flat.len() - n);
                    n + 1
                }
                Some(_) => 1,
                None => {
                    flat.push_str(if i == 0 { "" } else { " " });
                    0
                }
            };
            if gone > 0 {
                let before = cuts.last().map_or(0, |c| c.1);
                cuts.push((flat.len(), before + gone));
            }
            flat.push_str(line);
        }
        let left_out = |at: usize| cuts[cuts.partition_point(|c| c.0 <= at) - 1].1;
        let place = |m: Range<usize>| {
            let last = m.end.max(1) - 1;
            m.start + left_out(m.start)..m.end + left_out(last)
        };
        pattern.all(&flat).into_iter().map(place).collect()
    }

    fn between(&self, a: &Row, b: &Row) -> Between {
        let far = b.base - a.base;
        // It goes on in the next column.
        if far < 0.0 {
            return Between::Nothing;
        }
        if far > a.high.max(b.high) * 1.95 || (a.high / b.high.max(0.1) - 1.0).abs() > 0.12 {
            return Between::Paragraph;
        }
        let first = self.all[b.text.clone()].trim_start();
        let digits = first.bytes().take_while(u8::is_ascii_digit).count();
        let numbered = (1..=3).contains(&digits) && first[digits..].starts_with([')', '.']);
        if numbered || first.starts_with(BULLETS) || a.even.is_some() && b.even.is_some() {
            return Between::Line;
        }
        // Lines of one paragraph are about as long as the longest one near them.
        let near = self.lines.iter().filter(|l| l.rect.x_range().intersects(a.rect.x_range()));
        let right = near.map(|l| l.rect.right()).fold(0.0, f32::max);
        let short = right - a.rect.right() > a.rect.width().max(120.0) * 0.25;
        if short && first.starts_with(char::is_uppercase) {
            return Between::Paragraph;
        }
        Between::Nothing
    }
}

/// Collects the letters that are drawn.
#[derive(Default)]
struct Pen {
    text: Text,
    /// Where the line that is being written began, in the text and in the letters.
    line: (usize, usize),
    last: Option<Drawn>,
}

struct Drawn {
    letter: String,
    from: Point,
    end: Point,
    size: f64,
}

impl Pen {
    fn letter(&mut self, glyph: &Glyph<'_>, t: Affine) {
        let (letter, width) = match glyph {
            Glyph::Outline(g) => (g.as_unicode(), g.advance_width()),
            Glyph::Type3(g) => (g.as_unicode(), g.advance_width()),
        };
        let letter = match letter {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => return,
        };
        let letter = plain(&letter);
        let width = width.map_or(500.0, f64::from).max(1.0);
        let (from, end) = (t * Point::ORIGIN, t * Point::new(width, 0.0));
        let size = (t * Point::new(0.0, 1000.0) - from).hypot();
        let along = end - from;
        if letter.is_empty() || !(size > 0.5 && along.hypot().is_finite() && along.hypot() > 0.0) {
            return;
        }
        if let Some(last) = &self.last {
            // Some programs draw letters twice to make them bold.
            if last.letter == letter && (from - last.from).hypot() < size * 0.08 {
                return;
            }
            let way = along / along.hypot();
            let step = from - last.end;
            let most = size.max(last.size);
            let (ahead, aside) = (step.dot(way), step.cross(way).abs());
            if aside > most * 0.6 || ahead < most * -0.6 {
                self.end_line();
            } else if ahead > most * 0.1 && !self.text.all.ends_with(' ') {
                self.text.all.push(' ');
            }
        }
        let space = letter.trim().is_empty();
        if !space {
            let corner = |x: f64, y: f64| spot(t * Point::new(x, y));
            let (low, high) = REACH;
            let corners =
                [corner(0.0, low), corner(width, low), corner(0.0, high), corner(width, high)];
            let mut rect = Rect::from_points(&corners);
            // Each of several letters that are one sign gets a part of it.
            let part = rect.width() / letter.chars().count() as f32;
            rect.set_width(part);
            for c in letter.chars() {
                self.text.letters.push((self.text.all.len(), rect));
                self.text.all.push(c);
                rect = rect.translate(vec2(part, 0.0));
            }
        } else if self.text.all.len() > self.line.0 && !self.text.all.ends_with(' ') {
            self.text.all.push(' ');
        }
        self.last = Some(Drawn { letter, from, end, size });
    }

    fn end_line(&mut self) {
        let text = &mut self.text;
        while text.all.len() > self.line.0 && text.all.ends_with(' ') {
            text.all.pop();
        }
        let letters = self.line.1..text.letters.len();
        let areas: Vec<Rect> = text.letters[letters.clone()].iter().map(|l| l.1).collect();
        if let Some(rect) = areas.iter().copied().reduce(|a, b| a.union(b)) {
            let most = |f: fn(&Rect) -> f32| {
                let mut all: Vec<f32> = areas.iter().map(f).collect();
                all.sort_unstable_by(f32::total_cmp);
                all[all.len() / 2]
            };
            let (high, base, width) = (most(Rect::height), most(Rect::bottom), most(Rect::width));
            let same = areas.iter().all(|r| (r.width() - width).abs() < width * 0.02);
            let even = (same && areas.len() > 3).then_some(width);
            let all = self.line.0..text.all.len();
            text.lines.push(Row { text: all, letters, rect, high, base, even });
            text.all.push('\n');
        }
        self.line = (text.all.len(), text.letters.len());
        self.last = None;
    }

    fn finish(mut self) -> Text {
        self.end_line();
        self.text
    }
}

/// How long the hyphen is that a text ends with, if it is there because a word was divided.
fn hyphen(text: &str) -> Option<usize> {
    let mut end = text.chars().rev();
    let hyphen = end.next().filter(|c| ['-', '\u{ad}', '‐'].contains(c))?;
    end.next().filter(|c| c.is_alphabetic()).map(|_| hyphen.len_utf8())
}

/// A letter or digit as it is compared. Everything else may differ between a text and its quote.
fn bare(c: char) -> Option<char> {
    c.is_alphanumeric().then(|| c.to_lowercase().next().unwrap_or(c))
}

/// Letters that are one sign, written out, without anything that cannot be seen.
fn plain(letter: &str) -> String {
    let mut out = String::new();
    for c in letter.chars() {
        match c {
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            c if c.is_whitespace() => out.push(' '),
            c if c.is_control() || c == '\u{fffd}' => {}
            c => out.push(c),
        }
    }
    out
}

impl<'a> Device<'a> for Pen {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            self.letter(g, props.transform * g.transform());
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::find::Options;

    /// A file with lines of text on every page. The first page links to the web and to the last
    /// page, and every page is in the table of contents under its first line.
    pub fn sample(pages: &[&[&str]]) -> Vec<u8> {
        let n = pages.len();
        let (page, content, entry) = (|i| 10 + i, |i| 10 + n + i, |i| 10 + 2 * n + i);
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page(i))).collect();
        let mut objects = vec![
            (
                1,
                format!(
                    "<< /Type /Catalog /Pages 2 0 R /Outlines 3 0 R /Names << /Dests << \
                     /Names [(end) [{} 0 R /XYZ 0 392 0]] >> >> >>",
                    page(n - 1)
                ),
            ),
            (2, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" "))),
            (3, format!("<< /First {} 0 R /Last {} 0 R >>", entry(0), entry(n - 1))),
            (
                4,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                    .to_owned(),
            ),
            (
                5,
                "<< /Type /Annot /Subtype /Link /Rect [72 600 200 620] /A << /S /URI \
                 /URI (https://example.org/) >> >>"
                    .to_owned(),
            ),
            (
                6,
                "<< /Type /Annot /Subtype /Link /Rect [72 500 200 520] /A << /S /GoTo /D (end) >> >>"
                    .to_owned(),
            ),
        ];
        for (i, lines) in pages.iter().enumerate() {
            let links = if i == 0 { "/Annots [5 0 R 6 0 R]" } else { "" };
            objects.push((
                page(i),
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R \
                     /Resources << /Font << /F1 4 0 R >> >> {links} >>",
                    content(i)
                ),
            ));
            let shown: Vec<String> = lines.iter().map(|l| format!("({l}) Tj 0 -16 Td")).collect();
            let text = format!("BT /F1 12 Tf 72 720 Td {} ET", shown.join(" "));
            let stream = format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len());
            objects.push((content(i), stream));
            let next =
                if i + 1 < n { format!("/Next {} 0 R", entry(i + 1)) } else { String::new() };
            objects.push((
                entry(i),
                format!(
                    "<< /Title ({}) /Parent 3 0 R /Dest [{} 0 R /XYZ 0 732 0] {next} >>",
                    lines[0],
                    page(i)
                ),
            ));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut places = HashMap::new();
        for (id, text) in &objects {
            places.insert(*id, out.len());
            out.extend(format!("{id} 0 obj\n{text}\nendobj\n").bytes());
        }
        let (start, size) = (out.len(), objects.iter().map(|o| o.0).max().unwrap() + 1);
        out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
        for id in 1..size {
            let line = match places.get(&id) {
                Some(at) => format!("{at:010} 00000 n \n"),
                None => "0000000000 65535 f \n".to_owned(),
            };
            out.extend(line.bytes());
        }
        let end = format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n");
        out.extend(end.bytes());
        out
    }

    #[test]
    fn a_file_that_cannot_be_read_says_why() {
        let file = String::from_utf8(sample(&[&["Secret"]])).unwrap();
        let trouble = |file: &str| Paper::new(file.as_bytes().to_vec()).err();
        assert_eq!(trouble(&file), None);
        assert_eq!(trouble("Not a PDF"), Some(Trouble::Broken));
        // The keys do not belong to an empty password.
        let (keys, id) = ("ab".repeat(32), "<00> <00>");
        let locked = format!(
            "<< /Encrypt << /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O <{keys}> /U <{keys}> \
             >> /ID [{id}] /Size"
        );
        assert_eq!(trouble(&file.replace("<< /Size", &locked)), Some(Trouble::Locked));
    }

    #[test]
    fn pages_have_names() {
        let file = Path::new("Books/Seeds.PDF");
        assert!(is_pdf(file) && !is_pdf(Path::new("Books/pdf")));
        assert_eq!(split(&page(file, 12)), Some((file, 12)));
        assert_eq!(split(file), None);
        assert_eq!(split(Path::new("Books/3")), None);
        let pages = [None, Some("page=3"), Some("page=0"), Some("page=7&selection=1,2"), Some("x")];
        assert_eq!(pages.map(page_in), [0, 2, 0, 6, 0]);
    }

    #[test]
    fn a_file_is_read() {
        let bytes = sample(&[&["Seeds", "Sow early."], &["Water"], &["Harvest"]]);
        let paper = Paper::new(bytes).unwrap();
        assert_eq!(paper.pages, [vec2(612.0, 792.0); 3]);
        let part = |text: &str, n| Part { text: text.into(), level: 1, place: (n, 60.0) };
        assert_eq!(paper.parts, [part("Seeds", 0), part("Water", 1), part("Harvest", 2)]);
        assert!(paper.written(0).is_none());
        let written = paper.write_out(0).unwrap();
        assert_eq!(written.text.all, "Seeds\nSow early.\n");
        let link =
            |top: f32, to| (Rect::from_min_max(pos2(72.0, top), pos2(200.0, top + 20.0)), to);
        let web = To::Web("https://example.org/".into());
        assert_eq!(written.links, [link(172.0, web), link(272.0, To::Page((2, 400.0)))]);
        assert!(paper.written(0).is_some() && paper.write_out(3).is_none());
        // There is ink where the text says that it is.
        let picture = paper.paint(0, 1224).unwrap();
        assert_eq!(picture.resolution(), [1224, 1584]);
        let dark = |r: Rect| {
            let (x, y) = (r.left() as usize * 2..r.right() as usize * 2, r.top() as usize * 2);
            let y = y..r.bottom() as usize * 2;
            y.flat_map(|y| x.clone().map(move |x| (x, y))).filter(|p| picture[*p].r() < 90).count()
        };
        let area = written.text.areas(&(0..5))[0];
        assert!(area.contains(pos2(80.0, 68.0)), "{area:?}");
        assert!(dark(area) > 100 && dark(area.translate(vec2(200.0, 0.0))) == 0);
        assert!(paper.paint(3, 100).is_none());
        for (bytes, trouble) in [(b"%PDF-1.4".to_vec(), Trouble::Broken), (vec![], Trouble::Broken)]
        {
            assert_eq!(Paper::new(bytes).err(), Some(trouble));
        }
    }

    #[test]
    fn text_is_found_by_its_place() {
        let lines: &[&str] =
            &["Sow the seeds early in the year, if the ground is not fro-", "zen."];
        let paper = Paper::new(sample(&[lines])).unwrap();
        let text = &paper.write_out(0).unwrap().text;
        let at = |s: &str| text.all.find(s).unwrap();
        let area = |s: &str| text.areas(&(at(s)..at(s) + s.len()))[0];
        for word in ["Sow", "seeds", "zen"] {
            let r = area(word);
            assert!(text.is_at(r.center()));
            assert_eq!(text.at(r.left_center() + vec2(0.5, 0.0)), Some(at(word)));
            assert_eq!(text.at(r.right_center() - vec2(0.5, 0.0)), Some(at(word) + word.len()));
            assert_eq!(text.word(at(word) + 1), at(word)..at(word) + word.len());
        }
        // The margin belongs to the line beside it.
        let left = pos2(5.0, area("zen").center().y);
        assert!(!text.is_at(left));
        assert_eq!(text.at(left), Some(at("zen")));
        assert_eq!(text.line(at("zen") + 2), at("zen")..at("zen") + 4);
        assert_eq!(text.areas(&(0..text.all.len())).len(), 2);
        assert_eq!(text.copy(&(at("ground")..text.all.len())), "ground is not frozen.");
        assert_eq!(text.copy(&(at("ground")..at("is not"))), "ground");
        // A quote is found again, also if someone changed how it is written.
        let quoted = |quote: &str| text.quoted(quote).map(|(r, more)| (&text.all[r], more));
        assert_eq!(quoted("the *seeds* early"), Some(("the seeds early", false)));
        assert_eq!(quoted("is not frozen"), Some(("is not fro-\nzen", false)));
        assert_eq!(quoted("\"is not frozen."), Some(("is not fro-\nzen.", false)));
        let long = "early in the year, if the ground is not frozen. The next page goes on.";
        let rest = "early in the year, if the ground is not fro-\nzen.";
        assert_eq!(quoted(long), Some((rest, true)));
        assert_eq!((quoted("Something else"), quoted("")), (None, None));
        let find = |query: &str| {
            let pattern = Pattern::new(query, Options::default()).unwrap().unwrap();
            text.find(&pattern).into_iter().map(|r| &text.all[r]).collect::<Vec<_>>()
        };
        assert_eq!(find("frozen"), ["fro-\nzen"]);
        assert_eq!(find("not frozen."), ["not fro-\nzen."]);
        assert_eq!(find("THE SEEDS"), ["the seeds"]);
        assert_eq!((find("zen").len(), find("fro-").len()), (1, 0));
    }

    #[test]
    fn old_encodings_are_known() {
        assert_eq!(words(b"Caf\xe9 \x84 \xa0"), "Café — €");
        assert_eq!(words(&[0xfe, 0xff, 0x01, 0x41, 0, b'd']), "Łd");
        assert_eq!(words("\u{feff}Łódź".as_bytes()), "Łódź");
        assert_eq!(plain("ﬃ\u{a0}\u{2}x"), "ffi x");
    }
}
