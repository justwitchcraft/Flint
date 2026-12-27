//! The text of a line as it is shown, its style, and how it maps to the source.

use super::inline::{Elem, Kind};
use crate::tasks::Sign;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Style of a stretch of text, as a set of flags.
pub type Style = u32;
pub const BOLD: Style = 1;
pub const ITALIC: Style = 1 << 1;
pub const STRIKE: Style = 1 << 2;
pub const UNDERLINE: Style = 1 << 3;
pub const CODE: Style = 1 << 4;
pub const MARK: Style = 1 << 5;
pub const MATH: Style = 1 << 6;
pub const LINK: Style = 1 << 7;
pub const TAG: Style = 1 << 8;
pub const SUB: Style = 1 << 9;
pub const SUP: Style = 1 << 10;
pub const KEY: Style = 1 << 11;
/// Markdown symbols and other text that should stay in the background.
pub const FAINT: Style = 1 << 12;
/// A link to a note that does not exist yet.
pub const MISSING: Style = 1 << 13;
/// Dates and signs of tasks, which begin with an icon.
pub const DATE: Style = 1 << 14;
/// Something that is late or matters most, and something for today or that matters more.
pub const LATE: Style = 1 << 15;
pub const SOON: Style = 1 << 16;
/// A date that is not a remark, but what the line says.
pub const VALUE: Style = 1 << 17;

/// A stretch of source and the stretch of shown text it became. Positions are in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
    src: usize,
    src_end: usize,
    at: usize,
    end: usize,
    /// Something else is shown, even if it happens to be just as long.
    other: bool,
}

impl Seg {
    fn linear(&self) -> bool {
        !self.other && self.src_end - self.src == self.end - self.at
    }
}

/// Converts between positions in the source line and in the shown text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map(Vec<Seg>);

impl Map {
    /// Adds the next piece: `len` bytes of source shown as `shown` bytes.
    fn push(&mut self, src: usize, len: usize, shown: usize, other: bool) {
        let at = self.0.last().map_or(0, |s| s.end);
        let new = Seg { src, src_end: src + len, at, end: at + shown, other };
        match self.0.last_mut() {
            Some(l) if l.linear() && new.linear() && l.src_end == src => {
                l.src_end = new.src_end;
                l.end = new.end;
            }
            _ => self.0.push(new),
        }
    }

    pub fn source(&self) -> Range<usize> {
        self.0.first().map_or(0, |s| s.src)..self.0.last().map_or(0, |s| s.src_end)
    }

    pub fn to_shown(&self, src: usize) -> usize {
        let i = self.0.partition_point(|s| s.src <= src);
        let Some(s) = i.checked_sub(1).map(|i| self.0[i]) else { return 0 };
        if src >= s.src_end {
            s.end
        } else if s.linear() {
            s.at + src - s.src
        } else if src == s.src {
            s.at
        } else {
            s.end
        }
    }

    /// Hidden symbols take no space, so a shown position can stand for several in the source.
    /// `after` picks the one after the hidden symbols instead of the one before them.
    pub fn to_source(&self, at: usize, after: bool) -> usize {
        let seg = if after {
            self.0.iter().rev().find(|s| s.at <= at)
        } else {
            self.0.iter().find(|s| s.end >= at)
        };
        let Some(s) = seg.or(self.0.last()) else { return 0 };
        if s.linear() {
            (s.src + at.saturating_sub(s.at)).min(s.src_end)
        } else if at <= s.at && s.end > s.at || !after {
            s.src
        } else {
            s.src_end
        }
    }
}

/// Stands for a formula. The space between the two characters is as wide as the formula.
pub const PLACE: &str = "\u{a0}\u{a0}";

/// Where a formula is within a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub range: Range<usize>,
    pub tex: String,
    /// Written with two dollar signs.
    pub display: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub text: String,
    pub map: Map,
    /// Styled stretches of `text`, in order and without gaps.
    pub runs: Vec<(Range<usize>, Style)>,
    /// Stretches that lead somewhere, with the index of their element.
    pub links: Vec<(Range<usize>, usize)>,
    /// Images on this line, as indexes of elements.
    pub images: Vec<usize>,
    pub formulas: Vec<Place>,
}

impl Shown {
    /// Shows source text as it is. `src` is its position in the line.
    pub fn plain(text: &str, src: usize, style: Style) -> Self {
        let mut s = Self::default();
        s.add(text, src, text.len(), style);
        s
    }

    /// Shows nothing for `len` bytes of source.
    pub fn hidden(src: usize, len: usize) -> Self {
        let mut s = Self::default();
        s.map.push(src, len, 0, false);
        s
    }

