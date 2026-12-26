//! What the values of properties mean, which are written in the lines at the top of a note.

use chrono::NaiveDate;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `true` or `false`
    Switch(bool),
    /// A day, which a time can follow.
    Day(NaiveDate),
    Web(String),
    Text,
}

/// One of the values in a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// With the quotes around it, and without.
    pub whole: Range<usize>,
    pub inner: Range<usize>,
    pub value: Value,
}

/// A property of a note, with its values as they are written.
#[derive(Clone, Debug, PartialEq)]
pub struct Property<'a> {
    pub name: &'a str,
    pub list: bool,
    pub values: Vec<(&'a str, Value)>,
}

/// All properties of a note.
pub fn all(text: &str) -> Vec<Property<'_>> {
    let mut out: Vec<Property> = Vec::new();
    for line in crate::md::front_matter(text).0.unwrap_or("").lines() {
        let named = name(line);
        if let Some(k) = named {
            let list = is_list(&line[start(line)..]);
            out.push(Property { name: &line[..k], list, values: Vec::new() });
        }
        let item = named.is_none() && line.trim_start().starts_with("- ");
        let Some(last) = out.last_mut().filter(|_| item || named.is_some()) else { continue };
        last.list |= item;
        let items = items(line, has_tags(last.name));
        last.values.extend(items.into_iter().map(|i| (&line[i.whole], i.value)));
    }
    out
}

/// Whether a value begins with the bracket of a list.
fn is_list(text: &str) -> bool {
    // The brackets of a list of links are easy to mistake for those of a link.
    text.starts_with('[') && !text.starts_with("[[") || text.starts_with("[[[")
}

/// Where the name of a property ends, if a line begins one.
pub fn name(line: &str) -> Option<usize> {
    let plain = !line.starts_with([' ', '\t', '-', '#']);
    line.find(':').filter(|k| plain && (line.len() == k + 1 || line[k + 1..].starts_with(' ')))
}

/// Whether the values of a property are tags.
pub fn has_tags(name: &str) -> bool {
    matches!(name, "tags" | "tag")
}

/// Where the values begin in a line, after the name or the dash of a list.
pub fn start(line: &str) -> usize {
    let from = match name(line) {
        Some(k) => k + 1,
        None => {
            let body = line.trim_start();
            line.len() - body.strip_prefix("- ").unwrap_or(body).len()
        }
    };
    line.len() - line[from..].trim_start().len()
}

/// The day in a value, and how long the text for it is.
fn day(text: &str) -> Option<NaiveDate> {
    let day = text.get(..10).filter(|d| d.is_ascii())?;
    let time = text[10..].strip_prefix(['T', ' ']);
    let clock = |t: &str| {
        let digits = |p: &str| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit());
        (2..=3).contains(&t.split(':').count()) && t.split(':').all(digits)
    };
    let fits = text.len() == 10 || time.is_some_and(clock);
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok().filter(|_| fits)
}

/// The values in the line of a property, or in an item of its list. Tags need no brackets around
/// them to be a list.
pub fn items(line: &str, tags: bool) -> Vec<Item> {
    let from = start(line);
    let text = line[from..].trim_end();
    let list = is_list(text) && text.ends_with(']');
    let area = if list && text.len() > 1 {
        from + 1..from + text.len() - 1
    } else {
        from..from + text.len()
    };
    let mut out = Vec::new();
    let mut begin = area.start;
    let (mut quote, mut deep) = (None, 0);
    let mut add = |r: Range<usize>| {
        let body = &line[r.clone()];
        let start = r.start + body.len() - body.trim_start().len();
        let whole = start..start.max(r.start + body.trim_end().len());
        let text = &line[whole.clone()];
        let quoted = text.len() > 1
            && ['"', '\''].iter().any(|q| text.starts_with(*q) && text.ends_with(*q));
        let inner = if quoted { whole.start + 1..whole.end - 1 } else { whole.clone() };
        let text = &line[inner.clone()];
        let direct = !list && name(line).is_some();
        let value = match text {
            "" if whole.is_empty() => return,
            _ if tags => Value::Text,
            "true" | "false" if direct && !quoted => Value::Switch(text == "true"),
            t if ["http://", "https://"].iter().any(|s| t.starts_with(s)) && !t.contains(' ') => {
                Value::Web(t.to_owned())
            }
            t => day(t).map_or(Value::Text, Value::Day),
        };
        out.push(Item { whole, inner, value });
    };
    if list || tags {
        for (i, c) in line[area.clone()].char_indices().map(|(i, c)| (area.start + i, c)) {
            match c {
                '"' | '\'' if quote.is_none() && line[begin..i].trim().is_empty() => {
                    quote = Some(c)
                }
                c if quote == Some(c) => quote = None,
                _ if quote.is_some() => {}
                '[' => deep += 1,
                ']' => deep -= 1,
                ',' if deep <= 0 => {
                    add(begin..i);
                    begin = i + 1;
                }
                _ => {}
            }
        }
    }
    add(begin..area.end);
    out
}

/// Turns the value of a property around if it is `true` or `false`. Returns what to change.
pub fn switch(line: &str) -> Option<(Range<usize>, &'static str)> {
    name(line)?;
    match &items(line, false)[..] {
        [Item { whole, value: Value::Switch(on), .. }] => {
            Some((whole.clone(), if *on { "false" } else { "true" }))
        }
        _ => None,
    }
}

