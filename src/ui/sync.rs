//! Syncing in the window: setting it up, and what it has to say.

use super::job;
use super::settings::{Part, setting, switch};
use crate::app::{App, Offer, Overlay};
use crate::common::many;
use crate::moves::follow;
use crate::sync::{
    Link, News, PORT, Question, Reply, Server, State, Status, Syncing, explained, own_key,
    own_place, try_link,
};
use crate::theme;
use crate::vault::{Renamed, alone, stem};
use chrono::Utc;
use eframe::egui::{
    self, Align, Button, Context, Key, Label, Layout, Margin, RichText, Sense, TextEdit, Ui, pos2,
    vec2,
};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// What keeps the open folder the same on several devices.
#[derive(Default)]
pub struct Sharing {
    /// The folder this is about.
    root: Option<PathBuf>,
    pub syncing: Option<Syncing>,
    /// This computer as the server, or why it cannot be.
    server: Option<Result<Server, String>>,
    /// What was typed into the settings.
    address: String,
    key: String,
    /// Whether what was typed is right turns out in the background.
    trying: Option<mpsc::Receiver<Result<Link, String>>>,
    wrong: Option<String>,
    /// Somebody wants to say where the server is now, or that it has another key.
    moving: bool,
    /// The question that somebody was told about.
    told: Option<Question>,
    /// Notes from a server should go into the folder that is chosen next.
    pub wanted: bool,
}

/// What a state looks like, and in words.
fn picture(status: &Status) -> (&'static str, String) {
    let last = |s: &Status| match s.last.map(|l| l.elapsed().as_secs() / 60) {
        None => String::new(),
        Some(0) => "\nIn sync less than a minute ago".to_owned(),
        Some(m @ ..120) => format!("\nIn sync {} ago", many(m as usize, "minute")),
        Some(m) => format!("\nIn sync {} ago", many(m as usize / 60, "hour")),
    };
    match &status.state {
        State::Looking => (icon::CLOUD, "Comparing the folders".into()),
        State::Busy(n, all) => (icon::CLOUD_ARROW_UP, format!("{n} of {}", many(*all, "file"))),
        State::Done if status.ask.is_some() => {
            (icon::CLOUD_WARNING, "Waits for your decision".into())
        }
        State::Done if !status.problems.is_empty() => {
            let left = many(status.problems.len(), "file");
            (icon::CLOUD_WARNING, format!("In sync, except for {left}"))
        }
        State::Done => (icon::CLOUD_CHECK, "In sync".into()),
        State::Trouble(why) => (icon::CLOUD_SLASH, why.clone() + &last(status)),
        State::Elsewhere => {
            (icon::CLOUD_CHECK, "Another window of Flint keeps this folder in sync".into())
        }
    }
}

#[cfg(test)]
impl Sharing {
    pub fn server(&self) -> &Server {
        self.server.as_ref().unwrap().as_ref().unwrap()
    }
}

impl App {
    /// Follows the folder that is open, and takes over what syncing did.
    pub(crate) fn keep_synced(&mut self, ctx: &Context) {
        let mut renamed = alone();
        if !renamed.is_empty() {
            let before = renamed.len();
            self.follow_sync(&mut renamed, Path::new(""));
            let found = renamed.len() != before;
            drop(renamed);
            if found {
                self.rescan();
            }
        } else {
            drop(renamed);
        }
        let vault = self.vault.as_ref().filter(|v| !v.alone);
        let root = vault.map(|v| v.root.clone());
        if self.sharing.root != root {
            let wanted = self.sharing.wanted;
            self.leave_sync();
            self.sharing.root.clone_from(&root);
            if wanted {
                self.show_sync();
            }
            if let Some((root, state)) = root.zip(self.state_dir()) {
                if let Some(link) = Link::load(&state) {
                    self.start_sync(link, ctx);
                } else if self.config.served.contains(&root) {
                    self.start_server(false, ctx);
                }
            }
        }
        if let Some(tried) = self.sharing.trying.as_ref().and_then(|t| t.try_recv().ok()) {
            self.sharing.trying = None;
            match tried {
                Ok(link) => self.link_up(link, ctx),
                Err(why) => self.sharing.wrong = Some(why),
            }
        }
        let Some(sync) = &self.sharing.syncing else { return };
        let (news, status) = (sync.news(), sync.status());
        if let Some(news) = news {
            self.tell_news(news);
        }
        if self.sharing.told != status.ask {
            self.sharing.told = status.ask;
            let open = self.overlay == Some(Overlay::Settings) && self.settings.part == Part::Sync;
            if let Some(question) = status.ask.filter(|_| !open) {
                self.say(explained(&question));
                self.offer(Offer::Sync);
            }
        }
    }

