//! The server: a plain folder that devices can compare theirs with. Other programs may change it
//! as well, so what counts is always what is on the disk.

use super::key::Key;
use super::link;
use super::shelf::{Entry, SOON, Shelf, Sum, Unclear, draft, settle};
use super::wire::{Answer, Ask, End, Gift, Line, PATIENCE, PULSE, Refusal};
use crate::common::mix;
use crate::vault::is_note;
use crate::watch::Watch;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// Lines that can be open at the same time. Every device has two.
const MOST: usize = 100;
/// Files that are sent in one go at most.
const BATCH: usize = 200;
/// How often the whole folder is looked at, if the system tells about changes and if it does not.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_OFTEN: Duration = Duration::from_secs(5);

/// What the server knows about its files, so that devices can be answered at once.
struct Book {
    /// All files that are there, or were since the server started, and when this changed.
    files: BTreeMap<String, (u64, Option<Entry>)>,
    unclear: Unclear,
    /// Counts the changes.
    seq: u64,
    /// The folder was looked at.
    ready: bool,
    /// Why nothing can be done at the moment.
    trouble: Option<String>,
}

impl Book {
    fn note(&mut self, path: &str, now: Option<Entry>) {
        if self.files.get(path).and_then(|f| f.1) != now {
            self.seq += 1;
            self.files.insert(path.to_owned(), (self.seq, now));
        }
    }

    fn count(&self) -> usize {
        self.files.values().filter(|f| f.1.is_some()).count()
    }
}

struct Inner {
    root: PathBuf,
    key: Key,
    /// Something else every time, because the counting starts again too.
    run: u64,
    shelf: Mutex<Shelf>,
    /// Never locked before the shelf by somebody who needs both.
    book: Mutex<Book>,
    news: Condvar,
    stop: AtomicBool,
    lines: Mutex<BTreeMap<u64, (String, End)>>,
    open: AtomicUsize,
    /// Is told what goes on.
    tell: Box<dyn Fn(&str) + Send + Sync>,
}

/// Runs until it is dropped.
pub struct Server {
    inner: Arc<Inner>,
    pub port: u16,
    wake: mpsc::Sender<()>,
    listening: Vec<thread::JoinHandle<()>>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The address of this computer in its network. Nothing is sent to find out.
pub fn own_address() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // An address that stands for nobody and is only used in documentation.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let own = socket.local_addr().ok()?.ip();
    (!own.is_loopback() && !own.is_unspecified()).then(|| own.to_string())
}

/// The key of the server for a folder. It is made up the first time, or whenever it should be new.
pub fn own_key(state: &Path, new: bool) -> io::Result<Key> {
    let path = state.join("server/key");
    let old = std::fs::read_to_string(&path).ok().and_then(|k| Key::read(&k).ok());
    match old {
        Some(key) if !new => Ok(key),
        _ => {
            let key = Key::random()?;
            link::write_secret(&path, &format!("{key}\n"))?;
            Ok(key)
        }
    }
}

impl Server {
    /// Offers a folder to all devices that have the key. `state` is where Flint keeps things about
    /// it, and with `history` also versions of notes that were replaced.
    pub fn start(
        root: &Path,
        state: &Path,
        history: bool,
        key: Key,
        port: u16,
        tell: impl Fn(&str) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let older = history.then(|| state.to_owned());
        let shelf = Shelf::open(root, older, Some(state.join("server/seen.json")))?;
        let listeners = listen(port)?;
        let port = listeners[0].local_addr()?.port();
        let book = Book {
            files: BTreeMap::new(),
            unclear: Unclear::default(),
            seq: 0,
            ready: false,
            trouble: Some("The server is still reading its files".into()),
        };
        let inner = Arc::new(Inner {
            root: shelf.root.clone(),
            key,
            run: getrandom::u64()?,
            shelf: Mutex::new(shelf),
            book: Mutex::new(book),
            news: Condvar::new(),
            stop: AtomicBool::new(false),
            lines: Mutex::default(),
            open: AtomicUsize::new(0),
            tell: Box::new(tell),
        });
        let (wake, woken) = mpsc::channel();
        let (own, waker) = (inner.clone(), wake.clone());
        thread::spawn(move || own.keep_looking(&waker, &woken));
        let answer = |listener: TcpListener| {
            let own = inner.clone();
            thread::spawn(move || own.answer_all(&listener))
        };
        let listening = listeners.into_iter().map(answer).collect();
        Ok(Self { inner, port, wake, listening })
    }

