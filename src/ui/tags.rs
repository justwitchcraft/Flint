//! The tags of all notes as a tree, and new names for them.

use super::files::{Naming, name_field, natural};
use super::job;
use super::menu::entry;
use crate::app::{App, Side};
use crate::common::many;
use crate::common::mix;
use crate::md;
use crate::moves::Text;
use crate::theme;
use crate::ui::bookmarks::Bookmark;
use crate::vault::{Note, Vault};
use crate::workspace::{Page, To};
use eframe::egui::{
    self, Align2, Button, FontId, Id, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    containers::menu::MenuButton, pos2, text::TextWrapping, vec2,
};
use egui_phosphor::regular as icon;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

const ROW: f32 = 27.0;
const INDENT: f32 = 14.0;

/// One line of the tree.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// All of it, such as `garden/soil`.
    tag: String,
    depth: usize,
    /// How many notes have it, or a tag below it.
    notes: usize,
    /// There are tags below it.
    parent: bool,
}

/// A new name that is being typed.
struct Rename {
    tag: String,
    text: String,
    fresh: bool,
}

/// The tags in the left panel.
#[derive(Default)]
pub struct Tags {
    /// Those with something below them that is shown, in small letters.
    pub open: HashSet<String>,
    /// The ones in most notes come first.
    pub by_notes: bool,
    rows: Vec<Row>,
    key: u64,
    rename: Option<Rename>,
    /// Brings this one into view.
    follow: Option<String>,
}

/// A tag with everything below it.
#[derive(Default)]
struct Branch {
    name: String,
    notes: usize,
    below: BTreeMap<String, Branch>,
}

impl Branch {
    /// Lists what is below, and what is below that if it is open.
    fn list(&self, open: &HashSet<String>, by_notes: bool, above: &str, out: &mut Vec<Row>) {
        let mut all: Vec<&Branch> = self.below.values().collect();
        all.sort_by_cached_key(|b| (by_notes.then_some(Reverse(b.notes)), natural(&b.name)));
        for b in all {
            let tag = format!("{above}{}", b.name);
            let (depth, parent) = (above.matches('/').count(), !b.below.is_empty());
            let shown = open.contains(&tag.to_lowercase());
            let next = format!("{tag}/");
            out.push(Row { tag, depth, notes: b.notes, parent });
            if shown {
                b.list(open, by_notes, &next, out);
            }
        }
    }
}

/// The visible part of the tree.
fn rows(vault: &Vault, open: &HashSet<String>, by_notes: bool) -> Vec<Row> {
    let mut root = Branch::default();
    for n in vault.notes.values() {
        let mut seen = HashSet::new();
        for tag in &n.info.tags {
            let (mut at, mut path) = (&mut root, String::new());
            for part in tag.split('/').filter(|p| !p.is_empty()) {
                let key = part.to_lowercase();
                path = path + &key + "/";
                at = at.below.entry(key).or_default();
                if at.name.is_empty() {
                    at.name = part.to_owned();
                }
                at.notes += usize::from(seen.insert(path.clone()));
            }
        }
    }
    let mut out = Vec::new();
    root.list(open, by_notes, "", &mut out);
    out
}

/// Everything above a tag: `a` and `a/b` for `a/b/c`.
fn above(tag: &str) -> impl Iterator<Item = String> {
    tag.match_indices('/').map(|(i, _)| tag[..i].to_lowercase())
}

/// The part of a tag that is the same as another one, or leads to what is below that.
fn begins(tag: &str, with: &str) -> Option<Range<usize>> {
    let mut parts = tag.split_inclusive('/');
    let mut end = 0;
    for want in with.split('/') {
        let part = parts.next()?;
        if part.trim_end_matches('/').to_lowercase() != want.to_lowercase() {
            return None;
        }
        end += part.len();
    }
    Some(0..tag[..end].trim_end_matches('/').len())
}

/// All notes with a tag, and their texts with another name for it and for those below it.
fn renamed(vault: &Vault, from: &str, to: &str) -> Vec<Text> {
    let change = |n: &Note| {
        if !n.info.tags.iter().any(|t| begins(t, from).is_some()) {
            return None;
        }
        let mut after = n.text.clone();
        for place in md::tag_names(&n.text).into_iter().rev() {
            if let Some(part) = begins(&n.text[place.clone()], from) {
                after.replace_range(place.start + part.start..place.start + part.end, to);
            }
        }
        let text = Text { path: n.path.clone(), before: n.text.clone(), after };
        (text.before != text.after).then_some(text)
    };
    vault.notes.values().filter_map(change).collect()
}

/// What was typed, the way it can be a tag. Something in it has to be more than a digit.
fn clean(name: &str) -> Option<String> {
    let fits = |c: &char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let part = |p: &str| -> String {
        let words: Vec<_> = p.split_whitespace().collect();
        words.join("-").chars().filter(fits).collect()
    };
    let parts: Vec<_> = name.split('/').map(part).filter(|p| !p.is_empty()).collect();
    Some(parts.join("/")).filter(|n| n.chars().any(|c| !c.is_ascii_digit()))
}

