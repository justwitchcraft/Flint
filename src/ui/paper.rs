//! The page on which PDF files are read.

use super::menu::entry;
use super::{job, pane::FOOT};
use crate::app::App;
use crate::buffer::Sel;
use crate::cmd::{Cmd, shortcut_text};
use crate::common::mix;
use crate::edit::ops;
use crate::find::Pattern;
use crate::html::escaped;
use crate::pdf::{self, Paper, Place, Text, To, Trouble};
use crate::render::{Action, Dest};
use crate::theme;
use crate::vault::{Vault, name, stem};
use crate::workspace::{self, Page};
use eframe::egui::{
    self, Align, Area, Color32, CursorIcon, Event, EventFilter, Frame, Id, Key, Label, Layout,
    Margin, Modifiers, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, Ui, UiBuilder, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Room between the pages, and beside them.
const GAP: f32 = 14.0;
const SIDE: f32 = 18.0;
/// Pages are not larger than this at first, compared to paper. Wide windows would make them huge.
const LARGE: f32 = 1.45;
/// How much smaller and larger they can be made.
const ZOOM: (f32, f32) = (0.3, 6.0);
/// Pages are only painted again once their size has stayed the same for this long.
const PAUSE: f64 = 0.12;
/// Where a page is seen after going to something on it.
const ABOVE: f32 = 24.0;
/// How far below the edge of the window someone reads, in points of the page.
const BELOW: f32 = 90.0;
/// The color behind what someone looks for, and around the match that is shown.
const FOUND: Color32 = Color32::from_rgba_premultiplied(80, 46, 0, 80);
const CURRENT: Color32 = Color32::from_rgb(214, 104, 0);
/// The color behind text that is quoted in a note.
const QUOTED: Color32 = Color32::from_rgba_premultiplied(102, 84, 24, 102);

/// A letter: its page, and where it is in the text of that.
type Spot = (usize, usize);

/// How far someone has read in a PDF, and what they look at.
pub struct Reader {
    /// What is at the top edge.
    pub place: Place,
    /// The place is new, and the view has to go there first.
    moved: bool,
    zoom: f32,
    /// How far the middle of the window is from the middle of the pages, in points.
    aside: f32,
    /// How large pages were when they were seen last.
    scale: f32,
    /// How large they were painted, and since when another size is wanted.
    painted: f32,
    since: f64,
    /// Selected text, from where it was started to where it goes.
    chosen: Option<(Spot, Spot)>,
    /// The page that is being read. The place may still be on the one before it.
    now: usize,
    /// The number of a page that is being typed.
    asked: Option<String>,
    /// Where on each page there is what someone looks for, if the page was searched already.
    pub found: Vec<Option<Vec<Range<usize>>>>,
    /// The one of them that is shown, with its page.
    current: Option<Spot>,
    /// It has to come into view.
    follow: bool,
    #[cfg(test)]
    probe: Vec<Pos2>,
}

impl Reader {
    pub fn new(place: Place) -> Self {
        Self {
            place,
            moved: true,
            zoom: 1.0,
            aside: 0.0,
            scale: 0.0,
            painted: 0.0,
            since: 0.0,
            chosen: None,
            now: place.0,
            asked: None,
            found: Vec::new(),
            current: None,
            follow: false,
            #[cfg(test)]
            probe: Vec::new(),
        }
    }

    pub fn go(&mut self, (page, y): Place) {
        // What is meant should not stick to the edge.
        let y = if y > 0.0 { (y - ABOVE).max(0.0) } else { -GAP * 0.6 };
        (self.place, self.moved) = ((page, y), true);
    }

    /// Where a page is on the screen, and how large.
    #[cfg(test)]
    pub fn probe(&self, n: usize) -> (Pos2, f32) {
        (self.probe[n], self.scale)
    }

    /// What someone looks at: a little below the edge of the window, on the page being read.
    pub fn here(&self) -> Place {
        let (n, y) = self.place;
        if self.now > n { (self.now, BELOW) } else { (n, y + BELOW) }
    }

    /// How many matches there are, and which one is shown.
    pub fn count(&self) -> (usize, Option<usize>) {
        let on = |n: usize| self.found[n].as_ref().map_or(0, Vec::len);
        let before = |(n, i): Spot| (0..n).map(on).sum::<usize>() + i;
        let current = self.current.filter(|c| c.1 < self.found.get(c.0).map_or(0, |_| on(c.0)));
        ((0..self.found.len()).map(on).sum(), current.map(before))
    }

    /// Goes to the next or the previous match.
    pub fn step(&mut self, back: bool) {
        let all = self.found.iter().enumerate();
        let all = all.flat_map(|(n, f)| (0..f.as_ref().map_or(0, Vec::len)).map(move |i| (n, i)));
        let all: Vec<Spot> = all.collect();
        // Without a match before, it goes on from the page that is being read.
        let here = self.current.unwrap_or((self.place.0, 0));
        let next = if back {
            all.iter().rfind(|m| **m < here).or(all.last())
        } else {
            let first = self.current.is_none();
            all.iter().find(|m| **m > here || first && **m == here).or(all.first())
        };
        (self.current, self.follow) = (next.copied(), next.is_some());
    }

    /// The selected part of a page.
    fn part(&self, n: usize, text: &Text) -> Option<Range<usize>> {
        let (a, b) = self.chosen.map(|(a, b)| (a.min(b), a.max(b)))?;
        let from = if n == a.0 { a.1 } else { 0 };
        let to = if n == b.0 { b.1 } else { text.all.len() };
        (a.0 <= n && n <= b.0 && from < to).then_some(from..to)
    }

    /// The selected text, and the page on which it begins.
    pub fn text(&self, paper: &Paper) -> Option<(usize, String)> {
        let (a, b) = self.chosen?;
        let mut out = String::new();
        let mut first = None;
        for n in a.0.min(b.0)..=a.0.max(b.0) {
            let Some(text) = paper.written(n).map(|w| &w.text) else { continue };
            let Some(part) = self.part(n, text).map(|p| text.copy(&p)) else { continue };
            if part.is_empty() {
                continue;
            }
            // Sentences go on across the edge of a page.
            let open = out.ends_with(|c: char| c.is_alphanumeric() || ",;-–".contains(c));
            let open = open && part.starts_with(char::is_lowercase);
            out.push_str(if out.is_empty() {
                ""
            } else if open {
                " "
            } else {
                "\n\n"
            });
            out.push_str(&part);
            first = first.or(Some(n));
        }
        first.map(|n| (n, out))
    }
}

/// Text that a note has taken from a PDF.
struct Quote {
    page: usize,
    text: String,
    note: PathBuf,
    /// Where it is in the note.
    at: Range<usize>,
}

/// A part of a page, and which quote it is.
type Marked = (Range<usize>, usize);

/// What notes quote from the files that are open.
#[derive(Default)]
pub struct Quotes {
    /// The state of all notes that this was true for.
    revision: u64,
    files: HashMap<PathBuf, Rc<Vec<Quote>>>,
    /// Where they are, for the pages that were seen.
    found: HashMap<(PathBuf, usize), Rc<Vec<Marked>>>,
}

impl Quotes {
    /// Everything that is quoted from a file.
    fn of(&mut self, vault: &Vault, revision: u64, file: &Path) -> Rc<Vec<Quote>> {
        if self.revision != revision {
            *self = Self { revision, ..Self::default() };
        }
        let find = || {
            let mut out = Vec::new();
            for n in vault.notes.values() {
                for l in n.info.links.iter().filter(|l| vault.leads_to(l, &n.path, file)) {
                    if let Some((text, at)) = quote_before(&n.text, l.range.start) {
                        let page = pdf::page_in(l.heading.as_deref());
                        out.push(Quote { page, text, note: n.path.clone(), at });
                    }
                }
            }
            Rc::new(out)
        };
        self.files.entry(file.to_owned()).or_insert_with(find).clone()
    }

    /// The quoted parts of a page.
    fn on(&mut self, file: &Path, all: &[Quote], paper: &Paper, n: usize) -> Rc<Vec<Marked>> {
        let key = (file.to_owned(), n);
        if let Some(found) = self.found.get(&key) {
            return found.clone();
        }
        let text = |n: usize| paper.written(n).map(|w| &w.text);
        let Some(page) = text(n) else { return Rc::default() };
        let before = n.checked_sub(1).and_then(text);
        let mut out = Vec::new();
        for (i, q) in all.iter().enumerate() {
            let goes_on = || before.and_then(|b| b.quoted(&q.text)).is_some_and(|b| b.1);
            if q.page == n || q.page + 1 == n && goes_on() {
                out.extend(page.quoted(&q.text).map(|found| (found.0, i)));
            }
        }
        let out = Rc::new(out);
        // This may not be all for as long as the page before was not read.
        if before.is_some() || all.iter().all(|q| q.page + 1 != n) {
            self.found.insert(key, out.clone());
        }
        out
    }
}

/// The quote that ends with a link at a position of a note, and where it is.
fn quote_before(text: &str, link: usize) -> Option<(String, Range<usize>)> {
    let start = |at: usize| text[..at].rfind('\n').map_or(0, |i| i + 1);
    let inside = |line: Range<usize>| text[line].trim_start().strip_prefix('>');
    let mut from = start(link);
    let mut lines = vec![inside(from..link)?];
    while from > 0 {
        let before = start(from - 1);
        let own = |l: &&str| !l.contains("#page=") && !l.trim_start().starts_with("[!");
        let Some(line) = inside(before..from - 1).filter(own) else { break };
        lines.push(line);
        from = before;
    }
    lines.reverse();
    let quote = lines.join("\n");
    quote.contains(char::is_alphanumeric).then_some((quote, from..link))
}

/// Text as a quote in Markdown, with a link to where it is from.
fn quoted(text: &str, link: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let listed = line.strip_prefix(pdf::BULLETS);
        let line = escaped(listed.unwrap_or(line).trim(), None, None);
        let mark = if listed.is_some() { "- " } else { "" };
        out.push_str(format!("> {mark}{line}").trim_end());
        out.push('\n');
    }
    out + &format!(">\n> {link}\n\n")
}

