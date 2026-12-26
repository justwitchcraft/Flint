//! Finds formatting inside a paragraph, with the exact place of every Markdown symbol.

use super::shown::Style;
use crate::md::{self, Dest};
use crate::render::{is_pdf, page_in};
use crate::tasks::{self, Sign, When};
use chrono::NaiveDate;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Strong,
    Emph,
    Strike,
    Mark,
    Underline,
    Sub,
    Sup,
    /// A key on the keyboard, written as `<kbd>`.
    Key,
    Code,
    Math,
    Comment,
    Link(Dest),
    Image {
        dest: Dest,
        alt: String,
    },
    Tag(String),
    Url(String),
    /// A date in a task. How it is colored depends on today.
    Day {
        when: When,
        day: NaiveDate,
        tone: Style,
    },
    /// How often a task comes back, starting from the date it has now. Without a next time the
    /// rule makes no sense.
    Rule {
        text: String,
        next: Option<NaiveDate>,
    },
    Sign(Sign),
    Footnote(String),
    /// A backslash and the symbol after it.
    Escape,
    /// `&amp;` and the like.
    Entity,
    Break,
    /// `^name` at the end of a paragraph.
    BlockId,
    Html,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Elem {
    pub kind: Kind,
    pub range: Range<usize>,
    /// The part without its symbols. The rest of `range` is hidden unless the cursor is there.
    pub inner: Range<usize>,
    /// Text to show instead of `inner`.
    pub shown: Option<String>,
}

impl Elem {
    fn new(kind: Kind, range: Range<usize>, inner: Range<usize>) -> Self {
        let start = inner.start.clamp(range.start, range.end);
        let inner = start..inner.end.clamp(start, range.end);
        Self { kind, range, inner, shown: None }
    }

    pub fn dest(&self) -> Option<Dest> {
        match &self.kind {
            Kind::Link(d) | Kind::Image { dest: d, .. } => Some(d.clone()),
            Kind::Url(u) => Some(Dest::Url(u.clone())),
            Kind::Tag(t) => Some(Dest::Tag(t.clone())),
            Kind::Day { day, .. } => Some(Dest::Day(*day)),
            Kind::Rule { text, next } => Some(Dest::Rule { text: text.clone(), next: *next }),
            Kind::Footnote(name) => {
                Some(Dest::Note { target: String::new(), heading: Some(format!("[^{name}]")) })
            }
            _ => None,
        }
    }
}

/// HTML tags that change how text looks.
fn paired(name: &str) -> Option<Kind> {
    Some(match name {
        "u" | "ins" => Kind::Underline,
        "sub" => Kind::Sub,
        "sup" => Kind::Sup,
        "kbd" => Kind::Key,
        "mark" => Kind::Mark,
        "b" | "strong" => Kind::Strong,
        "i" | "em" => Kind::Emph,
        "s" | "del" => Kind::Strike,
        _ => return None,
    })
}

