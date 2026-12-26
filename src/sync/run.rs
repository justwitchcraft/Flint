//! Keeps a folder in step with its server in the background.

use super::client::{Client, News, Question, Reply, call, device, odd};
use super::link::Link;
use super::shelf::SOON;
use super::wire::{Answer, Ask, End, Line, PATIENCE, PULSE};
use crate::common::mix;
use crate::watch::Watch;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

/// How long to wait before the server is called again, longer every time.
const RETRY: [Duration; 4] = if cfg!(test) {
    [Duration::from_millis(50); 4]
} else {
    [
        Duration::from_secs(5),
        Duration::from_secs(10),
        Duration::from_secs(20),
        Duration::from_secs(30),
    ]
};
/// How often everything is compared if the system tells about changes, and if it does not.
const LOOK: Duration = Duration::from_secs(60);
const LOOK_OFTEN: Duration = Duration::from_secs(10);
/// How often to check whether this computer was asleep.
const NAP: Duration = Duration::from_secs(5);

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends what is going on from another thread. There is one line for the files and one to wait for
/// changes.
#[derive(Default)]
pub struct Stop {
    now: AtomicBool,
    lines: [Mutex<Option<End>>; 2],
}

impl Stop {
    pub fn stopped(&self) -> bool {
        self.now.load(Ordering::Relaxed)
    }

