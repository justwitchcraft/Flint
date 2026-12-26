//! Bookmarks above the file tree: notes, headings, folders and searches.

use super::{Drag, menu::entry};
use crate::app::App;
use crate::edit::mix;
use crate::vault::{self, Vault, is_note, stem};
use crate::workspace::To;
use eframe::egui::{DragAndDrop, Rect, Response, ScrollArea, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const ROW: f32 = 27.0;
const STEP: f32 = ROW + 1.0;

#[derive(Clone, Debug, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bookmark {
    /// A note or another file.
    File(PathBuf),
    /// A heading of a note, or a block in it.
    Heading(PathBuf, String),
    Folder(PathBuf),
    Search(String),
}

impl Bookmark {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File(p) | Self::Heading(p, _) | Self::Folder(p) => Some(p),
            Self::Search(_) => None,
        }
    }

    pub fn path_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::File(p) | Self::Heading(p, _) | Self::Folder(p) => Some(p),
            Self::Search(_) => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Self::File(p) if is_note(p) => stem(p),
            Self::File(p) | Self::Folder(p) => vault::name(p),
            Self::Heading(p, h) => format!("{} \u{203a} {}", stem(p), h.trim_start_matches('^')),
            Self::Search(q) => q.trim().to_owned(),
        }
    }

    fn glyph(&self) -> &'static str {
        match self {
            Self::File(p) if is_note(p) => icon::BOOKMARK_SIMPLE,
            Self::File(_) => icon::PAPERCLIP,
            Self::Heading(..) => icon::HASH,
            Self::Folder(_) => icon::FOLDER_SIMPLE,
            Self::Search(_) => icon::MAGNIFYING_GLASS,
        }
    }

    /// Whether what it leads to is there.
    fn works(&self, v: &Vault) -> bool {
        match self {
            Self::File(p) | Self::Heading(p, _) => v.notes.contains_key(p) || v.files.contains(p),
            Self::Folder(p) => v.folders.contains(p),
            Self::Search(q) => !q.trim().is_empty(),
        }
    }
}

/// The bookmarks that are shown. Things that are gone may come back, so theirs are only hidden.
#[derive(Default)]
pub struct Shown {
    key: u64,
    list: Vec<usize>,
}

enum Click {
    Open(usize, To),
    Show(usize),
    Remove(usize),
}

impl App {
    pub fn bookmarked(&self, b: &Bookmark) -> bool {
        self.bookmarks.contains(b)
    }

    /// Adds a bookmark, or removes the one that is there.
    pub fn bookmark(&mut self, b: Bookmark) {
        match self.bookmarks.iter().position(|x| *x == b) {
            Some(i) => _ = self.bookmarks.remove(i),
            None => self.bookmarks.push(b),
        }
        self.remember();
    }

    /// The entry of a menu that adds or removes a bookmark.
    pub(super) fn bookmark_entry(&mut self, ui: &mut Ui, b: Bookmark) {
        let on = self.bookmarked(&b);
        let name = if on { "Remove bookmark" } else { "Bookmark" };
        let glyph = if on { icon::BOOKMARK_SIMPLE } else { icon::BOOKMARK };
        if entry(ui, glyph, name, "").clicked() {
            self.bookmark(b);
        }
    }

