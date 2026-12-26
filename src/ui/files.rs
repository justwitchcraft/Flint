//! The file tree.

use super::{Drag, menu::entry};
use crate::app::{App, Overlay};
use crate::vault::{self, Vault};
use crate::workspace::To;
use eframe::egui::{CornerRadius, ScrollArea, Sense, Stroke, StrokeKind, Ui, vec2};
use egui_phosphor::regular as icon;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Lists the visible part of the tree, folders first. The second part marks folders.
fn walk(dir: &Path, v: &Vault, open: &HashSet<PathBuf>, out: &mut Vec<(PathBuf, bool)>) {
    let by_name = |p: &PathBuf| p.to_string_lossy().to_lowercase();
    let here = |p: &&PathBuf| p.parent() == Some(dir);
    let mut dirs: Vec<_> = v.folders.iter().filter(here).cloned().collect();
    dirs.sort_by_key(by_name);
    for d in dirs {
        out.push((d.clone(), true));
        if open.contains(&d) {
            walk(&d, v, open, out);
        }
    }
    let mut files: Vec<_> = v.notes.keys().chain(&v.files).filter(here).cloned().collect();
    files.sort_by_key(by_name);
    out.extend(files.into_iter().map(|f| (f, false)));
}

impl App {
    pub(super) fn files(&mut self, ui: &mut Ui) {
        let Some(v) = &self.vault else { return };
        // Flatten the tree first, so drawing can freely change state.
        let mut rows: Vec<(PathBuf, bool)> = Vec::new();
        walk(Path::new(""), v, &self.expanded, &mut rows);

        let current = self.current().map(Path::to_owned);
        let mut moved: Option<(PathBuf, PathBuf)> = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (path, is_dir) in rows {
                let indent = (path.components().count() - 1) as f32 * 14.0;
                let note = !is_dir && vault::is_note(&path);
                let name = if note { vault::stem(&path) } else { vault::name(&path) };
                let glyph = match (is_dir, note) {
                    (true, _) if self.expanded.contains(&path) => icon::CARET_DOWN,
                    (true, _) => icon::CARET_RIGHT,
                    (_, true) => icon::FILE_TEXT,
                    _ => icon::PAPERCLIP,
                };
                let on = current.as_ref() == Some(&path);
                let r = self.row(ui, glyph, &name, indent, on);
                r.dnd_set_drag_payload(Drag::Path(path.clone()));
                if is_dir {
                    if r.clicked() && !self.expanded.remove(&path) {
                        self.expanded.insert(path.clone());
                    }
                    let over = r.dnd_hover_payload::<Drag>();
                    if over.is_some_and(|d| matches!(*d, Drag::Path(_))) {
                        let edge = Stroke::new(1.5, self.palette.accent);
                        let radius = CornerRadius::same(6);
                        ui.painter().rect_stroke(r.rect, radius, edge, StrokeKind::Inside);
                    }
                    if let Some(Drag::Path(from)) = r.dnd_release_payload::<Drag>().as_deref() {
                        moved = Some((from.clone(), path.clone()));
                    }
                    r.context_menu(|ui| {
                        if entry(ui, icon::NOTE_PENCIL, "New note here", "").clicked() {
                            self.expanded.insert(path.clone());
                            self.new_note(&path);
                        }
                        if entry(ui, icon::FOLDER_PLUS, "New folder here", "").clicked() {
                            self.show(Overlay::NewFolder(path.clone()));
                        }
                        ui.separator();
                        if entry(ui, icon::MAGNIFYING_GLASS, "Search here", "").clicked() {
                            self.search_for(format!("path:\"{}/\" ", path.display()));
                            self.search.focus = true;
                        }
                        self.place_menu(ui, &path);
                    });
                } else if note {
                    if r.clicked() {
                        let new_tab = ui.input(|i| i.modifiers.command);
                        self.open_note(&path, To::click(new_tab));
                    } else if r.middle_clicked() {
                        self.open_note(&path, To::NewTab);
                    }
                    r.context_menu(|ui| {
                        if entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                            self.open_note(&path, To::NewTab);
                        }
                        if entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                            self.open_note(&path, To::Side);
                        }
                        ui.separator();
                        if entry(ui, icon::LINK, "Copy link", "").clicked() {
                            let link = self.vault.as_ref().map(|v| v.link_to(&path));
                            ui.copy_text(format!("[[{}]]", link.unwrap_or_default()));
                        }
                        self.place_menu(ui, &path);
                    });
                } else {
                    let mut open = r.double_clicked();
                    r.context_menu(|ui| {
                        open |= entry(ui, icon::ARROW_SQUARE_OUT, "Open", "").clicked();
                        if entry(ui, icon::COPY, "Copy link", "").clicked() {
                            let text = self.vault.as_ref().map(|v| v.mention(&path));
                            ui.copy_text(text.unwrap_or_default());
                        }
                        self.place_menu(ui, &path);
                    });
                    if open {
                        self.follow(&path.to_string_lossy(), None, To::Here);
                    }
                }
            }
            // Dropping on the empty space below moves a note to the top level.
            let rest = ui.available_size().max(vec2(10.0, 40.0));
            let (_, r) = ui.allocate_exact_size(rest, Sense::hover());
            if let Some(Drag::Path(from)) = r.dnd_release_payload::<Drag>().as_deref() {
                moved = Some((from.clone(), PathBuf::new()));
            }
        });
        if let Some((from, dir)) = moved {
            self.relocate(&from, &dir.join(vault::name(&from)));
        }
    }

    /// What can be done with anything that has a place in the vault.
    fn place_menu(&mut self, ui: &mut Ui, path: &Path) {
        ui.separator();
        if entry(ui, icon::TEXTBOX, "Rename or move", "").clicked() {
            self.show(Overlay::Rename(path.to_owned()));
        }
        if entry(ui, icon::FOLDER_OPEN, "Show in file manager", "").clicked() {
            self.reveal(path);
        }
        if entry(ui, icon::TRASH, "Move to trash", "").clicked() {
            self.trash(path);
        }
    }
}
