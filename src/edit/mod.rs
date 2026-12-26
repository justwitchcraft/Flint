//! The live editor: Markdown that looks finished while it is being written.

pub mod blocks;
pub mod doc;
pub mod inline;
mod input;
pub mod layout;
pub mod ops;
mod paint;
pub mod shown;
pub mod table;
mod view;

#[allow(unused_imports)] // Until the interface uses the editor.
pub use {
    doc::Doc,
    input::Go,
    layout::Env,
    shown::Look,
    view::{Output, View},
};

#[cfg(test)]
mod tests;
