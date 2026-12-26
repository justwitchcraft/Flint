//! Notes for other programs: web pages that need no other files, and formatted text to paste.

use crate::code::{self, Carry};
use crate::date;
use crate::diagram;
use crate::edit::blocks::{Align, BlockKind, Role, cells};
use crate::edit::inline::{self, Elem, Kind};
use crate::edit::{Answer, Doc, callout_icon, capitalize, headings, picture, shown_part};
use crate::images;
use crate::math;
use crate::md::Dest;
use crate::render::{is_image, same_heading};
use crate::svg::Drawing;
use crate::tasks::{Sign, When};
use crate::theme::{Palette, Tone};
use crate::vault::{Vault, name, stem};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use eframe::egui::{Color32, ColorImage};
use egui_phosphor::regular as icon;
use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, mpsc};
use std::time::Duration;

/// What the result is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// A page of its own.
    Page,
    /// The same, but it asks for the printer as soon as it is open.
    Print,
    /// To be pasted into a mail or a document.
    Paste,
}

/// Notes in notes in notes are shown, but not without end.
const DEEPEST: usize = 3;
/// Pictures of more bytes are made smaller, down to this many pixels.
const LARGE: u64 = 3 << 20;
const WIDEST: u32 = 2400;
/// How long a diagram may take.
const PATIENCE: Duration = Duration::from_secs(20);
/// Size of the text in points, which everything in a diagram depends on.
const SIZE: f32 = 16.0;

/// A piece of the result. All but the first are made later, because they take longer.
#[derive(Debug, PartialEq)]
enum Part {
    Html(String),
    Picture { path: PathBuf, alt: String, width: Option<f32> },
    Diagram(String),
    Formula { tex: String, display: bool },
}

/// A note that was read. Finishing it does not need the vault any more.
pub struct Draft {
    parts: Vec<Part>,
    what: For,
    title: String,
    palette: Palette,
    /// The fonts that were chosen for text and code, if there are any.
    fonts: [String; 2],
}

/// How to write a note.
pub struct Export<'a> {
    pub vault: &'a Vault,
    pub what: For,
    pub accent: [u8; 3],
    /// The fonts that were chosen for text and code. They may be empty.
    pub fonts: [&'a str; 2],
}

impl Export<'_> {
    /// Reads all of a note, or some Markdown that was selected in it.
    pub fn draft(&self, path: &Path, doc: &Doc) -> Draft {
        let palette = Palette::new(false, self.accent, 1.0, Tone::Pure);
        let title = stem(path);
        let mut w = Writer {
            vault: self.vault,
            palette: &palette,
            paste: self.what == For::Paste,
            parts: Vec::new(),
            around: Vec::new(),
            noted: Vec::new(),
        };
        let same = doc.title().is_some_and(|t| same_heading(&t, &title));
        if !w.paste && !same {
            w.html(&format!("<h1 class=\"title\">{}</h1>\n", escape(&title)));
        }
        w.note(path, doc);
        let (parts, fonts) = (w.parts, self.fonts.map(str::to_owned));
        Draft { parts, what: self.what, title, palette, fonts }
    }
}

/// The note that is being written.
struct Source<'a> {
    path: &'a Path,
    doc: &'a Doc,
    /// Names of the headings, by their lines. Those of notes within the page have none.
    names: Vec<(usize, String)>,
}

struct Writer<'a> {
    vault: &'a Vault,
    palette: &'a Palette,
    paste: bool,
    parts: Vec<Part>,
    /// The note that is written and those it is shown in, with the parts that are shown.
    around: Vec<(PathBuf, Option<String>)>,
    /// Footnotes that were referred to.
    noted: Vec<String>,
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// A color without anything shining through.
fn hex(c: Color32) -> String {
    let c = Color32::WHITE.blend(c);
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// True for addresses that a page may lead to. Others would run something instead.
fn harmless(url: &str) -> bool {
    let plain: String = url.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    let scheme = plain.split(':').next().unwrap_or_default().to_lowercase();
    !["javascript", "data", "vbscript"].contains(&scheme.as_str())
}

/// The name of a heading in an address.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            c if c.is_alphanumeric() => out.push(c),
            _ if out.is_empty() || out.ends_with('-') => {}
            _ => out.push('-'),
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "section".to_owned() } else { out.to_owned() }
}

/// An icon that stands in a line of text.
fn glyph(icon: &str) -> String {
    static FACE: LazyLock<Option<ttf_parser::Face<'static>>> = LazyLock::new(|| {
        ttf_parser::Face::parse(egui_phosphor::Variant::Regular.font_bytes(), 0).ok()
    });
    let letter = icon.chars().next();
    let path = FACE.as_ref().zip(letter).and_then(|(f, c)| math::glyph(f, c, 100.0));
    path.map_or(String::new(), |d| {
        format!("<svg class=\"icon\" viewBox=\"0 0 100 100\" aria-hidden=\"true\"><path d=\"{d}\"/></svg>")
    })
}

fn when_icon(when: When) -> &'static str {
    match when {
        When::Due => icon::CALENDAR_BLANK,
        When::Planned => icon::HOURGLASS_MEDIUM,
        When::Start => icon::FLAG,
        When::Added => icon::PLUS,
        When::Done => icon::CHECK,
        When::Dropped => icon::X,
    }
}

fn when_word(when: When) -> &'static str {
    match when {
        When::Due => "due",
        When::Planned => "planned for",
        When::Start => "starts",
        When::Added => "added",
        When::Done => "done",
        When::Dropped => "dropped",
    }
}

fn rank(sign: Sign) -> &'static str {
    match sign {
        Sign::Rank(3..) => "highest priority",
        Sign::Rank(2) => "high priority",
        Sign::Rank(1) => "medium priority",
        Sign::Rank(..-1) => "lowest priority",
        Sign::Rank(_) => "low priority",
        Sign::Repeats => "repeats",
    }
}

/// The tag for formatting that has other text in it.
fn tag(kind: &Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Strong => "strong",
        Kind::Emph => "em",
        Kind::Strike => "del",
        Kind::Mark => "mark",
        Kind::Underline => "u",
        Kind::Sub => "sub",
        Kind::Sup => "sup",
        Kind::Key => "kbd",
        _ => return None,
    })
}