/// Where the pages are, from the top left of all of them.
struct Sheets<'a> {
    pages: &'a [Vec2],
    scale: f32,
    tops: Vec<f32>,
    size: Vec2,
}

impl<'a> Sheets<'a> {
    fn new(pages: &'a [Vec2], room: Vec2, zoom: f32) -> Self {
        let widest = pages.iter().map(|p| p.x).fold(1.0, f32::max);
        let scale = ((room.x - SIDE * 2.0).max(60.0) / widest).min(LARGE) * zoom;
        let mut y = GAP;
        let top = |p: &Vec2| {
            let top = y;
            y += (p.y * scale).round() + GAP;
            top
        };
        let tops = pages.iter().map(top).collect();
        Self { pages, scale, tops, size: vec2(room.x.max(widest * scale + SIDE * 2.0), y) }
    }

    fn rect(&self, n: usize) -> Rect {
        let size = (self.pages[n] * self.scale).round();
        Rect::from_min_size(pos2(((self.size.x - size.x) / 2.0).round(), self.tops[n]), size)
    }

    /// The page at a height, and how far from its top that is, in points.
    fn place(&self, y: f32) -> Place {
        // The room above a page belongs to it.
        let n = self.tops.partition_point(|t| *t - GAP <= y).saturating_sub(1);
        (n, (y - self.tops[n]) / self.scale)
    }

