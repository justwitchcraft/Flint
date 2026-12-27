//! The parts of the editor that know Markdown, but not how it is drawn.

#[path = "../../../src/edit/blocks.rs"]
pub mod blocks;
#[path = "../../../src/edit/doc.rs"]
pub mod doc;
#[path = "../../../src/edit/inline.rs"]
pub mod inline;
#[path = "../../../src/edit/ops.rs"]
pub mod ops;
#[path = "../../../src/edit/outline.rs"]
pub mod outline;
#[path = "../../../src/edit/shown.rs"]
pub mod shown;
#[path = "../../../src/edit/table.rs"]
pub mod table;

pub use doc::Doc;