/// Where the day is written that a line has at a position, or anywhere if there is only one value.
pub fn day_at(line: &str, at: usize) -> Option<(Range<usize>, NaiveDate)> {
    let days = items(line, false).into_iter().filter_map(|i| match i.value {
        Value::Day(day) => Some((i.inner.start..i.inner.start + 10, day)),
        _ => None,
    });
    let days: Vec<_> = days.collect();
    let near = days.iter().find(|d| d.0.start <= at && at <= d.0.end);
    near.or(days.first().filter(|_| days.len() == 1)).cloned()
}

/// Whether this is a property without a value.
pub fn is_empty(line: &str) -> bool {
    name(line).is_some() && items(line, false).is_empty()
}

/// Where a value ends that `at` is in.
pub fn end(line: &str, at: usize) -> usize {
    let item = items(line, false).into_iter().find(|i| i.inner.start <= at && at <= i.inner.end);
    item.map_or(at, |i| i.inner.end)
}

/// Where the value begins that is being written at the end of `before`, the first part of a line.
pub fn begin(before: &str, tags: bool) -> usize {
    let from = start(before);
    let list = tags || is_list(&before[from..]);
    let cut = before[from..].rfind([',', '[']).filter(|_| list).map_or(from, |i| from + i + 1);
    before.len() - before[cut..].trim_start().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_properties_are_found() {
        let text = "---\na: 1\ntags:\n  - x\n  - y\nb: [\"c d\", e]\n# no: 1\nf:\n---\ng: h";
        let all = all(text);
        let found = |p: &Property| {
            let values: Vec<_> = p.values.iter().map(|v| v.0).collect();
            format!("{}{} {}", p.name, if p.list { "*" } else { "" }, values.join("|"))
        };
        let found: Vec<_> = all.iter().map(found).collect();
        assert_eq!(found, ["a 1", "tags* x|y", "b* \"c d\"|e", "f "]);
        for (line, tags, want) in [
            ("a: bc", false, "bc"),
            ("a: b, c", false, "b, c"),
            ("tags: b, c", true, "c"),
            ("a: [b, cd", false, "cd"),
            ("a: [", false, ""),
            ("a: ", false, ""),
            ("  - x y", false, "x y"),
        ] {
            assert_eq!(&line[begin(line, tags)..], want, "{line}");
        }
    }

    fn values(line: &str) -> Vec<(&str, Value)> {
        let tags = name(line).is_some_and(|k| has_tags(&line[..k]));
        items(line, tags).into_iter().map(|i| (&line[i.inner], i.value)).collect()
    }

    #[test]
    fn values_are_what_they_look_like() {
        use Value::*;
        let day = |d| Day(NaiveDate::from_ymd_opt(2027, 3, d).unwrap());
        for (line, want) in [
            ("a: b, c", vec![("b, c", Text)]),
            ("a:", vec![]),
            ("done: true", vec![("true", Switch(true))]),
            ("done: \"true\"", vec![("true", Text)]),
            ("- true", vec![("true", Text)]),
            ("due: 2027-03-01", vec![("2027-03-01", day(1))]),
            ("due: 2027-03-02T10:30", vec![("2027-03-02T10:30", day(2))]),
            ("due: 2027-03-01 or so", vec![("2027-03-01 or so", Text)]),
            ("due: 2027-13-01", vec![("2027-13-01", Text)]),
            (
                "web: https://a.b/c?d=e",
                vec![("https://a.b/c?d=e", Web("https://a.b/c?d=e".into()))],
            ),
            ("web: https://a.b and more", vec![("https://a.b and more", Text)]),
            ("t: 'it''s'", vec![("it''s", Text)]),
            ("a: [b, \"c, d\",e]", vec![("b", Text), ("c, d", Text), ("e", Text)]),
            ("a: [[Note]]", vec![("[[Note]]", Text)]),
            ("a: [[[Note]], b]", vec![("[[Note]]", Text), ("b", Text)]),
            ("a: [\"[[N, M]]\", 2027-03-02]", vec![("[[N, M]]", Text), ("2027-03-02", day(2))]),
            ("tags: a, b/c", vec![("a", Text), ("b/c", Text)]),
            ("tags: [a, 2027-03-01]", vec![("a", Text), ("2027-03-01", Text)]),
            ("  - it's", vec![("it's", Text)]),
            ("  - 2027-03-01", vec![("2027-03-01", day(1))]),
            ("zażółć: gęślą", vec![("gęślą", Text)]),
            ("a: [", vec![("[", Text)]),
            ("a: []", vec![]),
        ] {
            assert_eq!(values(line), want, "{line}");
        }
    }

    #[test]
    fn values_can_be_changed() {
        let turned = |line: &str| {
            let (r, new) = switch(line)?;
            Some(format!("{}{new}{}", &line[..r.start], &line[r.end..]))
        };
        assert_eq!(turned("a: true"), Some("a: false".into()));
        assert_eq!(turned("a:  false "), Some("a:  true ".into()));
        assert_eq!(turned("a: yes"), None);
        assert_eq!(turned("- true"), None);
        let place = |line: &str, at| day_at(line, at).map(|d| d.0);
        assert_eq!(place("due: \"2027-03-01T10:00\"", 0), Some(6..16));
        assert_eq!(place("a: [2027-03-01, 2027-03-02]", 20), Some(16..26));
        assert_eq!(place("a: [2027-03-01, 2027-03-02]", 0), None);
        assert_eq!(place("a: b", 0), None);
    }
}
