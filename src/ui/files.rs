//! The file tree.

use super::menu::{entry, export_menu};
use super::{Drag, bookmarks::Bookmark};
use crate::app::{App, Overlay};
use crate::cmd::{Cmd, shortcut_text};
use crate::common::mix;
use crate::find::fold;
use crate::names::clean_name;
use crate::pdf::is_pdf;
use crate::theme;
use crate::vault::{self, Vault};
use crate::workspace::To;
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, DragAndDrop, EventFilter, FontId, Id, Key, Margin,
    Modifiers, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    containers::menu::MenuButton, pos2, vec2,
};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const ROW: f32 = 27.0;
const STEP: f32 = ROW + 1.0;
const INDENT: f32 = 14.0;
/// Seconds after which a folder opens when something is held over it.
const SPRING: f64 = 0.7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Name,
    NameBack,
    Changed,
    ChangedBack,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Folder,
    Note,
    File,
}

#[derive(Debug, PartialEq)]
struct Row {
    path: PathBuf,
    depth: usize,
    kind: Kind,
}

/// A new name that is being typed.
struct Rename {
    path: PathBuf,
    text: String,
    /// The field was just added and has no focus yet.
    fresh: bool,
}

#[derive(Default)]
pub struct Tree {
    pub order: Order,
    /// Leaves out files that are not notes.
    pub notes_only: bool,
    rows: Vec<Row>,
    /// Hash of what the rows were made from.
    key: u64,
    /// The entry that keys act on.
    at: Option<PathBuf>,
    /// Brings that entry into view.
    follow: bool,
    /// The keys should act on the tree.
    pub focus: bool,
    /// The note that was in front in the last frame.
    front: Option<PathBuf>,
    rename: Option<Rename>,
    /// A closed folder with something dragged over it, and since when.
    over: Option<(PathBuf, f64)>,
}

pub(super) fn id() -> Id {
    Id::unique("file tree")
}

/// A name in the order people expect: accents and case hardly matter, and 2 comes before 10.
pub(super) fn natural(name: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let name = fold(name);
    let mut rest = name.as_str();
    while !rest.is_empty() {
        let digit = |c: char| c.is_ascii_digit();
        let start = rest.find(digit).unwrap_or(rest.len());
        let end = rest[start..].find(|c| !digit(c)).map_or(rest.len(), |i| start + i);
        out.push((rest[..start].to_owned(), rest[start..end].parse().unwrap_or(u64::MAX)));
        rest = &rest[end..];
    }
    out
}

/// The visible part of the tree, folders first.
fn rows(v: &Vault, open: &HashSet<PathBuf>, order: Order, notes_only: bool) -> Vec<Row> {
    let top = Path::new("");
    let mut inside: HashMap<&Path, Vec<(Kind, &PathBuf)>> = HashMap::new();
    let folders = v.folders.iter().map(|p| (Kind::Folder, p));
    let files = v.files.iter().filter(|_| !notes_only).map(|p| (Kind::File, p));
    for (kind, path) in folders.chain(v.notes.keys().map(|p| (Kind::Note, p))).chain(files) {
        let dir = path.parent().unwrap_or(top);
        if dir == top || open.contains(dir) {
            inside.entry(dir).or_default().push((kind, path));
        }
    }
    for list in inside.values_mut() {
        list.sort_by_cached_key(|(_, p)| (natural(&vault::stem(p)), (*p).clone()));
        let changed = |p: &PathBuf| v.notes.get(p).and_then(|n| n.modified);
        match order {
            Order::Name => {}
            Order::NameBack => list.reverse(),
            Order::Changed => list.sort_by_key(|(_, p)| Reverse(changed(p))),
            Order::ChangedBack => list.sort_by_key(|(_, p)| (changed(p).is_none(), changed(p))),
        }
        if !matches!(order, Order::Name | Order::NameBack) {
            // Folders have no date of their own.
            let (mut dirs, rest): (Vec<_>, Vec<_>) =
                list.drain(..).partition(|(k, _)| *k == Kind::Folder);
            dirs.sort_by_cached_key(|(_, p)| natural(&vault::name(p)));
            list.extend(dirs.into_iter().chain(rest));
        }
        list.sort_by_key(|(k, _)| *k != Kind::Folder);
    }
    let mut out = Vec::new();
    let mut todo: Vec<(Kind, &PathBuf, usize)> = Vec::new();
    let mut add = |todo: &mut Vec<_>, dir: &Path, depth| {
        let list = inside.remove(dir).unwrap_or_default();
        todo.extend(list.into_iter().rev().map(|(kind, path)| (kind, path, depth)));
    };
    add(&mut todo, top, 0);
    while let Some((kind, path, depth)) = todo.pop() {
        out.push(Row { path: path.clone(), depth, kind });
        if kind == Kind::Folder {
            add(&mut todo, path, depth + 1);
        }
    }
    out
}

