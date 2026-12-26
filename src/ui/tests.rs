//! Drives the real interface without a window.

use crate::app::{App, Outcome, Overlay, Side};
use crate::cmd::{Cmd, shortcut_text};
use crate::config::{Config, Paths};
use crate::edit::{Asked, Look};
use crate::render::{Action, Dest};
use crate::start::{Start, home};
use crate::workspace::{Page, To};
use eframe::egui::accesskit::Role;
use eframe::egui::{
    Context, Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, pos2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type Ui = Harness<'static, App>;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const HOME: &str = include_str!("../../demo/Welcome.md");

/// A folder of notes with the first one open.
fn harness(name: &str, files: &[(&str, &str)], look: Look) -> (Dir, Ui) {
    let dir = crate::system::real(&std::env::temp_dir())
        .unwrap()
        .join(format!("flint-ui-{}-{name}", std::process::id()));
    for (p, t) in files {
        let p = dir.join("Notes").join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    }
    let open = vec![PathBuf::from(files[0].0)];
    let vault = Some(dir.join("Notes"));
    let ui = start(&dir, Config { vault, open, look, ..Default::default() });
    (Dir(dir), ui)
}

/// Starts the application as if it was opened by the user.
fn start(dir: &Path, config: Config) -> Ui {
    let paths = Paths { config: None, state: Some(dir.join("state")), dictionaries: vec![] };
    begin(config, paths, Start::default())
}

fn begin(config: Config, paths: Paths, start: Start) -> Ui {
    let mut app = App::new(&Context::default(), config, paths);
    app.begin(start);
    let mut first = true;
    let mut h =
        Harness::builder().with_size(vec2(1200.0, 780.0)).with_step_dt(1.0 / 60.0).build_ui_state(
            move |ui, app: &mut App| {
                if std::mem::take(&mut first) {
                    let c = &app.config;
                    crate::theme::install_fonts(ui.ctx(), &c.text_font, &c.code_font);
                    crate::theme::apply(ui.ctx(), &app.palette);
                    return; // Fonts become available on the next frame.
                }
                app.go_on(ui.ctx());
                app.draw(ui)
            },
            app,
        );
    h.run_steps(5);
    h
}

fn read(d: &Dir, p: &str) -> String {
    fs::read_to_string(d.0.join("Notes").join(p)).unwrap()
}

/// Text of the note in front.
fn text(h: &mut Ui) -> String {
    h.state_mut().front().unwrap().1.doc.text().to_owned()
}

fn current(h: &Ui) -> String {
    h.state().current().map_or(String::new(), |p| crate::vault::slashed(p).into_owned())
}

fn typed(h: &mut Ui, s: &str) {
    for c in s.chars() {
        h.event(Event::Text(c.into()));
        h.run_steps(1);
    }
    h.run_steps(1);
}

fn key(h: &mut Ui, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.run_steps(3);
}

const CTRL: Modifiers = Modifiers::COMMAND;

/// Draws the window, and writes a picture of it if `FLINT_SHOTS` names a folder.
fn shot(h: &mut Ui, name: &str) {
    h.run_steps(8);
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.render().unwrap().save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

#[test]
fn clicking_a_checkbox_updates_the_file() {
    let (d, mut h) = harness("check", &[("A.md", "- [ ] buy milk\n- [x] rest")], Look::Read);
    let boxes: Vec<_> = h.get_all_by_role(Role::CheckBox).collect();
    assert_eq!(boxes.len(), 2);
    boxes[0].click();
    h.run_steps(3);
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "- [x] buy milk\n- [x] rest");
}

#[test]
fn typing_saves_lists_continue_and_links_complete() {
    let (d, mut h) = harness("type", &[("A.md", ""), ("Garden.md", "")], Look::Live);
    typed(&mut h, "- [ ] one");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "see [[gar");
    assert_eq!(h.state().complete.labels(), ["Garden", "gar"]);
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "!");
    key(&mut h, CTRL, Key::S);
    assert_eq!(read(&d, "A.md"), "- [ ] one\n- [ ] see [[Garden]]!");
}

#[test]
fn emoji_are_written_by_name() {
    let (_d, mut h) = harness("emoji", &[("A.md", "")], Look::Live);
    typed(&mut h, "so :D ");
    assert!(h.state().complete.labels().is_empty());
    typed(&mut h, ":party");
    assert_eq!(h.state().complete.labels()[..2], ["partying face", "party popper"]);
    shot(&mut h, "suggest-emoji");
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(text(&mut h), "so :D \u{1f389}");
    // The whole short name needs no list.
    typed(&mut h, " :fire");
    typed(&mut h, ":");
    typed(&mut h, " :fir:");
    assert_eq!(text(&mut h), "so :D \u{1f389} \u{1f525} :fir:");
    assert_eq!(h.state().config.emoji, ["\u{1f525}", "\u{1f389}"]);
    // The menu shows them all, and those that were used first.
    typed(&mut h, " /emo");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().complete.labels()[..3], ["fire", "party popper", "grinning face"]);
    typed(&mut h, "h");
    assert!(h.state().complete.labels().len() > 5);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(text(&mut h).ends_with(":fir: :h"));
}

#[test]
fn suggestions_know_aliases_headings_tags_and_blocks() {
    let garden = "---\naliases: [Allotment]\n---\n# Beds & *paths*\n#outdoor";
    let (_d, mut h) = harness("suggest", &[("A.md", ""), ("Garden.md", garden)], Look::Live);
    typed(&mut h, "[[allot");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, " [[gard#be");
    key(&mut h, Modifiers::NONE, Key::Tab);
    typed(&mut h, " #out");
    key(&mut h, Modifiers::NONE, Key::Enter);
    let want = "[[Garden|Allotment]] [[Garden#Beds & paths]] #outdoor";
    assert_eq!(text(&mut h), want);
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "/todo");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "water");
    assert_eq!(text(&mut h), format!("{want}\n- [ ] water"));
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "/h2");
    key(&mut h, Modifiers::NONE, Key::Escape);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(text(&mut h).ends_with("- [ ] /h2\n- [ ] "), "Escape turns suggestions down");
}

#[test]
fn find_and_replace_in_a_note() {
    let long = format!("one cat\n{}Cat two\nconcat **CAT**", "line\n".repeat(300));
    let (_d, mut h) = harness("find", &[("A.md", &long), ("B.md", "a cat")], Look::Live);
    let at = |h: &mut Ui| {
        let (tab, file) = h.state_mut().front().unwrap();
        let sel = tab.view.sels[0].range();
        (tab.view.current, tab.view.matches.len(), file.doc.text()[sel].to_owned())
    };
    key(&mut h, CTRL, Key::F);
    typed(&mut h, "cat");
    assert_eq!(at(&mut h), (Some(0), 4, "cat".into()));
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(at(&mut h), (Some(1), 4, "Cat".into()));
    key(&mut h, Modifiers::SHIFT, Key::Enter);
    key(&mut h, Modifiers::SHIFT, Key::Enter);
    assert_eq!(at(&mut h), (Some(3), 4, "CAT".into()), "it goes around");
    h.get_by_label("ab").click();
    h.run_steps(3);
    assert_eq!(at(&mut h).1, 3, "only whole words are left");
    // Escape goes back to the text, where the match is still selected.
    key(&mut h, Modifiers::NONE, Key::Escape);
    typed(&mut h, "dog");
    assert!(text(&mut h).ends_with("concat **dog**"));
    assert!(!h.state().find.open);
    // The same key without a selection keeps the last query.
    key(&mut h, CTRL, Key::H);
    assert_eq!(at(&mut h).1, 2);
    h.state_mut().find.with = "cow".into();
    h.get_by_label("Replace all").click();
    h.run_steps(3);
    assert!(text(&mut h).starts_with("one cow\n") && text(&mut h).contains("\ncow two"));
    key(&mut h, Modifiers::NONE, Key::Escape);
    key(&mut h, CTRL, Key::Z);
    assert!(text(&mut h).starts_with("one cat\n") && text(&mut h).contains("\nCat two"));
    // One at a time.
    key(&mut h, CTRL, Key::Home);
    h.state_mut().find.options.word = false;
    h.state_mut().open_find(true);
    h.run_steps(2);
    for _ in 0..3 {
        h.state_mut().replace_next();
    }
    assert!(text(&mut h).starts_with("one cow\n") && text(&mut h).contains("\ncow two\nconcat"));
    // Another note has its own matches.
    h.state_mut().open_note(Path::new("B.md"), To::NewTab);
    h.run_steps(3);
    assert_eq!(at(&mut h).1, 1);
}

#[test]
fn search_leads_to_every_place_with_the_keyboard() {
    let a = format!(
        "---\ntags: [x]\n---\nfirst **rose**\n{}\n- [ ] a rose, a rose",
        "line\n".repeat(200)
    );
    let files = [("A.md", a.as_str()), ("Rose.md", "about them"), ("d/B.md", "no flowers")];
    let (d, mut h) = harness("search", &files, Look::Live);
    let selected = |h: &mut Ui| {
        let (tab, file) = h.state_mut().front().unwrap();
        file.doc.text()[tab.view.sels[0].range()].to_owned()
    };
    key(&mut h, CTRL | Modifiers::SHIFT, Key::F);
    typed(&mut h, "rose");
    let found = &h.state().search.list.found;
    assert_eq!(found.iter().map(|f| f.count).collect::<Vec<_>>(), [0, 3], "names come first");
    h.get_by_label("3 in 2 notes");
    h.get_by_label("first rose");
    // The third row is the first place in the second note.
    for _ in 0..3 {
        key(&mut h, Modifiers::NONE, Key::ArrowDown);
    }
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!((current(&h).as_str(), selected(&mut h).as_str()), ("A.md", "rose"));
    let view = |h: &Ui| {
        let v = &h.state().tab().unwrap().view;
        (v.current, v.matches.len())
    };
    assert_eq!(view(&h), (Some(0), 3), "all matches are marked in the note");
    key(&mut h, Modifiers::NONE, Key::F3);
    key(&mut h, Modifiers::NONE, Key::F3);
    assert_eq!(view(&h), (Some(2), 3));
    assert!(!h.state().find.open);
    typed(&mut h, "tulip");
    assert!(text(&mut h).ends_with("- [ ] a rose, a tulip"));
    assert_eq!(view(&h).1, 0, "writing removes the marks");
    // Results follow the text once it is saved.
    assert!(h.state_mut().save_all());
    h.state_mut().revision += 1;
    h.run_steps(2);
    assert_eq!(h.state().search.list.found[1].count, 2);
    // Without a choice, Enter goes to the first place.
    h.state_mut().run(Cmd::Search, &Context::default());
    h.run_steps(2);
    typed(&mut h, "file:rose");
    key(&mut h, CTRL, Key::Enter);
    assert_eq!((current(&h).as_str(), h.state().panes[0].tabs.len()), ("Rose.md", 2));
    assert_eq!(h.state().search.history, ["file:rose", "rose"]);
    h.state_mut().write_session();
    h.state_mut().search.history.clear();
    assert!(h.state_mut().read_session());
    assert_eq!(h.state().search.history, ["file:rose", "rose"]);
    // Notes can be folded, and queries that are not finished do no harm.
    h.state_mut().search_for("/ro(/");
    h.run_steps(2);
    h.get_by_label("Incomplete expression");
    assert_eq!(read(&d, "Rose.md"), "about them");
    // Escape empties the query first, and then goes back to the note.
    h.state_mut().run(Cmd::Search, &Context::default());
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Escape);
    typed(&mut h, "new");
    assert_eq!(h.state().search.query, "new");
    key(&mut h, Modifiers::NONE, Key::Escape);
    key(&mut h, Modifiers::NONE, Key::Escape);
    typed(&mut h, "More ");
    assert_eq!(h.state().search.query, "");
    assert_eq!(text(&mut h), "More about them");
}

#[test]
fn replacing_in_all_notes_can_be_taken_back() {
    let files = [("A.md", "red **red**\nred"), ("B.md", "Red"), ("C.md", "blue")];
    let (d, mut h) = harness("replace", &files, Look::Live);
    typed(&mut h, "a ");
    h.state_mut().search_for("red");
    h.state_mut().search.replacing = true;
    h.state_mut().search.with = "green".into();
    h.run_steps(3);
    // The text that is not saved yet counts as well.
    assert!(h.state_mut().save_all());
    h.state_mut().revision += 1;
    h.run_steps(2);
    let line = h.get_by_role_and_label(Role::ListItem, "a red red").rect();
    h.event(Event::PointerMoved(line.center()));
    h.run_steps(2);
    h.get_by_label("Replace here").click();
    h.run_steps(3);
    assert_eq!(text(&mut h), "a green **green**\nred");
    h.get_by_label("Replaced 2 places in 1 note");
    h.get_by_label("Replace all 2").click();
    h.run_steps(3);
    assert_eq!(
        (read(&d, "A.md").as_str(), read(&d, "B.md").as_str()),
        ("a green **green**\ngreen", "green")
    );
    assert_eq!(text(&mut h), "a green **green**\ngreen", "open notes follow");
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!(
        (text(&mut h).as_str(), read(&d, "B.md").as_str()),
        ("a green **green**\nred", "Red")
    );
    // Two words would each be replaced, which is hardly ever meant.
    h.state_mut().search_for("red green");
    h.run_steps(3);
    h.get_by_label("Put the words in quotes to replace them");
}

#[test]
fn selected_text_stays_when_it_is_linked() {
    let table = "about beds\n\n| a | b |\n|---|---|\n| x | Beds |";
    let (d, mut h) = harness("link", &[("A.md", table), ("Garden beds.md", "")], Look::Live);
    let at = spot(&mut h, 8);
    click(&mut h, at, PointerButton::Primary, 2);
    key(&mut h, CTRL, Key::K);
    // A note that is not there yet can be linked as well.
    assert_eq!(h.state().complete.labels(), ["Garden beds", "beds"]);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(text(&mut h).starts_with("about [[Garden beds|beds]]\n"));
    // In a table the bar between note and text must not end the cell.
    let cell = text(&mut h).find("Beds |").unwrap();
    let at = spot(&mut h, cell + 1);
    click(&mut h, at, PointerButton::Primary, 2);
    key(&mut h, CTRL, Key::K);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(h.state_mut().save_all());
    assert!(read(&d, "A.md").contains("| [[Garden beds\\|Beds]] |"), "{}", read(&d, "A.md"));
    let vault = h.state().vault.as_ref().unwrap();
    let mut web = crate::graph::Web::default();
    web.read(vault, 1);
    let linked = crate::mentions::backlinks(vault, &web, Path::new("Garden beds.md"));
    assert_eq!(linked[0].count, 2);
}

#[test]
fn shortcuts_open_switcher_and_create_notes() {
    let (d, mut h) = harness("switch", &[("A.md", "x"), ("Beta.md", "y")], Look::Read);
    key(&mut h, CTRL, Key::O);
    assert!(h.state().overlay == Some(Overlay::Switcher));
    typed(&mut h, "bet");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(current(&h), "Beta.md");
    // Without a query the switcher goes back to the note before.
    key(&mut h, CTRL, Key::O);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(current(&h), "A.md");
    key(&mut h, CTRL, Key::O);
    typed(&mut h, "Fresh");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "ready to write");
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "Fresh.md"), "ready to write");
}

#[test]
fn links_navigate_and_history_returns_to_the_same_place() {
    let long = "line\n\n".repeat(200) + "[[B]]";
    let (_d, mut h) = harness("nav", &[("A.md", &long), ("B.md", "b")], Look::Read);
    let ctx = h.ctx.clone();
    h.state_mut().open_hit(Path::new("A.md"), 900..904, To::Here);
    h.run_steps(20);
    let place = |h: &mut Ui| {
        let (tab, file) = h.state_mut().front().unwrap();
        tab.view.place(&file.doc)
    };
    let before = place(&mut h);
    let dest = Dest::Note { target: "B".into(), heading: None };
    h.state_mut().act(Action::Open { dest, new_tab: false }, &ctx);
    h.run_steps(3);
    assert_eq!(current(&h), "B.md");
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(current(&h), "A.md");
    assert_eq!(place(&mut h), before);
    key(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(current(&h), "B.md");
}

#[test]
fn outside_changes_are_never_overwritten() {
    let (d, mut h) = harness("conflict", &[("A.md", "old")], Look::Live);
    typed(&mut h, "mine ");
    fs::write(d.0.join("Notes/A.md"), "theirs").unwrap();
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "mine old");
    assert_eq!(read(&d, "A (other version).md"), "theirs");
    // Old programs write something that is no text for others.
    let old = b"za\xbf\xf3\xb3\xe6";
    typed(&mut h, "own ");
    fs::write(d.0.join("Notes/A.md"), old).unwrap();
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "mine own old");
    assert_eq!(fs::read(d.0.join("Notes/A (other version) 1.md")).unwrap(), old);
}

#[test]
fn what_was_written_is_saved_behind_a_locked_screen() {
    let (d, mut h) = harness("locked", &[("A.md", "old")], Look::Live);
    typed(&mut h, "new ");
    // Nothing is drawn from here on.
    let (ctx, start) = (h.ctx.clone(), Instant::now());
    let mut frame = eframe::Frame::_new_kittest();
    while read(&d, "A.md") == "old" && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
        eframe::App::logic(h.state_mut(), &ctx, &mut frame);
    }
    assert_eq!(read(&d, "A.md"), "new old");
}

#[test]
fn outside_changes_to_other_lines_are_joined() {
    let (d, mut h) = harness("joined", &[("A.md", "one\n\ntwo\n")], Look::Live);
    typed(&mut h, "mine ");
    fs::write(d.0.join("Notes/A.md"), "one\n\ntwo\n\ntheirs\n").unwrap();
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "mine one\n\ntwo\n\ntheirs\n");
    // Writing goes on where it was.
    typed(&mut h, "own ");
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "mine own one\n\ntwo\n\ntheirs\n");
    assert!(!d.0.join("Notes/A (other version).md").exists());
}

#[test]
fn clean_notes_follow_the_disk() {
    let (d, mut h) = harness("reload", &[("A.md", "old"), ("B.md", "")], Look::Read);
    fs::write(d.0.join("Notes/A.md"), "newer text").unwrap();
    h.state_mut().rescan();
    assert_eq!(text(&mut h), "newer text");
    // Programs that sync folders replace files in two steps, so a gap is not the end.
    fs::remove_file(d.0.join("Notes/A.md")).unwrap();
    h.state_mut().rescan();
    assert_eq!(current(&h), "A.md");
    h.state_mut().rescan();
    assert_eq!(current(&h), "");
}

#[test]
fn the_same_note_in_two_panes_stays_the_same() {
    let (_d, mut h) = harness("panes", &[("A.md", "one two"), ("B.md", "b")], Look::Live);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Split, &ctx);
    h.run_steps(3);
    assert_eq!((h.state().panes.len(), h.state().focus), (2, 1));
    typed(&mut h, "zero ");
    // With Shift this key stands for another symbol.
    h.event(Event::Key {
        key: Key::Pipe,
        physical_key: Some(Key::Backslash),
        pressed: true,
        repeat: false,
        modifiers: CTRL | Modifiers::SHIFT,
    });
    h.run_steps(1);
    h.run_steps(3);
    assert_eq!(h.state().focus, 0);
    typed(&mut h, "x");
    assert_eq!(text(&mut h), "zero xone two");
    // The last tab of a pane takes the pane with it.
    h.state_mut().run(Cmd::CloseTab, &ctx);
    h.run_steps(3);
    assert_eq!((h.state().panes.len(), h.state().focus), (1, 0));
    assert_eq!(text(&mut h), "zero xone two");
}