/// Parses one paragraph. `text` must not contain line breaks: join its lines with spaces.
pub fn parse(text: &str, refs: &HashMap<String, String>) -> Vec<Elem> {
    let plain = !text.bytes().any(|b| b"*_~=`[]<&\\#$%^".contains(&b));
    if plain && !text.contains("http") && !tasks::signed(text) {
        return Vec::new();
    }
    // The leading dot keeps the parser from seeing headings, lists or tables.
    let src = format!(".{text}");
    let options = Options::ENABLE_OLD_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let find = |link: pulldown_cmark::BrokenLink| {
        refs.get(&link.reference.to_lowercase()).map(|u| (u.clone().into(), "".into()))
    };
    let parser = Parser::new_with_broken_link_callback(&src, options, Some(find));

    let mut out: Vec<Elem> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut image: Option<(usize, usize)> = None;
    // Plain text, and whether it is part of a link.
    let mut plain: Vec<(Range<usize>, bool)> = Vec::new();
    let mut html: Vec<Range<usize>> = Vec::new();
    let mut last = 0;
    for (ev, r) in parser.into_offset_iter() {
        if matches!(ev, Event::Start(Tag::Paragraph)) {
            continue;
        }
        let first = r.start == 0;
        let r = r.start.max(1) - 1..r.end.max(1) - 1;
        // Only the text of an image description matters, not its formatting.
        if let Some((i, depth)) = &mut image {
            match &ev {
                Event::Start(_) => *depth += 1,
                Event::End(_) if *depth > 0 => *depth -= 1,
                Event::End(_) => {
                    image = None;
                    open.pop();
                }
                Event::Text(t) | Event::Code(t) => {
                    if let Kind::Image { alt, .. } = &mut out[*i].kind {
                        alt.push_str(t);
                    }
                }
                _ => {}
            }
            continue;
        }
        // The visible part of a link reaches from its first to its last piece.
        if !matches!(ev, Event::End(_))
            && let Some(parent) = open.last().map(|i| &mut out[*i])
            && let Kind::Link(_) = parent.kind
        {
            if parent.inner.is_empty() {
                parent.inner = r.clone();
            }
            parent.inner.end = parent.inner.end.max(r.end);
        }
        let marks = |n: usize| r.start + n..r.end.saturating_sub(n);
        let elem = match ev {
            Event::Start(tag) => {
                let (kind, inner) = match tag {
                    Tag::Strong => (Kind::Strong, marks(2)),
                    Tag::Emphasis => (Kind::Emph, marks(1)),
                    Tag::Strikethrough => {
                        let n = if text[r.clone()].starts_with("~~") { 2 } else { 1 };
                        (Kind::Strike, marks(n))
                    }
                    Tag::Link { link_type, dest_url, .. } => match link_type {
                        LinkType::Autolink => (Kind::Link(Dest::Url(dest_url.into())), marks(1)),
                        LinkType::Email => {
                            (Kind::Link(Dest::Url(format!("mailto:{dest_url}"))), marks(1))
                        }
                        LinkType::WikiLink { .. } => {
                            (Kind::Link(md::dest(&dest_url, true)), r.start..r.start)
                        }
                        _ => (Kind::Link(md::dest(&dest_url, false)), r.start + 1..r.start + 1),
                    },
                    Tag::Image { link_type, dest_url, .. } => {
                        let wiki = matches!(link_type, LinkType::WikiLink { .. });
                        let dest = md::dest(&dest_url, wiki);
                        (Kind::Image { dest, alt: String::new() }, r.start..r.start)
                    }
                    _ => (Kind::Html, r.clone()),
                };
                open.push(out.len());
                if matches!(kind, Kind::Image { .. }) {
                    image = Some((out.len(), 0));
                }
                Elem::new(kind, r, inner)
            }
            Event::End(_) => {
                if let Some(i) = open.pop() {
                    finish(&mut out[i], text);
                }
                continue;
            }
            Event::Text(t) => {
                let t = &t[usize::from(first)..]; // Without the leading dot.
                if t.is_empty() {
                    continue;
                }
                // The parser leaves the backslash of an escaped symbol out of the text around it.
                let escaped = r.start > last && text[..r.start].ends_with('\\');
                last = r.end;
                let in_link = open.iter().any(|i| matches!(out[*i].kind, Kind::Link(_)));
                let whole = &text[r.clone()] == t;
                plain.push((r.clone(), in_link));
                if escaped && let Some(c) = text[r.clone()].chars().next() {
                    let end = r.start + c.len_utf8();
                    Elem::new(Kind::Escape, r.start - 1..end, r.start..end)
                } else if !whole {
                    let shown = Some(t.to_owned());
                    Elem { shown, ..Elem::new(Kind::Entity, r.clone(), r) }
                } else {
                    continue;
                }
            }
            Event::Code(_) => {
                let n = text[r.clone()].bytes().take_while(|b| *b == b'`').count();
                let mut inner = marks(n);
                let code = &text[inner.clone()];
                if code.len() > 2
                    && code.starts_with(' ')
                    && code.ends_with(' ')
                    && !code.trim().is_empty()
                {
                    inner = inner.start + 1..inner.end - 1;
                }
                Elem::new(Kind::Code, r, inner)
            }
            Event::InlineMath(_) => Elem::new(Kind::Math, r.clone(), marks(1)),
            Event::DisplayMath(_) => Elem::new(Kind::Math, r.clone(), marks(2)),
            Event::FootnoteReference(l) => {
                let inner = r.start + 2..r.end - 1;
                Elem::new(Kind::Footnote(l.into_string()), r, inner)
            }
            Event::InlineHtml(_) => {
                html.push(r);
                continue;
            }
            _ => continue,
        };
        out.push(elem);
    }

    tags_in_html(text, &html, &mut out);
    highlights(text, &plain, &mut out);
    addresses(text, &plain, &mut out);
    dates(text, &plain, &mut out);
    comments(text, &plain, &mut out);
    if let Some(at) = block_id(text) {
        out.retain(|e| e.range.end <= at);
        out.push(Elem::new(Kind::BlockId, at..text.len(), at..text.len()));
    }
    out.sort_by_key(|e| (e.range.start, std::cmp::Reverse(e.range.end)));
    out
}

