//! Reading view: parses Markdown into blocks and draws them with egui.

use crate::editor::heading_scale;
use crate::md;
use crate::theme::{self, Palette};
use crate::vault::{Vault, is_note};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Frame, Label, Margin, Sense, Stroke,
    TextureHandle, Ui, text::LayoutJob, text_selection::LabelSelectionState, vec2,
};
use egui_phosphor::regular as icon;
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TextMergeWithOffset,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Dest {
    Note { target: String, heading: Option<String> },
    Url(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Open {
        dest: Dest,
        new_tab: bool,
    },
    /// Toggle the task whose mark is at this byte offset.
    Toggle(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    mark: bool,
    icon: bool,
    link: Option<Dest>,
    /// Set for `![...]`; `text` then holds the alt text or size.
    image: bool,
}

#[derive(Debug, PartialEq)]
pub struct Item {
    pub task: Option<(usize, bool)>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, PartialEq)]
pub enum Block {
    Para(Vec<Span>),
    Heading(u8, Vec<Span>),
    Code { lang: String, text: String },
    Quote(Vec<Block>),
    Callout { kind: String, title: String, fold: Option<bool>, blocks: Vec<Block> },
    List { start: Option<u64>, items: Vec<Item> },
    Table { align: Vec<Alignment>, rows: Vec<Vec<Vec<Span>>> },
    Embed { dest: Dest, alt: String },
    Footnote(String, Vec<Block>),
    Rule,
}

/// Blanks `%% comments %%` outside code, keeping every byte offset intact.
fn hide_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let (mut fence, mut hidden) = (None, false);
    for raw in src.split_inclusive('\n') {
        if !hidden && let Some((c, n)) = md::fence(raw.trim_end()) {
            match fence {
                None => fence = Some((c, n)),
                Some((fc, fnum)) if fc == c && n >= fnum => fence = None,
                _ => {}
            }
            out.push_str(raw);
            continue;
        }
        if fence.is_some() || (!hidden && !raw.contains("%%")) {
            out.push_str(raw);
            continue;
        }
        let code = md::code_spans(raw);
        let mut i = 0;
        while i < raw.len() {
            let marker = raw[i..].starts_with("%%") && !code.iter().any(|r| r.contains(&i));
            if marker {
                hidden = !hidden;
                out.push_str("  ");
                i += 2;
                continue;
            }
            let c = raw[i..].chars().next().unwrap_or(' ');
            if hidden && c != '\n' {
                out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            } else {
                out.push(c);
            }
            i += c.len_utf8();
        }
    }
    // An unclosed marker is ordinary text, not a comment that swallows the rest of the note.
    if hidden { src.to_owned() } else { out }
}

pub fn parse(src: &str) -> Vec<Block> {
    let (_, base) = md::front_matter(src);
    let body = hide_comments(&src[base..]);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let events = TextMergeWithOffset::new(Parser::new_ext(&body, options).into_offset_iter());
    let mut b = Builder {
        src: &body,
        base,
        ev: events.collect(),
        i: 0,
        task: None,
        skip: 0,
        mark: false,
        limit: 0,
    };
    let mut blocks = Vec::new();
    while b.i < b.ev.len() {
        blocks.append(&mut b.blocks());
        b.i += 1; // Never stall on a stray end event.
    }
    let (notes, mut blocks): (Vec<_>, Vec<_>) =
        blocks.into_iter().partition(|b| matches!(b, Block::Footnote(..)));
    if !notes.is_empty() {
        blocks.push(Block::Rule);
        blocks.extend(notes);
    }
    blocks
}

struct Builder<'a> {
    src: &'a str,
    base: usize,
    ev: Vec<(Event<'a>, Range<usize>)>,
    i: usize,
    task: Option<(usize, bool)>,
    /// Inline events starting at or before this offset belong to a callout title.
    skip: usize,
    mark: bool,
    /// End of the block being read, which bounds the search for a closing `==`.
    limit: usize,
}