#[test]
fn tabs_open_close_and_come_back() {
    let files = [("A.md", "a"), ("B.md", "b"), ("C.md", "c")];
    let (_d, mut h) = harness("tabs", &files, Look::Live);
    let names =
        |h: &Ui| -> Vec<String> { h.state().panes[0].tabs.iter().map(|t| t.page.name()).collect() };
    h.state_mut().open_note(Path::new("B.md"), To::NewTab);
    h.state_mut().open_note(Path::new("C.md"), To::NewTab);
    h.run_steps(3);
    assert_eq!(names(&h), ["A", "B", "C"]);
    key(&mut h, Modifiers::ALT, Key::Num1);
    assert_eq!(current(&h), "A.md");
    key(&mut h, CTRL, Key::Tab);
    assert_eq!(current(&h), "B.md");
    key(&mut h, CTRL, Key::W);
    assert_eq!((names(&h), current(&h).as_str()), (vec!["A".into(), "C".into()], "C.md"));
    key(&mut h, CTRL | Modifiers::SHIFT, Key::T);
    assert_eq!((names(&h).len(), current(&h).as_str()), (3, "B.md"));
    h.state_mut().move_tab((0, 0), (0, 3));
    assert_eq!(
        (names(&h), current(&h).as_str()),
        (vec!["B".into(), "C".into(), "A".into()], "A.md")
    );
    // A pinned tab keeps its note, other notes open beside it.
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::PinTab, &ctx);
    h.state_mut().close_tab(0, 0);
    h.state_mut().open_note(Path::new("B.md"), To::Reuse);
    assert_eq!(names(&h), ["C", "A", "B"]);
    // A new tab is a list of notes to choose from.
    key(&mut h, CTRL, Key::T);
    assert!(h.state().tab().unwrap().page == Page::Start);
    h.state_mut().open_note(Path::new("C.md"), To::Reuse);
    assert_eq!(
        (names(&h), current(&h).as_str()),
        (vec!["C".into(), "A".into(), "B".into(), "New tab".into()], "C.md")
    );
}

fn drag(h: &mut Ui, from: Pos2, to: Pos2) {
    let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button, pressed: true, modifiers });
    h.run_steps(1);
    for i in 1..=4 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 4.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button, pressed: false, modifiers });
    h.run_steps(3);
}

#[test]
fn tabs_can_be_dragged_to_another_pane() {
    let (_d, mut h) = harness("drag", &[("A.md", "a"), ("B.md", "b")], Look::Live);
    h.state_mut().open_note(Path::new("B.md"), To::NewTab);
    h.run_steps(3);
    let from = h.get_by_label("Tab B").rect().center() - vec2(10.0, 0.0);
    // The right edge of the page makes a new pane.
    drag(&mut h, from, Pos2::new(900.0, 400.0));
    let names = |h: &Ui, p: usize| -> Vec<String> {
        h.state().panes[p].tabs.iter().map(|t| t.page.name()).collect()
    };
    assert_eq!(h.state().panes.len(), 2);
    assert_eq!((names(&h, 0), names(&h, 1)), (vec!["A".to_owned()], vec!["B".to_owned()]));
    // And back, in front of the other tab.
    let from = h.get_by_label("Tab B").rect().center() - vec2(10.0, 0.0);
    let to = h.get_by_label("Tab A").rect().left_center() + vec2(4.0, 0.0);
    drag(&mut h, from, to);
    assert_eq!(h.state().panes.len(), 1);
    assert_eq!((names(&h, 0), h.state().focus), (vec!["B".to_owned(), "A".to_owned()], 0));
}

#[test]
fn a_new_note_is_named_first_and_written_then() {
    let (d, mut h) = harness("title", &[("x/A.md", "[[Old]]"), ("x/Old.md", "text")], Look::Read);
    key(&mut h, CTRL, Key::N);
    assert_eq!(current(&h), "x/Untitled.md");
    typed(&mut h, "My / plan");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "Go");
    assert_eq!((current(&h).as_str(), text(&mut h).as_str()), ("x/My plan.md", "Go"));
    // Up from the first line goes back to the title, and links follow the new name.
    h.state_mut().open_note(Path::new("x/Old.md"), To::Reuse);
    h.state_mut().write();
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::ArrowUp);
    typed(&mut h, " and new");
    key(&mut h, CTRL, Key::S);
    assert_eq!(current(&h), "x/Old and new.md");
    assert_eq!(read(&d, "x/A.md"), "[[Old and new]]");
    // Escape takes back what was typed.
    key(&mut h, Modifiers::NONE, Key::ArrowUp);
    typed(&mut h, " x");
    key(&mut h, Modifiers::NONE, Key::Escape);
    typed(&mut h, "Y");
    assert_eq!((current(&h).as_str(), text(&mut h).as_str()), ("x/Old and new.md", "Ytext"));
}

#[test]
fn everything_is_where_it_was_after_a_restart() {
    let files = [("A.md", "# One\nhidden\n# Two\nx"), ("B.md", "b"), ("d/C.md", "c")];
    let (d, mut h) = harness("session", &files, Look::Live);
    h.state_mut().open_note(Path::new("B.md"), To::NewTab);
    h.state_mut().open_note(Path::new("d/C.md"), To::Side);
    h.run_steps(3);
    h.state_mut().focus = 0;
    h.state_mut().open_note(Path::new("A.md"), To::Reuse);
    let (tab, file) = h.state_mut().front().unwrap();
    tab.view.toggle_fold(&file.doc, 0);
    tab.view.sels = vec![crate::buffer::Sel::at(16)];
    tab.look = Look::Source;
    h.run_steps(3);
    h.state_mut().write_session();
    let config = h.state().config.clone();
    drop(h);
    fs::remove_file(d.0.join("Notes/B.md")).unwrap();
    let mut h = start(&d.0, config);
    let app = h.state();
    let names: Vec<Vec<String>> =
        app.panes.iter().map(|p| p.tabs.iter().map(|t| t.page.name()).collect()).collect();
    assert_eq!(names, [["A"], ["C"]], "a note that is gone is left out");
    assert!(app.expanded.contains(Path::new("d")));
    assert_eq!(app.recent[0], Path::new("A.md"));
    let (tab, _) = h.state_mut().front().unwrap();
    assert_eq!((tab.view.folds.clone(), tab.view.head(), tab.look), (vec![0], 16, Look::Source));
}

#[test]
fn renaming_moves_everything_that_knows_the_note() {
    let (_d, mut h) = harness("moved", &[("A.md", "[[B]]"), ("B.md", "b")], Look::Live);
    h.state_mut().open_note(Path::new("B.md"), To::Here);
    h.run_steps(2);
    typed(&mut h, "new ");
    h.state_mut().rename(Path::new("B.md"), "d/Better");
    h.run_steps(2);
    assert_eq!((current(&h).as_str(), text(&mut h).as_str()), ("d/Better.md", "new b"));
    // Undo still knows what was typed before.
    key(&mut h, CTRL, Key::Z);
    assert_eq!(text(&mut h), "b");
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(text(&mut h), "[[Better]]");
    h.state_mut().trash(Path::new("d/Better.md"));
    key(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(current(&h), "A.md", "there is nothing to go forward to");
}

#[test]
fn older_versions_can_be_compared_and_restored() {
    let (d, mut h) = harness("past", &[("A.md", "first line\nsame"), ("B.md", "b")], Look::Live);
    let ctx = h.ctx.clone();
    key(&mut h, CTRL, Key::End);
    typed(&mut h, " more");
    assert!(h.state_mut().save_all());
    // Another program writes the note as well.
    fs::write(d.0.join("Notes/A.md"), "second line\nsame more").unwrap();
    h.state_mut().rescan();
    h.state_mut().run(Cmd::History, &ctx);
    h.run_steps(3);
    let versions = |h: &Ui| h.get_all_by_role(Role::ListItem).count();
    let list = versions(&h);
    h.get_by_label_contains("second line");
    // The first version is the older one, down in the list.
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    h.get_by_label_contains("first line");
    h.get_by_label("Restore this version").click();
    h.run_steps(4);
    assert_eq!(text(&mut h), "first line\nsame");
    assert_eq!(read(&d, "A.md"), "first line\nsame");
    key(&mut h, CTRL, Key::Z);
    assert_eq!(text(&mut h), "second line\nsame more", "restoring is an edit like any other");
    // What was there before restoring is a version too, and versions follow a renamed note.
    h.state_mut().rename(Path::new("A.md"), "New");
    h.state_mut().show(Overlay::History("New.md".into()));
    h.run_steps(3);
    assert_eq!(versions(&h), list + 1);
}

#[test]
fn the_trash_gives_things_back() {
    let files = [("A.md", "a"), ("d/B.md", "bees"), ("d/e/C.md", "c"), ("E.md", "e")];
    let (d, mut h) = harness("trash", &files, Look::Live);
    let exists = |p: &str| d.0.join("Notes").join(p).exists();
    for p in ["d/B.md", "d", "E.md"] {
        h.state_mut().trash(Path::new(p));
    }
    // Where things came from is still known after a restart.
    h.state_mut().write_session();
    let config = h.state().config.clone();
    drop(h);
    let mut h = start(&d.0, config);
    h.state_mut().show(Overlay::Trash);
    h.run_steps(3);
    let row = h.get_by_role_and_label(Role::ListItem, "B").rect().center();
    click(&mut h, row, PointerButton::Primary, 1);
    h.get_by_label("bees");
    h.get_by_label("From d");
    h.get_by_label("Put back").click();
    h.run_steps(3);
    assert!(exists("d/B.md") && !exists(".trash/B.md"));
    // The folder is in use again, so the other one needs a new name.
    let rows = h.get_all_by_role_and_label(Role::ListItem, "d");
    let row = rows.map(|r| r.rect().center()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    click(&mut h, row, PointerButton::Primary, 1);
    h.get_by_label("e/C.md");
    h.get_by_label("Put back").click();
    h.run_steps(3);
    assert!(exists("d 1/e/C.md"));
    // Deleting for good asks once.
    h.get_by_label("Delete for good").click();
    h.run_steps(3);
    assert!(exists(".trash/E.md"));
    h.get_by_label("Really delete it?").click();
    h.run_steps(3);
    assert!(!exists(".trash/E.md"));
    h.get_by_label_contains("Nothing here");
}

#[test]
fn one_box_finds_notes_headings_tags_and_commands() {
    let plan = "---\naliases: [Allotment]\n---\n# Garden plan\n## Water\ntext\n## Soil\n#plants";
    let files = [
        ("Other.md", "# One\n### Two"),
        ("Garden plan.md", plan),
        ("Projects/Shed.md", "# Roof"),
        ("Projects/Garden tools.md", "x"),
    ];
    let (d, mut h) = harness("box", &files, Look::Live);
    let ctx = h.ctx.clone();
    let look_for = |h: &mut Ui, query: &str| {
        h.state_mut().run(Cmd::QuickOpen, &ctx);
        h.run_steps(3);
        // The first letter may choose what to look for.
        let first = query.chars().next().map_or(0, char::len_utf8);
        typed(h, &query[..first]);
        typed(h, &query[first..]);
        h.run_steps(2);
    };
    let first = |h: &Ui| h.state().picks.labels()[0].to_owned();
    for (query, label) in [
        ("plan gard", "Garden plan"),
        ("gt", "Garden tools"),
        ("graden tools", "Garden tools"),
        ("proj/she", "Shed"),
        ("allot", "Allotment"),
        ("roof", "Roof"),
        ("garden soil", "Soil"),
        ("plants", "plants"),
        ("preferences", "Settings"),
        (">gra", "Open graph"),
        ("#", "One"),
        ("#wat", "Water"),
    ] {
        look_for(&mut h, query);
        assert_eq!(first(&h), label, "{query}");
    }
    let cursor = |h: &mut Ui| h.state_mut().front().unwrap().0.view.sels[0].head;
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(current(&h), "Garden plan.md");
    assert_eq!(cursor(&mut h), plan.find("## Water").unwrap());
    // Commands that were used come first the next time.
    look_for(&mut h, ">gra");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(h.state().tab().unwrap().page == Page::Graph);
    h.state_mut().run(Cmd::Palette, &ctx);
    h.run_steps(3);
    assert_eq!(first(&h), "Open graph");
    key(&mut h, Modifiers::NONE, Key::Backspace);
    assert!(h.state().overlay == Some(Overlay::Switcher));
    // Keys choose where a note opens, and a name can be used even if others fit.
    let (tabs, panes) = (|h: &Ui| h.state().panes[0].tabs.len(), |h: &Ui| h.state().panes.len());
    let n = tabs(&h);
    look_for(&mut h, "shed");
    key(&mut h, CTRL, Key::Enter);
    assert_eq!((tabs(&h), current(&h)), (n + 1, "Projects/Shed.md".to_owned()));
    look_for(&mut h, "tools");
    key(&mut h, Modifiers::ALT, Key::Enter);
    assert_eq!((panes(&h), current(&h)), (2, "Projects/Garden tools.md".to_owned()));
    look_for(&mut h, "Garden");
    key(&mut h, Modifiers::SHIFT, Key::Enter);
    assert_eq!(read(&d, "Garden.md"), "");
    look_for(&mut h, "plants");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().search.query, "tag:#plants");
}

#[test]
fn mentions_become_links_with_a_click() {
    let files = [
        ("Garden.md", "g"),
        ("A.md", "the garden\nmy garden"),
        ("B.md", "Garden"),
        ("C.md", "[[Garden]]"),
    ];
    let (d, mut h) = harness("mentions", &files, Look::Live);
    h.get_by_label("Linked from (1)");
    h.get_by_label("Mentioned in (2)").click();
    h.run_steps(3);
    // Only one line at first.
    let line = h.get_by_role_and_label(Role::ListItem, "my garden").rect().center();
    h.event(Event::PointerMoved(line));
    h.run_steps(2);
    let button = h.get_by_label("Make this a link").rect().center();
    click(&mut h, button, PointerButton::Primary, 1);
    assert_eq!(read(&d, "A.md"), "the garden\nmy [[garden]]");
    h.get_by_label("Linked from (2)");
    h.get_by_label("Link all of them").click();
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), "the [[garden]]\nmy [[garden]]");
    assert_eq!(read(&d, "B.md"), "[[Garden]]");
    h.get_by_label("Mentioned in (0)");
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), "the garden\nmy [[garden]]");
}

#[test]
fn changes_by_other_programs_appear_by_themselves() {
    let files = [("A.md", "one"), ("B.md", "b"), ("d/C.md", "[[B]]")];
    let (d, mut h) = harness("watch", &files, Look::Live);
    h.state_mut().open_note(Path::new("B.md"), To::NewTab);
    h.state_mut().open_note(Path::new("A.md"), To::Reuse);
    h.state_mut().watching = true;
    h.run_steps(1);
    let wait = |h: &mut Ui, what: &str, done: &dyn Fn(&mut Ui) -> bool| {
        let start = std::time::Instant::now();
        while !done(h) {
            assert!(start.elapsed().as_secs() < 10, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
    };
    fs::write(d.0.join("Notes/A.md"), "two").unwrap();
    wait(&mut h, "changed text", &|h| text(h) == "two");
    // Saving a note does not count as a change by another program.
    typed(&mut h, "x");
    assert!(h.state_mut().save_all());
    let revision = h.state().revision;
    std::thread::sleep(std::time::Duration::from_millis(250));
    h.run_steps(2);
    assert_eq!(h.state().revision, revision);
    fs::create_dir(d.0.join("Notes/new")).unwrap();
    fs::write(d.0.join("Notes/new/D.md"), "d").unwrap();
    let knows =
        |h: &Ui, p: &str| h.state().vault.as_ref().unwrap().notes.contains_key(Path::new(p));
    wait(&mut h, "note in a new folder", &|h| knows(h, "new/D.md"));
    fs::write(d.0.join("Notes/new/E.md"), "e").unwrap();
    wait(&mut h, "second note in it", &|h| knows(h, "new/E.md"));
    fs::remove_file(d.0.join("Notes/B.md")).unwrap();
    wait(&mut h, "tab of a deleted note", &|h| h.state().panes[0].tabs.len() == 1);
    assert!(!knows(&h, "B.md"));
}

#[test]
fn embedded_notes_are_live_parts_of_other_notes() {
    let b = "# B\nintro\n\n## Tasks\n- [ ] water\n- [ ] dig\n\n## Later\n- [ ] no";
    let files = [
        ("A.md", "x\n\n![[B#Tasks]]\n\n![[C#^one]]\n\n![[Report.pdf]]\n\n![[Gone]]"),
        ("B.md", b),
        ("C.md", "- [ ] first\n\n- [ ] second ^one\n\nthird"),
        ("Report.pdf", ""),
    ];
    let (d, mut h) = harness("embed", &files, Look::Live);
    h.run_steps(3);
    let boxes = |h: &Ui| -> Vec<_> {
        h.get_all_by_role(Role::CheckBox).map(|b| b.rect().center()).collect()
    };
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.render().unwrap().save(Path::new(&dir).join("embeds.png")).unwrap();
    }
    // Two tasks of one section and one task of the other note.
    assert_eq!(boxes(&h).len(), 3);
    h.get_by_label("Report.pdf");
    h.get_by_label("Gone");
    let at = boxes(&h)[1];
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(read(&d, "B.md"), b.replace("- [ ] dig", "- [x] dig"));
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!(read(&d, "B.md"), b);
    let at = boxes(&h)[2];
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(read(&d, "C.md"), files[2].1.replace("[ ] second", "[x] second"));
    assert_eq!(read(&d, "A.md"), files[0].1);
    // The title leads to the note.
    h.get_all_by_label("C").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(current(&h), "C.md");
}

#[test]
fn a_card_shows_what_a_link_leads_to() {
    let files = [
        (
            "A.md",
            "start\n\n[[B]]\n\n[[x/C#Two|two]]\n\n[[Nothing]]\n\nnote[^1]\n\n[^1]: The small print",
        ),
        ("B.md", "---\nk: v\n---\n# B\n- [ ] water\n\n[[D]]"),
        ("D.md", "end"),
        ("x/C.md", "# One\nuno\n\n# Two\ndos [[D]]"),
        ("x/D.md", "beside"),
    ];
    let (d, mut h) = harness("card", &files, Look::Live);
    let rest = |h: &mut Ui, at: Pos2, steps: usize| {
        h.event(Event::PointerMoved(at));
        h.run_steps(steps);
    };
    let place = |h: &mut Ui, s: &str| spot(h, files[0].1.find(s).unwrap() + 2) + vec2(4.0, 0.0);
    let card = |h: &Ui| h.state().cards.rect();
    let link = place(&mut h, "[[B]]");
    // Passing by is not enough.
    rest(&mut h, link, 10);
    let away = pos2(600.0, 600.0);
    rest(&mut h, away, 40);
    assert_eq!(card(&h), None);
    rest(&mut h, link, 45);
    let r = card(&h).unwrap();
    assert!(r.top() > link.y && r.top() < link.y + 30.0, "{r:?} {link:?}");
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.run_steps(10);
        h.render().unwrap().save(Path::new(&dir).join("card.png")).unwrap();
    }
    // It stays while the pointer is on it, and a box in it can be ticked.
    rest(&mut h, r.center(), 40);
    assert!(card(&h).is_some());
    let tick = h.get_by_role(Role::CheckBox).rect().center();
    click(&mut h, tick, PointerButton::Primary, 1);
    assert_eq!(read(&d, "B.md"), files[1].1.replace("[ ]", "[x]"));
    rest(&mut h, away, 30);
    assert_eq!(card(&h), None);
    // Links with a heading show that part. Links in it are read from where they are.
    let link = place(&mut h, "[[x/C");
    rest(&mut h, link, 45);
    let r = card(&h).unwrap();
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.run_steps(10);
        h.render().unwrap().save(Path::new(&dir).join("card-part.png")).unwrap();
    }
    let inner = pos2(r.left() + 16.0 + 40.0, r.bottom() - 26.0);
    rest(&mut h, inner, 3);
    click(&mut h, inner, PointerButton::Primary, 1);
    assert_eq!((current(&h), card(&h)), ("x/D.md".to_owned(), None));
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
    h.run_steps(3);
    // Something that does not exist and a footnote.
    let link = place(&mut h, "[[Nothing");
    rest(&mut h, link, 45);
    h.get_by_label("Not written yet");
    rest(&mut h, away, 30);
    let note = files[0].1.find("[^1]").unwrap();
    let link = spot(&mut h, note + 2);
    rest(&mut h, link, 45);
    assert!(card(&h).is_some());
    if let Some(dir) = std::env::var_os("FLINT_SHOTS") {
        h.run_steps(10);
        h.render().unwrap().save(Path::new(&dir).join("card-note.png")).unwrap();
    }
    // Typing is more important than looking.
    typed(&mut h, "x");
    assert_eq!(card(&h), None);
    click(&mut h, link, PointerButton::Primary, 1);
    let sel = h.state_mut().front().unwrap().0.view.sels[0];
    assert!(sel.head > note + 6, "{sel:?}");
}

