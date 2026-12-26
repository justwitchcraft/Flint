//! What a right click in a note offers, and the bar above selected text.

use crate::app::App;
use crate::cmd::{Cmd, shortcut_text, shown};
use crate::edit::ops::{self, Mark};
use crate::edit::picture;
use crate::edit::table::{self, Shape};
use crate::edit::{
    Look,
    blocks::{Align, Role},
};
use crate::export::For;
use crate::md::Dest;
use crate::render::{Action, Sight};
use crate::system;
use crate::theme;
use crate::workspace::{File, Tab, To};
use eframe::egui::{
    Area, Button, Context, Frame, Id, Margin, Order, Rect, Response, RichText, Ui, ViewportCommand,
    containers::menu::{MenuButton, SubMenuButton},
    pos2, vec2,
};
use egui_phosphor::regular as icon;

fn roomy(ui: &mut Ui) {
    ui.set_min_width(210.0);
    ui.spacing_mut().button_padding = vec2(8.0, 5.0);
    ui.spacing_mut().item_spacing.y = 1.0;
}

/// A menu entry with a picture and, on the right, the keys that do the same.
pub(super) fn entry(ui: &mut Ui, glyph: &str, label: &str, keys: &str) -> Response {
    roomy(ui);
    let glyph = RichText::new(glyph).font(theme::icons(15.0));
    let r = ui.add(Button::new((glyph, label)).shortcut_text(keys));
    if r.clicked() {
        ui.close();
    }
    r
}

/// The menu of what other programs can do with a note.
pub(super) fn export_menu(ui: &mut Ui) -> Option<For> {
    let mut chosen = None;
    more(ui, icon::EXPORT, "Export", |ui| {
        for (what, glyph, label) in [
            (For::Page, icon::BROWSER, "Web page\u{2026}"),
            (For::Print, icon::PRINTER, "Print or save as PDF"),
            (For::Paste, icon::COPY, "Copy with formatting"),
        ] {
            if entry(ui, glyph, label, "").clicked() {
                chosen = Some(what);
            }
        }
    });
    chosen
}

/// A menu entry that leads to another menu.
fn more(ui: &mut Ui, glyph: &str, label: &str, add: impl FnOnce(&mut Ui)) {
    roomy(ui);
    let glyph = RichText::new(glyph).font(theme::icons(15.0));
    let arrow = RichText::new(icon::CARET_RIGHT).font(theme::icons(12.0));
    SubMenuButton::from_button(Button::new((glyph, label)).right_text(arrow)).ui(ui, add);
}

const MARKS: [(Cmd, Mark, &str, &str); 8] = [
    (Cmd::Bold, Mark::Bold, icon::TEXT_B, "Bold"),
    (Cmd::Italic, Mark::Italic, icon::TEXT_ITALIC, "Italic"),
    (Cmd::Strike, Mark::Strike, icon::TEXT_STRIKETHROUGH, "Strikethrough"),
    (Cmd::Highlight, Mark::Highlight, icon::HIGHLIGHTER, "Highlight"),
    (Cmd::Code, Mark::Code, icon::CODE, "Code"),
    (Cmd::Underline, Mark::Underline, icon::TEXT_UNDERLINE, "Underline"),
    (Cmd::Math, Mark::Math, icon::FUNCTION, "Math"),
    (Cmd::Comment, Mark::Comment, icon::EYE_SLASH, "Comment"),
];

const TURNS: [(Cmd, &str, &str); 8] = [
    (Cmd::Text, icon::TEXT_T, "Plain text"),
    (Cmd::Heading(1), icon::TEXT_H_ONE, "Heading 1"),
    (Cmd::Heading(2), icon::TEXT_H_TWO, "Heading 2"),
    (Cmd::Heading(3), icon::TEXT_H_THREE, "Heading 3"),
    (Cmd::Bullets, icon::LIST_BULLETS, "Bulleted list"),
    (Cmd::Numbers, icon::LIST_NUMBERS, "Numbered list"),
    (Cmd::Task, icon::CHECK_SQUARE, "Task"),
    (Cmd::Quote, icon::QUOTES, "Quote"),
];

