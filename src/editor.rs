//! Source editing: Markdown styling for the text editor and pure text transformations.

use crate::md;
use crate::theme::{self, Palette};
use eframe::egui::{Color32, Stroke, TextFormat, text::LayoutJob};
use std::ops::Range;

const BOLD: u16 = 1;
const ITALIC: u16 = 2;
const STRIKE: u16 = 4;
const CODE: u16 = 8;
const MARK: u16 = 16;
const SYNTAX: u16 = 32;
const LINK: u16 = 64;
const TAG: u16 = 128;

/// Styles Markdown source. The text itself is unchanged, so cursor positions stay exact.
pub fn highlight(src: &str, size: f32, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut open: Option<(char, usize)> = None;
    let (_, body) = md::front_matter(src);
    if body > 0 {
        job.append(&src[..body], 0.0, theme::mono(size * 0.88, p.muted));
    }
    for raw in src[body..].split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let fence = md::fence(line);
        if fence.is_some() || open.is_some() {
            let color = if fence.is_some() { p.faint } else { p.text };
            job.append(raw, 0.0, theme::mono(size * 0.9, color));
            match (open, fence) {
                (None, f) => open = f,
                (Some((c, n)), Some((fc, fnum))) if c == fc && fnum >= n => open = None,
                _ => {}
            }
            continue;
        }
        let level = md::heading_level(line);
        let scale = level.map_or(1.0, heading_scale);
        let base = if level.is_some() { 650.0 } else { 400.0 };
        let done = md::task_mark(line).is_some_and(|(_, c)| c != ' ');
        let flags = inline_flags(line, level);
        let mut i = 0;
        while i < line.len() {
            let f = flags[i];
            let end = (i..line.len()).find(|j| flags[*j] != f).unwrap_or(line.len());
            job.append(&line[i..end], 0.0, format(f, size * scale, base, done, p));
            i = end;
        }
        let tail = &raw[line.len()..];
        if !tail.is_empty() || line.is_empty() {
            job.append(tail, 0.0, theme::text(size * scale, 400.0, false, p.text));
        }
    }
    if job.sections.is_empty() {
        job.append("", 0.0, theme::text(size, 400.0, false, p.text));
    }
    job
}

pub fn heading_scale(level: u8) -> f32 {
    [1.75, 1.45, 1.25, 1.12, 1.05, 1.0][(level.clamp(1, 6) - 1) as usize]
}

fn format(f: u16, size: f32, base: f32, done: bool, p: &Palette) -> TextFormat {
    let has = |x: u16| f & x != 0;
    let color: Color32 = match () {
        _ if has(SYNTAX) => p.faint,
        _ if has(LINK) || has(TAG) => p.accent,
        _ if done => p.faint,
        _ => p.text,
    };
    let mut t = if has(CODE) {
        let mut t = theme::mono(size * 0.9, color);
        t.line_height = Some((size * 1.55).round());
        t
    } else {
        theme::text(size, if has(BOLD) { 700.0 } else { base }, has(ITALIC), color)
    };
    if has(CODE) {
        t.background = p.inset;
    }
    if has(MARK) {
        t.background = p.mark;
    }
    if (has(STRIKE) || done) && !has(SYNTAX) {
        t.strikethrough = Stroke::new(1.0, color);
    }
    t
}

fn set(flags: &mut [u16], r: Range<usize>, f: u16) {
    flags[r].iter_mut().for_each(|x| *x |= f);
}

