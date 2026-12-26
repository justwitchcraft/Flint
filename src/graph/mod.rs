//! The graph: notes, tags and names without a note, and the links between them.

mod draw;
mod forces;

use crate::md::Link;
use crate::search::{Query, everywhere};
use crate::vault::{self, Note, Vault};
use eframe::egui::{Context, Vec2};
use forces::{Forces, Mover, Pull, arrange};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Something that has a place in the graph.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Note(PathBuf),
    Missing(String),
    Tag(String),
}

impl Kind {
    fn label(&self) -> String {
        match self {
            Kind::Note(p) => vault::stem(p),
            Kind::Missing(s) => vault::name(Path::new(s)),
            Kind::Tag(t) => format!("#{t}"),
        }
    }
}

/// What all notes lead to. It is found once after every change, because several views need it.
#[derive(Default)]
pub struct Web {
    revision: Option<u64>,
    /// Notes in the order of their paths, then names without a note, then tags.
    things: Vec<Kind>,
    /// How many of these are notes, and where the names without a note end.
    notes: usize,
    named: usize,
    /// From what to what each link leads. No pair is there twice.
    links: Vec<(u32, u32)>,
    /// The first tag of each note.
    tags: Vec<Option<u32>>,
}

/// Where a link leads.
enum To {
    Note(usize),
    Missing(String),
}

/// What the links in a note lead to. Pictures and other files are not part of the graph.
fn targets(vault: &Vault, note: &Note, find: impl Fn(&Path) -> Option<usize>) -> Vec<To> {
    let lead = |l: &Link| match vault.resolve(&l.target, &note.path) {
        Some(p) => find(&p).map(To::Note),
        None if vault.resolve_file(&l.target, &note.path).is_some() => None,
        None => Some(To::Missing(l.target.clone())),
    };
    note.info.links.iter().filter_map(lead).collect()
}

impl Web {
    pub fn read(&mut self, vault: &Vault, revision: u64) {
        if self.revision == Some(revision) {
            return;
        }
        let index: HashMap<&Path, usize> =
            vault.notes.keys().map(PathBuf::as_path).zip(0..).collect();
        let found = everywhere(vault, |n| {
            let to = targets(vault, n, |p| index.get(p).copied());
            let tags: Vec<String> = n.info.tags.iter().map(|t| t.to_lowercase()).collect();
            Some((to, tags))
        });
        self.things = vault.notes.keys().cloned().map(Kind::Note).collect();
        self.notes = self.things.len();
        self.links.clear();
        // The same name in other letters would be the same note.
        let mut names: HashMap<String, usize> = HashMap::new();
        for (a, (to, _)) in found.iter().enumerate() {
            for to in to {
                let b = match to {
                    To::Note(b) => *b,
                    To::Missing(name) => *names.entry(name.to_lowercase()).or_insert_with(|| {
                        self.things.push(Kind::Missing(name.clone()));
                        self.things.len() - 1
                    }),
                };
                if a != b {
                    self.links.push((a as u32, b as u32));
                }
            }
        }
        self.named = self.things.len();
        self.tags.clear();
        let mut index: HashMap<&str, usize> = HashMap::new();
        for (a, (_, tags)) in found.iter().enumerate() {
            let mut first = None;
            for tag in tags {
                let b = *index.entry(tag).or_insert_with(|| {
                    self.things.push(Kind::Tag(tag.clone()));
                    self.things.len() - 1
                }) as u32;
                first = first.or(Some(b));
                self.links.push((a as u32, b));
            }
            self.tags.push(first);
        }
        self.links.sort_unstable();
        self.links.dedup();
        self.revision = Some(revision);
    }