    /// Leaves out more of the source.
    pub fn hide(&mut self, src: usize, len: usize) {
        self.map.push(src, len, 0, false);
    }

    pub fn add(&mut self, text: &str, src: usize, len: usize, style: Style) {
        self.put(text, src, len, style, false);
    }

    /// Adds a text that stands for `len` bytes of the source.
    fn put(&mut self, text: &str, src: usize, len: usize, style: Style, other: bool) {
        self.map.push(src, len, text.len(), other);
        let start = self.text.len();
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some((r, s)) if *s == style => r.end = self.text.len(),
            _ if !text.is_empty() => self.runs.push((start..self.text.len(), style)),
            _ => {}
        }
    }
}

/// How an element looks, apart from its symbols.
pub fn style(kind: &Kind) -> Style {
    match kind {
        Kind::Strong => BOLD,
        Kind::Emph => ITALIC,
        Kind::Strike => STRIKE,
        Kind::Mark => MARK,
        Kind::Underline => UNDERLINE,
        Kind::Sub => SUB,
        Kind::Sup => SUP,
        Kind::Key => KEY,
        Kind::Code => CODE,
        Kind::Math => MATH,
        Kind::Link(_) | Kind::Url(_) => LINK,
        Kind::Footnote(_) => LINK | SUP,
        Kind::Tag(_) => TAG,
        Kind::Day { tone, .. } => DATE | tone,
        // Rules that make no sense look like a mistake.
        Kind::Rule { next: None, .. } | Kind::Sign(Sign::Rank(3)) => DATE | LATE,
        Kind::Sign(Sign::Rank(2)) => DATE | SOON,
        Kind::Rule { .. } | Kind::Sign(_) => DATE,
        Kind::Comment | Kind::BlockId | Kind::Html | Kind::Image { .. } => FAINT,
        Kind::Escape | Kind::Entity | Kind::Break => 0,
    }
}

/// How symbols are treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Look {
    /// Symbols appear next to the cursor.
    Live,
    /// Nothing but the finished text.
    Read,
    /// Every symbol stays visible.
    Source,
}

