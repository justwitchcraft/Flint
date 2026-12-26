//! What has to be done so that two folders become the same.

use super::shelf::{Entry, Found, Sum, Unclear};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Both sides are the same already.
    Agree,
    Fetch,
    Give,
    RemoveHere,
    RemoveThere,
    /// Both sides changed.
    Join,
}

/// Compares what a file is here and on the server with what it was when both were the same.
fn step(base: Option<Sum>, here: Option<Sum>, there: Option<Sum>) -> Option<Step> {
    Some(match () {
        () if here == there => return (base != here).then_some(Step::Agree),
        () if here == base && there.is_some() => Step::Fetch,
        () if here == base => Step::RemoveHere,
        () if there == base && here.is_some() => Step::Give,
        () if there == base => Step::RemoveThere,
        // What was written in one place counts more than that it was deleted in the other.
        () if here.is_none() => Step::Fetch,
        () if there.is_none() => Step::Give,
        () => Step::Join,
    })
}

/// A file that got another name on the other side.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub from: String,
    pub to: String,
    /// What is in it on the side where it still has the old name.
    pub sum: Sum,
    /// What it was when both sides were the same. If this is something else, it was changed too.
    pub base: Sum,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub agree: Vec<String>,
    pub move_here: Vec<Moved>,
    pub move_there: Vec<Moved>,
    pub remove_here: Vec<(String, Sum)>,
    pub remove_there: Vec<(String, Sum)>,
    pub fetch: Vec<(String, Entry)>,
    pub give: Vec<(String, Entry)>,
    /// What they are here and there.
    pub join: Vec<(String, Entry, Entry)>,
}

impl Plan {
    pub fn new(
        base: &BTreeMap<String, Sum>,
        found: &Found,
        there: &BTreeMap<String, Entry>,
        unclear: &Unclear,
    ) -> Self {
        let here = &found.files;
        let clear = |path: &&String| !found.unclear.covers(path) && !unclear.covers(path);
        let mut plan = Self::default();
        let paths: BTreeSet<&String> = base.keys().chain(here.keys()).chain(there.keys()).collect();
        for path in paths.into_iter().filter(clear) {
            let (b, h, t) = (base.get(path).copied(), here.get(path), there.get(path));
            let own = path.clone();
            match (step(b, h.map(|e| e.sum), t.map(|e| e.sum)), h, t) {
                (Some(Step::Agree), ..) => plan.agree.push(own),
                (Some(Step::Fetch), _, Some(t)) => plan.fetch.push((own, *t)),
                (Some(Step::Give), Some(h), _) => plan.give.push((own, *h)),
                (Some(Step::RemoveHere), Some(h), _) => plan.remove_here.push((own, h.sum)),
                (Some(Step::RemoveThere), _, Some(t)) => plan.remove_there.push((own, t.sum)),
                (Some(Step::Join), Some(h), Some(t)) => plan.join.push((own, *h, *t)),
                _ => {}
            }
        }
        plan.move_here = moves(&mut plan.remove_here, &mut plan.fetch, here);
        plan.move_there = moves(&mut plan.remove_there, &mut plan.give, there);
        let changed = follow(&mut plan.give, &mut plan.fetch, base, there, here);
        plan.move_here.extend(changed);
        let changed = follow(&mut plan.fetch, &mut plan.give, base, here, there);
        plan.move_there.extend(changed);
        plan
    }

