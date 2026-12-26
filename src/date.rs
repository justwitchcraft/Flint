//! Dates in the notation of Moment.js, which Obsidian uses for daily notes and templates.

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, Timelike};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Name of a month from 1 to 12.
pub fn month(n: u32) -> &'static str {
    MONTHS[(n.clamp(1, 12) - 1) as usize]
}

/// What the user chose: 1 for weeks that begin on Monday and 2 for Sunday.
static CHOSEN: AtomicU8 = AtomicU8::new(0);

/// Lets weeks begin on Sunday or not. Without a choice this depends on the country.
pub fn start_on_sunday(sunday: Option<bool>) {
    CHOSEN.store(sunday.map_or(0, |s| 1 + u8::from(s)), Ordering::Relaxed);
}

/// Weeks begin on Sunday in a few countries and on Monday in most.
pub fn sunday_first() -> bool {
    static GUESS: LazyLock<bool> = LazyLock::new(|| {
        let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let locale = set("LC_ALL").or_else(|| set("LC_TIME")).or_else(|| set("LANG"));
        let zone = std::fs::read_link("/etc/localtime").unwrap_or_default();
        let zone = set("TZ").unwrap_or(zone.to_string_lossy().into_owned());
        guess(&locale.unwrap_or_default(), &zone)
    });
    match CHOSEN.load(Ordering::Relaxed) {
        0 => *GUESS,
        n => n == 2,
    }
}

/// American English is what most computers start with, so it says little about the country.
fn guess(locale: &str, zone: &str) -> bool {
    let sunday = ["_US", "_CA", "_MX", "_BR", "_JP", "_IL", "_KR", "_TW", "_AU"];
    let far = ["Europe/", "Africa/"].iter().any(|z| zone.contains(z));
    sunday.iter().any(|c| locale.contains(c)) && !(locale.contains("_US") && far)
}

/// The first letters of the weekdays, in the order they have here.
pub fn weekdays(sunday: bool) -> [&'static str; 7] {
    std::array::from_fn(|i| &WEEKDAYS[(i + usize::from(!sunday)) % 7][..2])
}

/// Year and number of the week that a day belongs to.
fn week(day: NaiveDate, sunday: bool) -> (i32, u32) {
    if !sunday {
        let w = day.iso_week();
        return (w.year(), w.week());
    }
    // The first week is the one with January 1.
    let first = |year| {
        let start = NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or(day);
        start - Days::new(start.weekday().num_days_from_sunday().into())
    };
    let year = if day >= first(day.year() + 1) { day.year() + 1 } else { day.year() };
    (year, ((day - first(year)).num_days() / 7 + 1) as u32)
}

fn ordinal(n: u32) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

/// Writes the token made of `n` letters `c`. Returns `None` if there is no such token.
fn token(t: &DateTime<Local>, c: char, n: usize) -> Option<String> {
    let day = t.date_naive();
    let hour = t.hour();
    let short = |v: u32| Some(v.to_string());
    let padded = |v: u32| Some(format!("{v:02}"));
    let twelve = (hour + 11) % 12 + 1;
    let night = if hour == 0 { 24 } else { hour };
    let weekday = day.weekday().num_days_from_sunday();
    let years = |y: i32| Some(if n == 4 { format!("{y:04}") } else { format!("{:02}", y % 100) });
    match (c, n) {
        ('Y', 1) => Some(day.year().to_string()),
        ('Y', 2 | 4) => years(day.year()),
        ('G', 2 | 4) => years(week(day, false).0),
        ('g', 2 | 4) => years(week(day, sunday_first()).0),
        ('Q', 1) => short(day.month().div_ceil(3)),
        ('M', 1) => short(day.month()),
        ('M', 2) => padded(day.month()),
        ('M', 3) => Some(month(day.month())[..3].to_owned()),
        ('M', 4) => Some(month(day.month()).to_owned()),
        ('D', 1) => short(day.day()),
        ('D', 2) => padded(day.day()),
        ('D', 3) => short(day.ordinal()),
        ('D', 4) => Some(format!("{:03}", day.ordinal())),
        ('d', 1) => short(weekday),
        ('d', 2 | 3) => Some(WEEKDAYS[weekday as usize][..n].to_owned()),
        ('d', 4) => Some(WEEKDAYS[weekday as usize].to_owned()),
        ('E', 1) => short(day.weekday().number_from_monday()),
        ('W', 1) => short(week(day, false).1),
        ('W', 2) => padded(week(day, false).1),
        ('w', 1) => short(week(day, sunday_first()).1),
        ('w', 2) => padded(week(day, sunday_first()).1),
        ('H', 1) => short(hour),
        ('H', 2) => padded(hour),
        ('h', 1) => short(twelve),
        ('h', 2) => padded(twelve),
        ('k', 1) => short(night),
        ('k', 2) => padded(night),
        ('m', 1) => short(t.minute()),
        ('m', 2) => padded(t.minute()),
        ('s', 1) => short(t.second()),
        ('s', 2) => padded(t.second()),
        ('S', 3) => Some(format!("{:03}", t.timestamp_subsec_millis())),
        ('A', 1) => Some(if hour < 12 { "AM" } else { "PM" }.into()),
        ('a', 1) => Some(if hour < 12 { "am" } else { "pm" }.into()),
        ('Z', 1) => Some(t.format("%:z").to_string()),
        ('Z', 2) => Some(t.format("%z").to_string()),
        ('X', 1) => Some(t.timestamp().to_string()),
        ('x', 1) => Some(t.timestamp_millis().to_string()),
        _ => None,
    }
}