    pub(super) fn bookmarks(&mut self, ui: &mut Ui) {
        let Some(v) = &self.vault else { return };
        let key = mix((v.names, &v.root, &self.bookmarks));
        if self.shown_bookmarks.key != key {
            let list = (0..self.bookmarks.len()).filter(|i| self.bookmarks[*i].works(v)).collect();
            self.shown_bookmarks = Shown { key, list };
        }
        let list = self.shown_bookmarks.list.clone();
        if list.is_empty() {
            return;
        }
        let current = self.current().map(Path::to_owned);
        let mut click = None;
        let room = (ui.available_height() * 0.4).max(STEP * 3.0);
        let area = ScrollArea::vertical().id_salt("bookmarks").max_height(room);
        let shown = area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for i in &list {
                let b = &self.bookmarks[*i];
                let on = matches!(b, Bookmark::File(p) if Some(p) == current.as_ref());
                ui.push_id(("bookmark", i), |ui| {
                    // The names begin where those in the tree do.
                    let r = self.row(ui, b.glyph(), &b.name(), -6.0, on);
                    click = self.bookmark_row(&r, *i).or(click.take());
                });
            }
            ui.min_rect()
        });
        self.drop_on_bookmarks(ui, shown.inner, &list);
        ui.add_space(10.0);
        match click {
            Some(Click::Open(i, to)) => self.open_bookmark(i, to),
            Some(Click::Show(i)) => {
                if let Some(path) = self.bookmarks[i].path().map(Path::to_owned) {
                    self.show_in_tree(&path);
                }
            }
            Some(Click::Remove(i)) => {
                self.bookmarks.remove(i);
                self.remember();
            }
            None => {}
        }
    }

    fn bookmark_row(&self, r: &Response, i: usize) -> Option<Click> {
        let b = &self.bookmarks[i];
        let file = match b {
            Bookmark::File(p) => Some(p.clone()),
            _ => None,
        };
        r.dnd_set_drag_payload(Drag::Bookmark(i, file));
        let mut click = None;
        r.context_menu(|ui| {
            let note = matches!(b, Bookmark::File(p) | Bookmark::Heading(p, _) if is_note(p));
            if note && entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                click = Some(Click::Open(i, To::NewTab));
            }
            if note && entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                click = Some(Click::Open(i, To::Side));
            }
            if b.path().is_some() && entry(ui, icon::TREE_VIEW, "Show in the tree", "").clicked() {
                click = Some(Click::Show(i));
            }
            if b.path().is_some() {
                ui.separator();
            }
            if entry(ui, icon::BOOKMARK_SIMPLE, "Remove bookmark", "").clicked() {
                click = Some(Click::Remove(i));
            }
        });
        if r.clicked() || r.middle_clicked() {
            let new = r.middle_clicked() || r.ctx.input(|i| i.modifiers.command);
            click = Some(Click::Open(i, To::click(new)));
        }
        click
    }

    fn open_bookmark(&mut self, i: usize, to: To) {
        match self.bookmarks[i].clone() {
            Bookmark::File(p) if is_note(&p) => _ = self.open_note(&p, to),
            Bookmark::File(p) => self.open_file(&p),
            Bookmark::Heading(p, heading) => {
                if self.open_note(&p, to) {
                    self.jump_to_heading(&heading);
                }
            }
            Bookmark::Folder(p) => {
                self.expanded.insert(p.clone());
                self.show_in_tree(&p);
            }
            Bookmark::Search(query) => self.search_for(query),
        }
    }

    /// Lets bookmarks change places, and entries of the tree become bookmarks.
    fn drop_on_bookmarks(&mut self, ui: &Ui, area: Rect, list: &[usize]) {
        let Some(drag) = DragAndDrop::payload::<Drag>(ui.ctx()) else { return };
        let pos = ui.ctx().pointer_interact_pos().filter(|p| area.expand(4.0).contains(*p));
        let Some(pos) = pos else { return };
        let new = match &*drag {
            Drag::Bookmark(i, _) => match self.bookmarks.get(*i) {
                Some(b) => b.clone(),
                None => return,
            },
            Drag::Path(p) => match self.vault.as_ref().is_some_and(|v| v.folders.contains(p)) {
                true => Bookmark::Folder(p.clone()),
                false => Bookmark::File(p.clone()),
            },
            Drag::Tab(..) => return,
        };
        let row = ((pos.y - area.top()) / STEP).round().clamp(0.0, list.len() as f32) as usize;
        let y = area.top() + row as f32 * STEP - 1.0;
        let mark =
            Rect::from_min_max(pos2(area.left() + 6.0, y - 1.0), pos2(area.right() - 6.0, y));
        ui.painter().rect_filled(mark.expand2(vec2(0.0, 0.5)), 1, self.palette.accent);
        if !ui.input(|i| i.pointer.any_released()) {
            return;
        }
        DragAndDrop::clear_payload(ui.ctx());
        let mut at = list.get(row).copied().unwrap_or(self.bookmarks.len());
        if let Some(old) = self.bookmarks.iter().position(|b| *b == new) {
            self.bookmarks.remove(old);
            at -= usize::from(old < at);
        }
        self.bookmarks.insert(at, new);
        self.remember();
    }
}