    /// Takes over the names that syncing gave to files. Returns where one of them is now.
    pub(crate) fn follow_sync(&mut self, renamed: &mut Renamed, path: &Path) -> PathBuf {
        let mut path = path.to_owned();
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return path };
        let own = |r: &mut (PathBuf, PathBuf)| r.0.starts_with(&root);
        let all: Vec<_> = renamed.extract_if(.., own).collect();
        for (from, to) in all {
            if let (Ok(from), Ok(to)) = (from.strip_prefix(&root), to.strip_prefix(&root)) {
                self.moved(from, to);
                path = follow(&path, from, to);
            }
        }
        path
    }

    fn tell_news(&mut self, news: News) {
        if !news.trashed.is_empty() {
            let now = Utc::now();
            self.trashed.extend(news.trashed.into_iter().map(|(kept, path)| (kept, path, now)));
            self.remember();
        }
        if let Some((path, copy)) = news.doubled.last() {
            let name = stem(path);
            self.say(match news.doubled.len() {
                1 => format!("\"{name}\" was changed on two devices. Both versions stay"),
                n => format!("{} were changed on two devices. Both versions stay", many(n, "file")),
            });
            self.offer(Offer::File(copy.clone()));
        }
    }

    fn start_sync(&mut self, link: Link, ctx: &Context) {
        let (Some(vault), Some(state)) = (&self.vault, self.state_dir()) else { return };
        // Only one at a time can take care of a folder.
        self.sharing.syncing = None;
        let ctx = ctx.clone();
        let tell = move || ctx.request_repaint();
        let sync = Syncing::start(&vault.root, &state, link, self.config.history, tell);
        self.sharing.syncing = Some(sync);
    }

    fn start_server(&mut self, new_key: bool, ctx: &Context) {
        let (Some(vault), Some(state)) = (&self.vault, self.state_dir()) else { return };
        // The port is only free once the last one has ended.
        self.sharing.server = None;
        let ctx = ctx.clone();
        let (port, history) = (if cfg!(test) { 0 } else { PORT }, self.config.history);
        let server = own_key(&state, new_key).and_then(|key| {
            let tell = move |_: &str| ctx.request_repaint();
            Server::start(&vault.root, &state, history, key, port, tell)
        });
        self.sharing.server = Some(server.map_err(|e| e.to_string()));
    }

    /// Ends syncing of this folder. What was written last is still sent, in the background.
    fn leave_sync(&mut self) {
        if let Some(sync) = std::mem::take(&mut self.sharing).syncing {
            std::thread::spawn(move || sync.close(Duration::from_secs(20)));
        }
    }

    /// Checks what was typed by calling the server.
    fn try_server(&mut self, ctx: &Context) {
        let s = &mut self.sharing;
        s.wrong = None;
        // A server that only has another address still has the same key.
        let old = s.syncing.as_ref().filter(|_| s.key.trim().is_empty());
        let key = old.map_or_else(|| s.key.clone(), |sync| sync.link.key.to_string());
        match Link::new(&s.address, &key) {
            Err(why) => s.wrong = Some(why),
            Ok(link) => {
                let (tx, rx) = mpsc::channel();
                s.trying = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(try_link(&link).map(|()| link).map_err(|e| e.to_string()));
                    ctx.request_repaint();
                });
            }
        }
    }

    fn link_up(&mut self, link: Link, ctx: &Context) {
        // What was written a moment ago should take part.
        self.save_all();
        let saved = self.state_dir().map_or(Ok(()), |state| link.save(&state));
        if self.check("Could not remember the server", saved).is_some() {
            self.sharing.key.clear();
            self.sharing.moving = false;
            self.start_sync(link, ctx);
        }
    }

    fn disconnect(&mut self) {
        self.sharing.syncing = None;
        self.sharing.told = None;
        let forgotten = self.state_dir().map_or(Ok(()), |state| Link::forget(&state));
        if self.check("Could not forget the server", forgotten).is_some() {
            self.say("Disconnected. All notes stay here and on the server");
        }
    }

    /// Syncs now, or shows how to set it up.
    pub fn sync_now(&mut self) {
        match &self.sharing.syncing {
            Some(sync) if sync.status().ask.is_none() => {
                sync.now();
                self.say("Comparing with the server");
            }
            _ => self.show_sync(),
        }
    }

    pub fn show_sync(&mut self) {
        self.settings.part = Part::Sync;
        self.show(Overlay::Settings);
    }

    /// Shows how syncing goes, if it was set up.
    pub(super) fn cloud(&mut self, ui: &mut Ui) {
        let (glyph, tip) = match (&self.sharing.syncing, &self.sharing.server) {
            (Some(sync), _) => picture(&sync.status()),
            (_, Some(Ok(server))) => {
                let n = server.devices().len();
                (icon::CLOUD, format!("Offered to your other devices, {n} connected"))
            }
            (_, Some(Err(why))) => (icon::CLOUD_SLASH, why.clone()),
            _ => return,
        };
        let on = glyph == icon::CLOUD_WARNING;
        if self.icon_button(ui, glyph, &tip, on).clicked() {
            self.show_sync();
        }
    }

    pub(super) fn sync_part(&mut self, ui: &mut Ui) {
        if self.vault.as_ref().is_none_or(|v| v.alone) {
            self.about(ui, "Open a folder of notes first.");
        } else if self.sharing.syncing.is_some() {
            self.connected(ui);
        } else {
            if self.sharing.server.is_none() {
                self.join_form(ui);
                ui.add_space(10.0);
            }
            self.host_form(ui);
        }
    }

    fn about(&self, ui: &mut Ui, text: &str) {
        let text = RichText::new(text).size(12.5).color(self.palette.muted);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() - 14.0);
            ui.add(Label::new(text).wrap());
        });
    }

    fn join_form(&mut self, ui: &mut Ui) {
        self.about(
            ui,
            "Keeps this folder the same on several devices, through a server of your own: any \
             computer with Flint that is on. Nobody else takes part, and everything on the way is \
             encrypted.",
        );
        ui.add_space(16.0);
        self.call_form(ui);
        ui.add_space(12.0);
    }

    /// Asks for the address and the key of a server, and calls it.
    fn call_form(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let s = &mut self.sharing;
        let (busy, known) = (s.trying.is_some(), s.syncing.is_some());
        let about = if known { "Only if it is a new one" } else { "The server shows it" };
        let mut enter = false;
        for (name, about, value, hint) in [
            ("Server", "Its address", &mut s.address, "192.168.1.20"),
            ("Key", about, &mut s.key, "ABCD-EFGH-\u{2026}"),
        ] {
            setting(ui, &p, name, about, |ui| {
                // A whole key fits in.
                let font = theme::mono(11.5, p.text).font_id;
                let field = TextEdit::singleline(value).hint_text(hint).font(font);
                let field = field.margin(Margin::symmetric(8, 7)).desired_width(244.0);
                let r = ui.add_enabled(!busy, field);
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
        }
        let ready = !busy && !s.address.trim().is_empty() && (known || !s.key.trim().is_empty());
        let (text, color) = match &s.wrong {
            _ if busy => ("Calling the server\u{2026}".to_owned(), p.muted),
            Some(why) => (why.clone(), p.red),
            None => (String::new(), p.muted),
        };
        let mut go = false;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                go = ui.add_enabled(ready, strong(&p, "Connect")).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(text).size(12.5).color(color)).wrap());
                });
            });
        });
        if go || enter && ready {
            self.try_server(ui.ctx());
        }
    }

    /// Makes this computer the server, and shows what others need to reach it.
    fn host_form(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let mut on = self.sharing.server.is_some();
        let name = "Let this computer be the server";
        let about = "Your other devices reach it while Flint is open. \
                     \"flint serve\" does the same without a window.";
        let mut switched = false;
        setting(ui, &p, name, about, |ui| {
            switched = switch(ui, &p, &mut on, name).changed();
        });
        if switched {
            let root = self.sharing.root.clone().unwrap_or_default();
            self.config.served.retain(|r| *r != root);
            if on {
                self.config.served.push(root);
                self.start_server(false, ui.ctx());
            } else {
                self.sharing.server = None;
            }
        }
        let (key, port, devices, trouble) = match &self.sharing.server {
            None => return,
            Some(Err(why)) => {
                let text = RichText::new(why).size(12.5).color(p.red);
                ui.add(Label::new(text).wrap());
                return;
            }
            Some(Ok(s)) => (s.key().to_string(), s.port, s.devices(), s.trouble()),
        };
        ui.add_space(4.0);
        for (name, value) in [("Address", own_place(port)), ("Key", key)] {
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(64.0, 28.0), Sense::hover());
                let title = ui.fonts_mut(|f| f.layout_job(job(name, 13.5, 500.0, p.text)));
                let y = at.center().y - title.size().y / 2.0;
                ui.painter().galley(pos2(at.left(), y), title, p.text);
                let text = RichText::new(&value).font(theme::mono(12.5, p.text).font_id);
                ui.add(Label::new(text.color(p.text)).selectable(true));
                let tip = format!("Copy the {}", name.to_lowercase());
                if self.icon_button(ui, icon::COPY, &tip, false).clicked() {
                    ui.ctx().copy_text(value);
                    self.say(format!("{name} copied"));
                }
            });
        }
        ui.add_space(8.0);
        let who = match &devices[..] {
            [] => format!(
                "No device is connected. On another one, open Settings, Sync, and type this in. If \
                 it cannot be reached, open port {port} (TCP) in the firewall of this computer."
            ),
            some => format!("Connected now: {}", some.join(", ")),
        };
        self.about(ui, trouble.as_deref().unwrap_or(&who));
        ui.add_space(12.0);
        let about = "Locks out every device that has the old one";
        let mut new = false;
        setting(ui, &p, "Make a new key", about, |ui| new = ui.button("New key").clicked());
        if new {
            self.start_server(true, ui.ctx());
        }
    }

    /// How it goes with the server of this folder, and what has to be decided.
    fn connected(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let Some(sync) = &self.sharing.syncing else { return };
        let (status, address) = (sync.status(), sync.link.address.clone());
        let (glyph, text) = picture(&status);
        let (mut now, mut off, mut reply) = (false, false, None);
        ui.horizontal(|ui| {
            let color = if glyph == icon::CLOUD_SLASH { p.muted } else { p.accent };
            ui.label(RichText::new(glyph).font(theme::icons(22.0)).color(color));
            ui.label(job(&address, 17.0, 650.0, p.text));
        });
        ui.add_space(2.0);
        self.about(ui, &text);
        ui.add_space(12.0);
        if let Some(question) = &status.ask {
            egui::Frame::new().fill(p.inset).corner_radius(10).inner_margin(14).show(ui, |ui| {
                ui.set_width(ui.available_width() - 14.0);
                let (yes, no) = match question {
                    Question::First { .. } => ("Join both folders", "Not now"),
                    Question::Gone { there: 1.., .. } => {
                        ("Remove them on the server", "Bring them back")
                    }
                    Question::Gone { .. } => ("Remove them here", "Bring them back"),
                };
                ui.add(Label::new(job(&explained(question), 13.5, 450.0, p.text)).wrap());
                ui.add_space(4.0);
                let safe = match question {
                    Question::First { .. } => "Nothing gets lost: replaced versions are kept.",
                    Question::Gone { .. } => "Removed files go to the trash there.",
                };
                ui.label(job(safe, 12.5, 420.0, p.muted));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(strong(&p, yes)).clicked() {
                        reply = Some(Reply::Go);
                    }
                    if ui.button(no).clicked() {
                        match question {
                            Question::First { .. } => off = true,
                            Question::Gone { .. } => reply = Some(Reply::Back),
                        }
                    }
                });
            });
            ui.add_space(14.0);
        }
        let lost = matches!(status.state, State::Trouble(_));
        self.sharing.moving &= lost;
        if !matches!(status.ask, Some(Question::First { .. })) {
            ui.horizontal(|ui| {
                now = ui.button("Sync now").clicked();
                let tip = "All notes stay in both places";
                off |= ui.button("Disconnect").on_hover_text(tip).clicked();
                if lost && !self.sharing.moving && ui.button("Change address or key").clicked() {
                    self.sharing.moving = true;
                    self.sharing.wrong = None;
                    self.sharing.address = address;
                }
            });
        }
        if self.sharing.moving {
            ui.add_space(16.0);
            self.call_form(ui);
        }
        if !status.problems.is_empty() {
            ui.add_space(16.0);
            ui.label(job("Left alone", 13.5, 500.0, p.text));
            for (path, why) in status.problems.iter().take(50) {
                self.about(ui, &format!("{path}. {why}"));
            }
        }
        ui.add_space(16.0);
        let kept = "Notes that change on two devices at once are joined. If both changed the same \
                    words, both versions stay. Hidden files and folders are never sent, so every \
                    device keeps its own settings, trash and older versions.";
        self.about(ui, kept);
        let Some(sync) = &self.sharing.syncing else { return };
        if now {
            sync.now();
        }
        if let Some(reply) = reply {
            sync.answer(reply);
        }
        if off {
            self.disconnect();
        }
    }
}

/// The button that goes on.
fn strong(p: &theme::Palette, text: &str) -> Button<'static> {
    Button::new(RichText::new(text).color(p.page)).fill(p.accent)
}