fn inline_flags(line: &str, level: Option<u8>) -> Vec<u16> {
    let mut f = vec![0u16; line.len()];
    for r in md::code_spans(line) {
        set(&mut f, r, CODE);
    }
    for l in md::wikilinks(line) {
        let open = l.range.start + if l.embed { 3 } else { 2 };
        set(&mut f, l.range.start..open, SYNTAX);
        set(&mut f, open..l.range.end - 2, LINK);
        set(&mut f, l.range.end - 2..l.range.end, SYNTAX);
    }
    for r in md::tag_ranges(line) {
        set(&mut f, r, TAG);
    }
    // [text](destination)
    let mut i = 0;
    while let Some(p) = line[i..].find("](") {
        let mid = i + p;
        let Some(end) = line[mid..].find(')').map(|e| mid + e + 1) else { break };
        let clean = |f: &[u16]| f[mid] == 0;
        if let Some(open) = line[i..mid].rfind('[').map(|o| i + o).filter(|_| clean(&f)) {
            set(&mut f, open..open + 1, SYNTAX);
            set(&mut f, open + 1..mid, LINK);
            set(&mut f, mid..end, SYNTAX);
        }
        i = end;
    }
    for (m, style) in [("**", BOLD), ("__", BOLD), ("~~", STRIKE), ("==", MARK)] {
        emphasize(line, m, style, &mut f);
    }
    emphasize(line, "*", ITALIC, &mut f);
    emphasize(line, "_", ITALIC, &mut f);

    if let Some(n) = level {
        set(&mut f, 0..n as usize, SYNTAX);
    } else if let Some((mark, _)) = md::task_mark(line) {
        let end = line[mark..].find(']').map_or(line.len(), |e| mark + e + 1);
        f[..end].fill(SYNTAX);
    } else if let Some(n) = list_marker(line) {
        f[..n].fill(SYNTAX);
    }
    f
}

/// Applies `style` between matching markers that are not part of code, links or longer markers.
fn emphasize(line: &str, m: &str, style: u16, f: &mut [u16]) {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let mut open: Option<usize> = None;
    let mut i = 0;
    while let Some(at) = line[i..].find(m).map(|x| i + x) {
        let end = at + m.len();
        i = end;
        if f[at..end].iter().any(|x| x & (CODE | SYNTAX | LINK | TAG) != 0) {
            continue;
        }
        let (before, after) = (line[..at].chars().next_back(), line[end..].chars().next());
        let closes = before.is_some_and(|c| !c.is_whitespace());
        let opens = after.is_some_and(|c| !c.is_whitespace());
        let inside_word = m.starts_with('_') && word(before) && word(after);
        match open {
            Some(o) if closes && at > o + m.len() && !inside_word => {
                set(f, o..o + m.len(), SYNTAX);
                set(f, at..end, SYNTAX);
                set(f, o + m.len()..at, style);
                open = None;
            }
            None if opens && !inside_word => open = Some(at),
            _ => {}
        }
    }
}

/// Length of the indentation, quote and list marker at the start of a line.
fn list_marker(line: &str) -> Option<usize> {
    let body = line.trim_start_matches([' ', '\t', '>']);
    let lead = line.len() - body.len();
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &body[digits..];
    let ok =
        if digits > 0 { rest.starts_with(['.', ')']) } else { rest.starts_with(['-', '*', '+']) };
    if ok && rest[1..].starts_with(' ') {
        Some(lead + digits + 2)
    } else {
        (line.trim_start().starts_with('>')).then_some(lead)
    }
}

