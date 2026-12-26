//! Markdown analysis that does not depend on the UI: front matter, links, tags, headings, tasks.

use chrono::NaiveDate;
use std::collections::HashSet;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Note name or path as written, without heading or alias.
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    pub embed: bool,
    pub range: Range<usize>,
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Dest {
    Note {
        target: String,
        heading: Option<String>,
    },
    Url(String),
    Tag(String),
    /// A date in a task.
    Day(NaiveDate),
    /// How often a task comes back, and when it does.
    Rule {
        text: String,
        next: Option<NaiveDate>,
    },
}

/// Reads the destination of a `[[wikilink]]` or of a `[text](address)` link.
pub fn dest(url: &str, wiki: bool) -> Dest {
    let external = url.contains("://") || url.starts_with("mailto:");
    if external && !wiki {
        return Dest::Url(url.to_owned());
    }
    let url = if wiki { url.trim_end_matches('\\').to_owned() } else { percent_decode(url) };
    match url.split_once('#') {
        Some((t, h)) => Dest::Note { target: t.trim().into(), heading: Some(h.trim().into()) },
        None => Dest::Note { target: url.trim().into(), heading: None },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// Byte offset of the heading line in the source.
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Byte offset of the character between the brackets.
    pub mark: usize,
    pub done: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub links: Vec<Link>,
    /// In the order they appear in, properties first.
    pub tags: Vec<String>,
    /// Other names of the note.
    pub aliases: Vec<String>,
    pub headings: Vec<Heading>,
    pub tasks: Vec<Task>,
}

/// Splits YAML front matter from the body. Returns `(yaml, body_offset)`.
pub fn front_matter(src: &str) -> (Option<&str>, usize) {
    let Some(first) = src.split_inclusive('\n').next() else {
        return (None, 0);
    };
    if first.trim_end() != "---" || !first.ends_with('\n') {
        return (None, 0);
    }
    let mut pos = first.len();
    for line in src[first.len()..].split_inclusive('\n') {
        if line.trim_end() == "---" {
            return (Some(&src[first.len()..pos]), pos + line.len());
        }
        pos += line.len();
    }
    (None, 0)
}

/// Parses the simple `key: value` and list forms used for note properties.
pub fn properties(yaml: &str) -> Vec<(&str, Vec<&str>)> {
    fn clean(s: &str) -> &str {
        s.trim().trim_matches(['"', '\''])
    }
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some((_, values)) = out.last_mut() {
                values.push(clean(item));
            }
        } else if let Some((key, value)) = trimmed.split_once(':') {
            let value = value.trim();
            let values = match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                Some(list) => list.split(',').map(clean).collect(),
                None => vec![clean(value)],
            };
            let values = values.into_iter().filter(|v| !v.is_empty()).collect();
            out.push((key.trim(), values));
        }
    }
    out
}

/// Whether the values of a property are tags.
fn has_tags(key: &str) -> bool {
    key == "tags" || key == "tag"
}

/// The lines of a note outside of code blocks, and where they begin.
fn text_lines(src: &str, body: usize) -> impl Iterator<Item = (usize, &str)> {
    let mut open: Option<(char, usize)> = None;
    let mut pos = body;
    src[body..].split_inclusive('\n').filter_map(move |raw| {
        let start = pos;
        pos += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        if let Some((c, n)) = fence(line) {
            match open {
                None => open = Some((c, n)),
                Some((oc, on)) if oc == c && n >= on => open = None,
                Some(_) => {}
            }
            return None;
        }
        open.is_none().then_some((start, line))
    })
}

/// Everywhere a tag is written, in properties and in the text. The `#` is not part of it.
pub fn tag_names(src: &str) -> Vec<Range<usize>> {
    let (yaml, body) = front_matter(src);
    let listed = properties(yaml.unwrap_or("")).into_iter().filter(|(k, _)| has_tags(k));
    let listed = listed.flat_map(|(_, values)| values).map(|v| {
        let name = v.trim_start_matches('#');
        let at = name.as_ptr() as usize - src.as_ptr() as usize;
        at..at + name.len()
    });
    let text = text_lines(src, body).flat_map(|(start, line)| {
        tag_ranges(line).into_iter().map(move |r| start + r.start + 1..start + r.end)
    });
    listed.chain(text).collect()
}

/// If `line` opens or closes a fenced code block, returns the fence character and its length.
pub fn fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