#[test]
fn a_small_window_asks_for_something_to_write_down() {
    use crate::capture::{Capture, Wish};
    let open = |draft: &str| {
        let window = Capture::new(&Context::default(), &Config::default(), draft.into());
        let (mut first, mut done) = (true, false);
        let draw = move |ui: &mut eframe::egui::Ui, c: &mut Capture| {
            if std::mem::take(&mut first) {
                crate::theme::install_fonts(ui.ctx(), "", "");
                crate::theme::apply(ui.ctx(), &Config::default().palette(false));
                return;
            }
            // Nothing happens any more once it is closed.
            done = done || c.draw(ui);
        };
        let size = vec2(580.0, 128.0) + vec2(16.0, 16.0);
        let mut h = Harness::builder().with_size(size).build_ui_state(draw, window);
        h.run_steps(4);
        h
    };
    let press = |h: &mut Harness<Capture>, m: Modifiers, k: Key| {
        h.key_press_modifiers(m, k);
        h.run_steps(2);
    };
    let wish = |h: &Harness<Capture>| h.state().wish.borrow().clone();
    let mut h = open("");
    press(&mut h, Modifiers::NONE, Key::Enter);
    h.event(Event::Text("Buy soil".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::SHIFT, Key::Enter);
    h.event(Event::Text("and seeds @friday".into()));
    h.run_steps(2);
    let both = "Buy soil\nand seeds @friday".to_owned();
    assert_eq!(wish(&h), Wish::Later(both.clone()), "closing the window loses nothing");
    if let Ok(dir) = std::env::var("FLINT_SHOTS") {
        h.render().unwrap().save(format!("{dir}/capture.png")).unwrap();
    }
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(wish(&h), Wish::Line(both.clone()));
    // What was left behind is there again, and typing replaces it.
    let mut h = open(&both);
    press(&mut h, CTRL, Key::Enter);
    assert_eq!(wish(&h), Wish::Task(both.clone()));
    let mut h = open(&both);
    h.event(Event::Text("Call Ann".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(wish(&h), Wish::Later("Call Ann".into()));
}

#[test]
fn one_note_opens_without_its_folder_becoming_a_vault() {
    let files = [
        (
            "loose/README.md",
            "[more](docs/More.md) [up](../Top.md) [no](docs/No.md) ![p](docs/p.png)",
        ),
        ("loose/Other.md", "other"),
        ("loose/docs/More.md", "back to [it](../README.md)"),
        ("loose/docs/p.png", ""),
        ("Top.md", "top"),
    ];
    let (d, _) = harness("alone", &files, Look::Live);
    let notes = crate::system::real(&d.0).unwrap().join("Notes");
    let config = Config { vault: Some("/somewhere/else".into()), ..Default::default() };
    let paths = Paths { config: None, state: Some(d.0.join("state")), dictionaries: vec![] };
    let mut h = begin(config, paths, home(&notes.join("loose/README.md"), &[]));
    let known =
        |h: &Ui| h.state().vault.as_ref().unwrap().notes.keys().cloned().collect::<Vec<_>>();
    assert_eq!(current(&h), "README.md");
    assert_eq!(known(&h), [Path::new("Other.md"), Path::new("README.md")]);
    let follow = |h: &mut Ui, target: &str| {
        h.state_mut().follow(target, None, To::Here);
        h.run_steps(2);
    };
    // Pictures and notes further down are found when they are needed.
    let v = h.state().vault.as_ref().unwrap();
    assert_eq!(v.resolve_file("docs/p.png", Path::new("README.md")), Some("docs/p.png".into()));
    follow(&mut h, "docs/More.md");
    assert_eq!((current(&h), known(&h).len()), ("docs/More.md".to_owned(), 3));
    follow(&mut h, "../README.md");
    assert_eq!(current(&h), "README.md");
    // What is outside opens in its own folder, and nothing of this is remembered.
    follow(&mut h, "../Top.md");
    assert_eq!((current(&h).as_str(), known(&h).len()), ("Top.md", 1));
    h.state_mut().write_session();
    let app = h.state();
    assert_eq!(app.config.vault.as_deref(), Some(Path::new("/somewhere/else")));
    assert!(app.config.recent.is_empty());
    assert!(!app.state_dir().unwrap().join("session.json").exists());
    // A note that is not there yet is created.
    let paths = Paths::default();
    let h =
        begin(Config::default(), paths, home(&notes.join("New.md"), std::slice::from_ref(&notes)));
    assert_eq!((current(&h).as_str(), h.state().config.vault.as_ref()), ("New.md", Some(&notes)));
    assert_eq!(read(&d, "New.md"), "");
}

#[test]
fn a_note_can_show_what_a_search_finds() {
    let ask = "```query\ntask-todo: path:Work\n```\n\nEnd";
    let files = [
        ("Home.md", &*format!("Start\n\n{ask}\n\n- [ ] own")),
        ("Work/Beds.md", "---\ntags: [work]\n---\n# Beds\n- [ ] dig\n- [x] rake\n- [ ] sow"),
        ("Work/Shed.md", "- [ ] sweep"),
    ];
    let (d, mut h) = harness("results", &files, Look::Live);
    // The task of the note itself is only there once.
    let boxes = |h: &Ui| {
        let all = h.query_all_by_role(Role::CheckBox).map(|n| n.accesskit_node().label().unwrap());
        all.collect::<Vec<_>>()
    };
    h.run_steps(4);
    assert_eq!(boxes(&h), ["own", "dig", "sow", "sweep"]);
    // Ticking a task changes the note it is in.
    h.get_by_role_and_label(Role::CheckBox, "dig").click();
    h.run_steps(4);
    assert!(read(&d, "Work/Beds.md").contains("- [x] dig\n- [x] rake\n- [ ] sow"));
    assert_eq!(boxes(&h), ["own", "sow", "sweep"]);
    h.state_mut().undo_files();
    h.run_steps(4);
    assert_eq!(boxes(&h), ["own", "dig", "sow", "sweep"]);
    // The query opens where it is written, and the results follow it.
    h.get_by_role_and_label(Role::Button, "task-todo: path:Work").click();
    h.run_steps(4);
    h.event(Event::Text("/Shed".into()));
    h.run_steps(4);
    assert_eq!(text(&mut h), files[0].1.replace("path:Work", "path:Work/Shed"));
    assert_eq!(boxes(&h), ["own", "sweep"]);
    // A line leads to its place.
    h.get_by_role_and_label(Role::Link, "sweep").click();
    h.run_steps(4);
    assert_eq!(current(&h), "Work/Shed.md");
    let sel = h.state_mut().tab().unwrap().view.sels[0];
    assert_eq!(sel.range(), 6..6);
    // While reading, a click on the query leads to the search panel.
    h.state_mut().follow("Home", None, To::Here);
    h.state_mut().tab_mut().unwrap().look = Look::Read;
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "task-todo: path:Work/Shed").click();
    h.run_steps(4);
    let app = h.state();
    assert!(app.side == Side::Search && app.search.query == "task-todo: path:Work/Shed");
}

#[test]
fn suggestions_wait_until_something_is_written() {
    let files = [("A.md", "a #gar b\n[[Bed]]\nend"), ("Beds.md", "#garden #garage")];
    let (_d, mut h) = harness("suggest-late", &files, Look::Live);
    let labels = |h: &Ui| h.state().complete.labels().join(" ");
    let head = |h: &Ui| h.state().tab().unwrap().view.sels[0].head;
    h.run_steps(4);
    // Moving through a tag or a link offers nothing, so the arrow keys keep moving.
    for _ in 0..5 {
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(labels(&h), "");
    }
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert!(labels(&h).is_empty() && head(&h) > 9, "{}", head(&h));
    key(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!((labels(&h).as_str(), head(&h)), ("", 5));
    typed(&mut h, "d");
    assert_eq!(labels(&h), "");
    key(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(labels(&h), "gar garage garden");
    // They stay while the cursor does not leave the word.
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(labels(&h), "garage garden");
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(labels(&h), "");
    key(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(labels(&h), "");
}

#[test]
fn properties_are_shown_as_what_they_are() {
    use chrono::{Days, Local};
    let day = |n| (Local::now().date_naive() + Days::new(n)).format("%Y-%m-%d").to_string();
    let top = "---\ntags:\n  - one\n  - two\ndone: false\ndue: 2027-03-01T10:30\nnext:\n---\n";
    let (_d, mut h) = harness("properties", &[("A.md", &format!("{top}Text"))], Look::Live);
    let set = |h: &mut Ui, at: usize| {
        h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(at)];
        key(h, Modifiers::NONE, Key::ArrowLeft);
        h.run_steps(3);
    };
    let place = |h: &mut Ui, find: &str| {
        let at = pos_of(h, find);
        spot(h, at)
    };
    h.run_steps(4);
    let before = place(&mut h, "Text").y;
    h.get_by_role_and_label(Role::CheckBox, "done").click();
    h.run_steps(3);
    assert!(text(&mut h).contains("done: true\n"));
    // Nothing moves when the cursor comes to a value.
    for find in ["one", "two", "true", "2027"] {
        let at = pos_of(&mut h, find) + 2;
        set(&mut h, at);
        assert_eq!(place(&mut h, "Text").y, before, "{find}");
    }
    let at = pos_of(&mut h, "true") + 2;
    set(&mut h, at);
    key(&mut h, CTRL, Key::L);
    assert!(text(&mut h).contains("done: false\n"), "the command for tasks works as well");
    // A click on a date asks for another one, and the time stays.
    let at = place(&mut h, "2027");
    click(&mut h, at + vec2(20.0, 0.0), PointerButton::Primary, 1);
    h.run_steps(3);
    typed(&mut h, "tomorrow");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(text(&mut h).contains(&format!("due: {}T10:30\n", day(1))));
    // An empty property can become one.
    let at = pos_of(&mut h, "next:") + 5;
    set(&mut h, at);
    key(&mut h, Modifiers::ALT, Key::D);
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(text(&mut h).contains(&format!("next: {}\n---\nText", day(0))));
    key(&mut h, Modifiers::ALT, Key::D);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Remove").click();
    h.run_steps(3);
    assert!(text(&mut h).contains("next: \n---\nText"));
}

#[test]
fn properties_are_written_with_suggestions() {
    use chrono::{Days, Local};
    let other =
        |status, due| format!("---\nstatus: {status}\ndue: {due}\ntags: [work, home]\n---\nx");
    let files = [
        ("A.md", "Text".to_owned()),
        ("B.md", other("draft", "2026-01-02")),
        ("C.md", other("draft", "2026-01-03")),
        ("D.md", other("done", "")),
        ("E.md", "---\nstatus: draft\nseen: false\n---\n".to_owned()),
        ("F.md", "---\ntitle: Garden\n---\n".to_owned()),
    ];
    let refs: Vec<_> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
    let (_d, mut h) = harness("properties-new", &refs, Look::Live);
    let labels = |h: &Ui| h.state().complete.labels().join(" ");
    let press = |h: &mut Ui, k: Key| key(h, Modifiers::NONE, k);
    key(&mut h, CTRL, Key::Semicolon);
    assert_eq!(text(&mut h), "---\n\n---\nText");
    let all = "status due tags seen title aliases";
    assert_eq!(labels(&h), all, "the most common ones come first");
    typed(&mut h, "st");
    press(&mut h, Key::Enter);
    // Values follow at once, and one of them has to be chosen.
    assert_eq!((text(&mut h).as_str(), &*labels(&h)), ("---\nstatus: \n---\nText", "draft done"));
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(labels(&h), "due tags seen title aliases");
    typed(&mut h, "due");
    press(&mut h, Key::Enter);
    typed(&mut h, "tom");
    press(&mut h, Key::Enter);
    let day = (Local::now().date_naive() + Days::new(1)).to_string();
    assert_eq!(text(&mut h), format!("---\nstatus: done\ndue: {day}\n---\nText"));
    // Lists go on with every Enter until there is nothing more to add.
    press(&mut h, Key::Enter);
    typed(&mut h, "tag");
    press(&mut h, Key::Tab);
    typed(&mut h, "wo");
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(labels(&h), "home", "what is there already is not offered again");
    typed(&mut h, "new");
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    typed(&mut h, "seen: ");
    assert_eq!(labels(&h), "false true");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    typed(&mut h, "More ");
    let tags = "tags:\n  - work\n  - new\n";
    let want = format!("---\nstatus: done\ndue: {day}\n{tags}seen: false\n---\nMore Text");
    assert_eq!(text(&mut h), want);
    // Nor does a text that is only like another one, while one of a few usual words is meant.
    let at = pos_of(&mut h, "seen: false") + 11;
    h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(at)];
    press(&mut h, Key::Enter);
    typed(&mut h, "title: Gard");
    assert_eq!(labels(&h), "Garden");
    press(&mut h, Key::Enter);
    assert!(text(&mut h).contains("seen: false\ntitle: Gard\n\n---"));
    press(&mut h, Key::Enter);
    // A tag that is complete does not turn into a longer one with the next Enter.
    typed(&mut h, "#work/later #work");
    press(&mut h, Key::Enter);
    assert!(text(&mut h).ends_with("#work/later #work\nMore Text"));
    // The menu of blocks leads there as well.
    typed(&mut h, "/prop");
    press(&mut h, Key::Enter);
    assert_eq!(labels(&h), "aliases");
    typed(&mut h, "x");
    let now = text(&mut h);
    assert!(now.contains("title: Gard\nx\n---\n") && now.ends_with("#work\nMore Text"), "{now}");
}

#[test]
fn misspelled_words_are_corrected() {
    let dir = crate::spell::tests::folder("ui");
    let words = ["water", "the", "garden", "tomatoes", "every", "day"];
    crate::spell::tests::write(&dir, "en_US", "UTF-8", &words);
    let note = "Watr the gardn every day\n\nFlintish tomatos";
    let (_d, mut h) = harness("spelling", &[("A.md", note)], Look::Live);
    let app = h.state_mut();
    app.paths.dictionaries = vec![dir.clone()];
    app.spelling = crate::spell::Spelling::new(Some(dir.join("words.txt")));
    app.read_dictionaries(&Context::default());
    h.state_mut().spelling.wait();
    h.run_steps(3);
    let labels = |h: &mut Ui| {
        // Corrections are looked for in the background.
        for _ in 0..200 {
            if !h.state().complete.labels().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_steps(1);
        }
        h.state().complete.labels().join("|")
    };
    let press = |h: &mut Ui, k: Key| key(h, Modifiers::NONE, k);
    press(&mut h, Key::F7);
    assert_eq!(labels(&mut h), "Water|Add to the dictionary");
    press(&mut h, Key::Enter);
    assert_eq!(text(&mut h), "Water the gardn every day\n\nFlintish tomatos");
    // The same key goes on, and leaves what it passes.
    press(&mut h, Key::F7);
    assert_eq!(labels(&mut h), "garden|Add to the dictionary");
    press(&mut h, Key::F7);
    assert_eq!(labels(&mut h), "Add to the dictionary");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert!(h.state().spelling.right("Flintish"));
    let list = || fs::read_to_string(dir.join("words.txt")).unwrap();
    assert_eq!(list(), "Flintish\n");
    h.run_steps(2);
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!((h.state().spelling.right("Flintish"), list()), (false, String::new()));
    // The menu offers the same for the word under the pointer.
    let at = spot(&mut h, 12);
    click(&mut h, at, PointerButton::Secondary, 1);
    for _ in 0..200 {
        if h.query_by_label_contains("garden").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    h.query_all_by_label_contains("garden").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(text(&mut h), "Water the garden every day\n\nFlintish tomatos");
    h.state_mut().config.spelling = false;
    let ctx = h.ctx.clone();
    h.state_mut().read_dictionaries(&ctx);
    press(&mut h, Key::F7);
    assert!(h.state().toast.as_ref().unwrap().text.contains("turned off"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn searches_in_a_note_are_written_with_suggestions() {
    let files = [
        ("A.md", ""),
        ("Two words/B.md", "---\nstatus: draft\n---\n#garden/soil"),
        ("C.md", "---\nstatus: draft\n---\n#garden"),
    ];
    let (_d, mut h) = harness("query-new", &files, Look::Live);
    let labels = |h: &Ui| h.state().complete.labels().join("|");
    let enter = |h: &mut Ui| key(h, Modifiers::NONE, Key::Enter);
    let query = |h: &mut Ui| {
        let all = text(h);
        let all = all.strip_prefix("```query\n").and_then(|t| t.strip_suffix("\n```"));
        all.expect("a block").to_owned()
    };
    typed(&mut h, "/search");
    enter(&mut h);
    assert!(labels(&h).starts_with("\"two words\"|-word|"), "what can be typed is offered at once");
    typed(&mut h, "ta");
    assert_eq!(labels(&h), "tag:name|task-todo:");
    enter(&mut h);
    assert_eq!((query(&mut h).as_str(), &*labels(&h)), ("tag:", "garden|garden/soil"));
    typed(&mut h, "soil");
    enter(&mut h);
    typed(&mut h, " ");
    assert_eq!((query(&mut h).as_str(), &*labels(&h)), ("tag:garden/soil ", ""));
    typed(&mut h, "-path:tw");
    enter(&mut h);
    typed(&mut h, " [st");
    enter(&mut h);
    assert_eq!(labels(&h), "draft");
    typed(&mut h, "dr");
    enter(&mut h);
    assert_eq!(query(&mut h), "tag:garden/soil -path:\"Two words\" [status:draft]");
}

#[test]
fn text_moves_to_a_note_of_its_own() {
    let old = "First.\n\n## Soil\n\nWet and heavy.\n\n## End\n";
    let files = [("A.md", old), ("B.md", "[[A#Soil]]"), ("Empty.md", "")];
    let (d, mut h) = harness("extract", &files, Look::Live);
    let at = spot(&mut h, old.find("heavy").unwrap());
    click(&mut h, at, PointerButton::Primary, 1);
    let top = spot(&mut h, old.find("Soil").unwrap());
    click(&mut h, top, PointerButton::Primary, 1);
    key(&mut h, CTRL | Modifiers::SHIFT, Key::N);
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), "First.\n\n[[Soil]]\n\n## End\n");
    assert_eq!(read(&d, "Soil.md"), "Wet and heavy.\n");
    assert_eq!(read(&d, "B.md"), "[[Soil]]");
    assert_eq!(current(&h), "A.md");
    assert_eq!(h.state().toast.as_ref().unwrap().text, "Moved to \"Soil\"");
    // Writing goes on behind the link.
    typed(&mut h, " is done");
    assert!(text(&mut h).contains("[[Soil]] is done\n"));
    for _ in 0..8 {
        key(&mut h, Modifiers::NONE, Key::Backspace);
    }
    h.state_mut().undo_files();
    h.run_steps(2);
    assert_eq!((read(&d, "A.md"), read(&d, "B.md")), (old.into(), "[[A#Soil]]".into()));
    assert!(!d.0.join("Notes/Soil.md").exists());
    // There is nothing in an empty note.
    h.state_mut().open_note(Path::new("Empty.md"), To::Here);
    h.run_steps(2);
    key(&mut h, CTRL | Modifiers::SHIFT, Key::N);
    assert_eq!(h.state().toast.as_ref().unwrap().text, "There is no text to move here");
}

#[test]
fn a_tag_gets_another_name_in_all_notes() {
    let files = [
        ("A.md", "---\ntags: [garden/soil, idea]\n---\nAbout #garden here"),
        ("B.md", "#Garden/plants and `#garden`"),
        ("C.md", "#idea"),
    ];
    let (d, mut h) = harness("tags", &files, Look::Live);
    let before = [read(&d, "A.md"), read(&d, "B.md")];
    h.state_mut().side = Side::Tags;
    h.run_steps(3);
    let row = |h: &Ui, name: &str| {
        let found = h.query_by_role_and_label(Role::ListItem, name);
        found.map(|n| n.rect())
    };
    let garden = row(&h, "garden").unwrap();
    assert!(row(&h, "garden/soil").is_none());
    // The arrow opens it, and the name leads to its notes.
    click(&mut h, garden.left_center() + vec2(12.0, 0.0), PointerButton::Primary, 1);
    h.run_steps(2);
    assert!(row(&h, "garden/soil").is_some() && row(&h, "garden/plants").is_some());
    shot(&mut h, "tags");
    click(&mut h, garden.center(), PointerButton::Primary, 1);
    assert!(h.state().side == Side::Search && h.state().search.query == "#garden");
    // A right click in a note leads to the name as well.
    let at = text(&mut h).find("#garden here").unwrap();
    let at = spot(&mut h, at + 3);
    click(&mut h, at, PointerButton::Secondary, 1);
    h.run_steps(2);
    h.get_by_label_contains("Rename in all notes").click();
    h.run_steps(4);
    typed(&mut h, "home /green");
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), before[0].replace("garden", "home/green"));
    assert_eq!(read(&d, "B.md"), "#home/green/plants and `#garden`");
    assert!(row(&h, "home/green/plants").is_some(), "it stays open");
    assert_eq!(read(&d, "C.md"), "#idea");
    h.state_mut().undo_files();
    h.run_steps(3);
    assert_eq!([read(&d, "A.md"), read(&d, "B.md")], before);
}

#[test]
fn the_tree_works_with_the_keyboard() {
    let files = [("A.md", "[[C]]"), ("d/B.md", "b"), ("d/C.md", "c"), ("e.pdf", "")];
    let (d, mut h) = harness("tree", &files, Look::Live);
    let ctx = Context::default();
    let press = |h: &mut Ui, keys: &[Key]| {
        for k in keys {
            key(h, Modifiers::NONE, *k);
        }
    };
    let exists = |p: &str| d.0.join("Notes").join(p).exists();
    let ui = h.ctx.clone();
    h.state_mut().run(Cmd::Files, &ui);
    h.run_steps(2);
    // From the note in front up to the folder, into it, and to its second note.
    press(&mut h, &[Key::ArrowUp, Key::ArrowRight, Key::ArrowRight, Key::ArrowDown, Key::Enter]);
    assert_eq!(current(&h), "d/C.md");
    // A new name can be typed in place, and links follow it.
    h.state_mut().run(Cmd::Files, &ui);
    h.run_steps(2);
    press(&mut h, &[Key::F2]);
    typed(&mut h, "New/ name");
    press(&mut h, &[Key::Enter]);
    assert!(exists("d/New name.md") && read(&d, "A.md") == "[[New name]]");
    assert_eq!(current(&h), "d/New name.md");
    h.state_mut().run(Cmd::Files, &ui);
    h.run_steps(2);
    press(&mut h, &[Key::F2]);
    typed(&mut h, "x");
    press(&mut h, &[Key::Escape]);
    assert!(exists("d/New name.md"), "Escape leaves the name alone");
    press(&mut h, &[Key::Delete]);
    assert!(!exists("d/New name.md"));
    key(&mut h, CTRL, Key::Z);
    assert!(exists("d/New name.md"));
    h.state_mut().undo_files();
    assert!(exists("d/C.md") && read(&d, "A.md") == "[[C]]");
    // The other way to move something is to choose a folder.
    h.state_mut().show(Overlay::Move("e.pdf".into()));
    h.run_steps(2);
    typed(&mut h, "Papers/2026");
    press(&mut h, &[Key::Enter]);
    assert!(exists("Papers/2026/e.pdf"));
    h.state_mut().open_note(Path::new("d/B.md"), To::Reuse);
    h.state_mut().run(Cmd::CopyNote, &ctx);
    assert_eq!((current(&h).as_str(), read(&d, "d/B 1.md").as_str()), ("d/B 1.md", "b"));
}

#[test]
fn the_tree_takes_what_is_dropped_on_it() {
    let files = [("A.md", ""), ("d/B.md", "b"), ("e/f/C.md", "c")];
    let (d, mut h) = harness("drop", &files, Look::Live);
    let exists = |p: &str| d.0.join("Notes").join(p).exists();
    let row = |h: &Ui, name: &str| h.get_by_role_and_label(Role::ListItem, name).rect().center();
    let (from, to) = (row(&h, "A"), row(&h, "d"));
    drag(&mut h, from, to);
    assert!(exists("d/A.md"));
    // Dropping on something in a folder means the folder as well.
    h.get_by_role_and_label(Role::ListItem, "d").click();
    h.run_steps(2);
    let (from, to) = (row(&h, "e"), row(&h, "B"));
    drag(&mut h, from, to);
    assert!(exists("d/e/f/C.md") && !exists("e"));
    // A folder cannot go into itself, and nothing below the rows is the top of the vault.
    let (from, to) = (row(&h, "d"), row(&h, "e"));
    drag(&mut h, from, to);
    assert!(exists("d/e/f/C.md"));
    let (from, end) = (row(&h, "e"), row(&h, "B") + vec2(0.0, 120.0));
    drag(&mut h, from, end);
    assert!(exists("e/f/C.md"));
}

#[test]
fn new_folders_get_their_name_in_the_tree() {
    let (d, mut h) = harness("folder", &[("A.md", "a")], Look::Live);
    let at = h.get_by_role_and_label(Role::ListItem, "A").rect().center();
    // The menu of the tree stands next to the button for new notes.
    let menu = h.get_by_label("New note (Ctrl+N)").rect().center() - vec2(30.0, 0.0);
    click(&mut h, menu, PointerButton::Primary, 1);
    h.get_by_label_contains("New folder").click();
    h.run_steps(4);
    typed(&mut h, "Plans");
    // Clicking somewhere else is as good as pressing Enter.
    click(&mut h, at + vec2(0.0, 28.0), PointerButton::Primary, 1);
    assert!(d.0.join("Notes/Plans").is_dir(), "{:?}", h.state().vault.as_ref().unwrap().folders);
    let folder = h.get_by_role_and_label(Role::ListItem, "Plans").rect();
    h.event(Event::PointerMoved(folder.center()));
    h.run_steps(2);
    h.get_by_label("New note in Plans").click();
    h.run_steps(4);
    assert_eq!(current(&h), "Plans/Untitled.md");
    typed(&mut h, "First");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typed(&mut h, "text");
    assert_eq!((current(&h).as_str(), text(&mut h).as_str()), ("Plans/First.md", "text"));
}

#[test]
fn changes_to_files_can_be_taken_back() {
    let files = [("A.md", "[[B]] ![[p.png]]"), ("d/B.md", "b"), ("d/p.png", ""), ("d/e/C.md", "c")];
    let (d, mut h) = harness("undo", &files, Look::Live);
    let exists = |p: &str| d.0.join("Notes").join(p).exists();
    let undo = |h: &mut Ui| {
        h.run_steps(1);
        h.get_by_label("Undo").click();
        h.run_steps(3);
    };
    // Something that was not saved yet must survive all of this.
    h.state_mut().open_note(Path::new("d/B.md"), To::NewTab);
    h.run_steps(3);
    typed(&mut h, "new ");
    h.state_mut().trash(Path::new("d"));
    h.run_steps(2);
    assert!(!exists("d") && exists(".trash/d/e/C.md"));
    assert_eq!(current(&h), "A.md", "its tabs are closed");
    h.get_by_label("Moved \"d\" to the trash");
    undo(&mut h);
    assert_eq!((read(&d, "d/B.md").as_str(), exists(".trash/d")), ("new b", false));
    // Folders and pictures can be renamed, with an ending that stays.
    h.state_mut().rename(Path::new("d/p.png"), "d/x y");
    assert_eq!(read(&d, "A.md"), "[[B]] ![[x y.png]]");
    h.run_steps(2);
    h.get_by_label("Updated links in 1 note");
    h.state_mut().open_note(Path::new("d/e/C.md"), To::NewTab);
    h.state_mut().rename(Path::new("d"), "f/v1.2");
    h.run_steps(2);
    assert_eq!(current(&h), "f/v1.2/e/C.md");
    h.get_by_label("Moved to f");
    undo(&mut h);
    assert_eq!(current(&h), "d/e/C.md");
    assert!(!exists("f") && exists("d/x y.png"));
    h.state_mut().run(Cmd::UndoFiles, &Context::default());
    assert_eq!(read(&d, "A.md"), "[[B]] ![[p.png]]");
    h.state_mut().run(Cmd::UndoFiles, &Context::default());
    h.run_steps(2);
    h.get_by_label("Nothing to undo");
    // A name that is taken changes nothing.
    h.state_mut().rename(Path::new("A.md"), "d/B");
    assert!(exists("A.md") && read(&d, "d/B.md") == "new b");
}

#[test]
fn formatting_keys_leave_other_fields_alone() {
    let (_d, mut h) = harness("elsewhere", &[("A.md", "word")], Look::Live);
    key(&mut h, CTRL, Key::B);
    assert_eq!(text(&mut h), "**word**");
    key(&mut h, CTRL | Modifiers::SHIFT, Key::F);
    typed(&mut h, "x");
    key(&mut h, CTRL, Key::B);
    assert_eq!((text(&mut h).as_str(), h.state().search.query.as_str()), ("**word**", "x"));
}

/// Presses and releases a mouse button `n` times.
fn click(h: &mut Ui, pos: Pos2, button: PointerButton, n: usize) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false].repeat(n) {
        h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Where a position of the note in front is on the screen.
fn spot(h: &mut Ui, at: usize) -> Pos2 {
    h.state_mut().tab_mut().unwrap().view.probe.0 = at;
    h.run_steps(1);
    h.state().tab().unwrap().view.probe.1.center() + vec2(3.0, 0.0)
}

#[test]
fn the_bar_above_selected_text_formats_it() {
    let (_d, mut h) = harness("bar", &[("A.md", "some plain words here")], Look::Live);
    let at = spot(&mut h, 7);
    assert!(h.query_by_label("Bold (Ctrl+B)").is_none());
    click(&mut h, at, PointerButton::Primary, 2);
    let bold = h.get_by_label("Bold (Ctrl+B)").rect().center();
    click(&mut h, bold, PointerButton::Primary, 1);
    assert_eq!(text(&mut h), "some **plain** words here");
    // The bar stays for the next button, and the caret stays in the text.
    let italic = h.get_by_label("Italic (Ctrl+I)").rect().center();
    click(&mut h, italic, PointerButton::Primary, 1);
    assert_eq!(text(&mut h), "some ***plain*** words here");
    typed(&mut h, "new");
    assert_eq!(text(&mut h), "some ***new*** words here");
    assert!(h.query_by_label("Bold (Ctrl+B)").is_none());
}

#[test]
fn right_click_offers_what_fits_the_place() {
    let table = "| b | 2 |\n|---|---|\n| c | 3 |\n| a | 1 |\n\n[[A]] text";
    let (_d, mut h) = harness("menu", &[("A.md", table)], Look::Live);
    let at = spot(&mut h, table.find("c |").unwrap());
    click(&mut h, at, PointerButton::Secondary, 1);
    assert!(h.query_by_label("Open link").is_none());
    h.get_by_label_contains("Column").click();
    h.run_steps(4);
    h.get_by_label_contains("Sort ascending").click();
    h.run_steps(4);
    assert!(text(&mut h).contains("| a   | 1   |\n| c   | 3   |"), "{}", text(&mut h));
    let link = text(&mut h).find("[[A]]").unwrap();
    let at = spot(&mut h, link + 2);
    click(&mut h, at, PointerButton::Secondary, 1);
    h.get_by_label_contains("Open in new tab").click();
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(2);
    // Cutting from the menu takes the line, like Ctrl+X without a selection.
    let words = text(&mut h).find("text").unwrap();
    let at = spot(&mut h, words + 2);
    click(&mut h, at, PointerButton::Secondary, 1);
    h.get_by_label_contains("Cut").click();
    h.run_steps(4);
    assert!(!text(&mut h).contains("text"));
}

#[test]
fn appearance_settings_apply_and_survive_a_restart() {
    let (d, mut h) = harness("look", &[("A.md", "[[A]]")], Look::Read);
    let ctx = h.ctx.clone();
    let before = h.state().palette.accent;
    h.state_mut().run(Cmd::Settings, &ctx);
    h.run_steps(3);
    h.get_by_label("Moss").click();
    h.run_steps(3);
    assert_ne!(h.state().palette.accent, before);
    // The page can be really black, and white with the other theme.
    h.get_by_label("Black").click();
    h.run_steps(3);
    assert_eq!(h.state().palette.page, eframe::egui::Color32::BLACK);
    h.get_by_label("Light").click();
    h.run_steps(3);
    assert_eq!(h.state().palette.page, eframe::egui::Color32::WHITE);
    h.get_by_label("Warm").click();
    h.run_steps(3);
    let page = h.state().palette.page;
    assert!(page.r() > page.b());
    h.state_mut().config.opacity = 0.5;
    h.state_mut().restyle(&ctx);
    assert!(h.state().palette.base_fill().a() < 140);
    let path = d.0.join("config.json");
    h.state().config.save(&path).unwrap();
    let loaded = Config::load(&path);
    assert_eq!((loaded.accent, loaded.opacity), (h.state().config.accent, 0.5));
    assert_eq!(loaded.tone, crate::theme::Tone::Warm);
}

#[test]
fn fonts_are_chosen_from_a_list() {
    let note = "# Words\n\nSome *slanted* and **strong** ones, `code` and more.";
    let (_d, mut h) = harness("fonts", &[("A.md", note)], Look::Read);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Settings, &ctx);
    h.state_mut().settings.part = super::settings::Part::Text;
    h.run_steps(4);
    shot(&mut h, "fonts-usual");
    let wide = |h: &Ui| {
        let p = h.state().palette;
        let job = |bold, italic| {
            let mut j = eframe::egui::text::LayoutJob::default();
            j.append(
                "A walk in the garden",
                0.0,
                crate::theme::prose(&p, 20.0, bold, italic, p.text),
            );
            h.ctx.fonts_mut(|f| f.layout_job(j)).size().x
        };
        [job(400.0, false), job(700.0, false), job(400.0, true)]
    };
    let usual = wide(&h);
    let chosen = |h: &Ui| h.state().config.text_font.clone();
    h.get_by_label("Font: Inter").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListItem, "Lora").click();
    h.run_steps(4);
    assert_eq!(chosen(&h), "Lora");
    let serif = wide(&h);
    assert!(serif != usual && serif[0] < serif[1] && serif[0] != serif[2]);
    shot(&mut h, "fonts-list");
    // The list is still open, so another one can be tried with the arrows.
    key(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!((chosen(&h).as_str(), wide(&h)), ("", usual));
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(chosen(&h), "Lora");
    // Escape brings back what was chosen before, and only closes the list.
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(chosen(&h), "");
    assert!(h.state().overlay.is_some() && h.query_by_label("Lora").is_none());
    h.get_by_label("Font: Inter").click();
    h.run_steps(4);
    typed(&mut h, "lor");
    assert_eq!(chosen(&h), "Lora");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(h.state().overlay.is_some() && h.query_by_label("Lora").is_none());
    // One that this computer does not have is remembered for the others, but not used.
    h.state_mut().config.text_font = "No Such Font".into();
    h.state_mut().restyle(&ctx);
    h.run_steps(4);
    assert_eq!(wide(&h), usual);
    h.get_by_label("Font: No Such Font").click();
    for _ in 0..100 {
        h.run_steps(1);
        if h.query_by_label("Looking for fonts\u{2026}").is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListItem, "No Such Font").is_some());
    shot(&mut h, "fonts-missing");
    key(&mut h, Modifiers::NONE, Key::Escape);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().overlay.is_none());
    assert_eq!(chosen(&h), "No Such Font");
    h.state_mut().config.text_font = "Lora".into();
    h.state_mut().restyle(&ctx);
    h.run_steps(4);
    shot(&mut h, "fonts-page");
    // Lines can be further apart, which moves everything below.
    let before = spot(&mut h, note.find("more").unwrap());
    h.state_mut().config.spacing = 2.0;
    h.state_mut().restyle(&ctx);
    h.run_steps(4);
    assert!(spot(&mut h, note.find("more").unwrap()).y > before.y + 3.0);
}