fn is_inline(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

fn dest(url: &str, wiki: bool) -> Dest {
    let external = url.contains("://") || url.starts_with("mailto:");
    if external && !wiki {
        return Dest::Url(url.to_owned());
    }
    let url = if wiki { url.trim_end_matches('\\').to_owned() } else { md::percent_decode(url) };
    match url.split_once('#') {
        Some((t, h)) => Dest::Note { target: t.trim().into(), heading: Some(h.trim().into()) },
        None => Dest::Note { target: url.trim().into(), heading: None },
    }
}

impl<'a> Builder<'a> {
    /// Reads blocks up to, but not including, the enclosing end event.
    fn blocks(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some((ev, range)) = self.ev.get(self.i).cloned() {
            let tag = match ev {
                Event::End(_) => break,
                Event::Rule => {
                    self.i += 1;
                    out.push(Block::Rule);
                    continue;
                }
                Event::Start(tag) if !is_inline(&tag) => tag,
                _ => {
                    // Text directly inside a tight list item.
                    self.limit = self.block_end();
                    let spans = self.inlines();
                    paragraph(spans, &mut out);
                    continue;
                }
            };
            self.i += 1;
            self.limit = range.end;
            match tag {
                Tag::Heading { level, .. } => out.push(Block::Heading(level as u8, self.inlines())),
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => {
                            l.split([' ', ',', '{']).next().unwrap_or("").to_lowercase()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    let text = self.raw_text();
                    out.push(Block::Code { lang, text: text.trim_end_matches('\n').to_owned() });
                }
                Tag::HtmlBlock => {
                    let text = self.raw_text();
                    if !text.trim_start().starts_with("<!--") {
                        out.push(Block::Code { lang: "html".into(), text: text.trim().to_owned() });
                    }
                }
                Tag::BlockQuote(_) => out.push(self.quote(range)),
                Tag::List(start) => {
                    let mut items = Vec::new();
                    while matches!(self.ev.get(self.i), Some((Event::Start(Tag::Item), _))) {
                        self.i += 1;
                        let outer = self.task.take();
                        let blocks = self.blocks();
                        items.push(Item { task: std::mem::replace(&mut self.task, outer), blocks });
                        self.i += 1;
                    }
                    out.push(Block::List { start, items });
                }
                Tag::Table(align) => {
                    let mut rows = Vec::new();
                    while let Some((Event::Start(Tag::TableHead | Tag::TableRow), _)) =
                        self.ev.get(self.i)
                    {
                        self.i += 1;
                        let mut row = Vec::new();
                        while let Some((Event::Start(Tag::TableCell), r)) = self.ev.get(self.i) {
                            self.limit = r.end;
                            self.i += 1;
                            row.push(self.inlines());
                            self.i += 1;
                        }
                        rows.push(row);
                        self.i += 1;
                    }
                    out.push(Block::Table { align, rows });
                }
                Tag::FootnoteDefinition(label) => {
                    out.push(Block::Footnote(label.to_string(), self.blocks()));
                }
                Tag::Paragraph => {
                    let spans = self.inlines();
                    paragraph(spans, &mut out);
                }
                _ => out.append(&mut self.blocks()),
            }
            self.i += 1;
        }
        out
    }

    /// End offset of the run of inline events starting at the current position.
    fn block_end(&self) -> usize {
        let mut depth = 0;
        let mut end = 0;
        for (e, r) in &self.ev[self.i..] {
            match e {
                Event::Start(t) if !is_inline(t) => break,
                Event::Start(_) => depth += 1,
                Event::End(_) if depth == 0 => break,
                Event::End(_) => depth -= 1,
                _ => {}
            }
            end = r.end;
        }
        end
    }

    fn raw_text(&mut self) -> String {
        let mut text = String::new();
        while let Some((ev, _)) = self.ev.get(self.i) {
            match ev {
                Event::End(_) => break,
                Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => text.push_str(t),
                _ => {}
            }
            self.i += 1;
        }
        text
    }

    fn quote(&mut self, range: Range<usize>) -> Block {
        let first = self.src[range.clone()].lines().next().unwrap_or("");
        let body = first.trim_start().trim_start_matches('>').trim_start();
        let header = body.strip_prefix("[!").and_then(|b| b.split_once(']'));
        let Some((kind, rest)) = header else {
            return Block::Quote(self.blocks());
        };
        let (fold, title) = match rest.chars().next() {
            Some('-') => (Some(false), &rest[1..]),
            Some('+') => (Some(true), &rest[1..]),
            _ => (None, rest),
        };
        let kind = kind.split('|').next().unwrap_or("").trim().to_lowercase();
        let title = if title.trim().is_empty() {
            let mut c = kind.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        } else {
            title.trim().to_owned()
        };
        let outer = std::mem::replace(&mut self.skip, range.start + first.len() + 1);
        let blocks = self.blocks();
        self.skip = outer;
        Block::Callout { kind, title, fold, blocks }
    }

    /// Reads inline content up to the end of the block or the start of a nested one.
    fn inlines(&mut self) -> Vec<Span> {
        let mut out: Vec<Span> = Vec::new();
        let mut style = Span::default();
        let mut stack: Vec<Span> = Vec::new();
        self.mark = false;
        while let Some((ev, range)) = self.ev.get(self.i).cloned() {
            match &ev {
                Event::Start(t) if !is_inline(t) => break,
                Event::End(_) if stack.is_empty() => break,
                Event::Rule => break,
                _ => {}
            }
            self.i += 1;
            let hidden = range.start < self.skip;
            let mut push = |s: Span| {
                if !hidden {
                    out.push(s);
                }
            };
            match ev {
                Event::Start(tag) => {
                    stack.push(style.clone());
                    match tag {
                        Tag::Emphasis => style.italic = true,
                        Tag::Strong => style.bold = true,
                        Tag::Strikethrough => style.strike = true,
                        Tag::Link { link_type, dest_url, .. } => {
                            let wiki = matches!(link_type, LinkType::WikiLink { .. });
                            let email = matches!(link_type, LinkType::Email);
                            let url = if email {
                                format!("mailto:{dest_url}")
                            } else {
                                dest_url.to_string()
                            };
                            style.link = Some(dest(&url, wiki));
                            if let LinkType::WikiLink { has_pothole: false } = link_type {
                                // Show `Note#Part` as `Note › Part`.
                                let text =
                                    dest_url.trim_start_matches('#').replace('#', " \u{203a} ");
                                push(Span { text, ..style.clone() });
                                self.skip_to_end();
                            }
                        }
                        Tag::Image { link_type, dest_url, .. } => {
                            let wiki = matches!(link_type, LinkType::WikiLink { .. });
                            let plain =
                                matches!(link_type, LinkType::WikiLink { has_pothole: false });
                            let alt = self.skip_to_end();
                            let alt = if plain { String::new() } else { alt };
                            let link = Some(dest(&dest_url, wiki));
                            push(Span { text: alt, link, image: true, ..style.clone() });
                        }
                        _ => {}
                    }
                }
                Event::End(_) => style = stack.pop().unwrap_or_default(),
                Event::Text(t) => {
                    if !hidden {
                        self.text(&t, range.start, &style, &mut out);
                    }
                }
                Event::Code(t) => {
                    push(Span {
                        text: t.into_string(),
                        code: true,
                        mark: self.mark,
                        ..style.clone()
                    });
                }
                Event::InlineMath(t) | Event::DisplayMath(t) => {
                    let text = t.trim().to_owned();
                    push(Span { text, code: true, italic: true, ..style.clone() });
                }
                Event::SoftBreak | Event::HardBreak => {
                    push(Span { text: "\n".into(), ..style.clone() });
                }
                Event::InlineHtml(t) if t.to_lowercase().starts_with("<br") => {
                    push(Span { text: "\n".into(), ..style.clone() });
                }
                Event::FootnoteReference(l) => {
                    push(Span { text: format!("[{l}]"), bold: true, ..style.clone() });
                }
                Event::TaskListMarker(done) => {
                    self.task = Some((self.base + range.start + 1, done));
                }
                _ => {}
            }
        }
        // Drop a trailing block id such as ` ^quote-1`.
        if let Some(last) = out.last_mut().filter(|s| !s.code)
            && let Some(i) = last.text.rfind('^')
        {
            let id = &last.text[i + 1..];
            let start = i == 0 || last.text[..i].ends_with([' ', '\n']);
            if start && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                last.text.truncate(i);
                last.text.truncate(last.text.trim_end().len());
            }
        }
        out
    }

    /// Consumes events up to the matching end of the current tag and returns their text.
    fn skip_to_end(&mut self) -> String {
        let (mut depth, mut text) = (0, String::new());
        while let Some((ev, _)) = self.ev.get(self.i) {
            match ev {
                Event::Start(_) => depth += 1,
                Event::End(_) if depth == 0 => break,
                Event::End(_) => depth -= 1,
                Event::Text(t) | Event::Code(t) => text.push_str(t),
                _ => {}
            }
            self.i += 1;
        }
        text
    }

    /// Splits plain text into highlights, tags and bare URLs.
    fn text(&mut self, t: &str, offset: usize, style: &Span, out: &mut Vec<Span>) {
        let mut rest = t;
        let mut pos = offset;
        loop {
            let cut = rest.find("==");
            let part = &rest[..cut.unwrap_or(rest.len())];
            self.words(part, style, out);
            let Some(c) = cut else { break };
            pos += c + 2;
            rest = &rest[c + 2..];
            let closes = self.src.get(pos..self.limit).is_some_and(|s| s.contains("=="));
            if self.mark || closes {
                self.mark = !self.mark;
            } else {
                out.push(Span { text: "==".into(), ..style.clone() });
            }
        }
    }

    fn words(&self, t: &str, style: &Span, out: &mut Vec<Span>) {
        let style = Span { mark: self.mark, ..style.clone() };
        let mut found: Vec<(Range<usize>, Dest)> = Vec::new();
        if style.link.is_none() {
            let mut i = 0;
            while let Some(s) = t[i..].find("http").map(|s| i + s) {
                let len = t[s..].find([' ', '\t', '<', '>', '"']).unwrap_or(t.len() - s);
                let url = t[s..s + len].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'']);
                i = s + len.max(4);
                if url.starts_with("http://") || url.starts_with("https://") {
                    found.push((s..s + url.len(), Dest::Url(url.to_owned())));
                }
            }
            for r in md::tag_ranges(t) {
                if !found.iter().any(|f| f.0.contains(&r.start)) {
                    found.push((r.clone(), Dest::Tag(t[r.start + 1..r.end].to_owned())));
                }
            }
            found.sort_by_key(|f| f.0.start);
        }
        let mut at = 0;
        for (r, d) in found {
            if r.start > at {
                out.push(Span { text: t[at..r.start].to_owned(), ..style.clone() });
            }
            out.push(Span { text: t[r.clone()].to_owned(), link: Some(d), ..style.clone() });
            at = r.end;
        }
        if at < t.len() {
            out.push(Span { text: t[at..].to_owned(), ..style });
        }
    }
}