/// Byte ranges of inline code spans in one line, including the backticks.
pub fn code_spans(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let run = |from: usize| b[from..].iter().take_while(|c| **c == b'`').count();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let n = run(i);
        let mut j = i + n;
        let mut end = None;
        while j < b.len() {
            if b[j] == b'`' {
                let m = run(j);
                if m == n {
                    end = Some(j + m);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        match end {
            Some(e) => {
                out.push(i..e);
                i = e;
            }
            None => i += n,
        }
    }
    out
}

/// Finds `[[wikilinks]]` and `![[embeds]]` in a single line. Ranges are relative to the line.
pub fn wikilinks(line: &str) -> Vec<Link> {
    let code = code_spans(line);
    let (mut out, mut i) = (Vec::new(), 0);
    while let Some(p) = line[i..].find("[[") {
        let open = i + p;
        let Some(q) = line[open + 2..].find("]]") else {
            break;
        };
        let end = open + 2 + q + 2;
        let inner = &line[open + 2..end - 2];
        i = end;
        if inner.trim().is_empty() || code.iter().any(|c| c.contains(&open)) {
            continue;
        }
        let embed = line[..open].ends_with('!');
        // Inside tables the alias separator is written as `\|`.
        let (dest, alias) = match inner.split_once('|') {
            Some((d, a)) => (d.trim_end_matches('\\'), Some(a.trim().to_owned())),
            None => (inner, None),
        };
        let (target, heading) = match dest.split_once('#') {
            Some((t, h)) => (t, Some(h.trim().to_owned())),
            None => (dest, None),
        };
        out.push(Link {
            target: target.trim().to_owned(),
            heading,
            alias,
            embed,
            range: (if embed { open - 1 } else { open })..end,
        });
    }
    out
}

/// The address in what follows `[text](`, without a title and angle brackets.
fn address(rest: &str) -> Option<Range<usize>> {
    let from = rest.len() - rest.trim_start().len();
    if rest[from..].starts_with('<') {
        return Some(from + 1..rest.find('>')?);
    }
    let mut depth = 0;
    let end = rest[from..].find(|c: char| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        c.is_whitespace() || depth < 0
    })?;
    // Without the parenthesis at the end this is only text.
    rest[from + end..].contains(')').then_some(from..from + end)
}

/// Finds `[text](note.md)` links that point inside the vault.
fn relative_links(line: &str) -> Vec<Link> {
    let code = code_spans(line);
    let (mut out, mut i) = (Vec::new(), 0);
    while let Some(p) = line[i..].find("](") {
        let start = i + p + 2;
        let Some(address) = address(&line[start..]) else {
            i = start;
            continue;
        };
        let address = start + address.start..start + address.end;
        i = address.end;
        let raw = &line[address.clone()];
        if raw.is_empty()
            || raw.contains("://")
            || raw.starts_with("mailto:")
            || code.iter().any(|c| c.contains(&start))
        {
            continue;
        }
        let (target, heading) = match raw.split_once('#') {
            Some((t, h)) => (t, Some(percent_decode(h))),
            None => (raw, None),
        };
        let open = line[..start - 2].rfind('[').unwrap_or(start - 2);
        out.push(Link {
            target: percent_decode(target),
            heading,
            alias: None,
            embed: line[..open].ends_with('!'),
            range: address,
        });
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Byte ranges of `#tags` in a single line, including the `#`.
pub fn tag_ranges(line: &str) -> Vec<Range<usize>> {
    let code = code_spans(line);
    let links = wikilinks(line);
    let mut out = Vec::new();
    let mut prev: Option<char> = None;
    for (i, c) in line.char_indices() {
        let boundary = prev.is_none_or(|p| p.is_whitespace() || p == '(' || p == ',')
            // This is where a link such as [text](#heading) leads.
            && !line[..i].ends_with("](");
        prev = Some(c);
        if c != '#' || !boundary {
            continue;
        }
        let body = &line[i + 1..];
        let len = body
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')))
            .unwrap_or(body.len());
        let tag = &body[..len];
        let skip =
            code.iter().any(|r| r.contains(&i)) || links.iter().any(|l| l.range.contains(&i));
        // A tag needs at least one character that is not a digit.
        if !skip && tag.chars().any(|c| !c.is_ascii_digit()) {
            out.push(i..i + 1 + len);
        }
    }
    out
}

/// Parses `- [ ] text`, returning the byte offset of the mark and the mark itself.
pub fn task_mark(line: &str) -> Option<(usize, char)> {
    let mut t = line.trim_start_matches([' ', '\t', '>']);
    if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        t = r;
    } else {
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        t = t[digits..].strip_prefix(['.', ')'])?;
    }
    let body = t.strip_prefix(' ')?.trim_start();
    let inner = body.strip_prefix('[')?;
    let mark = inner.chars().next()?;
    let rest = inner[mark.len_utf8()..].strip_prefix(']')?;
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (line.len() - inner.len(), mark))
}

pub fn heading_level(line: &str) -> Option<u8> {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    ((1..=6).contains(&n) && line[n..].starts_with([' ', '\t'])).then_some(n as u8)
}

pub fn analyze(src: &str) -> Analysis {
    let mut a = Analysis::default();
    let (yaml, body) = front_matter(src);
    for (key, values) in yaml.map(properties).unwrap_or_default() {
        if has_tags(key) {
            let tags = values.iter().map(|v| v.trim_start_matches('#').to_owned());
            a.tags.extend(tags);
        } else if key == "aliases" || key == "alias" {
            a.aliases.extend(values.into_iter().map(str::to_owned));
        }
    }
    // Properties can link to notes too.
    let mut pos = src.find('\n').map_or(0, |i| i + 1);
    for line in yaml.unwrap_or("").split_inclusive('\n') {
        for mut link in wikilinks(line) {
            link.range = link.range.start + pos..link.range.end + pos;
            a.links.push(link);
        }
        pos += line.len();
    }
    for (start, line) in text_lines(src, body) {
        if let Some(level) = heading_level(line) {
            a.headings.push(Heading {
                level,
                text: line[level as usize..].trim().trim_end_matches('#').trim().to_owned(),
                offset: start,
            });
        }
        if let Some((m, mark)) = task_mark(line) {
            a.tasks.push(Task { mark: start + m, done: mark != ' ' });
        }
        for mut link in wikilinks(line).into_iter().chain(relative_links(line)) {
            link.range = link.range.start + start..link.range.end + start;
            a.links.push(link);
        }
        a.tags.extend(tag_ranges(line).into_iter().map(|r| line[r.start + 1..r.end].to_owned()));
    }
    let mut seen = HashSet::new();
    a.tags.retain(|t| seen.insert(t.to_lowercase()));
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wikilink_forms() {
        let l = wikilinks("a [[Note]] b ![[Dir/Pic.png|200]] [[N#Part one|alias]] `[[no]]`");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].target, "Note");
        assert!(l[1].embed && l[1].alias.as_deref() == Some("200"));
        assert_eq!(l[2].heading.as_deref(), Some("Part one"));
        assert_eq!(l[2].alias.as_deref(), Some("alias"));
    }

    #[test]
    fn links_to_headings_are_no_tags() {
        assert_eq!(analyze("[up](#top) (#yes)").tags, ["yes"]);
    }

    #[test]
    fn the_places_of_tags_are_known() {
        let src = "---\ntags: [one, \"#two\"]\nother: [one]\ntag:\n  - th/ree\n---\n#one `#no`\n```\n#no\n```\nand #\u{17c}\u{f3} [[A#b]]";
        let names: Vec<_> = tag_names(src).into_iter().map(|r| &src[r]).collect();
        assert_eq!(names, ["one", "two", "th/ree", "one", "\u{17c}\u{f3}"]);
        assert_eq!(analyze(src).tags, ["one", "two", "th/ree", "\u{17c}\u{f3}"]);
        assert!(tag_names("").is_empty());
    }

    #[test]
    fn tags_ignore_code_numbers_and_headings() {
        let a = analyze(
            "---\ntags: [one, two]\n---\n# Title\n#three #123 a#b `#no`\n```\n#no\n```\n#za\u{17c}\u{f3}\u{142}\u{107}/x",
        );
        assert_eq!(a.tags, ["one", "two", "three", "za\u{17c}\u{f3}\u{142}\u{107}/x"]);
        assert_eq!(a.headings.len(), 1);
    }

    #[test]
    fn finds_tasks() {
        let s = "- [ ] a\n  1. [x] b\n- [] no\n- [link](x.md)";
        let t = analyze(s).tasks;
        assert_eq!(t.iter().map(|t| t.done).collect::<Vec<_>>(), [false, true]);
        assert_eq!(t.iter().map(|t| t.mark).collect::<Vec<_>>(), [3, 14]);
    }

    #[test]
    fn relative_links_are_decoded_and_external_skipped() {
        let a = analyze("[a](My%20Note.md#Top) [b](https://x.y) ![p](img.png)");
        let targets: Vec<_> = a.links.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, ["My Note.md", "img.png"]);
        assert!(a.links[1].embed);
    }

    #[test]
    fn unclosed_front_matter_is_body() {
        assert_eq!(front_matter("---\na: b\n"), (None, 0));
        assert_eq!(front_matter("---\na: b\n---\nx"), (Some("a: b\n"), 13));
    }
}
