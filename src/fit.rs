//! Judges how well a name fits what was typed, wherever something is chosen by its name.
//!
//! Every word of the query has to be found, in any order: at the start of a word, somewhere in
//! one, as first letters (`gp` finds "Garden plan") or with a single typing mistake.

use crate::find::{bare, fold, lower};
use std::ops::Range;

/// From this score on, a fit is a guess.
pub const GUESS: usize = 1000;

pub struct Query {
    words: Vec<Vec<char>>,
    /// All of it, as names often contain several words the way they were typed.
    phrase: Vec<char>,
    /// Accents only matter if some were typed.
    accents: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    /// Lower is better.
    pub score: usize,
    /// The parts that made the text fit.
    pub marks: Vec<Range<usize>>,
}

fn one(r: Range<usize>) -> Vec<Range<usize>> {
    std::iter::once(r).collect()
}

/// Letters of a text and where words start.
struct Letters {
    letters: Vec<char>,
    starts: Vec<bool>,
}

impl Letters {
    fn new(text: &str, accents: bool) -> Self {
        let mut before = ' ';
        let start = |c: char| {
            let new = c.is_alphanumeric()
                && (!before.is_alphanumeric()
                    || before.is_lowercase() && c.is_uppercase()
                    || before.is_ascii_digit() != c.is_ascii_digit());
            before = c;
            new
        };
        let starts = text.chars().map(start).collect();
        let letters = text.chars().map(if accents { lower } else { bare }).collect();
        Self { letters, starts }
    }

    /// Finds a word. Returns a score and which letters it covers.
    fn find(&self, word: &[char]) -> Option<(usize, Vec<Range<usize>>)> {
        let (text, n) = (&self.letters[..], word.len());
        let mut inside = None;
        for (i, start) in self.starts.iter().enumerate() {
            if text[i..].starts_with(word) {
                if *start {
                    return Some((if i == 0 { 0 } else { 20 }, one(i..i + n)));
                }
                inside.get_or_insert(i);
            }
        }
        if let Some(i) = inside {
            return Some((100, one(i..i + n)));
        }
        if n >= 2
            && let Some(parts) = self.initials(word)
        {
            return Some((GUESS + parts.len(), parts));
        }
        if n < 4 {
            return None;
        }
        let starts = || self.starts.iter().enumerate().filter(|s| *s.1).map(|s| s.0);
        if let Some(r) = starts().find_map(|i| Some(i..i + nearly(word, &text[i..])?)) {
            return Some((GUESS + 50, one(r)));
        }
        starts().find_map(|i| Some((GUESS + 100, self.scattered(word, i)?)))
    }

    /// The query as pieces that each begin where a word does.
    fn initials(&self, word: &[char]) -> Option<Vec<Range<usize>>> {
        let (text, n) = (&self.letters[..], word.len());
        // Most texts do not even have the letters.
        let mut rest = text.iter();
        if !word.iter().all(|c| rest.any(|x| x == c)) {
            return None;
        }
        // fits[i][k]: the letters from `i` on can be found if the first of them is at `k`.
        let mut fits = vec![vec![false; text.len() + 1]; n];
        for i in (0..n).rev() {
            let mut later = false;
            for k in (0..text.len()).rev() {
                let next = i + 1 == n || fits[i + 1][k + 1] || later;
                fits[i][k] = text[k] == word[i] && next;
                later |= i + 1 < n && self.starts[k] && fits[i + 1][k];
            }
        }
        let mut parts: Vec<Range<usize>> = Vec::new();
        for fits in fits {
            match parts.last_mut() {
                Some(r) if fits[r.end] => r.end += 1,
                last => {
                    let from = last.map_or(0, |r| r.end);
                    let k = (from..text.len()).find(|k| self.starts[*k] && fits[*k])?;
                    parts.push(k..k + 1);
                }
            }
        }
        Some(parts)
    }

    /// The query with letters left out of a single word.
    fn scattered(&self, word: &[char], from: usize) -> Option<Vec<Range<usize>>> {
        let mut parts: Vec<Range<usize>> = Vec::new();
        let mut k = from;
        for (i, c) in word.iter().enumerate() {
            while self.letters.get(k)? != c {
                if i == 0 || !self.letters[k].is_alphanumeric() {
                    return None;
                }
                k += 1;
            }
            match parts.last_mut() {
                Some(r) if r.end == k => r.end += 1,
                _ => parts.push(k..k + 1),
            }
            k += 1;
        }
        Some(parts)
    }
}

/// How many letters at the start of a text a word stands for if it has one typing mistake.
fn nearly(word: &[char], text: &[char]) -> Option<usize> {
    let same = word.iter().zip(text).take_while(|(a, b)| a == b).count();
    if same == 0 {
        return None;
    }
    let (w, t) = (&word[same..], &text[same..]);
    let fits = |a: usize, b: usize| {
        // Compares what is left without the first letters of each.
        matches!((w.get(a..), t.get(b..)), (Some(w), Some(t)) if t.starts_with(w))
    };
    let swapped = w.len() > 1 && t.len() > 1 && w[0] == t[1] && w[1] == t[0];
    if fits(1, 1) || swapped && fits(2, 2) {
        Some(word.len())
    } else if fits(0, 1) {
        Some(word.len() + 1)
    } else if fits(1, 0) {
        Some(word.len() - 1)
    } else {
        None
    }
}

