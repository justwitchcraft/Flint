//! Spelling, checked with the Hunspell dictionaries that are installed on this computer.

use encoding_rs::Encoding;
use spellbook::Dictionary;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::{env, fs, io, thread};

/// Words that are remembered before all of them are checked again.
const KEPT: usize = 50_000;

/// How many corrections are offered.
const IDEAS: usize = 5;

/// A dictionary on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Such as `en_US`.
    pub code: String,
    /// Such as `English (US)`.
    pub name: String,
    /// Its two files, without the endings.
    path: PathBuf,
}

/// Where dictionaries usually are. The first folder is for those that nobody installs.
pub fn folders(own: Option<PathBuf>) -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let home = |p: &str| home.as_ref().map(|h| h.join(p));
    let listed = env::var_os("DICPATH");
    let listed: Vec<_> = listed.iter().flat_map(env::split_paths).collect();
    let all = [
        own,
        home(".local/share/hunspell"),
        home("Library/Spelling"),
        Some("/usr/share/hunspell".into()),
        Some("/usr/share/myspell/dicts".into()),
        Some("/usr/share/myspell".into()),
        Some("/usr/local/share/hunspell".into()),
        Some("/Library/Spelling".into()),
    ];
    all.into_iter().flatten().chain(listed).collect()
}

fn language(code: &str) -> &str {
    code.split('_').next().unwrap_or(code)
}

fn title(code: &str) -> &str {
    match language(code) {
        "be" => "Belarusian",
        "bg" => "Bulgarian",
        "ca" => "Catalan",
        "cs" => "Czech",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "eo" => "Esperanto",
        "es" => "Spanish",
        "et" => "Estonian",
        "fi" => "Finnish",
        "fr" => "French",
        "hr" => "Croatian",
        "hu" => "Hungarian",
        "it" => "Italian",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "nb" | "no" => "Norwegian",
        "nl" => "Dutch",
        "nn" => "Norwegian Nynorsk",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sr" => "Serbian",
        "sv" => "Swedish",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        _ => code,
    }
}