/// Settles what is visible of a link once all its parts are known.
fn finish(e: &mut Elem, text: &str) {
    let Kind::Link(dest) = &e.kind else { return };
    let src = &text[e.range.clone()];
    if e.inner.is_empty() {
        // `[](address)` has nothing to show, so show the address.
        e.inner = e.range.clone();
    } else if src.starts_with("[[") && !src.contains('|') {
        // Show `Note#Part` as `Note > Part`.
        if let Dest::Note { target, heading: Some(h) } = dest {
            if is_pdf(Path::new(target)) && h.contains("page=") {
                e.shown = Some(format!("{target}, page {}", page_in(Some(h)) + 1));
                return;
            }
            let path = h.split('#').map(str::trim).filter(|p| !p.is_empty());
            let parts = Some(target.as_str()).into_iter().filter(|t| !t.is_empty()).chain(path);
            e.shown = Some(parts.collect::<Vec<_>>().join(" \u{203a} "));
        }
    }
}

fn tags_in_html(text: &str, found: &[Range<usize>], out: &mut Vec<Elem>) {
    let mut open: Vec<(String, Range<usize>)> = Vec::new();
    for r in found {
        let body = text[r.clone()].trim_start_matches(['<', '/']);
        let end = body.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(body.len());
        let name = body[..end].to_ascii_lowercase();
        let closing = text[r.clone()].starts_with("</");
        if name == "br" {
            let shown = Some("\n".to_owned());
            out.push(Elem { shown, ..Elem::new(Kind::Break, r.clone(), r.clone()) });
        } else if closing && let Some(i) = open.iter().rposition(|o| o.0 == name) {
            let (_, start) = open.swap_remove(i);
            open.truncate(i);
            if let Some(kind) = paired(&name) {
                out.push(Elem::new(kind, start.start..r.end, start.end..r.start));
            }
        } else if !closing && paired(&name).is_some() {
            open.push((name, r.clone()));
        } else {
            out.push(Elem::new(Kind::Html, r.clone(), r.clone()));
        }
    }
    out.extend(open.into_iter().map(|(_, r)| Elem::new(Kind::Html, r.clone(), r)));
}

fn inside(plain: &[(Range<usize>, bool)], at: usize) -> Option<bool> {
    plain.iter().find(|(r, _)| r.contains(&at)).map(|(_, link)| *link)
}

/// Finds `==highlighted==` text.
fn highlights(text: &str, plain: &[(Range<usize>, bool)], out: &mut Vec<Elem>) {
    let mut open: Option<usize> = None;
    let mut i = 0;
    while let Some(at) = text[i..].find("==").map(|p| i + p) {
        let run = text[at..].bytes().take_while(|b| *b == b'=').count();
        i = at + run;
        if run != 2 || inside(plain, at).is_none() {
            continue;
        }
        let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        match open {
            Some(o) if !space(text[..at].chars().next_back()) && at > o + 2 => {
                out.push(Elem::new(Kind::Mark, o..at + 2, o + 2..at));
                open = None;
            }
            _ if !space(text[at + 2..].chars().next()) => open = Some(at),
            _ => {}
        }
    }
}

