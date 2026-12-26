//! The live editor: Markdown that looks finished while it is being written.

pub mod blocks;
pub mod doc;
mod embed;
pub mod inline;
mod input;
pub mod layout;
pub mod ops;
mod paint;
pub mod picture;
mod results;
pub mod shown;
pub mod table;
pub mod typos;
mod view;

pub use {
    doc::Doc,
    embed::{Inner, block, file_kind, part, shown_part},
    layout::{Env, brief, mix, sign_icon},
    paint::{callout_icon, capitalize, checkbox},
    results::Answer,
    shown::Look,
    view::{Asked, Output, Place, View, side},
};

use blocks::Role;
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

fn heading(doc: &Doc, line: &blocks::Line) -> Option<Heading> {
    let Role::Heading(level) = line.role else { return None };
    let text = unformatted(&doc.text()[line.content..line.end], &doc.model().refs);
    Some(Heading { level, text, pos: line.start })
}

pub fn headings(doc: &Doc) -> Vec<Heading> {
    doc.model().lines.iter().filter_map(|l| heading(doc, l)).collect()
}

#[cfg(test)]
mod tests;
