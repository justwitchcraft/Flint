//! Draws the visible lines and everything around their text.

use super::blocks::{BlockKind, Role};
use super::layout::{self, Fill, Laid, PAD, QUOTE, STEP};
use super::ops;
use super::shown::Look;
use super::table::{self, Shape};
use super::view::{Cx, Output, View, chars, spans};
use crate::buffer::{Edit, Sel};
use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, LayerId, Order, Painter, Pos2, Rect,
    Response, Role as Kind, Sense, Shape as Drawing, Stroke, StrokeKind, Ui, WidgetInfo, pos2,
    text::CCursor, text_selection::visuals::paint_text_cursor, vec2,
};
use egui_phosphor::regular as icon;
use std::rc::Rc;

pub fn callout_icon(kind: &str) -> &'static str {
    match kind {
        "tip" | "hint" => icon::LIGHTBULB,
        "success" | "check" | "done" => icon::CHECK_CIRCLE,
        "warning" | "caution" | "attention" | "important" => icon::WARNING,
        "danger" | "error" | "failure" | "fail" | "missing" => icon::X_CIRCLE,
        "bug" => icon::BUG,
        "question" | "help" | "faq" => icon::QUESTION,
        "quote" | "cite" => icon::QUOTES,
        "example" => icon::LIST_BULLETS,
        "todo" => icon::CHECK_SQUARE,
        "abstract" | "summary" | "tldr" => icon::CLIPBOARD_TEXT,
        _ => icon::INFO,
    }
}

/// `note` becomes `Note`, for callouts without a title of their own.
pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A click on something that is drawn next to the text.
enum Click {
    Task(usize),
    Fold(usize),
    Shape(usize, Shape),
    /// Leads to a place in the note.
    Go(usize),
    /// Shows a diagram in the whole window.
    Look(usize),
}

type Lines = [(usize, Rc<Laid>)];

impl View {
    pub(super) fn paint(
        &mut self,
        cx: &mut Cx,
        origin: Pos2,
        view: Rect,
        lines: &Lines,
        focused: bool,
        out: &mut Output,
    ) {
        let painter = cx.ui.painter().with_clip_rect(view);
        let p = *cx.env.palette;
        let mut click = None;
        self.boxes(cx, &painter, origin, lines, &mut click);
        for (i, laid) in lines {
            self.fills(cx, &painter, origin + vec2(0.0, self.top_of(*i)), laid, &p);
        }
        self.highlights(cx, &painter, origin, lines);
        self.selections(cx, &painter, origin, view, lines, focused, out);
        for (i, laid) in lines {
            let at = origin + vec2(0.0, self.top_of(*i));
            for f in &laid.frags {
                let galley = cx.galley(&f.job);
                for (index, formula) in &f.formulas {
                    let r = galley.pos_from_cursor(CCursor::new(*index));
                    let y = f.feet.level(r.top(), r.bottom());
                    formula.paint(&painter, at + f.pos + vec2(r.left(), y), Color32::WHITE);
                }
                painter.galley(at + f.pos, galley, p.text);
            }
            if let Some(s) = &laid.sheet {
                let tint = Color32::WHITE.gamma_multiply(if s.old { 0.4 } else { 1.0 });
                s.formula.paint(&painter, at + s.pos, tint);
                if let Some(tag) = &s.formula.tag {
                    tag.paint(&painter, at + vec2(s.right - tag.width, s.pos.y), tint);
                }
            }
            if let Some((text, y)) = &laid.mistake {
                let mut job = crate::ui::job(text, cx.env.size * 0.85, 450.0, p.red);
                job.wrap.max_width = self.width() - laid.inset;
                painter.galley(at + vec2(laid.inset, *y), cx.galley(&job), p.red);
            }
            for picture in &laid.pictures {
                let rect = picture.rect.translate(at.to_vec2());
                if rect.intersects(view) {
                    cx.env.images.paint(cx.ui, &picture.path, rect, rect.width(), &p);
                    self.grip(cx, &painter, *i, picture, rect);
                }
            }
            self.marks(cx, &painter, at, *i, laid, &mut click);
        }
        let empty = cx.doc.len() == 0;
        if empty {
            let read = cx.env.look == Look::Read;
            let hint = if read { "This note is empty" } else { "Start writing" };
            let mut job = egui::text::LayoutJob::default();
            job.append(hint, 0.0, theme::prose(&p, cx.env.size, 400.0, false, p.faint));
            let row = layout::row_height(cx.env.size, &p);
            let y = ((row * 0.6).round() - row) / 2.0;
            painter.galley(origin + vec2(0.0, y.round()), cx.galley(&job), p.faint);
        }
        self.underline(cx, &painter, origin, lines, focused);
        if focused && cx.env.look != Look::Read {
            self.carets(cx, &painter, origin, view, out);
            self.draft(cx, origin, view, lines);
        }

        let now = cx.now;
        match click {
            Some(Click::Task(pos)) => {
                let edit = ops::toggle_task(&cx.doc.note(), &[Sel::at(pos)], cx.env.ticking);
                self.toggled = (pos, now);
                self.quiet(cx.doc, now, Edit { after: None, ..edit });
                out.edited = true;
            }
            Some(Click::Fold(line)) => self.toggle_fold(cx.doc, line),
            Some(Click::Go(pos)) => self.select(cx.doc, pos..pos),
            Some(Click::Look(pos)) => out.actions.extend(self.look_at(cx, pos)),
            Some(Click::Shape(pos, shape)) => {
                if let Some(edit) = table::reshape(&cx.doc.note(), pos, shape) {
                    self.edit(cx.doc, now, |_, _| edit);
                    out.edited = true;
                }
            }
            None => return,
        }
        cx.ui.request_repaint();
    }

