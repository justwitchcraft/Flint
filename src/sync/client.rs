//! A device: compares its folder with the one of the server and makes both the same. Everything
//! is decided here, and the server only accepts what fits to what it has.

use super::base::Base;
use super::link::Link;
use super::plan::{Moved, Plan};
use super::run::Stop;
use super::shelf::{Draft, Entry, Found, Shelf, Sum, Unclear, draft, settle};
use super::wire::{Answer, Ask, Gift, Line, PATIENCE, Refusal, address};
use crate::merge::{merge, whole};
use crate::vault::is_note;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How much is sent in one go: so many files, or so many bytes. A larger file goes alone.
const FILES: usize = 100;
const BYTES: u64 = 8 << 20;
/// A server hangs up when nothing is said for longer.
const IDLE: Duration = Duration::from_secs(25);

/// Something that only a person can decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// Both folders have files, and they never met before.
    First { here: usize, there: usize, same: usize, different: usize },
    /// Many of the files are gone at once, which may be a mistake.
    Gone { here: usize, there: usize, of: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Do it.
    Go,
    /// Bring back what is gone.
    Back,
}

/// What was done.
#[derive(Debug, Default, PartialEq)]
pub struct News {
    pub received: usize,
    pub sent: usize,
    pub joined: usize,
    /// Old and new names of files that were renamed on another device.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// Files that were deleted on another device: where they are in the trash, and were before.
    pub trashed: Vec<(PathBuf, PathBuf)>,
    /// How many files were deleted or renamed on the server.
    pub removed: usize,
    /// Notes that changed in two places at once, and the new note with the other version.
    pub doubled: Vec<(PathBuf, PathBuf)>,
    /// Files that are left alone, and why.
    pub problems: BTreeMap<String, String>,
}

impl News {
    fn refused(&mut self, path: &str, why: Refusal) {
        // What changed in the meantime is looked at again.
        if let Refusal::Failed(why) = why {
            self.problems.insert(path.to_owned(), why);
        }
    }

    /// Whether something was done.
    pub fn anything(&self) -> bool {
        let lists = self.moved.len() + self.trashed.len() + self.doubled.len();
        self.received + self.sent + self.joined + self.removed + lists > 0
    }

    pub fn add(&mut self, more: Self) {
        self.received += more.received;
        self.sent += more.sent;
        self.joined += more.joined;
        self.removed += more.removed;
        self.moved.extend(more.moved);
        self.trashed.extend(more.trashed);
        self.doubled.extend(more.doubled);
        self.problems = more.problems;
    }
}

/// What came out of one comparison.
#[derive(Debug, Default)]
pub struct Turn {
    /// Something changed, so it is worth comparing again.
    pub on: bool,
    /// Other programs are still writing files here or there, so it should not take long until the
    /// next look.
    pub soon: bool,
    pub ask: Option<Question>,
}

pub struct Client {
    pub link: Link,
    device: String,
    line: Option<Line>,
    /// When something was said on the line the last time. The computer may have been asleep since.
    used: SystemTime,
    shelf: Shelf,
    base: Base,
    /// What is on the server, as far as it was told.
    there: BTreeMap<String, Entry>,
    unclear: Unclear,
    /// The start of the server that this is from, and how many changes were heard of.
    run: u64,
    seq: u64,
    /// The folders that were there the last time.
    pub folders: Vec<PathBuf>,
    news: News,
    asked: Option<Question>,
    met: bool,
    parting: bool,
    /// Nothing was compared before.
    fresh: bool,
    stop: Arc<Stop>,
}

pub fn odd() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "The server said something unexpected")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Says hello to a server. Returns the line, and which start of the server this is.
pub fn call(link: &Link, device: &str) -> io::Result<(Line, u64, String)> {
    let (host, port) = address(&link.address).map_err(io::Error::other)?;
    let mut line = Line::open(&host, port, &link.key)?;
    line.say(&Ask::Hello { device: device.to_owned() })?;
    line.flush()?;
    match line.hear()? {
        Answer::Hello { run, folder } => Ok((line, run, folder)),
        _ => Err(odd()),
    }
}

