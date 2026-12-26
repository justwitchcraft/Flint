//! Draws the graph and lets the pointer move it.

use super::{Camera, Graph, Kind, Node};
use crate::theme::Palette;
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect, Response, Sense,
    Shape, Stroke, Ui, Vec2, vec2,
};
use std::collections::HashMap;

/// What the pointer wants from the graph.
#[derive(Default)]
pub struct Asked {
    /// Something was clicked, and whether that asks for a new tab.
    pub open: Option<(Kind, bool)>,
    /// The pointer rests on something.
    pub over: Option<(Kind, Rect)>,
}

/// How long it takes until something is lit or its name is there, in seconds.
const FADE: f32 = 0.14;
/// How much everything else steps back while something is pointed at.
const DIM: f32 = 0.68;
/// The longest name that is shown without pointing at it.
const LONG: usize = 32;
/// How many notes in sight are asked whether there is room for their names. If there are more, they
/// are too close to each other anyway, and those with many links come first.
const TRIED: usize = 1500;
/// Where a name can be: below its node, above it, or beside it.
const SIDES: [(Align2, Vec2); 4] = [
    (Align2::CENTER_TOP, vec2(0.0, 1.0)),
    (Align2::CENTER_BOTTOM, vec2(0.0, -1.0)),
    (Align2::LEFT_CENTER, vec2(1.0, 0.0)),
    (Align2::RIGHT_CENTER, vec2(-1.0, 0.0)),
];

/// Places that already have a name in them.
#[derive(Default)]
struct Taken(HashMap<(i32, i32), Vec<Rect>>);

impl Taken {
    fn cells(r: Rect) -> impl Iterator<Item = (i32, i32)> {
        let cell = |v: f32| (v / 80.0).floor() as i32;
        let (x, y) = (cell(r.left())..=cell(r.right()), cell(r.top())..=cell(r.bottom()));
        x.flat_map(move |x| y.clone().map(move |y| (x, y)))
    }

    fn is_free(&self, r: Rect) -> bool {
        Self::cells(r)
            .all(|c| self.0.get(&c).is_none_or(|all| all.iter().all(|o| !o.intersects(r))))
    }

    fn take(&mut self, r: Rect) {
        Self::cells(r).for_each(|c| self.0.entry(c).or_default().push(r));
    }
}

fn faded(c: Color32, by: f32) -> Color32 {
    c.gamma_multiply(by.clamp(0.0, 1.0))
}

impl Graph {
    /// The part of the graph that shows all of it. Names below the lowest nodes need room too.
    fn whole(&self, room: Vec2, small: bool) -> Camera {
        let mut b = Rect::NOTHING;
        self.pos.iter().for_each(|p| b.extend_with(p.to_pos2()));
        if !b.is_finite() {
            return Camera { center: Vec2::ZERO, zoom: 1.0 };
        }
        let edge = if small { vec2(46.0, 26.0) } else { vec2(90.0, 64.0) };
        let free = (room - 2.0 * edge).max(room * 0.4);
        let most = if small { 0.9 } else { 1.5 };
        let zoom = (free / b.size().max(Vec2::splat(1.0))).min_elem().clamp(0.01, most);
        Camera { center: b.center().to_vec2(), zoom }
    }

    /// Follows the graph as it moves, until the user looks at something else.
    fn follow(&mut self, ui: &Ui, room: Vec2, small: bool) -> Camera {
        let goal = self.whole(room, small);
        let Some(now) = self.camera.filter(|_| !self.pos.is_empty()) else {
            self.camera = Some(goal);
            return goal;
        };
        if self.moved {
            return now;
        }
        let t = 1.0 - (-12.0 * ui.input(|i| i.stable_dt).min(0.1)).exp();
        let mut next = Camera {
            center: now.center + (goal.center - now.center) * t,
            zoom: now.zoom * (goal.zoom / now.zoom).powf(t),
        };
        let left = (goal.center - next.center).length() * goal.zoom;
        if left < 0.3 && (goal.zoom / next.zoom - 1.0).abs() < 0.001 {
            next = goal;
        } else {
            ui.ctx().request_repaint();
        }
        self.camera = Some(next);
        next
    }