impl App {
    /// More about the tags, for the bar above them.
    pub(super) fn tags_menu(&mut self, ui: &mut Ui) {
        let glyph = RichText::new(icon::DOTS_THREE).font(theme::icons(17.0));
        let button = Button::new(glyph.color(self.palette.muted));
        let button = button.frame_when_inactive(false).min_size(vec2(28.0, 28.0));
        let menu = MenuButton::from_button(button).ui(ui, |ui| {
            for (by_notes, text) in [(false, "By name"), (true, "Most notes first")] {
                let on = self.tags.by_notes == by_notes;
                if entry(ui, if on { icon::CHECK } else { " " }, text, "").clicked() {
                    self.tags.by_notes = by_notes;
                    self.remember();
                }
            }
            ui.separator();
            if entry(ui, icon::ARROWS_OUT_LINE_VERTICAL, "Open all", "").clicked() {
                let tags = self.vault.as_ref().map(Vault::tags).unwrap_or_default();
                self.tags.open.extend(tags.keys().flat_map(|tag| above(tag)));
                self.remember();
            }
            if entry(ui, icon::ARROWS_IN_LINE_VERTICAL, "Close all", "").clicked() {
                self.tags.open.clear();
                self.remember();
            }
        });
        menu.0.on_hover_text("Tags");
    }

    /// Lets the name of a tag be changed where it is in the tree.
    pub(super) fn rename_tag_here(&mut self, tag: &str) {
        self.show_panel(super::dock::Edge::Left);
        self.side = Side::Tags;
        let lower = tag.to_lowercase();
        self.tags.open.extend(above(tag));
        self.tags.rename = Some(Rename { tag: lower.clone(), text: tag.to_owned(), fresh: true });
        self.tags.follow = Some(lower);
        self.focus_editor = false;
    }

    /// Gives a tag and everything below it another name, in all notes.
    pub(super) fn rename_tag(&mut self, from: &str, to: &str) {
        if from == to || !self.settle(false) {
            return;
        }
        let Some(v) = &self.vault else { return };
        let texts = renamed(v, from, to);
        // What was open stays open under the new name.
        let open = self.tags.open.drain().map(|t| match begins(&t, from) {
            Some(part) => to.to_lowercase() + &t[part.end..],
            None => t,
        });
        self.tags.open = open.chain(above(to)).collect();
        self.tags.follow = Some(to.to_lowercase());
        self.rewrite(texts, |n| format!("#{from} is #{to} in {} now", many(n, "note")));
    }