/// Adds part of a paragraph to what is already shown on the line.
///
/// `text` is the whole paragraph with its lines joined, `part` the line to show, and `src` where
/// that part starts in its source line. `open` tells whether the cursor is at an element.
pub fn show(
    mut out: Shown,
    text: &str,
    elems: &[Elem],
    part: Range<usize>,
    src: usize,
    look: Look,
    open: impl Fn(&Elem) -> bool,
) -> Shown {
    let near: Vec<(usize, &Elem, bool)> = elems
        .iter()
        .enumerate()
        .filter(|(_, e)| e.range.start < part.end && e.range.end > part.start)
        .map(|(i, e)| (i, e, look == Look::Source || look == Look::Live && open(e)))
        .collect();
    let mut cuts = vec![part.start, part.end];
    for (_, e, _) in &near {
        cuts.extend([e.range.start, e.inner.start, e.inner.end, e.range.end]);
    }
    cuts.retain(|c| part.start <= *c && *c <= part.end);
    cuts.sort_unstable();
    cuts.dedup();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (mut flags, mut hidden, mut link) = (0, false, None);
        let mut replaced: Option<&str> = None;
        let mut formula = None;
        for (i, e, open) in near.iter().filter(|n| n.1.range.contains(&a)) {
            let read_only = matches!(e.kind, Kind::Comment | Kind::BlockId);
            if matches!(e.kind, Kind::Image { .. }) {
                if look != Look::Source && a == e.range.start.max(part.start) {
                    out.images.push(*i);
                }
                hidden |= !open;
            } else if !e.inner.contains(&a) {
                hidden |= !open;
                flags |= FAINT;
                continue;
            } else if read_only && look == Look::Read {
                hidden = true;
            } else if let Some(s) = e.shown.as_deref().filter(|_| !open) {
                // A piece inside a replaced element shows nothing of its own.
                let math = e.kind == Kind::Math;
                let first = if math { e.inner.start } else { e.inner.start.max(part.start) };
                replaced = Some(if a == first { s } else { "" });
                formula = (math && a == first).then_some(*e);
            }
            flags |= style(&e.kind);
            if e.dest().is_some() {
                link = Some(*i);
            }
        }
        let at = out.text.len();
        let source = src + a - part.start;
        match (hidden, replaced) {
            (true, _) => out.map.push(source, b - a, 0, false),
            (_, Some(s)) => out.put(s, source, b - a, flags, true),
            _ => out.add(&text[a..b], source, b - a, flags),
        }
        if let Some(e) = formula.filter(|_| out.text.len() > at) {
            out.formulas.push(Place {
                range: at..out.text.len(),
                tex: text[e.inner.clone()].to_owned(),
                display: text[e.range.clone()].starts_with("$$"),
            });
        }
        if let Some(i) = link.filter(|_| out.text.len() > at) {
            match out.links.last_mut() {
                Some((r, last)) if *last == i && r.end == at => r.end = out.text.len(),
                _ => out.links.push((at..out.text.len(), i)),
            }
        }
    }
    if part.is_empty() {
        out.map.push(src, 0, 0, false);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::inline::parse;
    use super::*;
    use std::collections::HashMap;

    /// Shows a paragraph with the cursor at `cursor`.
    fn line(text: &str, cursor: Option<usize>, look: Look) -> Shown {
        let elems = parse(text, &HashMap::new());
        let open = |e: &Elem| cursor.is_some_and(|c| e.range.start <= c && c <= e.range.end);
        show(Shown::default(), text, &elems, 0..text.len(), 0, look, open)
    }

    #[test]
    fn symbols_hide_away_from_the_cursor() {
        let text = "a **b *c*** [[N#H|d]] `e` f\\*";
        assert_eq!(line(text, None, Look::Live).text, "a b c d e f*");
        assert_eq!(line(text, Some(3), Look::Live).text, "a **b c** d e f*");
        assert_eq!(line(text, Some(7), Look::Live).text, "a **b *c*** d e f*");
        assert_eq!(line(text, Some(13), Look::Read).text, "a b c d e f*");
        assert_eq!(line(text, None, Look::Source).text, text);
    }

    #[test]
    fn positions_map_both_ways() {
        let s = line("a **b** c", None, Look::Live);
        assert_eq!([0, 2, 3, 4, 5, 6, 7, 9].map(|p| s.map.to_shown(p)), [0, 2, 2, 2, 3, 3, 3, 5]);
        assert_eq!((s.map.to_source(2, false), s.map.to_source(2, true)), (2, 4));
        assert_eq!((s.map.to_source(3, false), s.map.to_source(3, true)), (5, 7));
        // At the end of a line, hidden closing symbols belong before the cursor.
        let s = line("**b**", None, Look::Live);
        assert_eq!((s.map.to_source(0, false), s.map.to_source(1, true)), (0, 5));
        let s = line("x &amp; y", None, Look::Live);
        assert_eq!(s.text, "x & y");
        assert_eq!((s.map.to_source(2, true), s.map.to_source(3, true)), (2, 7));
        assert_eq!([2, 4, 7].map(|p| s.map.to_shown(p)), [2, 3, 3]);
    }

    #[test]
    fn replaced_text_links_and_images() {
        let s = line("[[A#B]] ![[p.png]] #t <br>x", None, Look::Live);
        assert_eq!(s.text, "A \u{203a} B  #t \nx");
        assert_eq!(
            s.links.iter().map(|l| &s.text[l.0.clone()]).collect::<Vec<_>>(),
            ["A \u{203a} B", "#t"]
        );
        assert_eq!(s.images.len(), 1);
        let s = line("%%x%% y ^id", None, Look::Read);
        assert_eq!(s.text, " y ");
    }

    #[test]
    fn elements_continue_over_lines() {
        // Two source lines, `**one` and `two** x`, joined by a space.
        let text = "**one two** x";
        let elems = parse(text, &HashMap::new());
        let part = |r, src| show(Shown::default(), text, &elems, r, src, Look::Live, |_| false);
        let (a, b) = (part(0..5, 0), part(6..13, 4));
        assert_eq!((a.text.as_str(), a.runs[0].1), ("one", BOLD));
        assert_eq!((b.text.as_str(), b.runs[0].1), ("two x", BOLD));
        assert_eq!((b.map.source(), b.map.to_shown(4), b.map.to_shown(11)), (4..11, 0, 5));
    }

    #[test]
    fn every_position_survives_a_round_trip() {
        let text = "**b** _i_ `c` [t](u) [[N#H]] ==m== \\* &lt; <u>u</u> $x$ [^1] \u{17c} #t";
        for look in [Look::Live, Look::Read, Look::Source] {
            let s = line(text, None, look);
            for p in 0..=s.text.len() {
                for after in [true, false] {
                    let src = s.map.to_source(p, after);
                    assert!(src <= text.len());
                    // Replaced text snaps to one of its ends, everything else is exact.
                    if s.text.is_char_boundary(p) && !s.text[..p].ends_with([' ', '\u{203a}']) {
                        assert!(text.is_char_boundary(src));
                    }
                }
            }
            assert_eq!(s.runs.last().map_or(0, |r| r.0.end), s.text.len());
        }
    }
}