pub fn line_range(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// Handles Enter inside a list or quote. Returns the new cursor, or `None` for a plain newline.
pub fn enter(text: &mut String, at: usize) -> Option<usize> {
    let r = line_range(text, at);
    let line = &text[r.clone()];
    let mut end = list_marker(line)?;
    let task = md::task_mark(line);
    if let Some((mark, _)) = task {
        end = (mark + line[mark..].find(']')? + 2).min(line.len());
    }
    if at < r.start + end {
        return None;
    }
    if line[end..].trim().is_empty() {
        // Enter on an empty item ends the list.
        text.replace_range(r.clone(), "");
        return Some(r.start);
    }
    let marker = &line[..list_marker(line)?];
    let body = marker.trim_start_matches([' ', '\t', '>']);
    let lead = &marker[..marker.len() - body.len()];
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let next = match body[..digits].parse::<u64>() {
        Ok(n) => format!("{lead}{}{}", n.saturating_add(1), &body[digits..]),
        Err(_) => marker.to_owned(),
    };
    let insert = format!("\n{next}{}", if task.is_some() { "[ ] " } else { "" });
    text.insert_str(at, &insert);
    Some(at + insert.len())
}

/// Adds or removes a marker such as `**` around a selection. Returns the new selection.
pub fn wrap(text: &mut String, sel: Range<usize>, m: &str) -> Range<usize> {
    let n = m.len();
    if text[..sel.start].ends_with(m) && text[sel.end..].starts_with(m) {
        text.replace_range(sel.end..sel.end + n, "");
        text.replace_range(sel.start - n..sel.start, "");
        return sel.start - n..sel.end - n;
    }
    text.insert_str(sel.end, m);
    text.insert_str(sel.start, m);
    sel.start + n..sel.end + n
}

/// Turns the current line into a task, or toggles it if it already is one.
pub fn toggle_line_task(text: &mut String, at: usize) -> usize {
    let r = line_range(text, at);
    let line = text[r.clone()].to_owned();
    if let Some((mark, _)) = md::task_mark(&line) {
        md::toggle_task(text, r.start + mark);
        return at;
    }
    let body = line.trim_start_matches([' ', '\t', '>']);
    let lead = line.len() - body.len();
    let (pos, insert) = match list_marker(&line) {
        Some(n) if n > lead => (n, "[ ] "),
        _ => (lead, "- [ ] "),
    };
    text.insert_str(r.start + pos, insert);
    if at >= r.start + pos { at + insert.len() } else { at }
}

/// If the cursor is inside an unfinished `[[link`, returns where the name starts and what is typed.
pub fn link_query(text: &str, at: usize) -> Option<(usize, &str)> {
    let start = line_range(text, at).start;
    let before = &text[start..at];
    let open = before.rfind("[[")? + 2;
    let query = &before[open..];
    (!query.contains("]]") && !query.contains(['|', '#'])).then_some((start + open, query))
}

/// The link destination under the cursor, for following links from the editor.
pub fn link_at(text: &str, at: usize) -> Option<md::Link> {
    let r = line_range(text, at);
    let at = at - r.start;
    md::analyze(&text[r]).links.into_iter().find(|l| l.range.start <= at && at <= l.range.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press_enter(s: &str) -> Option<String> {
        let mut t = s.to_owned();
        enter(&mut t, s.len()).map(|c| {
            t.insert(c, '|');
            t
        })
    }

    #[test]
    fn enter_continues_and_ends_lists() {
        assert_eq!(press_enter("- a").as_deref(), Some("- a\n- |"));
        assert_eq!(press_enter("  9. a").as_deref(), Some("  9. a\n  10. |"));
        assert_eq!(press_enter("- [x] a").as_deref(), Some("- [x] a\n- [ ] |"));
        assert_eq!(press_enter("> q").as_deref(), Some("> q\n> |"));
        assert_eq!(press_enter("x\n- [ ] ").as_deref(), Some("x\n|"));
        assert_eq!(press_enter("plain"), None);
    }

    #[test]
    fn wrap_round_trips_unicode() {
        let mut t = "a \u{17c}\u{f3}\u{142}w b".to_owned();
        let sel = 2..2 + "\u{17c}\u{f3}\u{142}w".len();
        let inner = wrap(&mut t, sel.clone(), "**");
        assert_eq!(&t[inner.clone()], "\u{17c}\u{f3}\u{142}w");
        assert_eq!(wrap(&mut t, inner, "**"), sel);
    }

    #[test]
    fn line_tasks_are_created_and_toggled() {
        let mut t = "- buy".to_owned();
        assert_eq!(toggle_line_task(&mut t, 5), 9);
        assert_eq!(t, "- [ ] buy");
        toggle_line_task(&mut t, 9);
        assert_eq!(t, "- [x] buy");
    }

    #[test]
    fn highlighting_preserves_every_byte() {
        let src = "---\na: b\n---\n# H **b**\n- [x] _i_ ==m== `c**` [[N|a]] [t](u) #tag \u{17c}*\u{f3}*\r\n```rs\nx\n```\n\n~~s~~ snake_case_name";
        let job = highlight(src, 15.0, &Palette::new(true, [176, 136, 249], 1.0));
        assert_eq!(job.text, src);
        let mut end = 0;
        for s in &job.sections {
            assert_eq!(s.byte_range.start.0, end);
            end = s.byte_range.end.0;
        }
        assert_eq!(end, src.len());
    }

    #[test]
    fn finds_link_being_typed() {
        assert_eq!(link_query("see [[Ab", 8), Some((6, "Ab")));
        assert_eq!(link_query("see [[Ab]] c", 12), None);
        assert_eq!(link_at("x [[A]] y", 4).unwrap().target, "A");
    }
}