    fn y(&self, (n, y): Place) -> f32 {
        self.tops[n.min(self.tops.len() - 1)] + y * self.scale
    }

    /// The page that is being read: the one with the largest part in the window, or the first of
    /// them if there are several.
    fn read(&self, from: f32, high: f32) -> usize {
        let part = |n: usize| {
            let rect = self.rect(n);
            rect.bottom().min(from + high) - rect.top().max(from)
        };
        let first = self.place(from).0;
        let seen = (first..self.pages.len()).take_while(|n| self.tops[*n] < from + high);
        // Rounding must not decide between two pages.
        seen.fold(first, |best, n| if part(n) > part(best) + 2.0 { n } else { best })
    }
}

impl App {
    /// Opens a file that is not a note the way that fits it.
    pub fn open_page(&mut self, path: &Path, n: usize, to: workspace::To) -> bool {
        let page = Page::Pdf(path.to_owned());
        let known = self.on_page(&page);
        if !self.open(page, to) {
            self.say(format!("There is no {}", name(path)));
            return false;
        }
        // Without a page to go to, reading goes on where it was left.
        if let Some(tab) = self.tab_mut().filter(|_| n > 0 || known) {
            tab.reader.go((n, 0.0));
        }
        true
    }

    /// Follows a link inside of a file. The way back is remembered.
    pub(super) fn turn_to(&mut self, place: Place) {
        self.step_from();
        if let Some(tab) = self.tab_mut() {
            tab.reader.go(place);
        }
        self.focus_editor = true;
    }

    pub(super) fn on_pdf(&self) -> bool {
        self.tab().is_some_and(|t| t.page.pdf().is_some())
    }

    /// The selected text of the PDF in front.
    pub(super) fn chosen_on_page(&self) -> Option<String> {
        let tab = self.tab()?;
        let paper = self.images.known(&self.vault.as_ref()?.abs(tab.page.pdf()?))?;
        tab.reader.text(&paper).map(|t| t.1)
    }

    /// Keeps the matches in the PDF in front in line with the query.
    pub(super) fn find_on_pages(&mut self) {
        let Some(tab) = self.tab() else { return };
        let file = tab.page.pdf().zip(self.vault.as_ref()).map(|(p, v)| v.abs(p));
        let Some(paper) = file.and_then(|f| self.images.known(&f)) else { return };
        let asked = mix((&self.find.query, self.find.options));
        let key = mix((asked, tab.id, Arc::as_ptr(&paper) as usize));
        let new = key != self.find.key;
        if !new && !tab.reader.found.contains(&None) {
            return;
        }
        let pattern = Pattern::new(&self.find.query, self.find.options);
        if new {
            self.find.error = pattern.as_ref().err().cloned();
            (self.find.key, self.find.asked) = (key, asked);
            self.forget_matches();
        }
        let (Ok(Some(pattern)), Some(tab)) = (pattern, self.tab_mut()) else { return };
        let reader = &mut tab.reader;
        if new {
            (reader.found, reader.current) = (vec![None; paper.pages.len()], None);
        }
        for (n, found) in reader.found.iter_mut().enumerate().filter(|f| f.1.is_none()) {
            *found = paper.written(n).map(|w| w.text.find(&pattern));
        }
        if reader.current.is_none() && reader.count().0 > 0 {
            reader.step(false);
        }
    }

