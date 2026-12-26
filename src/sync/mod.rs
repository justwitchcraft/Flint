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

pub use cli::{connect, disconnect, like_a_key, serve, sync};
#[cfg(test)]
pub use key::Key;
pub use link::Link;
pub use wire::PORT;