/// HTML that was written into a note. Only tags and attributes that arrange things are kept, so a
/// page never runs anything. Everything else can be read as it was written.
fn tame(html: &str) -> String {
    const TAGS: &str = " a abbr address article aside b bdi bdo big blockquote br caption center \
        cite code col colgroup dd del details dfn div dl dt em figcaption figure font footer h1 h2 \
        h3 h4 h5 h6 header hr i img ins kbd li mark nav ol p pre q rp rt ruby s samp section small \
        span strike strong sub summary sup table tbody td tfoot th thead time tr tt u ul var wbr ";
    const ATTRIBUTES: &str = " align alt cite class color colspan datetime dir height href id lang \
        open reversed rowspan span src start title type valign value width ";
    let mut out = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at].replace('>', "&gt;"));
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let body = rest[1..].strip_prefix('/').unwrap_or(&rest[1..]);
        let len = body.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let name = body[..len].to_lowercase();
        if name.is_empty() || !TAGS.contains(&format!(" {name} ")) {
            out.push_str("&lt;");
            rest = &rest[1..];
            continue;
        }
        if rest.starts_with("</") {
            let _ = write!(out, "</{name}>");
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            continue;
        }
        let _ = write!(out, "<{name}");
        let mut left = &body[len..];
        loop {
            left = left.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if left.is_empty() || left.starts_with('>') {
                break;
            }
            let end = left
                .find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))
                .unwrap_or(left.len());
            let key = left[..end].to_lowercase();
            left = left[end..].trim_start();
            let mut value = None;
            if let Some(after) = left.strip_prefix('=') {
                let after = after.trim_start();
                let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
                let (from, end) = match quote {
                    Some(q) => (1, after[1..].find(q).map_or(after.len(), |e| e + 1)),
                    None => {
                        let end = after.find(|c: char| c.is_whitespace() || c == '>');
                        (0, end.unwrap_or(after.len()))
                    }
                };
                value = Some(&after[from.min(end)..end]);
                left = after[end..].strip_prefix(|c| Some(c) == quote).unwrap_or(&after[end..]);
            }
            let wanted = !key.is_empty() && ATTRIBUTES.contains(&format!(" {key} "));
            if wanted && value.is_none_or(|v| !matches!(&*key, "href" | "src") || harmless(v)) {
                let _ = write!(out, " {key}");
                if let Some(v) = value {
                    let _ = write!(out, "=\"{}\"", v.replace('"', "&quot;"));
                }
            }
            if end == 0 && value.is_none() {
                // Something that is no attribute at all.
                left = left.get(1..).unwrap_or_default();
            }
        }
        out.push('>');
        rest = left.strip_prefix('>').unwrap_or(left);
    }
    out.push_str(&rest.replace('>', "&gt;"));
    out
}

impl<'a> Writer<'a> {
    fn html(&mut self, html: &str) {
        match self.parts.last_mut() {
            Some(Part::Html(all)) => all.push_str(html),
            _ => self.parts.push(Part::Html(html.to_owned())),
        }
    }

    fn note(&mut self, path: &Path, doc: &Doc) {
        let mut names: Vec<(usize, String)> = Vec::new();
        if self.around.is_empty() && !self.paste {
            let mut used: HashMap<String, usize> = HashMap::new();
            for h in headings(doc) {
                let slug = slug(&h.text);
                let n = used.entry(slug.clone()).or_default();
                *n += 1;
                let name = if *n > 1 { format!("{slug}-{n}") } else { slug };
                names.push((doc.model().line_of(h.pos), name));
            }
        }
        if self.around.is_empty() {
            self.around.push((path.to_owned(), None));
        }
        let n = Source { path, doc, names };
        self.blocks(&n, 0..doc.model().lines.len(), 0);
    }

    /// Writes the lines that are in one quote, or in none.
    fn blocks(&mut self, n: &Source, lines: Range<usize>, quote: usize) {
        let (m, text) = (n.doc.model(), n.doc.text());
        let mut i = lines.start;
        while i < lines.end {
            let l = &m.lines[i];
            if l.quote != quote {
                let chain = m.quotes_of(i);
                let inner = chain.iter().position(|q| *q == quote).map_or(0, |p| p + 1);
                let Some(q) = chain.get(inner).copied() else { return };
                let end = m.quotes[q].lines.end.clamp(i + 1, lines.end);
                self.quote(n, q, i..end);
                i = end;
                continue;
            }
            let block = &m.blocks[l.block];
            let end = block.lines.end.clamp(i + 1, lines.end);
            match l.role {
                Role::Item(_) => {
                    i = self.list(n, i..lines.end, quote);
                    continue;
                }
                Role::Heading(level) => {
                    let name = n.names.iter().find(|x| x.0 == i).map(|x| x.1.clone());
                    let id = name.map_or(String::new(), |x| format!(" id=\"{x}\""));
                    self.html(&format!("<h{level}{id}>"));
                    let inside = self.text(n, i..end);
                    self.html(&format!("</h{level}>\n"));
                    self.embeds(n, inside);
                }
                Role::Text | Role::Callout => self.paragraph(n, i..end),
                Role::Footnote => self.footnote(n, i..end),
                Role::Fence | Role::Code => self.code(n, l.block, i..end),
                Role::Math => match m.formula(text, l.block) {
                    Some(tex) => {
                        self.html("<div class=\"math\">");
                        self.parts.push(Part::Formula { tex, display: true });
                        self.html("</div>\n");
                    }
                    None => self.written(n, i..end),
                },
                Role::TableHead | Role::TableRule | Role::TableRow => self.table(n, i..end),
                Role::Rule => self.html("<hr>\n"),
                Role::Html => {
                    let all: Vec<_> = (i..end).map(|i| &text[m.lines[i].range()]).collect();
                    let html = tame(&all.join("\n"));
                    self.html(&format!("{html}\n"));
                }
                Role::Blank
                | Role::Underline
                | Role::Front
                | Role::Property
                | Role::Comment
                | Role::Definition => {}
            }
            i = end;
        }
    }

    /// Lines as they are in the note.
    fn written(&mut self, n: &Source, lines: Range<usize>) {
        let (m, text) = (n.doc.model(), n.doc.text());
        let all: Vec<_> = lines.map(|i| &text[m.lines[i].content..m.lines[i].end]).collect();
        self.html(&format!("<pre>{}</pre>\n", escape(&all.join("\n"))));
    }

    fn quote(&mut self, n: &Source, quote: usize, lines: Range<usize>) {
        let m = n.doc.model();
        let titled = m.lines[lines.start].role == Role::Callout;
        let Some(c) = m.quotes[quote].callout.as_ref().filter(|_| titled) else {
            self.html("<blockquote>\n");
            self.blocks(n, lines, quote);
            return self.html("</blockquote>\n");
        };
        let l = &m.lines[lines.start];
        let color = hex(self.palette.callout(&c.kind));
        let bare = n.doc.text()[l.content..l.end].trim().is_empty();
        let (open, close) = match (self.paste, c.fold.is_some()) {
            (true, _) => ("<blockquote>\n<p><b>".to_owned(), "</b></p>\n"),
            // It stays open, or a printed page would lack what is in it.
            (_, true) => (
                format!("<details class=\"callout\" style=\"--color:{color}\" open><summary>"),
                "</summary>\n",
            ),
            _ => (
                format!("<div class=\"callout\" style=\"--color:{color}\"><p class=\"head\">"),
                "</p>\n",
            ),
        };
        self.html(&open);
        if !self.paste {
            self.html(&glyph(callout_icon(&c.kind)));
        }
        let mut inside = Vec::new();
        if bare {
            self.html(&escape(&capitalize(&c.kind)));
        } else {
            inside = self.text(n, lines.start..lines.start + 1);
        }
        self.html(close);
        self.embeds(n, inside);
        self.blocks(n, lines.start + 1..lines.end, quote);
        self.html(match (self.paste, c.fold.is_some()) {
            (true, _) => "</blockquote>\n",
            (_, true) => "</details>\n",
            _ => "</div>\n",
        });
    }

