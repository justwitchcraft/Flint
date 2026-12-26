//! Flint: a minimalist, local-first Markdown notes app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg(target_os = "linux")]
mod blur;
#[allow(dead_code)] // The live editor will use all of it.
mod buffer;
mod code;
mod config;
#[allow(dead_code)] // The next commits build the editor on top of it.
mod edit;
mod editor;
mod graph;
mod md;
mod render;
mod theme;
mod ui;
#[cfg(test)]
mod ui_tests;
mod vault;

use eframe::egui::ViewportBuilder;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let arg = std::env::args_os().nth(1);
    if arg.as_ref().is_some_and(|a| a == "--help" || a == "-h") {
        println!("Usage: flint [FOLDER]\n\nOpens FOLDER, or the last one used.");
        return Ok(());
    }
    let path = config::Config::path();
    let mut config = path.as_deref().map(config::Config::load).unwrap_or_default();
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
        .with_inner_size([1200.0, 780.0])
        .with_min_inner_size([560.0, 380.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "flint",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, config, path)))),
    )
}