/// Images and embeds become blocks of their own; the text around them stays in paragraphs.
fn paragraph(spans: Vec<Span>, out: &mut Vec<Block>) {
    let mut run: Vec<Span> = Vec::new();
    let flush = |run: &mut Vec<Span>, out: &mut Vec<Block>| {
        while run.first().is_some_and(|s| s.text.trim().is_empty()) {
            run.remove(0);
        }
        while run.last().is_some_and(|s| s.text.trim().is_empty()) {
            run.pop();
        }
        if !run.is_empty() {
            out.push(Block::Para(std::mem::take(run)));
        }
    };
    for s in spans {
        match s.link {
            Some(dest) if s.image => {
                flush(&mut run, out);
                out.push(Block::Embed { dest, alt: s.text });
            }
            _ => run.push(s),
        }
    }
    flush(&mut run, out);
}

/// Decoded images, kept as textures. `None` marks a file that could not be decoded.
#[derive(Default)]
pub struct Images(HashMap<PathBuf, Option<TextureHandle>>);

impl Images {
    fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        if let Some(t) = self.0.get(path) {
            return t.clone();
        }
        let load = || {
            let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
            let mut img = img.decode().ok()?;
            if img.width().max(img.height()) > 2048 {
                img = img.thumbnail(2048, 2048);
            }
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            Some(ctx.load_texture(path.to_string_lossy(), pixels, egui::TextureOptions::LINEAR))
        };
        let texture = load();
        self.0.insert(path.to_owned(), texture.clone());
        texture
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub struct View<'a> {
    pub vault: &'a Vault,
    pub images: &'a mut Images,
    pub palette: &'a Palette,
    pub size: f32,
    pub note: &'a Path,
    pub actions: &'a mut Vec<Action>,
    /// Heading to scroll to, cleared once it has been found.
    pub scroll: &'a mut Option<String>,
    pub depth: usize,
}

fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Compares headings loosely, since links often drop punctuation.
pub fn same_heading(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()
    };
    norm(a) == norm(b)
}

fn is_image(target: &str) -> bool {
    let ext = target.rsplit('.').next().unwrap_or("").to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext.as_str())
}

impl View<'_> {
    pub fn show(&mut self, ui: &mut Ui, blocks: &[Block]) {
        self.blocks(ui, blocks, false);
    }

    fn blocks(&mut self, ui: &mut Ui, blocks: &[Block], dim: bool) {
        for (i, b) in blocks.iter().enumerate() {
            if i > 0 {
                ui.add_space(match b {
                    Block::Heading(..) => self.size * 1.1,
                    // A list hugs the sentence that introduces it.
                    Block::List { .. } if matches!(blocks[i - 1], Block::Para(_)) => {
                        self.size * 0.2
                    }
                    _ => self.size * 0.55,
                });
            }
            self.lazy(ui, i, |view, ui| view.block(ui, b, dim));
        }
    }

    /// Draws content, or only reserves its last known height while it is far off screen.
    fn lazy(&mut self, ui: &mut Ui, i: usize, f: impl FnOnce(&mut Self, &mut Ui)) {
        let width = ui.available_width();
        let id = ui.scope_id().with((i, width as i32, (self.size * 10.0) as i32, self.note));
        let known: Option<f32> = ui.data(|d| d.get_temp(id));
        // While looking for a heading, everything is laid out so it can be found.
        if let Some(height) = known.filter(|_| self.scroll.is_none()) {
            let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, height));
            if !ui.is_rect_visible(rect.expand(300.0)) {
                ui.allocate_exact_size(vec2(0.0, height), Sense::hover());
                return;
            }
        }
        let height = ui.push_id(i, |ui| f(self, ui)).response.rect.height();
        ui.data_mut(|d| d.insert_temp(id, height));
    }

    fn block(&mut self, ui: &mut Ui, block: &Block, dim: bool) {
        let p = *self.palette;
        match block {
            Block::Para(spans) => self.spans(ui, spans, self.size, 400.0, dim),
            Block::Heading(level, spans) => {
                let size = self.size * heading_scale(*level);
                let r = ui.scope(|ui| self.spans(ui, spans, size, 680.0, dim)).response;
                let wanted = self.scroll.as_ref();
                // `Note#A#B` addresses a nested heading, so only the last part matters.
                let hit = wanted.is_some_and(|w| {
                    same_heading(w.rsplit('#').next().unwrap_or(w), &plain(spans))
                });
                if hit && self.depth == 0 {
                    r.scroll_to_me(Some(Align::TOP));
                    *self.scroll = None;
                }
            }
            Block::Rule => {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, p.line));
            }
            Block::Code { lang, text } => self.code(ui, lang, text),
            Block::Quote(blocks) => {
                let r = Frame::new()
                    .inner_margin(Margin { left: 16, right: 0, top: 2, bottom: 2 })
                    .show(ui, |ui| self.blocks(ui, blocks, true));
                bar(ui, r.response.rect, p.line);
            }
            Block::Callout { kind, title, fold, blocks } => {
                self.callout(ui, kind, title, *fold, blocks);
            }
            Block::List { start, items } => self.list(ui, *start, items, dim),
            Block::Table { align, rows } => self.table(ui, align, rows),
            Block::Embed { dest, alt } => self.embed(ui, dest, alt),
            Block::Footnote(label, blocks) => {
                ui.horizontal_top(|ui| {
                    ui.label(egui::RichText::new(format!("[{label}]")).color(p.accent));
                    ui.vertical(|ui| self.blocks(ui, blocks, true));
                });
            }
        }
    }

    fn list(&mut self, ui: &mut Ui, start: Option<u64>, items: &[Item], dim: bool) {
        let p = *self.palette;
        let row = (self.size * 1.55).round();
        for (n, item) in items.iter().enumerate() {
            self.lazy(ui, n, |this, ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let number = start.map(|s| format!("{}.", s + n as u64));
                    let digits = number.as_ref().map_or(0, String::len) as f32;
                    let width = (digits * this.size * 0.62).max(18.0);
                    let interactive = item.task.is_some() && this.depth == 0;
                    let sense = if interactive { Sense::click() } else { Sense::hover() };
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, row), sense);
                    let paint = ui.painter();
                    let mut done = false;
                    if let Some((mark, checked)) = item.task {
                        done = checked;
                        let b = egui::Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
                        let edge = if checked || resp.hovered() { p.accent } else { p.faint };
                        let fill = if checked { p.accent } else { Color32::TRANSPARENT };
                        let stroke = Stroke::new(1.5, edge);
                        paint.rect(
                            b,
                            CornerRadius::same(5),
                            fill,
                            stroke,
                            egui::StrokeKind::Inside,
                        );
                        if checked {
                            let (c, s) = (b.center(), Stroke::new(2.0, p.page));
                            let mid = c + vec2(-1.0, 3.0);
                            paint.line_segment([c + vec2(-4.0, 0.0), mid], s);
                            paint.line_segment([mid, c + vec2(4.0, -3.0)], s);
                        }
                        resp.widget_info(|| {
                            let label = item.blocks.first().map_or(String::new(), |b| match b {
                                Block::Para(s) => plain(s),
                                _ => String::new(),
                            });
                            egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, label)
                        });
                        if interactive {
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            if resp.clicked() {
                                this.actions.push(Action::Toggle(mark));
                            }
                        }
                    } else if let Some(number) = number {
                        let font = FontId::proportional(this.size);
                        let at = rect.right_center();
                        paint.text(at, egui::Align2::RIGHT_CENTER, number, font, p.muted);
                    } else {
                        paint.circle_filled(rect.center(), 2.5, p.faint);
                    }
                    ui.vertical(|ui| {
                        this.blocks(ui, &item.blocks, dim || done);
                    });
                });
            });
        }
    }

    fn code(&mut self, ui: &mut Ui, lang: &str, text: &str) {
        let p = self.palette;
        let r = Frame::new().fill(p.inset).corner_radius(8).inner_margin(12).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::horizontal().show(ui, |ui| {
                let job = code_job(text, lang, self.size * 0.88, p);
                ui.add(Label::new(job).selectable(true).extend());
            });
        });
        let rect = r.response.rect;
        let inside = ui.rect_contains_pointer(rect);
        let corner = rect.right_top() + vec2(-10.0, 8.0);
        if inside {
            let at = egui::Rect::from_min_size(corner - vec2(20.0, 2.0), vec2(24.0, 24.0));
            let button =
                egui::Button::new(egui::RichText::new(icon::COPY).font(theme::icons(15.0)))
                    .frame(false);
            if ui.put(at, button).on_hover_text("Copy code").clicked() {
                ui.ctx().copy_text(text.to_owned());
            }
        } else if !lang.is_empty() {
            let font = FontId::proportional(11.0);
            ui.painter().text(corner, egui::Align2::RIGHT_TOP, lang, font, p.faint);
        }
    }

    fn callout(&mut self, ui: &mut Ui, kind: &str, title: &str, fold: Option<bool>, b: &[Block]) {
        let color = self.palette.callout(kind);
        let id = ui.scope_id().with("fold");
        let open = ui.data(|d| d.get_temp(id)).unwrap_or(fold.unwrap_or(true));
        let glyph = match kind {
            "tip" | "hint" => icon::LIGHTBULB,
            "success" | "check" | "done" => icon::CHECK_CIRCLE,
            "warning" | "caution" | "attention" | "important" => icon::WARNING,
            "danger" | "error" | "failure" | "fail" | "missing" => icon::X_CIRCLE,
            "bug" => icon::BUG,
            "question" | "help" | "faq" => icon::QUESTION,
            "quote" | "cite" => icon::QUOTES,
            "example" => icon::LIST_BULLETS,
            "todo" => icon::CHECK_SQUARE,
            _ => icon::INFO,
        };
        let fill = color.gamma_multiply(0.10);
        Frame::new().fill(fill).corner_radius(8).inner_margin(12).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let caret = match fold {
                Some(_) if open => icon::CARET_DOWN,
                Some(_) => icon::CARET_RIGHT,
                None => "",
            };
            let mut job = LayoutJob::default();
            let text = theme::text(self.size, 650.0, false, color);
            let glyphs = egui::TextFormat { font_id: theme::icons(self.size), ..text.clone() };
            job.append(glyph, 0.0, glyphs.clone());
            job.append(title, 8.0, text);
            job.append(caret, 8.0, glyphs);
            let sense = if fold.is_some() { Sense::click() } else { Sense::hover() };
            if ui.add(Label::new(job).wrap().sense(sense)).clicked() {
                ui.data_mut(|d| d.insert_temp(id, !open));
            }
            if open && !b.is_empty() {
                ui.add_space(4.0);
                self.blocks(ui, b, false);
            }
        });
    }

    fn table(&mut self, ui: &mut Ui, align: &[Alignment], rows: &[Vec<Vec<Span>>]) {
        let p = *self.palette;
        let cols = align.len().max(1);
        let max = (ui.available_width() / cols as f32 - 24.0).max(90.0);
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let r = Frame::new().inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
                let grid = egui::Grid::new("table")
                    .num_columns(cols)
                    .min_col_width(40.0)
                    .max_col_width(max)
                    .spacing(vec2(24.0, 10.0));
                let mut lines = Vec::new();
                grid.show(ui, |ui| {
                    for (i, row) in rows.iter().enumerate() {
                        let mut bottom = ui.cursor().top();
                        for (c, cell) in row.iter().enumerate() {
                            let layout = match align.get(c) {
                                Some(Alignment::Right) => egui::Layout::top_down(Align::Max),
                                Some(Alignment::Center) => egui::Layout::top_down(Align::Center),
                                _ => egui::Layout::top_down(Align::Min),
                            };
                            let weight = if i == 0 { 650.0 } else { 400.0 };
                            let r = ui.with_layout(layout, |ui| {
                                self.spans(ui, cell, self.size * 0.95, weight, false);
                            });
                            bottom = bottom.max(r.response.rect.bottom());
                        }
                        ui.end_row();
                        lines.push(bottom + 5.0);
                    }
                });
                lines.pop();
                lines
            });
            let rect = r.response.rect;
            let edge = Stroke::new(1.0, p.line);
            ui.painter().rect_stroke(rect, CornerRadius::same(8), edge, egui::StrokeKind::Inside);
            for y in r.inner {
                ui.painter().hline(rect.x_range(), y, edge);
            }
        });
    }

    fn embed(&mut self, ui: &mut Ui, dest: &Dest, alt: &str) {
        let p = *self.palette;
        let Dest::Note { target, heading } = dest else {
            // Remote images are shown as links: opening a note never contacts the network.
            let Dest::Url(url) = dest else { return };
            let text = if alt.is_empty() { url.as_str() } else { alt };
            let spans = icon_link(icon::IMAGE, text, dest);
            self.spans(ui, &spans, self.size, 400.0, false);
            return;
        };
        let file = self.vault.resolve_file(target, self.note);
        if let Some(file) = file.as_ref().filter(|_| is_image(target))
            && let Some(t) = self.images.get(ui.ctx(), &self.vault.abs(file))
        {
            let size = t.resolution_vec2();
            let wanted = alt.rsplit('|').next().and_then(|a| a.split('x').next()?.parse().ok());
            let width = wanted.unwrap_or(size.x).clamp(1.0, ui.available_width().max(1.0));
            let size = vec2(width, size.y * width / size.x.max(1.0));
            ui.add(egui::Image::new((t.id(), size)).corner_radius(8));
            return;
        }
        let note = self.vault.resolve(target, self.note).filter(|n| n != self.note);
        if let Some(note) = note.filter(|_| self.depth < 3) {
            let text = &self.vault.notes[&note].text;
            let part = heading.as_deref().map_or(text.as_str(), |h| section(text, h));
            let blocks = parse(part);
            let r = Frame::new()
                .inner_margin(Margin { left: 16, right: 0, top: 2, bottom: 2 })
                .show(ui, |ui| {
                    let title = icon_link(icon::FILE_TEXT, &crate::vault::stem(&note), dest);
                    self.spans(ui, &title, self.size * 0.9, 600.0, false);
                    ui.add_space(4.0);
                    let mut inner = View {
                        vault: self.vault,
                        images: self.images,
                        palette: self.palette,
                        size: self.size,
                        note: &note,
                        actions: self.actions,
                        scroll: self.scroll,
                        depth: self.depth + 1,
                    };
                    inner.blocks(ui, &blocks, false);
                });
            bar(ui, r.response.rect, p.accent);
            return;
        }
        let spans = icon_link(icon::PAPERCLIP, target, dest);
        self.spans(ui, &spans, self.size, 400.0, false);
    }

    fn spans(&mut self, ui: &mut Ui, spans: &[Span], size: f32, weight: f32, dim: bool) {
        let p = *self.palette;
        let mut job = LayoutJob::default();
        let mut links: Vec<(Range<usize>, &Dest)> = Vec::new();
        let mut chars = 0;
        for s in spans {
            let color = match &s.link {
                Some(Dest::Note { target, .. }) => {
                    let known = self.vault.resolve(target, self.note).is_some()
                        || self.vault.resolve_file(target, self.note).is_some();
                    if known { p.accent } else { p.accent.gamma_multiply(0.6) }
                }
                Some(_) => p.accent,
                None if dim => p.muted,
                None => p.text,
            };
            let mut f = if s.code {
                let mut f = theme::mono(size * 0.9, color);
                f.background = p.inset;
                f.line_height = Some((size * 1.55).round());
                f.italics = s.italic;
                f
            } else {
                theme::text(size, if s.bold { 700.0 } else { weight }, s.italic, color)
            };
            if s.mark {
                f.background = p.mark;
            }
            if matches!(s.link, Some(Dest::Tag(_))) {
                f.background = p.accent_soft;
            }
            if s.strike {
                f.strikethrough = Stroke::new(1.0, color);
            }
            if s.icon {
                f.font_id = theme::icons(size);
            }
            let n = s.text.chars().count();
            if let Some(d) = &s.link {
                links.push((chars..chars + n, d));
            }
            chars += n;
            job.append(&s.text, 0.0, f);
        }
        let (pos, galley, resp) = Label::new(job).wrap().selectable(true).layout_in_ui(ui);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, galley.text()));
        let link = resp.hover_pos().and_then(|m| {
            let c = galley.cursor_from_pos(m - pos);
            let at = galley.pos_from_cursor(c).translate(pos.to_vec2());
            // The cursor snaps to the nearest character, so ignore clicks in the empty margin.
            let close = at.expand2(vec2(size * 0.8, 2.0)).contains(m);
            let i = c.index.0;
            links.iter().find(|(r, _)| close && r.start <= i && i <= r.end).map(|l| l.1)
        });
        LabelSelectionState::label_text_selection(ui, &resp, pos, galley, p.text, Stroke::NONE);
        if let Some(dest) = link {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let new_tab = resp.middle_clicked() || ui.input(|i| i.modifiers.command);
            if resp.clicked() || resp.middle_clicked() {
                self.actions.push(Action::Open { dest: dest.clone(), new_tab });
            }
            if let Dest::Url(url) = dest {
                resp.on_hover_text_at_pointer(url);
            }
        }
    }
}