    /// Writes the list that begins with the first line. Returns where it ends.
    fn list(&mut self, n: &Source, lines: Range<usize>, quote: usize) -> usize {
        let m = n.doc.model();
        let first = &m.lines[lines.start];
        let Role::Item(mark) = first.role else { return lines.start + 1 };
        let ordered = mark.number.is_some();
        let mut number = mark.number.unwrap_or(0);
        self.html(&match mark.number {
            Some(1) => "<ol>\n".to_owned(),
            Some(from) => format!("<ol start=\"{from}\">\n"),
            None => "<ul>\n".to_owned(),
        });
        let mut i = lines.start;
        loop {
            let l = &m.lines[i];
            let Role::Item(mark) = l.role else { break };
            let own = m.blocks[l.block].lines.end.clamp(i + 1, lines.end);
            let end = m.section(i).end.clamp(own, lines.end);
            let mut open = "<li".to_owned();
            if let Some(now) = mark.number.filter(|now| *now != number) {
                let _ = write!(open, " value=\"{now}\"");
                number = now;
            }
            number = number.saturating_add(1);
            match mark.task {
                Some(_) => open.push_str(self.task(mark.done())),
                None => open.push('>'),
            }
            self.html(&open);
            let inside = self.text(n, i..own);
            if !self.paste && mark.done() {
                self.html("</span>");
            }
            if !inside.is_empty() || own < end {
                self.html("\n");
            }
            self.embeds(n, inside);
            self.blocks(n, own..end, quote);
            self.html("</li>\n");
            // The next item may follow after empty lines.
            i = end;
            let next = (i..lines.end).find(|i| m.lines[*i].role != Role::Blank);
            let Some(next) = next else { break };
            let x = &m.lines[next];
            let alike = matches!(x.role, Role::Item(k) if k.number.is_some() == ordered);
            if !alike || x.quote != quote || x.depth != l.depth {
                break;
            }
            i = next;
        }
        self.html(if ordered { "</ol>\n" } else { "</ul>\n" });
        i.max(lines.start + 1)
    }

    fn paragraph(&mut self, n: &Source, lines: Range<usize>) {
        let before = self.parts.len();
        let mark = match self.parts.last() {
            Some(Part::Html(all)) => all.len(),
            _ => 0,
        };
        let id = self.block_name(n, lines.end - 1);
        self.html(&format!("<p{id}>"));
        let from = match self.parts.last() {
            Some(Part::Html(all)) => all.len(),
            _ => 0,
        };
        let inside = self.text(n, lines);
        let same = self.parts.len() == before.max(1);
        if let Some(Part::Html(all)) = self.parts.last_mut()
            && same
            && all[from..].trim().is_empty()
        {
            // There is nothing in it but notes, which are shown below.
            all.truncate(mark);
        } else {
            self.html("</p>\n");
        }
        self.embeds(n, inside);
    }

    /// The name that links use for the block that ends on this line.
    fn block_name(&self, n: &Source, line: usize) -> String {
        let l = &n.doc.model().lines[line];
        let elems = inline::parse(&n.doc.text()[l.content..l.end], &HashMap::new());
        let found = elems.iter().find(|e| e.kind == Kind::BlockId);
        let name = found.map(|e| n.doc.text()[l.content..l.end][e.range.clone()].trim());
        match name {
            Some(name) if !self.paste && self.around.len() == 1 => format!(" id=\"{name}\""),
            _ => String::new(),
        }
    }

    fn footnote(&mut self, n: &Source, lines: Range<usize>) {
        let l = &n.doc.model().lines[lines.start];
        let label = n.doc.text()[l.marker..l.content].trim().trim_end_matches(':');
        let label = escape(label.trim_start_matches("[^").trim_end_matches(']'));
        if self.paste {
            self.html(&format!("<p><sup>{label}</sup> "));
        } else {
            let id = slug(&label);
            self.html(&format!(
                "<p class=\"footnote\" id=\"note-{id}\"><a href=\"#ref-{id}\">{label}</a> "
            ));
        }
        let inside = self.text(n, lines);
        self.html("</p>\n");
        self.embeds(n, inside);
    }

