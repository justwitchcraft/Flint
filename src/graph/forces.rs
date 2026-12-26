//! Finds places for things that are connected, so that what belongs together ends up together.
//!
//! Everything pushes everything else away, links pull, and a weak force keeps it all in one place.
//! Groups that are far away count as one thing, so the work grows little faster than the number
//! of things.

use eframe::egui::Vec2;
use std::f32::consts::TAU;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How strongly everything pushes and pulls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// How much things push each other away. 1 is the usual strength.
    pub repel: f32,
    /// How far from each other things are that have a link.
    pub distance: f32,
}

const REPEL: f32 = 330.0;
const GRAVITY: f32 = 0.055;
/// How much of the speed is left after a step.
const GLIDE: f32 = 0.6;
/// How fast the movement calms down, and when it ends.
const COOLING: f32 = 0.024;
const STILL: f32 = 0.004;
/// A group counts as one thing if it looks smaller than this from where it is seen.
const WIDE: f32 = 0.9;
/// Things that are closer push no harder than at this distance.
const NEAR: f32 = 12.0;
/// Groups of so many things are not divided any more.
const FEW: usize = 8;
/// From this many things on, the work is shared by several threads.
const MANY: usize = 1500;

/// A square with things in it.
#[derive(Debug)]
struct Cell {
    center: Vec2,
    weight: f32,
    size: f32,
    /// The first cell that is not inside of this one.
    next: usize,
    /// What is in it, unless there are smaller cells inside.
    things: (usize, usize),
}

/// All things, sorted into squares that contain smaller squares.
#[derive(Debug, Default)]
struct Tree {
    /// Places along a line that visits every square before it goes on to the next, and what is
    /// there.
    order: Vec<(u32, u32)>,
    /// Where these things are, and how strong they push.
    things: Vec<(Vec2, f32)>,
    cells: Vec<Cell>,
}

/// Puts a zero between all bits.
fn spread(v: u32) -> u32 {
    let v = (v | (v << 8)) & 0x00ff_00ff;
    let v = (v | (v << 4)) & 0x0f0f_0f0f;
    let v = (v | (v << 2)) & 0x3333_3333;
    (v | (v << 1)) & 0x5555_5555
}

impl Tree {
    fn build(&mut self, pos: &[Vec2], weight: &[f32]) {
        let (mut min, mut max) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in pos {
            (min, max) = (min.min(*p), max.max(*p));
        }
        let size = (max - min).max_elem().max(1.0);
        let at = |v: f32| spread(((v / size) * 65535.0) as u32);
        self.order.clear();
        let places = pos.iter().zip(0u32..);
        self.order.extend(places.map(|(p, i)| (at(p.x - min.x) | (at(p.y - min.y) << 1), i)));
        self.order.sort_unstable();
        self.things.clear();
        self.things.extend(self.order.iter().map(|o| (pos[o.1 as usize], weight[o.1 as usize])));
        self.cells.clear();
        if !pos.is_empty() {
            self.divide(0, pos.len(), 16, size);
        }
    }

    fn divide(&mut self, from: usize, to: usize, level: u32, size: f32) {
        let (mut center, mut weight) = (Vec2::ZERO, 0.0);
        for (p, w) in &self.things[from..to] {
            center += *p * *w;
            weight += w;
        }
        let this = self.cells.len();
        let divided = to - from > FEW && level > 0;
        let things = if divided { (0, 0) } else { (from, to) };
        self.cells.push(Cell { center: center / weight, weight, size, next: 0, things });
        if divided {
            let quarter = |code: u32| (code >> (2 * (level - 1))) & 3;
            let mut a = from;
            for q in 0..4 {
                let b = a + self.order[a..to].partition_point(|o| quarter(o.0) <= q);
                if b > a {
                    self.divide(a, b, level - 1, size * 0.5);
                }
                a = b;
            }
        }
        self.cells[this].next = self.cells.len();
    }

    /// How much everything else pushes one thing, which is given by its place in the order.
    fn push(&self, me: usize) -> Vec2 {
        let at = self.things[me].0;
        let mut sum = Vec2::ZERO;
        let mut k = 0;
        while let Some(c) = self.cells.get(k) {
            let d = at - c.center;
            let far = d.length_sq();
            if c.size * c.size < WIDE * WIDE * far {
                sum += d * (c.weight / far);
                k = c.next;
                continue;
            }
            let (from, to) = c.things;
            for (j, (other, weight)) in self.things[from..to].iter().enumerate() {
                if from + j != me {
                    let mut d = at - *other;
                    if d.length_sq() < 1e-3 {
                        // Two things in one place have to go somewhere.
                        d = Vec2::angled(me as f32 * 2.4) * 0.1;
                    }
                    sum += d * (weight / d.length_sq().max(NEAR * d.length()));
                }
            }
            k = if from == to { k + 1 } else { c.next };
        }
        sum
    }
}

