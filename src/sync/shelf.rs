//! A folder that is compared with one on another device, and changed without losing anything.
//! Nothing is touched that is different from what was expected, and what is replaced or removed
//! is kept: notes with their older versions, everything else in the trash.

use super::wire::Refusal;
use crate::history;
use crate::moves::trash_place;
use crate::vault::{alone, is_note, occupied, write_atomic};
use blake2::digest::consts::{U20, U32};
use blake2::{Blake2b, Digest};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Other programs write large files in many steps, and until this long after the last of them
/// they are left alone. Notes are written at once, so only empty ones wait.
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 60 } else { 2000 });
/// Files that another program is still writing are looked at again after this.
pub const SOON: Duration = Duration::from_millis(if cfg!(test) { 70 } else { 2500 });
/// Files of this size are not read again after Flint wrote them itself.
const LARGE: u64 = 1 << 20;

/// Stands for what is in a file. Two files with the same sum are the same.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Sum([u8; 20]);

impl Sum {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Blake2b::<U20>::digest(bytes).into())
    }

    /// Reads everything there is, and tells how much that was.
    fn read(from: &mut impl Read) -> io::Result<(Self, u64)> {
        let mut hash = Blake2b::<U20>::new();
        let mut buf = vec![0; 1 << 16];
        let mut size = 0;
        loop {
            match from.read(&mut buf) {
                Ok(0) => return Ok((Self(hash.finalize().into()), size)),
                Ok(n) => {
                    hash.update(&buf[..n]);
                    size += n as u64;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

impl fmt::Display for Sum {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for Sum {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl From<Sum> for String {
    fn from(sum: Sum) -> Self {
        sum.to_string()
    }
}

impl TryFrom<String> for Sum {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let mut out = [0; 20];
        if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("This is not a sum");
        }
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| "Not a sum")?;
        }
        Ok(Self(out))
    }
}

/// A secret made out of several parts.
pub fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Blake2b::<U32>::new();
    parts.iter().for_each(|p| hash.update(p));
    hash.finalize().into()
}

/// What is known about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub sum: Sum,
    pub size: u64,
    /// When it was changed, in milliseconds since 1970.
    pub time: u64,
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Is different after every change to a file, as far as the system can tell.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    written: i128,
    /// Unlike the time of writing, programs cannot choose this one.
    changed: i128,
    file: u64,
}

impl Stamp {
    fn of(meta: &Metadata) -> Self {
        let since =
            |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i128);
        let written = meta.modified().map_or(0, since);
        #[cfg(unix)]
        let (changed, file) = {
            use std::os::unix::fs::MetadataExt;
            (i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()), meta.ino())
        };
        #[cfg(not(unix))]
        let (changed, file) = (written, 0);
        Self { size: meta.len(), written, changed, file }
    }

    /// How long ago the last change was, unless that is in the future.
    fn age(&self) -> Option<Duration> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos() as i128;
        u64::try_from(now - self.changed).ok().map(Duration::from_nanos)
    }

    /// Two changes right after each other can have the same time. Only after a moment is it
    /// certain that the next one will have another.
    fn settled(&self) -> bool {
        self.age().is_some_and(|a| a > Duration::from_millis(100))
    }

    /// What stays until somebody writes into the file, whatever its name is.
    fn body(&self) -> (u64, i128, u64) {
        (self.size, self.written, self.file)
    }

    /// Whether nobody wrote into the file. A second name for it is no difference.
    fn same(&self, other: &Self) -> bool {
        self.body() == other.body()
    }
}

/// Files that are gone are no error.
pub fn there<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(t) => Ok(Some(t)),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Where a file may be: in the folder and not hidden. Other devices could say anything.
pub fn inside(path: &str) -> Option<&Path> {
    let bad = |part: &str| {
        let odd = |c: char| c.is_control() || cfg!(windows) && "\\:<>\"|?*".contains(c);
        part.is_empty()
            || part.starts_with('.')
            || part.contains(odd)
            || cfg!(windows) && part.ends_with(['.', ' '])
    };
    (path.len() < 4000 && !path.split('/').any(bad)).then(|| Path::new(path))
}

fn allowed(path: &str) -> io::Result<&Path> {
    let no = || io::Error::new(ErrorKind::InvalidInput, "This name is not possible here");
    inside(path).ok_or_else(no)
}

/// Things that are there, but nobody can tell what is in them. They must never count as gone.
/// There is a reason next to those that are left alone for good, and none next to files that are
/// only being written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Unclear(pub BTreeMap<String, String>);

impl Unclear {
    /// Whether this is about a file, or about a folder that it is in.
    pub fn covers(&self, path: &str) -> bool {
        let folders = path.match_indices('/').map(|(i, _)| &path[..i]);
        !self.0.is_empty() && folders.chain([path]).any(|p| self.0.contains_key(p))
    }

