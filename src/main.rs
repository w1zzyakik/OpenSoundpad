#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod audio;
mod export;
mod hotkeys;
mod media;
mod model;
mod recording;
mod spl;
mod ui;
mod util;

fn main() -> eframe::Result<()> {
    let library = util::load_json(&util::library_path()).unwrap_or_default();
    let settings = util::load_json(&util::settings_path()).unwrap_or_default();
    let shared = audio::Shared::new(library, settings);
    shared.lock().unwrap().sync_settings();

    let api_status = api::spawn(shared.clone());
    let hotkeys = hotkeys::spawn(shared.clone());

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([900.0, 560.0])
            .with_title("OpenSoundpad"),
        ..Default::default()
    };

    eframe::run_native(
        "OpenSoundpad",
        options,
        Box::new(move |cc| {
            let mut app = ui::App::new(shared, api_status, hotkeys);
            app.setup(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
