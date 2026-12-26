//! The live editor: Markdown that looks finished while it is being written.

pub mod blocks;
pub mod doc;
mod embed;
pub mod inline;
mod input;
pub mod layout;
pub mod ops;
pub mod outline;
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
    layout::{Env, brief, sign_icon},
    outline::{Heading, headings, plain},
    paint::{callout_icon, capitalize, checkbox},
    results::Answer,
    shown::Look,
    view::{Asked, Output, Place, View, side},
};

#[cfg(test)]
mod tests;
