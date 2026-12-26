//! Keeps what notes looked like before they were changed, outside of the vault.
//!
//! Every note has a folder named like its path in the vault, with one Markdown file for each
//! version. The name is the time (UTC) from which the note looked like that. This way, versions
//! can be found and read without Flint.

use chrono::{DateTime, Local, NaiveDateTime, TimeDelta, Utc};
use similar::{ChangeTag, TextDiff};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

/// While a note is being written, a version is kept this often.
const PAUSE: TimeDelta = TimeDelta::minutes(5);
const NAME: &str = "%Y%m%d-%H%M%S";
const MOST: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub time: DateTime<Utc>,
    pub file: PathBuf,
}

fn folder(state: &Path, note: &Path) -> PathBuf {
    state.join("history").join(note)
}

/// Older versions of a note, the newest first.
pub fn versions(state: &Path, note: &Path) -> Vec<Version> {
    let files = fs::read_dir(folder(state, note)).into_iter().flatten().filter_map(Result::ok);
    let version = |file: PathBuf| {
        let name = file.file_stem()?.to_string_lossy().into_owned();
        let time = NaiveDateTime::parse_from_str(&name, NAME).ok()?.and_utc();
        file.is_file().then_some(Version { time, file })
    };
    let mut all: Vec<Version> = files.filter_map(|f| version(f.path())).collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.time));
    all
}

/// Versions that are not needed any more: of old ones, one for each hour or day is enough.
fn surplus(all: &[Version], now: DateTime<Utc>) -> Vec<&Version> {
    let slot = |v: &Version| {
        let (age, at) = (now - v.time, v.time.timestamp());
        match age {
            _ if age < TimeDelta::days(1) => (0, at),
            _ if age < TimeDelta::days(30) => (1, at / 3600),
            _ => (2, at / 86400),
        }
    };
    let last = all.len().saturating_sub(1);
    let spare = |i: usize| i < last && (i >= MOST || i > 0 && slot(&all[i]) == slot(&all[i - 1]));
    // The very first version always stays.
    all.iter().enumerate().filter(|(i, _)| spare(*i)).map(|(_, v)| v).collect()
}

/// Keeps a text that is about to be replaced. `time` is when it was written. Unless this has to
/// be kept `always`, texts that follow each other quickly are left out.
pub fn keep(
    state: &Path,
    note: &Path,
    text: &str,
    time: DateTime<Utc>,
    always: bool,
) -> io::Result<()> {
    if text.trim().is_empty() {
        return Ok(());
    }
    let all = versions(state, note);
    if let Some(last) = all.first() {
        let soon = (time - last.time).abs() < PAUSE;
        if soon && !always || fs::read_to_string(&last.file).is_ok_and(|t| t == text) {
            return Ok(());
        }
    }
    let dir = folder(state, note);
    fs::create_dir_all(&dir)?;
    let mut time = time;
    let mut file = dir.join(format!("{}.md", time.format(NAME)));
    while file.exists() {
        time += TimeDelta::seconds(1);
        file = dir.join(format!("{}.md", time.format(NAME)));
    }
    fs::write(file, text)?;
    surplus(&all, Utc::now()).iter().try_for_each(|v| fs::remove_file(&v.file))
}

/// Lets the versions follow a note or folder that was moved.
pub fn moved(state: &Path, from: &Path, to: &Path) -> io::Result<()> {
    fn merge(from: &Path, to: &Path) -> io::Result<()> {
        if !to.exists() {
            fs::create_dir_all(to.parent().unwrap_or(to))?;
            return fs::rename(from, to);
        }
        // Something else had this name before.
        for entry in fs::read_dir(from)? {
            let entry = entry?.path();
            let place = to.join(entry.file_name().unwrap_or_default());
            if entry.is_dir() { merge(&entry, &place)? } else { fs::rename(&entry, &place)? }
        }
        fs::remove_dir(from)
    }
    let from = folder(state, from);
    if from.is_dir() { merge(&from, &folder(state, to)) } else { Ok(()) }
}

/// Removes the versions of a note, or of everything in a folder.
pub fn forget(state: &Path, note: &Path) -> io::Result<()> {
    let dir = folder(state, note);
    if note.as_os_str().is_empty() || !dir.is_dir() { Ok(()) } else { fs::remove_dir_all(dir) }
}