pub struct Forces {
    pub pos: Vec<Vec2>,
    speed: Vec<Vec2>,
    links: Vec<(u32, u32)>,
    degree: Vec<f32>,
    weight: Vec<f32>,
    pub pull: Pull,
    /// How much still happens. It ends when this is close to zero.
    pub heat: f32,
    /// Something that is held in a place.
    pub held: Option<(usize, Vec2)>,
    tree: Tree,
    push: Vec<Vec2>,
}

impl Forces {
    pub fn new(pos: Vec<Vec2>, links: Vec<(u32, u32)>, pull: Pull, heat: f32) -> Self {
        let mut degree = vec![0.0; pos.len()];
        for (a, b) in &links {
            degree[*a as usize] += 1.0;
            degree[*b as usize] += 1.0;
        }
        // Something with many links needs more room around it.
        let weight = degree.iter().map(|d: &f32| 1.0 + 0.35 * d.sqrt()).collect();
        let (speed, tree) = (vec![Vec2::ZERO; pos.len()], Tree::default());
        Self { pos, speed, links, degree, weight, pull, heat, held: None, tree, push: Vec::new() }
    }

    pub fn is_still(&self) -> bool {
        self.held.is_none() && self.heat < STILL
    }

    pub fn step(&mut self) {
        let goal = if self.held.is_some() { 0.25 } else { 0.0 };
        self.heat += (goal - self.heat) * COOLING;
        self.repel();
        let strength = REPEL * self.pull.repel * self.heat;
        for (i, (order, push)) in self.tree.order.iter().zip(&self.push).enumerate() {
            let k = order.1 as usize;
            debug_assert_eq!(self.tree.things[i].0, self.pos[k]);
            self.speed[k] += *push * strength - self.pos[k] * (GRAVITY * self.heat);
        }
        for (a, b) in &self.links {
            let (a, b) = (*a as usize, *b as usize);
            let d = (self.pos[b] + self.speed[b]) - (self.pos[a] + self.speed[a]);
            let len = d.length().max(0.1);
            // Whatever has fewer links moves more, or a hub would be torn between them.
            let (da, db) = (self.degree[a], self.degree[b]);
            let pull = d * ((len - self.pull.distance) / len * self.heat / da.min(db));
            self.speed[a] += pull * (db / (da + db));
            self.speed[b] -= pull * (da / (da + db));
        }
        for (pos, speed) in self.pos.iter_mut().zip(&mut self.speed) {
            *speed *= GLIDE;
            let fast = speed.length();
            if fast > 120.0 {
                *speed *= 120.0 / fast;
            }
            *pos += *speed;
        }
        if let Some((k, at)) = self.held {
            (self.pos[k], self.speed[k]) = (at, Vec2::ZERO);
        }
    }

    fn repel(&mut self) {
        self.tree.build(&self.pos, &self.weight);
        let (tree, n) = (&self.tree, self.pos.len());
        self.push.resize(n, Vec2::ZERO);
        let cores = thread::available_parallelism().map_or(1, usize::from);
        // One core is left for the window.
        let threads = if n < MANY { 1 } else { cores.saturating_sub(1).clamp(1, 6) };
        let size = n.div_ceil(threads).max(1);
        let work = |from: usize, part: &mut [Vec2]| {
            part.iter_mut().enumerate().for_each(|(i, p)| *p = tree.push(from + i));
        };
        thread::scope(|s| {
            let mut parts = self.push.chunks_mut(size).enumerate();
            let first = parts.next();
            for (i, part) in parts {
                s.spawn(move || work(i * size, part));
            }
            if let Some((_, part)) = first {
                work(0, part);
            }
        });
    }
}