/// Finds bare web addresses and `#tags`.
fn addresses(text: &str, plain: &[(Range<usize>, bool)], out: &mut Vec<Elem>) {
    let mut i = 0;
    while let Some(at) = text[i..].find("http").map(|p| i + p) {
        i = at + 4;
        let rest = &text[at..];
        let word = text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
        let web = rest.starts_with("http://") || rest.starts_with("https://");
        if !web || word || inside(plain, at) != Some(false) {
            continue;
        }
        let mut url = &rest[..rest.find([' ', '\t', '<', '>', '"', '`']).unwrap_or(rest.len())];
        loop {
            let cut =
                url.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_', '|', ']']);
            // A closing parenthesis belongs to the address only if it was opened there.
            let extra = cut.ends_with(')') && cut.matches(')').count() > cut.matches('(').count();
            let cut = if extra { &cut[..cut.len() - 1] } else { cut };
            if cut.len() == url.len() {
                break;
            }
            url = cut;
        }
        if url.len() <= "https://".len() {
            continue;
        }
        let r = at..at + url.len();
        i = r.end;
        // Symbols inside an address are not formatting.
        out.retain(|e| {
            !r.contains(&e.range.start) || e.range.end > r.end && e.range.start == r.start
        });
        out.push(Elem::new(Kind::Url(url.to_owned()), r.clone(), r));
    }
    for r in md::tag_ranges(text) {
        let taken = out.iter().any(|e| {
            let whole = matches!(e.kind, Kind::Url(_) | Kind::Link(_) | Kind::Math | Kind::Code);
            whole && e.range.contains(&r.start)
        });
        if !taken && inside(plain, r.start) == Some(false) {
            let name = text[r.start + 1..r.end].to_owned();
            out.push(Elem::new(Kind::Tag(name), r.clone(), r));
        }
    }
}

/// Finds dates and other signs of tasks.
fn dates(text: &str, plain: &[(Range<usize>, bool)], out: &mut Vec<Elem>) {
    let free = |at: usize| inside(plain, at) == Some(false);
    for s in tasks::stamps(text).into_iter().filter(|s| free(s.range.start)) {
        // A field in brackets may look like something else.
        out.retain(|e| !(s.range.start <= e.range.start && e.range.end <= s.range.end));
        let kind = Kind::Day { when: s.when, day: s.day, tone: 0 };
        out.push(Elem::new(kind, s.range.clone(), s.range));
    }
    if let Some((range, rule)) = tasks::rule(text).filter(|r| free(r.0.start)) {
        out.retain(|e| !(range.start <= e.range.start && e.range.end <= range.end));
        let start = tasks::reference(text);
        let next = rule.and_then(|r| r.next(start.unwrap_or_default(), start.unwrap_or_default()));
        let words = tasks::rule_text(text).unwrap_or_default().to_owned();
        out.push(Elem::new(Kind::Rule { text: words, next }, range.clone(), range));
    }
    for (r, sign) in tasks::signs(text).into_iter().filter(|s| free(s.0.start)) {
        out.push(Elem::new(Kind::Sign(sign), r.clone(), r));
    }
}

/// Finds `%%comments%%`, which hide everything between them.
fn comments(text: &str, plain: &[(Range<usize>, bool)], out: &mut Vec<Elem>) {
    let mut i = 0;
    while let Some(at) = text[i..].find("%%").map(|p| i + p) {
        i = at + 2;
        if inside(plain, at).is_none() {
            continue;
        }
        let Some(end) = text[i..].find("%%").map(|p| i + p + 2) else { break };
        i = end;
        out.retain(|e| e.range.end <= at || e.range.start >= end);
        out.push(Elem::new(Kind::Comment, at..end, at..end));
    }
}

