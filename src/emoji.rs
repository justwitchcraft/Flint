//! Emoji by their names, such as `:tada`.

use crate::fit::Query;
use emojis::{Emoji, EmojiVersion};

/// The last version that the font in `assets` has pictures for.
const NEWEST: EmojiVersion = EmojiVersion::new(14, 0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Named {
    pub sign: &'static str,
    pub name: &'static str,
    /// The short name that many services know, or an empty text.
    pub code: &'static str,
}

fn named(e: &'static Emoji) -> Named {
    Named { sign: e.as_str(), name: e.name(), code: e.shortcode().unwrap_or("") }
}

fn all() -> impl Iterator<Item = &'static Emoji> {
    emojis::iter().filter(|e| e.emoji_version() <= NEWEST)
}

/// The emoji with exactly this short name.
pub fn by_code(code: &str) -> Option<&'static str> {
    let e = emojis::get_by_shortcode(code).filter(|e| e.emoji_version() <= NEWEST)?;
    Some(e.as_str())
}

/// Emoji that fit what was typed, the best ones first. Those that were used lately come before
/// others that fit about as well.
pub fn find(typed: &str, used: &[String]) -> Vec<Named> {
    let used = |e: &Emoji| used.iter().position(|u| u == e.as_str()).unwrap_or(usize::MAX);
    let words = typed.replace('_', " ");
    let query = Query::new(&words);
    // Two letters are somewhere in most names.
    let worst = if typed.chars().count() > 2 { 200 } else { 90 };
    let mut found: Vec<(usize, usize, Named)> = Vec::new();
    for e in all() {
        let mut named = named(e);
        let fit = |text: &str| query.fit(text).map(|f| f.score).filter(|s| *s < worst);
        let exact = |c: &str| (c == typed).then_some(0);
        let code = |c| Some((exact(c).or_else(|| fit(&c.replace('_', " ")))?, c));
        let codes = e.shortcodes().filter_map(code);
        let score = match (fit(named.name), codes.min()) {
            (Some(name), Some((code, _))) if name <= code => name,
            (_, Some((score, code))) => {
                named.code = code;
                score
            }
            (Some(name), None) => name,
            (None, None) => continue,
        };
        let used = used(e);
        found.push((score + if used == usize::MAX { 12 } else { 0 }, used, named));
    }
    // Without a difference they stay in their usual order, which begins with faces.
    found.sort_by_key(|f| (f.0, f.1));
    found.into_iter().map(|f| f.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(typed: &str, used: &[&str]) -> &'static str {
        let used: Vec<String> = used.iter().map(|s| (*s).to_owned()).collect();
        find(typed, &used).first().map_or("-", |e| e.sign)
    }

    #[test]
    fn emoji_are_found_by_name_and_by_short_name() {
        assert_eq!(first("tada", &[]), "\u{1f389}");
        assert_eq!(first("popper", &[]), "\u{1f389}");
        assert_eq!(first("fire", &[]), "\u{1f525}");
        assert_eq!(first("heart", &[]), "\u{2764}\u{fe0f}");
        assert_eq!(first("+1", &[]), "\u{1f44d}");
        assert_eq!(first("check_mark", &[]), "\u{2714}\u{fe0f}");
        assert_eq!(first("poland", &[]), "\u{1f1f5}\u{1f1f1}");
        assert_eq!(first("qqq", &[]), "-");
        assert_eq!(first("party", &[]), "\u{1f973}");
        assert_eq!(first("party", &["\u{1f389}"]), "\u{1f389}", "used before");
        assert_eq!(first("", &["\u{1f525}", "\u{1f600}"]), "\u{1f525}");
        assert_eq!(by_code("tada"), Some("\u{1f389}"));
        assert_eq!(by_code("tad"), None);
    }

    #[test]
    fn everything_offered_has_a_picture() {
        let font = ttf_parser::Face::parse(include_bytes!("../assets/fonts/Twemoji.ttf"), 0);
        let font = font.unwrap();
        for e in all() {
            // Signs that are made of others are put together by the font.
            for c in e.as_str().chars().filter(|c| *c != '\u{fe0f}') {
                assert!(font.glyph_index(c).is_some(), "{} {c:?}", e.name());
            }
        }
        assert!(all().count() > 1500);
    }
}
