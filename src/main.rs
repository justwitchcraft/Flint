//! Flint: a minimalist, local-first Markdown notes app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg(target_os = "linux")]
mod blur;
mod buffer;
mod capture;
mod clip;
mod cmd;
mod code;
mod config;
mod date;
mod diagram;
mod edit;
mod emoji;
mod export;
mod extract;
mod find;
mod fit;
mod fonts;
mod graph;
mod history;
mod html;
mod images;
mod math;
mod mathml;
mod md;
mod mentions;
mod merge;
mod moves;
mod names;
mod obsidian;
mod pdf;
mod props;
mod render;
mod repeat;
mod scheme;
mod search;
mod share;
mod spell;
mod start;
mod svg;
mod system;
mod tasks;
mod theme;
mod ui;
mod vault;
mod watch;
mod workspace;

use app::App;
use capture::Wish;
use config::{Config, Paths};
use eframe::egui::{Context, ViewportBuilder};
use start::{Ask, Start};
use std::io::{IsTerminal, Read};

/// The smallest size of the window.
const LEAST: [f32; 2] = [420.0, 380.0];

fn main() -> eframe::Result {
    let paths = Paths::system();
    let config = paths.config.as_deref().map(Config::load).unwrap_or_default();
    let words: Vec<_> = std::env::args_os().skip(1).collect();
    let start = match start::read(&words, &config.recent) {
        Ask::Open(start) => start,
        Ask::Add(text) => quietly(config, paths, |app| app.add_text(&text.unwrap_or_else(piped))),
        Ask::Task(text) => quietly(config, paths, |app| app.add_task(&text)),
        Ask::Capture => return capture(config, paths),
        Ask::Help => {
            println!("{}", start::HELP);
            return Ok(());
        }
        Ask::Refuse(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/flint.png"))
        .expect("the bundled icon is a valid PNG");
    let viewport = ViewportBuilder::default()
        .with_icon(icon)
        .with_title("Flint")
        .with_app_id("flint")
        .with_decorations(false)
        .with_transparent(true)
        .with_inner_size(config.window.map(|x| x.clamp(LEAST[1], 10_000.0)))
        .with_maximized(config.maximized)
        .with_min_inner_size(LEAST);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "flint",
        options,
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx, config, paths);
            app.begin(start);
            Ok(Box::new(app))
        }),
    )
}

/// What another program says.
fn piped() -> String {
    let mut input = std::io::stdin();
    if input.is_terminal() {
        eprintln!("What should be written? Try: flint add \"Buy soil\"");
        std::process::exit(2);
    }
    let mut text = String::new();
    // Something that is not text cannot be part of a note.
    _ = input.read_to_string(&mut text);
    text
}

/// Asks for something to write down, and does so once the window is gone.
fn capture(config: Config, paths: Paths) -> eframe::Result {
    let draft = paths.state.as_ref().map(|dir| dir.join("draft.md"));
    let left = draft.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let keep = move |text: &str| {
        let Some(path) = &draft else { return };
        if text.is_empty() {
            _ = std::fs::remove_file(path);
        } else {
            _ = path.parent().map(std::fs::create_dir_all);
            _ = std::fs::write(path, text);
        }
    };
    let (text, task) = match capture::ask(&config, left)? {
        Wish::Later(text) => {
            keep(&text);
            return Ok(());
        }
        Wish::Line(text) => (text, false),
        Wish::Task(text) => (text, true),
    };
    // It is only forgotten once it is in a note.
    keep(&text);
    quietly(config, paths, |app| {
        let done = if task { app.add_task(&text) } else { app.add_text(&text) };
        if done {
            keep("");
        }
        done
    })
}

/// Changes notes without opening a window, and says what came out of it.
fn quietly(config: Config, paths: Paths, change: impl FnOnce(&mut App) -> bool) -> ! {
    // Nothing about the window is different after this, so the settings are left alone.
    let mut app = App::new(
        &Context::default(),
        config,
        Paths { config: None, dictionaries: Vec::new(), ..paths },
    );
    app.begin(Start::default());
    let done = change(&mut app);
    match app.toast.map(|t| t.text) {
        Some(text) if done => println!("{text}"),
        Some(text) => eprintln!("{text}"),
        None if app.vault.is_none() => {
            eprintln!("There are no notes yet. Open a folder first: flint FOLDER");
        }
        None => eprintln!("There is nothing to write"),
    }
    std::process::exit(i32::from(!done))
}