    /// Goes on with the next revision if all that changed is the text of one note, and that still
    /// leads to the same things. Otherwise everything is read again when it is needed.
    pub fn keep(&mut self, vault: &Vault, path: &Path, revision: u64) {
        let Some((a, note)) = self.find(path).zip(vault.notes.get(path)) else { return };
        let named = |all: &[Kind], from: usize, name: &str| {
            let same = |k: &Kind| match k {
                Kind::Missing(n) | Kind::Tag(n) => n.to_lowercase() == name.to_lowercase(),
                Kind::Note(_) => false,
            };
            all.iter().position(same).map(|i| i + from)
        };
        let to = targets(vault, note, |p| self.find(p)).into_iter().map(|t| match t {
            To::Note(b) => Some(b),
            To::Missing(n) => named(&self.things[self.notes..self.named], self.notes, &n),
        });
        let tags: Vec<_> = note
            .info
            .tags
            .iter()
            .map(|t| named(&self.things[self.named..], self.named, t))
            .collect();
        let first = tags.first().map(|t| t.map(|t| t as u32));
        let Some(mut now) = to.chain(tags).collect::<Option<Vec<usize>>>() else { return };
        now.retain(|b| *b != a);
        now.sort_unstable();
        now.dedup();
        let own = self.links.iter().skip(self.links.partition_point(|l| (l.0 as usize) < a));
        let own = own.take_while(|l| l.0 as usize == a).map(|l| l.1 as usize);
        let same = own.eq(now) && self.tags[a] == first.flatten();
        if self.revision == Some(revision) && same {
            self.revision = Some(revision + 1);
        }
    }

    /// Notes that have a link to this one, in the order of their paths.
    pub fn leading_to(&self, path: &Path) -> impl Iterator<Item = &Path> {
        let to = self.find(path).map(|i| i as u32);
        let from = self.links.iter().filter(move |l| Some(l.1) == to);
        from.filter_map(|l| match &self.things[l.0 as usize] {
            Kind::Note(p) => Some(p.as_path()),
            _ => None,
        })
    }

    fn find(&self, path: &Path) -> Option<usize> {
        let note = |k: &Kind| if let Kind::Note(p) = k { p.as_path().cmp(path) } else { Less };
        use std::cmp::Ordering::Less;
        self.things[..self.notes].binary_search_by(note).ok()
    }
}

/// What the colors in the graph tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Colors {
    #[default]
    Folders,
    Tags,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Only shows notes that this search finds. It is not remembered, or notes would be missing
    /// for no reason the next time.
    #[serde(skip)]
    pub filter: String,
    pub tags: bool,
    pub missing: bool,
    /// Shows notes without links.
    pub orphans: bool,
    /// Only shows notes within this many links of the open one.
    pub near: Option<usize>,
    pub colors: Colors,
    /// How far things push each other away, and how long links are.
    pub repel: f32,
    pub distance: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            filter: String::new(),
            tags: false,
            missing: true,
            orphans: true,
            near: None,
            colors: Colors::default(),
            repel: 1.0,
            distance: 90.0,
        }
    }
}

impl Options {
    fn pull(&self) -> Pull {
        Pull { repel: self.repel.clamp(0.1, 10.0), distance: self.distance.clamp(10.0, 500.0) }
    }
}

struct Node {
    kind: Kind,
    label: String,
    /// How many links it has here.
    degree: usize,
    /// Which color it has, if it belongs to one of the larger groups.
    group: Option<usize>,
}

/// Notes that have the same color. A color means the same no matter what is shown.
pub struct Group {
    pub name: String,
    /// How many of them are shown.
    pub count: usize,
}

/// More groups could not be told apart by their color.
const GROUPS: usize = 8;

/// What a graph was made from.
#[derive(Clone, PartialEq)]
struct Key {
    revision: Option<u64>,
    options: Options,
    center: Option<PathBuf>,
    templates: PathBuf,
}

/// Where in the graph the window looks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    center: Vec2,
    zoom: f32,
}