    /// Waits until the folder was read, and tells how many files are in it.
    pub fn count(&self) -> usize {
        let book = lock(&self.inner.book);
        let book = self.inner.news.wait_while(book, |b| !b.ready);
        book.unwrap_or_else(PoisonError::into_inner).count()
    }

    pub fn key(&self) -> &Key {
        &self.inner.key
    }

    pub fn trouble(&self) -> Option<String> {
        lock(&self.inner.book).trouble.clone()
    }

    /// The names of the devices that are connected.
    pub fn devices(&self) -> Vec<String> {
        let mut all: Vec<String> = lock(&self.inner.lines).values().map(|l| l.0.clone()).collect();
        all.sort();
        all.dedup();
        all
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.inner.news.notify_all();
        lock(&self.inner.lines).values().for_each(|(_, end)| end());
        let _ = self.wake.send(());
        // Whoever waits for devices only notices this when somebody calls.
        for host in ["127.0.0.1", "::1"] {
            let _ = TcpStream::connect((host, self.port));
        }
        for _ in 0..50 {
            if self.listening.iter().all(thread::JoinHandle::is_finished) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        lock(&self.inner.shelf).remember();
    }
}

/// Listens on all addresses. Some systems need two listeners for that, and others allow only one.
fn listen(port: u16) -> io::Result<Vec<TcpListener>> {
    let six = TcpListener::bind((Ipv6Addr::UNSPECIFIED, port));
    let port = six.as_ref().ok().and_then(|l| l.local_addr().ok()).map_or(port, |a| a.port());
    let four = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port));
    match (six, four) {
        (Err(_), Err(e)) => Err(match e.kind() {
            ErrorKind::AddrInUse => {
                io::Error::new(e.kind(), format!("Port {port} is used by another program"))
            }
            _ => e,
        }),
        (six, four) => Ok(six.into_iter().chain(four).collect()),
    }
}

impl Inner {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Follows what other programs do in the folder.
    fn keep_looking(&self, waker: &mpsc::Sender<()>, woken: &mpsc::Receiver<()>) {
        let waker = waker.clone();
        let mut watch = Watch::new(&self.root, move || _ = waker.send(()));
        let (mut folders, mut soon) = self.look();
        let mut last = Instant::now();
        while !self.stopped() {
            let (mut every, mut due, mut more) = (LOOK_OFTEN, false, None);
            if let Some(watch) = &mut watch {
                if watch.folders(mix(&folders), &folders) {
                    every = LOOK;
                }
                match watch.changes() {
                    Ok(paths) => due = !paths.is_empty(),
                    Err(wait) => more = Some(wait),
                }
            }
            if soon {
                every = SOON;
            }
            let wait = every.saturating_sub(last.elapsed());
            if due || wait.is_zero() {
                (folders, soon) = self.look();
                last = Instant::now();
                continue;
            }
            let _ = woken.recv_timeout(more.map_or(wait, |m| m.min(wait)));
            // What is said several times counts once.
            while woken.try_recv().is_ok() {}
        }
    }

    /// Looks at all files. Returns the folders, and whether something is still being written.
    fn look(&self) -> (Vec<PathBuf>, bool) {
        let mut shelf = lock(&self.shelf);
        let found = shelf.scan();
        let mut book = lock(&self.book);
        let first = !std::mem::replace(&mut book.ready, true);
        let out = match found {
            Err(e) => {
                book.trouble = Some(format!("The server cannot read its folder: {e}"));
                (Vec::new(), true)
            }
            // A drive that is missing leaves an empty folder behind.
            Ok(found) if found.files.is_empty() && !found.unclear.busy() && book.count() > 2 => {
                let why = "All files are gone from the folder of the server. Is a drive missing?";
                book.trouble = Some(why.into());
                (found.folders, true)
            }
            Ok(found) => {
                book.trouble = None;
                let gone = |(p, f): (&String, &(u64, Option<Entry>))| {
                    let gone = f.1.is_some() && !found.files.contains_key(p);
                    (gone && !found.unclear.covers(p)).then(|| p.clone())
                };
                let gone: Vec<String> = book.files.iter().filter_map(gone).collect();
                gone.iter().for_each(|p| book.note(p, None));
                found.files.iter().for_each(|(p, e)| book.note(p, Some(*e)));
                let busy = found.unclear.busy();
                if book.unclear != found.unclear {
                    // Devices left something alone because of this.
                    book.unclear = found.unclear;
                    book.seq += 1;
                }
                (found.folders, busy)
            }
        };
        drop(book);
        self.news.notify_all();
        if first {
            shelf.remember();
        }
        out
    }