impl Query {
    pub fn new(typed: &str) -> Self {
        let accents = fold(typed) != typed.chars().map(lower).collect::<String>();
        let letters = |s: &str| s.chars().map(lower).collect::<Vec<char>>();
        let words: Vec<_> = typed.split(|c: char| c.is_whitespace() || c == '/').collect();
        let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).map(letters).collect();
        Self { words, phrase: letters(typed.trim()), accents }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `None` if the text does not fit. Everything fits an empty query.
    pub fn fit(&self, text: &str) -> Option<Fit> {
        if self.is_empty() {
            return Some(Fit::default());
        }
        let letters = Letters::new(text, self.accents);
        let whole = letters.find(&self.phrase).filter(|f| self.words.len() == 1 || f.0 < GUESS);
        let (score, mut parts) = match whole {
            Some(found) => found,
            None => {
                let mut all = (10, Vec::new());
                for word in &self.words {
                    let (score, parts) = letters.find(word)?;
                    all.0 += score;
                    all.1.extend(parts);
                }
                all
            }
        };
        parts.sort_by_key(|r| r.start);
        let covered: usize = parts.iter().map(|r| r.len()).sum();
        // Of texts that fit equally well, the one with less around it is better.
        let score = score + letters.letters.len().saturating_sub(covered).min(90) / 3;
        let bytes: Vec<usize> = text.char_indices().map(|c| c.0).chain([text.len()]).collect();
        let mut marks: Vec<Range<usize>> = Vec::new();
        for r in parts {
            let r = bytes[r.start]..bytes[r.end.min(bytes.len() - 1)];
            match marks.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => marks.push(r),
            }
        }
        Some(Fit { score, marks })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(query: &str, text: &str) -> Option<usize> {
        Query::new(query).fit(text).map(|f| f.score)
    }

    fn marked(query: &str, text: &str) -> String {
        let Some(fit) = Query::new(query).fit(text) else { return "-".to_owned() };
        let mut out = text.to_owned();
        for r in fit.marks.iter().rev() {
            out.insert(r.end, ']');
            out.insert(r.start, '[');
        }
        out
    }

    #[test]
    fn words_are_found_in_any_order() {
        assert_eq!(marked("gard", "Garden plan"), "[Gard]en plan");
        assert_eq!(marked("plan gard", "Garden plan"), "[Gard]en [plan]");
        assert_eq!(marked("proj/gard", "Projects/Garden plan"), "[Proj]ects/[Gard]en plan");
        assert_eq!(marked("den", "Garden plan"), "Gar[den] plan");
        assert_eq!(marked("plan soup", "Garden plan"), "-");
        assert_eq!(marked("", "Garden plan"), "Garden plan");
    }

    #[test]
    fn letters_can_be_left_out_and_mistyped() {
        assert_eq!(marked("gp", "Garden plan"), "[G]arden [p]lan");
        assert_eq!(marked("gaplan", "Garden plan"), "[Ga]rden [plan]");
        assert_eq!(marked("op", "MyOpenPage"), "My[Op]enPage");
        assert_eq!(marked("mop", "MyOpenPage"), "[M]y[Op]enPage");
        assert_eq!(marked("gardne", "Garden plan"), "[Garden] plan");
        assert_eq!(marked("gaden", "Garden plan"), "[Garden] plan");
        assert_eq!(marked("gardden", "Garden plan"), "[Garden] plan");
        assert_eq!(marked("gorden", "Garden plan"), "[Garden] plan");
        assert_eq!(marked("mrkdwn", "Markdown tour"), "[M]a[rkd]o[wn] tour");
        for (query, text) in [("gx", "Garden plan"), ("goat", "Garden plan"), ("rdn", "Garden")] {
            assert_eq!(marked(query, text), "-", "{query}");
        }
    }

    #[test]
    fn accents_matter_only_if_typed() {
        assert_eq!(
            marked("zolty", "Lista \u{17b}\u{f3}\u{142}ty"),
            "Lista [\u{17b}\u{f3}\u{142}ty]"
        );
        assert_eq!(marked("\u{17c}\u{f3}\u{142}ty", "Lista zolty"), "-");
    }

    #[test]
    fn better_fits_come_first() {
        let order = ["Garden", "Garden plan", "Garden planning notes", "My garden", "Avantgarden"];
        let scores: Vec<_> = order.iter().map(|t| score("garden", t).unwrap()).collect();
        assert!(scores.is_sorted_by(|a, b| a < b), "{scores:?}");
        assert!(scores[4] < GUESS);
        assert!(score("gardne", "Garden").unwrap() >= GUESS);
        assert!(score("garden plan", "Garden plan") < score("plan garden", "Garden plan"));
    }
}