    /// Shows how a formula in a sentence turns out while the cursor is in it.
    fn draft(&self, cx: &Cx, origin: Pos2, view: Rect, lines: &Lines) {
        let [sel] = self.sels[..] else { return };
        let i = cx.line_of(sel.head);
        let at = sel.head - cx.line(i).start;
        let laid = lines.iter().find(|l| l.0 == i).map(|l| &l.1);
        let near = |d: &&(std::ops::Range<usize>, _)| d.0.start <= at && at <= d.0.end;
        let found = laid.and_then(|l| l.drafts.iter().find(near));
        let Some((range, draft)) = found.filter(|_| sel.is_empty() && !self.calm) else { return };
        let start = cx.line(i).start;
        let places = self.areas(cx, origin, lines, start + range.start..start + range.end);
        let Some(place) = places.last().filter(|r| view.intersects(**r)) else { return };
        let p = cx.env.palette;
        let galley = draft
            .as_ref()
            .err()
            .map(|e| cx.galley(&crate::ui::job(e, cx.env.size * 0.85, 450.0, p.red)));
        let size = match (draft, &galley) {
            (Ok(m), _) => vec2(m.width, m.height()),
            (_, Some(g)) => g.size(),
            _ => return,
        };
        let size = size + vec2(24.0, 16.0);
        let above = place.bottom() + size.y + 8.0 > view.bottom();
        let y = if above { place.top() - size.y - 5.0 } else { place.bottom() + 5.0 };
        let x = place.left().min(view.right() - size.x - 8.0).max(view.left() + 8.0);
        let rect = Rect::from_min_size(pos2(x, y).round(), size);
        let id = LayerId::new(Order::Foreground, self.id.with("draft"));
        let painter = cx.ui.ctx().layer_painter(id).with_clip_rect(view.expand(20.0));
        let radius = CornerRadius::same(9);
        painter.add(cx.ui.visuals().popup_shadow.as_shape(rect, radius));
        painter.rect(rect, radius, p.page, Stroke::new(1.0, p.line), StrokeKind::Inside);
        let corner = rect.min + vec2(12.0, 8.0);
        match (draft, galley) {
            (Ok(m), _) => m.paint(&painter, corner + vec2(0.0, m.up), Color32::WHITE),
            (_, Some(g)) => painter.galley(corner, g, p.red),
            _ => {}
        }
    }