    /// The rest of the tag for a task, with its box. Tasks that are done have a span around them.
    fn task(&self, done: bool) -> &'static str {
        match (self.paste, done) {
            (true, true) => ">\u{2611} ",
            (true, false) => ">\u{2610} ",
            (_, true) => " class=\"task done\"><input type=\"checkbox\" disabled checked> <span>",
            (_, false) => " class=\"task\"><input type=\"checkbox\" disabled> ",
        }
    }

    fn code(&mut self, n: &Source, block: usize, lines: Range<usize>) {
        let (m, text) = (n.doc.model(), n.doc.text());
        if let Some(source) = m.diagram(text, block) {
            self.html("<div class=\"diagram\">");
            self.parts.push(Part::Diagram(source));
            return self.html("</div>\n");
        }
        if let Some(query) = m.query(text, block) {
            return self.results(n, &query);
        }
        let lang = match &m.blocks[block].kind {
            BlockKind::Code { lang } => lang.as_str(),
            _ => "",
        };
        let mut out = match (self.paste, lang) {
            (true, _) => "<pre style=\"font-family:'Courier New',monospace\">".to_owned(),
            (_, "") => "<pre><code>".to_owned(),
            _ => format!("<pre><code class=\"language-{}\">", escape(lang)),
        };
        let mut carry: Carry = None;
        let code = lines.filter(|i| m.lines[*i].role == Role::Code);
        for (k, i) in code.enumerate() {
            let line = &text[m.lines[i].content..m.lines[i].end];
            if k > 0 {
                out.push('\n');
            }
            for (r, t) in code::tokens(line, lang, &mut carry) {
                let piece = escape(&line[r]);
                if t == code::Token::Plain {
                    out.push_str(&piece);
                } else {
                    let color = hex(t.color(self.palette));
                    let _ = write!(out, "<span style=\"color:{color}\">{piece}</span>");
                }
            }
        }
        out.push_str(if self.paste { "</pre>\n" } else { "</code></pre>\n" });
        self.html(&out);
    }

    /// What a search finds, the way the note shows it.
    fn results(&mut self, n: &Source, query: &str) {
        let answer = Answer::new(self.vault, query, n.path);
        let query = escape(&query.split_whitespace().collect::<Vec<_>>().join(" "));
        let mut out = match self.paste {
            true => format!("<p><em>{query}</em></p>\n"),
            false => format!("<section class=\"embed\">\n<p class=\"from\">{query}</p>\n"),
        };
        let more = |n: usize, what: &str| crate::common::many(n, &format!("more {what}"));
        if answer.hits.is_empty() {
            out.push_str("<p>Nothing found</p>\n");
        } else {
            out.push_str("<ul>\n");
        }
        for hit in &answer.hits {
            let _ = write!(out, "<li><strong>{}</strong>", escape(&stem(&hit.path)));
            if !hit.lines.is_empty() {
                out.push_str("<ul>\n");
            }
            for l in &hit.lines {
                let text = escape(&l.snippet.text);
                let done = l.mark.is_some_and(|m| m != ' ');
                let open = if l.mark.is_some() { self.task(done) } else { ">" };
                let close = if done && !self.paste { "</span>" } else { "" };
                let _ = writeln!(out, "<li{open}{text}{close}</li>");
            }
            if hit.more > 0 {
                let _ = writeln!(out, "<li><em>{}</em></li>", more(hit.more, "line"));
            }
            out.push_str(if hit.lines.is_empty() { "</li>\n" } else { "</ul></li>\n" });
        }
        if !answer.hits.is_empty() {
            out.push_str("</ul>\n");
        }
        let rest = answer.count - answer.hits.len();
        if rest > 0 {
            let _ = writeln!(out, "<p><em>{}</em></p>", more(rest, "note"));
        }
        out.push_str(if self.paste { "" } else { "</section>\n" });
        self.html(&out);
    }

    fn table(&mut self, n: &Source, lines: Range<usize>) {
        let (m, text) = (n.doc.model(), n.doc.text());
        let aligns = match &m.blocks[m.lines[lines.start].block].kind {
            BlockKind::Table(a) => a.clone(),
            _ => Vec::new(),
        };
        let mut inside = Vec::new();
        let look = " border=\"1\" cellpadding=\"6\" style=\"border-collapse:collapse\"";
        self.html(&format!("<div class=\"table\"><table{}>\n", if self.paste { look } else { "" }));
        for i in lines {
            let l = &m.lines[i];
            let (cell, start, end) = match l.role {
                Role::TableHead => ("th", "<thead><tr>", "</tr></thead>\n<tbody>\n"),
                Role::TableRow => ("td", "<tr>", "</tr>\n"),
                _ => continue,
            };
            self.html(start);
            let row = &text[l.content..l.end];
            let all = cells(row);
            for c in 0..aligns.len().max(1) {
                let align = match aligns.get(c) {
                    Some(Align::Center) => " style=\"text-align:center\"",
                    Some(Align::Right) => " style=\"text-align:right\"",
                    _ => "",
                };
                self.html(&format!("<{cell}{align}>"));
                if let Some(r) = all.get(c) {
                    let words = row[r.clone()].trim();
                    let elems = inline::parse(words, &m.refs);
                    inside.extend(self.inline(n, words, &elems, &[]));
                }
                self.html(&format!("</{cell}>"));
            }
            self.html(end);
        }
        self.html("</tbody></table></div>\n");
        self.embeds(n, inside);
    }

    /// Writes the text of a block. Returns the notes to show below it.
    fn text(&mut self, n: &Source, lines: Range<usize>) -> Vec<Dest> {
        let m = n.doc.model();
        let mut inside = Vec::new();
        let mut i = lines.start;
        while i < lines.end {
            if i > lines.start {
                self.html("<br>\n");
            }
            let p = m.paragraph(n.doc.text(), i);
            let elems = inline::parse(&p.text, &m.refs);
            inside.extend(self.inline(n, &p.text, &elems, &p.breaks()));
            i = m.span(i).end.max(i + 1);
        }
        inside
    }

    /// Writes text with its formatting. `breaks` are the spaces that stand for the end of a line.
    fn inline(&mut self, n: &Source, text: &str, elems: &[Elem], breaks: &[usize]) -> Vec<Dest> {
        let mut cuts = vec![0, text.len()];
        for e in elems {
            cuts.extend([e.range.start, e.inner.start, e.inner.end, e.range.end]);
        }
        cuts.extend(breaks.iter().flat_map(|b| [*b, b + 1]));
        cuts.sort_unstable();
        cuts.dedup();
        let mut inside = Vec::new();
        let mut open: Vec<(usize, &str)> = Vec::new();
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (mut around, mut whole, mut hidden) = (Vec::new(), None, false);
            for (i, e) in elems.iter().enumerate().filter(|(_, e)| e.range.contains(&a)) {
                let wraps = tag(&e.kind).is_some() || matches!(e.kind, Kind::Link(_));
                if !wraps {
                    whole = Some(e);
                    break;
                } else if e.shown.is_some() {
                    around.push(i);
                    whole = Some(e);
                    break;
                } else if e.inner.contains(&a) {
                    around.push(i);
                } else {
                    hidden = true;
                }
            }
            if hidden {
                continue;
            }
            let same = open.iter().zip(&around).take_while(|(a, b)| a.0 == **b).count();
            while open.len() > same {
                let close = open.pop().map_or("", |o| o.1);
                self.html(close);
            }
            for i in &around[same..] {
                let (start, end) = self.wrap(n, &elems[*i].kind);
                self.html(&start);
                open.push((*i, end));
            }
            match whole {
                Some(e) if a == e.range.start => inside.extend(self.element(n, text, e)),
                Some(_) => {}
                None if breaks.contains(&a) => self.html("<br>\n"),
                None => self.html(&escape(&text[a..b])),
            }
        }
        while let Some((_, close)) = open.pop() {
            self.html(close);
        }
        inside
    }

    /// The tags around formatted text and around links.
    fn wrap(&self, n: &Source, kind: &Kind) -> (String, &'static str) {
        if let Kind::Link(dest) = kind {
            return match self.address(n, dest) {
                Some(to) => (format!("<a href=\"{}\">", escape(&to)), "</a>"),
                None if self.paste => (String::new(), ""),
                None => ("<span class=\"link\">".to_owned(), "</span>"),
            };
        }
        match (kind, tag(kind)) {
            // Most programs only know colors that are given in this way.
            (Kind::Mark, _) if self.paste => {
                let color = hex(self.palette.mark);
                (format!("<mark style=\"background-color:{color}\">"), "</mark>")
            }
            (Kind::Strong, _) => ("<strong>".to_owned(), "</strong>"),
            (Kind::Emph, _) => ("<em>".to_owned(), "</em>"),
            (Kind::Strike, _) => ("<del>".to_owned(), "</del>"),
            (Kind::Mark, _) => ("<mark>".to_owned(), "</mark>"),
            (Kind::Underline, _) => ("<u>".to_owned(), "</u>"),
            (Kind::Sub, _) => ("<sub>".to_owned(), "</sub>"),
            (Kind::Sup, _) => ("<sup>".to_owned(), "</sup>"),
            (Kind::Key, _) => ("<kbd>".to_owned(), "</kbd>"),
            _ => (String::new(), ""),
        }
    }

    /// Where a link leads on this page or elsewhere. Other notes are not there to be opened.
    fn address(&self, n: &Source, dest: &Dest) -> Option<String> {
        match dest {
            Dest::Url(url) => harmless(url).then(|| url.clone()),
            Dest::Note { target, heading: Some(h) } if !self.paste && self.around.len() == 1 => {
                let here = target.is_empty()
                    || self.vault.resolve(target, n.path).is_some_and(|p| p == n.path);
                let h = h.rsplit('#').next().unwrap_or(h).trim();
                if !here {
                    return None;
                }
                if let Some(id) = h.strip_prefix("[^") {
                    return Some(format!("#note-{}", slug(id.trim_end_matches(']'))));
                }
                if h.starts_with('^') {
                    return Some(format!("#{h}"));
                }
                let all = headings(n.doc);
                let i = all.iter().position(|x| same_heading(&x.text, h))?;
                n.names.get(i).map(|x| format!("#{}", x.1))
            }
            _ => None,
        }
    }

    /// Writes something that has no other formatting in it.
    fn element(&mut self, n: &Source, text: &str, e: &Elem) -> Option<Dest> {
        let inner = &text[e.inner.clone()];
        let shown = e.shown.as_deref().unwrap_or(inner);
        // Dates and signs of tasks: an icon with some words, or only words.
        let sign = |icon: &str, words: &str, more: &str| {
            if self.paste {
                format!("({}{}{words})", more, if more.is_empty() { "" } else { " " })
            } else {
                let title = capitalize(more);
                format!("<span class=\"date\" title=\"{title}\">{}{words}</span>", glyph(icon))
            }
        };
        let html = match &e.kind {
            Kind::Code if self.paste => {
                format!(
                    "<code style=\"font-family:'Courier New',monospace\">{}</code>",
                    escape(inner)
                )
            }
            Kind::Code => format!("<code>{}</code>", escape(inner)),
            Kind::Math => {
                let display = text[e.range.clone()].starts_with("$$");
                self.parts.push(Part::Formula { tex: inner.to_owned(), display });
                return None;
            }
            Kind::Image { dest, alt } => return self.image(n, dest, alt),
            Kind::Tag(_) if self.paste => escape(shown),
            Kind::Tag(_) => format!("<span class=\"tag\">{}</span>", escape(shown)),
            Kind::Url(url) => format!("<a href=\"{0}\">{0}</a>", escape(url)),
            Kind::Day { when, day, .. } => {
                let day = date::format(&date::noon(*day), "D MMMM YYYY");
                sign(when_icon(*when), &day, when_word(*when))
            }
            Kind::Rule { text, .. } => sign(icon::ARROWS_CLOCKWISE, &escape(text), "repeats"),
            Kind::Sign(s) if self.paste => format!("({})", rank(*s)),
            Kind::Sign(s) => sign(crate::edit::sign_icon(*s), "", rank(*s)),
            Kind::Footnote(name) if self.paste => format!("<sup>{}</sup>", escape(name)),
            Kind::Footnote(name) => {
                let id = slug(name);
                // The way back leads to the first one.
                let first = !self.noted.contains(&id);
                let own = if first { format!(" id=\"ref-{id}\"") } else { String::new() };
                self.noted.push(id.clone());
                format!("<sup{own}><a href=\"#note-{id}\">{}</a></sup>", escape(name))
            }
            Kind::Break => "<br>\n".to_owned(),
            Kind::Html => tame(&text[e.range.clone()]),
            Kind::Comment | Kind::BlockId => return None,
            _ => escape(shown),
        };
        self.html(&html);
        None
    }

    /// Writes a picture. Notes are returned instead, because they need more room.
    fn image(&mut self, n: &Source, dest: &Dest, alt: &str) -> Option<Dest> {
        let width = picture::width_in(alt);
        let words = match alt.rsplit_once('|') {
            Some((words, _)) if width.is_some() => words,
            _ if width.is_some() => "",
            _ => alt,
        };
        match dest {
            Dest::Url(url) if harmless(url) => {
                let size = width.map_or(String::new(), |w| format!(" width=\"{w}\""));
                let (url, words) = (escape(url), escape(words));
                self.html(&format!("<img src=\"{url}\" alt=\"{words}\"{size}>"));
            }
            Dest::Note { target, .. } => {
                let file = self.vault.resolve_file(target, n.path);
                let file = file.filter(|_| is_image(target)).map(|f| self.vault.abs(&f));
                if let Some(path) = file {
                    // The name of the file is what the picture has if nobody described it.
                    let bare = words.is_empty() || words == target;
                    let words = if bare { stem(&path) } else { words.to_owned() };
                    self.parts.push(Part::Picture { path, alt: words, width });
                } else if target.is_empty() || self.vault.resolve(target, n.path).is_some() {
                    return Some(dest.clone());
                } else {
                    let name = name(Path::new(target));
                    self.html(&format!("<span class=\"file\">{}</span>", escape(&name)));
                }
            }
            _ => {}
        }
        None
    }

    /// Shows notes inside of this one.
    fn embeds(&mut self, n: &Source, all: Vec<Dest>) {
        for dest in all {
            let Dest::Note { target, heading } = dest else { continue };
            let path = if target.is_empty() {
                Some(n.path.to_owned())
            } else {
                self.vault.resolve(&target, n.path)
            };
            let Some((path, note)) =
                path.and_then(|p| Some((p.clone(), self.vault.notes.get(&p)?)))
            else {
                continue;
            };
            let this = (path.clone(), heading.clone());
            if self.around.len() > DEEPEST || self.around.contains(&this) {
                continue;
            }
            let whole = Doc::new(note.text.clone());
            let part = shown_part(&whole, &path, heading.as_deref());
            let doc = Doc::new(whole.text()[part].to_owned());
            let title = match &heading {
                Some(h) => format!("{} \u{203a} {}", stem(&path), h.trim_start_matches('^')),
                None => stem(&path),
            };
            let (open, close) = if self.paste {
                ("<blockquote>\n".to_owned(), "</blockquote>\n")
            } else {
                let title = escape(&title);
                (
                    format!("<section class=\"embed\">\n<p class=\"from\">{title}</p>\n"),
                    "</section>\n",
                )
            };
            self.html(&open);
            self.around.push(this);
            self.note(&path, &doc);
            self.around.pop();
            self.html(close);
        }
    }
}