/// Finds out whether a server can be reached and accepts the key.
pub fn try_link(link: &Link) -> io::Result<()> {
    call(link, &device()).map(drop)
}

/// What this device is called, if its system does not say so. A phone does not.
pub static NAME: OnceLock<String> = OnceLock::new();

/// The name of this device.
pub fn device() -> String {
    if let Some(name) = NAME.get() {
        return name.clone();
    }
    gethostname::gethostname().to_string_lossy().into_owned()
}

impl Client {
    /// `state` is where Flint keeps things about the folder. With `history`, replaced versions of
    /// notes go there as well.
    pub fn open(
        root: &Path,
        state: &Path,
        link: Link,
        history: bool,
        stop: Arc<Stop>,
    ) -> io::Result<Self> {
        let dir = state.join("sync");
        let older = history.then(|| state.to_owned());
        Ok(Self {
            shelf: Shelf::open(root, older, Some(dir.join("seen.json")))?,
            base: Base::open(&dir, &link.key.mark())?,
            link,
            device: device(),
            line: None,
            used: SystemTime::now(),
            there: BTreeMap::new(),
            unclear: Unclear::default(),
            run: 0,
            seq: 0,
            folders: Vec::new(),
            news: News::default(),
            asked: None,
            met: false,
            parting: false,
            fresh: true,
            stop,
        })
    }

    /// Writes down what makes the next start faster.
    pub fn remember(&self) {
        self.shelf.remember();
    }

    /// Tells once that this was the first time.
    pub fn fresh(&mut self) -> bool {
        std::mem::take(&mut self.fresh)
    }

    /// The start of the server, and how many of its changes are known.
    pub fn known(&self) -> (u64, u64) {
        (self.run, self.seq)
    }

    /// What was done since this was asked the last time, also if something went wrong after that.
    pub fn news(&mut self) -> News {
        std::mem::take(&mut self.news)
    }

    /// Uses the line that is open, or opens one. After an error it is not used again.
    fn talk<T>(&mut self, f: impl FnOnce(&mut Line) -> io::Result<T>) -> io::Result<T> {
        if self.stop.stopped() {
            return Err(ErrorKind::Interrupted.into());
        }
        let fresh = self.used.elapsed().is_ok_and(|e| e < IDLE);
        let mut line = match self.line.take().filter(|_| fresh) {
            Some(line) => line,
            None => {
                let (line, run, _) = call(&self.link, &self.device)?;
                self.stop.watch(0, &line)?;
                if run != self.run {
                    (self.run, self.seq) = (run, 0);
                }
                line
            }
        };
        let out = f(&mut line)?;
        (self.line, self.used) = (Some(line), SystemTime::now());
        Ok(out)
    }

    /// Asks what is new on the server.
    fn refresh(&mut self) -> io::Result<()> {
        let open = self.line.is_some();
        // The server may have been started again since the last time.
        let greeted = self.talk(|_| Ok(()));
        let news = greeted.and_then(|()| self.changes());
        if open && news.is_err() {
            return self.talk(|_| Ok(())).and_then(|()| self.changes());
        }
        news
    }

    fn changes(&mut self) -> io::Result<()> {
        let since = self.seq;
        let news = self.talk(|line| {
            line.say(&Ask::Changes { since })?;
            line.flush()?;
            line.hear()
        })?;
        let (seq, files, unclear) = match news {
            Answer::Changes { seq, files, unclear } => (seq, files, unclear),
            Answer::Sorry { why } => return Err(io::Error::other(why)),
            _ => return Err(odd()),
        };
        if since == 0 {
            self.there.clear();
        }
        for (path, entry) in files {
            match entry {
                Some(entry) => _ = self.there.insert(path, entry),
                None => _ = self.there.remove(&path),
            }
        }
        (self.seq, self.unclear) = (seq, unclear);
        Ok(())
    }