    pub(super) fn tag_tree(&mut self, ui: &mut Ui) {
        let Some(v) = &self.vault else { return };
        let t = &mut self.tags;
        let open = t.open.iter().fold(0, |h, tag| h ^ mix(tag));
        let key = mix((self.revision, &v.root, open, t.by_notes));
        if key != t.key {
            (t.rows, t.key) = (rows(v, &t.open, t.by_notes), key);
        }
        if t.rows.is_empty() {
            ui.label(RichText::new("No tags yet").color(self.palette.faint));
            return;
        }
        let rows = std::mem::take(&mut t.rows);
        let step = ROW + 1.0;
        let mut scroll = ScrollArea::vertical().auto_shrink(false);
        if let Some(at) = t.follow.take() {
            let height = ui.available_height();
            if let Some(i) = rows.iter().position(|r| r.tag.to_lowercase() == at) {
                let top = (i as f32 * step - height / 2.0).max(0.0);
                scroll = scroll.vertical_scroll_offset(top);
            }
        }
        ui.spacing_mut().item_spacing.y = 1.0;
        scroll.show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                let size = vec2(ui.available_width(), ROW);
                let (_, rect) = ui.allocate_space(size);
                self.tag_row(ui, row, rect);
            }
        });
        // Something may have changed the rows by now.
        if self.tags.rows.is_empty() && self.tags.key == key {
            self.tags.rows = rows;
        }
    }

    fn tag_row(&mut self, ui: &mut Ui, row: &Row, rect: Rect) {
        let p = self.palette;
        let lower = row.tag.to_lowercase();
        let left = rect.left() + 6.0 + row.depth as f32 * INDENT;
        if let Some(mut rename) = self.tags.rename.take_if(|r| r.tag == lower) {
            let field = Rect::from_min_max(pos2(left + 11.0, rect.top()), rect.max);
            let id = Id::unique("tag name");
            let done = name_field(ui, field, id, &mut rename.text, &mut rename.fresh);
            match (done, clean(&rename.text)) {
                (Naming::On, _) => self.tags.rename = Some(rename),
                (Naming::Enter | Naming::Away, Some(name)) => self.rename_tag(&row.tag, &name),
                _ => {}
            }
            return;
        }
        let r = ui.interact(rect, ui.scope_id().with(&lower), Sense::click());
        let name = row.tag.rsplit('/').next().unwrap_or_default();
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, false, &row.tag));
        let painter = ui.painter();
        if r.hovered() {
            painter.rect_filled(rect, 6, p.hover);
        }
        for k in 0..row.depth {
            let x = rect.left() + 13.0 + k as f32 * INDENT;
            painter.vline(x, rect.y_range().expand(0.5), Stroke::new(1.0, p.line));
        }
        let open = self.tags.open.contains(&lower);
        let glyph = match (row.parent, open) {
            (true, true) => icon::CARET_DOWN,
            (true, false) => icon::CARET_RIGHT,
            _ => icon::HASH,
        };
        let at = pos2(left + 7.0, rect.center().y);
        painter.text(at, Align2::CENTER_CENTER, glyph, theme::icons(12.0), p.faint);
        let end = pos2(rect.right() - 8.0, rect.center().y);
        let font = FontId::proportional(12.0);
        let count = painter.text(end, Align2::RIGHT_CENTER, row.notes, font, p.faint);
        let text = left + 17.0;
        let color = if r.hovered() { p.text } else { p.muted };
        let mut job = job(name, 13.5, if row.parent { 550.0 } else { 420.0 }, color);
        job.wrap = TextWrapping::truncate_at_width((count.left() - 6.0 - text).max(1.0));
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let at = pos2(text, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
        if r.clicked() {
            // The arrow only opens and closes what is below.
            let arrow = r.interact_pointer_pos().is_some_and(|at| at.x < text);
            if arrow && row.parent {
                if !self.tags.open.remove(&lower) {
                    self.tags.open.insert(lower);
                }
                self.remember();
            } else {
                self.search_for(format!("#{}", row.tag));
            }
            return;
        }
        r.context_menu(|ui| self.tag_menu(ui, &row.tag));
    }

    /// What can be done with a tag.
    pub(super) fn tag_menu(&mut self, ui: &mut Ui, tag: &str) {
        if entry(ui, icon::MAGNIFYING_GLASS, &format!("Find #{tag}"), "").clicked() {
            self.search_for(format!("#{tag}"));
        }
        if entry(ui, icon::GRAPH, "Show its notes in the graph", "").clicked() {
            self.graph.options.filter = format!("tag:{tag}");
            self.open(Page::Graph, To::NewTab);
        }
        self.bookmark_entry(ui, Bookmark::Search(format!("#{tag}")));
        if entry(ui, icon::COPY_SIMPLE, "Copy", "").clicked() {
            ui.copy_text(format!("#{tag}"));
        }
        if entry(ui, icon::TEXTBOX, "Rename in all notes", "").clicked() {
            self.rename_tag_here(tag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    fn list(v: &Vault, open: &[&str], by_notes: bool) -> Vec<String> {
        let open = open.iter().map(|t| (*t).to_owned()).collect();
        let line = |r: Row| format!("{}{} {}", "  ".repeat(r.depth), r.tag, r.notes);
        rows(v, &open, by_notes).into_iter().map(line).collect()
    }

    #[test]
    fn tags_are_a_tree() {
        let files = [
            ("a.md", "---\ntags: [Garden/soil, idea]\n---\n#garden/Soil #garden/plants/bean"),
            ("b.md", "#garden #idea #2024/01"),
            ("c.md", "#idea #zoo"),
        ];
        let (_d, v) = vault("tag-tree", &files);
        assert_eq!(list(&v, &[], false), ["2024 1", "Garden 2", "idea 3", "zoo 1"]);
        assert_eq!(list(&v, &[], true), ["idea 3", "Garden 2", "2024 1", "zoo 1"]);
        assert_eq!(
            list(&v, &["garden", "garden/plants"], false)[1..5],
            ["Garden 2", "  Garden/plants 1", "    Garden/plants/bean 1", "  Garden/soil 1"]
        );
    }

    #[test]
    fn a_new_name_reaches_every_place_and_everything_below() {
        let a = "---\ntags: [Garden, gardening, \"#garden/soil\"]\n---\n#GARDEN `#garden` #garden/soil [x](#garden) #gardens";
        let (_d, v) = vault("tag-names", &[("a.md", a), ("b.md", "garden #gardens")]);
        let texts = renamed(&v, "garden", "home/green");
        assert_eq!(texts.len(), 1);
        assert_eq!(
            texts[0].after,
            "---\ntags: [home/green, gardening, \"#home/green/soil\"]\n---\n#home/green `#garden` #home/green/soil [x](#garden) #gardens"
        );
        let texts = renamed(&v, "Garden/Soil", "earth");
        assert!(texts[0].after.contains("\"#earth\"") && texts[0].after.contains(" #earth ["));
        assert!(texts[0].after.contains("tags: [Garden,"));
    }

    #[test]
    fn names_can_be_tags() {
        assert_eq!(clean("#my  new tag!").as_deref(), Some("my-new-tag"));
        assert_eq!(clean("/a//b c / d").as_deref(), Some("a/b-c/d"));
        assert_eq!(clean("2024").as_deref(), None);
        assert_eq!(clean("  ").as_deref(), None);
        assert_eq!(
            clean("\u{17c}\u{f3}\u{142}w/2024").as_deref(),
            Some("\u{17c}\u{f3}\u{142}w/2024")
        );
    }
}