/// A first arrangement: every group of connected things as circles around the one with the most
/// links, the largest group in the middle. Starting from it, few links have to cross.
pub fn arrange(n: usize, links: &[(u32, u32)], distance: f32) -> Vec<Vec2> {
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a, b) in links {
        near[*a as usize].push(*b as usize);
        near[*b as usize].push(*a as usize);
    }
    let mut first: Vec<usize> = (0..n).collect();
    first.sort_by_key(|i| std::cmp::Reverse(near[*i].len()));
    let mut pos = vec![Vec2::ZERO; n];
    // What something hangs on, how many ends there are behind it, and where its angles begin.
    let (mut above, mut ends) = (vec![usize::MAX; n], vec![0.0f32; n]);
    let (mut from, mut level) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut groups: Vec<(Vec<usize>, f32)> = Vec::new();
    for root in first {
        if above[root] != usize::MAX {
            continue;
        }
        above[root] = root;
        let mut group = vec![root];
        let mut k = 0;
        while let Some(i) = group.get(k).copied() {
            for j in &near[i] {
                if above[*j] == usize::MAX {
                    (above[*j], level[*j]) = (i, level[i] + 1.0);
                    group.push(*j);
                }
            }
            k += 1;
        }
        for i in group.iter().rev() {
            ends[*i] = ends[*i].max(1.0);
            if above[*i] != *i {
                ends[above[*i]] += ends[*i];
            }
        }
        for i in &group {
            let up = above[*i];
            let share = TAU * ends[*i] / ends[root];
            if up != *i {
                from[*i] = from[up];
                from[up] += share;
                pos[*i] = Vec2::angled(from[*i] + share * 0.5) * (level[*i] * distance);
            }
        }
        let size = group.last().map_or(0.0, |i| level[*i]) * distance + distance * 0.5;
        groups.push((group, size));
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.0.len()));
    let mut area = 0.0;
    for (k, (group, size)) in groups.iter().enumerate() {
        if k > 0 {
            // Each turn by the golden angle leads to the largest gap.
            let shift = Vec2::angled(k as f32 * 2.399_963) * (f32::sqrt(area) + size);
            group.iter().for_each(|i| pos[*i] += shift);
        }
        area += size * size;
    }
    pos
}

/// Moves things in a thread of its own, so that the window never has to wait.
pub struct Mover(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    pos: Vec<Vec2>,
    held: Option<(usize, Vec2)>,
    pull: Pull,
    /// Something changed that makes everything move again.
    warm: f32,
    still: bool,
    /// The positions were not looked at yet.
    fresh: bool,
    stop: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How long to work before showing anything. Small graphs are finished by then.
const AHEAD: Duration = Duration::from_millis(60);
/// Time from one step to the next.
const PACE: Duration = Duration::from_millis(8);

impl Mover {
    /// Starts to move things. `wake` is called when there is something new to see.
    pub fn new(mut forces: Forces, wake: impl Fn() + Send + 'static) -> Self {
        let state = State {
            pos: Vec::new(),
            held: None,
            pull: forces.pull,
            warm: 0.0,
            still: false,
            fresh: false,
            stop: false,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new() });
        let mine = shared.clone();
        thread::spawn(move || {
            let start = Instant::now();
            while start.elapsed() < AHEAD && !forces.is_still() {
                forces.step();
            }
            loop {
                let began = Instant::now();
                {
                    let mut s = mine.lock();
                    s.pos.clone_from(&forces.pos);
                    (s.fresh, s.still) = (true, forces.is_still());
                    drop(s);
                    wake();
                }
                let mut s = mine.lock();
                while !s.stop && s.held.is_none() && s.warm == 0.0 && s.still {
                    s = mine.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
                }
                if s.stop {
                    return;
                }
                (forces.held, forces.pull) = (s.held, s.pull);
                forces.heat = forces.heat.max(std::mem::take(&mut s.warm));
                drop(s);
                forces.step();
                thread::sleep(PACE.saturating_sub(began.elapsed()));
            }
        });
        Self(shared)
    }

    /// Holds something in a place, and lets go of what was held before.
    pub fn hold(&self, what: Option<(usize, Vec2)>) {
        self.0.lock().held = what;
        self.0.changed.notify_one();
    }

    pub fn set(&self, pull: Pull) {
        let mut s = self.0.lock();
        if s.pull != pull {
            (s.pull, s.warm) = (pull, 0.5);
            self.0.changed.notify_one();
        }
    }

    /// Copies the positions if there are new ones.
    pub fn read(&self, pos: &mut Vec<Vec2>) -> bool {
        let mut s = self.0.lock();
        let fresh = std::mem::take(&mut s.fresh);
        if fresh {
            pos.clone_from(&s.pos);
        }
        fresh
    }

    #[cfg(test)]
    pub fn is_still(&self) -> bool {
        let s = self.0.lock();
        s.still && !s.fresh
    }
}

impl Drop for Mover {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USUAL: Pull = Pull { repel: 1.0, distance: 90.0 };

    fn settle(n: usize, links: &[(u32, u32)]) -> Vec<Vec2> {
        let start = arrange(n, links, USUAL.distance);
        let mut f = Forces::new(start, links.to_vec(), USUAL, 1.0);
        let mut steps = 0;
        while !f.is_still() {
            f.step();
            steps += 1;
        }
        assert!((100..400).contains(&steps), "{steps}");
        f.pos
    }

