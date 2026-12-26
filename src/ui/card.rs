//! A look at what a link leads to, shown next to the link.

use super::job;
use crate::app::App;
use crate::common::many;
use crate::date;
use crate::edit::{Env, Inner, Look, Output, file_kind};
use crate::pdf;
use crate::render::{Action, Dest};
use crate::theme;
use crate::vault::{Vault, name, stem};
use chrono::Local;
use eframe::egui::{
    self, Area, Context, CursorIcon, Event, Frame, Id, Order, Popup, Rect, ScrollArea, Sense, Ui,
    Vec2, pos2, text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// How long the pointer has to rest on a link before its card shows up. The next one is faster.
const REST: f64 = 0.45;
const REST_AGAIN: f64 = 0.2;
/// How long a card waits for the pointer to come back.
const STAY: f64 = 0.25;
const WIDTH: f32 = 440.0;
const HEIGHT: f32 = 340.0;
const PAD: f32 = 16.0;
const HEAD: f32 = 38.0;
/// Distance between a link and its card.
const GAP: f32 = 6.0;

/// The link that is under the pointer.
#[derive(Clone)]
pub struct Over {
    pub dest: Dest,
    pub rect: Rect,
    /// The note with the link, and where that is shown.
    pub from: PathBuf,
    pub pane: usize,
    /// The card goes to the right, because there is more below that should stay visible.
    pub beside: bool,
}

impl Over {
    fn same(&self, other: &Self) -> bool {
        self.dest == other.dest && self.from == other.from && self.pane == other.pane
    }

    fn heading(&self) -> Option<String> {
        if let Dest::Note { heading, .. } = &self.dest { heading.clone() } else { None }
    }
}

enum What {
    Note(Box<Inner>),
    Picture(PathBuf, Vec2, String),
    Words { glyph: &'static str, text: String, detail: String },
}

struct Card {
    link: Over,
    what: What,
    /// Unknown until everything was laid out once.
    size: Option<Vec2>,
    rect: Rect,
    since: f64,
    /// When the pointer was at the link or the card for the last time.
    seen: f64,
}

#[derive(Default)]
pub struct Cards {
    over: Option<Over>,
    /// A link that may get a card, and since when the pointer is there.
    wait: Option<(Over, f64)>,
    open: Option<Card>,
    /// When the last card was closed.
    closed: f64,
    count: u64,
}

impl Cards {
    pub fn over(&mut self, over: Over) {
        self.over = Some(over);
    }

    #[cfg(test)]
    pub fn rect(&self) -> Option<Rect> {
        self.open.as_ref().filter(|c| c.size.is_some()).map(|c| c.rect)
    }
}

fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b < 1000.0 => format!("{b} bytes"),
        b if b < 1e6 => format!("{:.0} KB", b / 1e3),
        b if b < 1e9 => format!("{:.1} MB", b / 1e6),
        b => format!("{:.1} GB", b / 1e9),
    }
}