pub fn format(t: &DateTime<Local>, pattern: &str) -> String {
    let (mut out, mut rest) = (String::new(), pattern);
    while let Some(c) = rest.chars().next() {
        if c == '['
            && let Some(end) = rest.find(']')
        {
            out += &rest[1..end];
            rest = &rest[end + 1..];
            continue;
        }
        // Tokens with an ordinal, such as 1st.
        let number = match c {
            'M' => Some(t.month()),
            'D' => Some(t.day()),
            'Q' => Some(t.month().div_ceil(3)),
            'W' => Some(week(t.date_naive(), false).1),
            'w' => Some(week(t.date_naive(), sunday_first()).1),
            _ => None,
        };
        if let Some(n) = number.filter(|_| rest[1..].starts_with('o')) {
            out += &ordinal(n);
            rest = &rest[2..];
            continue;
        }
        let run = rest.chars().take_while(|x| *x == c).count();
        let found = (1..=run.min(4)).rev().find_map(|n| Some((n, token(t, c, n)?)));
        match found {
            Some((n, text)) => {
                out += &text;
                rest = &rest[n..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// Takes a number with this many digits from the start of a text.
fn digits(rest: &mut &str, least: usize, most: usize) -> Option<u32> {
    let n = rest.bytes().take(most).take_while(u8::is_ascii_digit).count();
    let (number, after) = rest.split_at(n);
    *rest = after;
    number.parse().ok().filter(|_| n >= least)
}

/// Takes one of some names, or its first letters, from the start of a text.
fn one_of(rest: &mut &str, names: &[&str], letters: usize) -> Option<u32> {
    let short = |name: &&str| rest.starts_with(&name[..name.len().min(letters)]);
    let i = names.iter().position(short)?;
    *rest = &rest[names[i].len().min(letters)..];
    Some(i as u32 + 1)
}

/// Finds the day that a text stands for, which is the opposite of `format`.
pub fn read(text: &str, pattern: &str) -> Option<NaiveDate> {
    let any = noon(NaiveDate::default());
    let (mut year, mut month, mut day, mut nth) = (None, None, None, None);
    let (mut rest, mut left) = (text, pattern);
    while let Some(c) = left.chars().next() {
        if c == '['
            && let Some(end) = left.find(']')
        {
            rest = rest.strip_prefix(&left[1..end])?;
            left = &left[end + 1..];
            continue;
        }
        if "MDQWw".contains(c) && left[1..].starts_with('o') {
            let n = digits(&mut rest, 1, 2)?;
            rest = rest.get(2..)?;
            left = &left[2..];
            match c {
                'M' => month = Some(n),
                'D' => day = Some(n),
                _ => {}
            }
            continue;
        }
        let run = left.chars().take_while(|x| *x == c).count();
        let Some(n) = (1..=run.min(4)).rev().find(|n| token(&any, c, *n).is_some()) else {
            rest = rest.strip_prefix(c)?;
            left = &left[c.len_utf8()..];
            continue;
        };
        left = &left[n..];
        match (c, n) {
            ('Y', 2) => year = Some(2000 + digits(&mut rest, 2, 2)?),
            ('Y', _) => year = Some(digits(&mut rest, 4, 4)?),
            ('M', 1 | 2) => month = Some(digits(&mut rest, n, 2)?),
            ('M', _) => month = Some(one_of(&mut rest, &MONTHS, if n == 3 { 3 } else { 9 })?),
            ('D', 1 | 2) => day = Some(digits(&mut rest, n, 2)?),
            ('D', _) => nth = Some(digits(&mut rest, if n == 3 { 1 } else { 3 }, 3)?),
            ('d', 2..) => _ = one_of(&mut rest, &WEEKDAYS, if n == 4 { 9 } else { n })?,
            _ => _ = digits(&mut rest, 1, 4)?,
        }
    }
    let year = year? as i32;
    let found = match nth {
        Some(n) => NaiveDate::from_yo_opt(year, n),
        None => NaiveDate::from_ymd_opt(year, month?, day?),
    }?;
    // Weeks and weekdays have to belong to that day as well.
    (format(&noon(found), pattern) == text).then_some(found)
}

/// A day in full, such as Saturday, 26 December 2026.
pub fn long(day: NaiveDate) -> String {
    format(&noon(day), "dddd, D MMMM YYYY")
}

/// Starts a text with a capital letter.
pub fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// A day in a few letters, by its name if it is near.
pub fn short(day: NaiveDate, today: NaiveDate) -> String {
    let at = noon(day);
    match (day - today).num_days() {
        -1..=1 => distance(day, today).unwrap_or_default(),
        2..=6 => format(&at, "dddd"),
        -180..=180 => format(&at, "ddd D MMM"),
        _ => format(&at, "D MMM YYYY"),
    }
}

/// The next day of a month and day, from today on. The 29th of February may be years away.
fn coming(month: u32, day: u32, today: NaiveDate) -> Option<NaiveDate> {
    let years = today.year()..=today.year() + 8;
    years.filter_map(|y| NaiveDate::from_ymd_opt(y, month, day)).find(|d| *d >= today)
}

/// The number in a list of names that begins with this word.
fn named(word: &str, names: &[&str]) -> Option<u32> {
    let fits = |n: &&str| word.len() >= 3 && n.to_lowercase().starts_with(word);
    names.iter().position(fits).map(|i| i as u32)
}

/// Finds out which day is meant by words such as `friday`, `in 3 weeks`, `5 jan` or `2026-12-26`.
pub fn understand(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let text = text.trim().to_lowercase();
    let after = |n: u64, unit: &str| match unit {
        "d" | "day" | "days" => today.checked_add_days(Days::new(n)),
        "w" | "week" | "weeks" => today.checked_add_days(Days::new(n.checked_mul(7)?)),
        "m" | "month" | "months" => today.checked_add_months(Months::new(n.try_into().ok()?)),
        "y" | "year" | "years" => {
            today.checked_add_months(Months::new(n.checked_mul(12)?.try_into().ok()?))
        }
        _ => None,
    };
    // The next such day, which is never today.
    let next = |weekday: u32| {
        let gap = (weekday + 7 - today.weekday().num_days_from_sunday()) % 7;
        today + Days::new(u64::from(if gap == 0 { 7 } else { gap }))
    };
    let monday = next(1);
    if let Some(day) = text.get(..10).and_then(|t| read(t, "YYYY-MM-DD")) {
        return (text.len() == 10).then_some(day);
    }
    let words: Vec<&str> = text.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    let number = |w: &str| -> Option<u32> {
        let w = ["st", "nd", "rd", "th", "."].iter().find_map(|e| w.strip_suffix(e)).unwrap_or(w);
        w.parse().ok()
    };
    match words[..] {
        ["today" | "now"] => Some(today),
        ["tomorrow" | "tmr"] => today.succ_opt(),
        ["yesterday"] => today.pred_opt(),
        ["weekend"] | ["this", "weekend"] => Some(next(6)),
        ["next", "week"] => Some(monday),
        ["next", "month"] => after(1, "month").map(|d| d.with_day(1).unwrap_or(d)),
        ["next", "year"] => NaiveDate::from_ymd_opt(today.year() + 1, 1, 1),
        ["next", unit] => {
            let day = named(unit, &WEEKDAYS)?;
            Some(monday + Days::new(u64::from((day + 6) % 7)))
        }
        ["in", n, unit] | [n, unit] if after(1, unit).is_some() => {
            let n = if matches!(n, "a" | "an" | "one") { 1 } else { n.parse().ok()? };
            after(n, unit)
        }
        [word] => {
            if let Some(day) = named(word, &WEEKDAYS) {
                return Some(next(day));
            }
            // Such as 3d or 2w.
            let end = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            if let Ok(n) = end.trim_start_matches('+').parse::<u64>()
                && let Some(day) = after(n, &word[end.len()..])
            {
                return Some(day);
            }
            // Such as 5.1. or 5.1.2027.
            let parts: Vec<&str> = word.trim_end_matches('.').split('.').collect();
            match parts[..] {
                [d, m] => coming(m.parse().ok()?, d.parse().ok()?, today),
                [d, m, y] if y.len() == 4 => {
                    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
                }
                _ => None,
            }
        }
        [a, b] | [a, b, _] => {
            let (day, month) = match (number(a), number(b)) {
                (Some(day), None) => (day, named(b, &MONTHS)?),
                (None, Some(day)) => (day, named(a, &MONTHS)?),
                _ => return None,
            };
            match words.get(2) {
                Some(year) if year.len() == 4 => {
                    NaiveDate::from_ymd_opt(year.parse().ok()?, month + 1, day)
                }
                Some(_) => None,
                None => coming(month + 1, day, today),
            }
        }
        _ => None,
    }
}

/// How far a day is away, if it is near.
pub fn distance(day: NaiveDate, today: NaiveDate) -> Option<String> {
    Some(match (day - today).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        n @ 2..=30 => format!("In {n} days"),
        n @ -30..=-2 => format!("{} days ago", -n),
        _ => return None,
    })
}

/// Noon of a day, which exists even where clocks change.
pub fn noon(day: NaiveDate) -> DateTime<Local> {
    let noon = day.and_hms_opt(12, 0, 0).unwrap_or_default();
    noon.and_local_timezone(Local).earliest().unwrap_or_else(Local::now)
}

/// Fills in a template. Returns the text and where the cursor belongs, if the template says so.
///
/// `{{title}}`, `{{date}}` and `{{time}}` work as in Obsidian, also with a format such as
/// `{{date:YYYY}}`. `{{yesterday}}`, `{{tomorrow}}` and `{{cursor}}` are additions.
pub fn fill(
    template: &str,
    title: &str,
    now: &DateTime<Local>,
    formats: (&str, &str),
) -> (String, Option<usize>) {
    let (mut out, mut cursor, mut rest) = (String::new(), None, template);
    while let Some(i) = rest.find("{{") {
        out += &rest[..i];
        rest = &rest[i..];
        let end = rest.find("}}").filter(|e| !rest[..*e].contains('\n'));
        let Some(end) = end else {
            out += "{{";
            rest = &rest[2..];
            continue;
        };
        let inside = &rest[2..end];
        let (name, pattern) = inside.split_once(':').unwrap_or((inside, ""));
        let or = |default| if pattern.is_empty() { default } else { pattern };
        let other = |days: i64| *now + chrono::Duration::days(days);
        match name.trim().to_lowercase().as_str() {
            "title" => out += title,
            "date" => out += &format(now, or(formats.0)),
            "time" => out += &format(now, or(formats.1)),
            "yesterday" => out += &format(&other(-1), or(formats.0)),
            "tomorrow" => out += &format(&other(1), or(formats.0)),
            "cursor" => cursor = Some(out.len()),
            _ => out += &rest[..end + 2],
        }
        rest = &rest[end + 2..];
    }
    out += rest;
    (out, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, h, min, 5).unwrap()
    }

    #[test]
    fn formats_like_moment() {
        let t = at(2026, 3, 2, 15, 4);
        for (pattern, want) in [
            ("YYYY-MM-DD", "2026-03-02"),
            ("YY M D", "26 3 2"),
            ("dddd, Do MMMM YYYY", "Monday, 2nd March 2026"),
            ("ddd dd d E", "Mon Mo 1 1"),
            ("GGGG-[W]WW", "2026-W10"),
            ("DDD DDDD Q Qo", "61 061 1 1st"),
            ("HH:mm:ss", "15:04:05"),
            ("h:mm A, hh a", "3:04 PM, 03 pm"),
            ("[Notes of] YYYY/MM/DD", "Notes of 2026/03/02"),
            ("YYYYMMDDHHmm", "202603021504"),
            ("D. MMM \u{17c}", "2. Mar \u{17c}"),
            ("[open", "[open"),
        ] {
            assert_eq!(format(&t, pattern), want, "{pattern}");
        }
        assert_eq!(format(&at(2026, 11, 13, 0, 0), "Do k h"), "13th 24 12");
    }

    #[test]
    fn days_are_found_in_names() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
        for pattern in [
            "YYYY-MM-DD",
            "YYYY/MM-MMMM/YYYY-MM-DD-dddd",
            "YYYY.M.D",
            "dddd, Do MMMM YYYY",
            "[Day] DDDD [of] YYYY",
            "GGGG-[W]WW YYYYMMDD",
            "D MMM YY",
        ] {
            let text = format(&noon(day), pattern);
            assert_eq!(read(&text, pattern), Some(day), "{text}");
        }
        for (text, pattern) in [
            ("2026-13-02", "YYYY-MM-DD"),
            ("2026-02-30", "YYYY-MM-DD"),
            ("2026-03-02 more", "YYYY-MM-DD"),
            ("Notes", "YYYY-MM-DD"),
            ("Sunday 2026-03-02", "dddd YYYY-MM-DD"),
            ("03-02", "MM-DD"),
        ] {
            assert_eq!(read(text, pattern), None, "{text}");
        }
        let near = |d: u32| distance(NaiveDate::from_ymd_opt(2026, 3, d).unwrap(), day);
        assert_eq!([1, 2, 4].map(|d| near(d).unwrap()), ["Yesterday", "Today", "In 2 days"]);
        assert_eq!(long(day), "Monday, 2 March 2026");
    }

    #[test]
    fn words_become_days() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // A Saturday.
        let today = day(2026, 12, 26);
        for (text, want) in [
            ("today", (2026, 12, 26)),
            ("Tomorrow", (2026, 12, 27)),
            ("fri", (2027, 1, 1)),
            ("saturday", (2027, 1, 2)),
            ("sunday", (2026, 12, 27)),
            ("next week", (2026, 12, 28)),
            ("next friday", (2027, 1, 1)),
            ("next sunday", (2027, 1, 3)),
            ("next month", (2027, 1, 1)),
            ("weekend", (2027, 1, 2)),
            ("in 3 days", (2026, 12, 29)),
            ("in a week", (2027, 1, 2)),
            ("2 weeks", (2027, 1, 9)),
            ("2w", (2027, 1, 9)),
            ("in 2 months", (2027, 2, 26)),
            ("5 jan", (2027, 1, 5)),
            ("January 5th", (2027, 1, 5)),
            ("jan 5, 2028", (2028, 1, 5)),
            ("29 feb", (2028, 2, 29)),
            ("30.12.", (2026, 12, 30)),
            ("5.1.2029", (2029, 1, 5)),
            ("2027-03-04", (2027, 3, 4)),
        ] {
            assert_eq!(understand(text, today), Some(day(want.0, want.1, want.2)), "{text}");
        }
        for text in [
            "",
            "john",
            "to",
            "in 3",
            "31 feb",
            "x 5",
            "5",
            "\u{17c}\u{f3}\u{142}\u{107}wieta \u{17c}\u{f3}",
        ] {
            assert_eq!(understand(text, today), None, "{text}");
        }
        let short = |y, m, d| short(day(y, m, d), today);
        assert_eq!(short(2026, 12, 26), "Today");
        assert_eq!(short(2027, 1, 1), "Friday");
        assert_eq!(short(2027, 1, 2), "Sat 2 Jan");
        assert_eq!(short(2026, 12, 20), "Sun 20 Dec");
        assert_eq!(short(2028, 1, 2), "2 Jan 2028");
    }

    #[test]
    fn weeks_follow_the_country() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(week(day(2027, 1, 1), false), (2026, 53));
        assert_eq!(week(day(2027, 1, 1), true), (2027, 1));
        assert_eq!(week(day(2026, 12, 27), true), (2027, 1));
        assert_eq!(week(day(2026, 1, 4), true), (2026, 2));
        assert_eq!(week(day(2026, 1, 4), false), (2026, 1));
        for (locale, zone, sunday) in [
            ("en_US.UTF-8", "/usr/share/zoneinfo/America/Chicago", true),
            ("en_US.UTF-8", "/usr/share/zoneinfo/Europe/Warsaw", false),
            ("ja_JP.UTF-8", "Asia/Tokyo", true),
            ("pl_PL.UTF-8", "Europe/Warsaw", false),
            ("", "", false),
        ] {
            assert_eq!(guess(locale, zone), sunday, "{locale} {zone}");
        }
    }

    #[test]
    fn templates_are_filled_in() {
        let t = at(2026, 1, 1, 9, 30);
        let f = |s| fill(s, "Name", &t, ("YYYY-MM-DD", "HH:mm"));
        assert_eq!(f("# {{title}} {{date}} {{ time }}").0, "# Name 2026-01-01 09:30");
        assert_eq!(f("{{date:dddd}} [[{{yesterday}}]]").0, "Thursday [[2025-12-31]]");
        assert_eq!(f("a {{cursor}}b"), ("a b".into(), Some(2)));
        assert_eq!(f("{{unknown}} {{ {{\n}}"), ("{{unknown}} {{ {{\n}}".into(), None));
    }
}