/// All dictionaries in these folders, sorted by name.
pub fn found(folders: &[PathBuf]) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for entry in folders.iter().filter_map(|f| fs::read_dir(f).ok()).flatten().flatten() {
        let path = entry.path();
        let rules = path.extension().is_some_and(|e| e == "aff");
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|_| rules) else {
            continue;
        };
        let code = stem.replace('-', "_");
        if path.with_extension("dic").is_file() && out.iter().all(|f| f.code != code) {
            out.push(Found { name: String::new(), code, path: path.with_extension("") });
        }
    }
    let codes: Vec<String> = out.iter().map(|f| f.code.clone()).collect();
    for f in &mut out {
        // The country only matters if there is a choice.
        let same = codes.iter().filter(|c| language(c) == language(&f.code)).count();
        let country = f.code.split_once('_').map_or("", |c| c.1).replace('_', " ");
        f.name = title(&f.code).to_owned();
        if same > 1 && !country.is_empty() && f.name != f.code {
            f.name += &format!(" ({country})");
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The dictionaries that are used if none were chosen: one for every language, as nobody installs
/// one for nothing. Where a system comes with many of them, those for the languages of the desktop.
pub fn usual(found: &[Found], desktop: &[String]) -> Vec<String> {
    let mut languages: Vec<&str> = found.iter().map(|f| language(&f.code)).collect();
    languages.sort_unstable();
    languages.dedup();
    let many = languages.len() > 3;
    let wanted = |l: &&str| !many || *l == "en" || desktop.iter().any(|d| language(d) == *l);
    let best = |l: &str| {
        let twice = format!("{l}_{}", l.to_uppercase());
        let rank = |f: &&Found| match f.code.as_str() {
            c if desktop.iter().any(|d| d == c) => 0,
            c if c == twice || c == "en_US" => 1,
            _ => 2,
        };
        found.iter().filter(|f| language(&f.code) == l).min_by_key(rank).map(|f| f.code.clone())
    };
    languages.iter().filter(|l| wanted(l)).filter_map(|l| best(l)).collect()
}

/// The languages of the desktop, such as `pl_PL`.
pub fn desktop() -> Vec<String> {
    let set = ["LC_ALL", "LANG", "LANGUAGE"].iter().filter_map(|name| env::var(name).ok());
    let codes = set.flat_map(|v| v.split(':').map(str::to_owned).collect::<Vec<_>>());
    codes.map(|c| c.split(['.', '@']).next().unwrap_or("").to_owned()).collect()
}

/// Reads a file of a dictionary, which tells itself how it is encoded.
fn read(path: &Path, encoding: &'static Encoding) -> io::Result<String> {
    Ok(encoding.decode(&fs::read(path)?).0.into_owned())
}

fn open(path: &Path) -> Option<Dictionary> {
    let rules = path.with_extension("aff");
    let bytes = fs::read(&rules).ok()?;
    let set = bytes.split(|b| *b == b'\n').find_map(|l| l.strip_prefix(b"SET "));
    let name = set.map(|s| String::from_utf8_lossy(s).trim().to_uppercase()).unwrap_or_default();
    // Hunspell has names of its own for some of them.
    let label = match name.as_str() {
        "" => "UTF-8".to_owned(),
        n if n.starts_with("ISO8859") => n.replacen("ISO8859", "ISO-8859", 1),
        n if n.starts_with("MICROSOFT-CP") => n.replacen("MICROSOFT-CP", "WINDOWS-", 1),
        n => n.to_owned(),
    };
    let encoding = Encoding::for_label(label.as_bytes())?;
    let words = read(&path.with_extension("dic"), encoding).ok()?;
    Dictionary::new(&read(&rules, encoding).ok()?, &words).ok()
}

/// The alphabet of a letter. Words in another one than those of the dictionaries are left alone.
fn alphabet(c: char) -> u8 {
    match c {
        'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => 1,
        '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => 2,
        '\u{400}'..='\u{52f}' => 3,
        _ => 0,
    }
}

/// How many letters have to be typed, left out, changed or swapped to get from one to the other.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let same = a[i - 1] == b[j - 1];
            let mut n = (rows[i - 1][j] + 1).min(row[j - 1] + 1);
            n = n.min(rows[i - 1][j - 1] + usize::from(!same));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                n = n.min(rows[i - 2][j - 2] + 1);
            }
            row.push(n);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// What a word may have been meant to be, the most likely first.
fn ideas(all: &[Dictionary], word: &str) -> Vec<String> {
    let letters = |s: &str| s.chars().collect::<Vec<_>>();
    let mut out: Vec<((usize, usize, usize), String)> = Vec::new();
    for d in all {
        let mut found = Vec::new();
        d.suggest(word, &mut found);
        for (k, idea) in found.into_iter().enumerate() {
            // A missing accent is a smaller mistake than a wrong letter.
            let (a, b) = (crate::find::fold(word), crate::find::fold(&idea));
            let far = distance(&letters(&a), &letters(&b));
            let near = distance(&letters(word), &letters(&idea));
            let split = idea.contains('-') && !word.contains('-');
            if !split && out.iter().all(|(_, o)| *o != idea) {
                out.push(((far, near, k), idea));
            }
        }
    }
    out.sort();
    let best = out.first().map_or(0, |o| o.0.0);
    let close = out.into_iter().filter(|o| o.0.0 <= best + 1).map(|o| o.1);
    close.take(IDEAS).collect()
}

/// Corrections for a word that someone is waiting for.
struct Asked {
    word: String,
    answer: mpsc::Receiver<Vec<String>>,
    ideas: Option<Vec<String>>,
}

/// Knows which words are written correctly.
#[derive(Default)]
pub struct Spelling {
    /// The dictionaries in use, by their codes.
    pub used: Vec<String>,
    dictionaries: Arc<Vec<Dictionary>>,
    alphabets: Vec<u8>,
    waiting: Option<mpsc::Receiver<Vec<Dictionary>>>,
    /// Words that were added by hand, and the file they are in.
    own: BTreeSet<String>,
    list: Option<PathBuf>,
    judged: RefCell<HashMap<String, bool>>,
    asked: RefCell<Option<Asked>>,
    /// Changes whenever a word may be judged differently.
    pub version: u64,
}

impl Spelling {
    /// `list` is the file with the words that were added by hand.
    pub fn new(list: Option<PathBuf>) -> Self {
        let text = list.as_ref().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
        let own = text.lines().map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned);
        Self { own: own.collect(), list, ..Self::default() }
    }

    /// Reads dictionaries in the background, which can take a while, and calls `wake` after that.
    pub fn choose(
        &mut self,
        found: &[Found],
        codes: Vec<String>,
        wake: impl Fn() + Send + 'static,
    ) {
        if self.used == codes {
            return;
        }
        let paths: Vec<PathBuf> =
            found.iter().filter(|f| codes.contains(&f.code)).map(|f| f.path.clone()).collect();
        self.alphabets = codes
            .iter()
            .map(|c| match language(c) {
                "el" => 2,
                "be" | "bg" | "kk" | "ky" | "mk" | "mn" | "ru" | "sr" | "uk" => 3,
                _ => 1,
            })
            .collect();
        self.used = codes;
        self.take(Vec::new());
        let (answer, waiting) = mpsc::channel();
        self.waiting = Some(waiting);
        thread::spawn(move || {
            let all: Vec<_> = paths.iter().filter_map(|p| open(p)).collect();
            if answer.send(all).is_ok() {
                wake();
            }
        });
    }

    fn take(&mut self, dictionaries: Vec<Dictionary>) {
        self.dictionaries = Arc::new(dictionaries);
        self.forget_judged();
    }

    fn forget_judged(&mut self) {
        self.judged.borrow_mut().clear();
        *self.asked.borrow_mut() = None;
        self.version += 1;
    }

    /// Takes over dictionaries that have been read.
    pub fn update(&mut self) {
        if let Some(all) = self.waiting.as_ref().and_then(|w| w.try_recv().ok()) {
            self.waiting = None;
            self.take(all);
        }
    }

    pub fn ready(&self) -> bool {
        !self.dictionaries.is_empty()
    }

    /// True while dictionaries are being read.
    pub fn reading(&self) -> bool {
        self.waiting.is_some()
    }

    /// True for words that were added by hand.
    pub fn added(&self, word: &str) -> bool {
        self.own.contains(word) || self.own.contains(&word.to_lowercase())
    }

    /// Whether a word is fine, or none that could be judged.
    pub fn right(&self, word: &str) -> bool {
        let mut last = ' ';
        for c in word.chars() {
            let apart = matches!(c, '\'' | '\u{2019}' | '-');
            if !apart && !self.alphabets.contains(&alphabet(c)) {
                return true;
            }
            // Names such as `GitHub` and `iPhone`.
            if c.is_uppercase() && last.is_lowercase() {
                return true;
            }
            last = c;
        }
        let capitals = !word.chars().any(char::is_lowercase);
        if capitals || word.chars().count() < 2 || !self.ready() {
            return true;
        }
        if let Some(known) = self.judged.borrow().get(word) {
            return *known;
        }
        let plain = word.replace('\u{2019}', "'");
        let right = self.added(&plain) || self.dictionaries.iter().any(|d| d.check(&plain));
        let mut judged = self.judged.borrow_mut();
        if judged.len() > KEPT {
            judged.clear();
        }
        judged.insert(word.to_owned(), right);
        right
    }

    /// What a word may have been meant to be. `None` while that is being found out, and `wake` is
    /// called after that.
    pub fn ideas(&self, word: &str, wake: impl Fn() + Send + 'static) -> Option<Vec<String>> {
        let mut asked = self.asked.borrow_mut();
        if asked.as_ref().is_none_or(|a| a.word != word) {
            let (send, answer) = mpsc::channel();
            let (all, plain) = (self.dictionaries.clone(), word.replace('\u{2019}', "'"));
            thread::spawn(move || {
                if send.send(ideas(&all, &plain)).is_ok() {
                    wake();
                }
            });
            *asked = Some(Asked { word: word.to_owned(), answer, ideas: None });
        }
        let asked = asked.as_mut()?;
        if asked.ideas.is_none() {
            asked.ideas = asked.answer.try_recv().ok();
        }
        asked.ideas.clone()
    }

    /// Adds a word, or takes it away again.
    pub fn learn(&mut self, word: &str, known: bool) -> io::Result<()> {
        let word = word.replace('\u{2019}', "'");
        if known {
            self.own.insert(word);
        } else {
            self.own.remove(&word.to_lowercase());
            self.own.remove(&word);
        }
        self.forget_judged();
        let Some(path) = &self.list else { return Ok(()) };
        path.parent().map_or(Ok(()), fs::create_dir_all)?;
        let text: String = self.own.iter().map(|w| format!("{w}\n")).collect();
        crate::vault::write_atomic(path, &text)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RULES: &str = "TRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n";

    /// Writes a dictionary with these words into a folder.
    pub fn write(folder: &Path, code: &str, set: &str, words: &[&str]) {
        fs::create_dir_all(folder).unwrap();
        let encoding =
            if set == "ISO8859-2" { encoding_rs::ISO_8859_2 } else { encoding_rs::UTF_8 };
        let words = format!("{}\n{}\n", words.len(), words.join("\n"));
        let rules = format!("SET {set}\n{RULES}");
        fs::write(folder.join(format!("{code}.aff")), encoding.encode(&rules).0).unwrap();
        fs::write(folder.join(format!("{code}.dic")), encoding.encode(&words).0).unwrap();
    }

    impl Spelling {
        /// Waits until the dictionaries have been read.
        pub fn wait(&mut self) {
            if let Some(w) = self.waiting.take() {
                self.take(w.recv().unwrap());
            }
        }

        pub fn with(folder: &Path) -> Self {
            let found = found(&[folder.to_owned()]);
            let mut s = Self::new(Some(folder.join("own/words.txt")));
            s.choose(&found, found.iter().map(|f| f.code.clone()).collect(), || {});
            s.wait();
            s
        }

        fn now(&self, word: &str) -> Vec<String> {
            loop {
                if let Some(ideas) = self.ideas(word, || {}) {
                    return ideas;
                }
                thread::yield_now();
            }
        }
    }

    pub fn folder(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("flint-spell-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn dictionaries_are_found_and_chosen() {
        let dir = folder("found");
        for code in ["en_GB", "en_US", "pl_PL", "eo", "de_AT", "de_DE"] {
            write(&dir, code, "UTF-8", &["a"]);
        }
        fs::write(dir.join("hyph_en.dic"), "").unwrap();
        let all = found(&[dir.join("missing"), dir.clone(), dir.clone()]);
        let names: Vec<_> = all.iter().map(|f| f.name.as_str()).collect();
        let want = ["English (GB)", "English (US)", "Esperanto", "German (AT)", "German (DE)"];
        assert_eq!(names, [&want[..], &["Polish"]].concat());
        let usual = |desktop: &str| usual(&all, &[desktop.to_owned()]);
        // There are many, so only those for the desktop are taken, and English.
        assert_eq!(usual("pl_PL"), ["en_US", "pl_PL"]);
        assert_eq!(
            (usual("de_AT"), usual("en_GB")),
            (vec!["de_AT".into(), "en_US".into()], vec!["en_GB".into()])
        );
        let few: Vec<_> = all.iter().filter(|f| f.code != "eo").cloned().collect();
        assert_eq!(super::usual(&few, &["en_US".into()]), ["de_DE", "en_US", "pl_PL"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn words_are_judged_and_corrected() {
        let dir = folder("words");
        write(&dir, "en_US", "UTF-8", &["garden/S", "the", "don't", "wi-fi", "tech"]);
        write(&dir, "pl_PL", "ISO8859-2", &["żółw", "zrób", "ogród"]);
        let mut s = Spelling::with(&dir);
        for word in ["gardens", "Garden", "żółw", "Żółw", "don\u{2019}t", "wi-fi"] {
            assert!(s.right(word), "{word}");
        }
        // Names, numbers and other alphabets are not judged.
        for word in ["GitHub", "NASA", "b2b", "сад", "庭", "x"] {
            assert!(s.right(word), "{word}");
        }
        for word in ["gardn", "Gardn", "teh", "zrob", "żołw"] {
            assert!(!s.right(word), "{word}");
        }
        assert_eq!((s.now("gardn"), s.now("teh")[0].as_str()), (vec!["garden".into()], "the"));
        assert_eq!((s.now("zrob"), s.now("Ogrod")), (vec!["zrób".into()], vec!["Ogród".into()]));
        // Added words are kept in a file of their own.
        s.learn("Flint", true).unwrap();
        s.learn("vault", true).unwrap();
        assert!(s.right("Flint") && s.right("Vault") && !s.right("flint"));
        assert_eq!(fs::read_to_string(dir.join("own/words.txt")).unwrap(), "Flint\nvault\n");
        s.learn("Vault", false).unwrap();
        assert!(!s.right("vault") && Spelling::with(&dir).right("Flint"));
        fs::remove_dir_all(dir).unwrap();
    }
}