    /// The note that quotes go to: the one beside, or else the one that was read last.
    fn quote_to(&self) -> Option<(Option<usize>, PathBuf)> {
        let note = |i: usize| Some((i, self.panes[i].tab()?.page.note()?));
        let beside = (0..self.panes.len()).filter_map(note);
        match beside.min_by_key(|n| n.0.abs_diff(self.focus)) {
            Some((i, path)) => Some((Some(i), path.to_owned())),
            None => Some((None, self.recent.first()?.clone())),
        }
    }

    /// Puts the selected text of the PDF in front into a note, with a link to its page.
    pub fn quote_page(&mut self, ctx: &egui::Context) {
        let chosen = self.paper_in_front(ctx).and_then(|p| self.tab()?.reader.text(&p));
        let Some((n, text)) = chosen else { return self.say("Select what to quote first") };
        let path = self.tab().and_then(|t| t.page.pdf()).map(Path::to_owned).unwrap_or_default();
        let quote = quoted(&text, &self.page_link(&path, n));
        let Some((pane, note)) = self.quote_to() else {
            return self.say("Open a note first, the quote will be added to it");
        };
        let (here, now) = (self.focus, self.now);
        match pane {
            Some(pane) => self.focus = pane,
            None => _ = self.open_note(&note, workspace::To::Side),
        }
        if let Some((tab, file)) = self.front() {
            let end = file.doc.len();
            // Without a cursor that someone has put somewhere, the end is the best place.
            if tab.view.sels.iter().all(|s| s.end() == 0) {
                tab.view.sels = vec![Sel::at(end)];
            }
            tab.view.edit(&mut file.doc, now, |n, s| {
                ops::insert_block(n, s.last().copied().unwrap_or_default(), &quote, quote.len())
            });
            file.touch();
            self.say(format!("Quoted in \"{}\"", stem(&note)));
        }
        // Reading goes on where it was.
        self.focus = here.min(self.panes.len() - 1);
        self.focus_editor = true;
        if let Some(tab) = self.tab_mut() {
            tab.reader.chosen = None;
        }
    }

    /// Shows what a note has quoted, in the note.
    fn go_to_quote(&mut self, note: &Path, at: Range<usize>) {
        let to = match self.quote_to() {
            Some((Some(pane), _)) => {
                self.focus = pane;
                workspace::To::Reuse
            }
            _ => workspace::To::Side,
        };
        self.open_hit(note, at.start..at.start, to);
    }