    /// Compares both folders once and does what follows from that. `show` is told how many files
    /// are done, and how many there are.
    pub fn round(&mut self, reply: Option<Reply>, show: &dyn Fn(usize, usize)) -> io::Result<Turn> {
        let mut news = std::mem::take(&mut self.news);
        let turn = self.compare(reply, show, &mut news);
        self.news = news;
        turn
    }

    fn compare(
        &mut self,
        reply: Option<Reply>,
        show: &dyn Fn(usize, usize),
        news: &mut News,
    ) -> io::Result<Turn> {
        self.refresh()?;
        let mut found = self.shelf.scan()?;
        self.folders = std::mem::take(&mut found.folders);
        let soon = found.unclear.busy() || self.unclear.busy();
        let mut turn = Turn { soon, ..Turn::default() };
        let own = found.unclear.problems().map(|(p, why)| (p.clone(), why.clone()));
        let far =
            self.unclear.problems().map(|(p, why)| (p.clone(), format!("On the server: {why}")));
        news.problems = far.chain(own).collect();

        match (self.asked.take(), reply) {
            (Some(Question::First { .. }), Some(Reply::Go)) => self.met = true,
            (Some(Question::Gone { .. }), Some(Reply::Go)) => self.parting = true,
            (Some(Question::Gone { .. }), Some(Reply::Back)) => {
                // Files that nobody ever knew are new, and so they come back.
                let plan = Plan::new(&self.base.sums, &found, &self.there, &self.unclear);
                let gone = plan.remove_here.iter().chain(&plan.remove_there);
                gone.for_each(|(path, _)| self.base.set(path, None));
                self.base.save()?;
            }
            _ => {}
        }
        if self.base.sums.is_empty() && !self.met {
            turn.ask = self.first(&found);
        }
        if turn.ask.is_some() {
            self.asked = turn.ask;
            return Ok(turn);
        }

        let mut plan = Plan::new(&self.base.sums, &found, &self.there, &self.unclear);
        let (here, there) = (plan.remove_here.len(), plan.remove_there.len());
        let of = self.base.sums.len();
        let many = |n: usize| n > 2 && n == of || n >= 10 && n * 4 >= of;
        if !many(here) && !many(there) {
            self.parting &= here + there > 0;
        } else if !self.parting {
            turn.ask = Some(Question::Gone { here, there, of });
            self.asked = turn.ask;
            (plan.remove_here, plan.remove_there) = Default::default();
        }
        turn.on = self.carry_out(plan, &found, news, show)?;
        Ok(turn)
    }

    /// Asks before two folders are joined that both have something to give.
    fn first(&self, found: &Found) -> Option<Question> {
        let (mut same, mut different) = (0, 0);
        for (path, entry) in &found.files {
            match self.there.get(path) {
                Some(t) if t.sum == entry.sum => same += 1,
                Some(_) => different += 1,
                None => {}
            }
        }
        let here = found.files.len() - same - different;
        let there = self.there.len() - same - different;
        let ask = !self.there.is_empty() && here + different > 0;
        ask.then_some(Question::First { here, there, same, different })
    }

