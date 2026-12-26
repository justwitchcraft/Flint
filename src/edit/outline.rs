//! Lines without their formatting, and the headings of a note.

use super::blocks::{self, Role};
use super::doc::Doc;
use super::inline;
use super::shown::{self, Look};
use std::collections::HashMap;

/// A heading and where its line begins.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    /// Text without formatting.
    pub text: String,
    pub pos: usize,
}

/// A line of text without its formatting.
pub fn plain(text: &str) -> String {
    unformatted(text, &Default::default())
}

fn unformatted(text: &str, refs: &HashMap<String, String>) -> String {
    let elems = inline::parse(text, refs);
    let all = 0..text.len();
    let shown = shown::show(Default::default(), text, &elems, all, 0, Look::Read, |_| false);
    shown.text.trim().to_owned()
}

pub fn heading(doc: &Doc, line: &blocks::Line) -> Option<Heading> {
    let Role::Heading(level) = line.role else { return None };
    let text = unformatted(&doc.text()[line.content..line.end], &doc.model().refs);
    Some(Heading { level, text, pos: line.start })
}

pub fn headings(doc: &Doc) -> Vec<Heading> {
    doc.model().lines.iter().filter_map(|l| heading(doc, l)).collect()
}