    /// How many files something is done with.
    pub fn len(&self) -> usize {
        let moves = self.move_here.len() + self.move_there.len();
        let gone = self.remove_here.len() + self.remove_there.len();
        moves + gone + self.fetch.len() + self.give.len() + self.join.len()
    }
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// Finds files that did not go away but have another name now. This saves sending them again, and
/// the trash is not filled with files that nobody deleted. `side` is where they have the old name.
fn moves(
    gone: &mut Vec<(String, Sum)>,
    new: &mut Vec<(String, Entry)>,
    side: &BTreeMap<String, Entry>,
) -> Vec<Moved> {
    let mut free: HashMap<Sum, Vec<String>> = HashMap::new();
    gone.iter().for_each(|(path, sum)| free.entry(*sum).or_default().push(path.clone()));
    let mut out = Vec::new();
    new.retain(|(to, entry)| {
        let Some(from) = free.get_mut(&entry.sum) else { return true };
        if from.is_empty() || side.contains_key(to) {
            return true;
        }
        // Among several with the same contents, one with the same name is most likely.
        let i = from.iter().position(|f| name(f) == name(to)).unwrap_or(0);
        let (sum, base) = (entry.sum, entry.sum);
        out.push(Moved { from: from.remove(i), to: to.clone(), sum, base });
        false
    });
    let moved: BTreeSet<&String> = out.iter().map(|m| &m.from).collect();
    gone.retain(|(path, _)| !moved.contains(path));
    out
}

/// Finds files that were changed on one side and got another name on the other one, `renamed`.
/// The change goes with the new name, or there would be two files.
fn follow(
    changed: &mut Vec<(String, Entry)>,
    new: &mut Vec<(String, Entry)>,
    base: &BTreeMap<String, Sum>,
    renamed: &BTreeMap<String, Entry>,
    side: &BTreeMap<String, Entry>,
) -> Vec<Moved> {
    let mut free: HashMap<Sum, Vec<String>> = HashMap::new();
    for (path, entry) in new.iter() {
        if !base.contains_key(path) && !side.contains_key(path) {
            free.entry(entry.sum).or_default().push(path.clone());
        }
    }
    let mut out = Vec::new();
    changed.retain(|(from, entry)| {
        let Some(old) = base.get(from).filter(|_| !renamed.contains_key(from)) else { return true };
        let Some(to) = free.get_mut(old).filter(|to| !to.is_empty()) else { return true };
        let i = to.iter().position(|t| name(t) == name(from)).unwrap_or(0);
        let (to, sum) = (to.remove(i), entry.sum);
        out.push(Moved { from: from.clone(), to, sum, base: *old });
        false
    });
    let moved: BTreeSet<&String> = out.iter().map(|m| &m.to).collect();
    new.retain(|(path, _)| !moved.contains(path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_changed_something_decides() {
        let [a, b, c] = [b"a", b"b", b"c"].map(|x| Some(Sum::of(x)));
        let check = |base, here, there, what: Option<Step>| {
            assert_eq!(step(base, here, there), what, "{base:?} {here:?} {there:?}");
        };
        check(a, a, a, None);
        check(None, None, None, None);
        check(a, b, b, Some(Step::Agree));
        check(None, a, a, Some(Step::Agree));
        check(a, None, None, Some(Step::Agree));
        check(a, a, b, Some(Step::Fetch));
        check(None, None, a, Some(Step::Fetch));
        check(a, b, a, Some(Step::Give));
        check(None, a, None, Some(Step::Give));
        check(a, a, None, Some(Step::RemoveHere));
        check(a, None, a, Some(Step::RemoveThere));
        // Deleted here and changed there, and the other way around.
        check(a, None, b, Some(Step::Fetch));
        check(a, b, None, Some(Step::Give));
        check(a, b, c, Some(Step::Join));
        check(None, b, c, Some(Step::Join));
    }

    #[test]
    fn other_names_are_recognized() {
        let entry = |text: &str| Entry { sum: Sum::of(text.as_bytes()), size: 1, time: 0 };
        let map = |files: &[(&str, &str)]| -> BTreeMap<String, Entry> {
            files.iter().map(|(p, t)| ((*p).to_owned(), entry(t))).collect()
        };
        let before = map(&[("Old/A.md", "same"), ("Old/B.md", "same"), ("C.md", "c")]);
        let (base, none) =
            (before.iter().map(|(p, e)| (p.clone(), e.sum)).collect(), Unclear::default());
        let after = map(&[("New/B.md", "same"), ("New/A.md", "same"), ("D.md", "changed")]);
        let moved = |m: &[Moved]| -> Vec<(String, String)> {
            m.iter().map(|m| (m.from.clone(), m.to.clone())).collect()
        };
        let names = [("Old/A.md", "New/A.md"), ("Old/B.md", "New/B.md")];
        let names = names.map(|(a, b)| (a.to_owned(), b.to_owned()));
        // Moved there.
        let found = Found { files: before.clone(), ..Found::default() };
        let plan = Plan::new(&base, &found, &after, &none);
        assert_eq!(moved(&plan.move_here), names);
        assert_eq!((plan.remove_here.len(), plan.fetch.len(), plan.len()), (1, 1, 4));
        // Moved here, while one name cannot be read.
        let mut found = Found { files: after, ..Found::default() };
        found.unclear.0.insert("C.md".into(), "It cannot be read".into());
        let plan = Plan::new(&base, &found, &before, &none);
        assert_eq!(moved(&plan.move_there), names);
        assert_eq!((plan.remove_there.len(), plan.give.len(), plan.len()), (0, 1, 3));
    }

    #[test]
    fn a_change_follows_to_the_new_name() {
        let entry = |text: &str| Entry { sum: Sum::of(text.as_bytes()), size: 1, time: 0 };
        let one = |path: &str, text| BTreeMap::from([(path.to_owned(), entry(text))]);
        let base = BTreeMap::from([("Old.md".to_owned(), entry("a").sum)]);
        let none = Unclear::default();
        let moved = Moved {
            from: "Old.md".into(),
            to: "New.md".into(),
            sum: entry("b").sum,
            base: entry("a").sum,
        };
        // Changed here and renamed there.
        let found = Found { files: one("Old.md", "b"), ..Found::default() };
        let plan = Plan::new(&base, &found, &one("New.md", "a"), &none);
        assert_eq!((plan.move_here.as_slice(), plan.len()), (&[moved.clone()][..], 1));
        // The other way around.
        let found = Found { files: one("New.md", "a"), ..Found::default() };
        let plan = Plan::new(&base, &found, &one("Old.md", "b"), &none);
        assert_eq!((plan.move_there.as_slice(), plan.len()), (&[moved][..], 1));
        // Changed in both places, so nobody can tell that it is the same file.
        let found = Found { files: one("Old.md", "b"), ..Found::default() };
        let plan = Plan::new(&base, &found, &one("New.md", "c"), &none);
        assert_eq!((plan.give.len(), plan.fetch.len(), plan.len()), (1, 1, 2));
    }

    #[test]
    fn what_cannot_be_read_is_not_gone() {
        let entry = Entry { sum: Sum::of(b"a"), size: 1, time: 0 };
        let paths = ["A.md", "Dir/B.md", "Dir/Sub/C.md"].map(str::to_owned);
        let all: BTreeMap<String, Entry> = paths.iter().map(|p| (p.clone(), entry)).collect();
        let base = paths.iter().map(|p| (p.clone(), entry.sum)).collect();
        let unclear = Unclear(BTreeMap::from([
            ("A.md".to_owned(), String::new()),
            ("Dir".to_owned(), "It is a link to something else".to_owned()),
        ]));
        let (none, nothing) = (Unclear::default(), BTreeMap::new());
        // Without this, everything would be removed on the other side.
        let found = Found { files: all.clone(), ..Found::default() };
        assert_eq!(Plan::new(&base, &found, &nothing, &none).remove_here.len(), 3);
        assert_eq!(Plan::new(&base, &found, &nothing, &unclear).len(), 0);
        let found = Found { unclear, ..Found::default() };
        assert_eq!(Plan::new(&base, &found, &all, &none).len(), 0);
    }
}