    /// Whether somebody is writing files right now.
    pub fn busy(&self) -> bool {
        self.0.values().any(String::is_empty)
    }

    /// What is left alone, and why.
    pub fn problems(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter().filter(|(_, why)| !why.is_empty())
    }
}

/// A path in the way it is written on every system.
fn slashed(path: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = path.iter().map(|p| p.to_str()).collect();
    parts.map(|p| p.join("/"))
}

/// What is in the folder.
#[derive(Default)]
pub struct Found {
    pub files: BTreeMap<String, Entry>,
    pub unclear: Unclear,
    pub folders: Vec<PathBuf>,
}

/// A file that is not in its place yet. It goes away again unless it is put there.
pub struct Draft {
    pub path: PathBuf,
    file: Option<File>,
    pub entry: Entry,
}

impl Draft {
    pub fn bytes(&self) -> io::Result<Vec<u8>> {
        fs::read(&self.path)
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        self.file = None;
        let _ = fs::remove_file(&self.path);
    }
}

/// Takes a file from a line and writes it into a folder. The outer error says that nothing more can
/// be read from there, and the inner one that this disk is in trouble.
pub fn draft(
    root: &Path,
    path: &str,
    from: &mut impl Read,
    size: u64,
    time: u64,
) -> io::Result<io::Result<Draft>> {
    let mut made = blank(root, path);
    let mut hash = Blake2b::<U20>::new();
    let mut buf = vec![0; size.clamp(1, 1 << 16) as usize];
    let mut left = size;
    while left > 0 {
        let most = left.min(buf.len() as u64) as usize;
        let n = match from.read(&mut buf[..most]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hash.update(&buf[..n]);
        left -= n as u64;
        // The rest has to be read in any case, because something else comes after it.
        if let Ok(Draft { file: Some(file), .. }) = &mut made
            && let Err(e) = file.write_all(&buf[..n])
        {
            made = Err(e);
        }
    }
    let finish = |mut draft: Draft| {
        let when = UNIX_EPOCH + Duration::from_millis(time);
        draft.file.as_ref().map_or(Ok(()), |f| f.set_modified(when))?;
        draft.entry = Entry { sum: Sum(hash.finalize().into()), size, time };
        Ok(draft)
    };
    Ok(made.and_then(finish))
}

/// An empty file next to where it will go, or as close as the folders that exist allow.
fn blank(root: &Path, path: &str) -> io::Result<Draft> {
    let mut dir = root.to_owned();
    for part in allowed(path)?.parent().into_iter().flatten() {
        let next = dir.join(part);
        if !fs::symlink_metadata(&next).is_ok_and(|m| m.is_dir()) {
            break;
        }
        dir = next;
    }
    let number = DRAFTS.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{DRAFT}{}-{number}{PART}", std::process::id()));
    let file = Some(File::options().write(true).create_new(true).open(&path)?);
    Ok(Draft { path, file, entry: Entry { sum: Sum([0; 20]), size: 0, time: 0 } })
}

/// Makes sure that contents are still there after the power went out. Doing this for several files
/// at once takes hardly longer than for one.
pub fn settle(drafts: &[&Draft]) -> Vec<io::Result<()>> {
    let sync = |d: &&Draft| d.file.as_ref().map_or(Ok(()), File::sync_all);
    let share = drafts.len().div_ceil(8).max(1);
    std::thread::scope(|s| {
        let work = |part| s.spawn(move || <[&Draft]>::iter(part).map(sync).collect::<Vec<_>>());
        let threads: Vec<_> = drafts.chunks(share).map(work).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

pub struct Shelf {
    pub root: PathBuf,
    /// Where older versions of notes are kept, if they are.
    state: Option<PathBuf>,
    /// Where it is written down what was in the files, so they are not all read again.
    notes: Option<PathBuf>,
    seen: HashMap<String, (Stamp, Entry)>,
    /// Folders in which something got another name.
    touched: BTreeSet<PathBuf>,
}

static DRAFTS: AtomicU64 = AtomicU64::new(0);

impl Shelf {
    pub fn open(root: &Path, state: Option<PathBuf>, notes: Option<PathBuf>) -> io::Result<Self> {
        let read = |p: &PathBuf| serde_json::from_slice(&fs::read(p).ok()?).ok();
        Ok(Self {
            root: crate::system::real(root)?,
            state,
            seen: notes.as_ref().and_then(read).unwrap_or_default(),
            notes,
            touched: BTreeSet::new(),
        })
    }

    /// Writes down what is known about the files. Without this, they are only read again.
    pub fn remember(&self) {
        if let (Some(path), Ok(text)) = (&self.notes, serde_json::to_string(&self.seen)) {
            let _ = path.parent().map(fs::create_dir_all);
            let _ = write_atomic(path, &text);
        }
    }

    /// Looks at every file.
    pub fn scan(&mut self) -> io::Result<Found> {
        let mut found = self.walk()?;
        // A folder that gets another name at this moment may not be seen in either place.
        for _ in 0..3 {
            let there = |p: &String| found.files.contains_key(p) || found.unclear.covers(p);
            if self.seen.keys().all(there) {
                break;
            }
            let again = self.walk()?;
            let same = again.files.keys().eq(found.files.keys());
            found = again;
            if same {
                break;
            }
        }
        self.seen.retain(|p, _| found.files.contains_key(p));
        Ok(found)
    }

    /// Files must not seem to be gone when they only cannot be read. So this tells what is unclear,
    /// and fails as a whole if not even that is known.
    fn walk(&mut self) -> io::Result<Found> {
        fs::read_dir(&self.root)?;
        let mut out = Found::default();
        let mut unclear = |path: String, why: &str| _ = out.unclear.0.insert(path, why.to_owned());
        let known: HashSet<_> = self.seen.values().map(|(s, _)| s.body()).collect();
        let walk = walkdir::WalkDir::new(&self.root).min_depth(1).into_iter();
        for entry in walk.filter_entry(|e| !hidden(e)) {
            let entry = match entry {
                Ok(e) => e,
                Err(e) if e.io_error().is_some_and(|e| e.kind() == ErrorKind::NotFound) => continue,
                Err(e) => {
                    let rel = e.path().and_then(|p| p.strip_prefix(&self.root).ok());
                    match rel.and_then(slashed).filter(|p| !p.is_empty()) {
                        Some(path) => unclear(path, "It cannot be read"),
                        None => return Err(e.into()),
                    }
                    continue;
                }
            };
            let rel = entry.path().strip_prefix(&self.root).unwrap_or(entry.path());
            if entry.file_type().is_dir() {
                out.folders.push(rel.to_owned());
                continue;
            }
            let path = match slashed(rel).filter(|p| inside(p).is_some()) {
                Some(path) => path,
                None => {
                    let shown = rel.to_string_lossy().replace(char::is_control, "?");
                    unclear(shown, "Its name is not possible on every device");
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                unclear(path, "It is a link to something else");
                continue;
            }
            if self.unfinished(&path, &entry, &known) {
                unclear(path, "");
                continue;
            }
            match self.look(&path) {
                Ok(Some(e)) => _ = out.files.insert(path, e),
                Ok(None) => {}
                Err(e) if e.kind() == ErrorKind::ResourceBusy => unclear(path, ""),
                Err(_) => unclear(path, "It cannot be read"),
            }
        }
        Ok(out)
    }

    /// Whether a file may still be written by another program. Notes are written at once, but some
    /// programs empty them before that. The system also calls it a change if a file only gets
    /// another name, but then its body is one of those that are known. What is in it is read again
    /// all the same, as programs can hide from its date that they wrote into it.
    fn unfinished(
        &self,
        path: &str,
        entry: &walkdir::DirEntry,
        known: &HashSet<(u64, i128, u64)>,
    ) -> bool {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { return false };
        let stamp = Stamp::of(&meta);
        if stamp.size > 0 && is_note(Path::new(path)) {
            return false;
        }
        // Not every system can tell files apart without their names.
        let renamed = stamp.file != 0 && known.contains(&stamp.body());
        !renamed
            && stamp.age().is_some_and(|a| a < PAUSE)
            && self.seen.get(path).is_none_or(|(s, _)| *s != stamp)
    }

    /// What a file is now. It is only read if it changed since the last time.
    pub fn look(&mut self, path: &str) -> io::Result<Option<Entry>> {
        Ok(self.stamped(path)?.map(|(_, e)| e))
    }

    fn stamped(&mut self, path: &str) -> io::Result<Option<(Stamp, Entry)>> {
        let full = self.root.join(path);
        for _ in 0..3 {
            let Some(meta) = there(fs::symlink_metadata(&full))? else { return Ok(None) };
            if !meta.is_file() {
                return Err(io::Error::other("This is not a file"));
            }
            let stamp = Stamp::of(&meta);
            if let Some((_, e)) = self.seen.get(path).filter(|(s, _)| *s == stamp) {
                return Ok(Some((stamp, *e)));
            }
            let settled = stamp.settled();
            let Some(mut file) = there(File::open(&full))? else { continue };
            let (sum, size) = Sum::read(&mut file)?;
            // What others are told about has to be there after the power went out as well. Older
            // changes were written to the disk by the system.
            if stamp.age().is_none_or(|a| a < Duration::from_secs(120)) {
                let _ = file.sync_all();
            }
            // It may have changed while it was read.
            let after = there(fs::symlink_metadata(&full))?.map(|m| Stamp::of(&m));
            if after != Some(stamp) || size != stamp.size {
                continue;
            }
            let entry = Entry { sum, size, time: meta.modified().map_or(0, millis) };
            if settled {
                self.seen.insert(path.to_owned(), (stamp, entry));
            } else {
                self.seen.remove(path);
            }
            return Ok(Some((stamp, entry)));
        }
        Err(io::Error::new(ErrorKind::ResourceBusy, "This file is being written"))
    }

    /// Makes the folders for a file. None of them may lead to somewhere else.
    fn room(&self, path: &Path) -> io::Result<PathBuf> {
        let mut dir = self.root.clone();
        for part in path.parent().into_iter().flatten() {
            dir.push(part);
            match there(fs::symlink_metadata(&dir))? {
                Some(meta) if meta.is_dir() => {}
                Some(_) => {
                    let name = part.to_string_lossy();
                    return Err(io::Error::other(format!("\"{name}\" is not a folder here")));
                }
                None => fs::create_dir(&dir)?,
            }
        }
        Ok(self.root.join(path))
    }

    /// Puts a file in its place, if what is there now is what was expected.
    pub fn put(
        &mut self,
        path: &str,
        mut draft: Draft,
        was: Option<&Sum>,
    ) -> Result<Entry, Refusal> {
        let rel = allowed(path)?;
        let full = self.room(rel)?;
        let before = self.stamped(path)?;
        if before.as_ref().map(|(_, e)| &e.sum) != was {
            self.tidy(rel);
            return Err(Refusal::Changed);
        }
        if let Some((_, old)) = &before {
            self.keep(rel, &full, old.time)?;
            let meta = fs::metadata(&full)?;
            fs::set_permissions(&draft.path, meta.permissions())?;
            // Programs that only look at the time would miss a change that does not have its own.
            if old.time == draft.entry.time
                && let Some(file) = &draft.file
            {
                draft.entry.time += 1;
                file.set_modified(UNIX_EPOCH + Duration::from_millis(draft.entry.time))?;
            }
        }
        {
            let _alone = alone();
            // Keeping the old version took a moment.
            self.still(rel, before.map(|(stamp, _)| stamp))?;
            fs::rename(&draft.path, &full)?;
        }
        self.know(path, draft.entry);
        self.touched.extend(full.parent().map(Path::to_owned));
        Ok(draft.entry)
    }

    /// Checks that a file is what it was a moment ago.
    fn still(&self, path: &Path, before: Option<Stamp>) -> Result<(), Refusal> {
        let now = there(fs::symlink_metadata(self.root.join(path)))?.map(|m| Stamp::of(&m));
        let same = match (now, before) {
            (Some(a), Some(b)) => a.same(&b),
            (None, None) => true,
            _ => false,
        };
        same.then_some(()).ok_or(Refusal::Changed)
    }

    /// Notes something that is certain without reading it. Notes are read again to be sure.
    fn know(&mut self, path: &str, entry: Entry) {
        self.seen.remove(path);
        if (entry.size >= LARGE || !is_note(Path::new(path)))
            && let Ok(meta) = fs::symlink_metadata(self.root.join(path))
        {
            self.seen.insert(path.to_owned(), (Stamp::of(&meta), entry));
        }
    }

    /// Keeps something that is about to be replaced.
    fn keep(&self, rel: &Path, full: &Path, time: u64) -> io::Result<()> {
        if is_note(rel)
            && let Ok(text) = fs::read_to_string(full)
        {
            if let Some(state) = &self.state {
                let time = DateTime::from_timestamp_millis(time as i64).unwrap_or_else(Utc::now);
                // Notes matter more than their history, so this must not get in the way.
                let _ = history::keep(state, rel, &text, time, true);
            }
            return Ok(());
        }
        fs::create_dir_all(self.root.join(".trash"))?;
        let kept = self.root.join(trash_place(&self.root, rel));
        // Not every drive can give a file a second name.
        fs::hard_link(full, &kept).or_else(|_| copy_new(full, &kept))
    }

    /// Moves a file to the trash if it is what was expected. Returns where it is now.
    pub fn remove(&mut self, path: &str, was: &Sum) -> Result<PathBuf, Refusal> {
        let rel = allowed(path)?;
        let (stamp, _) = self.expect(path, was)?;
        fs::create_dir_all(self.root.join(".trash"))?;
        let kept = {
            let _alone = alone();
            self.still(rel, Some(stamp))?;
            // Somebody may be throwing away another file with this name.
            let kept = trash_place(&self.root, rel);
            fs::rename(self.root.join(rel), self.root.join(&kept))?;
            kept
        };
        self.seen.remove(path);
        self.tidy(rel);
        Ok(kept)
    }

    /// Gives a file another name if it is what was expected and the name is free.
    pub fn rename(&mut self, from: &str, to: &str, was: &Sum) -> Result<(), Refusal> {
        let (old, new) = (allowed(from)?, allowed(to)?);
        let (stamp, entry) = self.expect(from, was)?;
        let (place, full) = (self.root.join(old), self.room(new)?);
        {
            let mut renamed = alone();
            self.still(old, Some(stamp))?;
            if occupied(&place, &full) {
                return Err(Refusal::Changed);
            }
            fs::rename(&place, &full)?;
            // Whoever has this note open should not write it to the old place. Without a window
            // nobody asks for this, so it must not grow forever.
            if renamed.len() >= 5000 {
                renamed.remove(0);
            }
            renamed.push((place, full.clone()));
        }
        if let Some(state) = &self.state {
            let _ = history::moved(state, old, new);
        }
        self.seen.remove(from);
        self.know(to, entry);
        self.touched.extend(full.parent().map(Path::to_owned));
        self.tidy(old);
        Ok(())
    }

    fn expect(&mut self, path: &str, was: &Sum) -> Result<(Stamp, Entry), Refusal> {
        self.stamped(path)?.filter(|(_, e)| e.sum == *was).ok_or(Refusal::Changed)
    }

    /// Removes folders that are empty now.
    fn tidy(&mut self, path: &Path) {
        for dir in path.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()) {
            if fs::remove_dir(self.root.join(dir)).is_err() {
                self.touched.insert(self.root.join(dir));
                return;
            }
        }
        self.touched.insert(self.root.clone());
    }

    /// Makes sure that new names are still there after the power went out.
    pub fn flush(&mut self) {
        for dir in std::mem::take(&mut self.touched) {
            if cfg!(unix) {
                let _ = File::open(dir).and_then(|d| d.sync_all());
            }
        }
    }
}

/// Copies a file to a place where nothing is. If something got there first, that stays.
fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    let mut from = File::open(from)?;
    let mut new = File::options().write(true).create_new(true).open(to)?;
    io::copy(&mut from, &mut new).map(drop).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

const DRAFT: &str = ".flint-";
const PART: &str = ".part";

/// Hidden files stay on their device. Drafts that were left behind by a crash are removed.
fn hidden(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    if name.starts_with(DRAFT) && name.ends_with(PART) {
        let meta = fs::symlink_metadata(entry.path()).ok();
        let age = meta.and_then(|m| Stamp::of(&m).age());
        if age.is_some_and(|a| a > Duration::from_secs(24 * 3600)) {
            let _ = fs::remove_file(entry.path());
        }
    }
    name.starts_with('.')
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::ops::Deref;

    /// A folder that is gone after the test, with a place for older versions next to it.
    pub struct Place(PathBuf);

    impl Place {
        pub fn new(name: &str) -> Self {
            let dir = format!("flint-{}-sync-{name}", std::process::id());
            let dir = std::env::temp_dir().join(dir);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("notes")).unwrap();
            Self(crate::system::real(&dir).unwrap())
        }

        pub fn state(&self) -> PathBuf {
            self.0.join("state")
        }

        pub fn write(&self, path: &str, text: &str) {
            let full = self.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }

        pub fn read(&self, path: &str) -> String {
            fs::read_to_string(self.join(path)).unwrap_or_else(|e| format!("{path}: {e}"))
        }

        /// All files with their contents, hidden ones as well.
        pub fn all(&self) -> Vec<(String, String)> {
            let walk = walkdir::WalkDir::new(&**self).sort_by_file_name().into_iter();
            let files = walk.filter_map(Result::ok).filter(|e| e.file_type().is_file());
            let name =
                |p: &Path| crate::vault::slashed(p.strip_prefix(&**self).unwrap()).into_owned();
            let text = |p: &Path| String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned();
            files.map(|e| (name(e.path()), text(e.path()))).collect()
        }

        pub fn shelf(&self) -> Shelf {
            Shelf::open(self, Some(self.state()), None).unwrap()
        }
    }

    impl Deref for Place {
        type Target = Path;

        fn deref(&self) -> &Path {
            // The notes are not next to anything else.
            Box::leak(self.0.join("notes").into_boxed_path())
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn put(shelf: &mut Shelf, path: &str, text: &str, was: Option<&str>) -> Result<Entry, Refusal> {
        let mut from = text.as_bytes();
        let draft =
            draft(&shelf.root, path, &mut from, text.len() as u64, 1_700_000_000_123).unwrap()?;
        put_draft(shelf, path, draft, was)
    }

    fn put_draft(s: &mut Shelf, path: &str, d: Draft, was: Option<&str>) -> Result<Entry, Refusal> {
        assert!(settle(&[&d]).into_iter().all(|r| r.is_ok()));
        s.put(path, d, was.map(|w| Sum::of(w.as_bytes())).as_ref())
    }

    #[test]
    fn a_folder_is_read_without_what_is_hidden() {
        let d = Place::new("scan");
        d.write("A.md", "a");
        d.write("Sub/B.md", "b");
        d.write("Sub/.hidden/C.md", "c");
        d.write(".obsidian/app.json", "{}");
        d.write(".flint-1-1.part", "half");
        let mut shelf = d.shelf();
        let found = shelf.scan().unwrap();
        assert_eq!(found.files.keys().collect::<Vec<_>>(), ["A.md", "Sub/B.md"]);
        assert_eq!(found.files["A.md"].sum, Sum::of(b"a"));
        assert_eq!((found.files["A.md"].size, found.folders), (1, vec![PathBuf::from("Sub")]));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("A.md"), d.join("Link.md")).unwrap();
            std::os::unix::fs::symlink("/etc", d.join("Out")).unwrap();
            d.write("two\nlines.md", "x");
            let found = shelf.scan().unwrap();
            assert_eq!(found.files.len(), 2);
            let odd = found.unclear;
            assert_eq!(odd.0.keys().collect::<Vec<_>>(), ["Link.md", "Out", "two?lines.md"]);
            assert!(!odd.covers("A.md") && !odd.covers("New.md") && !odd.covers("Outer/A.md"));
            // Nobody knows what is in folders behind a link either.
            assert!(odd.covers("Link.md") && odd.covers("Out/A.md") && odd.covers("Out/B/C.md"));
        }
        // A folder that is not there is not an empty one.
        fs::rename(&*d, d.state()).unwrap();
        assert!(shelf.scan().is_err());
    }

    #[test]
    fn every_change_is_noticed() {
        let d = Place::new("quick");
        let mut shelf = d.shelf();
        for i in 0..300 {
            let text = format!("{i:03}");
            d.write("A.md", &text);
            assert_eq!(shelf.scan().unwrap().files["A.md"].sum, Sum::of(text.as_bytes()));
        }
        // Other files are only looked at once nobody writes into them any more.
        d.write("a.png", "half");
        let found = shelf.scan().unwrap();
        assert!(found.unclear.covers("a.png") && found.unclear.busy());
        assert!(!found.files.contains_key("a.png"));
    }

    #[test]
    fn nothing_in_the_trash_is_replaced() {
        let d = Place::new("trash");
        let read = |name: &str| fs::read_to_string(d.join(name)).unwrap();
        d.write("a.png", "one");
        d.write("Dir/a.png", "two");
        d.write("Dir/Sub/a.png", "three");
        let mut shelf = d.shelf();
        shelf.remove("a.png", &Sum::of(b"one")).unwrap();
        shelf.remove("Dir/a.png", &Sum::of(b"two")).unwrap();
        let new = draft(&d, "Dir/Sub/a.png", &mut &b"new"[..], 3, 0).unwrap().unwrap();
        shelf.put("Dir/Sub/a.png", new, Some(&Sum::of(b"three"))).unwrap();
        assert_eq!(
            [".trash/a.png", ".trash/a 1.png", ".trash/a 2.png"].map(read),
            ["one", "two", "three"]
        );
        // On drives where a file cannot have two names, it is copied.
        copy_new(&d.join("Dir/Sub/a.png"), &d.join("b.png")).unwrap();
        assert!(copy_new(&d.join(".trash/a.png"), &d.join("b.png")).is_err());
        assert_eq!(fs::read_to_string(d.join("b.png")).unwrap(), "new");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn names_with_other_capital_letters_belong_to_other_files() {
        let d = Place::new("capitals");
        d.write("note.md", "a");
        d.write("Note.md", "b");
        let (mut shelf, sum) = (d.shelf(), Sum::of(b"a"));
        assert!(matches!(shelf.rename("note.md", "Note.md", &sum), Err(Refusal::Changed)));
        let read = |name: &str| fs::read_to_string(d.join(name)).unwrap();
        assert_eq!((read("note.md"), read("Note.md")), ("a".into(), "b".into()));
        assert!(shelf.rename("note.md", "NOTE.md", &sum).is_ok());
        assert_eq!((read("NOTE.md"), d.join("note.md").exists()), ("a".into(), false));
    }

    #[test]
    fn empty_notes_may_be_about_to_be_written() {
        let d = Place::new("empty");
        d.write("A.md", "text");
        let mut shelf = d.shelf();
        assert_eq!(shelf.scan().unwrap().files["A.md"].size, 4);
        d.write("A.md", "");
        let found = shelf.scan().unwrap();
        assert!(found.files.is_empty() && found.unclear.covers("A.md") && found.unclear.busy());
        d.write("A.md", "more text");
        assert_eq!(shelf.scan().unwrap().files["A.md"].sum, Sum::of(b"more text"));
        // After a while it is certain that somebody wants it to be empty.
        d.write("A.md", "");
        std::thread::sleep(PAUSE * 2);
        assert_eq!(shelf.scan().unwrap().files["A.md"].size, 0);
    }

    #[test]
    #[cfg(unix)]
    fn files_with_another_name_are_known_at_once() {
        let d = Place::new("known");
        d.write("a.png", "picture");
        std::thread::sleep(PAUSE * 3);
        let mut shelf = d.shelf();
        let entry = shelf.scan().unwrap().files["a.png"];
        // Nobody has to wait until it is certain that nobody writes into them.
        fs::rename(d.join("a.png"), d.join("b.png")).unwrap();
        let found = shelf.scan().unwrap();
        assert_eq!((found.files.get("b.png"), found.files.len()), (Some(&entry), 1));
        // Programs can give a file its old date after they wrote into it.
        std::thread::sleep(PAUSE * 3);
        assert_eq!(shelf.scan().unwrap().files["b.png"], entry);
        let date = fs::metadata(d.join("b.png")).unwrap().modified().unwrap();
        d.write("b.png", "PICTURE");
        File::options().write(true).open(d.join("b.png")).unwrap().set_modified(date).unwrap();
        assert_ne!(shelf.scan().unwrap().files["b.png"], entry);
        // Something else with that name, or something written into it, is no longer the same.
        d.write("b.png", "another");
        fs::rename(d.join("b.png"), d.join("c.png")).unwrap();
        assert!(shelf.scan().unwrap().unclear.covers("c.png"));
    }

    #[test]
    #[cfg(unix)]
    fn what_cannot_be_read_does_not_seem_to_be_gone() {
        use std::os::unix::fs::PermissionsExt;
        let d = Place::new("closed");
        d.write("Sub/A.md", "a");
        d.write("B.md", "b");
        let mode = |path: &str, mode| {
            fs::set_permissions(d.join(path), fs::Permissions::from_mode(mode)).unwrap();
        };
        let mut shelf = d.shelf();
        mode("B.md", 0);
        mode("Sub", 0);
        // Nothing is closed to the administrator.
        if fs::read(d.join("B.md")).is_err() {
            let found = shelf.scan().unwrap();
            let why = "It cannot be read".to_owned();
            assert_eq!(
                found.unclear.0,
                [("B.md", &why), ("Sub", &why)].map(|(p, w)| (p.into(), w.clone())).into()
            );
            assert!(found.files.is_empty() && found.unclear.covers("Sub/A.md"));
            // Without the folder itself nothing is known at all.
            mode("", 0);
            assert!(shelf.scan().is_err());
            mode("", 0o755);
        }
        mode("Sub", 0o755);
    }

    #[test]
    fn files_are_only_replaced_if_they_are_what_was_expected() {
        let d = Place::new("put");
        let mut shelf = d.shelf();
        let entry = put(&mut shelf, "Sub/New/A.md", "one", None).unwrap();
        assert_eq!((entry.sum, entry.size, entry.time), (Sum::of(b"one"), 3, 1_700_000_000_123));
        assert_eq!(shelf.scan().unwrap().files["Sub/New/A.md"], entry);
        assert_eq!(put(&mut shelf, "Sub/New/A.md", "x", None), Err(Refusal::Changed));
        assert_eq!(put(&mut shelf, "Sub/New/A.md", "x", Some("two")), Err(Refusal::Changed));
        assert_eq!(put(&mut shelf, "Sub/B.md", "x", Some("two")), Err(Refusal::Changed));
        assert_eq!(d.read("Sub/New/A.md"), "one");
        // The older version stays, and the time is never the same as before.
        let entry = put(&mut shelf, "Sub/New/A.md", "two", Some("one")).unwrap();
        assert_eq!(entry.time, 1_700_000_000_124);
        assert_eq!(shelf.scan().unwrap().files["Sub/New/A.md"], entry);
        let old = history::versions(&d.state(), Path::new("Sub/New/A.md"));
        assert_eq!(
            old.iter().map(|v| fs::read_to_string(&v.file).unwrap()).collect::<Vec<_>>(),
            ["one"]
        );
        put(&mut shelf, "a.png", "1", None).unwrap();
        put(&mut shelf, "a.png", "2", Some("1")).unwrap();
        let all = [(".trash/a.png", "1"), ("Sub/New/A.md", "two"), ("a.png", "2")];
        assert_eq!(d.all(), all.map(|(a, b)| (a.to_owned(), b.to_owned())));
        // What did not arrive as a whole leaves nothing behind.
        assert!(draft(&d, "C.md", &mut &b"abc"[..], 5, 0).is_err());
        drop(draft(&d, "C.md", &mut &b"abc"[..], 3, 0).unwrap().unwrap());
        assert_eq!(d.all().len(), 3);
        shelf.flush();
    }

    #[test]
    fn nothing_leaves_the_folder() {
        let d = Place::new("out");
        d.write("A.md", "a");
        let mut shelf = d.shelf();
        for path in [
            "",
            "/etc/x",
            "../x.md",
            "a/../../x.md",
            "a//x.md",
            "./x.md",
            "a/",
            ".obsidian/x.json",
            "a/.git/x",
            "a\nb.md",
            "a\0.md",
        ] {
            assert!(
                matches!(put(&mut shelf, path, "x", None), Err(Refusal::Failed(_))),
                "{path:?}"
            );
            let gone = shelf.remove(path, &Sum::of(b""));
            assert!(matches!(gone, Err(Refusal::Failed(_))), "{path:?}");
            let moved = shelf.rename("A.md", path, &Sum::of(b"a"));
            assert!(matches!(moved, Err(Refusal::Failed(_))), "{path:?}");
        }
        #[cfg(unix)]
        {
            let out = d.state().join("out");
            fs::create_dir_all(&out).unwrap();
            fs::write(out.join("X.md"), "x").unwrap();
            std::os::unix::fs::symlink(&out, d.join("Link")).unwrap();
            assert!(put(&mut shelf, "Link/New.md", "x", None).is_err());
            assert!(put(&mut shelf, "Link/Sub/New.md", "x", None).is_err());
            assert!(shelf.rename("A.md", "Link/A.md", &Sum::of(b"a")).is_err());
            assert!(put(&mut shelf, "A.md/B.md", "x", None).is_err());
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        }
        assert_eq!(d.all().iter().filter(|f| f.0 != "Link").count(), 1);
    }

    #[test]
    fn removed_files_go_to_the_trash_and_empty_folders_go_away() {
        let d = Place::new("remove");
        d.write("A/B/C.md", "c");
        d.write("A/D.md", "d");
        d.write("D.md", "other");
        let mut shelf = d.shelf();
        assert_eq!(shelf.remove("A/D.md", &Sum::of(b"c")), Err(Refusal::Changed));
        assert_eq!(shelf.remove("A/E.md", &Sum::of(b"c")), Err(Refusal::Changed));
        assert_eq!(shelf.remove("A/D.md", &Sum::of(b"d")), Ok(".trash/D.md".into()));
        assert_eq!(shelf.remove("D.md", &Sum::of(b"other")), Ok(".trash/D 1.md".into()));
        assert_eq!(shelf.rename("A/B/C.md", "X/C.md", &Sum::of(b"no")), Err(Refusal::Changed));
        shelf.rename("A/B/C.md", "X/C.md", &Sum::of(b"c")).unwrap();
        assert!(!d.join("A").exists());
        d.write("E.md", "e");
        assert_eq!(shelf.rename("E.md", "X/C.md", &Sum::of(b"e")), Err(Refusal::Changed));
        shelf.rename("E.md", "e.md", &Sum::of(b"e")).unwrap();
        let all =
            [(".trash/D 1.md", "other"), (".trash/D.md", "d"), ("X/C.md", "c"), ("e.md", "e")];
        assert_eq!(d.all(), all.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn what_was_read_is_remembered() {
        let d = Place::new("seen");
        d.write("A.md", "a");
        std::thread::sleep(Duration::from_millis(120));
        let notes = Some(d.state().join("seen.json"));
        let mut shelf = Shelf::open(&d, None, notes.clone()).unwrap();
        shelf.scan().unwrap();
        shelf.remember();
        let mut again = Shelf::open(&d, None, notes).unwrap();
        assert_eq!((again.seen.len(), &again.seen), (1, &shelf.seen));
        d.write("A.md", "b");
        assert_eq!(again.scan().unwrap().files["A.md"].sum, Sum::of(b"b"));
        let sum = Sum::of(b"x");
        assert_eq!(Sum::try_from(sum.to_string()), Ok(sum));
        assert!(Sum::try_from("\u{105}".repeat(20)).is_err());
    }
}