/// A file as an address that has all of it inside.
fn data(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", STANDARD.encode(bytes))
}

fn png(image: &ColorImage) -> Option<Vec<u8>> {
    let [w, h] = image.resolution();
    let pixels: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder.write_image(&pixels, w as u32, h as u32, ExtendedColorType::Rgba8).ok()?;
    Some(out)
}

/// A picture for a page. Photos are made smaller if they are larger than any page needs.
fn embedded(path: &Path) -> Option<String> {
    // What cannot be read here cannot be shown elsewhere either.
    images::measure(path)?;
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let kind = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => "",
    };
    let small = std::fs::metadata(path).ok()?.len() <= LARGE;
    if !kind.is_empty() && (small || matches!(kind, "image/gif" | "image/svg+xml")) {
        return Some(data(kind, &std::fs::read(path).ok()?));
    }
    let image = images::reduced(path, WIDEST)?;
    if image.pixels().iter().any(|c| c.a() < 255) {
        return png(&image).map(|b| data("image/png", &b));
    }
    let [w, h] = image.resolution();
    let pixels: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, 86);
    encoder.write_image(&pixels, w as u32, h as u32, ExtendedColorType::Rgb8).ok()?;
    Some(data("image/jpeg", &out))
}

impl Draft {
    /// Makes everything that takes longer. This belongs in a thread of its own.
    pub fn finish(self) -> String {
        let paste = self.what == For::Paste;
        let mut body = String::new();
        for (i, part) in self.parts.iter().enumerate() {
            match part {
                Part::Html(html) => body.push_str(html),
                Part::Picture { path, alt, width } => {
                    let size = width.map_or(String::new(), |w| format!(" width=\"{w}\""));
                    match embedded(path) {
                        Some(src) => {
                            let alt = escape(alt);
                            let _ = write!(body, "<img src=\"{src}\" alt=\"{alt}\"{size}>");
                        }
                        None => {
                            let name = escape(&name(path));
                            let _ = write!(body, "<span class=\"file\">{name}</span>");
                        }
                    }
                }
                Part::Diagram(source) => {
                    let done = self.diagram(source, &format!("d{i}-"), paste);
                    let source = || format!("<pre>{}</pre>", escape(source));
                    body.push_str(&done.unwrap_or_else(source));
                }
                Part::Formula { tex, display } => {
                    let done = math::write(tex, *display).ok().and_then(|w| {
                        if paste { formula_picture(tex, &w.svg) } else { Some(formula(w)) }
                    });
                    let source = || format!("<code>{}</code>", escape(tex));
                    body.push_str(&done.unwrap_or_else(source));
                }
            }
        }
        if paste {
            return fragment(&body);
        }
        self.page(&body)
    }