    /// Backgrounds of callouts, code and tables, and the bars beside quotes.
    fn boxes(
        &mut self,
        cx: &mut Cx,
        painter: &Painter,
        origin: Pos2,
        lines: &Lines,
        click: &mut Option<Click>,
    ) {
        let p = *cx.env.palette;
        let ui = cx.ui;
        let m = cx.doc.model();
        let width = self.width();
        let source = cx.env.look == Look::Source;
        if source {
            return;
        }
        let mut quotes: Vec<usize> = lines.iter().flat_map(|l| m.quotes_of(l.0)).collect();
        quotes.sort_unstable();
        quotes.dedup();
        for q in quotes {
            let quote = &m.quotes[q];
            // The box of a quote is as wide as the text around it.
            let (mut left, mut right) = (quote.base as f32 * STEP, width);
            let mut outer = quote.parent;
            while outer != 0 {
                let o = &m.quotes[outer];
                let inside = o.callout.is_some();
                left += o.base as f32 * STEP + if inside { PAD } else { QUOTE };
                right -= if inside { PAD } else { 0.0 };
                outer = o.parent;
            }
            let (top, bottom) = (self.top_of(quote.lines.start), self.top_of(quote.lines.end));
            let rect = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
            let rect = rect.translate(origin.to_vec2());
            match &quote.callout {
                Some(c) => {
                    let fill = p.callout(&c.kind).gamma_multiply(if p.dark { 0.11 } else { 0.09 });
                    painter.rect_filled(rect.shrink2(vec2(0.0, 2.0)), CornerRadius::same(9), fill);
                }
                None => {
                    let bar = Rect::from_min_max(
                        rect.left_top() + vec2(2.0, 1.0),
                        rect.left_bottom() + vec2(5.0, -1.0),
                    );
                    let color = p.accent.gamma_multiply(0.55);
                    painter.rect_filled(bar, CornerRadius::same(2), color);
                }
            }
        }

        let mut done = usize::MAX;
        for (i, laid) in lines {
            let l = m.lines[*i];
            if l.block == done {
                continue;
            }
            let block = &m.blocks[l.block];
            let (left, right) = layout::edges(m, *i, width);
            let (above, below) =
                (layout::pads(m, block.lines.start).0, layout::pads(m, block.lines.end - 1).1);
            let rect = Rect::from_min_max(
                pos2(left, self.top_of(block.lines.start) + above),
                pos2(right, self.top_of(block.lines.end) - below),
            )
            .translate(origin.to_vec2());
            match &block.kind {
                BlockKind::Code { lang } => {
                    done = l.block;
                    let first = m.lines[block.lines.start];
                    let whole = first.start..=m.lines[block.lines.end - 1].end;
                    let raw = self.points.iter().any(|x| whole.contains(x));
                    if m.query(cx.doc.text(), l.block).is_some() && !raw && !source {
                        continue;
                    }
                    // A diagram takes the place of its first line, or is below the last one.
                    let drawn = *i == block.lines.start && laid.below > 0.0;
                    let last = lines.iter().find(|x| x.0 + 1 == block.lines.end);
                    let below = |x: &(usize, Rc<Laid>)| {
                        x.1.below + (self.line_height(x.0) - x.1.height).max(0.0)
                    };
                    let mut rect = rect;
                    rect.max.y -= last.filter(|_| !drawn).map_or(0.0, below);
                    if !drawn {
                        let rect = rect.shrink2(vec2(0.0, 1.0));
                        painter.rect_filled(rect, CornerRadius::same(9), p.inset);
                    }
                    if first.role != Role::Fence {
                        continue;
                    }
                    let height = (cx.env.size * 1.35).round();
                    let head = Rect::from_min_size(rect.min, vec2(rect.width(), height + 6.0));
                    if !raw && !drawn && !lang.is_empty() {
                        let font = FontId::proportional(cx.env.size * 0.72);
                        let at = pos2(rect.left() + PAD, rect.top() + height / 2.0 + 2.0);
                        painter.text(at, Align2::LEFT_CENTER, lang, font, p.faint);
                    }
                    let over = ui.rect_contains_pointer(rect);
                    let copied = self.copied.is_some_and(|(b, t)| b == l.block && cx.now - t < 1.4);
                    if over || copied {
                        let at = pos2(head.right() - 17.0, head.top() + 15.0);
                        let glyph = if copied { icon::CHECK } else { icon::COPY };
                        let id = self.id.with(("copy", block.lines.start));
                        if button(ui, painter, at, glyph, "Copy code", id, copied, &p).clicked() {
                            let code = block.lines.clone().filter_map(|i| {
                                let l = m.lines[i];
                                (l.role == Role::Code).then(|| &cx.doc.text()[l.content..l.end])
                            });
                            ui.copy_text(code.collect::<Vec<_>>().join("\n"));
                            self.copied = Some((l.block, cx.now));
                        }
                        if over && m.draws(l.block) {
                            let at = at - vec2(28.0, 0.0);
                            let id = self.id.with(("large", block.lines.start));
                            let glyph = icon::ARROWS_OUT;
                            if button(ui, painter, at, glyph, "Open large", id, false, &p).clicked()
                            {
                                *click = Some(Click::Look(first.start));
                            }
                        }
                    }
                }
                BlockKind::Math => {
                    done = l.block;
                    let copied = self.copied.is_some_and(|(b, t)| b == l.block && cx.now - t < 1.4);
                    let tex = m.formula(cx.doc.text(), l.block).filter(|_| !source);
                    if let Some(tex) = tex.filter(|_| copied || ui.rect_contains_pointer(rect)) {
                        // The number of the formula is at the right edge.
                        let at = pos2(rect.right() - 13.0, rect.top() + 15.0);
                        let glyph = if copied { icon::CHECK } else { icon::COPY };
                        let id = self.id.with(("copy", block.lines.start));
                        if button(ui, painter, at, glyph, "Copy TeX", id, copied, &p).clicked() {
                            ui.copy_text(tex);
                            self.copied = Some((l.block, cx.now));
                        }
                    }
                }
                BlockKind::Table(_) => {
                    done = l.block;
                    let Some(edges) = &laid.columns else { continue };
                    let wide = edges.last().copied().unwrap_or(0.0);
                    let rect = Rect::from_min_max(
                        rect.min + vec2(0.0, 4.0),
                        pos2(rect.left() + wide, rect.bottom() - 4.0),
                    );
                    let line = Stroke::new(1.0, p.line);
                    let thin = Stroke::new(1.0, p.line.gamma_multiply(0.7));
                    let head = self.top_of(block.lines.start + 1) + origin.y;
                    let radius = CornerRadius::same(8);
                    let top = Rect::from_min_max(rect.min, pos2(rect.right(), head));
                    let round = CornerRadius { sw: 0, se: 0, ..radius };
                    painter.rect_filled(top, round, p.inset);
                    for row in block.lines.start + 2..block.lines.end {
                        let y = (self.top_of(row) + origin.y).round() - 0.5;
                        painter.hline(rect.x_range(), y, if y < head + 1.0 { line } else { thin });
                    }
                    for x in &edges[1..edges.len() - 1] {
                        painter.vline(rect.left() + x, rect.y_range(), thin);
                    }
                    painter.rect_stroke(rect, radius, line, StrokeKind::Inside);
                    if cx.env.look == Look::Live {
                        let pos = m.lines[block.lines.end - 1];
                        let pos = if block.lines.len() > 2 { pos.end } else { l.start };
                        self.grow(ui, painter, rect, pos, &p, click);
                    }
                }
                _ => {}
            }
        }
    }