#[test]
fn shortcuts_can_be_changed() {
    let (_d, mut h) = harness("keys", &[("A.md", "word")], Look::Live);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Settings, &ctx);
    h.state_mut().settings.part = super::settings::Part::Keys;
    h.run_steps(3);
    let row = |h: &mut Ui, name: &str| {
        h.get_by_role_and_label(Role::ListItem, name).click();
        h.run_steps(3);
    };
    // Keys that something else has are taken from it, which can be undone.
    row(&mut h, "New note");
    shot(&mut h, "keys-waiting");
    key(&mut h, CTRL, Key::O);
    assert_eq!(shortcut_text(Cmd::NewNote), "Ctrl+O");
    assert_eq!(shortcut_text(Cmd::QuickOpen), "");
    shot(&mut h, "keys");
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!(shortcut_text(Cmd::NewNote), "Ctrl+N");
    assert_eq!(shortcut_text(Cmd::QuickOpen), "Ctrl+O");
    // Escape only stops waiting for keys, and keys for writing are refused.
    row(&mut h, "New note");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().overlay.is_some() && h.state().config.keys.is_empty());
    row(&mut h, "New note");
    key(&mut h, Modifiers::NONE, Key::J);
    assert!(h.query_by_label_contains("need Ctrl or Alt").is_some());
    row(&mut h, "New note");
    key(&mut h, Modifiers::ALT, Key::N);
    row(&mut h, "Go to a note, heading or command");
    key(&mut h, Modifiers::NONE, Key::Backspace);
    let keys = h.state().config.keys.clone();
    let part = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(keys, [part("NewNote", "Alt+N"), part("QuickOpen", "")].into());
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().overlay.is_none());
    key(&mut h, CTRL, Key::N);
    assert_eq!(current(&h), "A.md");
    key(&mut h, Modifiers::ALT, Key::N);
    assert_ne!(current(&h), "A.md");
    // One of them can be changed back alone.
    h.state_mut().run(Cmd::Settings, &ctx);
    h.run_steps(3);
    h.get_by_label("Reset New note").click();
    h.run_steps(3);
    assert_eq!(shortcut_text(Cmd::NewNote), "Ctrl+N");
    h.get_by_label("Reset all").click();
    h.run_steps(3);
    assert!(h.state().config.keys.is_empty());
    assert_eq!(shortcut_text(Cmd::QuickOpen), "Ctrl+O");
}

#[test]
fn colors_follow_the_desktop_until_they_are_chosen() {
    let (_d, mut h) = harness("scheme", &[("A.md", "word")], Look::Live);
    let desktop = |h: &mut Ui, theme| {
        h.input_mut().system_theme = Some(theme);
        h.run_steps(3);
        h.state().palette.dark
    };
    use eframe::egui::Theme;
    assert!(!desktop(&mut h, Theme::Light));
    assert!(desktop(&mut h, Theme::Dark));
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Theme, &ctx);
    assert!(!desktop(&mut h, Theme::Dark));
    // The settings bring it back.
    h.state_mut().run(Cmd::Settings, &ctx);
    h.run_steps(3);
    h.get_by_label("Same as the desktop").click();
    h.run_steps(3);
    assert!(h.state().palette.dark);
    h.get_by_label("Light").click();
    h.run_steps(3);
    assert!(!desktop(&mut h, Theme::Dark));
}

#[test]
fn everything_can_be_larger() {
    let (_d, mut h) = harness("zoom", &[("A.md", "word")], Look::Live);
    key(&mut h, CTRL | Modifiers::SHIFT, Key::Plus);
    key(&mut h, CTRL, Key::Equals);
    assert_eq!((h.state().config.zoom, h.ctx.zoom_factor()), (1.2, 1.2));
    key(&mut h, CTRL, Key::Minus);
    assert_eq!(h.ctx.zoom_factor(), 1.1);
    key(&mut h, CTRL, Key::Num0);
    assert_eq!(h.ctx.zoom_factor(), 1.0);
}

#[test]
fn close_button_asks_the_window_to_close() {
    let (_d, mut h) = harness("close", &[("A.md", "x")], Look::Read);
    h.get_by_label("Close").click();
    let mut closed = false;
    for _ in 0..4 {
        h.step();
        let mut views = h.output().viewport_output.values();
        closed |= views.any(|v| v.commands.contains(&eframe::egui::ViewportCommand::Close));
    }
    assert!(closed);
}