/// When something was, the way people say it.
pub fn when(time: DateTime<Utc>, now: DateTime<Local>) -> String {
    let time = time.with_timezone(&Local);
    let days = (now.date_naive() - time.date_naive()).num_days();
    let clock = time.format("%H:%M");
    match days {
        0 => format!("Today, {clock}"),
        1 => format!("Yesterday, {clock}"),
        2..7 => format!("{}, {clock}", time.format("%A")),
        _ if days < 300 => format!("{}, {clock}", time.format("%-d %B")),
        _ => format!("{}", time.format("%-d %B %Y")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Same,
    Removed,
    Added,
    /// Stands for lines that are the same and were left out.
    Gap,
}

/// A line of a comparison. Parts that make the difference are marked.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: Kind,
    pub parts: Vec<(bool, String)>,
}

/// What changed between two texts, with a few lines around it.
pub fn compare(old: &str, new: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let diff = TextDiff::configure().timeout(Duration::from_millis(500)).diff_lines(old, new);
    for (i, group) in diff.grouped_ops(2).iter().enumerate() {
        let start = group.first().map_or(0, |op| op.new_range().start);
        if i > 0 || start > 0 {
            out.push(Line { kind: Kind::Gap, parts: Vec::new() });
        }
        for change in group.iter().flat_map(|op| diff.iter_inline_changes(op)) {
            let kind = match change.tag() {
                ChangeTag::Equal => Kind::Same,
                ChangeTag::Delete => Kind::Removed,
                ChangeTag::Insert => Kind::Added,
            };
            let parts = change.values().iter();
            let parts = parts.map(|(on, s)| (*on, s.trim_end_matches(['\n', '\r']).to_owned()));
            out.push(Line { kind, parts: parts.filter(|p| !p.1.is_empty()).collect() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn dir(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("flint-{}-past-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn texts(state: &Path, note: &str) -> Vec<String> {
        let all = versions(state, Path::new(note));
        all.iter().map(|v| fs::read_to_string(&v.file).unwrap()).collect()
    }

    #[test]
    fn versions_are_kept_now_and_then() {
        let d = dir("keep");
        let start = Utc::now() - TimeDelta::hours(2);
        let keep = |text: &str, minute: i64, always: bool| {
            let time = start + TimeDelta::minutes(minute);
            super::keep(&d.0, Path::new("a/N.md"), text, time, always).unwrap();
        };
        keep("one", 0, false);
        keep("two", 1, false);
        keep("three", 6, false);
        keep("three", 20, false);
        keep("  \n", 30, true);
        keep("four", 7, true);
        keep("five", 7, true);
        assert_eq!(texts(&d.0, "a/N.md"), ["five", "four", "three", "one"]);
        moved(&d.0, Path::new("a"), Path::new("b/c")).unwrap();
        assert_eq!(texts(&d.0, "a/N.md").len() + texts(&d.0, "b/c/N.md").len(), 4);
        // The name may have been used before by another note.
        keep("new", 40, false);
        moved(&d.0, Path::new("a/N.md"), Path::new("b/c/N.md")).unwrap();
        assert_eq!(texts(&d.0, "b/c/N.md")[0], "new");
        moved(&d.0, Path::new("unknown.md"), Path::new("x.md")).unwrap();
        forget(&d.0, Path::new("")).unwrap();
        assert_eq!(texts(&d.0, "b/c/N.md").len(), 5);
        forget(&d.0, Path::new("b")).unwrap();
        assert!(texts(&d.0, "b/c/N.md").is_empty());
    }

    #[test]
    fn old_versions_get_fewer() {
        let now = Utc.with_ymd_and_hms(2026, 6, 30, 12, 0, 0).unwrap();
        let at = |minutes: i64| Version {
            time: now - TimeDelta::minutes(minutes),
            file: PathBuf::from(minutes.to_string()),
        };
        let day = 24 * 60;
        let all: Vec<_> = [
            5,
            10,
            2 * day + 1,
            2 * day + 11,
            2 * day + 70,
            90 * day,
            90 * day + 60,
            90 * day + 90,
        ]
        .map(at)
        .into();
        let gone: Vec<_> = surplus(&all, now).iter().map(|v| v.file.clone()).collect();
        // One of the two that share an hour, and one of those that share a day. The first stays.
        assert_eq!(gone, [PathBuf::from("2891"), PathBuf::from("129660")]);
        let many: Vec<_> = (0..MOST as i64 + 50).map(|i| at(i * day)).collect();
        assert_eq!(surplus(&many, now).len(), 49);
    }

    #[test]
    fn comparisons_point_out_words() {
        let old = "a\nb\nc\nd\ne\nthe quick fox jumps\nf\n";
        let new = "a\nb\nc\nd\ne\nthe slow fox jumps\nf\nlast\n";
        let lines = compare(old, new);
        let show = |l: &Line| {
            let parts =
                l.parts.iter().map(|(on, s)| if *on { format!("[{s}]") } else { s.clone() });
            format!("{:?} {}", l.kind, parts.collect::<String>())
        };
        let shown: Vec<_> = lines.iter().map(show).collect();
        assert_eq!(
            shown,
            [
                "Gap ",
                "Same d",
                "Same e",
                "Removed the [quick] fox jumps",
                "Added the [slow] fox jumps",
                "Same f",
                "Added last"
            ]
        );
        assert!(compare(old, old).is_empty());
    }

    #[test]
    fn times_are_said_like_people_do() {
        let now = Local.with_ymd_and_hms(2026, 7, 10, 9, 30, 0).unwrap();
        let ago = |h: i64| when((now - TimeDelta::hours(h)).with_timezone(&Utc), now);
        assert_eq!(ago(1), "Today, 08:30");
        assert_eq!(ago(10), "Yesterday, 23:30");
        assert_eq!(ago(24 * 3), "Tuesday, 09:30");
        assert_eq!(ago(24 * 20), "20 June, 09:30");
        assert_eq!(ago(24 * 400), "5 June 2025");
    }
}