/// Where a trailing block name such as ` ^quote-1` starts.
fn block_id(text: &str) -> Option<usize> {
    let at = text.trim_end().rfind('^')?;
    let name = text[at + 1..].trim_end();
    let ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let alone = at == 0 || text[..at].ends_with([' ', '\t']);
    (ok && alone).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kind, whole text and visible text of every element.
    fn list(text: &str) -> Vec<String> {
        let refs = HashMap::from([("ref".to_owned(), "https://r.r".to_owned())]);
        let name = |k: &Kind| format!("{k:?}").split(['(', ' ']).next().unwrap().to_owned();
        let show = |e: &Elem| {
            let inner = e.shown.as_deref().unwrap_or(&text[e.inner.clone()]);
            format!("{} {}|{}", name(&e.kind), &text[e.range.clone()], inner)
        };
        parse(text, &refs).iter().map(show).collect()
    }

    #[test]
    fn emphasis_nests_and_keeps_positions() {
        let want = ["Strong **b *i* x**|b *i* x", "Emph *i*|i", "Strike ~~s~~|s", "Strike ~t~|t"];
        assert_eq!(list("**b *i* x** ~~s~~ ~t~ snake_case_x 2 * 3"), want);
        assert_eq!(list("***a***"), ["Emph ***a***|**a**", "Strong **a**|a"]);
        assert_eq!(list("**un _closed"), [""; 0]);
    }

    #[test]
    fn code_math_and_escapes() {
        let want = ["Code `` a`b ``|a`b", "Math $x^2$|x^2", "Escape \\*|*", "Entity &amp;|&"];
        assert_eq!(list("`` a`b `` $x^2$ a\\*b &amp; 5$ c\\d"), want);
        assert_eq!(list("**\\*a**"), ["Strong **\\*a**|\\*a", "Escape \\*|*"]);
        assert_eq!(list("`**x** #no [[no]]`").len(), 1);
    }

    #[test]
    fn links_show_only_their_text() {
        let want = [
            "Link [[N]]|N",
            "Link [[D/N#A#B]]|D/N \u{203a} A \u{203a} B",
            "Link [[N|al *i*]]|al *i*",
            "Emph *i*|i",
            "Link [t **b**](u.md \"x\")|t **b**",
            "Strong **b**|b",
            "Link <https://z.z>|https://z.z",
            "Link [r][ref]|r",
        ];
        let text =
            "[[N]] [[D/N#A#B]] [[N|al *i*]] [t **b**](u.md \"x\") <https://z.z> [r][ref] [no]";
        assert_eq!(list(text), want);
        assert_eq!(list("[](u) [[#H]]"), ["Link [](u)|[](u)", "Link [[#H]]|H"]);
        let e = &parse("[a](My%20Note.md#Top)", &HashMap::new())[0];
        let dest = Dest::Note { target: "My Note.md".into(), heading: Some("Top".into()) };
        assert_eq!(e.dest(), Some(dest));
    }

    #[test]
    fn images_carry_their_size() {
        let e = parse("![[p.png|200]] ![al *t*](q.png) ![[r.png]]", &HashMap::new());
        let alts: Vec<_> = e
            .iter()
            .map(|e| match &e.kind {
                Kind::Image { alt, .. } => alt.as_str(),
                k => panic!("{k:?}"),
            })
            .collect();
        assert_eq!(alts, ["200", "al t", "r.png"]);
    }

    #[test]
    fn extensions_outside_commonmark() {
        let want = [
            "Mark ==hi **b**==|hi **b**",
            "Strong **b**|b",
            "Tag #a/b|#a/b",
            "Url https://x.y/a_b_(c)|https://x.y/a_b_(c)",
            "Footnote [^1]|1",
            "Comment %%gone **x**%%|%%gone **x**%%",
            "BlockId ^id-1|^id-1",
        ];
        let text = "==hi **b**== a == b #a/b (https://x.y/a_b_(c)). [^1] %%gone **x**%% ^id-1";
        assert_eq!(list(text), want);
        let want = ["Underline <u>u</u>|u", "Break <br>|\n", "Key <kbd>K</kbd>|K", "Html <x>|<x>"];
        assert_eq!(list("<u>u</u><br><kbd>K</kbd> <x>"), want);
        assert_eq!(list("https://x.y/*a*"), ["Url https://x.y/*a|https://x.y/*a"]);
    }

    #[test]
    fn random_text_never_breaks_boundaries() {
        let pieces = [
            "**",
            "*",
            "_",
            "==",
            "`",
            "[[",
            "]]",
            "[",
            "](",
            ")",
            "$",
            "%%",
            "#t",
            "\u{17c}",
            " ",
            "a",
            "\\",
            "&amp;",
            "<u>",
            "</u>",
            "|",
            "![",
            "http://a.b",
            "~~",
            "^x",
            "[^1]",
            "<br>",
            "\u{1f980}",
        ];
        let mut rng = 99u64;
        for _ in 0..20000 {
            let mut text = String::new();
            for _ in 0..10 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                text += pieces[(rng % pieces.len() as u64) as usize];
            }
            for e in parse(&text, &HashMap::new()) {
                for p in [e.range.start, e.inner.start, e.inner.end, e.range.end] {
                    assert!(text.is_char_boundary(p), "{text:?} {e:?}");
                }
                assert!(e.range.start <= e.inner.start && e.inner.end <= e.range.end, "{text:?}");
            }
        }
    }
}
