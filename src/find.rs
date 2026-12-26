//! Finds text. Case does not matter unless asked for, and neither do accents unless the query
//! has some: `zolty` finds `żółty`, but `żółty` does not find `zolty`.

use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// More matches than this in one note are of no use to anyone.
const MOST: usize = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Plain { query: Vec<char>, case: bool, accents: bool, word: bool },
    Regex(Regex),
}

/// The letter without its accent.
fn bare(c: char) -> char {
    if c.is_ascii() {
        return c;
    }
    const TABLE: &[(&str, char)] = &[
        (
            "\u{e0}\u{e1}\u{e2}\u{e3}\u{e4}\u{e5}\u{101}\u{103}\u{105}\u{1ce}\u{1ea1}\u{1ea3}\u{1ea5}\u{1ea7}\u{1ea9}\u{1eab}\u{1ead}\u{1eaf}\u{1eb1}\u{1eb3}\u{1eb5}\u{1eb7}",
            'a',
        ),
        ("\u{e7}\u{107}\u{109}\u{10b}\u{10d}", 'c'),
        ("\u{10f}\u{111}\u{f0}", 'd'),
        (
            "\u{e8}\u{e9}\u{ea}\u{eb}\u{113}\u{115}\u{117}\u{119}\u{11b}\u{1eb9}\u{1ebb}\u{1ebd}\u{1ebf}\u{1ec1}\u{1ec3}\u{1ec5}\u{1ec7}",
            'e',
        ),
        ("\u{11d}\u{11f}\u{121}\u{123}", 'g'),
        ("\u{125}\u{127}", 'h'),
        ("\u{ec}\u{ed}\u{ee}\u{ef}\u{129}\u{12b}\u{12d}\u{12f}\u{131}\u{1ec9}\u{1ecb}", 'i'),
        ("\u{135}", 'j'),
        ("\u{137}", 'k'),
        ("\u{13a}\u{13c}\u{13e}\u{140}\u{142}", 'l'),
        ("\u{f1}\u{144}\u{146}\u{148}", 'n'),
        (
            "\u{f2}\u{f3}\u{f4}\u{f5}\u{f6}\u{f8}\u{14d}\u{14f}\u{151}\u{1a1}\u{1ecd}\u{1ecf}\u{1ed1}\u{1ed3}\u{1ed5}\u{1ed7}\u{1ed9}\u{1edb}\u{1edd}\u{1edf}\u{1ee1}\u{1ee3}",
            'o',
        ),
        ("\u{155}\u{157}\u{159}", 'r'),
        ("\u{15b}\u{15d}\u{15f}\u{161}\u{219}", 's'),
        ("\u{163}\u{165}\u{167}\u{21b}", 't'),
        (
            "\u{f9}\u{fa}\u{fb}\u{fc}\u{169}\u{16b}\u{16d}\u{16f}\u{171}\u{173}\u{1b0}\u{1ee5}\u{1ee7}\u{1ee9}\u{1eeb}\u{1eed}\u{1eef}\u{1ef1}",
            'u',
        ),
        ("\u{175}", 'w'),
        ("\u{fd}\u{ff}\u{177}\u{1ef3}\u{1ef5}\u{1ef7}\u{1ef9}", 'y'),
        ("\u{17a}\u{17c}\u{17e}", 'z'),
    ];
    if !('\u{c0}'..='\u{1eff}').contains(&c) {
        return c;
    }
    TABLE.iter().find(|(from, _)| from.contains(c)).map_or(c, |t| t.1)
}