impl App {
    /// One menu entry for a command.
    fn command(&mut self, ui: &mut Ui, cmd: Cmd, glyph: &str, label: &str) {
        if entry(ui, glyph, label, &shortcut_text(cmd)).clicked() {
            self.run(cmd, ui.ctx());
        }
    }

    pub(super) fn note_menu(&mut self, ui: &mut Ui) {
        let Some((tab, file)) = self.front() else { return };
        let read = tab.look == Look::Read;
        let (link, sight) = (tab.view.clicked.clone(), tab.view.sight.clone());
        let note = file.doc.note();
        let table = table::spot(&note, tab.view.head()).filter(|_| !read);
        let sels = tab.view.sels.clone();
        if let Some((pos, look)) = sight {
            return self.picture_menu(ui, pos, look, read);
        }
        if let Some(dest) = link {
            self.link_menu(ui, &dest);
            ui.separator();
        }
        if sels.len() == 1
            && let Some((at, word)) = self.doubtful()
        {
            self.typo_menu(ui, at, &word);
        }
        if !read && entry(ui, icon::SCISSORS, "Cut", &shown("Ctrl+X")).clicked() {
            let now = self.now;
            if let Some((tab, file)) = self.front() {
                let text = tab.view.take(&mut file.doc, now);
                file.touch();
                ui.copy_text(text);
            }
            self.focus_editor = true;
        }
        if entry(ui, icon::COPY, "Copy", &shown("Ctrl+C")).clicked()
            && let Some((_, file)) = self.front()
        {
            ui.copy_text(ops::copy(&file.doc.note(), &sels).0);
            self.focus_editor = true;
        }
        self.command(ui, Cmd::CopyFormatted, icon::COPY_SIMPLE, "Copy with formatting");
        if read {
            if entry(ui, icon::PENCIL_SIMPLE, "Write here", &shortcut_text(Cmd::Read)).clicked() {
                self.write();
            }
            return;
        }
        if entry(ui, icon::CLIPBOARD, "Paste", &shown("Ctrl+V")).clicked() {
            self.focus_editor = true;
            ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
        }
        self.command(ui, Cmd::PastePlain, icon::CLIPBOARD_TEXT, "Paste without formatting");
        ui.separator();
        more(ui, icon::TEXT_AA, "Format", |ui| {
            for (cmd, _, glyph, label) in MARKS {
                self.command(ui, cmd, glyph, label);
            }
        });
        more(ui, icon::SWAP, "Turn into", |ui| {
            for (cmd, glyph, label) in TURNS {
                self.command(ui, cmd, glyph, label);
            }
        });
        more(ui, icon::PLUS, "Insert", |ui| {
            for (cmd, glyph, label) in [
                (Cmd::Link, icon::LINK, "Link to a note"),
                (Cmd::Attach, icon::PAPERCLIP, "Picture or file"),
                (Cmd::Table, icon::TABLE, "Table"),
                (Cmd::CodeBlock, icon::CODE_BLOCK, "Code block"),
                (Cmd::Callout, icon::INFO, "Callout"),
                (Cmd::Divider, icon::MINUS, "Divider"),
                (Cmd::Template, icon::FILE_DASHED, "Template"),
                (Cmd::Property, icon::LIST_DASHES, "Property"),
            ] {
                self.command(ui, cmd, glyph, label);
            }
        });
        self.command(ui, Cmd::Extract, icon::FILE_PLUS, "Move to a new note");
        if let Some(spot) = table {
            ui.separator();
            self.table_menu(ui, spot);
        }
    }