    /// Buttons for selected text, above it if there is room.
    fn page_bar(&mut self, ctx: &egui::Context, body: Rect, chosen: Rect, link: String) {
        let above = chosen.top() - 46.0 > body.top();
        let y = if above { chosen.top() - 44.0 } else { chosen.bottom() + 8.0 };
        let note = self.quote_to().map(|n| stem(&n.1));
        let area = Area::new(Id::unique("page bar")).order(Order::Foreground);
        let at = pos2(chosen.left() - 8.0, y);
        area.fixed_pos(at).constrain_to(body.shrink(6.0)).show(ctx, |ui| {
            let frame = Frame::popup(ui.style()).corner_radius(10);
            frame.inner_margin(Margin::same(4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    if let Some(note) = note {
                        let tip = format!("Quote in {note} ({})", shortcut_text(Cmd::Quote));
                        if self.icon_button(ui, icon::QUOTES, &tip, false).clicked() {
                            self.quote_page(ctx);
                        }
                    }
                    if self
                        .icon_button(ui, icon::COPY, &crate::cmd::shown("Copy (Ctrl+C)"), false)
                        .clicked()
                    {
                        self.copy_from_page(ctx, self.focus);
                    }
                    let tip = "Copy link to this page";
                    if self.icon_button(ui, icon::LINK, tip, false).clicked() {
                        ctx.copy_text(link);
                        self.say("Copied");
                    }
                });
            });
        });
    }

    /// The PDF in front, if it was read.
    pub fn paper_in_front(&self, ctx: &egui::Context) -> Option<Arc<Paper>> {
        let path = self.tab()?.page.pdf()?;
        self.images.paper(ctx, &self.vault.as_ref()?.abs(path))?.ok()
    }

    pub(super) fn pdf_page(&mut self, ui: &mut Ui, pane: usize, page: Rect, path: &Path) {
        let p = self.palette;
        let front = pane == self.focus;
        let body = Rect::from_min_max(page.min, page.max - vec2(0.0, FOOT));
        let Some(file) = self.vault.as_ref().map(|v| v.abs(path)) else { return };
        let paper = match self.images.paper(ui.ctx(), &file) {
            Some(Ok(paper)) => paper,
            Some(Err(trouble)) => return self.no_pages(ui, path, trouble),
            None => return,
        };
        let active = self.panes[pane].active;
        let Some(tab) = self.panes[pane].tabs.get_mut(active) else { return };
        let id = tab.view.id;
        let reader = &mut tab.reader;
        reader.place.0 = reader.place.0.min(paper.pages.len() - 1);

        let r = ui.interact(body, id, Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Document, true, name(path)));
        let free = ui.memory(|m| m.allows_interaction(ui.layer_id()));
        if front && self.focus_editor && free {
            self.focus_editor = false;
            ui.memory_mut(|m| m.request_focus(id));
        } else if r.clicked() || r.drag_started() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            let keys = EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, keys));
        }
        let ctx = ui.ctx().clone();
        let key = |k: Key| focused && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));

        // What is under the pointer stays there when the pages become larger.
        let pointer = ui.ctx().pointer_latest_pos().filter(|_| r.contains_pointer());
        let pinch = if pointer.is_some() { ui.input(|i| i.zoom_delta()) } else { 1.0 };
        let mut by = pinch;
        by *= if key(Key::Plus) || key(Key::Equals) { 1.2 } else { 1.0 };
        by /= if key(Key::Minus) { 1.2 } else { 1.0 };
        let zoom = if key(Key::Num0) { 1.0 } else { (reader.zoom * by).clamp(ZOOM.0, ZOOM.1) };
        let before = Sheets::new(&paper.pages, body.size(), reader.zoom);
        let sheets = Sheets::new(&paper.pages, body.size(), zoom);
        let middle = body.width() / 2.0;
        if zoom != reader.zoom {
            let at = pointer.filter(|_| pinch != 1.0).map_or(vec2(middle, 0.0), |x| x - body.min);
            let held = before.place(before.y(reader.place) + at.y);
            let across = reader.aside + (at.x - middle) / before.scale;
            reader.place = sheets.place(sheets.y(held) - at.y);
            reader.aside = across - (at.x - middle) / sheets.scale;
            reader.zoom = zoom;
        }
        // Pages are painted as large as they are shown, but not for every step on the way.
        if reader.painted != sheets.scale {
            if reader.scale != sheets.scale {
                reader.since = self.now;
            }
            if reader.painted == 0.0 || self.now - reader.since >= PAUSE {
                reader.painted = sheets.scale;
            } else {
                ui.ctx().request_repaint();
            }
        }
        // A match only moves the page if it is out of sight.
        if std::mem::take(&mut reader.follow)
            && let Some((n, i)) = reader.current
            && let Some(m) = reader.found.get(n).and_then(|f| f.as_ref()?.get(i))
            && let Some(rect) = paper.written(n).and_then(|w| w.text.areas(m).first().copied())
        {
            let (top, high) = (sheets.y((n, rect.top())), rect.height() * sheets.scale);
            let seen = sheets.y(reader.place);
            if top < seen + 50.0 || top + high > seen + body.height() - 30.0 {
                let y = (top - body.height() * 0.3).max(0.0);
                (reader.place, reader.moved) = (sheets.place(y), true);
            }
        }
        let start = reader.moved || reader.scale != sheets.scale;
        (reader.moved, reader.scale) = (false, sheets.scale);

        let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt(id));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        // On white pages, a shadow at the edge of the window looks like dirt.
        child.spacing_mut().scroll.fade.strength = 0.0;
        let mut area = ScrollArea::both().id_salt("pages").auto_shrink(false);
        if start {
            let x = (sheets.size.x - body.width()) / 2.0 + reader.aside * sheets.scale;
            let most = (sheets.size - body.size()).max(Vec2::ZERO);
            area = area.scroll_offset(vec2(x, sheets.y(reader.place)).clamp(Vec2::ZERO, most));
        }
        let mut step = 0.0;
        step += if key(Key::ArrowDown) { 60.0 } else { 0.0 };
        step -= if key(Key::ArrowUp) { 60.0 } else { 0.0 };
        step += if key(Key::PageDown) || key(Key::Space) { body.height() * 0.9 } else { 0.0 };
        step -= if key(Key::PageUp) { body.height() * 0.9 } else { 0.0 };
        let turn = i32::from(key(Key::ArrowRight)) - i32::from(key(Key::ArrowLeft));
        let end = (key(Key::Home), key(Key::End));

        let mut go = None;
        let sharp = reader.painted;
        let Some(vault) = &self.vault else { return };
        let quotes = self.quotes.of(vault, self.revision, path);
        // Where the selected text is on the screen.
        let mut chosen: Option<Rect> = None;
        let out = area.show_viewport(&mut child, |ui, view| {
            let (all, _) = ui.allocate_exact_size(sheets.size, Sense::hover());
            let first = sheets.place(view.top()).0;
            for n in first..paper.pages.len() {
                let rect = sheets.rect(n);
                if rect.top() > view.bottom() {
                    break;
                }
                let rect = rect.translate(all.min.to_vec2());
                let rect = egui::emath::GuiRounding::round_to_pixels(rect, ui.pixels_per_point());
                let width = (paper.pages[n].x * sharp).round();
                let marks = || {
                    let Some(written) = paper.written(n) else { return };
                    let areas = |part: &Range<usize>| {
                        let areas = written.text.areas(part).into_iter();
                        areas.map(|a| (a * sheets.scale).translate(rect.min.to_vec2()))
                    };
                    let mark = |part: &Range<usize>, color: Color32| {
                        for area in areas(part) {
                            ui.painter().rect_filled(area.expand2(vec2(0.5, 0.0)), 2, color);
                        }
                    };
                    for (part, _) in self.quotes.on(path, &quotes, &paper, n).iter() {
                        mark(part, QUOTED);
                    }
                    let found = reader.found.get(n).into_iter().flatten().flatten();
                    for (i, part) in found.enumerate() {
                        mark(part, FOUND);
                        if reader.current == Some((n, i)) {
                            let line = Stroke::new(1.5, CURRENT);
                            for area in areas(part) {
                                let (area, kind) = (area.expand(1.0), StrokeKind::Outside);
                                ui.painter().rect_stroke(area, 2, line, kind);
                            }
                        }
                    }
                    if let Some(part) = reader.part(n, &written.text) {
                        mark(&part, p.accent.gamma_multiply(0.34));
                        let seen = areas(&part).filter(|a| a.intersects(body));
                        chosen = chosen.into_iter().chain(seen).reduce(|a, b| a.union(b));
                    }
                };
                self.images.page(ui, &pdf::page(&file, n), rect, width, &p, marks);
            }
            if step != 0.0 {
                ui.scroll_with_delta(vec2(0.0, -step));
            }
            all.min
        });
        #[cfg(test)]
        {
            let all = 0..paper.pages.len();
            reader.probe = all.map(|n| sheets.rect(n).min + out.inner.to_vec2()).collect();
        }
        let offset = out.state.clamped_offset();
        reader.place = sheets.place(offset.y);
        let hidden = (sheets.size.x - body.width()).max(0.0);
        reader.aside = (offset.x - hidden / 2.0) / sheets.scale;
        let here = |pos: Pos2| {
            let at = pos - out.inner.to_vec2();
            let n = sheets.place(at.y).0;
            // The room between two pages is closer to one of them.
            let next = sheets.tops.get(n + 1).is_some_and(|t| at.y > *t - GAP / 2.0);
            let n = n + usize::from(next);
            (n, pos2(0.0, 0.0) + (at - sheets.rect(n).min) / sheets.scale)
        };
        let find = |pos: Pos2| {
            let (n, at) = here(pos);
            Some((n, paper.written(n)?.text.at(at)?))
        };

        // The mouse selects text, follows links, and moves pages that have no text.
        let (shift, held) = ui.input(|i| (i.modifiers.shift, i.pointer.press_origin()));
        let (mut link, mut quote) = (None, None);
        if let Some(pos) = pointer {
            let (n, at) = here(pos);
            let written = paper.written(n);
            let hit = |l: &&(Rect, To)| l.0.expand(1.0).contains(at);
            link = written.and_then(|w| w.links.iter().find(hit)).map(|l| l.1.clone());
            let text = written.is_some_and(|w| w.text.is_at(at));
            let marked = self.quotes.on(path, &quotes, &paper, n);
            let hit = |m: &&Marked| {
                let areas = written.map(|w| w.text.areas(&m.0)).unwrap_or_default();
                areas.iter().any(|a| a.contains(at))
            };
            let hit = marked.iter().find(hit).filter(|_| link.is_none() && !shift);
            quote = hit.map(|m| &quotes[m.1]);
            if (link.is_some() || quote.is_some()) && !r.dragged() {
                ui.set_cursor_icon(CursorIcon::PointingHand);
            } else if text || r.dragged() && reader.chosen.is_some() {
                ui.set_cursor_icon(CursorIcon::Text);
            }
        }
        if r.drag_started_by(egui::PointerButton::Primary) {
            let from = held.and_then(find);
            reader.chosen = from.map(|f| (f, f));
        }
        let pos = ui.ctx().pointer_latest_pos();
        if r.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = pos
        {
            match &mut reader.chosen {
                Some((_, to)) => {
                    *to = find(pos.clamp(body.min, body.max)).unwrap_or(*to);
                    // The view follows when the text goes on outside of it.
                    let over = pos.y - pos.y.clamp(body.top() + 16.0, body.bottom() - 16.0);
                    if over != 0.0 {
                        let y = sheets.y(reader.place) + over.clamp(-40.0, 40.0) * 0.5;
                        (reader.place, reader.moved) = (sheets.place(y.max(0.0)), true);
                        ui.ctx().request_repaint();
                    }
                }
                None => {
                    let y = sheets.y(reader.place) - r.drag_delta().y;
                    reader.place = sheets.place(y.clamp(0.0, sheets.size.y));
                    reader.aside -= r.drag_delta().x / sheets.scale;
                    reader.moved = true;
                    ui.set_cursor_icon(CursorIcon::Grabbing);
                }
            }
        }
        if (r.double_clicked() || r.triple_clicked())
            && let Some((n, at)) = pointer.and_then(find)
            && let Some(text) = paper.written(n).map(|w| &w.text)
        {
            let part = if r.triple_clicked() { text.line(at) } else { text.word(at) };
            reader.chosen = Some(((n, part.start), (n, part.end)));
        } else if r.clicked() {
            match (&link, reader.chosen, pointer.and_then(find)) {
                (Some(To::Page(place)), ..) => go = Some(*place),
                (Some(To::Web(_)), ..) => {}
                (_, Some((from, _)), Some(to)) if shift => reader.chosen = Some((from, to)),
                _ => reader.chosen = None,
            }
        }
        if let (true, Some(To::Web(url))) = (r.clicked(), &link) {
            let dest = Dest::Url(url.clone());
            self.act(Action::Open { dest, new_tab: false }, ui.ctx());
        } else if let Some(To::Web(url)) = &link {
            r.clone().on_hover_text_at_pointer(url);
        } else if let Some(q) = quote {
            r.clone().on_hover_text_at_pointer(format!("Quoted in {}", stem(&q.note)));
            if r.clicked() {
                self.focus = pane;
                return self.go_to_quote(&q.note, q.at.clone());
            }
        }

        let Some(tab) = self.panes[pane].tabs.get_mut(active) else { return };
        let reader = &mut tab.reader;
        let now = sheets.read(offset.y, body.height());
        reader.now = now;
        let last = paper.pages.len() - 1;
        if turn != 0 {
            go = Some((now.saturating_add_signed(turn as isize).min(last), 0.0));
        }
        if end.0 || end.1 {
            go = Some((if end.1 { last } else { 0 }, 0.0));
        }
        let mut close = false;
        if key(Key::Escape) {
            reader.chosen = None;
            close = reader.count().0 > 0;
        }
        let select = Modifiers::COMMAND;
        if focused && ui.input_mut(|i| i.consume_key(select, Key::A)) {
            let text = paper.written(now).map_or(0, |w| w.text.all.len());
            reader.chosen = Some(((now, 0), (now, text)));
        }
        if close {
            self.close_find();
        }
        if focused && ui.input(|i| i.events.contains(&Event::Copy)) {
            self.copy_from_page(&ctx, pane);
        }
        let busy = r.is_pointer_button_down_on() || r.context_menu_opened();
        if let Some(chosen) = chosen.filter(|_| front && !busy) {
            let first = self.panes[pane].tab().and_then(|t| t.reader.chosen);
            let link = self.page_link(path, first.map_or(now, |(a, b)| a.0.min(b.0)));
            self.page_bar(&ctx, body, chosen, link);
        }
        if front {
            if self.find.open {
                let ctx = ctx.clone();
                paper.read_all(move || ctx.request_repaint());
            }
            self.find_bar(&ctx, page);
        }
        r.context_menu(|ui| self.page_menu(ui, pane, path, now));
        self.page_foot(ui, page, pane, (now, last));
        if let Some(place) = go {
            self.focus = pane;
            self.turn_to(place);
        }
    }

    fn copy_from_page(&mut self, ctx: &egui::Context, pane: usize) {
        self.focus = pane;
        let text = self.paper_in_front(ctx).and_then(|p| self.tab()?.reader.text(&p));
        if let Some((_, text)) = text {
            ctx.copy_text(text);
        }
        self.focus_editor = true;
    }

    fn page_menu(&mut self, ui: &mut Ui, pane: usize, path: &Path, n: usize) {
        if self.panes[pane].tab().is_some_and(|t| t.reader.chosen.is_some()) {
            if entry(ui, icon::COPY, "Copy", &crate::cmd::shown("Ctrl+C")).clicked() {
                self.copy_from_page(ui.ctx(), pane);
            }
            let note = self.quote_to().map(|n| format!("Quote in {}", stem(&n.1)));
            if let Some(name) = note
                && entry(ui, icon::QUOTES, &name, &shortcut_text(Cmd::Quote)).clicked()
            {
                self.focus = pane;
                self.quote_page(ui.ctx());
            }
            ui.separator();
        }
        if entry(ui, icon::LINK, "Copy link to this page", "").clicked() {
            ui.copy_text(self.page_link(path, n));
            self.say("Copied");
        }
        let keys = shortcut_text(Cmd::Bookmark);
        if entry(ui, icon::BOOKMARK_SIMPLE, "Bookmark", &keys).clicked() {
            self.bookmark(super::bookmarks::Bookmark::File(path.to_owned()));
        }
        ui.separator();
        if entry(ui, icon::ARROW_SQUARE_OUT, "Open in another program", "").clicked() {
            self.open_outside(path);
        }
        if entry(ui, icon::FOLDER_OPEN, "Show in its folder", "").clicked() {
            self.reveal(path);
        }
    }

    /// A link to a page, counted from zero.
    pub(super) fn page_link(&self, path: &Path, n: usize) -> String {
        let target = self.vault.as_ref().map(|v| v.link_to(path)).unwrap_or_default();
        format!("[[{target}#page={}|{}, page {}]]", n + 1, stem(path), n + 1)
    }

    /// The number of the page, and how large pages are.
    fn page_foot(&mut self, ui: &mut Ui, page: Rect, pane: usize, (now, last): (usize, usize)) {
        let p = self.palette;
        let foot = Rect::from_min_max(pos2(page.left(), page.bottom() - FOOT), page.max);
        let foot = foot.shrink2(vec2(12.0, 1.0));
        let active = self.panes[pane].active;
        let (mut go, mut switch) = (None, false);
        let layout = Layout::right_to_left(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(foot).layout(layout), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let Some(tab) = self.panes[pane].tabs.get_mut(active) else { return };
            let reader = &mut tab.reader;
            let quiet = |ui: &mut Ui, text: &str| {
                let label = Label::new(job(text, 11.5, 450.0, p.faint)).selectable(false);
                ui.add(label.sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand)
            };
            if let Some(asked) = &mut reader.asked {
                quiet(ui, &format!("of {}", last + 1));
                let id = Id::unique(("page number", tab.id));
                let field = TextEdit::singleline(asked).id(id).desired_width(34.0);
                let field = field.font(egui::FontId::proportional(11.5));
                let r = ui.add(field.margin(egui::Margin::symmetric(4, 1)));
                if r.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Enter))
                        && let Ok(n) = asked.trim().parse::<usize>()
                    {
                        go = Some((n.saturating_sub(1).min(last), 0.0));
                    }
                    reader.asked = None;
                    self.focus_editor = true;
                } else {
                    r.request_focus();
                }
            } else {
                let r = quiet(ui, &format!("Page {} of {}", now + 1, last + 1));
                if r.on_hover_text("Go to a page").clicked() {
                    reader.asked = Some(String::new());
                }
            }
            if p.dark {
                ui.add_space(4.0);
                let (glyph, tip) = match self.config.dark_pages {
                    true => (icon::SUN, "White pages"),
                    false => (icon::MOON, "Dark pages"),
                };
                let glyph = RichText::new(glyph).font(theme::icons(13.0)).color(p.faint);
                let r = ui.add(Label::new(glyph).selectable(false).sense(Sense::click()));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
                let r = r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
                switch = r.clicked();
            }
            if (reader.zoom - 1.0).abs() > 0.005 {
                ui.add_space(6.0);
                let r = quiet(ui, &format!("{:.0}%", reader.zoom * 100.0));
                if r.on_hover_text("As wide as the window (0)").clicked() {
                    reader.zoom = 1.0;
                }
            }
        });
        if switch {
            self.run(Cmd::DarkPages, ui.ctx());
        }
        if let Some(place) = go {
            self.focus = pane;
            self.turn_to(place);
        }
    }

    fn no_pages(&mut self, ui: &mut Ui, path: &Path, trouble: Trouble) {
        let p = self.palette;
        let text = match trouble {
            Trouble::Missing => "This file is not there any more",
            Trouble::Locked => "This file can only be read with a password",
            Trouble::Broken => "This file cannot be shown",
        };
        let room = ui.available_height();
        ui.vertical_centered(|ui| {
            ui.add_space(room * 0.36);
            ui.label(job(&name(path), 15.0, 600.0, p.text));
            ui.add_space(4.0);
            ui.label(job(text, 13.0, 450.0, p.muted));
            ui.add_space(12.0);
            if trouble != Trouble::Missing && ui.button("Open in another program").clicked() {
                self.open_outside(path);
            }
        });
    }
}
