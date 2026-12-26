//! Small things that are needed everywhere, with or without a window.

use std::hash::{DefaultHasher, Hash, Hasher};

/// A hash for keys that never leave memory.
pub fn mix(x: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// A number of things in words.
pub fn many(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
