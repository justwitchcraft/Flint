//! Drives the real interface without a window.

use crate::app::{App, Cmd, Overlay};
use crate::config::{Config, Mode};
use crate::render::{Action, Dest};
use eframe::egui::{Context, Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::fs;
use std::path::{Path, PathBuf};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const HOME: &str = include_str!("../demo/Welcome.md");

fn harness(name: &str, files: &[(&str, &str)], mode: Mode) -> (Dir, Harness<'static, App>) {
    let dir = std::env::temp_dir().join(format!("flint-ui-{}-{name}", std::process::id()));
    let root = dir.join("Notes");
    for (p, t) in files {
        let p = root.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, t).unwrap();
    }
    let open = vec![PathBuf::from(files[0].0)];
    let config = Config { vault: Some(root.clone()), open, mode, ..Default::default() };
    let app = App::new(&Context::default(), config, None);
    let mut first = true;
    let mut h = Harness::builder().with_size(vec2(1200.0, 780.0)).build_ui_state(
        move |ui, app: &mut App| {
            if std::mem::take(&mut first) {
                crate::theme::install_fonts(ui.ctx());
                crate::theme::apply(ui.ctx(), &app.palette);
                return; // Fonts become available on the next frame.
            }
            app.draw(ui)
        },
        app,
    );
    h.run_steps(4);
    (Dir(dir), h)
}

fn read(d: &Dir, p: &str) -> String {
    fs::read_to_string(d.0.join("Notes").join(p)).unwrap()
}

fn typed(h: &mut Harness<'static, App>, s: &str) {
    h.event(Event::Text(s.into()));
    h.run_steps(2);
}

#[test]
fn clicking_a_checkbox_updates_the_file() {
    let (d, mut h) = harness("check", &[("A.md", "- [ ] buy milk\n- [x] rest")], Mode::Read);
    let boxes: Vec<_> = h.get_all_by_role(eframe::egui::accesskit::Role::CheckBox).collect();
    assert_eq!(boxes.len(), 2);
    boxes[0].click();
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), "- [x] buy milk\n- [x] rest");
}

#[test]
fn typing_saves_lists_continue_and_links_complete() {
    let (d, mut h) = harness("type", &[("A.md", ""), ("Garden.md", "")], Mode::Edit);
    h.state_mut().focus_editor = true;
    h.run_steps(3);
    typed(&mut h, "- [ ] one");
    h.key_press(Key::Enter);
    h.run_steps(3);
    typed(&mut h, "see [[gar");
    h.key_press(Key::Enter);
    h.run_steps(3);
    typed(&mut h, "!");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(3);
    assert_eq!(read(&d, "A.md"), "- [ ] one\n- [ ] see [[Garden]]!");
}

#[test]
fn shortcuts_open_switcher_and_create_notes() {
    let (d, mut h) = harness("switch", &[("A.md", "x"), ("Beta.md", "y")], Mode::Read);
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(3);
    assert!(h.state().overlay == Some(Overlay::Switcher));
    typed(&mut h, "bet");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().current().unwrap(), Path::new("Beta.md"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::O);
    h.run_steps(3);
    typed(&mut h, "Fresh");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(d.0.join("Notes/Fresh.md").exists());
}

#[test]
fn links_navigate_and_history_returns() {
    let (_d, mut h) = harness("nav", &[("A.md", "[[B]]"), ("B.md", "b")], Mode::Read);
    let ctx = h.ctx.clone();
    let dest = Dest::Note { target: "B".into(), heading: None };
    h.state_mut().act(Action::Open { dest, new_tab: false }, &ctx);
    h.run_steps(2);
    assert_eq!(h.state().current().unwrap(), Path::new("B.md"));
    h.state_mut().run(Cmd::Back, &ctx);
    assert_eq!(h.state().current().unwrap(), Path::new("A.md"));
}

#[test]
fn outside_changes_are_never_overwritten() {
    let (d, mut h) = harness("conflict", &[("A.md", "old")], Mode::Edit);
    h.state_mut().tabs[0].text = "mine".into();
    fs::write(d.0.join("Notes/A.md"), "theirs").unwrap();
    assert!(h.state_mut().save_all());
    assert_eq!(read(&d, "A.md"), "mine");
    assert_eq!(read(&d, "A (other version).md"), "theirs");
}

#[test]
fn clean_tabs_follow_the_disk() {
    let (d, mut h) = harness("reload", &[("A.md", "old")], Mode::Read);
    fs::write(d.0.join("Notes/A.md"), "newer text").unwrap();
    h.state_mut().rescan();
    assert_eq!(h.state().tabs[0].text, "newer text");
}