#[derive(Default)]
pub struct Graph {
    pub options: Options,
    /// Notes in this folder are only there to be copied, so they are left out.
    pub templates: PathBuf,
    nodes: Vec<Node>,
    links: Vec<(u32, u32)>,
    /// Nodes in the order of their importance, which decides whose name is shown.
    order: Vec<u32>,
    pub groups: Vec<Group>,
    /// The group of every note of the vault, and what these were found for.
    group_of: Vec<Option<usize>>,
    colored: Option<(Option<u64>, Colors)>,
    /// Where the nodes are drawn, and where they are on their way to.
    pos: Vec<Vec2>,
    goal: Vec<Vec2>,
    gliding: bool,
    /// Where everything was that is not shown at the moment. It comes back to the same place.
    known: HashMap<Kind, Vec2>,
    mover: Option<Mover>,
    built: Option<Key>,
    /// What is wrong with the filter.
    pub error: Option<String>,
    camera: Option<Camera>,
    /// The user chose what to look at, so the camera does not follow the graph.
    moved: bool,
    held: Option<usize>,
    #[cfg(test)]
    middle: Vec2,
    /// The node under the pointer, or the last one that was.
    lit: Option<usize>,
    /// How visible the names are, and at which side of their nodes.
    names: Vec<f32>,
    sides: Vec<u8>,
    /// A group that is pointed at in the legend.
    pub shown_group: Option<usize>,
    /// A note that was chosen to see what is around it, and the one that was open then.
    pub around: Option<(PathBuf, Option<PathBuf>)>,
    /// What the menu is about.
    pub menu: Option<Kind>,
    /// The filter should get the focus.
    pub focus_filter: bool,
}

impl Graph {
    /// Finds out what belongs into the graph. Nothing happens if this is still true.
    pub fn build(&mut self, ctx: &Context, vault: &Vault, web: &Web, center: Option<&Path>) {
        let center = self.options.near.and(center).map(Path::to_owned);
        let (revision, options) = (web.revision, self.options.clone());
        let key = Key { revision, options, center, templates: self.templates.clone() };
        if self.built.as_ref() == Some(&key) {
            return;
        }
        let o = &self.options;
        let count = web.things.len();
        let mut keep = vec![true; count];
        keep[web.notes..web.named].fill(o.missing);
        keep[web.named..].fill(o.tags);
        self.error = None;
        // A filter may ask for templates, and so does one that is open.
        if o.filter.trim().is_empty() && !self.templates.as_os_str().is_empty() {
            for (k, thing) in keep.iter_mut().zip(&web.things[..web.notes]) {
                let Kind::Note(path) = thing else { continue };
                *k = !path.starts_with(&self.templates) || key.center.as_ref() == Some(path);
            }
        } else if !o.filter.trim().is_empty() {
            match Query::parse(&o.filter, false) {
                Ok(query) if !query.is_empty() => {
                    let fits = everywhere(vault, |n| Some(query.fits(n)));
                    keep.iter_mut().zip(fits).for_each(|(k, fits)| *k = fits);
                }
                Ok(_) => {}
                Err(e) => self.error = Some(e),
            }
        }
        // Links in both directions are one line.
        let shown = |(a, b): &&(u32, u32)| keep[*a as usize] && keep[*b as usize];
        let mut links: Vec<_> =
            web.links.iter().filter(shown).map(|(a, b)| (*a.min(b), *a.max(b))).collect();
        links.sort_unstable();
        links.dedup();
        if let (Some(depth), Some(center)) = (o.near, key.center.as_ref()) {
            let mut near = vec![false; count];
            if let Some(i) = web.find(center).filter(|i| keep[*i]) {
                near[i] = true;
            }
            for _ in 0..depth {
                let reached = near.clone();
                for (a, b) in &links {
                    let (a, b) = (*a as usize, *b as usize);
                    if reached[a] || reached[b] {
                        (near[a], near[b]) = (true, true);
                    }
                }
            }
            keep = near;
            links.retain(|(a, b)| keep[*a as usize] && keep[*b as usize]);
        }
        let mut degree = vec![0; count];
        for (a, b) in &links {
            degree[*a as usize] += 1;
            degree[*b as usize] += 1;
        }
        let names = (0..count).filter(|i| {
            // Names and tags are only there because of the notes.
            keep[*i] && (degree[*i] > 0 || *i < web.notes && (o.orphans || o.near.is_some()))
        });
        let all: Vec<usize> = names.collect();
        let mut place = vec![u32::MAX; count];
        all.iter().zip(0u32..).for_each(|(i, k)| place[*i] = k);
        links.iter_mut().for_each(|(a, b)| (*a, *b) = (place[*a as usize], place[*b as usize]));
        let options_changed = self.built.as_ref().is_none_or(|b| b.options != key.options);
        self.built = Some(key);
        self.color(web);
        let same = self.nodes.len() == all.len()
            && self.links == links
            && self.nodes.iter().zip(&all).all(|(n, i)| n.kind == web.things[*i]);
        if !same {
            self.take(web, &all, &degree, links, options_changed, ctx);
        } else if let Some(mover) = &self.mover {
            mover.set(self.options.pull());
        }
        self.shown_group = None;
        self.groups.iter_mut().for_each(|g| g.count = 0);
        for (n, i) in self.nodes.iter_mut().zip(&all) {
            n.group = self.group_of.get(*i).copied().flatten();
            if let Some(g) = n.group {
                self.groups[g].count += 1;
            }
        }
    }