    /// Buttons at the edges of a table that add a row or a column.
    fn grow(
        &self,
        ui: &Ui,
        painter: &Painter,
        rect: Rect,
        pos: usize,
        p: &Palette,
        click: &mut Option<Click>,
    ) {
        let right = Rect::from_min_max(rect.right_top(), rect.right_bottom() + vec2(16.0, 0.0));
        let below = Rect::from_min_max(rect.left_bottom(), rect.right_bottom() + vec2(0.0, 14.0));
        let near = ui.rect_contains_pointer(rect.expand2(vec2(18.0, 16.0)));
        if !near {
            return;
        }
        for (area, shape, tip) in
            [(right, Shape::ColumnRight, "Add a column"), (below, Shape::RowBelow, "Add a row")]
        {
            let bar = area.shrink(2.0);
            let id = self.id.with((tip, pos));
            let r = ui.interact(bar, id, Sense::click_and_drag()).on_hover_text(tip);
            r.widget_info(|| WidgetInfo::labeled(Kind::Button, true, tip));
            if !r.hovered() && !ui.rect_contains_pointer(area) {
                continue;
            }
            painter.rect_filled(bar, CornerRadius::same(5), p.hover);
            let font = theme::icons(10.0);
            painter.text(bar.center(), Align2::CENTER_CENTER, icon::PLUS, font, p.muted);
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *click = Some(Click::Shape(pos, shape));
            }
        }
    }

    /// Backgrounds of code, highlights, tags and keys within a line.
    fn fills(&self, cx: &Cx, painter: &Painter, at: Pos2, laid: &Laid, p: &Palette) {
        for f in &laid.frags {
            if f.fills.is_empty() {
                continue;
            }
            let galley = cx.galley(&f.job);
            let text = &f.job.text;
            for (range, fill) in &f.fills {
                let range = chars(text, range.start)..chars(text, range.end);
                for r in spans(&galley, range, true) {
                    let r = r.translate(at.to_vec2() + f.pos);
                    let size = f.job.sections[0].format.font_id.size;
                    let tall = (size * 1.36).min(r.height());
                    let body = Rect::from_center_size(r.center(), vec2(r.width(), tall));
                    match fill {
                        Fill::Code => {
                            painter.rect_filled(body.expand2(vec2(3.5, 0.0)), 5, p.inset);
                        }
                        Fill::Mark => {
                            painter.rect_filled(body.expand2(vec2(1.5, 0.0)), 3, p.mark);
                        }
                        Fill::Tag => {
                            let r = body.expand2(vec2(5.0, -1.0));
                            painter.rect_filled(r, 9, p.accent_soft.gamma_multiply(0.7));
                        }
                        Fill::Key => {
                            let r = body.expand2(vec2(4.0, -1.0));
                            let edge = Stroke::new(1.0, p.line);
                            painter.rect(r, 5, p.inset, edge, StrokeKind::Inside);
                        }
                    }
                }
            }
        }
    }

    /// Rectangles that cover a part of the note, for the visible lines.
    pub(super) fn areas(
        &self,
        cx: &Cx,
        origin: Pos2,
        lines: &Lines,
        range: std::ops::Range<usize>,
    ) -> Vec<Rect> {
        let mut out = Vec::new();
        for (i, laid) in lines {
            let l = cx.line(*i);
            if l.end < range.start || range.end < l.start {
                continue;
            }
            let at = origin + vec2(0.0, self.top_of(*i));
            if let Some(s) = laid.sheet.as_ref().filter(|_| laid.height > 0.0) {
                let lines = &cx.doc.model().blocks[l.block].lines;
                let all = cx.line(lines.start).start..cx.line(lines.end - 1).end;
                if range.start <= all.start && all.end <= range.end {
                    let corner = at + s.pos - vec2(6.0, s.formula.up + 4.0);
                    let size = vec2(s.formula.width + 12.0, s.formula.height() + 8.0);
                    out.push(Rect::from_min_size(corner, size));
                    continue;
                }
            }
            // The selection goes on in the next line.
            let on = range.end > l.end;
            let last = laid.frags.len().wrapping_sub(1);
            for (k, f) in laid.frags.iter().enumerate() {
                let s = f.map.source();
                let (a, b) = (l.start + s.start, l.start + s.end);
                let (from, to) = (range.start.max(a), range.end.min(b));
                let tail = on && k == last && laid.columns.is_none();
                if from > to || from == to && !tail {
                    continue;
                }
                let text = &f.job.text;
                let from = chars(text, f.map.to_shown(from - l.start));
                let to = chars(text, f.map.to_shown(to - l.start));
                let galley = cx.galley(&f.job);
                let shift = at.to_vec2() + f.pos;
                let mut found = spans(&galley, from..to, false);
                if tail {
                    // A short piece past the end stands for the line break.
                    let end = egui::text::CCursor::new(to);
                    let end = galley.pos_from_cursor(end);
                    let mark = Rect::from_min_max(end.min, end.max + vec2(6.0, 0.0));
                    match found.last_mut().filter(|r| r.top() == end.top()) {
                        Some(r) => r.max.x = r.max.x.max(mark.max.x),
                        None => found.push(mark),
                    }
                }
                out.extend(found.into_iter().map(|r| r.translate(shift)));
            }
        }
        out
    }

    /// Puts dots under words that are in none of the dictionaries.
    fn underline(
        &mut self,
        cx: &Cx,
        painter: &Painter,
        origin: Pos2,
        lines: &Lines,
        focused: bool,
    ) {
        let Some(spelling) = cx.env.spelling.filter(|_| cx.env.look != Look::Read) else { return };
        let color = cx.env.palette.red.gamma_multiply(0.85);
        for (i, laid) in lines.iter().filter(|(_, l)| l.height > 0.0) {
            let start = cx.line(*i).start;
            let at = origin + vec2(0.0, self.top_of(*i));
            for r in self.typos(cx, *i, spelling).iter() {
                // A word that is still being written cannot be wrong yet.
                if focused && self.sels.iter().any(|s| s.head == start + r.end) {
                    continue;
                }
                for f in &laid.frags {
                    let s = f.map.source();
                    let (from, to) = (r.start.max(s.start), r.end.min(s.end));
                    if from >= to {
                        continue;
                    }
                    let text = &f.job.text;
                    let shown = chars(text, f.map.to_shown(from))..chars(text, f.map.to_shown(to));
                    let size =
                        f.job.sections.first().map_or(cx.env.size, |s| s.format.font_id.size);
                    for row in spans(&cx.galley(&f.job), shown, true) {
                        let feet = match f.formulas.is_empty() {
                            true => row.center().y + size * 0.36,
                            false => f.feet.level(row.top(), row.bottom()),
                        };
                        let y = feet + (size * 0.2).round();
                        let from = at + f.pos + vec2(row.left() + 1.0, y);
                        let ends = [from, from + vec2(row.width() - 1.0, 0.0)];
                        painter.extend(Drawing::dotted_line(&ends, color, 3.0, 0.8));
                    }
                }
            }
        }
    }

    fn highlights(&self, cx: &Cx, painter: &Painter, origin: Pos2, lines: &Lines) {
        let p = cx.env.palette;
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else { return };
        let (from, to) = (cx.line(first.0).start, cx.line(last.0).end);
        for (k, m) in self.matches.iter().enumerate() {
            if m.end < from || m.start > to {
                continue;
            }
            for r in self.areas(cx, origin, lines, m.clone()) {
                let r = r.shrink2(vec2(-1.0, r.height() * 0.1));
                let fill =
                    if self.current == Some(k) { p.amber.gamma_multiply(0.55) } else { p.mark };
                painter.rect_filled(r, 3, fill);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn selections(
        &self,
        cx: &Cx,
        painter: &Painter,
        origin: Pos2,
        view: Rect,
        lines: &Lines,
        focused: bool,
        out: &mut Output,
    ) {
        let p = cx.env.palette;
        let fill = if focused { p.accent_soft } else { p.accent_soft.gamma_multiply(0.5) };
        for sel in self.sels.iter().filter(|s| !s.is_empty()) {
            for r in self.areas(cx, origin, lines, sel.range()) {
                painter.rect_filled(r, 3, fill);
                if view.intersects(r) {
                    out.selection = Some(out.selection.map_or(r, |s| s.union(r)));
                }
            }
        }
    }

    /// Bullets, numbers, checkboxes, icons and fold arrows of a line.
    fn marks(
        &self,
        cx: &Cx,
        painter: &Painter,
        at: Pos2,
        i: usize,
        laid: &Laid,
        click: &mut Option<Click>,
    ) {
        let ui = cx.ui;
        let p = cx.env.palette;
        let size = cx.env.size;
        let m = cx.doc.model();
        let l = m.lines[i];
        let height = self.top_of(i + 1) - self.top_of(i);
        let middle = at.y + laid.middle;
        let left = at.x + laid.inset;
        let source = cx.env.look == Look::Source;
        let label = |text: &str, right: f32| {
            let mut job = egui::text::LayoutJob::default();
            job.append(text, 0.0, theme::prose(p, size, 400.0, false, p.muted));
            let galley = cx.galley(&job);
            let y = laid.middle - galley.size().y / 2.0;
            painter.galley(pos2(right - galley.size().x, at.y + y), galley, p.muted);
        };

        // Thin lines connect the items of nested lists.
        if l.depth > 1 && !source && l.role != Role::Blank {
            let base = layout::edges(m, i, self.width()).0 - l.depth as f32 * STEP;
            for d in 1..l.depth {
                let x = (at.x + base + d as f32 * STEP - STEP * 0.5 - 1.0).round() + 0.5;
                let line = Stroke::new(1.0, p.line.gamma_multiply(0.7));
                painter.vline(x, at.y..=at.y + height, line);
            }
        }

        if let Some(name) = &laid.label {
            let mut job = egui::text::LayoutJob::default();
            let mut f = theme::prose(p, size * 0.92, 400.0, false, p.muted);
            f.line_height = Some(height);
            theme::append(&mut job, name, 0.0, f);
            painter.galley(at, cx.galley(&job), p.muted);
        }
        if let Some((from, on)) = laid.switch {
            let x = at.x + laid.frags.last().map_or(0.0, |f| f.pos.x);
            let rect = Rect::from_center_size(pos2(x + 8.0, middle), vec2(16.0, 16.0));
            let pos = l.start + from;
            let id = self.id.with(("switch", i));
            let r = ui.interact(rect.expand(3.0), id, Sense::click_and_drag());
            let name = cx.doc.text()[l.range()].split(':').next().unwrap_or("");
            r.widget_info(|| WidgetInfo::selected(Kind::CheckBox, true, on, name));
            self.tick(cx, painter, rect, if on { 'x' } else { ' ' }, pos, r.hovered());
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *click = Some(Click::Task(pos));
            }
        }
        let mut arrow = left - 15.0;
        match l.role {
            _ if source => {}
            Role::Item(mark) => {
                arrow = left - STEP - 7.0;
                let mut x = left - STEP * 0.5 - 1.0;
                if mark.number.is_some() && mark.task.is_some() {
                    arrow -= STEP - 4.0;
                }
                if !laid.raw {
                    if let Some((_, c)) = mark.task {
                        x = left - 15.0;
                        let rect = Rect::from_center_size(pos2(x, middle), vec2(16.0, 16.0));
                        let id = self.id.with(("task", i));
                        let r = ui.interact(rect.expand(3.0), id, Sense::click_and_drag());
                        let on = mark.done();
                        let text = &cx.doc.text()[l.content..l.end];
                        r.widget_info(|| WidgetInfo::selected(Kind::CheckBox, true, on, text));
                        self.tick(cx, painter, rect, c, l.content, r.hovered());
                        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            *click = Some(Click::Task(l.content));
                        }
                    }
                    match mark.number {
                        Some(n) => {
                            let right = if mark.task.is_some() { left - 29.0 } else { left - 7.0 };
                            label(&format!("{n}."), right);
                        }
                        None if mark.task.is_none() => bullet(painter, pos2(x, middle), l.depth, p),
                        None => {}
                    }
                }
            }
            Role::Footnote if !laid.raw => {
                let name = &cx.doc.text()[l.marker..l.content];
                let name = name.trim().trim_start_matches("[^").trim_end_matches("]:");
                label(name, left - 7.0);
                // The number leads back to where the text mentions the footnote.
                let place = pos2(left - STEP * 0.5 - 1.0, middle);
                let place = Rect::from_center_size(place, vec2(STEP, 20.0));
                let r = ui.interact(place, self.id.with(("note", i)), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                if r.on_hover_text("Back to the text").clicked() {
                    let mark = format!("[^{name}]");
                    let here = l.marker..l.content;
                    let found = cx.doc.text().match_indices(&mark).map(|f| f.0);
                    *click = found.into_iter().find(|p| !here.contains(p)).map(Click::Go);
                }
            }
            Role::Callout => {
                if let Some(c) = m.callout(i) {
                    let color = p.callout(&c.kind);
                    let font = theme::icons(size * 1.1);
                    let icon = callout_icon(&c.kind);
                    if !laid.raw {
                        painter.text(
                            pos2(left - 15.0, middle),
                            Align2::CENTER_CENTER,
                            icon,
                            font,
                            color,
                        );
                    }
                    if cx.doc.text()[l.content..l.end].trim().is_empty() {
                        let mut job = egui::text::LayoutJob::default();
                        let title = capitalize(&c.kind);
                        let format = theme::prose(p, size, 650.0, false, color);
                        theme::append(&mut job, &title, 0.0, format);
                        let y = laid.frags.last().map_or(0.0, |f| f.pos.y);
                        painter.galley(pos2(left, at.y + y), cx.galley(&job), color);
                    }
                    arrow = at.x + layout::edges(m, i, self.width()).1 - 4.0;
                }
            }
            Role::Rule if !laid.raw => {
                let right = at.x + layout::edges(m, i, self.width()).1;
                painter.hline(left..=right, middle.round() + 0.5, Stroke::new(1.0, p.line));
            }
            Role::Front if i > 0 => {
                let y = (at.y + height * 0.25).round() + 0.5;
                let line = Stroke::new(1.0, p.line.gamma_multiply(0.6));
                if self.points.is_empty() || laid.frags.iter().all(|f| f.job.text.is_empty()) {
                    painter.hline(at.x..=at.x + self.width(), y, line);
                }
            }
            Role::Heading(_) if laid.raw => arrow -= laid.frags[0].size.x + 2.0,
            _ => {}
        }

        // Arrows for folding, shown when the pointer is on the line.
        if matches!(l.role, Role::Heading(_) | Role::Item(_) | Role::Callout) {
            let folded = self.folded(cx.doc, i);
            let row =
                Rect::from_min_size(pos2(at.x - 60.0, at.y), vec2(self.width() + 70.0, height));
            let callout = l.role == Role::Callout && m.callout(i).is_some_and(|c| c.fold.is_some());
            if !(folded || callout || ui.rect_contains_pointer(row)) || m.section(i).is_empty() {
                return;
            }
            let glyph = if folded { icon::CARET_RIGHT } else { icon::CARET_DOWN };
            let tip = if folded { "Unfold" } else { "Fold" };
            let id = self.id.with(("fold", i));
            if button(ui, painter, pos2(arrow, middle), glyph, tip, id, false, p).clicked() {
                *click = Some(Click::Fold(i));
            }
            if folded && let Some(f) = laid.frags.last() {
                // Dots after the text show that something is hidden here.
                let galley = cx.galley(&f.job);
                let end = galley.rows.last().map_or(0.0, |r| r.pos.x + r.size.x);
                let y = at.y + f.pos.y + galley.rows.last().map_or(0.0, |r| r.rect().center().y);
                let dots = Rect::from_min_size(
                    pos2(at.x + f.pos.x + end + 8.0, y - 7.0),
                    vec2(26.0, 14.0),
                );
                let id = self.id.with(("dots", i));
                let r = ui.interact(dots, id, Sense::click_and_drag()).on_hover_text("Unfold");
                painter.rect_filled(dots, 7, if r.hovered() { p.hover } else { p.inset });
                for x in [-6.0, 0.0, 6.0] {
                    painter.circle_filled(dots.center() + vec2(x, 0.0), 1.4, p.muted);
                }
                if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    *click = Some(Click::Fold(i));
                }
            }
        }
    }

    /// Draws the box for something at a position. Only one that was just clicked moves.
    fn tick(&self, cx: &Cx, painter: &Painter, rect: Rect, mark: char, pos: usize, hover: bool) {
        let mut t = 1.0;
        if self.toggled.0 == pos {
            t = ((cx.now - self.toggled.1) / 0.14).clamp(0.0, 1.0) as f32;
        }
        if t < 1.0 {
            cx.ui.request_repaint();
        }
        checkbox(painter, rect, mark, t, hover, cx.env.palette);
    }

    fn carets(
        &mut self,
        cx: &mut Cx,
        painter: &Painter,
        origin: Pos2,
        view: Rect,
        out: &mut Output,
    ) {
        let ui = cx.ui;
        let p = *cx.env.palette;
        let heads: Vec<usize> = self.sels.iter().map(|s| s.head).collect();
        for (k, head) in heads.iter().enumerate() {
            if self.gone(cx.line_of(*head)) {
                continue;
            }
            let caret = self.caret(cx, *head).translate(origin.to_vec2());
            if !view.expand(20.0).intersects(caret) {
                continue;
            }
            let main = k + 1 == heads.len();
            if main && !self.preedit.is_empty() {
                // Text that is still being composed is not part of the note yet.
                let mut job = egui::text::LayoutJob::default();
                let mut f = theme::prose(&p, cx.env.size, 400.0, false, p.text);
                f.underline = Stroke::new(1.0, p.accent);
                job.append(&self.preedit, 0.0, f);
                let galley = cx.galley(&job);
                let at = pos2(caret.left(), caret.center().y - galley.size().y / 2.0);
                let rect = Rect::from_min_size(at, galley.size());
                painter.rect_filled(rect, 2, p.page);
                painter.galley(at, galley, p.text);
                let end = caret.translate(vec2(rect.width(), 0.0));
                paint_text_cursor(ui, painter, end, cx.now - self.active);
            } else {
                paint_text_cursor(ui, painter, caret, cx.now - self.active);
            }
            if main {
                out.caret = Some(caret);
                ui.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        rect: view,
                        cursor_rect: caret,
                        should_interrupt_composition: false,
                    });
                });
            }
        }
    }
}