fn icon_link(glyph: &str, text: &str, dest: &Dest) -> [Span; 2] {
    let link = Some(dest.clone());
    [
        Span { text: glyph.to_owned(), icon: true, link: link.clone(), ..Default::default() },
        Span { text: format!("  {text}"), link, ..Default::default() },
    ]
}

fn bar(ui: &Ui, rect: egui::Rect, color: Color32) {
    let r = egui::Rect::from_min_size(rect.left_top(), vec2(3.0, rect.height()));
    ui.painter().rect_filled(r, CornerRadius::same(2), color);
}

/// The part of a note under one heading, up to the next heading of the same or higher level.
fn section<'a>(text: &'a str, heading: &str) -> &'a str {
    let info = md::analyze(text);
    let Some(i) = info.headings.iter().position(|h| same_heading(&h.text, heading)) else {
        return text;
    };
    let start = &info.headings[i];
    let end = info.headings[i + 1..].iter().find(|h| h.level <= start.level);
    &text[start.offset..end.map_or(text.len(), |h| h.offset)]
}

/// Small language-agnostic highlighter: comments, strings, numbers and common keywords.
fn code_job(text: &str, lang: &str, size: f32, p: &Palette) -> LayoutJob {
    const KEYWORDS: &str = " as async await break case catch class const continue def default do elif \
        else enum export extends false finally fn for from func function if impl import in interface \
        lambda let loop match mod move mut new nil None not null or pass pub raise ref return self \
        Self static struct super switch this throw trait True False true try type typeof undefined \
        use var void where while with yield and echo fi then done local select insert update delete \
        SELECT FROM WHERE INSERT UPDATE DELETE JOIN ";
    let mut job = LayoutJob::default();
    let plain = matches!(lang, "" | "text" | "txt" | "md" | "markdown" | "html");
    let hash =
        matches!(lang, "py" | "python" | "sh" | "bash" | "zsh" | "yaml" | "yml" | "toml" | "ruby");
    let line_comment = if hash { "#" } else { "//" };
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        let (len, color) = if plain {
            (rest.len(), p.text)
        } else if rest.starts_with(line_comment) {
            (rest.find('\n').unwrap_or(rest.len()), p.faint)
        } else if rest.starts_with("/*") {
            (rest.find("*/").map_or(rest.len(), |e| e + 2), p.faint)
        } else if c == '"' || c == '\'' || c == '`' {
            let mut escaped = false;
            let end = rest.char_indices().skip(1).find(|(_, x)| {
                let stop = !escaped && (*x == c || *x == '\n');
                escaped = !escaped && *x == '\\';
                stop
            });
            match end {
                Some((e, x)) if x == c => (e + 1, p.green),
                _ => (1, p.text), // A lone quote, such as a Rust lifetime.
            }
        } else if c.is_alphanumeric() || c == '_' {
            let end = rest.find(|x: char| !(x.is_alphanumeric() || x == '_')).unwrap_or(rest.len());
            let word = &rest[..end];
            let color = if c.is_ascii_digit() {
                p.blue
            } else if KEYWORDS.contains(&format!(" {word} ")) {
                p.accent
            } else {
                p.text
            };
            (end, color)
        } else {
            (c.len_utf8(), p.muted)
        };
        job.append(&rest[..len], 0.0, theme::mono(size, color));
        i += len;
    }
    job
}