/// Reads every note of a folder and compares the files afterwards. Use a copy of a real folder:
/// `FLINT_SMOKE=/tmp/copy cargo test untouched -- --ignored --nocapture`
#[test]
#[ignore = "needs a folder of notes"]
fn reading_leaves_every_file_untouched() {
    let Some(root) = std::env::var_os("FLINT_SMOKE").map(PathBuf::from) else { return };
    let files = || -> std::collections::BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
        walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(|e| {
                let time = e.metadata().unwrap().modified().unwrap();
                (e.path().to_owned(), (fs::read(e.path()).unwrap(), time))
            })
            .collect()
    };
    let before = files();
    let dir = Dir(crate::system::real(&std::env::temp_dir())
        .unwrap()
        .join(format!("flint-smoke-{}", std::process::id())));
    let mut h = start(&dir.0, Config { vault: Some(root.clone()), ..Default::default() });
    let notes: Vec<PathBuf> = h.state().vault.as_ref().unwrap().notes.keys().cloned().collect();
    for path in &notes {
        assert!(h.state_mut().open_note(path, To::Here));
        for look in [Look::Live, Look::Read, Look::Source] {
            h.state_mut().tab_mut().unwrap().look = look;
            h.run_steps(2);
            key(&mut h, CTRL, Key::End);
            key(&mut h, Modifiers::NONE, Key::ArrowUp);
            key(&mut h, CTRL, Key::Home);
            key(&mut h, Modifiers::NONE, Key::ArrowDown);
        }
    }
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Graph, &ctx);
    h.run_steps(5);
    assert!(h.state_mut().save_all());
    h.state_mut().write_session();
    drop(h);
    assert!(before == files());
    println!("{} notes, {} files, nothing changed", notes.len(), before.len());
}

#[test]
fn pictures_files_and_notes_land_in_the_text() {
    let files = [("d/A.md", "one two"), ("d/B.md", "b"), ("Pic.png", "")];
    let (d, mut h) = harness("attach", &files, Look::Live);
    let image = eframe::egui::ColorImage::filled([3, 2], eframe::egui::Color32::RED);
    key(&mut h, CTRL, Key::End);
    h.event(Event::PasteImage(std::sync::Arc::new(image)));
    h.run_steps(4);
    assert_eq!(text(&mut h), "one two![[A.png]]");
    let png = image::open(d.0.join("Notes/Attachments/A.png")).unwrap();
    assert_eq!((png.width(), png.to_rgba8()[(0, 0)]), (3, image::Rgba([255, 0, 0, 255])));
    // Dragging from the tree writes a link where it is dropped.
    let from = h.get_by_role_and_label(Role::ListItem, "B").rect().center();
    let to = spot(&mut h, 4) - vec2(3.0, 0.0);
    drag(&mut h, from, to);
    assert_eq!(text(&mut h), "one [[B]]two![[A.png]]");
    assert_eq!(current(&h), "d/A.md");
    // Files from outside are copied, files of the vault only linked.
    let report = d.0.join("Report.pdf");
    fs::write(&report, "pdf").unwrap();
    key(&mut h, CTRL, Key::End);
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.state_mut().attach_files(&[report, d.0.join("Notes/Pic.png")]);
    assert!(text(&mut h).ends_with("\n[[Report.pdf]]![[Pic.png]]"), "{}", text(&mut h));
    assert_eq!(read(&d, "Attachments/Report.pdf"), "pdf");
}

#[test]
fn web_pages_are_pasted_with_their_formatting() {
    let (_d, mut h) = harness("web", &[("A.md", "one two\n\n```\ncode\n```\n")], Look::Live);
    let copy = |html: &str| crate::clip::HTML.with(|h| *h.borrow_mut() = Some(html.to_owned()));
    let paste = |h: &mut Ui, s: &str| {
        h.event(Event::Paste(s.into()));
        h.run_steps(3);
    };
    copy("<p>a <b>bold</b> <a href='https://a.b/'>link</a></p>");
    key(&mut h, CTRL, Key::ArrowRight);
    paste(&mut h, "a bold link");
    assert!(text(&mut h).starts_with("onea **bold** [link](https://a.b/) two\n"));
    key(&mut h, CTRL, Key::Z);
    // Without formatting if that was asked for, or if the clipboard is about something else.
    key(&mut h, CTRL | Modifiers::SHIFT, Key::V);
    paste(&mut h, "a bold link");
    assert!(text(&mut h).starts_with("onea bold link two\n"));
    key(&mut h, CTRL, Key::Z);
    paste(&mut h, "other");
    assert!(text(&mut h).starts_with("oneother two\n"));
    key(&mut h, CTRL, Key::Z);
    // Blocks get lines of their own.
    copy("<h2>Title</h2><ul><li>x</li></ul>");
    paste(&mut h, "Title\nx");
    assert!(text(&mut h).starts_with("one\n\n## Title\n\n- x\n\n two\n"), "{}", text(&mut h));
    key(&mut h, CTRL, Key::Z);
    let at = text(&mut h).find("code").unwrap();
    h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(at)];
    paste(&mut h, "Title\nx");
    assert_eq!(text(&mut h), "one two\n\n```\nTitle\nxcode\n```\n", "code stays as it is");
}

/// Waits until nothing goes on in the background any more.
fn settle(h: &mut Ui) {
    let start = std::time::Instant::now();
    while h.state().busy() {
        assert!(start.elapsed().as_secs() < 20, "still busy");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.run_steps(1);
    }
    h.run_steps(2);
}

#[test]
fn notes_go_to_other_programs() {
    use crate::clip::{HTML, TEXT};
    use crate::system::OPENED;
    let note = "a [[B]] **b** [c][1]\n\n[1]: https://a.b\n";
    let (d, mut h) = harness("share", &[("A.md", note), ("B.md", "# B\n\nb")], Look::Live);
    let copied = || (HTML.with(|h| h.borrow().clone().unwrap()), TEXT.with(|t| t.borrow().clone()));
    let said = |h: &Ui| h.state().toast.as_ref().unwrap().text.clone();
    // What is selected is copied in both forms, and Flint pastes its own as it was.
    h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::new(0, 20)];
    key(&mut h, Modifiers::ALT, Key::C);
    settle(&mut h);
    let (html, plain) = copied();
    assert!(html.ends_with(">a B <strong>b</strong> <a href=\"https://a.b\">c</a>"), "{html}");
    assert_eq!((plain.as_str(), said(&h).as_str()), (&note[..20], "Copied with formatting"));
    key(&mut h, CTRL, Key::End);
    h.event(Event::Paste(plain));
    h.run_steps(3);
    assert_eq!(text(&mut h), format!("{note}{}", &note[..20]));
    // With nothing selected it is the whole note.
    key(&mut h, Modifiers::ALT, Key::C);
    settle(&mut h);
    assert_eq!(copied().1, text(&mut h));
    assert_eq!(said(&h), "Copied \u{201c}A\u{201d} with its formatting");
    // The page for the printer is not in the vault.
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Print, &ctx);
    settle(&mut h);
    let page = OPENED.with(|o| o.borrow_mut().pop()).unwrap();
    assert!(page.ends_with("state/print.html"), "{page:?}");
    assert!(fs::read_to_string(&page).unwrap().contains("<strong>b</strong>"));
    // A page that was saved can be opened from the notice.
    let page = d.0.join("B.html");
    h.state_mut().shared(Outcome::Page(Some(Ok(page.clone()))));
    h.run_steps(2);
    assert_eq!(said(&h), "Exported as B.html");
    h.get_by_label("Open").click();
    h.run_steps(2);
    assert_eq!(OPENED.with(|o| o.borrow_mut().pop()), Some(page));
    assert!(h.state().toast.is_none());
    // Any note can be exported from its menu.
    h.get_by_role_and_label(Role::ListItem, "B").click_secondary();
    h.run_steps(3);
    h.get_by_label_contains("Export").click();
    h.run_steps(3);
    shot(&mut h, "export-menu");
    h.get_by_label_contains("Copy with formatting").click();
    h.run_steps(2);
    settle(&mut h);
    assert_eq!(copied().1, "# B\n\nb");
    assert!(copied().0.contains("<h1>B</h1>"));
}

/// Waits until the graph has found its shape.
fn calm(h: &mut Ui) {
    let start = std::time::Instant::now();
    h.run_steps(1);
    while !h.state().graph.is_still() {
        assert!(start.elapsed().as_secs() < 20, "still moving");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.run_steps(1);
    }
    h.run_steps(90);
}

#[test]
fn the_graph_leads_to_notes() {
    let (d, mut h) = harness(
        "graph",
        &[
            ("Home.md", "[[Seeds]] [[Plan]]"),
            ("Garden/Seeds.md", "[[Home]] peas #idea"),
            ("Garden/Plan.md", "[[Seeds]] [[Later]]"),
            ("Work/Desk.md", "[[Plan]]"),
        ],
        Look::Live,
    );
    let point = |h: &mut Ui, at: Pos2| {
        h.event(Event::PointerMoved(at));
        h.run_steps(20);
    };
    key(&mut h, CTRL, Key::G);
    calm(&mut h);
    // Everything fits on the page without touching the corners.
    for name in ["Home", "Seeds", "Plan", "Desk", "Later"] {
        let at = h.state().graph.spot(name);
        assert!((320.0..880.0).contains(&at.x) && (90.0..720.0).contains(&at.y), "{name} {at:?}");
    }
    let at = h.state().graph.spot("Plan");
    point(&mut h, at);
    shot(&mut h, "graph-point");
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(current(&h), "Garden/Plan.md");
    // Going back shows it as it was.
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    h.run_steps(2);
    assert_eq!(h.state().graph.spot("Plan"), at);
    // Something can be dragged. What it is linked to comes along, and it does not jump back.
    let (to, home) = (at + vec2(150.0, 60.0), h.state().graph.spot("Home"));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.event(Event::PointerMoved(at));
    h.event(button(at, true));
    h.run_steps(1);
    for _ in 0..80 {
        h.event(Event::PointerMoved(to));
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!((h.state().graph.spot("Plan") - to).length() < 1.0);
    assert!(h.state().graph.spot("Home").x > home.x + 10.0);
    h.event(button(to, false));
    calm(&mut h);
    assert!(h.state().graph.spot("Plan").x > at.x + 60.0);
    // The wheel makes it larger around the pointer.
    let (far, near) = (h.state().graph.spot("Desk"), h.state().graph.spot("Plan"));
    point(&mut h, near);
    h.event(Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: eframe::egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: eframe::egui::MouseWheelSource::Wheel,
    });
    h.run_steps(30);
    let g = &h.state().graph;
    assert!((g.spot("Plan") - near).length() < 2.0);
    assert!((g.spot("Desk") - g.spot("Plan")).length() > 1.2 * (far - near).length());
    // Its menu can limit the graph to what is around a note.
    h.state_mut().graph.look_at_all();
    calm(&mut h);
    let at = h.state().graph.spot("Desk");
    click(&mut h, at, PointerButton::Secondary, 1);
    shot(&mut h, "graph-menu");
    h.get_by_label_contains("Show only what is around it").click();
    h.run_steps(2);
    calm(&mut h);
    let shown = |h: &Ui| h.state().graph.summary();
    assert_eq!(shown(&h), "4 notes   5 links", "two links away from the desk");
    h.get_by_label("What to show").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Only around the open note").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "Tags").click();
    h.run_steps(3);
    shot(&mut h, "graph-options");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(shown(&h), "4 notes   6 links");
    // The filter is a search, and Escape takes it away.
    key(&mut h, CTRL, Key::F);
    typed(&mut h, "path:Garden");
    assert_eq!(shown(&h), "2 notes   3 links");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(shown(&h), "4 notes   6 links");
    // Options are remembered, but not the filter.
    typed(&mut h, "x");
    h.state_mut().write_session();
    let config = h.state().config.clone();
    drop(h);
    let h = start(&d.0, config);
    let options = &h.state().graph.options;
    assert!(options.tags && options.filter.is_empty());
}

#[test]
fn commands_from_the_list_lead_to_where_they_should() {
    let (_d, mut h) = harness("lead", &[("A.md", "one two\n"), ("B.md", "two")], Look::Live);
    let run = |h: &mut Ui, name: &str| {
        let ctx = h.ctx.clone();
        h.state_mut().run(Cmd::Palette, &ctx);
        h.run_steps(3);
        typed(h, name);
        key(h, Modifiers::NONE, Key::Enter);
        h.run_steps(3);
        assert!(h.state().overlay.is_none());
    };
    run(&mut h, "search in all notes");
    typed(&mut h, "two");
    assert_eq!(h.state().search.query, "two");
    run(&mut h, "find in note");
    typed(&mut h, "one");
    assert_eq!(h.state().find.query, "one");
    // The keys move through the file tree, and nothing is written.
    run(&mut h, "go to the file tree");
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(current(&h), "B.md");
    assert_eq!(text(&mut h), "two");
    // Without a command the note goes on.
    run(&mut h, "show or hide the calendar");
    typed(&mut h, "x");
    assert_eq!(text(&mut h), "xtwo");
}

#[test]
fn sizes_are_there_again_after_a_restart() {
    let (d, mut h) = harness("sizes", &[("A.md", "x")], Look::Live);
    let edge = h.state().config.panels[0] + 8.0;
    drag(&mut h, pos2(edge, 500.0), pos2(edge + 90.0, 500.0));
    h.run_steps(3);
    let widths = h.state().config.panels;
    assert!((widths[0] - 340.0).abs() < 8.0, "{widths:?}");
    // The size of the window is kept without the zoom, which comes later.
    h.state_mut().config.zoom = 1.25;
    let ctx = h.ctx.clone();
    h.state_mut().restyle(&ctx);
    h.run_steps(3);
    assert_eq!(h.state().config.window, [1200.0, 780.0]);
    h.set_size(vec2(1000.0, 700.0));
    h.run_steps(3);
    let config = h.state().config.clone();
    assert_eq!(config.window, [1250.0, 875.0]);
    // After it was drawn, this is the width that a panel has.
    let mut again = start(&d.0, Config { zoom: 1.0, ..config });
    again.run_steps(3);
    assert_eq!(again.state().config.panels, widths);
}

#[test]
fn panels_lie_over_the_note_in_a_narrow_window() {
    use super::dock::Edge;
    let files = [("A.md", "# One\ntext [[B]]\n"), ("B.md", "# Two\nsoil\n")];
    let (_d, mut h) = harness("narrow", &files, Look::Live);
    let ctx = h.ctx.clone();
    let docked = |h: &Ui| (h.state().docked(Edge::Left), h.state().docked(Edge::Right));
    let shown = |h: &Ui| (h.state().panel_shown(Edge::Left), h.state().panel_shown(Edge::Right));
    let resize = |h: &mut Ui, width: f32| {
        h.set_size(vec2(width, 780.0));
        h.run_steps(3);
    };
    assert_eq!(docked(&h), (true, true));
    // The one at the right goes first, and nothing in the settings changes.
    resize(&mut h, 880.0);
    assert_eq!(docked(&h), (true, false));
    resize(&mut h, 620.0);
    assert_eq!(docked(&h), (false, false));
    assert!(h.state().config.left && h.state().config.right);
    // A panel that is asked for lies over the note, and leaves once a note was chosen.
    h.get_by_label("Show left panel").click();
    h.run_steps(12);
    assert_eq!(shown(&h), (true, false));
    h.get_by_role_and_label(Role::ListItem, "B").click();
    h.run_steps(12);
    assert_eq!((current(&h).as_str(), shown(&h)), ("B.md", (false, false)));
    // Escape first empties the search, then goes back to writing.
    h.state_mut().run(Cmd::Search, &ctx);
    h.run_steps(12);
    typed(&mut h, "soil");
    assert_eq!(h.state().search.query, "soil");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!((h.state().search.query.as_str(), shown(&h)), ("", (true, false)));
    key(&mut h, Modifiers::NONE, Key::Escape);
    h.run_steps(12);
    assert_eq!(shown(&h), (false, false));
    typed(&mut h, "x");
    assert_eq!(text(&mut h), "x# Two\nsoil\n");
    // So does a click beside it.
    h.state_mut().run(Cmd::RightPanel, &ctx);
    h.run_steps(12);
    assert_eq!(shown(&h), (false, true));
    shot(&mut h, "narrow");
    click(&mut h, pos2(200.0, 600.0), PointerButton::Primary, 1);
    assert_eq!(shown(&h), (false, false));
    // With more room it stays in sight beside the note.
    h.state_mut().run(Cmd::RightPanel, &ctx);
    h.state_mut().config.right = false;
    h.run_steps(12);
    resize(&mut h, 1200.0);
    assert_eq!(docked(&h), (true, true));
    // Pages without a note get all of the room.
    h.state_mut().run(Cmd::Tasks, &ctx);
    h.run_steps(3);
    assert_eq!(docked(&h), (true, false));
    assert!(h.query_by_label("Show right panel").is_none());
    h.state_mut().run(Cmd::Tasks, &ctx);
    h.run_steps(3);
    assert_eq!(docked(&h), (true, true));
    // Several panes need more room than one.
    resize(&mut h, 980.0);
    assert_eq!(docked(&h), (true, true));
    h.state_mut().run(Cmd::Split, &ctx);
    h.run_steps(3);
    assert_eq!(docked(&h), (true, false));
}

#[test]
fn a_map_shows_what_is_around_the_open_note() {
    let (_d, mut h) = harness(
        "map",
        &[
            ("Home.md", "[[Seeds]] [[Plan]]"),
            ("Garden/Seeds.md", "[[Home]] #idea"),
            ("Garden/Plan.md", "[[Seeds]]"),
            ("Desk.md", "[[Plan]]"),
            ("Alone.md", "nothing"),
        ],
        Look::Live,
    );
    let rest = |h: &mut Ui| {
        let start = std::time::Instant::now();
        h.run_steps(1);
        while !h.state().map.is_still() {
            assert!(start.elapsed().as_secs() < 20, "still moving");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.run_steps(1);
        }
        h.run_steps(60);
    };
    let names = |h: &Ui| {
        let mut all = h.state().map.labels();
        all.sort_unstable();
        all.join(" ")
    };
    rest(&mut h);
    assert_eq!(names(&h), "Home Plan Seeds");
    shot(&mut h, "map");
    // It is a way to other notes, and follows them.
    let at = h.state().map.spot("Plan");
    assert!(at.x > 950.0 && at.y > 550.0, "at the foot of the right panel, not {at:?}");
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(current(&h), "Garden/Plan.md");
    rest(&mut h);
    assert_eq!(names(&h), "Desk Home Plan Seeds");
    // A larger one is only a click away.
    let at = h.state().map.spot("Desk");
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    h.get_by_label("Open in the graph").click();
    h.run_steps(2);
    assert!(h.state().on_page(&Page::Graph));
    assert_eq!(h.state().graph.summary(), "4 notes   4 links");
    h.state_mut().open_note(Path::new("Alone.md"), To::Reuse);
    h.run_steps(3);
    assert!(h.query_by_label("Open in the graph").is_none(), "nothing to see");
    h.get_by_label("Map of links").click();
    h.run_steps(2);
    assert!(!h.state().config.map);
}

#[test]
fn cells_from_a_spreadsheet_become_a_table() {
    let (_d, mut h) = harness("cells", &[("A.md", "")], Look::Live);
    let paste = |h: &mut Ui, s: &str| {
        h.event(Event::Paste(s.into()));
        h.run_steps(3);
    };
    paste(&mut h, "Name\tAge\nAnn\t30\n");
    assert_eq!(text(&mut h), "| Name | Age |\n| ---- | --- |\n| Ann  | 30  |");
    // Inside the table they fill the cells, and the table grows.
    paste(&mut h, "31\tyes\n32\tno|t");
    let want = "| Name | Age |       |\n| ---- | --- | ----- |\n| Ann  | 31  | yes   |\n|      | 32  | no\\|t |";
    assert_eq!(text(&mut h), want);
}

#[test]
fn daily_notes_follow_the_folders_set_in_obsidian() {
    let files = [
        ("A.md", "x"),
        (".obsidian/daily-notes.json", r#"{"folder": "Log", "format": "YYYY/MM-DD"}"#),
        (".obsidian/templates.json", r#"{"folder": "Forms"}"#),
        ("Forms/Daily.md", "# {{date:YYYY}}\n- [ ] {{cursor}}\nend"),
    ];
    let (d, mut h) = harness("daily", &files, Look::Read);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 2, 3).unwrap();
    h.state_mut().open_daily(day, To::Reuse);
    h.run_steps(3);
    typed(&mut h, "plan");
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "Log/2026/02-03.md"), "# 2026\n- [ ] plan\nend");
    // The second time it is only opened.
    h.state_mut().open_note(Path::new("A.md"), To::Reuse);
    h.state_mut().open_daily(day, To::Reuse);
    assert_eq!(current(&h), "Log/2026/02-03.md");
    assert!(text(&mut h).contains("plan"));
    h.state_mut().config.daily_notes = "Mine".into();
    assert_eq!(h.state().daily_path(day), Path::new("Mine/2026/02-03.md"));
}

