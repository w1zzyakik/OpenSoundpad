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
mod webimport;

fn main() -> eframe::Result<()> {
    // `soundpad://…` links open a new process; hand them to the running instance.
    let mut pending = None;
    if let Some(uri) = std::env::args().skip(1).find(|a| a.starts_with("soundpad://")) {
        if forward_to_running(&uri) {
            return Ok(());
        }
        pending = Some(uri);
    }

    let library = util::load_json(&util::library_path()).unwrap_or_default();
    let mut settings: model::Settings =
        util::load_json(&util::settings_path()).unwrap_or_default();
    if settings.mic_out_device.is_none() {
        if let Some(device) = audio::find_virtual_output() {
            settings.mic_out_device = Some(device);
            settings.mic_passthrough = true;
            let _ = util::save_json(&util::settings_path(), &settings);
        }
    }
    if settings.web_import_enabled {
        webimport::register_protocol();
    }

    let shared = audio::Shared::new(library, settings);
    shared.lock().unwrap().sync_settings();

    let api_status = api::spawn(shared.clone());
    let hotkeys = hotkeys::spawn(shared.clone());

    if let Some(uri) = pending {
        webimport::handle_uri(&shared, &uri);
    }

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

fn forward_to_running(uri: &str) -> bool {
    use std::io::Write;
    let Ok(mut pipe) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(r"\\.\pipe\sp_remote_control")
    else {
        return false;
    };
    let command = format!("DoImportUrl(\"{}\")", uri.replace('"', ""));
    pipe.write_all(command.as_bytes()).is_ok() && pipe.flush().is_ok()
}