    /// Draws a diagram, unless that takes too long or there is a mistake in it.
    fn diagram(&self, source: &str, name: &str, paste: bool) -> Option<String> {
        let (tell, told) = mpsc::channel();
        let (text, palette, name) = (source.to_owned(), self.palette, name.to_owned());
        let work = move || {
            let svg = diagram::to_svg(&text, &palette, SIZE).ok();
            let drawing = svg.and_then(|s| Drawing::new(&s, true).ok());
            let done = drawing.and_then(|d| {
                if !paste {
                    return Some(d.written(&name));
                }
                let bytes = png(&d.paint(d.scale(2.0))?)?;
                let (src, w) = (data("image/png", &bytes), d.size.x.round());
                Some(format!("<img src=\"{src}\" alt=\"\" width=\"{w}\">"))
            });
            let _ = tell.send(done);
        };
        std::thread::Builder::new().stack_size(diagram::STACK).spawn(work).ok()?;
        told.recv_timeout(PATIENCE).ok().flatten()
    }

    fn page(&self, body: &str) -> String {
        let p = &self.palette;
        // Names from the settings must not become anything else.
        let clean = |s: &str| s.replace(['"', '\\', '<', '>', ';', '{', '}'], "");
        let [text, code] = self.fonts.each_ref().map(|f| clean(f));
        let first = |name: &str| if name.is_empty() { "".into() } else { format!("\"{name}\", ") };
        let font = if text == crate::fonts::SERIF {
            "Lora, Georgia, \"Times New Roman\", serif".to_owned()
        } else {
            let more = "Inter, \"Adwaita Sans\", system-ui, \"Segoe UI\", Roboto, sans-serif";
            first(&text) + more
        };
        let more = "\"JetBrains Mono\", Hack, \"Cascadia Code\", Menlo, Consolas, \"Adwaita Mono\", \
                    \"DejaVu Sans Mono\", ui-monospace, monospace";
        let code = first(&code) + more;
        let css = CSS
            .replace("$font", &font)
            .replace("$code", &code)
            .replace("$text", &hex(p.text))
            .replace("$muted", &hex(p.muted))
            .replace("$faint", &hex(p.faint))
            .replace("$accent", &hex(p.accent))
            .replace("$soft", &hex(p.accent_soft))
            .replace("$inset", &hex(p.inset))
            .replace("$line", &hex(p.line))
            .replace("$mark", &hex(p.mark));
        let print = match self.what {
            // What is folded could not be read on paper.
            For::Print => {
                "<script>addEventListener(\"load\", () => { \
                 document.querySelectorAll(\"details\").forEach(d => d.open = true); \
                 setTimeout(print, 200); });</script>\n"
            }
            _ => "",
        };
        format!(
            "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <meta name=\"generator\" content=\"Flint\">\n<title>{}</title>\n\
             <style>\n{css}</style>\n{print}</head>\n<body>\n<main>\n{body}</main>\n</body>\n</html>\n",
            escape(&self.title)
        )
    }
}

/// Marks HTML that came from here, so that Flint pastes the Markdown that goes with it.
const MARK: &str = "<meta name=\"generator\" content=\"Flint\">";

pub fn is_own(html: &str) -> bool {
    html.contains(MARK)
}

fn fragment(body: &str) -> String {
    // A single paragraph continues the text that it is pasted into.
    let one = body.trim_end().strip_prefix("<p>").and_then(|b| b.strip_suffix("</p>"));
    let body = one.filter(|b| !b.contains("<p>")).unwrap_or(body);
    format!("<meta charset=\"utf-8\">{MARK}{body}")
}

/// The drawing is what can be seen, the words are for copying and for reading aloud.
fn formula(w: math::Written) -> String {
    let number = w.number.map_or(String::new(), |n| format!("<span class=\"number\">{n}</span>"));
    format!("<span class=\"tex\">{}{}{number}</span>", w.svg, w.mathml)
}