    /// Returns whether anything is different now.
    fn carry_out(
        &mut self,
        plan: Plan,
        found: &Found,
        news: &mut News,
        show: &dyn Fn(usize, usize),
    ) -> io::Result<bool> {
        let all = plan.len();
        let mut done = 0;
        let mut step = |n: usize| {
            done += n;
            if all > 0 {
                show(done, all);
            }
        };
        step(0);
        for path in &plan.agree {
            self.agree_here(path, found.files.get(path).map(|e| e.sum));
        }
        self.base.save()?;
        // Names come first, because a new file may need one that is still taken.
        let moved = self.move_here(&plan.move_here, news)?;
        step(plan.move_here.len());
        let moved = moved + self.move_there(&plan.move_there, news)?;
        step(plan.move_there.len());
        let gone = self.remove_here(&plan.remove_here, news)?;
        step(plan.remove_here.len());
        let gone = gone + self.remove_there(&plan.remove_there, news)?;
        step(plan.remove_there.len());
        let mut changed = moved + gone;
        for part in batches(&plan.fetch) {
            changed += self.fetch(part, found, news)?;
            step(part.len());
        }
        for part in batches(&plan.give) {
            changed += self.give(part, news)?;
            step(part.len());
        }
        for (path, here, there) in &plan.join {
            changed += usize::from(self.join(path, here, there, found, news)?);
            step(1);
        }
        Ok(changed > 0)
    }

    /// Writes down that a file is the same on both sides, together with its text if it is a note.
    fn agree(&mut self, path: &str, sum: Sum, text: Option<&[u8]>) {
        self.base.set(path, Some(sum));
        if let Some(text) = text.filter(|_| is_note(Path::new(path))) {
            self.base.keep(sum, text);
        }
    }

    /// The same for a file that was not sent now.
    fn agree_here(&mut self, path: &str, sum: Option<Sum>) {
        let Some(sum) = sum else { return self.base.set(path, None) };
        let note = is_note(Path::new(path));
        let text = note.then(|| fs::read(self.shelf.root.join(path)).ok()).flatten();
        // If somebody is writing right now, there is another comparison after this one.
        if !note || text.as_ref().is_some_and(|t| Sum::of(t) == sum) {
            self.agree(path, sum, text.as_deref());
        }
    }

    /// What was known about a file is now known about its new name.
    fn renamed(&mut self, m: &Moved) {
        self.base.set(&m.to, Some(m.base));
        self.base.set(&m.from, None);
    }

    fn move_here(&mut self, files: &[Moved], news: &mut News) -> io::Result<usize> {
        let mut moved = 0;
        for m in files {
            match self.shelf.rename(&m.from, &m.to, &m.sum) {
                Ok(()) => {
                    self.renamed(m);
                    news.moved.push(((&m.from).into(), (&m.to).into()));
                    moved += 1;
                }
                Err(why) => news.refused(&m.to, why),
            }
        }
        self.shelf.flush();
        self.base.save()?;
        Ok(moved)
    }

    fn remove_here(&mut self, files: &[(String, Sum)], news: &mut News) -> io::Result<usize> {
        let mut gone = 0;
        for (path, sum) in files {
            match self.shelf.remove(path, sum) {
                Ok(kept) => {
                    self.base.set(path, None);
                    news.trashed.push((kept, path.into()));
                    gone += 1;
                }
                Err(why) => news.refused(path, why),
            }
        }
        self.shelf.flush();
        self.base.save()?;
        Ok(gone)
    }

