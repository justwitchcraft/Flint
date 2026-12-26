//! How often a task comes back, in the words of the Tasks plugin for Obsidian, such as
//! `every 2 weeks on Friday`.

use chrono::{Datelike, Days, Month, Months, NaiveDate, Weekday};

/// How many days are looked through for the next time.
const FAR: usize = 40_000;

/// Days of a month.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    /// A date. Negative ones count from the end of the month.
    Date(i32),
    /// Such a day of the week, for example the second one in the month. Negative numbers count
    /// from the end, and 0 stands for all of them.
    Nth(i32, Weekday),
}

#[derive(Clone, Debug, PartialEq)]
enum Every {
    Day,
    /// From Monday to Friday.
    Workday,
    /// On these days, or on the same one.
    Week(Vec<Weekday>),
    /// On these days, or on the same date.
    Month(Vec<On>),
    /// In these months, or in the same one.
    Year(Vec<u32>, Vec<On>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    every: Every,
    /// Only every so many days, weeks, months or years.
    n: u32,
    /// Counts from the day it is done.
    pub when_done: bool,
}

/// Rules that are offered to choose from.
pub const COMMON: [&str; 6] =
    ["every day", "every weekday", "every week", "every 2 weeks", "every month", "every year"];

fn weekday(word: &str) -> Option<Weekday> {
    word.strip_suffix('s').and_then(|w| w.parse().ok()).or_else(|| word.parse().ok())
}

fn month(word: &str) -> Option<u32> {
    word.parse::<Month>().ok().map(|m| m.number_from_month())
}

/// Reads a number such as `2nd`.
fn ordinal(word: &str) -> Option<i32> {
    let digits = word.trim_end_matches(char::is_alphabetic);
    let end = &word[digits.len()..];
    let n = digits.parse().ok().filter(|n| (1..=31).contains(n))?;
    ["", "st", "nd", "rd", "th"].contains(&end).then_some(n)
}

/// Reads days of a month: `1st and 24th`, `last`, `2nd last Friday`.
fn dates(words: &[&str]) -> Option<Vec<On>> {
    let mut out = Vec::new();
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        if let Some(day) = weekday(word) {
            out.push(On::Nth(0, day));
            continue;
        }
        let n = if *word == "last" {
            -1
        } else {
            let n = ordinal(word)?;
            if words.next_if(|w| **w == "last").is_some() { -n } else { n }
        };
        match words.peek().and_then(|w| weekday(w)) {
            Some(_) if n.abs() > 5 => return None,
            Some(day) => {
                words.next();
                out.push(On::Nth(n, day));
            }
            None => out.push(On::Date(n)),
        }
    }
    (!out.is_empty()).then_some(out)
}

impl Rule {
    /// Reads a rule. All of its words have to make sense.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.to_lowercase();
        // These lead on to something that is missing.
        if text.ends_with(" the") || text.ends_with(" and") {
            return None;
        }
        let words: Vec<&str> = text
            .split([' ', ','])
            .filter(|w| !w.is_empty() && !matches!(*w, "and" | "the"))
            .collect();
        let (words, when_done) = match words.as_slice() {
            [first @ .., "when", "done"] => (first, true),
            all => (all, false),
        };
        let ["every", first, ..] = words else { return None };
        let n = if *first == "other" { Some(2) } else { first.parse::<u32>().ok() };
        let words = &words[if n.is_some() { 2 } else { 1 }..];
        let n = n.unwrap_or(1);
        if n == 0 {
            return None;
        }
        let days = |words: &[&str]| words.iter().map(|w| weekday(w)).collect::<Option<Vec<_>>>();
        let every = match words {
            ["day" | "days"] => Every::Day,
            ["weekday" | "weekdays"] if n == 1 => Every::Workday,
            ["week" | "weeks"] => Every::Week(Vec::new()),
            ["week" | "weeks", "on", on @ ..] if !on.is_empty() => Every::Week(days(on)?),
            ["month" | "months"] => Every::Month(Vec::new()),
            ["month" | "months", "on", on @ ..] => Every::Month(dates(on)?),
            ["year" | "years"] => Every::Year(Vec::new(), Vec::new()),
            [] => return None,
            names => {
                let count = names.iter().take_while(|w| month(w).is_some()).count();
                let of = names[..count].iter().filter_map(|w| month(w)).collect();
                match &names[count..] {
                    all if count == 0 => Every::Week(days(all)?),
                    [] => Every::Year(of, Vec::new()),
                    ["on", on @ ..] => Every::Year(of, dates(on)?),
                    _ => return None,
                }
            }
        };
        Some(Self { every, n, when_done })
    }

    /// Whether it falls on a day if it begins on another one.
    fn fits(&self, start: NaiveDate, day: NaiveDate) -> bool {
        let n = i64::from(self.n);
        let in_turn = |since: i64| since % n == 0;
        match &self.every {
            Every::Day => in_turn((day - start).num_days()),
            Every::Workday => day.weekday().number_from_monday() < 6,
            Every::Week(on) => {
                let fits = match on.is_empty() {
                    true => day.weekday() == start.weekday(),
                    false => on.contains(&day.weekday()),
                };
                let monday =
                    |d: NaiveDate| d - Days::new(d.weekday().num_days_from_monday().into());
                fits && in_turn((monday(day) - monday(start)).num_days() / 7)
            }
            Every::Month(on) => {
                let count = |d: NaiveDate| i64::from(d.year()) * 12 + i64::from(d.month0());
                on_date(on, start, day) && in_turn(count(day) - count(start))
            }
            Every::Year(of, on) => {
                let fits = match of.is_empty() {
                    true => day.month() == start.month(),
                    false => of.contains(&day.month()),
                };
                fits && on_date(on, start, day) && in_turn((day.year() - start.year()).into())
            }
        }
    }

    /// The first time after a day.
    pub fn next(&self, start: NaiveDate, after: NaiveDate) -> Option<NaiveDate> {
        start.max(after).iter_days().skip(1).take(FAR).find(|d| self.fits(start, *d))
    }

    /// The first time for a task that has no date yet.
    pub fn first(&self, today: NaiveDate) -> Option<NaiveDate> {
        today.iter_days().take(FAR).find(|d| self.fits(today, *d))
    }
}