/// What can be said about a link without a note or a picture behind it.
fn words(vault: &Vault, dest: &Dest, from: &Path) -> (&'static str, String, String) {
    match dest {
        Dest::Url(url) => {
            let mail = url.strip_prefix("mailto:");
            let glyph = if mail.is_some() { icon::ENVELOPE_SIMPLE } else { icon::GLOBE_SIMPLE };
            (glyph, mail.unwrap_or(url).to_owned(), String::new())
        }
        Dest::Tag(tag) => {
            let (tag, below) = (tag.to_lowercase(), format!("{}/", tag.to_lowercase()));
            let has = |t: &String| {
                let t = t.to_lowercase();
                t == tag || t.starts_with(&below)
            };
            let n = vault.notes.values().filter(|n| n.info.tags.iter().any(has)).count();
            (icon::HASH, tag.clone(), many(n, "note"))
        }
        Dest::Day(day) => {
            let distance = date::distance(*day, Local::now().date_naive()).unwrap_or_default();
            (icon::CALENDAR_BLANK, date::long(*day), distance)
        }
        Dest::Rule { next: None, .. } => (
            icon::WARNING_CIRCLE,
            "It is not clear when this comes back".to_owned(),
            "Try something like every 2 weeks on friday".to_owned(),
        ),
        Dest::Rule { text, next: Some(next) } => {
            let next = match date::distance(*next, Local::now().date_naive()) {
                Some(far) => format!("Then on {} ({})", date::long(*next), far.to_lowercase()),
                None => format!("Then on {}", date::long(*next)),
            };
            (icon::ARROWS_CLOCKWISE, date::capital(text), next)
        }
        Dest::Note { target, .. } => match vault.resolve_file(target, from) {
            Some(file) => {
                let (glyph, mut detail) = file_kind(target);
                if let Ok(m) = std::fs::metadata(vault.abs(&file)) {
                    detail = format!("{detail} {}", size(m.len()));
                }
                (glyph, name(&file), detail.trim().to_owned())
            }
            None => {
                let missing = if crate::render::is_attachment(target) {
                    "Not found"
                } else {
                    "Not written yet"
                };
                let name = target.rsplit('/').next().unwrap_or(target);
                (icon::FILE_DASHED, name.to_owned(), missing.to_owned())
            }
        },
    }
}

impl App {
    fn look_at(&mut self, link: &Over) -> Option<What> {
        let vault = self.vault.as_ref()?;
        if let Dest::Note { target, heading } = &link.dest {
            let heading = heading.as_deref().filter(|h| !h.is_empty());
            if let Some(path) = vault.resolve(target, &link.from) {
                if path == link.from && heading.is_none() {
                    return None;
                }
                self.cards.count += 1;
                let id = Id::unique(("card", self.cards.count));
                return Inner::new(vault, id, &path, heading).map(|i| What::Note(Box::new(i)));
            }
            let file = crate::edit::picture::file(vault, target, &link.heading(), &link.from);
            if let Some(path) = file
                && let Some(size) = self.images.size(&path)
            {
                let name = match pdf::split(&path) {
                    Some((file, 0)) => name(file),
                    Some((file, n)) => format!("{}, page {}", name(file), n + 1),
                    None => name(&path),
                };
                return Some(What::Picture(path, size, name));
            }
        }
        let (glyph, text, detail) = words(vault, &link.dest, &link.from);
        Some(What::Words { glyph, text, detail })
    }

    /// Opens a card when the pointer rests on a link, and closes it when it has left.
    pub(super) fn card(&mut self, ctx: &Context) {
        let over = self.cards.over.take().filter(|_| self.config.previews);
        let now = self.now;
        let typing = |e: &Event| matches!(e, Event::Key { pressed: true, .. } | Event::Text(_));
        let (pos, moved, pressed, scrolled, typed) = ctx.input(|i| {
            let moved = i.events.iter().any(|e| matches!(e, Event::PointerMoved(_)));
            let scrolled = i.smooth_scroll_delta() != Vec2::ZERO;
            let p = &i.pointer;
            (p.latest_pos(), moved, p.any_down(), scrolled, i.events.iter().any(typing))
        });
        let cards = &mut self.cards;
        let inside = cards.open.as_ref().zip(pos).is_some_and(|(c, p)| c.rect.contains(p));
        let reading = cards.open.as_ref().is_some_and(|c| match &c.what {
            What::Note(i) => ctx.memory(|m| m.has_focus(i.view.id)),
            _ => false,
        });
        let busy = self.overlay.is_some() || Popup::is_any_open(ctx);
        let elsewhere = (pressed || scrolled) && !inside;
        if busy || elsewhere || typed && !(reading && inside) || !self.config.previews {
            (cards.open, cards.wait) = (None, None);
            return;
        }

        let soon = |t: f64| ctx.request_repaint_after_secs(t.max(0.0) as f32 + 0.01);
        if let Some(over) = over {
            let near = |c: &&mut Card| {
                c.link.same(&over) && c.link.rect.expand(over.rect.height()).intersects(over.rect)
            };
            if let Some(card) = cards.open.as_mut().filter(near) {
                card.seen = now;
                cards.wait = None;
            } else {
                let fresh = cards.wait.as_ref().is_none_or(|w| !w.0.same(&over));
                if fresh {
                    // A link that was scrolled under the pointer is not of interest yet.
                    cards.wait = moved.then_some((over, now));
                }
                if let Some((_, since)) = &cards.wait {
                    let again = cards.open.is_some() || now - cards.closed < REST_AGAIN;
                    let rest = if again { REST_AGAIN } else { REST };
                    let left = since + rest - now;
                    if left > 0.0 {
                        soon(left);
                    } else if let Some((link, _)) = cards.wait.take() {
                        let rect = link.rect;
                        let what = self.look_at(&link);
                        self.cards.open = what.map(|what| Card {
                            link,
                            what,
                            size: None,
                            rect,
                            since: now,
                            seen: now,
                        });
                    }
                }
            }
        } else {
            cards.wait = None;
        }

        let Some(mut card) = self.cards.open.take() else { return };
        if inside {
            card.seen = now;
        }
        let left = card.seen + STAY - now;
        if left <= 0.0 {
            self.cards.closed = now;
            return;
        }
        soon(left);
        let mut out = Output::default();
        if self.draw_card(ctx, &mut card, &mut out) {
            let pane = card.link.pane;
            if let Some(asked) = out.asked {
                return self.pick_due(&asked);
            }
            if out.actions.is_empty() {
                self.cards.open = Some(card);
            }
            self.change_inside(out.texts);
            for a in out.actions {
                self.focus = pane.min(self.panes.len() - 1);
                self.act(a, ctx);
            }
        }
    }

