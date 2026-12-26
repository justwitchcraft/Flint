//! What files were when they were last the same here and on the server. Only this tells which side
//! changed something, and it is what two changes are joined with.

use super::shelf::Sum;
use crate::vault::write_atomic;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Longer notes are not kept, so changes to them on both sides lead to two notes.
const LONGEST: usize = 2 << 20;

pub struct Base {
    dir: PathBuf,
    pub sums: BTreeMap<String, Sum>,
    /// How many files have the same contents.
    uses: HashMap<Sum, usize>,
    /// Lines that still have to be written down.
    new: String,
}

impl Base {
    /// Reads a list to which every change was added at the end. If the last ones got lost in a
    /// crash, the files are compared again, and that is all. It begins with the mark of its
    /// server, because nothing of it is true for another one.
    pub fn open(dir: &Path, mark: &str) -> io::Result<Self> {
        fs::create_dir_all(dir.join("texts"))?;
        let list = match fs::read(dir.join("base.log")) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            list => list.unwrap_or_default(),
        };
        let (dir, sums, uses) = (dir.to_owned(), BTreeMap::new(), HashMap::new());
        let mut base = Self { dir, sums, uses, new: String::new() };
        let list = String::from_utf8_lossy(&list);
        let own = list.split_once('\n').filter(|(first, _)| *first == mark);
        let list = own.map_or("", |(_, rest)| rest);
        for line in list.lines() {
            match serde_json::from_str::<(String, Option<Sum>)>(line) {
                Ok((path, Some(sum))) => _ = base.sums.insert(path, sum),
                Ok((path, None)) => _ = base.sums.remove(&path),
                Err(_) => {}
            }
        }
        base.sums.values().for_each(|s| *base.uses.entry(*s).or_default() += 1);
        let cut = !list.is_empty() && !list.ends_with('\n');
        if own.is_none() || cut || list.lines().count() > 2 * base.sums.len() + 100 {
            let lines = base.sums.iter().map(|(path, sum)| line(path, Some(*sum)));
            let list = format!("{mark}\n{}", lines.collect::<String>());
            write_atomic(&base.dir.join("base.log"), &list)?;
        }
        for text in fs::read_dir(base.dir.join("texts"))?.filter_map(Result::ok) {
            let sum = Sum::try_from(text.file_name().to_string_lossy().into_owned());
            if sum.is_ok_and(|s| !base.uses.contains_key(&s)) {
                let _ = fs::remove_file(text.path());
            }
        }
        Ok(base)
    }

    pub fn set(&mut self, path: &str, sum: Option<Sum>) {
        let old = match sum {
            Some(sum) => {
                *self.uses.entry(sum).or_default() += 1;
                self.sums.insert(path.to_owned(), sum)
            }
            None => self.sums.remove(path),
        };
        if let Some(old) = old
            && let Some(uses) = self.uses.get_mut(&old)
        {
            *uses -= 1;
            if *uses == 0 {
                self.uses.remove(&old);
                let _ = fs::remove_file(self.place(old));
            }
        }
        if old != sum {
            self.new.push_str(&line(path, sum));
        }
    }

    /// Writes down what was set.
    pub fn save(&mut self) -> io::Result<()> {
        if !self.new.is_empty() {
            let list = self.dir.join("base.log");
            let mut list = File::options().append(true).create(true).open(list)?;
            list.write_all(self.new.as_bytes())?;
            self.new.clear();
        }
        Ok(())
    }

    fn place(&self, sum: Sum) -> PathBuf {
        self.dir.join("texts").join(sum.to_string())
    }

    /// Keeps the text of a note. It is only needed if the note changes on both sides, so it does
    /// no harm if this fails.
    pub fn keep(&self, sum: Sum, text: &[u8]) {
        if text.len() <= LONGEST && self.uses.contains_key(&sum) {
            let _ = fs::write(self.place(sum), text);
        }
    }

    pub fn text(&self, sum: Sum) -> Option<String> {
        let text = fs::read(self.place(sum)).ok()?;
        (Sum::of(&text) == sum).then(|| String::from_utf8(text).ok())?
    }
}

fn line(path: &str, sum: Option<Sum>) -> String {
    serde_json::to_string(&(path, sum)).unwrap_or_default() + "\n"
}

#[cfg(test)]
mod tests {
    use super::super::shelf::tests::Place;
    use super::*;

    #[test]
    fn what_was_the_same_is_remembered() {
        let d = Place::new("base");
        let dir = d.state().join("sync");
        let (one, two) = (Sum::of(b"one"), Sum::of(b"two"));
        let mut base = Base::open(&dir, "one").unwrap();
        base.set("A.md", Some(one));
        base.set("B \"b\"\n.md", Some(one));
        base.keep(one, b"one");
        base.set("A.md", Some(two));
        base.keep(two, b"two");
        base.save().unwrap();
        base.set("C.md", Some(two));
        base.set("C.md", None);
        base.save().unwrap();
        let mut base = Base::open(&dir, "one").unwrap();
        let sums = [("A.md".to_owned(), two), ("B \"b\"\n.md".to_owned(), one)];
        assert_eq!(base.sums, BTreeMap::from(sums));
        assert_eq!((base.text(one), base.text(two)), (Some("one".into()), Some("two".into())));
        // Texts that no file has any more are gone, and changed ones are not used.
        base.set("A.md", None);
        assert_eq!(base.text(two), None);
        fs::write(base.place(one), "other").unwrap();
        assert_eq!(base.text(one), None);
        base.save().unwrap();
        // A line that was cut off by a crash does not spoil the next one.
        let list = dir.join("base.log");
        let cut = fs::read_to_string(&list).unwrap() + "[\"D.md\",\"00";
        fs::write(&list, cut).unwrap();
        let mut base = Base::open(&dir, "one").unwrap();
        base.set("E.md", Some(two));
        base.save().unwrap();
        let base = Base::open(&dir, "one").unwrap();
        assert_eq!(base.sums.keys().collect::<Vec<_>>(), ["B \"b\"\n.md", "E.md"]);
        // Another server knows nothing about these files, and then neither does this one.
        assert!(Base::open(&dir, "two").unwrap().sums.is_empty());
        assert!(Base::open(&dir, "one").unwrap().sums.is_empty());
    }

    #[test]
    fn the_list_does_not_grow_forever() {
        let d = Place::new("grow");
        let mut base = Base::open(&d.state(), "one").unwrap();
        for i in 0..500u32 {
            base.set("A.md", Some(Sum::of(&i.to_be_bytes())));
        }
        base.save().unwrap();
        drop(base);
        let base = Base::open(&d.state(), "one").unwrap();
        assert_eq!(base.sums["A.md"], Sum::of(&499u32.to_be_bytes()));
        assert_eq!(fs::read_to_string(d.state().join("base.log")).unwrap().lines().count(), 2);
    }
}