    #[test]
    fn what_belongs_together_ends_up_together() {
        // Two groups of five where everything is connected, with one link between them.
        let mut links = vec![(0, 5)];
        for g in [0, 5] {
            for a in 0..5 {
                links.extend((0..a).map(|b| (g + a, g + b)));
            }
        }
        let pos = settle(12, &links);
        let center = |g: usize| pos[g..g + 5].iter().fold(Vec2::ZERO, |a, b| a + *b) / 5.0;
        let apart = (center(0) - center(5)).length();
        for (i, at) in pos[..10].iter().enumerate() {
            let own = (*at - center(i / 5 * 5)).length();
            assert!(own < apart * 0.6, "{i}: {own} of {apart}");
        }
        for (i, a) in pos.iter().enumerate() {
            assert!(a.x.is_finite() && a.length() < 1000.0, "{a:?}");
            assert!(pos[..i].iter().all(|b| (*a - *b).length() > 20.0), "{i} hides something");
        }
        assert_eq!(pos, settle(12, &links), "it always looks the same");
    }

    #[test]
    fn links_are_about_as_long_as_asked_for() {
        let pos = settle(3, &[(0, 1), (1, 2)]);
        let [a, b] = [(pos[0] - pos[1]).length(), (pos[1] - pos[2]).length()];
        assert!((a - b).abs() < 5.0 && (80.0..160.0).contains(&a), "{a} {b}");
        assert_eq!(settle(1, &[]), [Vec2::ZERO]);
        assert!(settle(0, &[]).is_empty());
    }

    #[test]
    fn far_groups_count_as_one_without_a_visible_difference() {
        let pos: Vec<Vec2> =
            (0..700).map(|i| Vec2::angled(i as f32 * 1.7) * (i as f32).sqrt() * 31.0).collect();
        let weight: Vec<f32> = (0..700).map(|i| 1.0 + (i % 5) as f32).collect();
        let mut tree = Tree::default();
        tree.build(&pos, &weight);
        let mut worst: f32 = 0.0;
        for (me, (_, i)) in tree.order.iter().enumerate() {
            let at = pos[*i as usize];
            let others = pos.iter().zip(&weight).filter(|(p, _)| **p != at);
            let exact = others.fold(Vec2::ZERO, |sum, (p, w)| {
                sum + (at - *p) * (*w / (at - *p).length_sq().max(NEAR * (at - *p).length()))
            });
            worst = worst.max((tree.push(me) - exact).length() / exact.length().max(1.0));
        }
        assert!(worst < 0.15, "{worst}");
    }

    #[test]
    fn things_in_one_place_go_apart() {
        let mut f = Forces::new(vec![Vec2::splat(7.0); 40], Vec::new(), USUAL, 1.0);
        (0..300).for_each(|_| f.step());
        for (i, a) in f.pos.iter().enumerate() {
            assert!(f.pos[..i].iter().all(|b| (*a - *b).length() > 10.0), "{:?}", f.pos);
        }
    }

    #[test]
    fn the_first_arrangement_has_no_crossings_in_a_tree() {
        let links = [(0, 1), (0, 2), (0, 3), (1, 4), (1, 5), (2, 6), (7, 8)];
        let pos = arrange(10, &links, 100.0);
        let at = |i: u32| pos[i as usize];
        let side = |a: Vec2, b: Vec2, c: Vec2| (b - a).x * (c - a).y - (b - a).y * (c - a).x;
        for (k, (a, b)) in links.iter().enumerate() {
            for (c, d) in
                links[..k].iter().filter(|(c, d)| ![a, b].iter().any(|x| [c, d].contains(x)))
            {
                let (a, b, c, d) = (at(*a), at(*b), at(*c), at(*d));
                let cross =
                    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0;
                assert!(!cross, "{a:?} {b:?} {c:?} {d:?}");
            }
        }
    }

    #[test]
    fn the_window_can_hold_things_while_they_move() {
        let forces = Forces::new(arrange(3, &[(0, 1)], 90.0), vec![(0, 1)], USUAL, 1.0);
        let mover = Mover::new(forces, || {});
        let mut pos = Vec::new();
        let wait = |pos: &mut Vec<Vec2>, done: &dyn Fn(&[Vec2]) -> bool| {
            let start = Instant::now();
            while !(mover.read(pos) && done(pos)) {
                assert!(start.elapsed().as_secs() < 10);
                thread::sleep(Duration::from_millis(1));
            }
        };
        wait(&mut pos, &|_| true);
        let to = Vec2::splat(400.0);
        mover.hold(Some((0, to)));
        // What it is connected to follows.
        wait(&mut pos, &|p| p[0] == to && (p[1] - to).length() < 200.0);
        assert!(!mover.is_still());
        mover.hold(None);
        let start = Instant::now();
        while !mover.is_still() {
            assert!(start.elapsed().as_secs() < 10);
            mover.read(&mut pos);
            thread::sleep(Duration::from_millis(1));
        }
    }
}