    fn link_menu(&mut self, ui: &mut Ui, dest: &Dest) {
        let open = |new_tab| Action::Open { dest: dest.clone(), new_tab };
        match dest {
            Dest::Note { target, heading } => {
                if entry(ui, icon::ARROW_SQUARE_OUT, "Open link", "").clicked() {
                    self.act(open(false), ui.ctx());
                }
                if entry(ui, icon::TABS, "Open in new tab", "").clicked() {
                    self.act(open(true), ui.ctx());
                }
                if entry(ui, icon::COLUMNS, "Open to the side", "").clicked() {
                    self.follow(target, heading.clone(), To::Side);
                }
            }
            Dest::Tag(tag) => self.tag_menu(ui, tag),
            Dest::Day(_) => {
                if entry(ui, icon::CALENDAR_BLANK, "Open the note of that day", "").clicked() {
                    self.act(open(false), ui.ctx());
                }
            }
            Dest::Rule { .. } => {}
            Dest::Url(url) => {
                if entry(ui, icon::GLOBE, "Open in browser", "").clicked() {
                    self.act(open(false), ui.ctx());
                }
                if entry(ui, icon::COPY_SIMPLE, "Copy address", "").clicked() {
                    ui.copy_text(url.clone());
                }
            }
        }
    }

    fn picture_menu(&mut self, ui: &mut Ui, pos: usize, look: Action, read: bool) {
        let Action::Look { all, at } = &look else { return };
        let sight = &all[*at];
        if entry(ui, icon::ARROWS_OUT, "Open large", "").clicked() {
            return self.act(look, ui.ctx());
        }
        if entry(ui, icon::COPY_SIMPLE, "Copy picture", "").clicked() {
            self.copy_picture(ui.ctx(), sight);
        }
        if let Sight::Picture(path) = sight
            && entry(ui, icon::FOLDER_OPEN, "Show in its folder", "").clicked()
        {
            self.check("Could not open the folder", system::reveal(path));
        }
        if read {
            return;
        }
        ui.separator();
        let now = self.now;
        if entry(ui, icon::PENCIL_SIMPLE, "Edit", "").clicked()
            && let Some((tab, file)) = self.front()
        {
            let at = picture::within(&file.doc.note(), pos);
            tab.view.enter(&file.doc, at);
            self.focus_editor = true;
        }
        let resized = |(_, file): (&mut Tab, &mut File)| picture::is_resized(&file.doc.note(), pos);
        if self.front().is_some_and(resized)
            && entry(ui, icon::ARROW_COUNTER_CLOCKWISE, "Original size", "").clicked()
            && let Some((tab, file)) = self.front()
        {
            let edit = picture::resize(&file.doc.note(), pos, None);
            tab.view.quiet(&mut file.doc, now, edit);
            file.touch();
        }
        if matches!(sight, Sight::Picture(_))
            && entry(ui, icon::TRASH, "Remove from the note", "").clicked()
            && let Some((tab, file)) = self.front()
        {
            tab.view.edit(&mut file.doc, now, |n, _| picture::remove(n, pos));
            file.touch();
            self.focus_editor = true;
        }
    }

    fn table_menu(&mut self, ui: &mut Ui, spot: table::Spot) {
        let mut shape = None;
        let mut item = |ui: &mut Ui, on: bool, glyph: &str, label: &str, what: Shape| {
            ui.add_enabled_ui(on, |ui| {
                if entry(ui, glyph, label, "").clicked() {
                    shape = Some(what);
                }
            });
        };
        let (row, column) = (spot.row, spot.column);
        more(ui, icon::ROWS, "Row", |ui| {
            item(ui, row > 0, icon::ARROW_LINE_UP, "Insert above", Shape::RowAbove);
            item(ui, true, icon::ARROW_LINE_DOWN, "Insert below", Shape::RowBelow);
            item(ui, row > 1, icon::ARROW_UP, "Move up", Shape::RowUp);
            item(ui, row > 0 && row + 1 < spot.rows, icon::ARROW_DOWN, "Move down", Shape::RowDown);
            item(ui, row > 0, icon::TRASH, "Delete row", Shape::DeleteRow);
        });
        more(ui, icon::COLUMNS, "Column", |ui| {
            let last = column + 1 == spot.columns;
            item(ui, true, icon::ARROW_LINE_LEFT, "Insert left", Shape::ColumnLeft);
            item(ui, true, icon::ARROW_LINE_RIGHT, "Insert right", Shape::ColumnRight);
            item(ui, column > 0, icon::ARROW_LEFT, "Move left", Shape::MoveLeft);
            item(ui, !last, icon::ARROW_RIGHT, "Move right", Shape::MoveRight);
            ui.separator();
            for (glyph, label, align) in [
                (icon::TEXT_ALIGN_LEFT, "Align left", Align::Left),
                (icon::TEXT_ALIGN_CENTER, "Align center", Align::Center),
                (icon::TEXT_ALIGN_RIGHT, "Align right", Align::Right),
            ] {
                item(ui, true, glyph, label, Shape::Align(align));
            }
            ui.separator();
            let sorts = spot.rows > 2;
            let sort = |ascending| Shape::Sort { ascending };
            item(ui, sorts, icon::SORT_ASCENDING, "Sort ascending", sort(true));
            item(ui, sorts, icon::SORT_DESCENDING, "Sort descending", sort(false));
            item(ui, spot.columns > 1, icon::TRASH, "Delete column", Shape::DeleteColumn);
        });
        if let Some(shape) = shape {
            self.reshape(shape);
        }
    }

