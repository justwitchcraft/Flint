//! Notices when other programs change files in the vault.

use notify::{Config, Event, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Files often change several times in a row. This is how long to wait for the next change, and
/// how long to put up with it if there is no end to them.
const PAUSE: Duration = Duration::from_millis(150);
const LONGEST: Duration = Duration::from_secs(2);

/// Linux watches folders one by one, so hidden ones such as `.git` can be left out.
const ONE_BY_ONE: bool = cfg!(any(target_os = "linux", target_os = "android"));

pub struct Watch {
    root: PathBuf,
    watcher: RecommendedWatcher,
    events: mpsc::Receiver<PathBuf>,
    watched: HashSet<PathBuf>,
    /// Identifies the folders that were given last, and whether all of them are watched.
    known: (u64, bool),
    changed: BTreeSet<PathBuf>,
    /// When the first and the last of the changes were noticed.
    since: Option<(Instant, Instant)>,
}

impl Watch {
    /// Calls `wake` from another thread when something changed. `None` if the system does not
    /// tell about changes, for example because there are too many folders.
    pub fn new(root: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (send, events) = mpsc::channel();
        let all = root.to_owned();
        let told = move |event: notify::Result<Event>| {
            // Changes may have been missed, so everything has to be looked at.
            let missed = event.as_ref().map_or(true, Event::need_rescan);
            let paths = event.ok().filter(|_| !missed).map(|e| e.paths);
            let paths = paths.unwrap_or_else(|| vec![all.clone()]);
            if paths.into_iter().filter(|p| send.send(p.clone()).is_ok()).count() > 0 {
                wake();
            }
        };
        let config = Config::default().with_event_kinds(EventKindMask::CORE);
        let mut watcher = RecommendedWatcher::new(told, config).ok()?;
        let mode = if ONE_BY_ONE { RecursiveMode::NonRecursive } else { RecursiveMode::Recursive };
        watcher.watch(root, mode).ok()?;
        // The folder was read before it was watched, so it has to be read once more.
        let changed = BTreeSet::from([PathBuf::new()]);
        let (watched, root) = (HashSet::new(), root.to_owned());
        Some(Self { root, watcher, events, watched, known: (0, false), changed, since: None })
    }

    /// Tells which folders there are. The key changes with them. Returns false if some of them
    /// cannot be watched.
    pub fn folders(&mut self, key: u64, folders: &[PathBuf]) -> bool {
        if !ONE_BY_ONE || self.known.0 == key {
            return !ONE_BY_ONE || self.known.1;
        }
        // Folders that are gone are no longer watched by themselves.
        let now: HashSet<&PathBuf> = folders.iter().collect();
        self.watched.retain(|f| now.contains(f));
        let new = folders.iter().filter(|f| !self.watched.contains(*f));
        let mut fine = true;
        for folder in new.cloned().collect::<Vec<_>>() {
            let path = self.root.join(&folder);
            match self.watcher.watch(&path, RecursiveMode::NonRecursive) {
                Ok(()) => _ = self.watched.insert(folder),
                Err(_) => fine &= !path.is_dir(),
            }
            // Something may have changed there before it was watched.
            self.changed.insert(PathBuf::new());
        }
        self.known = (key, fine);
        fine
    }

    /// Paths in the vault that changed, once it is quiet again, or how long to wait for that.
    pub fn changes(&mut self) -> Result<Vec<PathBuf>, Duration> {
        for path in self.events.try_iter() {
            let now = Instant::now();
            self.since = Some((self.since.map_or(now, |s| s.0), now));
            // Folders that were moved away can still be heard of.
            if let Ok(path) = path.strip_prefix(&self.root) {
                // Another folder may have this name now.
                if self.watched.remove(path) {
                    self.known.0 = 0;
                }
                self.changed.insert(path.to_owned());
            }
        }
        match self.since {
            Some((first, last)) if last.elapsed() < PAUSE && first.elapsed() < LONGEST => {
                Err(PAUSE.saturating_sub(last.elapsed()).max(Duration::from_millis(10)))
            }
            _ => {
                self.since = None;
                Ok(std::mem::take(&mut self.changed).into_iter().collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn changes_are_told_once_it_is_quiet() {
        // Changes are told with the real path, which this is not on a Mac.
        let dir = crate::system::real(&std::env::temp_dir()).unwrap();
        let dir = dir.join(format!("flint-{}-watch", std::process::id()));
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = woken.clone();
        let mut watch =
            Watch::new(&dir, move || _ = counter.fetch_add(1, Ordering::Relaxed)).unwrap();
        assert!(watch.folders(1, &["a".into()]));
        // Folders have to be read after they are watched, or something could be missed.
        assert_eq!(watch.changes(), Ok(vec![PathBuf::new()]));
        fs::write(dir.join("a/N.md"), "one").unwrap();
        fs::write(dir.join("a/N.md"), "two").unwrap();
        fs::write(dir.join("M.md"), "").unwrap();
        let next = |watch: &mut Watch| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                match watch.changes() {
                    // Windows also says that the folder of a file changed, and a Mac may tell about
                    // what happened before.
                    Ok(mut paths) if !paths.is_empty() => {
                        let all = paths.clone();
                        paths.retain(|p| {
                            !p.starts_with(".git")
                                && !all.iter().any(|o| o != p && o.starts_with(p))
                        });
                        return paths;
                    }
                    Ok(_) => std::thread::sleep(Duration::from_millis(5)),
                    Err(wait) => std::thread::sleep(wait),
                }
            }
            Vec::new()
        };
        assert_eq!(next(&mut watch), [PathBuf::from("M.md"), PathBuf::from("a/N.md")]);
        assert!(woken.load(Ordering::Relaxed) > 0);
        // A folder that takes the place of another one is watched as well.
        fs::rename(dir.join("a"), dir.join("b")).unwrap();
        fs::create_dir(dir.join("a")).unwrap();
        assert_eq!(next(&mut watch), [PathBuf::from("a"), PathBuf::from("b")]);
        assert!(watch.folders(1, &["a".into(), "b".into()]));
        // Elsewhere it was watched all the time, so nothing could be missed.
        if ONE_BY_ONE {
            assert_eq!(next(&mut watch), [PathBuf::new()]);
        }
        fs::write(dir.join("a/New.md"), "").unwrap();
        assert_eq!(next(&mut watch), [PathBuf::from("a/New.md")]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
