//! Flint: a minimalist, local-first Markdown notes app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg(target_os = "linux")]
mod blur;
mod buffer;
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
mod moves;
mod names;
mod obsidian;
mod render;
mod repeat;
mod scheme;
mod search;
mod share;
mod svg;
mod system;
mod tasks;
mod theme;
mod ui;
mod vault;
mod watch;
mod workspace;

use eframe::egui::ViewportBuilder;
use std::path::PathBuf;

/// The smallest size of the window.
const LEAST: [f32; 2] = [420.0, 380.0];

fn main() -> eframe::Result {
    let arg = std::env::args_os().nth(1);
    if arg.as_ref().is_some_and(|a| a == "--help" || a == "-h") {
        println!("Usage: flint [FOLDER]\n\nOpens FOLDER, or the last one used.");
        return Ok(());
    }
    let paths = config::Paths::system();
    let mut config = paths.config.as_deref().map(config::Config::load).unwrap_or_default();
    if let Some(folder) = arg {
        let folder = PathBuf::from(folder);
        let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
        if config.vault.as_ref() != Some(&folder) {
            config.open.clear();
        }
        config.vault = Some(folder);
    }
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
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, config, paths)))),
    )
}