fn on_date(on: &[On], start: NaiveDate, day: NaiveDate) -> bool {
    let first = day - Days::new(day.day0().into());
    let end = first.checked_add_months(Months::new(1)).map_or(31, |d| (d - first).num_days());
    let (date, end) = (day.day() as i32, end as i32);
    if on.is_empty() {
        // Short months end before some dates.
        return date == (start.day() as i32).min(end);
    }
    on.iter().any(|on| match *on {
        On::Date(n) if n < 0 => date == end + 1 + n,
        On::Date(n) => date == n,
        On::Nth(n, of) => {
            let nth = match n {
                0 => n,
                1.. => (date - 1) / 7 + 1,
                ..0 => -((end - date) / 7 + 1),
            };
            day.weekday() == of && nth == n
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_name_the_next_day() {
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        // December 26, 2026 is a Saturday.
        for (rule, start, next) in [
            ("every day", "2026-12-26", "2026-12-27"),
            ("every 3 days", "2026-12-26", "2026-12-29"),
            ("every weekday", "2026-12-25", "2026-12-28"),
            ("every week", "2026-12-26", "2027-01-02"),
            ("every 2 weeks", "2026-12-26", "2027-01-09"),
            ("every other week", "2026-12-26", "2027-01-09"),
            ("every monday, thursday", "2026-12-24", "2026-12-28"),
            ("every week on Sunday", "2026-12-26", "2026-12-27"),
            ("every 2 weeks on Tuesday, Friday", "2026-12-25", "2027-01-05"),
            ("every fridays", "2026-12-26", "2027-01-01"),
            ("every month", "2026-10-31", "2026-11-30"),
            ("every 3 months", "2026-01-31", "2026-04-30"),
            ("every month on the last", "2026-11-30", "2026-12-31"),
            ("every month on the 1st", "2026-12-26", "2027-01-01"),
            ("every month on the 31st", "2027-01-31", "2027-03-31"),
            ("every month on the last Friday", "2026-12-26", "2027-01-29"),
            ("every month on the 2nd last Friday", "2026-12-26", "2027-01-22"),
            ("every 6 months on the 2nd Wednesday", "2026-12-09", "2027-06-09"),
            ("every month on the 2nd last", "2026-12-26", "2026-12-30"),
            ("every January on the 15th", "2026-12-26", "2027-01-15"),
            ("every February on the last", "2026-12-26", "2027-02-28"),
            ("every April and December on the 1st and 24th", "2026-04-24", "2026-12-01"),
            ("every year", "2024-02-29", "2025-02-28"),
            ("every 2 years", "2026-12-26", "2028-12-26"),
        ] {
            let read = Rule::read(rule).unwrap_or_else(|| panic!("{rule}"));
            assert_eq!(read.next(day(start), day(start)), Some(day(next)), "{rule}");
            assert!(!read.when_done);
        }
        for rule in [
            "",
            "every",
            "sometimes",
            "every full moon",
            "every 0 days",
            "every month on the 40th",
            "every month on",
            "every week on the 1st",
            "every 2 weekdays",
            "every day for 3 times",
            "every month on the 9th Friday",
            "every friday and",
        ] {
            assert_eq!(Rule::read(rule), None, "{rule}");
        }
        assert!(COMMON.iter().all(|c| Rule::read(c).is_some()));
    }

    #[test]
    fn times_that_were_missed_are_skipped() {
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        let next =
            |rule: &str, start, after| Rule::read(rule).unwrap().next(day(start), day(after));
        assert_eq!(next("every week", "2026-12-04", "2026-12-26"), Some(day("2027-01-01")));
        assert_eq!(next("every 3 days", "2026-12-01", "2026-12-26"), Some(day("2026-12-28")));
        assert_eq!(next("every month", "2026-08-31", "2026-12-26"), Some(day("2026-12-31")));
        let first = |rule: &str| Rule::read(rule).unwrap().first(day("2026-12-26"));
        assert_eq!(first("every week"), Some(day("2026-12-26")));
        assert_eq!(first("every friday"), Some(day("2027-01-01")));
        assert!(Rule::read("Every 2 weeks when done").unwrap().when_done);
    }
}