    /// Moves everything a bit closer to where it belongs.
    fn glide(&mut self, ui: &Ui) {
        let news = self.mover.as_ref().is_some_and(|m| m.read(&mut self.goal));
        if self.goal.len() != self.nodes.len() {
            return;
        }
        if self.pos.len() != self.goal.len() {
            // There is nothing yet that could move.
            self.pos.clone_from(&self.goal);
            self.camera = self.camera.filter(|_| self.moved);
            return;
        }
        self.gliding |= news;
        if !self.gliding {
            return;
        }
        let t = 1.0 - (-14.0 * ui.input(|i| i.stable_dt).min(0.1)).exp();
        let mut far = 0.0f32;
        for (pos, goal) in self.pos.iter_mut().zip(&self.goal) {
            let left = *goal - *pos;
            far = far.max(left.length_sq());
            *pos += left * t;
        }
        if far.sqrt() * self.camera.map_or(1.0, |c| c.zoom) < 0.2 {
            self.pos.clone_from(&self.goal);
            self.gliding = false;
        } else {
            ui.ctx().request_repaint();
        }
    }

    /// Draws everything and says what was clicked. A small graph has no names in the way, always
    /// shows everything, and lets the wheel scroll what it is in.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        open: Option<&Kind>,
        small: bool,
    ) -> (Response, Asked) {
        let sense = if small { Sense::click() } else { Sense::click_and_drag() };
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), sense);
        #[cfg(test)]
        {
            self.middle = rect.center().to_vec2();
        }
        let mut asked = Asked::default();
        self.glide(ui);
        if self.pos.len() != self.nodes.len() || self.nodes.is_empty() {
            return (resp, asked);
        }
        let mut camera = self.follow(ui, rect.size(), small);
        let pointer = resp.hover_pos();
        if let Some(mouse) = pointer.filter(|_| !small) {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.004).exp();
            if factor != 1.0 {
                let zoom = (camera.zoom * factor).clamp(0.01, 8.0);
                // What is under the pointer stays there.
                let offset = mouse - rect.center();
                camera.center += offset / camera.zoom - offset / zoom;
                camera.zoom = zoom;
                (self.moved, self.camera) = (true, Some(camera));
            }
        }
        if !small {
            camera = self.drag(ui, &resp, rect, camera);
        }

        let scale = if small { 0.72 } else { 1.0 } * camera.zoom.powf(0.55).min(2.6);
        let radius = |n: &Node| (3.6 + (n.degree as f32).sqrt().min(9.0) * 1.7) * scale;
        let screen = |i: usize| rect.center() + (self.pos[i] - camera.center) * camera.zoom;
        let nearest = |at: Pos2| {
            let reach = |i: usize| (screen(i).distance(at) - radius(&self.nodes[i])).max(0.0);
            let all = (0..self.nodes.len()).map(|i| (i, reach(i)));
            all.filter(|n| n.1 < 7.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0)
        };
        let busy = ui.input(|i| i.pointer.any_down());
        let hovered = self.held.or_else(|| pointer.filter(|_| !resp.dragged()).and_then(nearest));
        if hovered.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        // What was lit last fades away, even if the pointer is not there any more.
        let ctx = ui.ctx();
        let lit = ctx.animate_bool_with_time(resp.id.with("lit"), hovered.is_some(), FADE);
        self.lit = hovered.or(self.lit).filter(|_| lit > 0.0);
        let grouped = self.shown_group.is_some();
        let picked = ctx.animate_bool_with_time(resp.id.with("group"), grouped, FADE);
        let mut near = vec![false; self.nodes.len()];
        if let Some(l) = self.lit {
            near[l] = true;
            for (a, b) in &self.links {
                let (a, b) = (*a as usize, *b as usize);
                if a == l || b == l {
                    (near[a], near[b]) = (true, true);
                }
            }
        }
        // How well something can be seen next to what is pointed at.
        let seen = |i: usize| {
            let beside = if near[i] { 1.0 } else { 1.0 - DIM * lit };
            let other = self.shown_group.is_some_and(|g| self.nodes[i].group != Some(g));
            beside * if other { 1.0 - DIM * picked } else { 1.0 }
        };

        let painter = ui.painter_at(rect);
        let ground = if small { p.base } else { p.page };
        let color = |n: &Node| match (&n.kind, n.group) {
            (Kind::Note(_), Some(g)) => p.group(g),
            (Kind::Note(_), None) => p.muted,
            _ => p.faint,
        };
        // Many lines on top of each other would only be a grey area.
        let dense = (1200.0 / self.links.len().max(1) as f32).sqrt().clamp(0.3, 1.0);
        let thin = 0.5 * (dense * camera.zoom.max(1.0).sqrt()).min(1.0);
        for (a, b) in &self.links {
            let (a, b) = (*a as usize, *b as usize);
            let ends = [screen(a), screen(b)];
            if !rect.intersects(Rect::from_two_pos(ends[0], ends[1])) {
                continue;
            }
            let (x, y) = (&self.nodes[a], &self.nodes[b]);
            let own = if x.group.is_some() && x.group == y.group { color(x) } else { p.faint };
            let mine = self.lit.is_some_and(|l| a == l || b == l);
            let (color, width) =
                if mine { (own.lerp_to_gamma(p.accent, lit), 1.0 + 0.5 * lit) } else { (own, 1.0) };
            let alpha = if mine { thin + (0.9 - thin) * lit } else { thin * seen(a).min(seen(b)) };
            painter.line_segment(ends, Stroke::new(width, faded(color, alpha)));
        }

        let mut taken = Taken::default();
        let is_open = |n: &Node| Some(&n.kind) == open;
        // The most important ones are drawn last, so that nothing covers them.
        for i in self.order.iter().rev().map(|i| *i as usize) {
            let n = &self.nodes[i];
            let (at, r) = (screen(i), radius(n).max(0.9));
            if !rect.expand(r + 6.0).contains(at) {
                continue;
            }
            let alpha = seen(i);
            let mut own = if is_open(n) { p.accent } else { color(n) };
            if hovered == Some(i) {
                own = own.lerp_to_gamma(p.text, 0.25 * lit);
            }
            // Lines end before they reach a node.
            if r > 2.5 {
                painter.circle_filled(at, r + 1.5, ground);
            }
            match n.kind {
                Kind::Missing(_) => {
                    let line = Stroke::new((r * 0.3).clamp(0.8, 1.6), faded(own, alpha));
                    painter.circle_stroke(at, r * 0.9, line);
                }
                Kind::Tag(_) => {
                    let r = r * 1.15;
                    let corners = [vec2(0.0, -r), vec2(r, 0.0), vec2(0.0, r), vec2(-r, 0.0)];
                    let corners = corners.map(|c| at + c).to_vec();
                    painter.add(Shape::convex_polygon(corners, faded(own, alpha), Stroke::NONE));
                }
                Kind::Note(_) => _ = painter.circle_filled(at, r, faded(own, alpha)),
            }
            if is_open(n) {
                painter.circle_stroke(at, r + 3.5, Stroke::new(1.5, faded(p.accent, 0.55 * alpha)));
            }
            if r > 2.0 {
                taken.take(Rect::from_center_size(at, Vec2::splat(1.4 * r)));
            }
        }
        let view = View { rect, camera, small, lit, hovered };
        let near = |i: usize| near[i];
        let wanted = self.choose_names(&view, &mut taken, &radius, &near, open);
        let step = ui.input(|i| i.stable_dt).min(0.1) / FADE;
        let mut names = std::mem::take(&mut self.names);
        for (i, name) in names.iter_mut().enumerate() {
            // A name leaves before it shows up at another side.
            if let Some(side) = wanted[i].filter(|_| *name == 0.0) {
                self.sides[i] = side;
            }
            let goal = f32::from(u8::from(wanted[i] == Some(self.sides[i])));
            if *name != goal {
                *name = (*name + step.copysign(goal - *name)).clamp(0.0, 1.0);
                ui.ctx().request_repaint();
            }
            let n = &self.nodes[i];
            let (align, way) = SIDES[self.sides[i] as usize];
            let at = screen(i) + way * (radius(n) + 3.5);
            if *name == 0.0 || !rect.expand2(vec2(120.0, 20.0)).contains(at) {
                continue;
            }
            let strong = is_open(n) || hovered == Some(i);
            let ink = if strong { p.text } else { p.muted };
            let alpha = *name * if strong { 1.0 } else { seen(i) };
            let behind = faded(ground, 0.6 * alpha);
            write(&painter, (align, at), n, (small, strong), faded(ink, alpha), behind);
        }
        self.names = names;

        if let Some(i) = hovered.filter(|_| !busy) {
            let r = radius(&self.nodes[i]) + 4.0;
            let place = Rect::from_center_size(screen(i), Vec2::splat(2.0 * r));
            asked.over = Some((self.nodes[i].kind.clone(), place));
        }
        let middle = resp.middle_clicked();
        if let Some(i) = hovered.filter(|_| resp.clicked() || middle) {
            let new_tab = middle || ui.input(|i| i.modifiers.command);
            asked.open = Some((self.nodes[i].kind.clone(), new_tab));
        }
        if resp.double_clicked() && hovered.is_none() {
            self.look_at_all();
        }
        (resp, asked)
    }

    /// Moves a node, or the whole graph if there is none under the pointer.
    fn drag(&mut self, ui: &Ui, resp: &Response, rect: Rect, mut camera: Camera) -> Camera {
        let pointer = ui.input(|i| i.pointer.latest_pos()).unwrap_or(rect.center());
        let world = |at: Pos2| camera.center + (at - rect.center()) / camera.zoom;
        if resp.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
            let near = |i: &usize| {
                let r = 4.0 + (self.nodes[*i].degree as f32).sqrt().min(9.0) * 1.7;
                (self.pos[*i] - world(from)).length() * camera.zoom < r * camera.zoom.sqrt() + 7.0
            };
            let far = |i: &usize| (self.pos[*i] - world(from)).length_sq();
            let all = (0..self.nodes.len()).filter(near);
            self.held = all.min_by(|a, b| far(a).total_cmp(&far(b)));
        }
        if resp.dragged() {
            self.moved = true;
            match (self.held, &self.mover) {
                (Some(i), Some(mover)) => {
                    // It is under the pointer at once, and everything else follows.
                    self.pos[i] = world(pointer);
                    if let Some(goal) = self.goal.get_mut(i) {
                        *goal = self.pos[i];
                    }
                    mover.hold(Some((i, self.pos[i])));
                }
                _ => camera.center -= resp.drag_delta() / camera.zoom,
            }
            self.camera = Some(camera);
        }
        if resp.drag_stopped() {
            self.held = None;
            self.mover.iter().for_each(|m| m.hold(None));
        }
        camera
    }

    /// Chooses the nodes whose names are shown, and at which side. The most important ones come
    /// first, and no name is in the way of another.
    fn choose_names(
        &self,
        view: &View,
        taken: &mut Taken,
        radius: &dyn Fn(&Node) -> f32,
        near: &dyn Fn(usize) -> bool,
        open: Option<&Kind>,
    ) -> Vec<Option<u8>> {
        let mut wanted = vec![None; self.nodes.len()];
        let (height, wide) = if view.small { (13.0, 5.6) } else { (15.0, 6.3) };
        // From far away there should be some air between the names.
        let air = vec2(4.0, 1.0) * (0.8 / view.camera.zoom).clamp(1.0, 5.0);
        let first = |i: &usize| view.hovered == Some(*i);
        let is_open = |i: &usize| Some(&self.nodes[*i].kind) == open;
        let all = || self.order.iter().map(|i| *i as usize);
        // While something is pointed at, only the names around it matter.
        let around = |i: &usize| view.lit < 0.5 || near(*i);
        let rest = all().filter(|i| !first(i) && !is_open(i) && around(i));
        let place = |i: usize| {
            let at = view.rect.center() + (self.pos[i] - view.camera.center) * view.camera.zoom;
            view.rect.contains(at).then_some((i, at))
        };
        let rest = all().filter(first).chain(all().filter(is_open)).chain(rest);
        for (i, at) in rest.filter_map(place).take(TRIED) {
            let n = &self.nodes[i];
            let letters = n.label.chars().count().min(LONG) as f32;
            let size = vec2(letters * wide, height);
            let place = |side: u8| {
                let (align, way) = SIDES[side as usize];
                align.anchor_size(at + way * (radius(n) + 3.5), size).expand2(air)
            };
            // It stays where it is for as long as it can.
            let now = self.sides[i];
            let mut sides = [now, 0, 1, 2, 3].into_iter();
            let room = |r: Rect| taken.is_free(r) && (!view.small || view.rect.contains_rect(r));
            let side = sides.find(|s| room(place(*s))).or(first(&i).then_some(now));
            if let Some(side) = side {
                taken.take(place(side));
                wanted[i] = Some(side);
            }
        }
        wanted
    }
}

/// What is looked at, and from where.
struct View {
    rect: Rect,
    camera: Camera,
    small: bool,
    lit: f32,
    hovered: Option<usize>,
}

fn write(
    painter: &Painter,
    (align, at): (Align2, Pos2),
    n: &Node,
    look: (bool, bool),
    color: Color32,
    behind: Color32,
) {
    let (small, whole) = look;
    let font = FontId::proportional(if small { 10.5 } else { 12.0 });
    let mut text = n.label.clone();
    if !whole && text.chars().count() > LONG {
        text = text.chars().take(LONG - 1).chain(['\u{2026}']).collect();
    }
    // The color changes all the time, so it does not belong to what is kept.
    let galley = painter.layout_no_wrap(text, font, Color32::PLACEHOLDER);
    let place = align.anchor_size(at, galley.size());
    // Lines and dots behind it would make it hard to read.
    painter.rect_filled(place.expand2(vec2(3.0, 0.0)), 5, behind);
    painter.galley(place.min, galley, color);
}