/// True when a link target names an attachment rather than a note.
pub fn is_attachment(target: &str) -> bool {
    let path = Path::new(target);
    path.extension().is_some_and(|e| e.len() <= 5 && !e.to_string_lossy().contains(' '))
        && !is_note(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(b: &Block) -> &[Span] {
        match b {
            Block::Para(s) => s,
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn task_offsets_point_at_the_mark() {
        let src = "---\na: b\n---\n- [ ] one\n  - [x] two\n\n1. [ ] loose\n\n2. [x] items\n";
        let mut found = Vec::new();
        fn walk(b: &[Block], out: &mut Vec<(usize, bool)>) {
            for b in b {
                if let Block::List { items, .. } = b {
                    for i in items {
                        out.extend(i.task);
                        walk(&i.blocks, out);
                    }
                }
            }
        }
        walk(&parse(src), &mut found);
        assert_eq!(found.iter().map(|t| t.1).collect::<Vec<_>>(), [false, true, false, true]);
        for (at, done) in found {
            assert_eq!(&src[at - 1..at + 2], if done { "[x]" } else { "[ ]" });
        }
    }

    #[test]
    fn callouts_have_kind_title_and_body() {
        let b = parse("> [!tip]- Read *me*\n> body\n\n> [!note]\n> x\n\n> plain");
        let Block::Callout { kind, title, fold, blocks } = &b[0] else { panic!("{b:?}") };
        assert_eq!((kind.as_str(), title.as_str(), *fold), ("tip", "Read *me*", Some(false)));
        assert_eq!(plain(para(&blocks[0])), "body");
        assert!(matches!(&b[1], Block::Callout { title, .. } if title == "Note"));
        assert!(matches!(&b[2], Block::Quote(_)));
    }

    #[test]
    fn inline_extensions() {
        let b =
            parse("==hot **b**== a == b #tag [[N#P]] [[N|al]] https://x.y/a_b. %%gone%% end ^id-1");
        let s = para(&b[0]);
        let words: Vec<_> = plain(s).split_whitespace().map(str::to_owned).collect();
        assert_eq!(words.join(" "), "hot b a == b #tag N \u{203a} P al https://x.y/a_b. end");
        assert!(s[0].mark && s[1].mark && s[1].bold && !s[2].mark);
        let links: Vec<_> = s.iter().filter_map(|s| s.link.clone()).collect();
        assert_eq!(links[0], Dest::Tag("tag".into()));
        assert_eq!(links[1], Dest::Note { target: "N".into(), heading: Some("P".into()) });
        assert_eq!(links[3], Dest::Url("https://x.y/a_b".into()));
    }

    #[test]
    fn embeds_tables_and_footnotes() {
        let b =
            parse("t ![[a b.png|120]] u\n\n|a|b|\n|-|-:|\n|[[N\\|x]]|2|\n\nz[^1]\n\n[^1]: foot");
        assert_eq!(
            b[1],
            Block::Embed {
                dest: Dest::Note { target: "a b.png".into(), heading: None },
                alt: "120".into(),
            }
        );
        let Block::Table { rows, .. } = &b[3] else { panic!("{b:?}") };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][0][0].link, Some(Dest::Note { target: "N".into(), heading: None }));
        assert!(matches!(b.last(), Some(Block::Footnote(l, _)) if l == "1"));
    }

    #[test]
    fn odd_input_never_panics() {
        for s in [
            "",
            "%%",
            "==",
            "> [!",
            "> [!x",
            "[[",
            "![[]]",
            "- [ ]",
            "|",
            "```",
            "\u{17c}==\u{f3}",
            "^",
            "# ",
            "%%\u{17c}%%",
        ] {
            parse(s);
            parse(&format!("{s}\n{s}\n\n> {s}\n- {s}"));
        }
        assert_eq!(hide_comments("a %%\u{17c}%% b").len(), "a %%\u{17c}%% b".len());
        assert_eq!(section("# A\nx\n## B\ny\n# C\nz", "a"), "# A\nx\n## B\ny\n");
    }
}