#[test]
fn appearance_settings_apply_and_survive_a_restart() {
    let (d, mut h) = harness("look", &[("A.md", "[[A]]")], Mode::Read);
    let ctx = h.ctx.clone();
    let before = h.state().palette.accent;
    h.state_mut().run(Cmd::Settings, &ctx);
    h.run_steps(3);
    h.get_by_label("Moss").click();
    h.run_steps(3);
    assert_ne!(h.state().palette.accent, before);
    h.state_mut().config.opacity = 0.5;
    h.state_mut().restyle(&ctx);
    assert!(h.state().palette.base_fill().a() < 140);
    let path = d.0.join("config.json");
    h.state().config.save(&path).unwrap();
    let loaded = Config::load(&path);
    assert_eq!((loaded.accent, loaded.opacity), (h.state().config.accent, 0.5));
    // Settings written before these options existed still load.
    fs::write(&path, r#"{"dark": false}"#).unwrap();
    assert_eq!(Config::load(&path).opacity, 1.0);
}

#[test]
fn close_button_asks_the_window_to_close() {
    let (_d, mut h) = harness("close", &[("A.md", "x")], Mode::Read);
    h.get_by_label("Close").click();
    let mut closed = false;
    for _ in 0..4 {
        h.step();
        let mut views = h.output().viewport_output.values();
        closed |= views.any(|v| v.commands.contains(&eframe::egui::ViewportCommand::Close));
    }
    assert!(closed);
}

/// Run with `cargo test --release large -- --ignored --nocapture` to measure frame times.
#[test]
#[ignore = "timing depends on the machine"]
fn large_vault_timing() {
    let long =
        "Some **text** with a [[Note 7]] link, #tag and `code`.\n- [ ] task\n\n".repeat(3000);
    let mut files = vec![("Long.md".to_owned(), long)];
    for i in 0..2000 {
        files.push((format!("Note {i}.md"), format!("[[Note {}]] [[Note {}]]", i / 2, i / 7)));
    }
    let refs: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_d, mut h) = harness("large", &refs, Mode::Edit);
    let time = |h: &mut Harness<'static, App>, name: &str| {
        let t = std::time::Instant::now();
        h.run_steps(10);
        println!("{name}: {:?} per frame", t.elapsed() / 10);
    };
    time(&mut h, "edit 200 KB note");
    h.state_mut().config.mode = Mode::Read;
    time(&mut h, "read 200 KB note");
    h.state_mut().show_graph = true;
    h.run_steps(2);
    time(&mut h, "graph 2000 notes");
    let t = std::time::Instant::now();
    h.state_mut().rescan();
    println!("rescan: {:?}", t.elapsed());
}

/// Writes screenshots when `FLINT_SHOTS` names a folder.
#[test]
fn every_view_draws() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo");
    let mut files: Vec<(String, String)> = Vec::new();
    for e in walkdir::WalkDir::new(&demo).into_iter().filter_map(Result::ok) {
        if e.path().extension().is_some_and(|x| x == "md") {
            let rel = e.path().strip_prefix(&demo).unwrap().to_string_lossy().into_owned();
            files.push((rel, fs::read_to_string(e.path()).unwrap()));
        }
    }
    files.sort_by_key(|f| f.0 != "Welcome.md");
    let refs: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(refs[0].1, HOME);
    let (_d, mut h) = harness("views", &refs, Mode::Read);
    let ctx = h.ctx.clone();
    let shots = std::env::var_os("FLINT_SHOTS").map(PathBuf::from);
    let shot = |h: &mut Harness<'static, App>, name: &str| {
        h.run_steps(4);
        if let Some(dir) = &shots {
            h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        }
    };
    shot(&mut h, "read");
    h.state_mut().config.mode = Mode::Split;
    shot(&mut h, "split");
    h.state_mut().run(Cmd::Palette, &ctx);
    shot(&mut h, "commands");
    h.state_mut().overlay = None;
    h.state_mut().graph.options.tags = true;
    h.state_mut().run(Cmd::Graph, &ctx);
    shot(&mut h, "graph");
    h.state_mut().run(Cmd::Graph, &ctx);
    h.state_mut().config.mode = Mode::Read;
    h.state_mut().set_theme(&ctx, false);
    shot(&mut h, "light");
    h.state_mut().run(Cmd::Settings, &ctx);
    shot(&mut h, "settings");
}
