//! Force-directed graph of notes, tags and unresolved links.

use crate::theme::Palette;
use crate::vault::{self, Vault};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Note(PathBuf),
    Missing(String),
    Tag(String),
}

struct Node {
    kind: Kind,
    label: String,
    pos: Vec2,
    vel: Vec2,
    degree: usize,
}

#[derive(Clone, PartialEq)]
pub struct Options {
    pub filter: String,
    pub tags: bool,
    pub missing: bool,
    pub orphans: bool,
    /// Show only notes within this many links of the open note.
    pub local: Option<usize>,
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
            local: None,
            repel: 1.0,
            distance: 90.0,
        }
    }
}

pub struct Graph {
    pub options: Options,
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
    pan: Vec2,
    zoom: f32,
    /// Remaining simulation energy; the graph stops repainting once it has cooled.
    heat: f32,
    dragged: Option<usize>,
    /// What the current nodes were built from, so they are rebuilt only when needed.
    built: Option<(u64, Options, Option<PathBuf>)>,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            options: Options::default(),
            nodes: Vec::new(),
            edges: Vec::new(),
            pan: Vec2::ZERO,
            zoom: 1.0,
            heat: 1.0,
            dragged: None,
            built: None,
        }
    }
}

const CELL: f32 = 260.0;

impl Graph {
    pub fn build(&mut self, vault: &Vault, revision: u64, center: Option<&Path>) {
        let center = self.options.local.and(center).map(Path::to_owned);
        let state = Some((revision, self.options.clone(), center.clone()));
        if self.built == state {
            return;
        }
        self.built = state;

        let old: HashMap<Kind, Vec2> = self.nodes.drain(..).map(|n| (n.kind, n.pos)).collect();
        let filter = self.options.filter.trim().to_lowercase();
        let mut kinds: Vec<Kind> = Vec::new();
        let mut index: HashMap<Kind, usize> = HashMap::new();
        let mut add = |k: Kind, kinds: &mut Vec<Kind>| {
            *index.entry(k.clone()).or_insert_with(|| {
                kinds.push(k);
                kinds.len() - 1
            })
        };
        let visible =
            |p: &Path| filter.is_empty() || p.to_string_lossy().to_lowercase().contains(&filter);
        let mut edges: HashSet<(usize, usize)> = HashSet::new();
        for n in vault.notes.values().filter(|n| visible(&n.path)) {
            let a = add(Kind::Note(n.path.clone()), &mut kinds);
            for l in &n.info.links {
                let to = match vault.resolve(&l.target, &n.path) {
                    Some(p) if visible(&p) => Kind::Note(p),
                    None if self.options.missing
                        && vault.resolve_file(&l.target, &n.path).is_none() =>
                    {
                        Kind::Missing(l.target.clone())
                    }
                    _ => continue,
                };
                let b = add(to, &mut kinds);
                if a != b {
                    edges.insert((a.min(b), a.max(b)));
                }
            }
            if self.options.tags {
                for t in &n.info.tags {
                    let b = add(Kind::Tag(t.to_lowercase()), &mut kinds);
                    edges.insert((a.min(b), a.max(b)));
                }
            }
        }

        let mut keep = vec![true; kinds.len()];
        if let (Some(depth), Some(c)) = (self.options.local, center) {
            keep.fill(false);
            if let Some(i) = kinds.iter().position(|k| *k == Kind::Note(c.clone())) {
                keep[i] = true;
                for _ in 0..depth {
                    let reached = keep.clone();
                    for &(a, b) in &edges {
                        if reached[a] || reached[b] {
                            (keep[a], keep[b]) = (true, true);
                        }
                    }
                }
            }
        }
        let mut degree = vec![0; kinds.len()];
        for &(a, b) in &edges {
            degree[a] += 1;
            degree[b] += 1;
        }
        let mut remap = vec![usize::MAX; kinds.len()];
        for (i, kind) in kinds.into_iter().enumerate() {
            if !keep[i] || (!self.options.orphans && degree[i] == 0) {
                continue;
            }
            remap[i] = self.nodes.len();
            // New nodes start on a sunflower spiral, which spreads them evenly without randomness.
            let t = i as f32;
            let spiral = Vec2::angled(t * 2.399_963) * (t + 1.0).sqrt() * 40.0;
            let label = match &kind {
                Kind::Note(p) => vault::stem(p),
                Kind::Missing(s) => s.clone(),
                Kind::Tag(t) => format!("#{t}"),
            };
            let pos = old.get(&kind).copied().unwrap_or(spiral);
            self.nodes.push(Node { kind, label, pos, vel: Vec2::ZERO, degree: degree[i] });
        }
        self.edges = edges
            .into_iter()
            .map(|(a, b)| (remap[a], remap[b]))
            .filter(|(a, b)| *a != usize::MAX && *b != usize::MAX)
            .collect();
        self.dragged = None;
        self.heat = 1.0;
    }