    /// Tells the server to do something with files. Returns what it did not refuse.
    fn tell<'a, T>(
        &mut self,
        files: &'a [T],
        ask: impl Fn(&[T]) -> Ask,
        name: impl Fn(&T) -> &str,
        news: &mut News,
    ) -> io::Result<Vec<&'a T>> {
        let mut out = Vec::new();
        for part in files.chunks(FILES) {
            let ask = ask(part);
            let results = self.talk(|line| {
                line.say(&ask)?;
                line.flush()?;
                done(line, part.len())
            })?;
            for (file, result) in part.iter().zip(results) {
                match result {
                    Ok(()) => out.push(file),
                    Err(why) => news.refused(name(file), why),
                }
            }
        }
        Ok(out)
    }

    fn move_there(&mut self, files: &[Moved], news: &mut News) -> io::Result<usize> {
        let names = |m: &Moved| (m.from.clone(), m.to.clone(), m.sum);
        let ask = |part: &[Moved]| Ask::Move { files: part.iter().map(names).collect() };
        let moved = self.tell(files, ask, |m| &m.to, news)?;
        for m in &moved {
            if let Some(entry) = self.there.remove(&m.from) {
                self.there.insert(m.to.clone(), entry);
            }
            self.renamed(m);
        }
        self.base.save()?;
        news.removed += moved.len();
        Ok(moved.len())
    }

    fn remove_there(&mut self, files: &[(String, Sum)], news: &mut News) -> io::Result<usize> {
        // Some programs remove a file for a moment when they save it.
        let away = |f: &&(String, Sum)| fs::symlink_metadata(self.shelf.root.join(&f.0)).is_err();
        let files: Vec<_> = files.iter().filter(away).cloned().collect();
        let ask = |part: &[(String, Sum)]| Ask::Remove { files: part.to_vec() };
        let gone = self.tell(&files, ask, |f| &f.0, news)?;
        for (path, _) in &gone {
            self.there.remove(path);
            self.base.set(path, None);
        }
        self.base.save()?;
        news.removed += gone.len();
        Ok(gone.len())
    }

    /// Receives files, without putting them in their places. What arrived before the line broke
    /// is returned together with the error.
    fn receive(&mut self, files: &[(String, Entry)]) -> (Vec<Option<Draft>>, io::Result<()>) {
        let root = self.shelf.root.clone();
        let ask = Ask::Take { files: files.iter().map(|(p, e)| (p.clone(), e.sum)).collect() };
        let mut drafts = Vec::new();
        let result = self.talk(|line| {
            line.say(&ask)?;
            line.flush()?;
            let Answer::Files { sizes } = line.hear()? else { return Err(odd()) };
            for ((path, entry), size) in files.iter().zip(sizes) {
                drafts.push(match size {
                    Some(size) => Some(draft(&root, path, line, size, entry.time)?),
                    None => None,
                });
            }
            Ok(())
        });
        // Trouble with this disk ends the round, but not before the rest was put in place.
        let mut trouble = None;
        let right = |(draft, (_, entry)): (Option<io::Result<Draft>>, &(String, Entry))| {
            let draft = draft?.map_err(|e| trouble = Some(e)).ok()?;
            // Otherwise the file changed while it was sent, and there is more to come.
            (draft.entry.sum == entry.sum).then_some(draft)
        };
        let drafts: Vec<_> = drafts.into_iter().zip(files).map(right).collect();
        (drafts, result.and(trouble.map_or(Ok(()), Err)))
    }

    fn fetch(
        &mut self,
        files: &[(String, Entry)],
        found: &Found,
        news: &mut News,
    ) -> io::Result<usize> {
        let (drafts, result) = self.receive(files);
        let written: Vec<&Draft> = drafts.iter().flatten().collect();
        let mut settled = settle(&written).into_iter();
        let mut new = Vec::new();
        for ((path, entry), draft) in files.iter().zip(drafts) {
            let Some(draft) = draft else { continue };
            settled.next().unwrap_or(Ok(()))?;
            // Once it is in its place, somebody may go on writing in it.
            let text = is_note(Path::new(path)).then(|| draft.bytes().ok()).flatten();
            match self.shelf.put(path, draft, found.files.get(path).map(|e| &e.sum)) {
                Ok(_) => new.push((path, entry.sum, text)),
                Err(why) => news.refused(path, why),
            }
        }
        self.shelf.flush();
        new.iter().for_each(|(path, sum, text)| self.agree(path, *sum, text.as_deref()));
        self.base.save()?;
        news.received += new.len();
        result.map(|()| new.len())
    }

    fn give(&mut self, files: &[(String, Entry)], news: &mut News) -> io::Result<usize> {
        let (mut gifts, mut contents) = (Vec::new(), Vec::new());
        for (path, entry) in files {
            let full = self.shelf.root.join(path);
            let content = if entry.size > BYTES {
                File::open(full).map(|f| (*entry, Content::File(f)))
            } else {
                // It may have changed again, and then this is what is sent.
                fs::read(full).map(|b| {
                    let size = b.len() as u64;
                    (Entry { sum: Sum::of(&b), size, time: entry.time }, Content::Bytes(b))
                })
            };
            // Files that are gone by now are missing in the next comparison.
            if let Ok((now, content)) = content {
                let was = self.there.get(path).map(|e| e.sum);
                gifts.push(Gift { path: path.clone(), was, now });
                contents.push(content);
            }
        }
        let names: Vec<(String, Entry)> = gifts.iter().map(|g| (g.path.clone(), g.now)).collect();
        let size: u64 = names.iter().map(|n| n.1.size).sum();
        let ask = Ask::Give { files: gifts };
        let results = self.talk(|line| {
            line.say(&ask)?;
            for ((_, entry), content) in names.iter().zip(&mut contents) {
                match content {
                    Content::Bytes(b) => line.write_all(b)?,
                    Content::File(f) => super::server::send_exactly(f, entry.size, line)?,
                }
            }
            line.flush()?;
            // Slow disks need a while until everything is written.
            line.patience(PATIENCE + Duration::from_secs(size >> 20))?;
            let results = done(line, names.len())?;
            line.patience(PATIENCE)?;
            Ok(results)
        })?;
        let mut given = 0;
        for (((path, entry), content), result) in names.iter().zip(&contents).zip(results) {
            match result {
                Ok(()) => {
                    let text = match content {
                        Content::Bytes(b) => Some(&b[..]),
                        Content::File(_) => None,
                    };
                    self.agree(path, entry.sum, text);
                    self.there.insert(path.clone(), *entry);
                    given += 1;
                }
                Err(why) => news.refused(path, why),
            }
        }
        self.base.save()?;
        news.sent += given;
        Ok(given)
    }

    /// Joins a file that changed on both sides. Everything happens here, and the server gets the
    /// result like any other change. Returns whether something was done.
    fn join(
        &mut self,
        path: &str,
        here: &Entry,
        there: &Entry,
        found: &Found,
        news: &mut News,
    ) -> io::Result<bool> {
        let (drafts, result) = self.receive(&[(path.to_owned(), *there)]);
        result?;
        let Some(theirs) = drafts.into_iter().flatten().next() else { return Ok(false) };
        let result = match self.joined(path, here, &theirs) {
            Ok(Some(text)) => self.put_joined(path, here, theirs, &text, news),
            Ok(None) => self.keep_both(path, here, theirs, found, news),
            Err(why) => Err(why),
        };
        self.shelf.flush();
        match result {
            Ok(()) => {
                self.base.save()?;
                Ok(true)
            }
            Err(why) => {
                news.refused(path, why);
                Ok(false)
            }
        }
    }

    /// The text of a note with the changes of both sides, if they fit together.
    fn joined(&self, path: &str, here: &Entry, theirs: &Draft) -> Result<Option<String>, Refusal> {
        if !is_note(Path::new(path)) {
            return Ok(None);
        }
        // It may have changed again since then. The next comparison finds that.
        let ours = fs::read(self.shelf.root.join(path)).ok();
        let ours = ours.filter(|o| Sum::of(o) == here.sum).ok_or(Refusal::Changed)?;
        let texts = (String::from_utf8(ours), String::from_utf8(theirs.bytes()?));
        let (Ok(ours), Ok(theirs)) = texts else { return Ok(None) };
        let base = self.base.sums.get(path).and_then(|sum| self.base.text(*sum));
        Ok(match base {
            Some(base) => merge(&base, &ours, &theirs),
            // Nobody knows what it was before, but one of them may have everything.
            None => whole(&ours, &theirs).map(str::to_owned),
        })
    }

    fn put_joined(
        &mut self,
        path: &str,
        here: &Entry,
        theirs: Draft,
        text: &str,
        news: &mut News,
    ) -> Result<(), Refusal> {
        let (sum, bytes) = (theirs.entry.sum, theirs.bytes()?);
        if text.as_bytes() == bytes {
            settle(&[&theirs]).into_iter().collect::<io::Result<()>>()?;
            self.shelf.put(path, theirs, Some(&here.sum))?;
        } else if Sum::of(text.as_bytes()) != here.sum {
            let (root, size) = (&self.shelf.root, text.len() as u64);
            let new = draft(root, path, &mut text.as_bytes(), size, now())??;
            settle(&[&new]).into_iter().collect::<io::Result<()>>()?;
            self.shelf.put(path, new, Some(&here.sum))?;
        }
        self.agree(path, sum, Some(&bytes));
        news.joined += 1;
        Ok(())
    }

    /// Lets the newer version keep the name, and puts the other one next to it.
    fn keep_both(
        &mut self,
        path: &str,
        here: &Entry,
        theirs: Draft,
        found: &Found,
        news: &mut News,
    ) -> Result<(), Refusal> {
        let copy = self.other_name(path, found);
        let root = self.shelf.root.clone();
        let sum = theirs.entry.sum;
        let bytes = is_note(Path::new(path)).then(|| theirs.bytes()).transpose()?;
        let settled = |d: &Draft| settle(&[d]).into_iter().collect::<io::Result<()>>();
        if here.time > theirs.entry.time {
            let mut from = File::open(&theirs.path)?;
            let new = draft(&root, &copy, &mut from, theirs.entry.size, theirs.entry.time)??;
            settled(&new)?;
            self.shelf.put(&copy, new, None)?;
        } else {
            let mut from = File::open(root.join(path))?;
            let new = draft(&root, &copy, &mut from, here.size, here.time)??;
            if new.entry.sum != here.sum {
                return Err(Refusal::Changed);
            }
            settled(&new)?;
            settled(&theirs)?;
            self.shelf.put(&copy, new, None)?;
            self.shelf.put(path, theirs, Some(&here.sum))?;
        }
        self.agree(path, sum, bytes.as_deref());
        news.doubled.push((path.into(), copy.into()));
        Ok(())
    }

    /// A free name for the other version of a file.
    fn other_name(&self, path: &str, found: &Found) -> String {
        let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) => (stem, format!(".{ext}")),
            None => (name, String::new()),
        };
        let dir = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let names = (1..).map(|i| format!("{dir}{stem} (other version) {i}{ext}"));
        let first = format!("{dir}{stem} (other version){ext}");
        let free = |n: &String| {
            !found.files.contains_key(n)
                && !self.there.contains_key(n)
                && fs::symlink_metadata(self.shelf.root.join(n)).is_err()
        };
        std::iter::once(first).chain(names).find(free).unwrap_or_default()
    }
}

enum Content {
    Bytes(Vec<u8>),
    File(File),
}

/// Hears what became of files that the server should change.
fn done(line: &mut Line, files: usize) -> io::Result<Vec<Result<(), Refusal>>> {
    match line.hear()? {
        Answer::Done { results } if results.len() == files => Ok(results),
        Answer::Sorry { why } => Err(io::Error::other(why)),
        _ => Err(odd()),
    }
}

/// Parts that are sent in one go.
fn batches(files: &[(String, Entry)]) -> impl Iterator<Item = &[(String, Entry)]> {
    let mut rest = files;
    std::iter::from_fn(move || {
        let mut size = 0;
        let fits = |(i, (_, entry)): &(usize, &(String, Entry))| {
            size += entry.size;
            *i == 0 || *i < FILES && size <= BYTES
        };
        let n = rest.iter().enumerate().take_while(fits).count();
        let (part, left) = rest.split_at(n);
        rest = left;
        (n > 0).then_some(part)
    })
}