/// A formula as a picture that is as high as the text around it asks for.
fn formula_picture(tex: &str, svg: &str) -> Option<String> {
    let style = |name: &str| {
        let from = svg.find(name)? + name.len();
        svg[from..].split("em").next()?.parse::<f32>().ok()
    };
    let (w, h) = (style("width=\"")?, style("height=\"")?);
    let down = style("vertical-align:")?;
    // Room for letters that reach out of their space.
    let edge = 6.0;
    let view = svg.split("viewBox=\"").nth(1)?.split('"').next()?;
    let [x, y, vw, vh] = view
        .split(' ')
        .map(|v| v.parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;
    let inner = &svg[svg.find('>')? + 1..];
    let all = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" \
         viewBox=\"{} {} {} {}\" color=\"#1b1b1f\" fill=\"currentColor\">{inner}",
        vw + 2.0 * edge,
        vh + 2.0 * edge,
        x - edge,
        y - edge,
        vw + 2.0 * edge,
        vh + 2.0 * edge
    );
    let drawing = Drawing::new(&all, false).ok()?;
    let bytes = png(&drawing.paint(drawing.scale(0.7))?)?;
    let unit = h / vh.max(1.0);
    let (width, height) = (w + 2.0 * edge * unit, h + 2.0 * edge * unit);
    Some(format!(
        "<img src=\"{}\" alt=\"{}\" style=\"width:{}em;height:{}em;vertical-align:{}em\">",
        data("image/png", &bytes),
        escape(tex),
        math::short(width, 3),
        math::short(height, 3),
        math::short(down - edge * unit, 3)
    ))
}