    /// Shows other things than before.
    fn take(
        &mut self,
        web: &Web,
        all: &[usize],
        degree: &[usize],
        links: Vec<(u32, u32)>,
        fresh: bool,
        ctx: &Context,
    ) {
        self.known.extend(self.nodes.drain(..).map(|n| n.kind).zip(self.pos.drain(..)));
        let known: Vec<_> = all.iter().map(|i| self.known.get(&web.things[*i]).copied()).collect();
        self.goal.clear();
        self.nodes = all
            .iter()
            .map(|i| {
                let kind = web.things[*i].clone();
                Node { label: kind.label(), kind, degree: degree[*i], group: None }
            })
            .collect();
        self.order = (0..all.len() as u32).collect();
        self.order.sort_by_key(|i| Reverse(self.nodes[*i as usize].degree));
        let pull = self.options.pull();
        self.moved &= !fresh;
        // What was there before begins where it was, so that nobody has to look for it again.
        let (start, heat) = if known.iter().flatten().count() * 2 > all.len() {
            let mut start = arrange(all.len(), &links, pull.distance);
            start.iter_mut().zip(&known).for_each(|(p, k)| *p = k.unwrap_or(*p));
            for (a, b) in &links {
                // New things begin next to one that they belong to.
                for (new, old) in [(*a as usize, *b as usize), (*b as usize, *a as usize)] {
                    if let (None, Some(at)) = (known[new], known[old]) {
                        let turn = Vec2::angled(new as f32 * 2.4);
                        start[new] = at + turn * pull.distance * 0.5;
                    }
                }
            }
            self.pos.clone_from(&start);
            (start, if fresh { 0.5 } else { 0.12 })
        } else {
            self.moved = false;
            (arrange(all.len(), &links, pull.distance), 1.0)
        };
        self.names = vec![0.0; all.len()];
        self.sides = vec![0; all.len()];
        self.links = links.clone();
        (self.held, self.lit) = (None, None);
        let ctx = ctx.clone();
        let forces = Forces::new(start, links, pull, heat);
        self.mover = Some(Mover::new(forces, move || ctx.request_repaint()));
    }

    /// Finds the largest groups among all notes of the vault.
    fn color(&mut self, web: &Web) {
        let key = Some((web.revision, self.options.colors));
        if self.colored == key {
            return;
        }
        self.colored = key;
        let folder = |i: usize| match &web.things[i] {
            Kind::Note(p) => p.parent(),
            _ => None,
        };
        // What all notes have in common tells nothing.
        let mut folders = (0..web.notes).filter_map(folder);
        let first = folders.next().unwrap_or(Path::new(""));
        let shared = folders.fold(first.components().count(), |n, f| {
            let same = first.components().zip(f.components()).take(n);
            same.take_while(|(a, b)| a == b).count()
        });
        let name = |i: usize| match self.options.colors {
            Colors::Folders => {
                let part = folder(i)?.components().nth(shared)?;
                Some(part.as_os_str().to_string_lossy().into_owned())
            }
            Colors::Tags => match &web.things[web.tags[i]? as usize] {
                Kind::Tag(t) => t.split('/').next().map(|t| format!("#{t}")),
                _ => None,
            },
            Colors::None => None,
        };
        let names: Vec<Option<String>> = (0..web.notes).map(name).collect();
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for name in names.iter().flatten() {
            *count.entry(name).or_default() += 1;
        }
        let mut largest: Vec<_> = count.into_iter().collect();
        largest.sort_by_key(|g| Reverse(g.1));
        largest.truncate(GROUPS);
        let find = |n: &Option<String>| largest.iter().position(|g| Some(g.0) == n.as_deref());
        self.group_of = names.iter().map(find).collect();
        self.groups = largest.iter().map(|g| Group { name: g.0.to_owned(), count: 0 }).collect();
    }

