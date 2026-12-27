//! Keeps a folder the same on several devices, with a server of one's own in between.

mod base;
mod cli;
mod client;
mod key;
mod link;
mod plan;
mod run;
mod server;
mod shelf;
#[cfg(test)]
mod tests;
mod wire;

pub use cli::{connect, disconnect, explained, like_a_key, own_place, serve, sync};
#[allow(unused_imports)] // Only a phone has to say what it is called.
pub use client::NAME;
pub use client::{News, Question, Reply, try_link};
#[cfg(test)]
pub use key::Key;
pub use link::Link;
pub use run::{State, Status, Syncing};
pub use server::{Server, own_key};
pub use wire::PORT;