const CSS: &str = include_str!("export.css");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The first note without the page around it, with a word in place of what is made later.
    fn write(name: &str, files: &[(&str, &str)], what: For) -> String {
        // Tests run side by side, and each needs a folder of its own.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("{name}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let (_dir, vault) = vault(&name, files);
        let accent = crate::theme::ACCENTS[0].1;
        let export = Export { vault: &vault, what, accent, fonts: ["", ""] };
        let path = Path::new(files[0].0);
        let draft = export.draft(path, &Doc::new(vault.notes[path].text.clone()));
        let part = |p: Part| match p {
            Part::Html(html) => html,
            Part::Picture { path, alt, width } => {
                format!("[{} {alt} {}]", super::name(&path), width.unwrap_or(0.0))
            }
            Part::Diagram(source) => format!("[diagram {source}]"),
            Part::Formula { tex, display } => {
                format!("[{} {tex}]", if display { "$$" } else { "$" })
            }
        };
        draft.parts.into_iter().map(part).collect::<String>().replace('\n', "")
    }

    fn page(text: &str) -> String {
        let html = write("export", &[("A.md", text)], For::Page);
        html.replacen("<h1 class=\"title\">A</h1>", "", 1)
    }

    fn paste(text: &str) -> String {
        write("export-paste", &[("A.md", text)], For::Paste)
    }

    #[test]
    fn text_keeps_its_formatting() {
        for (md, html) in [
            ("a **b *c* d** e", "<p>a <strong>b <em>c</em> d</strong> e</p>"),
            ("==a **b** c== ~~d~~", "<p><mark>a <strong>b</strong> c</mark> <del>d</del></p>"),
            // Tags that cross each other are closed and opened again.
            ("**a ==b** c==", "<p><strong>a <mark>b</mark></strong><mark> c</mark></p>"),
            ("H<sub>2</sub>O <kbd>Ctrl</kbd>", "<p>H<sub>2</sub>O <kbd>Ctrl</kbd></p>"),
            ("a & b < c \\* `x < y`", "<p>a &amp; b &lt; c * <code>x &lt; y</code></p>"),
            ("&copy; \u{1f389}", "<p>\u{a9} \u{1f389}</p>"),
            ("one\ntwo<br>three", "<p>one<br>two<br>three</p>"),
            ("a %%hidden%% b", "<p>a  b</p>"),
            ("$x^2$ and #tag", "<p>[$ x^2] and <span class=\"tag\">#tag</span></p>"),
        ] {
            assert_eq!(page(md), html, "{md}");
        }
    }

    #[test]
    fn results_of_a_search_are_written_out() {
        let ask = "```query\ntask: OR <b>\n```";
        let files = [
            ("A.md", ask),
            ("Beds.md", "- [ ] dig\n- [x] sow & wait\nno <b>"),
            ("Tools.md", "- [ ] sharpen"),
        ];
        assert_eq!(
            write("export-query", &files, For::Page),
            "<h1 class=\"title\">A</h1><section class=\"embed\">\
             <p class=\"from\">task: OR &lt;b&gt;</p><ul><li><strong>Beds</strong><ul>\
             <li class=\"task\"><input type=\"checkbox\" disabled> dig</li>\
             <li class=\"task done\"><input type=\"checkbox\" disabled checked> \
             <span>sow &amp; wait</span></li><li>no &lt;b&gt;</li></ul></li>\
             <li><strong>Tools</strong><ul>\
             <li class=\"task\"><input type=\"checkbox\" disabled> sharpen</li></ul></li></ul>\
             </section>"
        );
        let paste = write("export-query", &files, For::Paste);
        assert!(paste.contains("<li>\u{2611} sow &amp; wait</li>"), "{paste}");
        assert_eq!(
            page("```query\nzebra\n```"),
            "<section class=\"embed\"><p class=\"from\">zebra</p><p>Nothing found</p></section>"
        );
    }

    #[test]
    fn blocks_become_what_they_are() {
        for (md, html) in [
            ("# A b\n\ntext", "<h1 id=\"a-b\">A b</h1><p>text</p>"),
            ("Title\n===\n\n---", "<h1 id=\"title\">Title</h1><hr>"),
            (
                "- a\n    - b\n\n    more\n- [ ] c\n- [x] d",
                "<ul><li>a<ul><li>b</li></ul><p>more</p></li>\
                 <li class=\"task\"><input type=\"checkbox\" disabled> c</li>\
                 <li class=\"task done\"><input type=\"checkbox\" disabled checked> <span>d</span></li></ul>",
            ),
            ("3. a\n4. b\n\n- c", "<ol start=\"3\"><li>a</li><li>b</li></ol><ul><li>c</li></ul>"),
            (
                "> a\n> > b\n> c",
                "<blockquote><p>a</p><blockquote><p>b</p></blockquote>\
                 <p>c</p></blockquote>",
            ),
            (
                "| a | b |\n|---|--:|\n| **1** | 2 |\n| 3 |",
                "<div class=\"table\"><table><thead><tr><th>a</th>\
                 <th style=\"text-align:right\">b</th></tr></thead><tbody><tr>\
                 <td><strong>1</strong></td><td style=\"text-align:right\">2</td></tr><tr>\
                 <td>3</td><td style=\"text-align:right\"></td></tr></tbody></table></div>",
            ),
            ("```\na <b>\n\nc\n```", "<pre><code>a &lt;b&gt;c</code></pre>"),
            ("$$\nx\n$$", "<div class=\"math\">[$$ x]</div>"),
            ("```mermaid\npie\n```", "<div class=\"diagram\">[diagram pie]</div>"),
            ("---\na: 1\n---\nb\n\n%%\nc\n%%\n\n[r]: https://a.b", "<p>b</p>"),
        ] {
            assert_eq!(page(md), html, "{md}");
        }
        let colored = page("```rust\nlet x = 1;\n```");
        assert!(colored.contains("<code class=\"language-rust\"><span style=\"color:#"));
        let callout = page("> [!tip]- Early\n> **Now**");
        assert!(callout.starts_with("<details class=\"callout\" style=\"--color:#"), "{callout}");
        assert!(callout.contains(" open><summary><svg class=\"icon\""), "{callout}");
        assert!(callout.ends_with("Early</summary><p><strong>Now</strong></p></details>"));
        assert!(page("> [!note]\n> a").contains("</svg>Note</p><p>a</p></div>"));
    }

    #[test]
    fn links_lead_somewhere_or_nowhere() {
        let files = [
            (
                "A.md",
                "## One\n\n## One\n\n[[#One]] [[B|b]] [c](https://a.b/?x=1&y=2) [d](javascript://%0ax) \
                 x[^1]\n\nWords ^id\n\n[[#^id]] <https://a.b>\n\n[^1]: Said *so*",
            ),
            ("B.md", "b"),
        ];
        let html = write("export-links", &files, For::Page);
        for part in [
            "<h2 id=\"one\">One</h2><h2 id=\"one-2\">One</h2>",
            "<a href=\"#one\">One</a> <span class=\"link\">b</span>",
            "<a href=\"https://a.b/?x=1&amp;y=2\">c</a> <span class=\"link\">d</span>",
            "x<sup id=\"ref-1\"><a href=\"#note-1\">1</a></sup>",
            "<p id=\"^id\">Words </p>",
            "<a href=\"#^id\">",
            "<a href=\"https://a.b\">https://a.b</a>",
            "<p class=\"footnote\" id=\"note-1\"><a href=\"#ref-1\">1</a> Said <em>so</em></p>",
        ] {
            assert!(html.contains(part), "{part}\n{html}");
        }
    }

    #[test]
    fn pictures_and_notes_are_inside() {
        let files = [
            (
                "A.md",
                "See ![[p.png|300]] and ![[B#Two]]\n\n![[B]]\n\n![[A]]\n\n![[x.pdf]] ![w](https://a.b/c.png)",
            ),
            ("B.md", "# B\n\none\n\n## Two\n\ntwo ![[A]]"),
            ("p.png", ""),
            ("x.pdf", ""),
        ];
        let html = write("export-inside", &files, For::Page);
        let two = "<h2>Two</h2><p>two </p>";
        for part in [
            "<p>See [p.png p 300] and </p><section class=\"embed\"><p class=\"from\">B \u{203a} Two</p>",
            &format!("<p class=\"from\">B</p><p>one</p>{two}"),
            "<span class=\"file\">x.pdf</span> <img src=\"https://a.b/c.png\" alt=\"w\">",
        ] {
            assert!(html.contains(part), "{part}\n{html}");
        }
        // A note in itself comes to an end.
        assert!(html.len() < 3000, "{}", html.len());
    }

    #[test]
    fn written_html_is_tame() {
        for (html, want) in [
            ("<details open>\n<summary>a</summary>", "<details open>\n<summary>a</summary>"),
            ("<div align=center style='x'>b</div>", "<div align=\"center\">b</div>"),
            ("<img src=x onerror=alert(1)>", "<img src=\"x\">"),
            ("<script>alert(1)</script>", "&lt;script&gt;alert(1)&lt;/script&gt;"),
            (
                "<a href=\"java\nscript:x\" title='y \"z\"'>c</a>",
                "<a title=\"y &quot;z&quot;\">c</a>",
            ),
            ("<a href='https://a.b'>c", "<a href=\"https://a.b\">c"),
            ("a < b <!-- c --> d", "a &lt; b  d"),
            ("<img src=\"a", "<img src=\"a\">"),
            ("<b", "<b>"),
            ("<b ='", "<b>"),
            ("<svg/onload=alert(1)>", "&lt;svg/onload=alert(1)&gt;"),
            ("<b/onclick=alert(1)>x", "<b>x"),
        ] {
            assert_eq!(tame(html), want, "{html}");
        }
        assert_eq!(page("a <span onclick=x>b</span>"), "<p>a <span>b</span></p>");
    }

    #[test]
    fn pasted_text_needs_no_style_sheet() {
        assert_eq!(paste("- [ ] a\n- [x] b"), "<ul><li>\u{2610} a</li><li>\u{2611} b</li></ul>");
        assert_eq!(paste("[[B]] #t x[^1]"), "<p>B #t x<sup>1</sup></p>");
        assert_eq!(
            paste("> [!tip] Early\n> Now"),
            "<blockquote><p><b>Early</b></p><p>Now</p></blockquote>"
        );
        assert_eq!(paste("a \u{1f4c5} 2026-12-30"), "<p>a (due 30 December 2026)</p>");
        assert!(paste("|a|\n|-|\n|b|").contains("<table border=\"1\""));
        let one = fragment("<p>a <b>b</b></p>\n");
        assert!(one.ends_with(">a <b>b</b>") && is_own(&one));
        assert!(fragment("<p>a</p>\n<p>b</p>\n").ends_with("<p>a</p>\n<p>b</p>\n"));
    }

    #[test]
    fn everything_is_in_one_file() {
        let (dir, vault) = vault(
            "export-page",
            &[
                (
                    "A.md",
                    "$x$ and $\\nonsense$\n\n```mermaid\nflowchart LR\n a --> b\n```\n\n![[p.png]] ![[q.png]]",
                ),
                ("q.png", "no picture"),
            ],
        );
        image::RgbImage::new(4, 2).save(dir.0.join("p.png")).unwrap();
        let mut vault = vault;
        vault.refresh().unwrap();
        for what in [For::Page, For::Print, For::Paste] {
            let export =
                Export { vault: &vault, what, accent: [9, 9, 9], fonts: ["A\"; }<b>", ""] };
            let path = Path::new("A.md");
            let html = export.draft(path, &Doc::new(vault.notes[path].text.clone())).finish();
            let page = what != For::Paste;
            assert_eq!(html.starts_with("<!DOCTYPE html>"), page);
            assert_eq!(html.contains("<title>A</title>"), page);
            assert_eq!(html.contains("<script>"), what == For::Print);
            assert_eq!(html.contains("<math"), page);
            assert_eq!(html.contains("font: 16px/1.6 \"A b\", Inter"), page, "{html}");
            assert!(html.contains("<code>\\nonsense</code>") && !html.contains("$inset"));
            // The picture, and in pasted text also the formula and the diagram.
            assert_eq!(
                html.matches("src=\"data:image/png;base64,").count(),
                if page { 1 } else { 3 }
            );
            assert!(html.contains(" alt=\"p\">"), "{}", &html[html.len() - 900..]);
            assert!(html.contains("<span class=\"file\">q.png</span>"));
        }
    }
}