    fn answer_all(self: Arc<Self>, listener: &TcpListener) {
        for stream in listener.incoming() {
            if self.stopped() {
                return;
            }
            let Ok(stream) = stream else {
                // Too many files are open, for example.
                thread::sleep(Duration::from_millis(200));
                continue;
            };
            if self.open.fetch_add(1, Ordering::Relaxed) >= MOST {
                self.open.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let own = self.clone();
            thread::spawn(move || {
                // Devices come and go, and there is nobody to tell about it.
                let _ = own.meet(stream);
                own.open.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }

    fn meet(&self, stream: TcpStream) -> io::Result<()> {
        static LINES: AtomicU64 = AtomicU64::new(0);
        let mut line = Line::accept(stream, &self.key)?;
        // This is the first thing that only somebody with the key can say.
        let Ask::Hello { device } = line.hear()? else { return Err(ErrorKind::InvalidData.into()) };
        let device: String = device.chars().filter(|c| !c.is_control()).take(60).collect();
        let number = LINES.fetch_add(1, Ordering::Relaxed);
        let known = |lines: &BTreeMap<u64, (String, _)>| lines.values().any(|l| l.0 == device);
        let mut lines = lock(&self.lines);
        let new = !known(&lines);
        lines.insert(number, (device.clone(), line.end()?));
        drop(lines);
        if new {
            (self.tell)(&format!("{device} is connected"));
        }
        let result = self.talk(&mut line, &device);
        let mut lines = lock(&self.lines);
        lines.remove(&number);
        let left = !known(&lines);
        drop(lines);
        if left && !self.stopped() {
            (self.tell)(&format!("{device} has left"));
        }
        result
    }

    fn talk(&self, line: &mut Line, device: &str) -> io::Result<()> {
        let folder = self.root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        line.say(&Answer::Hello { run: self.run, folder })?;
        line.flush()?;
        line.patience(PULSE + PATIENCE)?;
        while !self.stopped() {
            match line.hear()? {
                Ask::Hello { .. } => return Err(ErrorKind::InvalidData.into()),
                Ask::Changes { since } => line.say(&self.changes(since))?,
                Ask::Wait { since } => {
                    let quiet = |b: &mut Book| b.seq <= since && !self.stopped();
                    let book = self.news.wait_timeout_while(lock(&self.book), PULSE, quiet);
                    let seq = book.unwrap_or_else(PoisonError::into_inner).0.seq;
                    line.say(&Answer::Now { seq })?;
                }
                Ask::Take { files } => self.send(line, &files)?,
                Ask::Give { files } => {
                    let results = self.receive(line, files)?;
                    self.done(line, device, results)?;
                }
                Ask::Remove { files } => {
                    let results = self.change(|shelf, book| {
                        let remove = |(path, sum): &(String, Sum)| {
                            shelf.remove(path, sum)?;
                            book.note(path, None);
                            Ok(())
                        };
                        files.iter().map(remove).collect()
                    });
                    self.done(line, device, results)?;
                }
                Ask::Move { files } => {
                    let results = self.change(|shelf, book| {
                        let rename = |(from, to, sum): &(String, String, Sum)| {
                            shelf.rename(from, to, sum)?;
                            let entry = book.files.get(from).and_then(|f| f.1);
                            book.note(from, None);
                            book.note(to, entry);
                            Ok(())
                        };
                        files.iter().map(rename).collect()
                    });
                    self.done(line, device, results)?;
                }
            }
            line.flush()?;
        }
        Ok(())
    }

    fn done(
        &self,
        line: &mut Line,
        device: &str,
        results: Vec<Result<(), Refusal>>,
    ) -> io::Result<()> {
        let changed = results.iter().filter(|r| r.is_ok()).count();
        if changed > 0 {
            let files = crate::common::many(changed, "file");
            (self.tell)(&format!("{device} changed {files}"));
        }
        line.say(&Answer::Done { results })
    }

    fn changes(&self, since: u64) -> Answer {
        let book = lock(&self.book);
        if let Some(why) = &book.trouble {
            return Answer::Sorry { why: why.clone() };
        }
        let new = book.files.iter().filter(|(_, f)| f.0 > since);
        // Whoever asks for everything does not have to know what is gone.
        let new = new.filter(|(_, f)| since > 0 || f.1.is_some());
        let files = new.map(|(p, f)| (p.clone(), f.1)).collect();
        Answer::Changes { seq: book.seq, files, unclear: book.unclear.clone() }
    }

    /// Does something to the files, writes it down and tells everybody who waits.
    fn change<T>(&self, f: impl FnOnce(&mut Shelf, &mut Book) -> T) -> T {
        let mut shelf = lock(&self.shelf);
        let mut book = lock(&self.book);
        let out = f(&mut shelf, &mut book);
        drop(book);
        shelf.flush();
        self.news.notify_all();
        out
    }

    fn send(&self, line: &mut Line, files: &[(String, Sum)]) -> io::Result<()> {
        let mut shelf = lock(&self.shelf);
        let mut open = |(path, sum): &(String, Sum)| -> Option<(File, u64)> {
            // Only what is listed can be read, and never what a link leads to.
            lock(&self.book).files.get(path)?.1?;
            let entry = shelf.look(path).ok()??;
            let file = File::open(shelf.root.join(path)).ok()?;
            (entry.sum == *sum).then_some((file, entry.size))
        };
        let open: Vec<_> = files.iter().take(BATCH).map(&mut open).collect();
        drop(shelf);
        line.say(&Answer::Files { sizes: open.iter().map(|f| f.as_ref().map(|f| f.1)).collect() })?;
        for (file, size) in open.into_iter().flatten() {
            send_exactly(file, size, line)?;
        }
        Ok(())
    }

    fn receive(&self, line: &mut Line, files: Vec<Gift>) -> io::Result<Vec<Result<(), Refusal>>> {
        if files.len() > BATCH {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut drafts = Vec::new();
        for gift in &files {
            drafts.push(draft(&self.root, &gift.path, line, gift.now.size, gift.now.time)?);
        }
        let written: Vec<_> = drafts.iter().filter_map(|d| d.as_ref().ok()).collect();
        let mut settled = settle(&written).into_iter();
        let drafts: Vec<Result<_, Refusal>> = drafts
            .into_iter()
            .map(|d| {
                let d = d?;
                settled.next().unwrap_or(Ok(()))?;
                Ok(d)
            })
            .collect();
        Ok(self.change(|shelf, book| {
            let put = |(gift, draft): (&Gift, Result<super::shelf::Draft, Refusal>)| {
                let draft = draft?;
                // The file was changed on the device while it was sent.
                if draft.entry.sum != gift.now.sum {
                    return Err(Refusal::Changed);
                }
                if let Some(why) = &book.trouble {
                    return Err(Refusal::Failed(why.clone()));
                }
                let put = shelf.put(&gift.path, draft, gift.was.as_ref());
                match put {
                    Ok(entry) => book.note(&gift.path, Some(entry)),
                    // Another program changed the note, and the device should know that soon. If
                    // it is empty or gone, that may only be for a moment.
                    Err(Refusal::Changed) if is_note(Path::new(&gift.path)) => {
                        if let Ok(Some(now)) = shelf.look(&gift.path)
                            && now.size > 0
                        {
                            book.note(&gift.path, Some(now));
                        }
                    }
                    Err(_) => {}
                }
                put.map(drop)
            };
            files.iter().zip(drafts).map(put).collect()
        }))
    }
}

/// Sends as much as was promised, even if the file became shorter or longer in the meantime. The
/// other side notices that it is not what it should be.
pub fn send_exactly(file: impl Read, size: u64, to: &mut impl Write) -> io::Result<()> {
    let sent = io::copy(&mut file.take(size), to)?;
    io::copy(&mut io::repeat(0).take(size - sent), to)?;
    Ok(())
}