/// A small button that is drawn over the text.
#[allow(clippy::too_many_arguments)]
fn button(
    ui: &Ui,
    painter: &Painter,
    at: Pos2,
    glyph: &str,
    tip: &str,
    id: egui::Id,
    on: bool,
    p: &Palette,
) -> Response {
    let rect = Rect::from_center_size(at, vec2(22.0, 22.0));
    let r = ui.interact(rect, id, Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::labeled(Kind::Button, true, tip));
    if r.hovered() {
        painter.rect_filled(rect, 6, p.hover);
    }
    let color = match () {
        _ if on => p.green,
        _ if r.hovered() => p.text,
        _ => p.faint,
    };
    painter.text(at, Align2::CENTER_CENTER, glyph, theme::icons(13.0), color);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

fn bullet(painter: &Painter, at: Pos2, depth: u8, p: &Palette) {
    match depth % 3 {
        1 => painter.circle_filled(at, 2.6, p.muted),
        2 => painter.circle_stroke(at, 2.6, Stroke::new(1.2, p.muted)),
        _ => painter.rect_filled(Rect::from_center_size(at, vec2(4.6, 4.6)), 1, p.muted),
    };
}

/// Draws a task box. `t` runs from 0 to 1 right after it was clicked.
pub fn checkbox(painter: &Painter, rect: Rect, mark: char, t: f32, hover: bool, p: &Palette) {
    let round = CornerRadius::same(5);
    let edge = if hover { p.accent } else { p.faint };
    let glyph = |glyph: &str, color: Color32| {
        let font = theme::icons(16.0);
        painter.text(rect.center(), Align2::CENTER_CENTER, glyph, font, color);
    };
    let outline = |color| {
        painter.rect_stroke(rect, round, Stroke::new(1.5, color), StrokeKind::Inside);
    };
    match mark {
        ' ' => outline(edge),
        'x' | 'X' => {
            let ease = 1.0 - (1.0 - t).powi(3);
            let size = rect.size() * (0.6 + 0.4 * ease);
            painter.rect_filled(Rect::from_center_size(rect.center(), size), round, p.accent);
            let c = rect.center();
            let points = [c + vec2(-3.6, 0.2), c + vec2(-1.1, 2.8), c + vec2(3.8, -2.8)];
            // The tick is drawn as if by hand, first the short stroke and then the long one.
            let mut path = vec![points[0]];
            let first = (ease * 2.6).min(1.0);
            path.push(points[0].lerp(points[1], first));
            if ease > 0.385 {
                path.push(points[1].lerp(points[2], ((ease - 0.385) / 0.615).min(1.0)));
            }
            painter.add(Drawing::line(path, Stroke::new(1.8, p.page)));
        }
        '-' => {
            painter.rect_filled(rect, round, p.faint);
            let half = vec2(3.5, 0.0);
            let c = rect.center();
            painter.line_segment([c - half, c + half], Stroke::new(1.8, p.page));
        }
        '/' => {
            outline(p.accent);
            let half = Rect::from_min_max(rect.min + vec2(3.0, 3.0), rect.max - vec2(8.0, 3.0));
            painter.rect_filled(half, 2, p.accent);
        }
        '>' => glyph(icon::ARROW_RIGHT, p.accent),
        '<' => glyph(icon::CALENDAR_BLANK, p.accent),
        '!' => glyph(icon::WARNING, p.amber),
        '?' => glyph(icon::QUESTION, p.amber),
        '*' => glyph(icon::STAR, p.amber),
        c => {
            outline(edge);
            let font = FontId::proportional(11.0);
            painter.text(rect.center(), Align2::CENTER_CENTER, c, font, p.muted);
        }
    }
}