fn lower(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

/// Lowercase and without accents, to compare names loosely.
pub fn fold(s: &str) -> String {
    s.chars().map(|c| bare(lower(c))).collect()
}

fn letter(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Whether nothing around the range belongs to the same word.
fn whole(text: &str, r: &Range<usize>) -> bool {
    let (first, last) = (text[r.clone()].chars().next(), text[r.clone()].chars().next_back());
    let (before, after) = (text[..r.start].chars().next_back(), text[r.end..].chars().next());
    !(letter(before) && letter(first)) && !(letter(after) && letter(last))
}

impl Pattern {
    /// `None` if there is nothing to look for, an error if a regular expression is not complete.
    pub fn new(query: &str, o: Options) -> Result<Option<Self>, String> {
        if query.is_empty() {
            return Ok(None);
        }
        if o.regex {
            let query = if o.word { format!(r"\b(?:{query})\b") } else { query.to_owned() };
            let built =
                RegexBuilder::new(&query).case_insensitive(!o.case).multi_line(true).build();
            return built.map(|r| Some(Self::Regex(r))).map_err(|e| {
                let text = e.to_string();
                text.lines().last().unwrap_or("").trim_start_matches("error: ").to_owned()
            });
        }
        let accents = query.chars().any(|c| bare(lower(c)) != lower(c));
        let mut query: Vec<char> = query.chars().collect();
        if !o.case {
            query.iter_mut().for_each(|c| *c = lower(*c));
        }
        Ok(Some(Self::Plain { query, case: o.case, accents, word: o.word }))
    }

    /// A pattern for text that is meant literally.
    #[allow(dead_code)] // For searching in all notes.
    pub fn text(query: &str) -> Option<Self> {
        Self::new(query, Options::default()).ok().flatten()
    }

    /// The first match at or after `from`.
    pub fn next(&self, text: &str, from: usize) -> Option<Range<usize>> {
        let (query, case, accents, word) = match self {
            // Empty matches would not show anything.
            Self::Regex(r) => {
                let mut at = from;
                while let Some(m) = r.find_at(text, at) {
                    if !m.is_empty() {
                        return Some(m.range());
                    }
                    at = m.end() + text[m.end()..].chars().next()?.len_utf8();
                }
                return None;
            }
            Self::Plain { query, case, accents, word } => (query, *case, *accents, *word),
        };
        let norm = |c: char| {
            let c = if case { c } else { lower(c) };
            // An accent that is typed counts, all others do not.
            if accents {
                c
            } else if case && c.is_uppercase() {
                bare(lower(c)).to_ascii_uppercase()
            } else {
                bare(c)
            }
        };
        let first = query[0];
        let bytes = text.as_bytes();
        let mut at = from;
        while at < bytes.len() {
            // Most text is plain letters that can be ruled out one byte at a time.
            let b = bytes[at];
            if b.is_ascii() {
                let c = if case { b as char } else { b.to_ascii_lowercase() as char };
                if c != first {
                    at += 1;
                    continue;
                }
            }
            let mut rest = text[at..].chars();
            let fits = query.iter().all(|q| rest.next().is_some_and(|c| norm(c) == *q));
            if fits {
                let found = at..text.len() - rest.as_str().len();
                if !word || whole(text, &found) {
                    return Some(found);
                }
            }
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
        None
    }

    #[allow(dead_code)] // For searching in all notes.
    pub fn is_match(&self, text: &str) -> bool {
        self.next(text, 0).is_some()
    }

    pub fn all(&self, text: &str) -> Vec<Range<usize>> {
        if let Self::Regex(r) = self {
            // Searching on in the same text keeps anchors and word boundaries right.
            let found = r.find_iter(text).map(|m| m.range()).filter(|m| !m.is_empty());
            return found.take(MOST).collect();
        }
        let mut out: Vec<Range<usize>> = Vec::new();
        while let Some(m) = self.next(text, out.last().map_or(0, |m| m.end)) {
            out.push(m);
            if out.len() == MOST {
                break;
            }
        }
        out
    }

    /// What to put in place of a match. In regular expressions `$1` stands for a group.
    pub fn replacement(&self, text: &str, found: &Range<usize>, with: &str) -> String {
        let Self::Regex(r) = self else { return with.to_owned() };
        let mut out = String::new();
        let with = with.replace("\\n", "\n").replace("\\t", "\t");
        if let Some(c) = r
            .captures_at(text, found.start)
            .filter(|c| c.get(0).is_some_and(|m| m.range() == *found))
        {
            c.expand(&with, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(query: &str, text: &str, o: Options) -> Vec<String> {
        let p = Pattern::new(query, o).unwrap().unwrap();
        p.all(text).into_iter().map(|r| text[r].to_owned()).collect()
    }

    const ANY: Options = Options { case: false, word: false, regex: false };

    #[test]
    fn accents_count_only_when_they_are_typed() {
        let text = "\u{17b}\u{f3}\u{142}ty zolty ZOLTY \u{17c}\u{f3}\u{142}ta";
        assert_eq!(all("zolt", text, ANY).len(), 4);
        assert_eq!(all("\u{17c}\u{f3}\u{142}t", text, ANY).len(), 2);
        assert_eq!(all("Zolty", text, Options { case: true, ..ANY }), ["\u{17b}\u{f3}\u{142}ty"]);
        assert_eq!(all("\u{141}\u{f3}d\u{17a}", "\u{142}\u{f3}d\u{17a} lodz", ANY).len(), 1);
        assert_eq!(fold("\u{17b}\u{f3}\u{142}\u{107} \u{1ec6}"), "zolc e");
    }

    #[test]
    fn whole_words_and_case() {
        let word = Options { word: true, ..ANY };
        assert_eq!(all("cat", "cat concat cats Cat, _cat", word), ["cat", "Cat"]);
        assert_eq!(all("(x)", "f(x) (x)", word).len(), 2, "symbols have no word around them");
        assert_eq!(all("Cat", "cat Cat", Options { case: true, ..ANY }), ["Cat"]);
        assert_eq!(all("aa", "aaaa", ANY).len(), 2, "matches do not overlap");
    }

    #[test]
    fn regular_expressions_replace_with_groups() {
        let o = Options { regex: true, ..ANY };
        let p = Pattern::new(r"^(\w+)-(\d+)$", o).unwrap().unwrap();
        let text = "ab-12\nx ab-1\ncd-3";
        let found = p.all(text);
        assert_eq!(found, [0..5, 13..17]);
        assert_eq!(p.replacement(text, &found[1], r"$2\n${1}"), "3\ncd");
        assert!(Pattern::new("(", o).is_err());
        assert!(all("x*", "aaa", o).is_empty());
        assert_eq!(all("a.c", "a.c abc", ANY), ["a.c"], "symbols are literal without the option");
    }

    #[test]
    fn agrees_with_a_simple_search() {
        let mut rng = crate::buffer::tests::Rng(7);
        let letters: Vec<char> = "abAB \u{105}\u{104}z\u{17c}\n\u{1f600}".chars().collect();
        let mut word =
            |n: usize| -> String { (0..n).map(|_| letters[rng.below(letters.len())]).collect() };
        for i in 0..400 {
            let (text, query) = (word(40), word(1 + i % 3));
            let p = Pattern::text(&query).unwrap();
            let plain = |s: &str| -> Vec<char> { s.chars().map(lower).collect() };
            let folded = |s: &str| -> Vec<char> { fold(s).chars().collect() };
            let exact = plain(&query) != folded(&query);
            let (t, q) =
                if exact { (plain(&text), plain(&query)) } else { (folded(&text), folded(&query)) };
            let want = t.windows(q.len()).position(|w| w == q);
            let got = p.next(&text, 0).map(|r| text[..r.start].chars().count());
            assert_eq!(got, want, "{query:?} in {text:?}");
        }
    }
}