    /// How many notes and links there are.
    pub fn summary(&self) -> String {
        let notes = self.nodes.iter().filter(|n| matches!(n.kind, Kind::Note(_))).count();
        let some = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        format!("{}   {}", some(notes, "note"), some(self.links.len(), "link"))
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Shows everything again.
    pub fn look_at_all(&mut self) {
        self.moved = false;
    }

    /// There is something to see.
    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.pos.len() == self.nodes.len()
    }

    /// Nothing moves any more.
    #[cfg(test)]
    pub fn is_still(&self) -> bool {
        self.is_ready() && !self.gliding && self.mover.as_ref().is_none_or(Mover::is_still)
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.label.as_str()).collect()
    }

    /// Where something is in the window.
    #[cfg(test)]
    pub fn spot(&self, label: &str) -> eframe::egui::Pos2 {
        let i = self.nodes.iter().position(|n| n.label == label).unwrap();
        let c = self.camera.unwrap();
        (self.middle + (self.pos[i] - c.center) * c.zoom).to_pos2()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    fn files() -> [(&'static str, &'static str); 6] {
        [
            ("Home.md", "[[Seeds]] [[seeds]] [[Plan]] [[p.png]] #start"),
            ("Garden/Seeds.md", "[[Home]] [[later]] #plants/peas #start"),
            ("Garden/Plan.md", "[[Seeds]] [[Later]] #plants"),
            ("Garden/Alone.md", ""),
            ("Work/Desk.md", "[[Plan]]"),
            ("p.png", ""),
        ]
    }

    /// The names of what is shown, and how many links there are.
    fn shown(g: &mut Graph, v: &Vault, options: Options, center: &str) -> (Vec<String>, usize) {
        let mut web = Web::default();
        web.read(v, 1);
        g.options = options;
        g.build(&Context::default(), v, &web, Some(Path::new(center)));
        let mut labels: Vec<_> = g.nodes.iter().map(|n| n.label.clone()).collect();
        labels.sort();
        (labels, g.links.len())
    }

    #[test]
    fn options_choose_what_is_shown() {
        let (_dir, v) = vault("graph-options", &files());
        let (mut g, usual) = (Graph::default(), Options::default);
        g.templates = "Work".into();
        let near = Options { near: Some(1), ..usual() };
        assert_eq!(shown(&mut g, &v, near, "Work/Desk.md").0, ["Desk", "Plan"]);
        let filter = Options { filter: "path:Work".into(), ..usual() };
        assert_eq!(shown(&mut g, &v, filter, "Home.md").0, ["Desk"]);
        assert!(!shown(&mut g, &v, usual(), "Home.md").0.contains(&"Desk".to_owned()));
        g.templates = PathBuf::new();
        let mut check = |options: Options, center: &str, want: &str, links: usize| {
            let (labels, n) = shown(&mut g, &v, options, center);
            assert_eq!((labels.join(" ").as_str(), n), (want, links));
        };
        // Links in both directions are one, and so are names in other letters.
        check(usual(), "Home.md", "Alone Desk Home Later Plan Seeds", 6);
        check(Options { missing: false, ..usual() }, "", "Alone Desk Home Plan Seeds", 4);
        check(Options { orphans: false, ..usual() }, "", "Desk Home Later Plan Seeds", 6);
        let all = "#plants #plants/peas #start Alone Desk Home Later Plan Seeds";
        check(Options { tags: true, ..usual() }, "", all, 10);
        let near = |n| Options { near: Some(n), ..usual() };
        check(near(1), "Work/Desk.md", "Desk Plan", 1);
        check(near(2), "Work/Desk.md", "Desk Home Later Plan Seeds", 6);
        check(near(1), "Garden/Alone.md", "Alone", 0);
        let filter = |f: &str| Options { filter: f.into(), missing: false, ..usual() };
        check(filter("path:Garden"), "", "Alone Plan Seeds", 1);
        check(filter("tag:start"), "", "Home Seeds", 1);
        check(filter("nowhere"), "", "", 0);
        assert!(g.error.is_none() && g.len() == 0);
        shown(&mut g, &v, filter("/(/"), "");
        assert!(g.error.is_some() && g.len() > 0, "a mistake hides nothing");
    }

    #[test]
    fn groups_have_the_names_of_folders_or_tags() {
        let (_dir, v) = vault("graph-groups", &files());
        let mut g = Graph::default();
        let mut groups = |colors| {
            shown(&mut g, &v, Options { colors, ..Options::default() }, "");
            let group = |n: &Node| n.group.map_or("-", |i| g.groups[i].name.as_str());
            let of: Vec<_> = g.nodes.iter().map(|n| format!("{} {}", n.label, group(n))).collect();
            of.join(", ")
        };
        let want = "Alone Garden, Plan Garden, Seeds Garden, Home -, Desk Work, Later -";
        assert_eq!(groups(Colors::Folders), want);
        let want = "Alone -, Plan #plants, Seeds #plants, Home #start, Desk -, Later -";
        assert_eq!(groups(Colors::Tags), want);
        assert!(!groups(Colors::None).contains(['G', '#']));
        // A folder that all notes are in says nothing about them.
        let (_dir, v) = vault("graph-one", &[("N/A/a.md", ""), ("N/A/b.md", ""), ("N/B/c.md", "")]);
        shown(&mut g, &v, Options::default(), "");
        let names: Vec<_> = g.groups.iter().map(|g| (g.name.as_str(), g.count)).collect();
        assert_eq!(names, [("A", 2), ("B", 1)]);
    }

    #[test]
    fn other_words_are_no_reason_to_read_everything_again() {
        let (_dir, mut v) = vault("graph-keep", &files());
        let mut web = Web::default();
        web.read(&v, 1);
        let mut kept = |text: &str| {
            let path = Path::new("Garden/Seeds.md");
            v.save(path, text).unwrap();
            web.keep(&v, path, 1);
            let same = web.revision == Some(2);
            let links = web.links.clone();
            web.revision = None;
            web.read(&v, 1);
            assert!(!same || web.links == links, "{text}");
            same
        };
        assert!(kept("New words. [[later]] [[HOME]] #plants/peas #start"));
        assert!(!kept("[[Home]] #plants/peas #start"), "one link less");
        assert!(kept("[[Home]] [[Home]] #Plants/peas #start [[p.png]]"));
        assert!(!kept("[[Home]] #start #plants/peas"), "another color");
        assert!(!kept("[[Home]] #start #plants/peas [[Nobody]]"), "another name");
        assert!(kept("#start [[Home]] [[nobody]] #plants/peas"));
    }

    #[test]
    fn a_change_leaves_everything_else_in_its_place() {
        let (_dir, mut v) = vault("graph-change", &files());
        let mut web = Web::default();
        let mut g = Graph::default();
        let ctx = Context::default();
        let mut build = |g: &mut Graph, v: &Vault, revision| {
            web.read(v, revision);
            g.build(&ctx, v, &web, None);
            while !g.is_still() {
                g.mover.as_ref().unwrap().read(&mut g.goal);
                g.pos.clone_from(&g.goal);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        build(&mut g, &v, 1);
        let places = |g: &Graph| -> HashMap<String, Vec2> {
            g.nodes.iter().map(|n| n.label.clone()).zip(g.pos.iter().copied()).collect()
        };
        let before = places(&g);
        // Other words are no reason to move, and neither is a second link to the same note.
        v.save(Path::new("Home.md"), "[[Seeds]] more [[Plan]] #start").unwrap();
        build(&mut g, &v, 2);
        assert_eq!(places(&g), before);
        v.save(Path::new("New.md"), "[[Desk]]").unwrap();
        build(&mut g, &v, 3);
        let now = places(&g);
        assert_eq!(now.len(), before.len() + 1);
        assert!((now["New"] - now["Desk"]).length() < 200.0);
        let far = before.iter().map(|(n, p)| (now[n] - *p).length()).fold(0.0, f32::max);
        assert!(far < 100.0, "{far}");
    }
}