    /// Buttons for selected text, above it if there is room.
    pub(super) fn format_bar(&mut self, ctx: &Context, page: Rect, selection: Rect) {
        let Some((tab, file)) = self.front() else { return };
        let line = |pos| file.doc.model().lines[file.doc.model().line_of(pos)];
        let plain = |r| !matches!(r, Role::Property | Role::Front | Role::Comment);
        let fits = tab.look != Look::Read
            && tab.view.settled()
            && tab.view.sels.iter().any(|s| !s.is_empty())
            && tab.view.sels.iter().all(|s| {
                let l = line(s.head);
                !l.verbatim() && plain(l.role)
            });
        if !fits {
            tab.view.guard = None;
            return;
        }
        let on = MARKS.map(|m| ops::has(&file.doc.note(), &tab.view.sels, m.1));
        let id = tab.view.id;
        let above = selection.top() - 46.0 > page.top();
        let y = if above { selection.top() - 44.0 } else { selection.bottom() + 8.0 };
        let mut pressed = None;
        let r = Area::new(Id::unique(("format", id)))
            .order(Order::Foreground)
            .fixed_pos(pos2(selection.left() - 8.0, y))
            .constrain_to(page.shrink(6.0))
            .show(ctx, |ui| {
                let frame = Frame::popup(ui.style()).corner_radius(10);
                frame.inner_margin(Margin::same(4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        for ((cmd, _, glyph, label), on) in MARKS.into_iter().zip(on).take(5) {
                            let keys = shortcut_text(cmd);
                            let tip = format!("{label} ({keys})");
                            if self.icon_button(ui, glyph, &tip, on).clicked() {
                                pressed = Some(cmd);
                            }
                        }
                        let tip = format!("Link to a note ({})", shortcut_text(Cmd::Link));
                        if self.icon_button(ui, icon::LINK, &tip, false).clicked() {
                            pressed = Some(Cmd::Link);
                        }
                        let turn = RichText::new(icon::TEXT_AA).font(theme::icons(17.0));
                        let turn = Button::new(turn).frame_when_inactive(false);
                        MenuButton::from_button(turn.min_size(vec2(28.0, 28.0)))
                            .ui(ui, |ui| {
                                for (cmd, glyph, label) in TURNS {
                                    if entry(ui, glyph, label, &shortcut_text(cmd)).clicked() {
                                        pressed = Some(cmd);
                                    }
                                }
                            })
                            .0
                            .on_hover_text("Turn into");
                    });
                });
            });
        if let Some(cmd) = pressed {
            self.run(cmd, ctx);
        }
        if let Some((tab, _)) = self.front() {
            tab.view.guard = Some(r.response.rect);
            if pressed.is_some_and(|c| c != Cmd::Link) {
                // Stay ready for the next button.
                tab.view.settle_selection();
            }
        }
    }
}