#[test]
fn tasks_get_due_dates() {
    use chrono::{Days, Local, NaiveDate};
    let today = Local::now().date_naive();
    let day = |n: u64| (today + Days::new(n)).format("%Y-%m-%d").to_string();
    let other = format!("- [ ] read \u{1f4c5} {}", day(0));
    let files = [("A.md", "- [ ] call\n\n![[B]]\n"), ("B.md", other.as_str())];
    let (d, mut h) = harness("due", &files, Look::Live);
    let end = |h: &mut Ui, at: usize| {
        h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(at)];
    };
    // Words after an at sign become a date, also with only a few letters.
    end(&mut h, 10);
    typed(&mut h, " @tom");
    assert_eq!(h.state().complete.labels()[0], "Tomorrow");
    key(&mut h, Modifiers::NONE, Key::Enter);
    let first = |h: &mut Ui| text(h).lines().next().unwrap_or_default().to_owned();
    assert_eq!(first(&mut h), format!("- [ ] call \u{1f4c5} {}", day(1)));
    // A click on it opens a calendar, where a day can be typed as well.
    end(&mut h, 2);
    h.run_steps(3);
    let at = spot(&mut h, 11);
    click(&mut h, at, PointerButton::Primary, 1);
    h.run_steps(3);
    typed(&mut h, "in 3 days");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(first(&mut h), format!("- [ ] call \u{1f4c5} {}", day(3)));
    key(&mut h, CTRL, Key::Z);
    assert_eq!(first(&mut h), format!("- [ ] call \u{1f4c5} {}", day(1)), "it can be undone");
    // It can be removed, and a command sets it again with the arrow keys.
    end(&mut h, 2);
    h.run_steps(3);
    let at = spot(&mut h, 11);
    click(&mut h, at, PointerButton::Primary, 1);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Remove").click();
    h.run_steps(3);
    assert_eq!(first(&mut h), "- [ ] call");
    key(&mut h, Modifiers::ALT, Key::D);
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(first(&mut h), format!("- [ ] call \u{1f4c5} {}", day(8)));
    // The date in a note that is not open is changed in its file.
    let place = eframe::egui::Rect::from_min_size(pos2(500.0, 300.0), vec2(60.0, 20.0));
    let path = PathBuf::from("B.md");
    h.state_mut().pick_due(&Asked { path, at: 3, rect: place, rule: false });
    h.run_steps(3);
    typed(&mut h, "tomorrow");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(read(&d, "B.md"), format!("- [ ] read \u{1f4c5} {}", day(1)));
    // Outside of a task, a day is a link to its note, which goes to the folder for daily notes.
    let all = text(&mut h).len();
    end(&mut h, all);
    typed(&mut h, "see @5 jan 2031");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert!(text(&mut h).ends_with("see [[2031-01-05]]"), "{}", text(&mut h));
    h.state_mut().follow("2031-01-05", None, To::Reuse);
    assert_eq!(current(&h), "Daily/2031-01-05.md");
    assert_eq!(
        h.state().day_of(Path::new("Daily/2031-01-05.md")),
        NaiveDate::from_ymd_opt(2031, 1, 5)
    );
}

#[test]
fn bookmarks_lead_to_notes_headings_folders_and_searches() {
    use super::bookmarks::Bookmark;
    let files = [
        ("A.md", "text"),
        ("Dir/B.md", "# One\n\n# Two\n\nend"),
        (".obsidian/bookmarks.json", r#"{"items": [{"type": "file", "path": "Dir/B.md"}]}"#),
    ];
    let (_d, mut h) = harness("bookmarks", &files, Look::Live);
    let list = |h: &Ui| h.state().bookmarks.iter().map(Bookmark::name).collect::<Vec<_>>();
    assert_eq!(list(&h), ["B"], "bookmarks from Obsidian are taken over");
    key(&mut h, CTRL | Modifiers::SHIFT, Key::B);
    assert_eq!(list(&h), ["B", "A"]);
    let two = Bookmark::Heading("Dir/B.md".into(), "Two".into());
    h.state_mut().bookmark(two);
    h.state_mut().bookmark(Bookmark::Folder("Dir".into()));
    h.state_mut().bookmark(Bookmark::Search("line:(end)".into()));
    h.state_mut().bookmark(Bookmark::File("gone.md".into()));
    h.run_steps(3);
    let items = |h: &Ui, name: &str| h.query_all_by_role_and_label(Role::ListItem, name).count();
    assert_eq!(items(&h, "gone"), 0);
    let press = |h: &mut Ui, name: &str| {
        let at = h.get_all_by_role_and_label(Role::ListItem, name).next().unwrap().rect().center();
        click(h, at, PointerButton::Primary, 1);
        h.run_steps(3);
    };
    press(&mut h, "B \u{203a} Two");
    assert_eq!(current(&h), "Dir/B.md");
    assert_eq!(h.state_mut().tab_mut().unwrap().view.sels[0].head, 7);
    // The folder opens in the tree below, where the note shows up.
    h.state_mut().expanded.clear();
    h.run_steps(3);
    let before = items(&h, "B");
    press(&mut h, "Dir");
    assert_eq!(items(&h, "B"), before + 1);
    // They can be put into another order, and follow what is renamed.
    let row = |h: &Ui, name: &str| {
        h.get_all_by_role_and_label(Role::ListItem, name).next().unwrap().rect().center()
    };
    let (from, to) = (row(&h, "A"), row(&h, "B") - vec2(0.0, 9.0));
    drag(&mut h, from, to);
    assert_eq!(list(&h)[..2], ["A", "B"]);
    h.state_mut().rename(Path::new("Dir/B.md"), "Dir/C");
    h.run_steps(3);
    assert_eq!(list(&h)[..3], ["A", "C", "C \u{203a} Two"]);
    press(&mut h, "line:(end)");
    assert_eq!(h.state().search.query, "line:(end)");
    // They are remembered, but not where Obsidian keeps its own.
    h.state_mut().write_session();
    h.state_mut().bookmarks.clear();
    h.state_mut().read_session();
    assert_eq!(list(&h).len(), 6);
}

#[test]
fn tasks_come_back_after_they_are_done() {
    use chrono::{Days, Local, Months};
    let today = Local::now().date_naive();
    let date = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    let line = |rule: &str, day, done: bool| {
        let mark = if done { "x" } else { " " };
        format!("- [{mark}] water \u{1f501} {rule} \u{1f4c5} {}", date(day))
    };
    let (d, mut h) = harness("repeat", &[("A.md", "- [ ] water")], Look::Live);
    let end = |h: &mut Ui, at: usize| {
        h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(at)];
    };
    end(&mut h, 11);
    typed(&mut h, " @every 3 d");
    assert!(h.state().complete.labels().is_empty(), "this is not a rule yet");
    typed(&mut h, "ays");
    assert_eq!(h.state().complete.labels(), ["Every 3 days"]);
    key(&mut h, Modifiers::NONE, Key::Enter);
    let first = line("every 3 days", today, false);
    assert_eq!(text(&mut h).trim_end(), first);
    // The next one comes above the old one, and both go away again in one step.
    key(&mut h, CTRL, Key::L);
    let later = today + Days::new(3);
    let both =
        format!("{}\n{}", line("every 3 days", later, false), line("every 3 days", today, true));
    assert_eq!(text(&mut h).trim_end(), both);
    key(&mut h, CTRL, Key::Z);
    assert_eq!(text(&mut h).trim_end(), first);
    // A command offers other rules, and so does a click on the one that is there.
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Repeat, &ctx);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Every month").click();
    h.run_steps(3);
    assert_eq!(text(&mut h).trim_end(), line("every month", today, false));
    end(&mut h, 2);
    h.run_steps(3);
    let place = spot(&mut h, 12);
    click(&mut h, place, PointerButton::Primary, 1);
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::ArrowUp);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(text(&mut h).trim_end(), line("every 2 weeks", today, false));
    // Rules can be typed next to the calendar, too.
    key(&mut h, Modifiers::ALT, Key::D);
    h.run_steps(3);
    typed(&mut h, "every month on the last");
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(text(&mut h).trim_end(), line("every month on the last", today, false));
    // The page with all tasks keeps the old one in its place, and the day can be written down.
    h.state_mut().config.dated_tasks = Some(true);
    h.state_mut().run(Cmd::Tasks, &ctx);
    h.run_steps(3);
    let label = "water \u{1f501} every month on the last";
    assert_eq!(h.query_all_by_role_and_label(Role::ListItem, label).count(), 1);
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_steps(3);
    assert_eq!(h.query_all_by_role_and_label(Role::ListItem, label).count(), 2);
    let month = today - Days::new(chrono::Datelike::day0(&today).into());
    let last = |n: u32| month + Months::new(n) - Days::new(1);
    let next = if last(1) > today { last(1) } else { last(2) };
    let old = line("every month on the last", today, true);
    let both =
        format!("{}\n{old} \u{2705} {}", line("every month on the last", next, false), date(today));
    assert_eq!(read(&d, "A.md").trim_end(), both);
}

#[test]
fn the_tasks_of_all_notes_are_on_one_page() {
    use chrono::{Days, Local};
    let today = Local::now().date_naive();
    let day = |n: u64| (today + Days::new(n)).format("%Y-%m-%d").to_string();
    let late =
        format!("- [ ] late one \u{1f4c5} {}\n- [ ] late two [due:: 2020-02-03]\n", "2020-01-02");
    let other = format!("# B\n\n- [ ] soon #garden \u{1f4c5} {}\n- [x] past\n", day(3));
    let files = [("A.md", "text"), ("Late.md", late.as_str()), ("B.md", other.as_str())];
    let (d, mut h) = harness("tasks", &files, Look::Live);
    key(&mut h, CTRL | Modifiers::SHIFT, Key::A);
    h.run_steps(3);
    let row = |h: &Ui, name: &str| h.query_by_role_and_label(Role::ListItem, name).is_some();
    assert!(row(&h, "late one") && row(&h, "soon #garden") && !row(&h, "past"));
    // What is typed goes to the note of the day, which did not exist.
    typed(&mut h, "Call Ann @tomorrow");
    key(&mut h, Modifiers::NONE, Key::Enter);
    let daily = format!("Daily/{}.md", day(0));
    let call = format!("- [ ] Call Ann \u{1f4c5} {}\n", day(1));
    assert_eq!(read(&d, &daily), call);
    typed(&mut h, "Read");
    key(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(read(&d, &daily), format!("{call}- [ ] Read\n"));
    assert!(row(&h, "Call Ann") && row(&h, "Read"));
    // The keys go through the list. A task that was ticked stays there until the page is left.
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    key(&mut h, Modifiers::NONE, Key::Space);
    assert!(read(&d, "Late.md").ends_with("- [x] late two [due:: 2020-02-03]\n"));
    assert!(row(&h, "late two"));
    key(&mut h, CTRL, Key::Z);
    assert_eq!(read(&d, "Late.md"), late, "it can be taken back");
    key(&mut h, Modifiers::ALT, Key::D);
    h.run_steps(3);
    typed(&mut h, "in 2 days");
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(3);
    assert!(read(&d, "Late.md").contains(&format!("late two [due:: {}]", day(2))));
    key(&mut h, Modifiers::NONE, Key::Space);
    assert!(read(&d, "Late.md").contains("- [x] late two"), "it is still the chosen one");
    // Everything that is late can move to today, also in a note that is open.
    h.get_by_role_and_label(Role::Button, "Move to today").click();
    h.run_steps(3);
    assert!(read(&d, "Late.md").contains(&format!("- [ ] late one \u{1f4c5} {}", day(0))));
    h.state_mut().undo_files();
    assert!(read(&d, "Late.md").contains("late one \u{1f4c5} 2020-01-02"));
    // A filter looks at the text and at the name of the note.
    key(&mut h, CTRL, Key::F);
    h.run_steps(2);
    typed(&mut h, "garden");
    assert!(row(&h, "soon #garden") && !row(&h, "Read"));
    h.state_mut().tasks.filter.clear();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Done 2").click();
    h.run_steps(3);
    assert!(row(&h, "past") && row(&h, "late two") && !row(&h, "Read"));
    // A click opens the note at the task.
    let past = h.get_by_role_and_label(Role::ListItem, "past").rect();
    click(&mut h, past.center(), PointerButton::Primary, 1);
    h.run_steps(3);
    assert_eq!(current(&h), "B.md");
    let at = h.state_mut().tab_mut().unwrap().view.sels[0].head;
    assert!(text(&mut h)[..at].ends_with("- [x] past"));
}

#[test]
fn the_calendar_leads_to_daily_notes() {
    use chrono::{Days, Local};
    let today = Local::now().date_naive();
    let name = |back: u64| (today - Days::new(back)).format("%Y-%m-%d").to_string();
    let long = |back: u64| crate::date::long(today - Days::new(back));
    let file = |back| format!("Daily/{}.md", name(back));
    let (old, older) = (file(3), file(40));
    let files = [("A.md", "x"), (old.as_str(), "# Three days ago"), (older.as_str(), "old")];
    let (d, mut h) = harness("calendar", &files, Look::Live);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Calendar, &ctx);
    h.run_steps(3);
    // Yesterday has no note yet, so it gets one. That can be taken back.
    if h.state().month == super::month::first(today - Days::new(1)) {
        h.get_by_role_and_label(Role::Button, &long(1)).click();
        h.run_steps(3);
        assert_eq!(current(&h), file(1));
        assert!(d.0.join("Notes").join(file(1)).exists());
        h.get_by_role_and_label(Role::Button, "Undo").click();
        h.run_steps(3);
        assert!(!d.0.join("Notes").join(file(1)).exists());
        assert_ne!(current(&h), file(1));
    }
    // From a daily note one gets to the others.
    h.state_mut().open_note(Path::new(&old), To::Reuse);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, &long(40)).click();
    h.run_steps(3);
    assert_eq!(current(&h), older);
    assert_eq!(h.state().month, super::month::first(today - Days::new(40)), "the calendar follows");
    h.state_mut().run(Cmd::DayAfter, &ctx);
    h.state_mut().run(Cmd::DayAfter, &ctx);
    h.run_steps(3);
    assert_eq!(current(&h), file(0), "after the last one comes today");
    h.state_mut().run(Cmd::DayBefore, &ctx);
    assert_eq!(current(&h), old);
    // What was written into a new note is not lost when it is taken back.
    h.state_mut().open_daily(today, To::Reuse);
    h.run_steps(3);
    typed(&mut h, "plans");
    h.state_mut().undo_files();
    h.run_steps(3);
    assert!(!d.0.join("Notes").join(file(0)).exists());
    let kept = d.0.join("Notes/.trash").join(format!("{}.md", name(0)));
    assert_eq!(fs::read_to_string(kept).unwrap(), "plans");
}

/// Run with `cargo test large -- --ignored --nocapture` to see how long things take.
#[test]
#[ignore = "timing depends on the machine"]
fn large_vault_timing() {
    let long =
        "Some **text** with a [[Note 7]] link, #tag and `code`.\n- [ ] task\n\n".repeat(3000);
    let mut files = vec![("Long.md".to_owned(), long)];
    let words = "Seeds, soil and *patience* make a garden; see also the shed. ".repeat(40);
    for i in 0..10_000 {
        let links = format!("[[Note {}]] [[Note {}]] #t{}", i / 2, i / 7, i % 50);
        let text = format!("# Note {i}\n{links}\n\n{words}\n\n- [ ] water it\n{words}");
        files.push((format!("{}/Note {i}.md", i % 100), text));
    }
    let refs: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let took = |name: &str, t: std::time::Instant| println!("{name}: {:?}", t.elapsed());
    let (_d, mut h) = harness("large", &refs, Look::Live);
    let root = h.state().vault.as_ref().unwrap().root.clone();
    let t = std::time::Instant::now();
    h.state_mut().open_vault(&root);
    took("open 10000 notes", t);
    let ctx = h.ctx.clone();
    let time = |h: &mut Ui, name: &str, f: &dyn Fn(&mut Ui)| {
        let t = std::time::Instant::now();
        (0..10).for_each(|_| f(h));
        println!("{name}: {:?} each", t.elapsed() / 10);
    };
    h.state_mut().open_note(Path::new("Long.md"), To::NewTab);
    time(&mut h, "frame of a 200 KB note", &|h| h.run_steps(1));
    time(&mut h, "typing in it", &|h| {
        h.event(Event::Text("a".into()));
        h.run_steps(1);
    });
    let step = |h: &mut Ui, name: &str| {
        let t = std::time::Instant::now();
        h.run_steps(1);
        took(name, t);
    };
    assert!(h.state_mut().save_all());
    step(&mut h, "frame after saving");
    h.state_mut().revision += 1;
    step(&mut h, "frame after a change");
    for query in ["e", "patience", "garden shed", "\"note 77\"", "tag:t7", "line:(seeds shed)"] {
        h.state_mut().search_for(query);
        step(&mut h, &format!("search for {query}"));
    }
    h.state_mut().side = Side::Tags;
    step(&mut h, "tags");
    h.state_mut().side = Side::Files;
    step(&mut h, "file tree");
    h.state_mut().run(Cmd::QuickOpen, &ctx);
    h.run_steps(1);
    step(&mut h, "box opens");
    for text in ["n", "o", "t", "e", " ", "9", "g"] {
        h.event(Event::Text(text.into()));
        step(&mut h, &format!("typing {text} in it"));
    }
    h.key_press(Key::Escape);
    h.run_steps(2);
    let t = std::time::Instant::now();
    h.state_mut().rescan();
    took("rescan", t);
    h.state_mut().run(Cmd::Graph, &ctx);
    step(&mut h, "graph opens");
    let t = std::time::Instant::now();
    while !h.state().graph.is_ready() {
        h.run_steps(1);
    }
    took("graph appears", t);
    time(&mut h, "graph while it moves", &|h| h.run_steps(1));
}

/// The notes in `demo`, with the welcome note first.
fn demo() -> Vec<(String, String)> {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo");
    let mut files: Vec<(String, String)> = Vec::new();
    for e in walkdir::WalkDir::new(&demo).into_iter().filter_map(Result::ok) {
        if e.path().extension().is_some_and(|x| x == "md") {
            let rel = crate::vault::slashed(e.path().strip_prefix(&demo).unwrap()).into_owned();
            files.push((rel, fs::read_to_string(e.path()).unwrap()));
        }
    }
    files.sort_by_key(|f| f.0 != "Welcome.md");
    files
}