    /// One simulation step. Repulsion uses a grid, so cost stays near linear in the note count.
    fn step(&mut self) {
        let n = self.nodes.len();
        let mut force = vec![Vec2::ZERO; n];
        let cell = |p: Vec2| ((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            grid.entry(cell(node.pos)).or_default().push(i);
        }
        let strength = 20_000.0 * self.options.repel;
        for (i, node) in self.nodes.iter().enumerate() {
            let (cx, cy) = cell(node.pos);
            for key in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (cx + dx, cy + dy))) {
                for &j in grid.get(&key).into_iter().flatten().filter(|j| **j != i) {
                    let mut d = node.pos - self.nodes[j].pos;
                    if d.length_sq() < 0.01 {
                        d = Vec2::angled(i as f32) * 0.1;
                    }
                    let len = d.length();
                    if len < CELL {
                        force[i] += d / len * (strength / len.max(12.0).powi(2));
                    }
                }
            }
            force[i] -= node.pos * 0.012;
        }
        for &(a, b) in &self.edges {
            let d = self.nodes[b].pos - self.nodes[a].pos;
            let len = d.length().max(0.1);
            let hub = self.nodes[a].degree.min(self.nodes[b].degree).max(1) as f32;
            let pull = d / len * (len - self.options.distance) * 0.16 / hub.sqrt();
            force[a] += pull;
            force[b] -= pull;
        }
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if self.dragged == Some(i) {
                node.vel = Vec2::ZERO;
                continue;
            }
            node.vel = (node.vel + force[i] * self.heat) * 0.6;
            let speed = node.vel.length();
            if speed > 40.0 {
                node.vel *= 40.0 / speed;
            }
            node.pos += node.vel;
        }
        self.heat *= 0.985;
    }

    fn fit(&mut self, rect: Rect) {
        let mut b = Rect::NOTHING;
        for n in &self.nodes {
            b.extend_with(n.pos.to_pos2());
        }
        if b.is_finite() {
            let fit = rect.size() / (b.size() + Vec2::splat(160.0));
            self.zoom = fit.min_elem().clamp(0.1, 1.6);
            self.pan = -b.center().to_vec2() * self.zoom;
        }
    }

    /// Draws the graph and returns the node that was clicked.
    pub fn ui(&mut self, ui: &mut egui::Ui, p: &Palette, active: Option<&Path>) -> Option<Kind> {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        if self.nodes.is_empty() {
            let font = FontId::proportional(14.0);
            painter.text(rect.center(), Align2::CENTER_CENTER, "Nothing to show", font, p.faint);
            return None;
        }
        if self.heat > 0.02 {
            let fresh = self.heat > 0.99;
            // Settle most of the way before the first frame so the graph does not explode on open.
            let steps = if !fresh {
                1
            } else if self.nodes.len() > 1500 {
                15
            } else {
                120
            };
            for _ in 0..steps {
                self.step();
            }
            if fresh {
                self.fit(rect);
            }
            ui.ctx().request_repaint();
        }

        let pointer = resp.hover_pos();
        if let Some(mouse) = pointer {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.004).exp();
            if factor != 1.0 {
                let zoom = (self.zoom * factor).clamp(0.05, 6.0);
                let offset = mouse - rect.center();
                self.pan = offset - (offset - self.pan) * (zoom / self.zoom);
                self.zoom = zoom;
            }
        }
        let (pan, zoom) = (self.pan, self.zoom);
        let radius = |n: &Node| (4.0 + (n.degree as f32).sqrt() * 2.0) * zoom.powf(0.6);
        let screen = |n: &Node| rect.center() + pan + n.pos * zoom;
        let nearest = |at: Pos2| {
            let mut best: Option<(usize, f32)> = None;
            for (i, n) in self.nodes.iter().enumerate() {
                let d = screen(n).distance(at);
                if d < radius(n) + 6.0 && best.is_none_or(|b| d < b.1) {
                    best = Some((i, d));
                }
            }
            best.map(|b| b.0)
        };
        let hovered = self.dragged.or_else(|| pointer.and_then(nearest));
        let grabbed = ui.input(|i| i.pointer.press_origin()).and_then(nearest);

        let mut near = vec![hovered.is_none(); self.nodes.len()];
        if let Some(h) = hovered {
            near[h] = true;
            for &(a, b) in self.edges.iter().filter(|(a, b)| *a == h || *b == h) {
                (near[a], near[b]) = (true, true);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        for &(a, b) in &self.edges {
            let lit = hovered.is_some_and(|h| a == h || b == h);
            let color = match (lit, hovered) {
                (true, _) => p.accent,
                (_, Some(_)) => p.line.gamma_multiply(0.5),
                _ => p.faint.gamma_multiply(0.6),
            };
            let ends = [screen(&self.nodes[a]), screen(&self.nodes[b])];
            painter.line_segment(ends, Stroke::new(if lit { 1.6 } else { 1.0 }, color));
        }
        let label_alpha = ((zoom - 0.45) / 0.4).clamp(0.0, 1.0);
        for (i, n) in self.nodes.iter().enumerate() {
            let (at, r) = (screen(n), radius(n));
            if !rect.expand(60.0).contains(at) {
                continue;
            }
            let open = matches!(&n.kind, Kind::Note(x) if Some(x.as_path()) == active);
            let color: Color32 = match &n.kind {
                _ if open || hovered == Some(i) => p.accent,
                Kind::Note(_) => p.muted,
                Kind::Missing(_) => p.faint,
                Kind::Tag(_) => p.green,
            };
            let fade = if near[i] { 1.0 } else { 0.25 };
            if matches!(n.kind, Kind::Missing(_)) {
                painter.circle(at, r, p.page, Stroke::new(1.4, color.gamma_multiply(fade)));
            } else {
                painter.circle_filled(at, r, color.gamma_multiply(fade));
            }
            if open {
                painter.circle_stroke(at, r + 4.0, Stroke::new(1.5, p.accent.gamma_multiply(0.5)));
            }
            let alpha = if hovered.is_some() && near[i] { 1.0 } else { label_alpha * fade };
            if alpha > 0.05 {
                let color = if open || hovered == Some(i) { p.text } else { p.muted };
                painter.text(
                    at + vec2(0.0, r + 5.0),
                    Align2::CENTER_TOP,
                    &n.label,
                    FontId::proportional(12.0),
                    color.gamma_multiply(alpha),
                );
            }
        }

        if resp.drag_started() {
            self.dragged = grabbed;
        }
        if resp.dragged() {
            match self.dragged {
                Some(i) => {
                    self.nodes[i].pos += resp.drag_delta() / self.zoom;
                    self.heat = self.heat.max(0.3);
                }
                None => self.pan += resp.drag_delta(),
            }
        }
        if resp.drag_stopped() {
            self.dragged = None;
        }
        if resp.double_clicked() && hovered.is_none() {
            self.fit(rect);
        }
        resp.clicked().then_some(hovered).flatten().map(|i| self.nodes[i].kind.clone())
    }

    pub fn summary(&self) -> String {
        format!("{} nodes, {} links", self.nodes.len(), self.edges.len())
    }
}