/// Whether a new name is still being typed.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Naming {
    On,
    Enter,
    Escape,
    /// Something else was clicked, which accepts the name too.
    Away,
}

/// A field for a new name, in place of an entry in a list.
pub(super) fn name_field(
    ui: &mut Ui,
    rect: Rect,
    field: Id,
    text: &mut String,
    fresh: &mut bool,
) -> Naming {
    // Escape takes the focus away before this is reached.
    let press = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let (enter, escape) = (press(Key::Enter), press(Key::Escape));
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    let edit = TextEdit::singleline(text)
        .id(field)
        .font(FontId::proportional(13.5))
        .margin(Margin::symmetric(5, 4))
        .desired_width(rect.width() - 10.0);
    let r = child.add(edit);
    if *fresh {
        r.request_focus();
        super::find::select_all(ui, field, text);
        // It takes a frame until the focus is there.
        *fresh = !r.has_focus();
        ui.ctx().request_repaint();
        return Naming::On;
    }
    match (enter, escape) {
        (true, _) => Naming::Enter,
        (_, true) => Naming::Escape,
        _ if r.lost_focus() || !r.has_focus() => Naming::Away,
        _ => Naming::On,
    }
}

fn label(path: &Path, kind: Kind) -> String {
    if kind == Kind::Folder { vault::name(path) } else { vault::stem(path) }
}

impl App {
    /// More about the tree, for the bar above it.
    pub(super) fn tree_menu(&mut self, ui: &mut Ui) {
        let glyph = egui::RichText::new(icon::DOTS_THREE).font(theme::icons(17.0));
        let button = egui::Button::new(glyph.color(self.palette.muted));
        let button = button.frame_when_inactive(false).min_size(vec2(28.0, 28.0));
        let menu = MenuButton::from_button(button).ui(ui, |ui| {
            if entry(ui, icon::FOLDER_PLUS, "New folder", "").clicked() {
                self.add_folder(Path::new(""));
            }
            ui.separator();
            for (order, text) in [
                (Order::Name, "By name"),
                (Order::NameBack, "By name, from Z to A"),
                (Order::Changed, "Last changed first"),
                (Order::ChangedBack, "Last changed at the end"),
            ] {
                let on = self.tree.order == order;
                if entry(ui, if on { icon::CHECK } else { " " }, text, "").clicked() {
                    self.tree.order = order;
                    self.remember();
                }
            }
            ui.separator();
            let glyph = if self.tree.notes_only { " " } else { icon::CHECK };
            if entry(ui, glyph, "Show other files", "").clicked() {
                self.tree.notes_only = !self.tree.notes_only;
                self.remember();
            }
            if entry(ui, icon::ARROWS_IN_LINE_VERTICAL, "Close all folders", "").clicked() {
                self.expanded.clear();
                self.remember();
            }
            ui.separator();
            if entry(ui, icon::TRASH, "Open the trash", "").clicked() {
                self.show(Overlay::Trash);
            }
        });
        menu.0.on_hover_text("Files");
    }

    /// Adds a folder and lets its name be typed.
    fn add_folder(&mut self, dir: &Path) {
        let Some(vault) = self.vault.as_mut() else { return };
        let mut names = (1..).map(|i| match i {
            1 => dir.join("New folder"),
            i => dir.join(format!("New folder {i}")),
        });
        let free = names.find(|p| !vault.abs(p).exists()).unwrap_or_default();
        let made = vault.create_folder(&free);
        self.revision += 1;
        if self.check("Could not create the folder", made).is_some() {
            self.expanded.insert(dir.to_owned());
            self.rename_in_tree(&free);
        }
    }

    /// Lets the name of an entry be changed where it is.
    pub fn rename_in_tree(&mut self, path: &Path) {
        let folder = self.vault.as_ref().is_some_and(|v| v.folders.iter().any(|f| f == path));
        let text = label(path, if folder { Kind::Folder } else { Kind::File });
        self.tree.rename = Some(Rename { path: path.to_owned(), text, fresh: true });
        self.tree.at = Some(path.to_owned());
        self.tree.follow = true;
    }