    /// Returns false when there is nothing to show any more.
    fn draw_card(&mut self, ctx: &Context, card: &mut Card, out: &mut Output) -> bool {
        let ticking = self.ticking();
        let Some(vault) = &self.vault else { return false };
        if let What::Note(inner) = &mut card.what
            && !inner.refresh(vault, self.now)
        {
            return false;
        }
        let p = self.palette;
        let font = self.config.font_size * 0.94;
        let screen = ctx.content_rect().shrink(10.0);
        let link = card.link.rect;
        let (under, above) =
            (screen.bottom() - link.bottom() - GAP, link.top() - screen.top() - GAP);
        let size = card.size.unwrap_or(vec2(WIDTH, 0.0));
        let below = under >= size.y.min(HEIGHT) || under >= above;
        let beside = card.link.beside;
        let room = if beside { HEIGHT } else { HEIGHT.min(if below { under } else { above }) };
        let room = room.min(screen.height()).max(HEAD + 20.0);
        let y = match () {
            // An area can only become as large as the screen lets it be at first.
            _ if card.size.is_none() => screen.top(),
            _ if beside => (link.top() - 12.0).min(screen.bottom() - size.y).max(screen.top()),
            _ if below => link.bottom() + GAP,
            _ => link.top() - GAP - size.y,
        };
        let x = if beside { link.right() + GAP } else { link.left() - PAD };
        let x = x.min(screen.right() - size.x).max(screen.left());
        let width = WIDTH.min(screen.width());
        // It is invisible for as long as nobody knows how high it is.
        let t = card.size.map_or(0.0, |_| ((self.now - card.since) / 0.1).clamp(0.0, 1.0));
        if t < 1.0 {
            ctx.request_repaint();
        }
        let area = Area::new(Id::unique("card")).order(Order::Foreground).fade_in(false);
        let area = area.fixed_pos(pos2(x, y).round()).constrain(false).show(ctx, |ui| {
            ui.set_opacity(t as f32);
            let frame = Frame::popup(ui.style()).corner_radius(12).inner_margin(0);
            frame.show(ui, |ui| match &mut card.what {
                What::Note(inner) => {
                    ui.set_width(width);
                    let path = inner.path.clone();
                    // The name of the note one is reading would say nothing new.
                    let top = if path == card.link.from { 10.0 } else { HEAD };
                    if top < HEAD {
                        ui.add_space(top);
                    } else if head(ui, &p, &path, inner.lost(), width) {
                        let new_tab = ui.input(|i| i.modifiers.command);
                        let dest = vault.rooted(card.link.dest.clone(), &card.link.from);
                        out.actions.push(Action::Open { dest, new_tab });
                    }
                    let scroll = ScrollArea::vertical().id_salt(inner.view.id);
                    scroll.max_height(room - top).show(ui, |ui| {
                        let mut env = Env {
                            vault,
                            images: &mut self.images,
                            palette: &p,
                            size: font,
                            line_width: width,
                            note: &path,
                            look: Look::Read,
                            revision: vault.names,
                            notes: self.revision,
                            depth: 0,
                            ticking,
                            spelling: None,
                        };
                        let at = ui.cursor().min;
                        let area = Rect::from_min_size(
                            pos2(at.x + PAD, at.y),
                            vec2(width - PAD * 2.0, 0.0),
                        );
                        let clip = ui.clip_rect();
                        let height = inner.show(ui, area, clip, &mut env, out);
                        let all = Rect::from_min_size(at, vec2(width, height + PAD));
                        ui.advance_cursor_after_rect(all);
                    });
                }
                What::Picture(path, size, name) => {
                    let full = *size / ui.pixels_per_point();
                    let fit = ((width - 16.0) / full.x).min((room - 50.0) / full.y).min(1.0);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let shown = (full * fit).max(vec2(40.0, 20.0));
                        let (rect, _) = ui.allocate_exact_size(shown, Sense::hover());
                        self.images.paint(ui, path, rect, rect.width(), &p);
                        ui.add_space(8.0 - ui.spacing().item_spacing.x);
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        let mut text = job(name, 12.0, 450.0, p.faint);
                        text.wrap = TextWrapping::truncate_at_width((full.x * fit - 8.0).max(60.0));
                        ui.add(egui::Label::new(text).selectable(false));
                    });
                    ui.add_space(6.0);
                }
                What::Words { glyph, text, detail } => {
                    let around = egui::Margin::symmetric(12, 8);
                    Frame::new().inner_margin(around).show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let glyph = egui::RichText::new(*glyph).font(theme::icons(15.0));
                            ui.add(egui::Label::new(glyph.color(p.accent)).selectable(false));
                            let mut text = job(text, 13.0, 500.0, p.text);
                            text.wrap.max_width = width - 60.0;
                            text.wrap.break_anywhere = true;
                            text.wrap.max_rows = 4;
                            ui.add(egui::Label::new(text).selectable(false));
                            if !detail.is_empty() {
                                let detail = job(detail, 12.5, 400.0, p.faint);
                                ui.add(egui::Label::new(detail).selectable(false));
                            }
                        });
                    });
                }
            });
        });
        let rect = area.response.rect;
        if card.size != Some(rect.size()) {
            card.size = Some(rect.size());
            ctx.request_repaint();
        }
        card.rect = rect;
        true
    }
}

/// The name of the note in a card and its folder. Returns whether it was clicked.
fn head(ui: &mut Ui, p: &theme::Palette, path: &Path, lost: bool, width: f32) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(width, HEAD), Sense::click());
    let layout = |text: &str, size, weight, color, room: f32| {
        let mut job = job(text, size, weight, color);
        job.wrap = TextWrapping::truncate_at_width(room.max(1.0));
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let color = if r.hovered() { p.accent } else { p.text };
    let folder = path.parent().map(|d| crate::vault::slashed(d).into_owned()).unwrap_or_default();
    let folder = if lost { "This part does not exist".to_owned() } else { folder };
    let folder = layout(&folder, 11.5, 400.0, p.faint, width * 0.4);
    let title = stem(path);
    let room = width - PAD * 2.0 - folder.size().x - 12.0;
    let galley = layout(&title, 14.0, 650.0, color, room);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &title));
    let y = rect.center().y + 2.0;
    let at = pos2(rect.left() + PAD, y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    let at = pos2(rect.right() - PAD - folder.size().x, y - folder.size().y / 2.0);
    ui.painter().galley(at, folder, p.faint);
    r.clicked()
}