    /// Remembers a line that has to end as well.
    pub fn watch(&self, which: usize, line: &Line) -> io::Result<()> {
        *lock(&self.lines[which]) = Some(line.end()?);
        // It may have been too late for this one.
        if self.stopped() { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
    }

    fn end(&self, which: usize) {
        if let Some(end) = &*lock(&self.lines[which]) {
            end();
        }
    }

    pub fn stop(&self) {
        self.now.store(true, Ordering::Relaxed);
        (0..self.lines.len()).for_each(|i| self.end(i));
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// The folders are being compared.
    #[default]
    Looking,
    /// So many files are done, out of so many.
    Busy(usize, usize),
    /// Both folders are the same, except for problems and what has to be decided.
    Done,
    /// The server cannot be reached, for example.
    Trouble(String),
    /// Another Flint takes care of this folder.
    Elsewhere,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub state: State,
    /// When both folders were the same the last time.
    pub last: Option<Instant>,
    pub ask: Option<Question>,
    /// Files that are left alone, and why.
    pub problems: BTreeMap<String, String>,
}

struct Shared {
    status: Mutex<Status>,
    /// What was done and nobody was told yet.
    news: Mutex<Option<News>>,
    /// The start of the server and how many changes of it are known here.
    known: Mutex<(u64, u64)>,
    closing: AtomicBool,
    stop: Arc<Stop>,
    /// Is called when there is something new to show.
    tell: Box<dyn Fn() + Send + Sync>,
}

#[derive(PartialEq)]
enum Wake {
    /// Something changed here.
    Here,
    /// Something changed on the server.
    There,
    /// Somebody does not want to wait.
    Now,
    Reply(Reply),
}

/// Runs until it is dropped.
pub struct Syncing {
    pub link: Link,
    shared: Arc<Shared>,
    wake: mpsc::Sender<Wake>,
    worker: JoinHandle<()>,
}

impl Syncing {
    /// `state` is where Flint keeps things about the folder.
    pub fn start(
        root: &Path,
        state: &Path,
        link: Link,
        history: bool,
        tell: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::default(),
            news: Mutex::default(),
            known: Mutex::default(),
            closing: AtomicBool::new(false),
            stop: Arc::default(),
            tell: Box::new(tell),
        });
        let (wake, woken) = mpsc::channel();
        let folder = Folder { root: root.to_owned(), state: state.to_owned(), history };
        let (own, to, waker) = (shared.clone(), link.clone(), wake.clone());
        let worker = thread::spawn(move || own.keep(&folder, &to, &waker, &woken));
        Self { link, shared, wake, worker }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    /// What was done since this was asked the last time.
    pub fn news(&self) -> Option<News> {
        lock(&self.shared.news).take()
    }

    pub fn answer(&self, reply: Reply) {
        lock(&self.shared.status).ask = None;
        let _ = self.wake.send(Wake::Reply(reply));
    }

    /// Compares at once, for example after the server could not be reached.
    pub fn now(&self) {
        let _ = self.wake.send(Wake::Now);
    }

    /// Sends what was written last and ends, or gives up after a while.
    pub fn close(self, most: Duration) {
        self.shared.closing.store(true, Ordering::Relaxed);
        self.now();
        self.wait(most);
    }

    fn wait(&self, most: Duration) {
        let end = Instant::now() + most;
        while !self.worker.is_finished() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Syncing {
    fn drop(&mut self) {
        self.shared.stop.stop();
        self.now();
        // Usually it ends at once. If not, it still does no harm: nobody else can begin before.
        self.wait(Duration::from_millis(200));
    }
}

struct Folder {
    root: PathBuf,
    state: PathBuf,
    history: bool,
}

/// Makes sure that only one Flint at a time takes care of a folder.
pub fn claim(state: &Path) -> io::Result<Option<File>> {
    fs::create_dir_all(state.join("sync"))?;
    // Windows only locks files that can be read.
    let file =
        File::options().create(true).read(true).append(true).open(state.join("sync/lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

impl Shared {
    fn show(&self, change: impl FnOnce(&mut Status)) {
        change(&mut lock(&self.status));
        (self.tell)();
    }

    fn ending(&self) -> bool {
        self.stop.stopped() || self.closing.load(Ordering::Relaxed)
    }

    fn keep(
        self: Arc<Self>,
        folder: &Folder,
        link: &Link,
        waker: &mpsc::Sender<Wake>,
        woken: &mpsc::Receiver<Wake>,
    ) {
        let (_claim, mut client) = loop {
            let opened = claim(&folder.state).and_then(|claim| {
                let Some(claim) = claim else { return Ok(None) };
                let (stop, link) = (self.stop.clone(), link.clone());
                let client = Client::open(&folder.root, &folder.state, link, folder.history, stop)?;
                Ok(Some((claim, client)))
            });
            match opened {
                Ok(Some(all)) => break all,
                Ok(None) => self.show(|s| s.state = State::Elsewhere),
                Err(e) => self.show(|s| s.state = State::Trouble(e.to_string())),
            }
            if self.ending() || self.rest(woken, SOON).is_none() {
                return;
            }
        };
        let (own, to, ear) = (self.clone(), link.clone(), waker.clone());
        let ear = thread::spawn(move || own.listen(&to, &ear));
        let waker = waker.clone();
        let mut watch = Watch::new(&folder.root, move || _ = waker.send(Wake::Here));
        let (mut reply, mut failed) = (None, 0);
        loop {
            // Whoever closes Flint has written something a moment ago.
            let ending = self.ending();
            let mut pause = LOOK_OFTEN;
            match self.compare(&mut client, reply.take()) {
                Ok(soon) => {
                    if watch
                        .as_mut()
                        .is_some_and(|w| w.folders(mix(&client.folders), &client.folders))
                    {
                        pause = LOOK;
                    }
                    pause = if soon { SOON } else { pause };
                    if failed > 0 || client.fresh() {
                        client.remember();
                    }
                    failed = 0;
                }
                Err(e) => {
                    if !self.stop.stopped() {
                        self.show(|s| s.state = State::Trouble(e.to_string()));
                    }
                    pause = RETRY[failed.min(RETRY.len() - 1)];
                    failed += 1;
                }
            }
            if ending || self.stop.stopped() || self.closing.load(Ordering::Relaxed) && failed > 0 {
                break;
            }
            // Something may have happened while the folders were compared.
            match self.next(&mut watch, woken, Instant::now() + pause, failed > 0) {
                Some(r) => reply = r,
                None => break,
            }
        }
        client.remember();
        self.stop.stop();
        let _ = ear.join();
    }

    /// Waits for a reason to compare again. There is nothing if it is time to end.
    #[allow(clippy::option_option)]
    fn next(
        &self,
        watch: &mut Option<Watch>,
        woken: &mpsc::Receiver<Wake>,
        due: Instant,
        offline: bool,
    ) -> Option<Option<Reply>> {
        loop {
            let mut wait = due.saturating_duration_since(Instant::now());
            // Without a server it does not help that something changed.
            if let Some(watch) = watch.as_mut().filter(|_| !offline) {
                match watch.changes() {
                    Ok(paths) if paths.iter().any(|p| !hidden(p)) => return Some(None),
                    Ok(_) => {}
                    Err(more) => wait = wait.min(more),
                }
            }
            if wait.is_zero() {
                return Some(None);
            }
            let (nap, clock) = (wait.min(NAP), SystemTime::now());
            match woken.recv_timeout(nap) {
                _ if self.stop.stopped() => return None,
                Ok(Wake::Reply(reply)) => return Some(Some(reply)),
                Ok(Wake::Now) => return Some(None),
                Ok(Wake::There) if !offline => return Some(None),
                Ok(_) => {}
                // This computer was asleep, and nobody knows what happened to the lines since.
                Err(RecvTimeoutError::Timeout) if clock.elapsed().is_ok_and(|e| e > nap + NAP) => {
                    self.stop.end(1);
                    return Some(None);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Waits a moment. There is nothing if it is time to end.
    fn rest(&self, woken: &mpsc::Receiver<Wake>, time: Duration) -> Option<()> {
        let end = Instant::now() + time;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            if self.ending() || woken.recv_timeout(left) == Err(RecvTimeoutError::Disconnected) {
                return None;
            }
        }
        (!self.ending()).then_some(())
    }

    /// Compares until nothing is left to do. Returns whether to look again soon.
    fn compare(&self, client: &mut Client, mut reply: Option<Reply>) -> io::Result<bool> {
        // This only shows if it takes a while.
        let start = Instant::now();
        let show = |done, all| {
            if start.elapsed() > Duration::from_millis(400) {
                self.show(|s| s.state = State::Busy(done, all));
            }
        };
        loop {
            let turn = client.round(reply.take(), &show);
            *lock(&self.known) = client.known();
            let news = client.news();
            let problems = news.problems.clone();
            if news.anything() {
                lock(&self.news).get_or_insert_default().add(news);
            }
            let turn = turn?;
            if turn.on && !self.stop.stopped() {
                continue;
            }
            self.show(|s| {
                (s.state, s.last, s.ask) = (State::Done, Some(Instant::now()), turn.ask);
                s.problems = problems;
            });
            return Ok(turn.soon);
        }
    }

    /// Waits for changes on the server.
    fn listen(&self, link: &Link, waker: &mpsc::Sender<Wake>) {
        let mut failed = 0;
        while !self.stop.stopped() {
            // The other line is the first to find the server.
            if lock(&self.known).0 != 0 && self.hear(link, waker, &mut failed).is_err() {
                let _ = waker.send(Wake::There);
            }
            let end = Instant::now() + RETRY[failed.min(RETRY.len() - 1)];
            failed += 1;
            while !self.stop.stopped() && Instant::now() < end {
                thread::sleep(Duration::from_millis(50));
                // As soon as there is a server again, this one should know as well.
                if lock(&self.known).0 != 0 && matches!(lock(&self.status).state, State::Done) {
                    break;
                }
            }
        }
    }

    fn hear(&self, link: &Link, waker: &mpsc::Sender<Wake>, failed: &mut usize) -> io::Result<()> {
        let (mut line, run, _) = call(link, &device())?;
        self.stop.watch(1, &line)?;
        line.patience(PULSE + PATIENCE)?;
        let mut since = 0;
        while !self.stop.stopped() {
            line.say(&Ask::Wait { since })?;
            line.flush()?;
            let Answer::Now { seq } = line.hear()? else { return Err(odd()) };
            *failed = 0;
            let known = *lock(&self.known);
            if seq != since && known != (run, seq) {
                let _ = waker.send(Wake::There);
            }
            since = seq;
        }
        Ok(())
    }
}

/// Whether something in the folder never leaves this device.
fn hidden(path: &Path) -> bool {
    path.iter().any(|p| p.to_string_lossy().starts_with('.'))
}