    /// Brings an entry into view, with the folders around it open.
    pub(super) fn show_in_tree(&mut self, path: &Path) {
        let around = path.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty());
        self.expanded.extend(around.map(Path::to_owned));
        self.tree.at = Some(path.to_owned());
        self.tree.follow = true;
        self.remember();
    }

    /// The entry that keys in the tree act on, if the tree has the focus.
    pub fn chosen_in_tree(&self, ctx: &egui::Context) -> Option<PathBuf> {
        ctx.memory(|m| m.has_focus(id())).then(|| self.tree.at.clone()).flatten()
    }

    /// Goes to the file tree, so that it can be used with the keyboard.
    pub fn enter_tree(&mut self) {
        self.show_panel(super::dock::Edge::Left);
        self.side = crate::app::Side::Files;
        let shown = self.tab().and_then(|t| t.page.path()).map(Path::to_owned);
        self.tree.at = shown.or(self.tree.at.take());
        self.tree.follow = true;
        self.focus_editor = false;
        self.tree.focus = true;
    }

    fn toggle_folder(&mut self, path: &Path) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        self.remember();
    }

    /// Opens an entry of the tree the way that fits it.
    fn open_entry(&mut self, row: &Row, to: To) {
        match row.kind {
            Kind::Folder => self.toggle_folder(&row.path),
            Kind::Note => _ = self.open_note(&row.path, to),
            Kind::File => self.open_file(&row.path, to),
        }
    }

    pub(super) fn files(&mut self, ui: &mut Ui) {
        let Some(v) = &self.vault else { return };
        let tree = &self.tree;
        // Sets have no order, so neither may their hash.
        let open = self.expanded.iter().fold(0, |h, p| h ^ mix(p));
        let dates =
            if matches!(tree.order, Order::Name | Order::NameBack) { 0 } else { self.revision };
        let key = mix((v.names, &v.root, open, tree.order, tree.notes_only, dates));
        if key != tree.key {
            let rows = rows(v, &self.expanded, tree.order, tree.notes_only);
            (self.tree.rows, self.tree.key) = (rows, key);
        }
        let current = self.tab().and_then(|t| t.page.path()).map(Path::to_owned);
        self.bookmarks(ui);
        if current != self.tree.front {
            // Notes that are opened elsewhere come into view here.
            self.tree.front = current.clone();
            if current.is_some() && self.tree.rename.is_none() {
                self.tree.at = current.clone();
                self.tree.follow = true;
            }
        }
        // Drawing may change anything, so the rows are not part of the state in the meantime.
        let rows = std::mem::take(&mut self.tree.rows);
        let area = ui.available_rect_before_wrap();
        ui.interact(area, id(), Sense::focusable_noninteractive());
        // Nothing below a dialog can have the focus, even in the frame after it was closed.
        if self.tree.focus && ui.memory(|m| m.allows_interaction(ui.layer_id())) {
            self.tree.focus = false;
            ui.memory_mut(|m| m.request_focus(id()));
        }
        let focused = ui.memory(|m| m.has_focus(id()));
        if focused {
            let keep = EventFilter {
                vertical_arrows: true,
                horizontal_arrows: true,
                escape: true,
                tab: false,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id(), keep));
            self.tree_keys(ui, &rows);
        }
        ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            let origin = ui.max_rect().min;
            let size = vec2(ui.available_width(), ROW);
            ui.set_height(rows.len() as f32 * STEP + 40.0);
            let place = |i: usize| Rect::from_min_size(origin + vec2(0.0, i as f32 * STEP), size);
            if std::mem::take(&mut self.tree.follow)
                && let Some(i) = rows.iter().position(|r| Some(&r.path) == self.tree.at.as_ref())
            {
                ui.scroll_to_rect(place(i).expand2(vec2(0.0, STEP)), None);
            }
            let first = (view.top() / STEP).max(0.0) as usize;
            let last = ((view.bottom() / STEP) as usize + 1).min(rows.len());
            for (i, row) in rows.iter().enumerate().take(last).skip(first) {
                let on = row.kind != Kind::Folder && current.as_ref() == Some(&row.path);
                let chosen = focused && self.tree.at.as_ref() == Some(&row.path);
                self.entry(ui, row, place(i), on, chosen);
            }
            self.drop_in_tree(ui, &rows, area, origin.y, place);
        });
        if self.tree.rows.is_empty() {
            self.tree.rows = rows;
        }
    }

    fn entry(&mut self, ui: &mut Ui, row: &Row, rect: Rect, on: bool, chosen: bool) {
        let p = self.palette;
        let path = &row.path;
        let folder = row.kind == Kind::Folder;
        let name = label(path, row.kind);
        let left = rect.left() + 6.0 + row.depth as f32 * INDENT;
        let text = left + 17.0;
        if self.tree.rename.as_ref().is_some_and(|r| r.path == *path) {
            let field = Rect::from_min_max(pos2(text - 6.0, rect.top()), rect.max);
            return self.rename_field(ui, field, folder);
        }
        let widget = ui.scope_id().with(path);
        let r = ui.interact(rect, widget, Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &name));
        let add = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(24.0, 24.0));
        let hover = r.hovered() || folder && ui.rect_contains_pointer(rect);
        let painter = ui.painter();
        if on || hover {
            let fill = if on { p.accent_soft } else { p.hover };
            painter.rect_filled(rect, CornerRadius::same(6), fill);
        }
        if chosen {
            let edge = Stroke::new(1.0, p.accent);
            painter.rect_stroke(rect, CornerRadius::same(6), edge, StrokeKind::Inside);
        }
        for k in 0..row.depth {
            let x = rect.left() + 13.0 + k as f32 * INDENT;
            painter.vline(x, rect.y_range().expand(0.5), Stroke::new(1.0, p.line));
        }
        if folder {
            let open = self.expanded.contains(path);
            let glyph = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            let at = pos2(left + 7.0, rect.center().y);
            painter.text(at, Align2::CENTER_CENTER, glyph, theme::icons(12.0), p.faint);
        }
        let mut right = rect.right() - 6.0;
        if row.kind == Kind::File {
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_uppercase();
            let at = pos2(rect.right() - 8.0, rect.center().y);
            let font = FontId::proportional(10.0);
            right = painter.text(at, Align2::RIGHT_CENTER, ext, font, p.faint).left() - 6.0;
        } else if folder && hover {
            right = add.left();
        }
        let color = if on || hover { p.text } else { p.muted };
        let mut job = super::job(&name, 13.5, if on || folder { 550.0 } else { 420.0 }, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - text).max(1.0));
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let short = galley.elided;
        let at = pos2(text, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
        let r = if short { r.on_hover_text(&name) } else { r };
        r.dnd_set_drag_payload(Drag::Path(path.clone()));
        if folder && hover {
            let plus = ui.interact(add, widget.with("add"), Sense::click());
            let label = format!("New note in {name}");
            plus.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            let color = if plus.hovered() { p.accent } else { p.muted };
            let font = theme::icons(14.0);
            ui.painter().text(add.center(), Align2::CENTER_CENTER, icon::PLUS, font, color);
            if plus.on_hover_text("New note here").clicked() {
                self.expanded.insert(path.clone());
                return self.new_note(path);
            }
        }
        if r.clicked() || r.middle_clicked() {
            self.tree.at = Some(path.clone());
            let new = r.middle_clicked() || ui.input(|i| i.modifiers.command);
            // Other programs take a while to start, so they need a second click.
            if row.kind != Kind::File || is_pdf(path) {
                self.open_entry(row, To::click(new));
            }
            if row.kind != Kind::Note {
                ui.memory_mut(|m| m.request_focus(id()));
            }
        } else if row.kind == Kind::File && r.double_clicked() && !is_pdf(path) {
            self.open_file(path, To::Reuse);
        }
        self.entry_menu(&r, row);
    }

    fn entry_menu(&mut self, r: &Response, row: &Row) {
        let path = &row.path;
        r.context_menu(|ui| {
            match row.kind {
                Kind::Folder => {
                    if entry(ui, icon::NOTE_PENCIL, "New note here", "").clicked() {
                        self.expanded.insert(path.clone());
                        self.new_note(path);
                    }
                    if entry(ui, icon::FOLDER_PLUS, "New folder here", "").clicked() {
                        self.add_folder(path);
                    }
                    if entry(ui, icon::MAGNIFYING_GLASS, "Search here", "").clicked() {
                        self.search_for(format!("path:\"{}/\" ", crate::vault::slashed(path)));
                        self.search.focus = true;
                    }
                }
                Kind::Note => {
                    if entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                        self.open_note(path, To::NewTab);
                    }
                    if entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                        self.open_note(path, To::Side);
                    }
                }
                Kind::File => {
                    if is_pdf(path) {
                        if entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                            self.open_file(path, To::NewTab);
                        }
                        if entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                            self.open_file(path, To::Side);
                        }
                    }
                    if entry(ui, icon::ARROW_SQUARE_OUT, "Open in another program", "").clicked() {
                        self.open_outside(path);
                    }
                }
            }
            ui.separator();
            let mark = match row.kind {
                Kind::Folder => Bookmark::Folder(path.clone()),
                _ => Bookmark::File(path.clone()),
            };
            self.bookmark_entry(ui, mark);
            if row.kind != Kind::Folder && entry(ui, icon::LINK, "Copy link", "").clicked() {
                let text = self.vault.as_ref().map(|v| v.mention(path));
                ui.copy_text(text.unwrap_or_default());
            }
            if row.kind == Kind::Note && entry(ui, icon::COPY, "Duplicate", "").clicked() {
                self.duplicate_note(path);
            }
            if row.kind == Kind::Note
                && entry(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Older versions", "").clicked()
            {
                self.show(Overlay::History(path.clone()));
            }
            if row.kind == Kind::Note
                && let Some(what) = export_menu(ui)
            {
                self.share(path, what, ui.ctx());
            }
            if entry(ui, icon::TEXTBOX, "Rename", &shortcut_text(Cmd::Rename)).clicked() {
                self.rename_in_tree(path);
            }
            if entry(ui, icon::FOLDER, "Move to\u{2026}", "").clicked() {
                self.show(Overlay::Move(path.clone()));
            }
            ui.separator();
            if entry(ui, icon::FOLDER_OPEN, "Show in file manager", "").clicked() {
                self.reveal(path);
            }
            if entry(ui, icon::TRASH, "Move to trash", "Del").clicked() {
                self.trash(path);
            }
        });
    }

    fn rename_field(&mut self, ui: &mut Ui, rect: Rect, folder: bool) {
        let Some(mut rename) = self.tree.rename.take() else { return };
        let field = Id::unique("tree name");
        let done = name_field(ui, rect, field, &mut rename.text, &mut rename.fresh);
        if done == Naming::On {
            self.tree.rename = Some(rename);
            return;
        }
        let name = clean_name(&rename.text);
        if done != Naming::Escape
            && !name.is_empty()
            && name != label(&rename.path, if folder { Kind::Folder } else { Kind::Note })
        {
            let to = rename.path.with_file_name(name);
            self.rename(&rename.path, &to.to_string_lossy());
            self.tree.at = None;
        }
        if done != Naming::Away {
            ui.memory_mut(|m| m.request_focus(id()));
        }
    }

    fn tree_keys(&mut self, ui: &Ui, rows: &[Row]) {
        let press = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        let plain = |k| press(Modifiers::NONE, k);
        if plain(Key::Escape) {
            self.focus_editor = true;
            return;
        }
        if press(Modifiers::COMMAND, Key::Z) {
            return self.undo_files();
        }
        let at = rows.iter().position(|r| Some(&r.path) == self.tree.at.as_ref());
        let Some(row) = rows.get(at.unwrap_or(0)) else { return };
        let i = at.unwrap_or(0);
        let last = rows.len() - 1;
        let open = row.kind == Kind::Folder && self.expanded.contains(&row.path);
        let mut go = None;
        for (key, to) in [
            (Key::ArrowDown, at.map_or(0, |i| (i + 1).min(last))),
            (Key::ArrowUp, i.saturating_sub(1)),
            (Key::Home, 0),
            (Key::End, last),
        ] {
            if plain(key) {
                go = Some(to);
            }
        }
        if plain(Key::ArrowRight) && row.kind == Kind::Folder {
            if open { go = Some((i + 1).min(last)) } else { self.toggle_folder(&row.path) }
        }
        if plain(Key::ArrowLeft) {
            if open {
                self.toggle_folder(&row.path);
            } else {
                go = rows[..i].iter().rposition(|r| Some(r.path.as_path()) == row.path.parent());
            }
        }
        if let Some(row) = go.and_then(|i| rows.get(i)) {
            self.tree.at = Some(row.path.clone());
            self.tree.follow = true;
        }
        if at.is_none() {
            return;
        }
        if press(Modifiers::COMMAND, Key::Enter) {
            self.open_entry(row, To::NewTab);
        } else if plain(Key::Enter) {
            self.open_entry(row, To::Here);
        } else if plain(Key::Delete) {
            // The choice goes on to what takes its place.
            let next = rows[i + 1..].iter().find(|r| !r.path.starts_with(&row.path));
            let next = next.or(i.checked_sub(1).map(|i| &rows[i]));
            self.tree.at = next.map(|r| r.path.clone());
            self.trash(&row.path);
            self.focus_editor = false;
            ui.memory_mut(|m| m.request_focus(id()));
        }
    }

    /// Moves what is dropped on a folder, or on something in it, into that folder.
    fn drop_in_tree(
        &mut self,
        ui: &Ui,
        rows: &[Row],
        area: Rect,
        top: f32,
        place: impl Fn(usize) -> Rect,
    ) {
        let drag = DragAndDrop::payload::<Drag>(ui.ctx());
        let pos = ui.ctx().pointer_interact_pos().filter(|p| area.contains(*p));
        let (Some(Drag::Path(from)), Some(pos)) = (drag.as_deref(), pos) else {
            self.tree.over = None;
            return;
        };
        let row = rows.get(((pos.y - top) / STEP).max(0.0) as usize);
        let dir = match row {
            Some(r) if r.kind == Kind::Folder => r.path.clone(),
            Some(r) => r.path.parent().unwrap_or(Path::new("")).to_owned(),
            None => PathBuf::new(),
        };
        let now = ui.input(|i| i.time);
        let closed = row.is_some_and(|r| r.kind == Kind::Folder && !self.expanded.contains(&dir));
        match &self.tree.over {
            Some((folder, since)) if closed && *folder == dir => {
                if now - since > SPRING {
                    self.expanded.insert(dir.clone());
                }
            }
            _ => self.tree.over = closed.then(|| (dir.clone(), now)),
        }
        if closed {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(SPRING / 4.0));
        }
        if from.parent() == Some(&dir) || dir.starts_with(from) {
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let edge = Stroke::new(1.5, self.palette.accent);
        let target = match rows.iter().position(|r| r.path == dir) {
            Some(i) => place(i),
            None => area.shrink(1.0),
        };
        ui.painter().rect_stroke(target, CornerRadius::same(6), edge, StrokeKind::Inside);
        if ui.input(|i| i.pointer.any_released()) {
            DragAndDrop::clear_payload(ui.ctx());
            self.relocate(from, &dir.join(vault::name(from)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::vault;

    fn list(v: &Vault, open: &[&str], order: Order, notes_only: bool) -> Vec<String> {
        let open = open.iter().map(PathBuf::from).collect();
        let rows = rows(v, &open, order, notes_only);
        rows.iter().map(|r| format!("{}{}", " ".repeat(r.depth), label(&r.path, r.kind))).collect()
    }

    #[test]
    fn rows_are_sorted_like_people_do() {
        let names = ["Note 10.md", "note 2.md", "\u{142}ata.md", "Zebra.md", "Lato.md", "pic.png"];
        let mut files: Vec<(&str, &str)> = names.iter().map(|n| (*n, "")).collect();
        files.extend([("Folder/In.md", ""), ("Folder/Deep/x.md", ""), ("a folder/y.md", "")]);
        let (_d, mut v) = vault("tree", &files);
        assert_eq!(
            list(&v, &["Folder", "gone"], Order::Name, false),
            [
                "a folder",
                "Folder",
                " Deep",
                " In",
                "\u{142}ata",
                "Lato",
                "note 2",
                "Note 10",
                "pic",
                "Zebra"
            ]
        );
        let back = list(&v, &[], Order::NameBack, true);
        assert_eq!(back[..3], ["Folder", "a folder", "Zebra"]);
        assert!(!back.contains(&"pic".to_owned()));
        // The date decides, but folders stay at the top.
        let day = std::time::Duration::from_secs(86400);
        let start = std::time::SystemTime::now();
        for (i, n) in names[..5].iter().enumerate() {
            let note = v.notes.get_mut(Path::new(n)).unwrap();
            note.modified = Some(start + day * i as u32);
        }
        let new = list(&v, &[], Order::Changed, false);
        assert_eq!(new[..4], ["a folder", "Folder", "Lato", "Zebra"]);
        assert_eq!(new.last().unwrap(), "pic");
        let old = list(&v, &[], Order::ChangedBack, false);
        assert_eq!((old[2].as_str(), old.last().unwrap().as_str()), ("Note 10", "pic"));
    }
}