/// Draws the pictures in the README again:
/// `FLINT_SHOTS=docs/images cargo test readme -- --ignored`
#[test]
#[ignore = "writes pictures"]
fn pictures_for_the_readme() {
    let mut files = demo();
    let today = chrono::Local::now().date_naive();
    let day = |n: i64| (today + chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
    let log = format!(
        "- [x] Water the tomatoes\n- [ ] Call Ann about the ladder \u{1f4c5} {}\n\n\
         The first [[Beans]] are up. Two rows are enough this year.\n",
        day(0)
    );
    files.push((format!("{}.md", day(0)), log));
    let old = "- [ ] Return the book on bees\n".to_owned();
    files.push((format!("{}.md", day(-4)), old));
    let dates = [
        ("Order seeds, see [[Seeds]]", format!("\u{23eb} \u{1f4c5} {}", day(-1))),
        ("Turn the [[Compost]]", format!("\u{1f501} every 2 weeks \u{1f4c5} {}", day(0))),
        ("Feed the starter", format!("\u{1f501} every week \u{1f4c5} {}", day(2))),
        ("The recipe for [[Tomato soup]]", format!("\u{1f4c5} {}", day(5))),
        ("Measure the wall", format!("\u{1f4c5} {}", day(12))),
    ];
    for (task, date) in dates {
        let note = files.iter_mut().find(|f| f.1.contains(&format!("- [ ] {task}\n"))).unwrap();
        note.1 = note.1.replace(task, &format!("{task} {date}"));
    }
    let refs: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (d, mut h) = harness("readme", &refs, Look::Live);
    let guide = "Reading/Saving seeds.pdf";
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo").join(guide);
    fs::copy(from, d.0.join("Notes").join(guide)).unwrap();
    h.state_mut().take_changes(&[guide.into()]);
    let ctx = h.ctx.clone();
    let window = h.input_mut().viewports.get_mut(&eframe::egui::ViewportId::ROOT).unwrap();
    window.native_pixels_per_point = Some(1.5);
    h.set_render_cursor(false);
    let picture = |h: &mut Ui, name: &str| {
        settle(h);
        h.run_steps(60);
        let Some(dir) = std::env::var_os("FLINT_SHOTS") else { return };
        // Only the window, without the edge that the test puts around it.
        let all = h.render().unwrap();
        let (w, t) = (all.width() - 24, all.height() - 24);
        let window = image::imageops::crop_imm(&all, 12, 12, w, t).to_image();
        window.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    };
    for folder in ["Garden", "Projects"] {
        h.state_mut().expanded.insert(folder.into());
    }
    let at = text(&mut h).find("Ctrl+click").unwrap();
    let at = spot(&mut h, at + 5);
    click(&mut h, at, PointerButton::Primary, 1);
    h.event(Event::PointerMoved(pos2(600.0, 24.0)));
    picture(&mut h, "write");
    h.state_mut().open_note(Path::new("Markdown tour.md"), To::Here);
    h.state_mut().run(Cmd::Split, &ctx);
    h.state_mut().open_note(Path::new("Projects/Garden plan.md"), To::Here);
    h.state_mut().config.right = false;
    picture(&mut h, "panes");
    h.state_mut().open_page(Path::new(guide), 2, To::Here);
    h.state_mut().focus = 0;
    h.state_mut().open_note(Path::new("Projects/Seeds.md"), To::Here);
    h.state_mut().focus = 1;
    h.state_mut().expanded.insert("Reading".into());
    picture(&mut h, "paper");
    h.state_mut().expanded.remove(Path::new("Reading"));
    h.state_mut().config.right = true;
    h.state_mut().run(Cmd::CloseTab, &ctx);
    h.state_mut().run(Cmd::Tasks, &ctx);
    picture(&mut h, "tasks");
    h.state_mut().run(Cmd::Graph, &ctx);
    h.run_steps(2);
    calm(&mut h);
    picture(&mut h, "graph");
    h.state_mut().run(Cmd::Graph, &ctx);
    h.state_mut().open_note(Path::new("Projects/Garden plan.md"), To::Reuse);
    h.state_mut().config.dark = false;
    h.state_mut().restyle(&ctx);
    picture(&mut h, "light");
}

#[test]
fn every_view_draws() {
    let files = demo();
    let refs: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(refs[0].1, HOME);
    let (d, mut h) = harness("views", &refs, Look::Live);
    let ctx = h.ctx.clone();
    shot(&mut h, "write");
    fs::write(d.0.join("Notes/Projects/Beds.png"), "").unwrap();
    h.state_mut().rescan();
    h.state_mut().expanded.insert("Projects".into());
    h.run_steps(2);
    let folder = h.get_by_role_and_label(Role::ListItem, "Projects").rect();
    h.event(Event::PointerMoved(folder.center()));
    shot(&mut h, "tree");
    let at = text(&mut h).find("plain Markdown").unwrap();
    let at = spot(&mut h, at + 2);
    click(&mut h, at, PointerButton::Primary, 2);
    shot(&mut h, "bar");
    click(&mut h, at, PointerButton::Secondary, 1);
    shot(&mut h, "menu");
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.state_mut().find.query = "note".into();
    h.state_mut().tab_mut().unwrap().view.sels = vec![Default::default()];
    h.state_mut().run(Cmd::Replace, &ctx);
    shot(&mut h, "find");
    h.state_mut().close_find();
    h.state_mut().search_for("note link");
    h.run_steps(2);
    shot(&mut h, "search");
    h.state_mut().search_for("note");
    h.state_mut().search.replacing = true;
    h.state_mut().search.with = "page".into();
    h.run_steps(2);
    let row = h.get_all_by_role(Role::ListItem).nth(3).unwrap().rect();
    h.event(Event::PointerMoved(row.center()));
    shot(&mut h, "replace");
    h.state_mut().search.replacing = false;
    h.state_mut().search_for("");
    h.run_steps(2);
    shot(&mut h, "search-help");
    h.state_mut().side = Side::Files;
    h.state_mut().open_note(Path::new("Markdown tour.md"), To::NewTab);
    h.state_mut().run(Cmd::Split, &ctx);
    h.state_mut().run(Cmd::Source, &ctx);
    shot(&mut h, "panes");
    h.state_mut().open_note(Path::new("Projects/Seeds.md"), To::Here);
    h.state_mut().links.show_mentions = true;
    shot(&mut h, "mentions");
    h.state_mut().run(Cmd::Palette, &ctx);
    shot(&mut h, "commands");
    h.state_mut().run(Cmd::QuickOpen, &ctx);
    h.run_steps(2);
    typed(&mut h, "gard");
    shot(&mut h, "box");
    h.state_mut().overlay = None;
    h.state_mut().run(Cmd::CloseTab, &ctx);
    h.state_mut().graph.options.tags = true;
    h.state_mut().run(Cmd::Graph, &ctx);
    shot(&mut h, "graph");
    h.state_mut().run(Cmd::Graph, &ctx);
    h.state_mut().config.dark = false;
    h.state_mut().restyle(&ctx);
    shot(&mut h, "light");
    h.state_mut().run(Cmd::Calendar, &ctx);
    let today = chrono::Local::now().date_naive();
    for (i, back) in [1, 2, 4, 5, 9, 16, 17].into_iter().enumerate() {
        let path = h.state().daily_path(today - chrono::Days::new(back));
        let path = d.0.join("Notes").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = format!("- [x] Water the beds\n- [ ] Order seeds {i}\n\nA quiet day.");
        fs::write(path, text).unwrap();
    }
    h.state_mut().rescan();
    h.state_mut().open_daily(today - chrono::Days::new(1), To::Reuse);
    shot(&mut h, "calendar-light");
    h.state_mut().config.dark = true;
    h.state_mut().restyle(&ctx);
    let day = crate::date::long(today - chrono::Days::new(5));
    let day = h.get_all_by_role_and_label(Role::Button, &day).last().unwrap().rect();
    h.event(Event::PointerMoved(day.center()));
    h.run_steps(60);
    for name in ["Welcome.md", "Projects/Garden plan.md"] {
        h.state_mut().bookmark(super::bookmarks::Bookmark::File(name.into()));
    }
    let search = "task-todo:order path:Daily".to_owned();
    h.state_mut().bookmark(super::bookmarks::Bookmark::Search(search));
    h.run_steps(3);
    shot(&mut h, "calendar");
    let at = |n: i64| (today + chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
    let tasks = format!(
        "- [ ] Pay the rent \u{1f4c5} {}\n- [ ] Call Ann \u{23eb} \u{1f4c5} {}\n\
         - [ ] Order seeds \u{1f4c5} {}\n- [x] Water the beds \u{1f4c5} {}\n\
         - [ ] Clean the shed \u{1f501} every month [due:: {}]\n",
        at(-3),
        at(0),
        at(4),
        at(-1),
        at(40)
    );
    fs::write(d.0.join("Notes/Tasks.md"), tasks).unwrap();
    h.state_mut().rescan();
    h.state_mut().open_note(Path::new("Tasks.md"), To::NewTab);
    h.run_steps(3);
    let end = text(&mut h).len();
    h.state_mut().tab_mut().unwrap().view.sels = vec![crate::buffer::Sel::at(end)];
    h.run_steps(3);
    let place = spot(&mut h, 19);
    click(&mut h, place, PointerButton::Primary, 1);
    shot(&mut h, "due");
    h.get_by_role_and_label(Role::Button, "Does not repeat").click();
    h.run_steps(4);
    shot(&mut h, "repeat");
    let emoji = "# Party \u{1f389} for Zo\u{eb}\n\n\u{1f600} \u{1f44d}\u{1f3fd} \u{1f1f5}\u{1f1f1} \
                 \u{1f469}\u{200d}\u{1f4bb} \u{2764}\u{fe0f} \u{2705} \u{274c} \u{23f3} 1\u{fe0f}\u{20e3} \
                 \u{1f3f3}\u{fe0f}\u{200d}\u{1f308} \u{1f431} \u{1f355} 2026 \u{2192} \u{2713} \u{26a0}\u{fe0f}\n\n\
                 - [ ] Cake \u{1f382} \u{1f4c5} 2026-12-24\n- `code \u{1f680} x`\n- **bold \u{1f525} text**\n\n\
                 > [!tip] Idea \u{1f4a1}\n> quoted \u{1f338}\n";
    fs::write(d.0.join("Notes/Party \u{1f389}.md"), emoji).unwrap();
    h.state_mut().rescan();
    key(&mut h, Modifiers::NONE, Key::Escape);
    h.state_mut().open_note(Path::new("Party \u{1f389}.md"), To::NewTab);
    h.run_steps(5);
    shot(&mut h, "emoji");
    h.state_mut().open_note(Path::new("Tasks.md"), To::NewTab);
    key(&mut h, Modifiers::NONE, Key::Escape);
    let log = "Notes from the garden\n\n- [ ] Sharpen the tools\n- [ ] Bring back the ladder\n\
         - [ ] Write to [[Seeds|the seed shop]] about the *late* order of beans, peas and the \
         three kinds of squash that did not arrive with the others\n- [x] Feed the birds\n";
    let daily = h.state().daily_path(today);
    fs::write(d.0.join("Notes").join(&daily), log).unwrap();
    h.state_mut().rescan();
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Tasks, &ctx);
    h.run_steps(5);
    typed(&mut h, "Order compost @next monday");
    h.event(Event::PointerMoved(pos2(520.0, 340.0)));
    h.run_steps(30);
    shot(&mut h, "tasks");
    h.state_mut().config.tasks_by_note = true;
    h.state_mut().tasks.new.clear();
    key(&mut h, Modifiers::NONE, Key::ArrowDown);
    h.run_steps(10);
    shot(&mut h, "tasks-by-note");
    h.state_mut().due = None;
    h.state_mut().config.dark = false;
    h.state_mut().restyle(&ctx);
    h.state_mut().run(Cmd::Calendar, &ctx);
    h.state_mut().run(Cmd::NewTab, &ctx);
    shot(&mut h, "start");
    h.state_mut().run(Cmd::Settings, &ctx);
    shot(&mut h, "settings");
    for part in
        ["Text", "Writing", "Notes and folders", "Tasks and days", "Shortcuts", "About Flint"]
    {
        h.get_by_role_and_label(Role::ListItem, part).click();
        shot(&mut h, &format!("settings-{}", part.to_lowercase().replace(' ', "-")));
    }
    h.state_mut().overlay = None;
    let path = Path::new("Welcome.md");
    let now = chrono::Utc::now();
    for (i, hours) in [1i64, 26, 27, 80, 500].into_iter().enumerate() {
        let past = HOME
            .replacen("plain", ["old", "older"][i % 2], 1)
            .replace("- [ ] Nested tasks work\n", "");
        h.state_mut().keep_version(path, &past, now - chrono::TimeDelta::hours(hours), true);
    }
    h.state_mut().show(Overlay::History(path.into()));
    shot(&mut h, "history");
    h.state_mut().overlay = None;
    h.state_mut().trash(Path::new("Projects/Seeds.md"));
    h.state_mut().trash(Path::new("Templates"));
    h.state_mut().show(Overlay::Trash);
    shot(&mut h, "trash");
}

#[test]
fn pictures_are_shown_large() {
    let text = "![[a.png]]\n\nIcon\n\n![[b.svg|200]]\n\n```mermaid\ngraph LR\n A[Idea] --> B[Note]\n```\n\n![[no.png]]";
    let (d, mut h) = harness("viewer", &[("A.md", text), ("a.png", ""), ("b.svg", "")], Look::Live);
    let photo = image::RgbImage::from_fn(2000, 1000, |x, y| {
        image::Rgb([
            (x / 10) as u8,
            (y / 5) as u8,
            if (x / 100 + y / 100) % 2 == 0 { 90 } else { 160 },
        ])
    });
    photo.save(d.0.join("Notes/a.png")).unwrap();
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60">
        <circle cx="50" cy="30" r="25" fill="#50a070"/></svg>"##;
    fs::write(d.0.join("Notes/b.svg"), drawing).unwrap();
    for name in ["Notes/a.png", "Notes/b.svg"] {
        h.state_mut().images.forget(&d.0.join(name));
    }
    let (_, file) = h.state_mut().front().unwrap();
    let pos = file.doc.text().find("Icon").unwrap();
    h.run_steps(3);
    let at = spot(&mut h, pos) - vec2(-60.0, 100.0);
    let state = |h: &Ui| h.state().viewer.as_ref().map(|v| v.state());
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(state(&h), Some((0, 3, 1.0)));
    shot(&mut h, "viewer-photo");
    // Larger with the wheel, around the pointer. Dragging moves it.
    let middle = pos2(600.0, 390.0);
    h.event(Event::PointerMoved(middle));
    for _ in 0..4 {
        h.event(Event::MouseWheel {
            unit: eframe::egui::MouseWheelUnit::Line,
            source: eframe::egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, 1.0),
            phase: eframe::egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(10);
    }
    assert!(state(&h).unwrap().2 > 1.3);
    drag(&mut h, middle, middle + vec2(2000.0, 40.0));
    shot(&mut h, "viewer-zoom");
    assert!(state(&h).unwrap().2 > 1.3);
    key(&mut h, Modifiers::NONE, Key::Num0);
    assert_eq!(state(&h).unwrap().2, 1.0);
    // A click shows it in its full size, and another one all of it.
    click(&mut h, middle, PointerButton::Primary, 1);
    let zoom = state(&h).unwrap().2;
    assert!(zoom > 1.5, "{zoom}");
    click(&mut h, middle, PointerButton::Primary, 1);
    assert_eq!(state(&h).unwrap().2, 1.0);
    // The others are next to it.
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(state(&h), Some((1, 3, 1.0)));
    shot(&mut h, "viewer-drawing");
    h.get_by_label("Next (→)").click();
    h.run_steps(3);
    assert_eq!(state(&h), Some((2, 3, 1.0)));
    shot(&mut h, "viewer-diagram");
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(state(&h), Some((2, 3, 1.0)));
    h.event(Event::Copy);
    h.run_steps(2);
    assert_eq!(h.state().toast.as_ref().unwrap().text, "Copied");
    // Writing goes on where it was.
    key(&mut h, Modifiers::NONE, Key::Escape);
    h.run_steps(4);
    assert!(h.state().overlay.is_none() && h.state().viewer.is_none());
    typed(&mut h, "x");
    assert_eq!(h.state_mut().front().unwrap().1.doc.text().len(), text.len() + 1);
    click(&mut h, at, PointerButton::Primary, 1);
    assert!(state(&h).is_some());
    click(&mut h, pos2(600.0, 70.0), PointerButton::Primary, 1);
    assert!(state(&h).is_none());
    // A diagram is edited with a click, so it has a button for this.
    let pos = h.state_mut().front().unwrap().1.doc.text().find("```mermaid").unwrap();
    let at = spot(&mut h, pos) + vec2(300.0, 40.0);
    click(&mut h, at, PointerButton::Secondary, 1);
    shot(&mut h, "viewer-menu");
    h.get_by_label_contains("Copy picture");
    assert!(h.query_by_label_contains("Paste").is_none());
    key(&mut h, Modifiers::NONE, Key::Escape);
    h.event(Event::PointerMoved(at));
    h.run_steps(3);
    shot(&mut h, "viewer-button");
    h.get_by_label("Open large").click();
    h.run_steps(3);
    assert_eq!(state(&h), Some((2, 3, 1.0)));
    key(&mut h, Modifiers::NONE, Key::Escape);
    // The menu of a picture takes away its size, and the picture itself.
    for (entry, left) in [("Original size", Some("![[b.svg]]")), ("Remove from", None)] {
        let icon = pos_of(&mut h, "Icon");
        let at = spot(&mut h, icon) + vec2(60.0, 60.0);
        click(&mut h, at, PointerButton::Secondary, 1);
        h.get_by_label_contains(entry).click();
        h.run_steps(3);
        let text = h.state_mut().front().unwrap().1.doc.text().to_owned();
        assert_eq!(text.contains("b.svg"), left.is_some());
        assert!(left.is_none_or(|l| text.contains(l)), "{text}");
    }
}

fn pos_of(h: &mut Ui, text: &str) -> usize {
    h.state_mut().front().unwrap().1.doc.text().find(text).unwrap()
}

/// Puts a PDF next to the notes.
fn add_pdf(d: &Dir, h: &mut Ui, name: &str, pages: &[&[&str]]) {
    let file = d.0.join("Notes").join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, crate::pdf::tests::sample(pages)).unwrap();
    h.state_mut().take_changes(&[PathBuf::from(name)]);
    h.run_steps(3);
}

/// Where a word on a page of the PDF in front is on the screen.
fn on_page(h: &Ui, n: usize, word: &str) -> eframe::egui::Rect {
    let paper = h.state().paper_in_front(&h.ctx).unwrap();
    let text = &paper.written(n).unwrap().text;
    let at = text.all.find(word).unwrap();
    let (origin, scale) = h.state().tab().unwrap().reader.probe(n);
    (text.areas(&(at..at + word.len()))[0] * scale).translate(origin.to_vec2())
}

#[test]
fn pdf_files_are_read_beside_notes() {
    let note = "Read [[Seeds.pdf#page=3]] again.\n\n![[Seeds.pdf#page=2]]\n\nBelow";
    let (d, mut h) = harness("pdf", &[("A.md", note)], Look::Live);
    let pages: &[&[&str]] = &[&["Seeds", "Sow early."], &["Water", "Every day."], &["Harvest"]];
    add_pdf(&d, &mut h, "Seeds.pdf", pages);
    let place = |h: &Ui| h.state().tab().map(|t| (t.page.name(), t.reader.place.0)).unwrap();
    // A link leads to its page, and the way back to the note.
    let at = pos_of(&mut h, "[[Seeds");
    let at = spot(&mut h, at) + vec2(12.0, 0.0);
    click(&mut h, at, PointerButton::Primary, 1);
    h.run_steps(5);
    assert_eq!(place(&h), ("Seeds.pdf".into(), 2));
    shot(&mut h, "pdf-page");
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(place(&h).0, "A");
    key(&mut h, Modifiers::ALT, Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(place(&h), ("Seeds.pdf".into(), 2));
    // The keyboard turns pages, and a closed tab opens again where it was.
    key(&mut h, Modifiers::NONE, Key::Home);
    h.run_steps(3);
    assert_eq!(place(&h).1, 0);
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(place(&h).1, 1);
    key(&mut h, CTRL, Key::W);
    key(&mut h, Modifiers { shift: true, ..CTRL }, Key::T);
    h.run_steps(3);
    assert_eq!(place(&h), ("Seeds.pdf".into(), 1));
    // So does the file when it is opened for the first time after a restart.
    h.state_mut().write_session();
    h.state_mut().open(Page::Note("A.md".into()), To::NewTab);
    h.state_mut().open(Page::Pdf("Seeds.pdf".into()), To::Here);
    h.run_steps(3);
    assert_eq!(place(&h), ("Seeds.pdf".into(), 1));
    // The panel has its table of contents and the notes that link to it.
    h.get_by_label("Harvest").click();
    h.run_steps(5);
    assert_eq!(place(&h).1, 2);
    h.get_by_label("Linked from (1)");
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    h.run_steps(3);
    assert_eq!(place(&h).1, 1);
    // A click on a page in a note opens the file as well.
    h.state_mut().open(Page::Note("A.md".into()), To::Here);
    h.run_steps(5);
    click(&mut h, pos2(500.0, 400.0), PointerButton::Primary, 1);
    h.run_steps(5);
    assert_eq!(place(&h), ("Seeds.pdf".into(), 1));
    // It follows its file.
    h.state_mut().moved(Path::new("Seeds.pdf"), Path::new("Books/Seeds.pdf"));
    assert_eq!(h.state().tab().unwrap().page, Page::Pdf("Books/Seeds.pdf".into()));
    h.state_mut().forget(Path::new("Books"));
    assert!(h.state().panes.iter().flat_map(|p| &p.tabs).all(|t| t.page.pdf().is_none()));
}

#[test]
fn text_in_pdf_files_can_be_copied() {
    let (d, mut h) = harness("pdf-text", &[("A.md", "")], Look::Live);
    let first: &[&str] = &["Sow the seeds early in the year, when the ground is not fro-", "zen."];
    add_pdf(&d, &mut h, "Seeds.pdf", &[first, &["Water"], &["Harvest"]]);
    h.state_mut().open_page(Path::new("Seeds.pdf"), 0, To::Here);
    h.run_steps(5);
    let copied = |h: &mut Ui| {
        h.event(Event::Copy);
        h.run_steps(1);
        let copy = |c: &OutputCommand| match c {
            OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        };
        h.output().platform_output.commands.iter().find_map(copy)
    };
    let (from, to) = (on_page(&h, 0, "ground"), on_page(&h, 0, "zen"));
    drag(&mut h, from.left_center() + vec2(1.0, 0.0), to.right_center());
    assert_eq!(copied(&mut h).as_deref(), Some("ground is not frozen"));
    // Two clicks select a word, and three a line.
    let seeds = on_page(&h, 0, "seeds").center();
    click(&mut h, seeds, PointerButton::Primary, 2);
    assert_eq!(copied(&mut h).as_deref(), Some("seeds"));
    shot(&mut h, "pdf-text");
    h.run_steps(40);
    let zen = on_page(&h, 0, "zen").center();
    click(&mut h, zen, PointerButton::Primary, 3);
    assert_eq!(copied(&mut h).as_deref(), Some("zen."));
    // Larger pages keep their selection. What was at the pointer stays there.
    h.run_steps(40);
    let before = on_page(&h, 0, "seeds").center();
    h.event(Event::PointerMoved(before));
    h.run_steps(1);
    h.event(Event::Zoom(1.5));
    h.run_steps(20);
    let after = on_page(&h, 0, "seeds");
    assert!(after.expand(2.0).contains(before), "{before:?} is in {after:?}");
    assert_eq!(copied(&mut h).as_deref(), Some("zen."));
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(copied(&mut h), None);
    // Links in the file lead to its pages.
    key(&mut h, Modifiers::NONE, Key::Num0);
    h.run_steps(20);
    let (origin, scale) = h.state().tab().unwrap().reader.probe(0);
    click(&mut h, origin + vec2(100.0, 282.0) * scale, PointerButton::Primary, 1);
    h.run_steps(5);
    assert_eq!(h.state().tab().unwrap().reader.place.0, 2);
    // Other programs may replace the file.
    add_pdf(&d, &mut h, "Seeds.pdf", &[&["New"]]);
    h.run_steps(5);
    assert_eq!(h.state().paper_in_front(&h.ctx).unwrap().pages.len(), 1);
    assert_eq!(h.state().tab().unwrap().reader.place.0, 0);
    fs::write(d.0.join("Notes/Seeds.pdf"), "nothing").unwrap();
    h.state_mut().take_changes(&[PathBuf::from("Seeds.pdf")]);
    h.run_steps(5);
    h.get_by_label("This file cannot be shown");
}

#[test]
fn text_in_pdf_files_becomes_a_quote() {
    let (d, mut h) = harness("pdf-quote", &[("A.md", "Notes on seeds")], Look::Live);
    let first: &[&str] =
        &["Sow the *seeds* early in the year, when the ground is not fro-", "zen."];
    add_pdf(&d, &mut h, "Seeds.pdf", &[first, &["Water", "Every day."]]);
    h.state_mut().open_page(Path::new("Seeds.pdf"), 0, To::Side);
    h.run_steps(5);
    let take = |h: &mut Ui, n: usize, from: &str, to: &str| {
        let (from, to) = (on_page(h, n, from), on_page(h, n, to));
        drag(h, from.left_center() + vec2(0.2, 0.0), to.right_center() - vec2(0.2, 0.0));
        h.run_steps(3);
    };
    take(&mut h, 0, "the", "zen.");
    shot(&mut h, "pdf-bar");
    key(&mut h, Modifiers { shift: true, ..CTRL }, Key::Num9);
    h.run_steps(3);
    // It goes to the end of the note, and reading goes on.
    let whole = "Notes on seeds\n\n> the \\*seeds\\* early in the year, when the ground is not \
                 frozen.\n>\n> [[Seeds.pdf#page=1|Seeds, page 1]]\n\n";
    let written = |h: &Ui| h.state().files[Path::new("A.md")].doc.text().to_owned();
    assert_eq!(written(&h), whole);
    assert_eq!(h.state().tab().unwrap().page, Page::Pdf("Seeds.pdf".into()));
    // The next one comes after it. The button does the same as the shortcut.
    key(&mut h, Modifiers::NONE, Key::ArrowRight);
    h.run_steps(5);
    take(&mut h, 1, "Every", "day.");
    let button = format!("Quote in A ({})", shortcut_text(Cmd::Quote));
    h.get_by_label(&button).click();
    h.run_steps(3);
    let both = format!("{whole}> Every day.\n>\n> [[Seeds.pdf#page=2|Seeds, page 2]]\n\n");
    assert_eq!(written(&h), both);
    // What is quoted is marked, and leads back to the note.
    assert!(h.state_mut().save_all());
    key(&mut h, Modifiers::NONE, Key::Home);
    h.run_steps(5);
    h.event(Event::PointerMoved(pos2(5.0, 5.0)));
    shot(&mut h, "pdf-quoted");
    let at = on_page(&h, 0, "early").center();
    h.run_steps(40);
    click(&mut h, at, PointerButton::Primary, 1);
    assert_eq!(h.state().tab().unwrap().page, Page::Note("A.md".into()));
    let head = h.state().tab().unwrap().view.head();
    assert_eq!(head, both.find("> the").unwrap());
}

#[test]
fn pdf_files_are_offered_by_name() {
    let (d, mut h) = harness("pdf-name", &[("Sowing.md", "")], Look::Live);
    add_pdf(&d, &mut h, "books/Seeds.pdf", &[&["Seeds"]]);
    key(&mut h, CTRL, Key::O);
    h.run_steps(3);
    typed(&mut h, "seeds");
    h.run_steps(3);
    shot(&mut h, "pdf-quick");
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().tab().unwrap().page, Page::Pdf("books/Seeds.pdf".into()));
}

#[test]
fn pages_of_pdf_files_can_be_dark() {
    let (d, mut h) = harness("pdf-dark", &[("A.md", "")], Look::Live);
    add_pdf(&d, &mut h, "Seeds.pdf", &[&["Sow the seeds early"]]);
    h.state_mut().open_page(Path::new("Seeds.pdf"), 0, To::Here);
    h.run_steps(5);
    let ctx = h.ctx.clone();
    // How light the paper is, and the lightest and darkest that is in a word.
    let look = |h: &mut Ui| {
        h.run_steps(20);
        let (word, picture) = (on_page(h, 0, "seeds"), h.render().unwrap());
        let light = |x: f32, y: f32| picture.get_pixel(x as u32, y as u32).0[1];
        let all = (word.left() as u32..word.right() as u32)
            .flat_map(|x| (word.top() as u32..word.bottom() as u32).map(move |y| (x, y)));
        let all: Vec<u8> = all.map(|(x, y)| light(x as f32, y as f32)).collect();
        let paper = light(word.left(), word.bottom() + 60.0);
        (paper, *all.iter().min().unwrap(), *all.iter().max().unwrap())
    };
    let (paper, dark, light) = look(&mut h);
    assert!(paper == 255 && dark < 90 && light == 255, "{paper} {dark} {light}");
    h.get_by_label("Dark pages").click();
    let (paper, dark, light) = look(&mut h);
    assert!(paper < 60 && dark == paper && light > 160, "{paper} {dark} {light}");
    shot(&mut h, "pdf-dark");
    // In a light theme, paper is always white.
    h.state_mut().run(Cmd::Theme, &ctx);
    assert_eq!(look(&mut h).0, 255);
    assert!(h.query_by_label("White pages").is_none());
    h.state_mut().run(Cmd::Theme, &ctx);
    h.run_steps(5);
    h.get_by_label("White pages").click();
    assert_eq!(look(&mut h).0, 255);
}

#[test]
fn text_is_found_in_pdf_files() {
    let (d, mut h) = harness("pdf-find", &[("A.md", "")], Look::Live);
    let pages: Vec<Vec<String>> =
        (1..=9).map(|i| vec![format!("Page {i}"), "Sow the".into(), "seeds".into()]).collect();
    let pages: Vec<Vec<&str>> = pages.iter().map(|p| p.iter().map(|l| &**l).collect()).collect();
    let pages: Vec<&[&str]> = pages.iter().map(|p| &p[..]).collect();
    add_pdf(&d, &mut h, "Seeds.pdf", &pages);
    h.state_mut().open_page(Path::new("Seeds.pdf"), 0, To::Here);
    h.run_steps(5);
    key(&mut h, CTRL, Key::F);
    h.run_steps(2);
    typed(&mut h, "THE seeds");
    h.run_steps(3);
    h.get_by_label("1 of 9");
    let place = |h: &Ui| h.state().tab().unwrap().reader.place.0;
    for _ in 0..4 {
        key(&mut h, Modifiers::NONE, Key::Enter);
    }
    h.run_steps(5);
    h.get_by_label("5 of 9");
    assert!([3, 4].contains(&place(&h)), "{}", place(&h));
    // The footer and the contents agree on the page, although some of the one before is there.
    h.get_by_label("Page 5 of 9");
    assert_eq!(h.state().tab().unwrap().reader.here().0, 4);
    shot(&mut h, "pdf-find");
    key(&mut h, Modifiers::SHIFT, Key::Enter);
    h.run_steps(5);
    h.get_by_label("4 of 9");
    key(&mut h, Modifiers::NONE, Key::Escape);
    h.run_steps(3);
    assert!(!h.state().find.open && h.state().tab().unwrap().reader.count().0 == 0);
    // F3 goes on with it later, from the page that is read then.
    key(&mut h, Modifiers::NONE, Key::End);
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::F3);
    h.run_steps(3);
    let shown = h.state().tab().unwrap().reader.count();
    assert!(shown.0 == 9 && shown.1 >= Some(7), "{shown:?}");
}

