//! `main.rs` only calls [`run`]; everything lives in this library so unit
//! tests build without the app's administrator manifest.

mod availability;
mod backup;
mod game_state;
mod games;
mod http;
mod i18n;
mod launcher;
mod lol_settings;
mod paths;
mod platform;
mod remember;
mod riot_api;
mod settings;
mod ui;
mod update;
mod vault;

use eframe::egui;

/// Same artwork as the exe icon.
fn icon() -> egui::IconData {
    let img = image::load_from_memory_with_format(
        include_bytes!("../assets/app.png"),
        image::ImageFormat::Png,
    )
    .expect("embedded app.png is valid")
    .to_rgba8();
    egui::IconData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }
}

pub fn run() -> eframe::Result {
    // A relaunch ("restart as administrator", an update) waits for the old copy
    // to exit; any other second launch just brings the running copy forward.
    let relaunch = std::env::args().any(|a| a == "--launch" || a == update::UPDATED_ARG);
    let Some(_instance) = platform::single_instance::acquire(relaunch) else {
        return Ok(());
    };
    paths::migrate_legacy_vault();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Riot Account Manager")
            .with_inner_size([1000.0, 700.0])
            .with_min_inner_size([800.0, 560.0])
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Riot Account Manager",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