/// Draws until something is true, because syncing happens in the background.
fn until(h: &mut Ui, what: &str, f: impl Fn(&mut Ui) -> bool) {
    let start = Instant::now();
    while !f(h) {
        assert!(start.elapsed() < Duration::from_secs(20), "this does not happen: {what}");
        std::thread::sleep(Duration::from_millis(10));
        h.state_mut().rescan();
        h.run_steps(1);
    }
}

/// Replaces what is in a field. An empty one is found by its hint.
fn type_into(h: &mut Ui, old: &str, text: &str) {
    let field = |n: &egui_kittest::kittest::AccessKitNode<'_>| {
        n.placeholder() == Some(old)
            || n.role() == Role::TextInput && n.value().is_some_and(|v| v == old)
    };
    h.get(By::new().predicate(field)).focus();
    h.run_steps(2);
    key(h, CTRL, Key::A);
    h.event(Event::Paste(text.to_owned()));
    h.run_steps(2);
}

#[test]
fn two_devices_keep_a_folder_the_same() {
    let files = [("Garden.md", "# Garden\n\n- [ ] Beans\n- [ ] Soil\n"), ("Plan.md", "One\n")];
    let (a, mut one) = harness("sync-a", &files, Look::Live);
    let (b, mut two) = harness("sync-b", &[("Here.md", "Only here\n")], Look::Live);
    // The first one becomes the server.
    let ctx = one.ctx.clone();
    one.state_mut().run(Cmd::Sync, &ctx);
    one.run_steps(4);
    shot(&mut one, "sync-setup");
    one.get_by_role_and_label(Role::CheckBox, "Let this computer be the server").click();
    one.run_steps(4);
    let (port, secret) = {
        let server = one.state().sharing.server();
        server.count();
        (server.port, server.key().to_string())
    };
    assert!(one.query_by_label(&secret).is_some(), "the key is shown");
    shot(&mut one, "sync-server");
    // The second one connects to it, after a mistake.
    let ctx = two.ctx.clone();
    two.state_mut().run(Cmd::Sync, &ctx);
    two.run_steps(4);
    type_into(&mut two, "192.168.1.20", &format!("127.0.0.1:{port}"));
    let wrong = secret[..secret.len() - 1].to_owned() + "*";
    type_into(&mut two, "ABCD-EFGH-\u{2026}", &wrong);
    two.get_by_label("Connect").click();
    two.run_steps(4);
    shot(&mut two, "sync-wrong");
    type_into(&mut two, &wrong, &secret);
    two.get_by_label("Connect").click();
    until(&mut two, "it asks", |h| h.query_by_label("Join both folders").is_some());
    shot(&mut two, "sync-question");
    assert!(!b.0.join("Notes/Plan.md").exists());
    two.get_by_label("Join both folders").click();
    until(&mut two, "notes arrive", |_| b.0.join("Notes/Plan.md").exists());
    until(&mut two, "it calms down", |h| h.query_all_by_label("In sync").count() == 2);
    until(&mut two, "the other way as well", |_| a.0.join("Notes/Here.md").exists());
    shot(&mut two, "sync-done");
    assert_eq!(read(&a, "Here.md"), "Only here\n");
    for h in [&mut one, &mut two] {
        key(h, Modifiers::NONE, Key::Escape);
        assert!(h.state_mut().open_note(Path::new("Garden.md"), To::NewTab));
        h.run_steps(3);
    }
    // What is written on one device appears in the text on the other.
    one.state_mut().front().unwrap().1.touch();
    typed(&mut one, "My ");
    assert!(one.state_mut().save_all());
    until(&mut two, "the text changes", |h| text(h).starts_with("My # Garden"));
    // Both write at the same time, and neither has saved yet.
    let end = |h: &mut Ui| {
        let (tab, file) = h.state_mut().front().unwrap();
        let at = file.doc.text().len();
        tab.view.select(&file.doc, at..at);
        h.state_mut().focus_editor = true;
        h.run_steps(2);
    };
    end(&mut two);
    typed(&mut two, "- [ ] Corn");
    typed(&mut one, "own ");
    assert!(one.state_mut().save_all() && two.state_mut().save_all());
    let both = |t: &str| t.starts_with("My own # Garden") && t.ends_with("- [ ] Soil\n- [ ] Corn");
    until(&mut one, "both changes are here", |h| both(&text(h)));
    until(&mut two, "both changes are there", |h| both(&text(h)));
    assert_eq!(read(&a, "Garden.md"), read(&b, "Garden.md"));
    // A new name follows to the tab, also if something was not saved yet.
    end(&mut two);
    typed(&mut two, " and peas");
    one.state_mut().rename(Path::new("Garden.md"), "Field.md");
    until(&mut two, "the name changes", |h| current(h) == "Field.md");
    assert!(two.state_mut().save_all());
    until(&mut one, "the rest follows", |h| text(h).ends_with("- [ ] Corn and peas"));
    assert!(!b.0.join("Notes/Garden.md").exists() && !a.0.join("Notes/Garden.md").exists());
    // What is deleted there can be found in the trash here.
    one.state_mut().trash(Path::new("Plan.md"));
    until(&mut two, "it is in the trash", |h| !h.state().trashed.is_empty());
    let (kept, before, _) = two.state().trashed[0].clone();
    assert_eq!((kept, before), (".trash/Plan.md".into(), "Plan.md".into()));
    // Without a connection everything stays.
    two.state_mut().run(Cmd::Settings, &ctx);
    two.run_steps(4);
    two.get_by_label("Disconnect").click();
    two.run_steps(4);
    assert!(two.query_by_label("Connect").is_some());
    typed(&mut one, "x");
    assert!(one.state_mut().save_all() && b.0.join("Notes/Field.md").exists());
}

#[test]
fn a_server_can_have_another_address_or_key() {
    let files = [("A.md", "a\n"), ("More.md", "more\n")];
    let (_a, mut one) = harness("moved-a", &files, Look::Live);
    let (b, mut two) = harness("moved-b", &files[..1], Look::Live);
    one.state_mut().show_sync();
    one.run_steps(3);
    one.get_by_role_and_label(Role::CheckBox, "Let this computer be the server").click();
    one.run_steps(3);
    let (state, key) =
        (two.state().state_dir().unwrap(), one.state().sharing.server().key().to_string());
    // Nobody is there any more.
    let link = |place: &str, key: &str| crate::sync::Link::new(place, key).unwrap();
    link("127.0.0.1:1", &key).save(&state).unwrap();
    two.state_mut().sharing = Default::default();
    two.state_mut().show_sync();
    until(&mut two, "it is lost", |h| h.query_by_label("Change address or key").is_some());
    two.get_by_label("Change address or key").click();
    two.run_steps(3);
    let place = |one: &Ui| format!("127.0.0.1:{}", one.state().sharing.server().port);
    type_into(&mut two, "127.0.0.1:1", &place(&one));
    shot(&mut two, "sync-moved");
    two.get_by_label("Connect").click();
    until(&mut two, "notes arrive", |_| b.0.join("Notes/More.md").exists());
    until(&mut two, "all is well", |h| h.query_all_by_label("In sync").count() == 2);
    assert_eq!(crate::sync::Link::load(&state), Some(link(&place(&one), &key)));
    // With a new key, this device is locked out until it has it as well.
    one.run_steps(3);
    one.get_by_label("New key").click();
    one.run_steps(3);
    let (new, port) = (one.state().sharing.server().key().to_string(), place(&one));
    assert_ne!(new, key);
    two.get_by_label("Sync now").click();
    until(&mut two, "it is lost again", |h| h.query_by_label("Change address or key").is_some());
    two.get_by_label("Change address or key").click();
    two.run_steps(3);
    let old = crate::sync::Link::load(&state).unwrap().address;
    type_into(&mut two, &old, &port);
    two.get_by_label("Connect").click();
    let wrong = "The server does not accept this key";
    until(&mut two, "the old key is wrong", |h| h.query_by_label(wrong).is_some());
    shot(&mut two, "sync-new-key");
    type_into(&mut two, "ABCD-EFGH-\u{2026}", &new);
    two.get_by_label("Connect").click();
    until(&mut two, "all is well again", |h| h.query_all_by_label("In sync").count() == 2);
    assert_eq!(crate::sync::Link::load(&state), Some(link(&port, &new)));
}

#[test]
fn two_versions_of_a_note_can_be_opened() {
    let (a, mut one) = harness("both-a", &[("A.md", "Water the beans\n")], Look::Live);
    let (b, mut two) = harness("both-b", &[("B.md", "b\n")], Look::Live);
    let ctx = one.ctx.clone();
    one.state_mut().show_sync();
    one.run_steps(3);
    one.get_by_role_and_label(Role::CheckBox, "Let this computer be the server").click();
    one.run_steps(3);
    let server = one.state().sharing.server();
    server.count();
    let link =
        crate::sync::Link::new(&format!("127.0.0.1:{}", server.port), &server.key().to_string());
    link.unwrap().save(&two.state().state_dir().unwrap()).unwrap();
    // It is connected from the start, as after a restart.
    two.state_mut().sharing = Default::default();
    until(&mut two, "it asks", |h| h.query_by_label("Show").is_some());
    two.get_by_label("Show").click();
    until(&mut two, "it shows more", |h| h.query_by_label("Join both folders").is_some());
    two.get_by_label("Join both folders").click();
    until(&mut two, "both are the same", |_| {
        b.0.join("Notes/A.md").exists() && a.0.join("Notes/B.md").exists()
    });
    key(&mut two, Modifiers::NONE, Key::Escape);
    // Both change the same words.
    fs::write(a.0.join("Notes/A.md"), "Water the peas\n").unwrap();
    fs::write(b.0.join("Notes/A.md"), "Water the corn\n").unwrap();
    let copy = "Notes/A (other version).md";
    until(&mut two, "there are two notes", |h| {
        b.0.join(copy).exists() && h.query_by_label("Open").is_some()
    });
    shot(&mut two, "sync-two");
    two.get_by_label("Open").click();
    two.run_steps(4);
    assert_eq!(current(&two), "A (other version).md");
    until(&mut one, "the other one has both as well", |_| a.0.join(copy).exists());
    one.state_mut().run(Cmd::Settings, &ctx);
    shot(&mut one, "sync-connected");
}
