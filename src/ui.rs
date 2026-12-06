use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke,
    TextStyle, Vec2,
};

use crate::audio::{self, AudioEngine, Shared};
use crate::export::{self, ExportFormat, ExportResult};
use crate::hotkeys::{self, Hotkeys};
use crate::media;
use crate::model::{
    format_duration, Category, Hotkey, Library, PlayMode, Settings, MOD_ALT, MOD_CTRL, MOD_SHIFT,
};
use crate::spl;
use crate::util;
use crate::webimport;

const BG: Color32 = Color32::from_rgb(0x0e, 0x10, 0x15);
const PANEL: Color32 = Color32::from_rgb(0x15, 0x18, 0x1f);
const CARD: Color32 = Color32::from_rgb(0x1a, 0x1e, 0x27);
const CARD_HOVER: Color32 = Color32::from_rgb(0x21, 0x26, 0x32);
const CARD_SEL: Color32 = Color32::from_rgb(0x26, 0x22, 0x3d);
const FIELD: Color32 = Color32::from_rgb(0x0b, 0x0d, 0x12);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf2);
const MUTED: Color32 = Color32::from_rgb(0x8a, 0x92, 0xa6);
const ACCENT: Color32 = Color32::from_rgb(0x8b, 0x5c, 0xf6);
const ACCENT_DIM: Color32 = Color32::from_rgb(0x53, 0x3b, 0x9c);
const ACCENT2: Color32 = Color32::from_rgb(0x22, 0xd3, 0xee);
const GREEN: Color32 = Color32::from_rgb(0x34, 0xd3, 0x99);
const RED: Color32 = Color32::from_rgb(0xef, 0x44, 0x66);
const AMBER: Color32 = Color32::from_rgb(0xf5, 0xb3, 0x4c);

#[derive(Clone, Copy)]
enum SoundAction {
    Toggle,
    PlayDefault,
    Play(bool, bool),
    Rename,
    SetHotkey,
    ToggleLoop,
    SetMode(PlayMode),
    Normalize,
    Trim,
    Reveal,
    Remove,
    Duplicate,
}

#[derive(Clone, Copy)]
enum CategoryAction {
    Rename,
    Delete,
    AddChild,
}

struct HotkeyCapture {
    sound: Option<u64>,
    special: Option<String>,
    label: String,
}

struct TrimState {
    id: u64,
    title: String,
    duration_ms: u64,
    start_ms: f32,
    end_ms: f32,
}

pub struct App {
    shared: Arc<Mutex<Shared>>,
    engine: AudioEngine,
    api_status: Arc<Mutex<Option<String>>>,
    hotkeys: Hotkeys,
    outputs: Vec<String>,
    inputs: Vec<String>,

    settings_open: bool,
    about_open: bool,
    hotkey_overview_open: bool,
    rename_sound: Option<(u64, String)>,
    rename_cat: Option<(u64, String)>,
    new_cat: Option<(Option<u64>, String)>,
    hotkey_capture: Option<HotkeyCapture>,
    tts_open: bool,
    tts_text: String,
    export_open: bool,
    web_open: bool,
    web_link: String,
    export_format: ExportFormat,
    export_normalize: bool,
    export_job: Option<mpsc::Receiver<Result<ExportResult, String>>>,
    trim: Option<TrimState>,
    job: Option<mpsc::Receiver<Result<String, String>>>,
    toast: Option<(String, Instant)>,
    last_save: Instant,
}

impl App {
    pub fn new(
        shared: Arc<Mutex<Shared>>,
        api_status: Arc<Mutex<Option<String>>>,
        hotkeys: Hotkeys,
    ) -> Self {
        Self {
            shared,
            engine: AudioEngine::default(),
            api_status,
            hotkeys,
            outputs: audio::output_device_names(),
            inputs: audio::input_device_names(),
            settings_open: false,
            about_open: false,
            hotkey_overview_open: false,
            rename_sound: None,
            rename_cat: None,
            new_cat: None,
            hotkey_capture: None,
            tts_open: false,
            tts_text: String::new(),
            export_open: false,
            web_open: false,
            web_link: String::new(),
            export_format: ExportFormat::Opus,
            export_normalize: true,
            export_job: None,
            trim: None,
            job: None,
            toast: None,
            last_save: Instant::now(),
        }
    }

    pub fn setup(&mut self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.extreme_bg_color = FIELD;
        v.faint_bg_color = CARD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.hyperlink_color = ACCENT2;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.rounding = Rounding::same(7.0);
        v.widgets.hovered.bg_fill = CARD_HOVER;
        v.widgets.hovered.weak_bg_fill = CARD_HOVER;
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.hovered.rounding = Rounding::same(7.0);
        v.widgets.active.bg_fill = ACCENT_DIM;
        v.widgets.active.weak_bg_fill = ACCENT_DIM;
        v.widgets.active.rounding = Rounding::same(7.0);
        v.widgets.open.bg_fill = CARD_HOVER;
        v.window_rounding = Rounding::same(12.0);
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(9.0, 5.0);
        style.spacing.scroll.bar_width = 8.0;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.5)),
            (TextStyle::Heading, FontId::proportional(20.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        ctx.set_style(style);
    }

    fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    fn close_capture(&mut self) {
        self.hotkey_capture = None;
        self.hotkeys.suspended.store(false, Ordering::Relaxed);
    }

    fn apply_hotkey(&mut self, hk: Option<Hotkey>) {
        let Some(capture) = self.hotkey_capture.take() else {
            return;
        };
        self.hotkeys.suspended.store(false, Ordering::Relaxed);
        let mut s = self.shared.lock().unwrap();
        if let Some(id) = capture.sound {
            if let Some(hk) = hk {
                for other in &mut s.lib.sounds {
                    if other.id != id && other.hotkey == Some(hk) {
                        other.hotkey = None;
                    }
                }
            }
            if let Some(sound) = s.lib.sound_mut(id) {
                sound.hotkey = hk;
            }
        } else if let Some(name) = capture.special {
            s.settings.special_hotkeys.insert(name, hk);
        }
        s.dirty = true;
        drop(s);
        match hk {
            Some(hk) => self.toast(format!("Hotkey set to {}", hk.display())),
            None => self.toast("Hotkey removed"),
        }
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut added = 0usize;
        {
            let mut s = self.shared.lock().unwrap();
            for path in paths {
                if !path.exists() {
                    continue;
                }
                let info = media::probe(&path);
                let id = s.lib.add_sound(
                    path.to_string_lossy().to_string(),
                    info.title,
                    info.artist,
                    info.duration_ms,
                );
                s.selected_sound = Some(id);
                added += 1;
            }
            if added > 0 {
                s.dirty = true;
            }
        }
        if added > 0 {
            self.toast(format!("Added {added} sound(s)"));
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        self.engine.sync(&self.shared);

        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(Ok(msg)) => {
                    self.job = None;
                    self.toast(msg);
                }
                Ok(Err(err)) => {
                    self.job = None;
                    self.toast(format!("Error: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.job = None,
            }
        }
        if let Some(rx) = &self.export_job {
            match rx.try_recv() {
                Ok(Ok(result)) => {
                    self.export_job = None;
                    self.toast(format!(
                        "Exported {} ({})",
                        result.path.display(),
                        export::human_size(result.bytes)
                    ));
                }
                Ok(Err(err)) => {
                    self.export_job = None;
                    self.toast(format!("Export failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.export_job = None,
            }
        }

        // Auto-save.
        if self.last_save.elapsed() > Duration::from_secs(2) {
            self.last_save = Instant::now();
            let (lib, settings) = {
                let s = self.shared.lock().unwrap();
                (s.lib.clone(), s.settings.clone())
            };
            let _ = util::save_json(&util::library_path(), &lib);
            let _ = util::save_json(&util::settings_path(), &settings);
            if let Ok(mut s) = self.shared.lock() {
                s.dirty = false;
            }
        }

        // Stop recording automatically at the configured limit.
        let (recording, full) = {
            let s = self.shared.lock().unwrap();
            let m = s.mixer.lock().unwrap();
            (m.recording.is_some(), m.record_full)
        };
        if recording && full {
            if let Some(samples) = audio::stop_recording(&self.shared) {
                crate::recording::save_recording(&self.shared, samples);
                self.toast("Recording limit reached — saved");
            }
        }

        if self.hotkey_capture.is_some() {
            self.hotkeys.suspended.store(true, Ordering::Relaxed);
            let (mods, key) = ctx.input(|i| {
                let key = i.events.iter().find_map(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                });
                (i.modifiers, key)
            });
            if let Some(key) = key {
                if key == egui::Key::Escape {
                    self.close_capture();
                } else if key == egui::Key::Backspace || key == egui::Key::Delete {
                    self.apply_hotkey(None);
                } else if let Some(vk) = egui_key_to_vk(key) {
                    self.apply_hotkey(Some(Hotkey::new(egui_mods(mods), vk)));
                }
            }
        }

        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(6) {
                self.toast = None;
            }
        }

        // Dropped files.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        self.add_paths(dropped);

        let playing = {
            let s = self.shared.lock().unwrap();
            let m = s.mixer.lock().unwrap();
            !m.tracks.is_empty() || m.recording.is_some()
        };
        ctx.request_repaint_after(if playing {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(200)
        });
    }

    fn draw_top(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top")
            .exact_height(58.0)
            .frame(
                egui::Frame::none()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("OpenSoundpad").size(20.0).strong());
                    chip(ui, "RUST", ACCENT2, Color32::from_rgb(0x10, 0x2e, 0x38));
                    ui.add_space(14.0);

                    let mut search = self.shared.lock().unwrap().search.clone();
                    let resp = ui.add_sized(
                        [280.0, 28.0],
                        egui::TextEdit::singleline(&mut search)
                            .hint_text("Search sounds…  (title, artist, path)"),
                    );
                    if resp.changed() {
                        self.shared.lock().unwrap().search = search.clone();
                    }
                    if !search.is_empty() && ui.small_button("✕").clicked() {
                        self.shared.lock().unwrap().search.clear();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button(RichText::new("⚙").size(16.0))
                            .on_hover_text("Settings")
                            .clicked()
                        {
                            self.settings_open = true;
                        }

                        let api_text = self
                            .api_status
                            .lock()
                            .ok()
                            .and_then(|s| s.clone())
                            .unwrap_or_else(|| "Remote control offline".to_string());
                        let api_ok = api_text.starts_with("Listening");
                        let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(
                            dot.center(),
                            4.0,
                            if api_ok { GREEN } else { AMBER },
                        );
                        ui.allocate_rect(dot, Sense::hover())
                            .on_hover_text(format!("Soundpad API: {api_text}"));

                        let (enabled, dirty) = {
                            let s = self.shared.lock().unwrap();
                            let enabled = s.settings.hotkeys_enabled;
                            (enabled, s.dirty)
                        };
                        let _ = dirty;
                        if ui
                            .selectable_label(
                                enabled,
                                RichText::new(if enabled {
                                    "Hotkeys ON"
                                } else {
                                    "Hotkeys OFF"
                                })
                                .color(if enabled { Color32::WHITE } else { MUTED }),
                            )
                            .on_hover_text("Enable or disable global hotkeys")
                            .clicked()
                        {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.hotkeys_enabled = !enabled;
                        }

                        if ui.button("About").clicked() {
                            self.about_open = true;
                        }
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context) {
        let (categories, all_count, selected) = {
            let s = self.shared.lock().unwrap();
            (s.lib.categories.clone(), s.lib.sounds.len(), s.selected_category)
        };
        let tree = category_tree(&categories);

        egui::SidePanel::left("sidebar")
            .exact_width(224.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(12.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new("LIBRARY").size(10.5).color(MUTED));
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(ui.available_height() - 44.0)
                    .show(ui, |ui| {
                        let is_all = selected.is_none();
                        if category_row(ui, "All sounds", all_count, 0, is_all) {
                            let mut s = self.shared.lock().unwrap();
                            s.selected_category = None;
                            s.selected_sound = None;
                        }
                        let mut action: Option<(u64, CategoryAction)> = None;
                        for (cat, depth) in &tree {
                            let active = selected == Some(cat.id);
                            let resp = category_row_resp(
                                ui,
                                &cat.name,
                                cat.sounds.len(),
                                *depth,
                                active,
                            );
                            if resp.clicked() {
                                let mut s = self.shared.lock().unwrap();
                                s.selected_category = Some(cat.id);
                                s.selected_sound = None;
                            }
                            resp.context_menu(|ui| {
                                if ui.button("Rename").clicked() {
                                    action = Some((cat.id, CategoryAction::Rename));
                                    ui.close_menu();
                                }
                                if ui.button("Add subcategory").clicked() {
                                    action = Some((cat.id, CategoryAction::AddChild));
                                    ui.close_menu();
                                }
                                if ui.button("Delete category").clicked() {
                                    action = Some((cat.id, CategoryAction::Delete));
                                    ui.close_menu();
                                }
                            });
                        }
                        if let Some((id, act)) = action {
                            match act {
                                CategoryAction::Rename => {
                                    let name = self
                                        .shared
                                        .lock()
                                        .unwrap()
                                        .lib
                                        .category(id)
                                        .map(|c| c.name.clone())
                                        .unwrap_or_default();
                                    self.rename_cat = Some((id, name));
                                }
                                CategoryAction::Delete => {
                                    let mut s = self.shared.lock().unwrap();
                                    s.lib.remove_category(id);
                                    if s.selected_category == Some(id) {
                                        s.selected_category = None;
                                    }
                                    s.dirty = true;
                                }
                                CategoryAction::AddChild => {
                                    self.new_cat = Some((Some(id), String::new()));
                                }
                            }
                        }
                    });

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    if ui
                        .add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new(RichText::new("+  New category").color(ACCENT2))
                                .frame(false),
                        )
                        .clicked()
                    {
                        self.new_cat = Some((None, String::new()));
                    }
                });
            });
    }

    fn draw_center(&mut self, ctx: &egui::Context) {
        let (sounds, search, selected_cat, selected_sound, title, total_playing) = {
            let s = self.shared.lock().unwrap();
            let search = s.search.clone();
            let selected_cat = s.selected_category;
            let selected_sound = s.selected_sound;
            let mut list: Vec<crate::model::Sound> = if search.trim().is_empty() {
                s.lib
                    .sounds_in(selected_cat)
                    .into_iter()
                    .cloned()
                    .collect()
            } else {
                let q = search.to_lowercase();
                s.lib
                    .sounds
                    .iter()
                    .filter(|snd| {
                        snd.title.to_lowercase().contains(&q)
                            || snd.artist.to_lowercase().contains(&q)
                            || snd.url.to_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect()
            };
            let title = match selected_cat {
                Some(id) => s
                    .lib
                    .category(id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "All sounds".into()),
                None => "All sounds".to_string(),
            };
            list.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
            (list, search, selected_cat, selected_sound, title, 0usize)
        };
        let _ = (total_playing, selected_cat);
        let playing = audio::playback_info(&self.shared);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(16.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&title).size(19.0).strong());
                    ui.label(
                        RichText::new(format!("{} sounds", sounds.len()))
                            .color(MUTED)
                            .size(12.0),
                    );
                    if !search.is_empty() {
                        chip(
                            ui,
                            &format!("search: {search}"),
                            ACCENT2,
                            Color32::from_rgb(0x10, 0x2e, 0x38),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if accent_button(ui, "+  Add sounds").clicked() {
                            let files = rfd::FileDialog::new()
                                .add_filter("Audio & video", &media_filter())
                                .pick_files();
                            if let Some(files) = files {
                                self.add_paths(files);
                            }
                        }
                        let (collecting, queued) = {
                            let s = self.shared.lock().unwrap();
                            let w = s.web.lock().unwrap();
                            (
                                w.collecting,
                                w.items
                                    .iter()
                                    .filter(|i| matches!(i.status, webimport::Status::Done(_)))
                                    .count(),
                            )
                        };
                        let label = if collecting {
                            format!("Downloading… ({queued})")
                        } else {
                            "Download sounds".to_string()
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(label)
                                        .color(if collecting { ACCENT2 } else { TEXT }),
                                )
                                .fill(CARD)
                                .rounding(Rounding::same(8.0)),
                            )
                            .on_hover_text(
                                "Accept sounds from websites (“Add to Soundpad” links)",
                            )
                            .clicked()
                        {
                            self.shared.lock().unwrap().web.lock().unwrap().collecting = true;
                            self.web_open = true;
                        }
                        ui.menu_button("Export", |ui| {
                            if ui.button("Sound list (.spl)…").clicked() {
                                ui.close_menu();
                                self.export_spl();
                            }
                            if ui.button("All sounds as one file…").clicked() {
                                ui.close_menu();
                                self.export_open = true;
                            }
                        });
                        ui.menu_button("Import", |ui| {
                            if ui.button("Soundpad .spl…").clicked() {
                                ui.close_menu();
                                self.import_spl();
                            }
                            if ui
                                .button("Soundpad library (default location)")
                                .clicked()
                            {
                                ui.close_menu();
                                self.import_soundpad_default();
                            }
                        });
                        let recording = audio::is_recording(&self.shared);
                        let label = if recording { "Stop" } else { "Record" };
                        let color = if recording { RED } else { MUTED };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(label).color(color))
                                    .fill(CARD)
                                    .rounding(Rounding::same(8.0)),
                            )
                            .on_hover_text("Record the microphone")
                            .clicked()
                        {
                            hotkeys::toggle_recording(&self.shared);
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("TTS").color(TEXT))
                                    .fill(CARD)
                                    .rounding(Rounding::same(8.0)),
                            )
                            .on_hover_text("Text to speech")
                            .clicked()
                        {
                            self.tts_open = true;
                        }
                    });
                });
                ui.add_space(8.0);

                let widths = RowWidths::new(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.add_sized([26.0, 16.0], egui::Label::new(""));
                    ui.add_sized(
                        [widths.title, 16.0],
                        egui::Label::new(RichText::new("TITLE").size(10.0).color(MUTED)),
                    );
                    ui.add_sized(
                        [widths.hotkey, 16.0],
                        egui::Label::new(RichText::new("HOTKEY").size(10.0).color(MUTED)),
                    );
                    ui.add_sized(
                        [widths.duration, 16.0],
                        egui::Label::new(RichText::new("LENGTH").size(10.0).color(MUTED)),
                    );
                    ui.add_sized(
                        [widths.plays, 16.0],
                        egui::Label::new(RichText::new("PLAYS").size(10.0).color(MUTED)),
                    );
                    ui.add_sized(
                        [widths.volume, 16.0],
                        egui::Label::new(RichText::new("VOL").size(10.0).color(MUTED)),
                    );
                });
                ui.add_space(2.0);

                if sounds.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Nothing here yet").size(18.0).color(MUTED));
                        ui.label(
                            RichText::new("Drag & drop audio or video files, or press “Add sounds”.")
                                .color(MUTED),
                        );
                    });
                }

                let mut newly_selected = selected_sound;
                let mut pending: Option<(u64, SoundAction)> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for sound in &sounds {
                            let is_playing = playing.map(|p| p.0 == sound.id).unwrap_or(false);
                            let is_selected = selected_sound == Some(sound.id);
                            let fill = if is_selected {
                                CARD_SEL
                            } else if is_playing {
                                CARD_HOVER
                            } else {
                                CARD
                            };
                            let mut frame = egui::Frame::none()
                                .fill(fill)
                                .rounding(Rounding::same(9.0))
                                .inner_margin(Margin::symmetric(10.0, 6.0));
                            if is_playing {
                                frame = frame.stroke(Stroke::new(1.0_f32, ACCENT));
                            }
                            let mut action: Option<SoundAction> = None;
                            let resp = frame
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let play_label = if is_playing { "❚❚" } else { "▶" };
                                        if ui
                                            .add_sized(
                                                [26.0, 26.0],
                                                egui::Button::new(
                                                    RichText::new(play_label)
                                                        .color(if is_playing { ACCENT2 } else { TEXT }),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text(if is_playing {
                                                "Pause / resume"
                                            } else {
                                                "Play"
                                            })
                                            .clicked()
                                        {
                                            action = Some(SoundAction::Toggle);
                                        }

                                        ui.allocate_ui_with_layout(
                                            Vec2::new(widths.title, 30.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_max_width(widths.title);
                                                ui.vertical(|ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&sound.title)
                                                                .strong()
                                                                .color(TEXT),
                                                        )
                                                        .truncate(),
                                                    );
                                                    let subtitle = if !sound.artist.is_empty() {
                                                        sound.artist.clone()
                                                    } else {
                                                        PathBuf::from(&sound.url)
                                                            .file_name()
                                                            .map(|f| f.to_string_lossy().to_string())
                                                            .unwrap_or_default()
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(subtitle)
                                                                .size(10.5)
                                                                .color(MUTED),
                                                        )
                                                        .truncate(),
                                                    );
                                                });
                                            },
                                        );

                                        ui.add_sized(
                                            [widths.hotkey, 24.0],
                                            egui::Label::new(match sound.hotkey {
                                                Some(hk) => RichText::new(hk.display())
                                                    .color(ACCENT2)
                                                    .size(11.5),
                                                None => RichText::new("—").color(MUTED),
                                            }),
                                        );
                                        ui.add_sized(
                                            [widths.duration, 24.0],
                                            egui::Label::new(
                                                RichText::new(format_duration(
                                                    sound.duration_ms,
                                                ))
                                                .color(MUTED),
                                            ),
                                        );
                                        ui.add_sized(
                                            [widths.plays, 24.0],
                                            egui::Label::new(
                                                RichText::new(sound.play_count.to_string())
                                                    .color(MUTED),
                                            ),
                                        );
                                        ui.add_sized(
                                            [widths.volume, 24.0],
                                            egui::Label::new(
                                                RichText::new(format!("{}%", sound.volume))
                                                    .color(MUTED),
                                            ),
                                        );
                                        ui.menu_button("⋯", |ui| {
                                            sound_menu(ui, &mut action, sound);
                                        });
                                    });
                                })
                                .response
                                .interact(Sense::click());

                            if is_playing {
                                if let Some((_, pos, dur)) = playing {
                                    if dur > 0 {
                                        let rect = Rect::from_min_size(
                                            resp.rect.left_bottom() - Vec2::new(0.0, 2.0),
                                            Vec2::new(
                                                resp.rect.width() * (pos as f32 / dur as f32),
                                                2.0,
                                            ),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            Rounding::same(1.0),
                                            ACCENT2,
                                        );
                                    }
                                }
                            }

                            if resp.clicked() {
                                newly_selected = Some(sound.id);
                            }
                            if resp.double_clicked() {
                                action = Some(SoundAction::PlayDefault);
                            }
                            let resp = resp.context_menu(|ui| {
                                sound_menu(ui, &mut action, sound);
                            });
                            let _ = resp;

                            if let Some(action) = action {
                                if matches!(action, SoundAction::Toggle) {
                                    newly_selected = Some(sound.id);
                                }
                                pending = Some((sound.id, action));
                            }
                            ui.add_space(2.0);
                        }
                    });

                if newly_selected != selected_sound {
                    self.shared.lock().unwrap().selected_sound = newly_selected;
                }
                if let Some((id, action)) = pending {
                    let sound = self
                        .shared
                        .lock()
                        .unwrap()
                        .lib
                        .sound(id)
                        .cloned();
                    if let Some(sound) = sound {
                        self.apply_sound_action(&sound, action);
                    }
                }
            });
    }

    fn apply_sound_action(&mut self, sound: &crate::model::Sound, action: SoundAction) {
        match action {
            SoundAction::Toggle => {
                let playing = {
                    let s = self.shared.lock().unwrap();
                    let m = s.mixer.lock().unwrap();
                    m.current == Some(sound.id) && !m.tracks.is_empty()
                };
                if playing {
                    audio::toggle_pause(&self.shared);
                } else {
                    audio::play_sound(&self.shared, sound.id, None);
                }
            }
            SoundAction::PlayDefault => audio::play_sound(&self.shared, sound.id, None),
            SoundAction::Play(spk, mic) => {
                audio::play_sound(&self.shared, sound.id, Some((spk, mic)))
            }
            SoundAction::Rename => {
                self.rename_sound = Some((sound.id, sound.title.clone()));
            }
            SoundAction::SetHotkey => {
                self.hotkey_capture = Some(HotkeyCapture {
                    sound: Some(sound.id),
                    special: None,
                    label: sound.title.clone(),
                });
            }
            SoundAction::ToggleLoop => {
                let mut s = self.shared.lock().unwrap();
                if let Some(snd) = s.lib.sound_mut(sound.id) {
                    snd.looped = !snd.looped;
                }
                s.dirty = true;
            }
            SoundAction::SetMode(mode) => {
                let mut s = self.shared.lock().unwrap();
                if let Some(snd) = s.lib.sound_mut(sound.id) {
                    snd.play_mode = mode;
                }
                s.dirty = true;
            }
            SoundAction::Normalize => {
                let src = PathBuf::from(&sound.url);
                let ext = src
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_else(|| "mp3".into());
                let stem = src
                    .file_stem()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_else(|| "sound".into());
                let dst = util::recordings_dir().join(format!("{stem} (normalized).{ext}"));
                let shared = self.shared.clone();
                let db = self.shared.lock().unwrap().settings.normalization_db;
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let result = media::normalize_file(&src, &dst, db).map(|_| {
                        let info = media::probe(&dst);
                        let mut s = shared.lock().unwrap();
                        let id = s.lib.add_sound(
                            dst.to_string_lossy().to_string(),
                            format!("{} (normalized)", info.title),
                            info.artist,
                            info.duration_ms,
                        );
                        s.selected_sound = Some(id);
                        s.dirty = true;
                        format!("Normalized: {}", dst.display())
                    });
                    let _ = tx.send(result);
                });
                self.job = Some(rx);
            }
            SoundAction::Trim => {
                self.trim = Some(TrimState {
                    id: sound.id,
                    title: sound.title.clone(),
                    duration_ms: sound.duration_ms.max(1000),
                    start_ms: 0.0,
                    end_ms: sound.duration_ms.max(1000) as f32,
                });
            }
            SoundAction::Reveal => {
                let path = PathBuf::from(&sound.url);
                let _ = std::process::Command::new("explorer")
                    .arg("/select,")
                    .arg(path)
                    .spawn();
            }
            SoundAction::Remove => {
                let mut s = self.shared.lock().unwrap();
                s.lib.remove_sound(sound.id);
                if s.selected_sound == Some(sound.id) {
                    s.selected_sound = None;
                }
                s.dirty = true;
                drop(s);
                audio::remove_cached(&self.shared, sound.id);
                self.toast("Sound removed from library");
            }
            SoundAction::Duplicate => {
                let src = PathBuf::from(&sound.url);
                if !src.exists() {
                    self.toast("Source file not found");
                    return;
                }
                let ext = src
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_else(|| "mp3".into());
                let stem = util::sanitize_file_name(&sound.title);
                let dst = util::recordings_dir().join(format!("{stem} (copy).{ext}"));
                if std::fs::copy(&src, &dst).is_err() {
                    self.toast("Could not copy the file");
                    return;
                }
                let mut s = self.shared.lock().unwrap();
                let id = s.lib.add_sound(
                    dst.to_string_lossy().to_string(),
                    format!("{} (copy)", sound.title),
                    sound.artist.clone(),
                    sound.duration_ms,
                );
                s.selected_sound = Some(id);
                s.dirty = true;
            }
        }
    }

    fn draw_transport(&mut self, ctx: &egui::Context) {
        let info = audio::playback_info(&self.shared);
        let (settings, mixer_state) = {
            let s = self.shared.lock().unwrap();
            let m = s.mixer.lock().unwrap();
            (s.settings.clone(), (
                m.paused,
                m.mic_level,
                m.play_level,
                m.recording.is_some(),
                m.record_peak,
                m.last_error.clone(),
                m.tracks.is_empty(),
            ))
        };
        let (paused, mic_level, _play_level, recording, record_peak, last_error, idle) = mixer_state;
        let current_title = info.and_then(|(id, _, _)| {
            self.shared
                .lock()
                .unwrap()
                .lib
                .sound(id)
                .map(|s| s.title.clone())
        });
        let (pos, dur) = info.map(|(_, p, d)| (p, d)).unwrap_or((0, 0));

        egui::TopBottomPanel::bottom("transport")
            .exact_height(88.0)
            .frame(
                egui::Frame::none()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(16.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let title = current_title.clone().unwrap_or_else(|| "Nothing playing".into());
                    ui.add_sized(
                        [200.0, 18.0],
                        egui::Label::new(
                            RichText::new(title).strong().color(if idle { MUTED } else { TEXT }),
                        )
                        .truncate(),
                    );
                    let avail = (ui.available_width() - 96.0).max(120.0);
                    let mut pos_f = pos as f64;
                    let max = dur.max(1) as f64;
                    let slider = egui::Slider::new(&mut pos_f, 0.0..=max)
                        .show_value(false)
                        .trailing_fill(false);
                    if ui.add_sized([avail, 16.0], slider).changed() {
                        audio::seek_ms(&self.shared, pos_f as u64);
                    }
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            format_duration(pos),
                            format_duration(dur)
                        ))
                        .color(MUTED)
                        .monospace(),
                    );
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([32.0, 32.0], egui::Button::new("⏮"))
                        .on_hover_text("Previous")
                        .clicked()
                    {
                        self.play_relative(-1);
                    }
                    let label = if !idle && !paused { "⏸" } else { "▶" };
                    if ui
                        .add_sized(
                            [46.0, 34.0],
                            egui::Button::new(RichText::new(label).size(18.0).color(Color32::WHITE))
                                .fill(ACCENT)
                                .rounding(Rounding::same(10.0)),
                        )
                        .on_hover_text("Play / pause")
                        .clicked()
                    {
                        if idle {
                            self.play_selected_or_first();
                        } else {
                            audio::toggle_pause(&self.shared);
                        }
                    }
                    if ui
                        .add_sized([32.0, 32.0], egui::Button::new("⏹"))
                        .on_hover_text("Stop")
                        .clicked()
                    {
                        audio::stop_all(&self.shared);
                    }
                    if ui
                        .add_sized([32.0, 32.0], egui::Button::new("⏭"))
                        .on_hover_text("Next")
                        .clicked()
                    {
                        self.play_relative(1);
                    }
                    if ui
                        .add_sized([32.0, 32.0], egui::Button::new("🔀"))
                        .on_hover_text("Random sound")
                        .clicked()
                    {
                        let ids: Vec<u64> = self
                            .shared
                            .lock()
                            .unwrap()
                            .lib
                            .sounds
                            .iter()
                            .map(|s| s.id)
                            .collect();
                        if !ids.is_empty() {
                            let idx = pseudo_random() % ids.len();
                            audio::play_sound(&self.shared, ids[idx], None);
                        }
                    }

                    ui.add_space(10.0);
                    let recording = recording;
                    let label = if recording { "Stop recording" } else { "Record" };
                    let color = if recording { RED } else { MUTED };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(label).color(color))
                                .fill(CARD)
                                .rounding(Rounding::same(8.0)),
                        )
                        .clicked()
                    {
                        hotkeys::toggle_recording(&self.shared);
                    }
                    let peak = if recording { record_peak } else { 0.0 };
                    meter(ui, (mic_level.max(peak)).clamp(0.0, 1.0), 80.0, if recording { RED } else { GREEN });
                    ui.label(RichText::new("MIC").size(10.0).color(MUTED));

                    if let Some(err) = last_error {
                        ui.add_space(8.0);
                        ui.label(RichText::new("⚠").color(AMBER))
                            .on_hover_text(err.clone());
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut volume = settings.volume;
                        let mute_label = if settings.muted { "🔇" } else { "🔊" };
                        if ui.button(mute_label).on_hover_text("Mute").clicked() {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.muted = !s.settings.muted;
                            s.sync_settings();
                        }
                        if ui
                            .add_sized(
                                [120.0, 18.0],
                                egui::Slider::new(&mut volume, 0..=100)
                                    .show_value(true)
                                    .suffix("%"),
                            )
                            .changed()
                        {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.volume = volume;
                            s.sync_settings();
                        }
                    });
                });
            });
    }

    fn draw_hotbar(&mut self, ctx: &egui::Context) {
        let (enabled, page, pages, selected_sound) = {
            let s = self.shared.lock().unwrap();
            (
                s.settings.hotbar_enabled,
                s.settings.hotbar_page,
                s.lib.hotbar.clone(),
                s.selected_sound,
            )
        };
        if !enabled {
            return;
        }
        let page_count = pages.len().max(1);
        let page = page.min(page_count - 1);
        let slots = pages.get(page).cloned().unwrap_or_else(|| vec![None; 8]);
        let titles: Vec<Option<String>> = slots
            .iter()
            .map(|slot| {
                slot.and_then(|id| {
                    self.shared
                        .lock()
                        .unwrap()
                        .lib
                        .sound(id)
                        .map(|s| s.title.clone())
                })
            })
            .collect();

        egui::TopBottomPanel::bottom("hotbar")
            .exact_height(74.0)
            .frame(
                egui::Frame::none()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(16.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("HOTBAR").size(10.0).color(MUTED));
                    let slot_w = ((ui.available_width() - 130.0) / 8.0).max(70.0);
                    for (i, title) in titles.iter().enumerate() {
                        let label = title.clone().unwrap_or_else(|| "—".to_string());
                        let btn = egui::Button::new(
                            RichText::new(truncate(&label, 16))
                                .color(if title.is_some() { TEXT } else { MUTED }),
                        )
                        .fill(CARD)
                        .rounding(Rounding::same(8.0));
                        let resp = ui.add_sized([slot_w, 44.0], btn);
                        if resp.clicked() {
                            let s = self.shared.lock().unwrap();
                            if let Some(Some(id)) = s.lib.hotbar.get(page).and_then(|p| p.get(i)) {
                                let id = *id;
                                drop(s);
                                audio::play_sound(&self.shared, id, None);
                            }
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Assign selected sound").clicked() {
                                if let Some(id) = selected_sound {
                                    let mut s = self.shared.lock().unwrap();
                                    *s.lib.hotbar_slot(page, i) = Some(id);
                                    s.dirty = true;
                                }
                                ui.close_menu();
                            }
                            if ui.button("Clear slot").clicked() {
                                let mut s = self.shared.lock().unwrap();
                                *s.lib.hotbar_slot(page, i) = None;
                                s.dirty = true;
                                ui.close_menu();
                            }
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("▶").clicked() {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.hotbar_page = (page + 1) % page_count;
                        }
                        ui.label(RichText::new(format!("{}/{}", page + 1, page_count)).color(MUTED));
                        if ui.small_button("◀").clicked() {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.hotbar_page = (page + page_count - 1) % page_count;
                        }
                        if ui.small_button("+ page").clicked() {
                            let mut s = self.shared.lock().unwrap();
                            s.lib.hotbar.push(vec![None; 8]);
                            s.dirty = true;
                        }
                        if ui.small_button("hide").clicked() {
                            let mut s = self.shared.lock().unwrap();
                            s.settings.hotbar_enabled = false;
                        }
                    });
                });
            });
    }

    fn play_relative(&mut self, delta: isize) {
        let (current, ids) = {
            let s = self.shared.lock().unwrap();
            let current = s.mixer.lock().unwrap().current;
            (current, s.lib.sounds.iter().map(|x| x.id).collect::<Vec<_>>())
        };
        if ids.is_empty() {
            return;
        }
        let pos = current
            .and_then(|id| ids.iter().position(|x| *x == id))
            .unwrap_or(0);
        let next = (pos as isize + delta).clamp(0, ids.len() as isize - 1) as usize;
        audio::play_sound(&self.shared, ids[next], None);
    }

    fn play_selected_or_first(&mut self) {
        let (selected, first) = {
            let s = self.shared.lock().unwrap();
            (s.selected_sound, s.lib.sounds.first().map(|s| s.id))
        };
        if let Some(id) = selected.or(first) {
            audio::play_sound(&self.shared, id, None);
        } else {
            self.toast("Add a sound first");
        }
    }

    fn export_spl(&mut self) {
        let file = rfd::FileDialog::new()
            .add_filter("Soundpad sound list", &["spl"])
            .set_file_name("soundlist.spl")
            .save_file();
        let Some(path) = file else { return };
        let lib = self.shared.lock().unwrap().lib.clone();
        match spl::export(&path, &lib) {
            Ok(copied) => self.toast(format!(
                "Exported {} sound(s) to {}",
                copied,
                path.display()
            )),
            Err(e) => self.toast(format!("Export failed: {e}")),
        }
    }

    fn import_spl(&mut self) {
        let file = rfd::FileDialog::new()
            .add_filter("Soundpad sound list", &["spl"])
            .pick_file();
        let Some(path) = file else { return };
        let result = {
            let mut s = self.shared.lock().unwrap();
            let result = spl::import_into(&path, &mut s.lib);
            if result.is_ok() {
                s.dirty = true;
            }
            result
        };
        match result {
            Ok(report) => self.toast(format!(
                "Imported {} sounds, {} categories{}",
                report.sounds,
                report.categories,
                if report.missing_files > 0 {
                    format!(", {} file(s) missing", report.missing_files)
                } else {
                    String::new()
                }
            )),
            Err(e) => self.toast(format!("Import failed: {e}")),
        }
    }

    fn import_soundpad_default(&mut self) {
        let path = dirs::data_dir()
            .map(|d| d.join("Leppsoft").join("soundlist.spl"))
            .unwrap_or_default();
        if !path.exists() {
            self.toast("No Soundpad library found at %APPDATA%\\Leppsoft\\soundlist.spl");
            return;
        }
        let result = {
            let mut s = self.shared.lock().unwrap();
            let result = spl::import_into(&path, &mut s.lib);
            if result.is_ok() {
                s.dirty = true;
            }
            result
        };
        match result {
            Ok(report) => self.toast(format!(
                "Imported Soundpad library: {} sounds, {} categories",
                report.sounds, report.categories
            )),
            Err(e) => self.toast(format!("Import failed: {e}")),
        }
    }

    fn windows(&mut self, ctx: &egui::Context) {
        self.window_settings(ctx);
        self.window_webimport(ctx);
        self.window_rename_sound(ctx);
        self.window_rename_category(ctx);
        self.window_new_category(ctx);
        self.window_hotkey_capture(ctx);
        self.window_tts(ctx);
        self.window_export(ctx);
        self.window_trim(ctx);
        self.window_hotkey_overview(ctx);
        self.window_about(ctx);
    }

    fn window_webimport(&mut self, ctx: &egui::Context) {
        if !self.web_open {
            return;
        }
        let shared = self.shared.clone();
        let (items, message) = {
            let s = shared.lock().unwrap();
            let w = s.web.lock().unwrap();
            (w.items.clone(), w.message.clone())
        };
        let ready = items
            .iter()
            .filter(|i| matches!(i.status, webimport::Status::Done(_)))
            .count();
        let mut link = std::mem::take(&mut self.web_link);
        let mut open = true;
        let mut add_now = false;
        let mut cancel = false;

        egui::Window::new("Download sounds")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(540.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Click an “Add to Soundpad” button on any website. The link opens \
                         through the soundpad:// protocol and lands in this queue.",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
                ui.add_space(6.0);
                if items.is_empty() {
                    ui.label(RichText::new("Nothing downloaded yet.").color(MUTED));
                }
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for item in &items {
                            let (state, color) = match &item.status {
                                webimport::Status::Queued => ("queued".to_string(), MUTED),
                                webimport::Status::Downloading => {
                                    ("downloading…".to_string(), ACCENT2)
                                }
                                webimport::Status::Done(_) => ("ready".to_string(), GREEN),
                                webimport::Status::Failed(e) => {
                                    (format!("failed — {e}"), RED)
                                }
                            };
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [300.0, 18.0],
                                    egui::Label::new(truncate(&item.name, 44)),
                                );
                                ui.label(RichText::new(state).size(11.0).color(color));
                            })
                            .response
                            .on_hover_text(&item.url);
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [330.0, 24.0],
                        egui::TextEdit::singleline(&mut link)
                            .hint_text("soundpad://sound/url/https://…"),
                    );
                    if ui.button("Add link").clicked() && !link.trim().is_empty() {
                        webimport::handle_uri(&shared, link.trim());
                        link.clear();
                    }
                });
                if let Some(text) = &message {
                    ui.label(RichText::new(text).size(11.0).color(AMBER));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            ready > 0,
                            egui::Button::new(format!("Done — add {ready} sound(s)")),
                        )
                        .clicked()
                    {
                        add_now = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if ui.button("Open download folder").clicked() {
                        let _ = std::process::Command::new("explorer")
                            .arg(util::recordings_dir())
                            .spawn();
                    }
                });
                if items
                    .iter()
                    .any(|i| matches!(i.status, webimport::Status::Failed(_)))
                {
                    ui.label(
                        RichText::new("Failed downloads stay queued until you press Cancel.")
                            .size(11.0)
                            .color(MUTED),
                    );
                }
            });

        self.web_link = link;
        if add_now {
            let paths = webimport::take_done(&shared);
            if paths.is_empty() {
                self.toast("Nothing to add");
            } else {
                self.add_paths(paths);
            }
            self.web_open = false;
        } else if cancel || !open {
            webimport::cancel(&shared);
            self.web_open = false;
        }
    }

    fn window_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut st = self.shared.lock().unwrap().settings.clone();
        let api_text = self
            .api_status
            .lock()
            .ok()
            .and_then(|s| s.clone())
            .unwrap_or_default();
        let mut open = true;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(540.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                    egui::CollapsingHeader::new("Audio")
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("Refresh devices").clicked() {
                                    self.outputs = audio::output_device_names();
                                    self.inputs = audio::input_device_names();
                                }
                                if ui.button("Restart audio").clicked() {
                                    self.engine.restart_now(&self.shared);
                                }
                                if let Some(err) = &self.engine.error {
                                    ui.label(RichText::new("⚠").color(AMBER))
                                        .on_hover_text(err.clone());
                                }
                            });
                            device_combo(ui, "Speakers", &mut st.speakers_device, &self.outputs);
                            device_combo(ui, "Microphone output", &mut st.mic_out_device, &self.outputs);
                            device_combo(ui, "Microphone input", &mut st.mic_in_device, &self.inputs);
                            if ui.small_button("Detect virtual cable").clicked() {
                                match audio::find_virtual_output() {
                                    Some(dev) => {
                                        st.mic_out_device = Some(dev);
                                        st.mic_passthrough = true;
                                    }
                                    None => self.toast(
                                        "No virtual cable found — install VB-Cable or VoiceMeeter",
                                    ),
                                }
                            }
                            if st.mic_out_device.is_none()
                                || st.mic_out_device == st.speakers_device
                            {
                                ui.label(
                                    RichText::new(
                                        "No separate microphone output — sounds stay on your \
                                         speakers and nobody else hears them.",
                                    )
                                    .size(11.0)
                                    .color(AMBER),
                                );
                            }
                            ui.label(
                                RichText::new(
                                    "To send sounds into voice chat, set Microphone output to a virtual cable \
                                     (VB-Cable / VoiceMeeter / Soundpad Audio) and select that cable as the \
                                     microphone in your voice app. Keep Microphone input as your real mic.",
                                )
                                .size(11.0)
                                .color(MUTED),
                            );
                            ui.add_space(6.0);
                            ui.checkbox(&mut st.mic_passthrough, "Mix live microphone into the virtual mic");
                            ui.add(
                                egui::Slider::new(&mut st.mic_gain, 0.0..=2.0)
                                    .text("Mic gain")
                                    .fixed_decimals(2),
                            );
                            ui.add(
                                egui::Slider::new(&mut st.mic_delay_ms, 0..=1000)
                                    .text("Sound delay on mic (ms)"),
                            );
                            ui.checkbox(&mut st.stop_others, "Stop other sounds when a new one starts");
                            ui.checkbox(&mut st.play_on_speakers, "Also play sounds on speakers by default");
                        });
                    egui::CollapsingHeader::new("Hotkeys")
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.checkbox(&mut st.hotkeys_enabled, "Enable global hotkeys");
                            ui.horizontal(|ui| {
                                ui.label("Index hotkey modifier:");
                                let mut idx = st.index_hotkey_modifier;
                                for (label, bit) in
                                    [("Ctrl", MOD_CTRL), ("Shift", MOD_SHIFT), ("Alt", MOD_ALT)]
                                {
                                    let mut on = idx & bit != 0;
                                    if ui.checkbox(&mut on, label).changed() {
                                        if on {
                                            idx |= bit;
                                        } else {
                                            idx &= !bit;
                                        }
                                    }
                                }
                                st.index_hotkey_modifier = idx;
                            });
                            ui.label(
                                RichText::new("Hotkeys work globally; mouse keys are not captured.")
                                    .size(11.0)
                                    .color(MUTED),
                            );
                            ui.add_space(4.0);
                            let specials = hotkeys::default_specials();
                            for (name, label) in specials {
                                ui.horizontal(|ui| {
                                    ui.add_sized([190.0, 20.0], egui::Label::new(label));
                                    let current = st.special_hotkeys.get(name).copied().flatten();
                                    let text = current
                                        .map(|h| h.display())
                                        .unwrap_or_else(|| "not set".to_string());
                                    ui.label(
                                        RichText::new(text)
                                            .color(if current.is_some() { ACCENT2 } else { MUTED }),
                                    );
                                    if ui.small_button("Set").clicked() {
                                        self.hotkey_capture = Some(HotkeyCapture {
                                            sound: None,
                                            special: Some(name.to_string()),
                                            label: label.to_string(),
                                        });
                                    }
                                    if current.is_some() && ui.small_button("Clear").clicked() {
                                        st.special_hotkeys.insert(name.to_string(), None);
                                    }
                                });
                            }
                        });
                    egui::CollapsingHeader::new("Library").show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("Import .spl").clicked() {
                                self.import_spl();
                            }
                            if ui.button("Export .spl").clicked() {
                                self.export_spl();
                            }
                            if ui.button("Open data folder").clicked() {
                                let _ = std::process::Command::new("explorer")
                                    .arg(util::data_dir())
                                    .spawn();
                            }
                        });
                        ui.add(
                            egui::Slider::new(&mut st.normalization_db, -20.0..=0.0)
                                .text("Normalization target (dB)")
                                .fixed_decimals(1),
                        );
                        ui.checkbox(&mut st.auto_normalize, "Apply normalization gain to playback");
                        ui.add(
                            egui::Slider::new(&mut st.record_seconds_limit, 10..=900)
                                .text("Recording limit (seconds)"),
                        );
                        ui.checkbox(&mut st.hotbar_enabled, "Show hotbar");
                    });
                    egui::CollapsingHeader::new("Remote control API").show(ui, |ui| {
                        ui.label(RichText::new(api_text).color(MUTED));
                        ui.label(
                            RichText::new(
                                "Named pipe: \\\\.\\pipe\\sp_remote_control — compatible with \
                                 Soundpad Remote Control 1.1.2 clients (Stream Deck plugins, \
                                 soundpad.js, etc.). Close Soundpad while OpenSoundpad is running.",
                            )
                            .size(11.0)
                            .color(MUTED),
                        );
                    });
                    egui::CollapsingHeader::new("Web import").show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "Websites add sounds with one click via soundpad:// links \
                                 (Soundpad 4.0 protocol). Downloads are saved to the recordings \
                                 folder and added by the “Download sounds” button.",
                            )
                            .size(11.0)
                            .color(MUTED),
                        );
                        if ui
                            .checkbox(
                                &mut st.web_import_enabled,
                                "Register soundpad:// handler",
                            )
                            .changed()
                            && st.web_import_enabled
                        {
                            webimport::register_protocol();
                        }
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(RichText::new("FFmpeg: ").color(MUTED));
                    ui.label(
                        RichText::new(match media::ffmpeg_path() {
                            Some(_) => "found — video and exotic formats enabled",
                            None => "not found — MP3/WAV/FLAC/OGG still work",
                        })
                        .color(if media::ffmpeg_path().is_some() { GREEN } else { AMBER })
                        .size(11.0),
                    );
                });
            });
        if !open {
            self.settings_open = false;
        }
        {
            let mut s = self.shared.lock().unwrap();
            s.settings = st;
            s.sync_settings();
        }
    }

    fn window_rename_sound(&mut self, ctx: &egui::Context) {
        let Some((id, mut text)) = self.rename_sound.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Rename sound")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let resp = ui.add_sized([360.0, 26.0], egui::TextEdit::singleline(&mut text));
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    save = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let mut s = self.shared.lock().unwrap();
            if let Some(sound) = s.lib.sound_mut(id) {
                sound.title = text;
            }
            s.dirty = true;
        } else if open && !cancel {
            self.rename_sound = Some((id, text));
        }
    }

    fn window_rename_category(&mut self, ctx: &egui::Context) {
        let Some((id, mut text)) = self.rename_cat.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("Rename category")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.add_sized([320.0, 26.0], egui::TextEdit::singleline(&mut text));
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let mut s = self.shared.lock().unwrap();
            if let Some(cat) = s.lib.categories.iter_mut().find(|c| c.id == id) {
                if !text.trim().is_empty() {
                    cat.name = text;
                }
            }
            s.dirty = true;
        } else if open && !cancel {
            self.rename_cat = Some((id, text));
        }
    }

    fn window_new_category(&mut self, ctx: &egui::Context) {
        let Some((parent, mut text)) = self.new_cat.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("New category")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("Category name");
                ui.add_sized([320.0, 26.0], egui::TextEdit::singleline(&mut text));
                ui.horizontal(|ui| {
                    if ui.button("Create").clicked() && !text.trim().is_empty() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let mut s = self.shared.lock().unwrap();
            let id = s.lib.add_category(&text, parent);
            s.selected_category = Some(id);
            s.dirty = true;
        } else if open && !cancel {
            self.new_cat = Some((parent, text));
        }
    }

    fn window_hotkey_capture(&mut self, ctx: &egui::Context) {
        let Some(capture) = &self.hotkey_capture else {
            return;
        };
        let label = capture.label.clone();
        let mut open = true;
        egui::Window::new("Set hotkey")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&label).strong());
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Press a key combination now")
                        .size(16.0)
                        .color(ACCENT2),
                );
                ui.label(
                    RichText::new("Esc = cancel · Delete/Backspace = remove")
                        .size(11.0)
                        .color(MUTED),
                );
            });
        if !open {
            self.close_capture();
        }
    }

    fn window_tts(&mut self, ctx: &egui::Context) {
        if !self.tts_open {
            return;
        }
        let mut open = true;
        let mut generate = false;
        egui::Window::new("Text to speech")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("Text to speak into the microphone:");
                ui.add_sized(
                    [400.0, 90.0],
                    egui::TextEdit::multiline(&mut self.tts_text).hint_text("Type something…"),
                );
                ui.horizontal(|ui| {
                    if ui.button("Generate & play").clicked()
                        && !self.tts_text.trim().is_empty()
                    {
                        generate = true;
                    }
                    ui.label(
                        RichText::new("Uses Windows speech synthesis")
                            .size(11.0)
                            .color(MUTED),
                    );
                });
            });
        if generate {
            let text = self.tts_text.trim().to_string();
            let path = util::recordings_dir().join(format!(
                "TTS {}.wav",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            ));
            let shared = self.shared.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let result = media::text_to_speech_wav(&text, &path)
                    .and_then(|_| {
                        let info = media::probe(&path);
                        let mut s = shared.lock().unwrap();
                        let id = s.lib.add_sound(
                            path.to_string_lossy().to_string(),
                            format!("TTS: {}", truncate(&text, 32)),
                            String::new(),
                            info.duration_ms,
                        );
                        s.selected_sound = Some(id);
                        s.dirty = true;
                        drop(s);
                        audio::play_sound(&shared, id, Some((false, true)));
                        Ok("TTS generated".to_string())
                    });
                let _ = tx.send(result);
            });
            self.job = Some(rx);
            self.toast("Generating speech…");
        }
        if !open {
            self.tts_open = false;
        }
    }

    fn window_export(&mut self, ctx: &egui::Context) {
        if !self.export_open {
            return;
        }
        let mut open = true;
        let mut start = false;
        egui::Window::new("Export all sounds as one file")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("Every readable sound in the library is joined in list order:");
                ui.add_space(4.0);
                egui::ComboBox::from_id_salt("export_format")
                    .selected_text(self.export_format.label())
                    .show_ui(ui, |ui| {
                        for format in [
                            ExportFormat::Opus,
                            ExportFormat::Mp3,
                            ExportFormat::M4a,
                            ExportFormat::Wav,
                        ] {
                            ui.selectable_value(&mut self.export_format, format, format.label());
                        }
                    });
                ui.checkbox(&mut self.export_normalize, "Normalize loudness (recommended)");
                ui.label(
                    RichText::new(
                        "Opus at 64 kbps is usually 8–12× smaller than the source files \
                         with no audible loss for voice chat.",
                    )
                    .size(11.0)
                    .color(MUTED),
                );
                ui.add_space(6.0);
                if self.export_job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Encoding…");
                    });
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Choose file & export").color(Color32::WHITE))
                            .fill(ACCENT)
                            .rounding(Rounding::same(8.0)),
                    )
                    .clicked()
                {
                    start = true;
                }
            });
        if start {
            let ext = self.export_format.extension();
            let file = rfd::FileDialog::new()
                .add_filter("Audio", &[ext])
                .set_file_name(format!("OpenSoundpad mix.{ext}"))
                .save_file();
            if let Some(path) = file {
                let shared = self.shared.clone();
                let format = self.export_format;
                let normalize = self.export_normalize;
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(export::export_single(&shared, &path, format, normalize));
                });
                self.export_job = Some(rx);
            }
        }
        if !open {
            self.export_open = false;
        }
    }

    fn window_trim(&mut self, ctx: &egui::Context) {
        let Some(mut trim) = self.trim.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        egui::Window::new("Trim sound")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&trim.title).strong());
                let max = trim.duration_ms as f32;
                ui.add(
                    egui::Slider::new(&mut trim.start_ms, 0.0..=max)
                        .text("Start (ms)")
                        .fixed_decimals(0),
                );
                ui.add(
                    egui::Slider::new(&mut trim.end_ms, 0.0..=max)
                        .text("End (ms)")
                        .fixed_decimals(0),
                );
                if trim.end_ms < trim.start_ms {
                    trim.end_ms = trim.start_ms;
                }
                ui.label(
                    RichText::new(format!(
                        "New length: {}",
                        format_duration((trim.end_ms - trim.start_ms) as u64)
                    ))
                    .color(ACCENT2),
                );
                if ui.button("Save trimmed copy…").clicked() {
                    save = true;
                }
            });
        if save {
            let sound = self
                .shared
                .lock()
                .unwrap()
                .lib
                .sound(trim.id)
                .cloned();
            if let Some(sound) = sound {
                let src = PathBuf::from(&sound.url);
                let ext = src
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_else(|| "mp3".into());
                let file = rfd::FileDialog::new()
                    .add_filter("Audio", &[ext.as_str()])
                    .set_file_name(format!(
                        "{} (trimmed).{ext}",
                        util::sanitize_file_name(&sound.title)
                    ))
                    .save_file();
                if let Some(dst) = file {
                    let shared = self.shared.clone();
                    let start = trim.start_ms as f64 / 1000.0;
                    let end = trim.end_ms as f64 / 1000.0;
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let result = media::trim_file(&src, &dst, start, end).map(|_| {
                            let info = media::probe(&dst);
                            let mut s = shared.lock().unwrap();
                            let id = s.lib.add_sound(
                                dst.to_string_lossy().to_string(),
                                format!("{} (trimmed)", info.title),
                                info.artist,
                                info.duration_ms,
                            );
                            s.selected_sound = Some(id);
                            s.dirty = true;
                            format!("Trimmed: {}", dst.display())
                        });
                        let _ = tx.send(result);
                    });
                    self.job = Some(rx);
                }
            }
        } else if open {
            self.trim = Some(trim);
        }
    }

    fn window_hotkey_overview(&mut self, ctx: &egui::Context) {
        if !self.hotkey_overview_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Hotkey overview")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let s = self.shared.lock().unwrap();
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    for sound in &s.lib.sounds {
                        if let Some(hk) = sound.hotkey {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [120.0, 18.0],
                                    egui::Label::new(RichText::new(hk.display()).color(ACCENT2)),
                                );
                                ui.label(&sound.title);
                            });
                        }
                    }
                    ui.separator();
                    for (name, label) in hotkeys::default_specials() {
                        if let Some(hk) = s.settings.special_hotkeys.get(name).copied().flatten() {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [120.0, 18.0],
                                    egui::Label::new(RichText::new(hk.display()).color(ACCENT2)),
                                );
                                ui.label(label);
                            });
                        }
                    }
                });
            });
        if !open {
            self.hotkey_overview_open = false;
        }
    }

    fn window_about(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut open = true;
        egui::Window::new("About OpenSoundpad")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new("OpenSoundpad").size(22.0).strong());
                ui.label(
                    RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.label(
                    "Open-source Soundpad alternative written in Rust: global hotkeys, \
                     microphone passthrough, categories, hotbar, recording, TTS, \
                     Soundpad *.spl compatibility and the Soundpad Remote Control API.",
                );
                ui.add_space(8.0);
                ui.hyperlink_to(
                    "github.com/w1zzyakik/OpenSoundpad",
                    "https://github.com/w1zzyakik/OpenSoundpad",
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Not affiliated with Leppsoft. Soundpad is a trademark of its owner.",
                    )
                    .size(10.0)
                    .color(MUTED),
                );
            });
        if !open {
            self.about_open = false;
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((message, _)) = &self.toast else {
            return;
        };
        let message = message.clone();
        egui::Area::new(egui::Id::new("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -185.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(Color32::from_rgb(0x20, 0x25, 0x33))
                    .stroke(Stroke::new(1.0_f32, ACCENT_DIM))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(14.0, 9.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(message).color(TEXT));
                    });
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        self.draw_top(ctx);
        self.draw_sidebar(ctx);
        self.draw_hotbar(ctx);
        self.draw_transport(ctx);
        self.draw_center(ctx);
        self.windows(ctx);
        self.draw_toast(ctx);
    }
}

struct RowWidths {
    title: f32,
    hotkey: f32,
    duration: f32,
    plays: f32,
    volume: f32,
}

impl RowWidths {
    fn new(total: f32) -> Self {
        let hotkey = 104.0;
        let duration = 62.0;
        let plays = 48.0;
        let volume = 52.0;
        let fixed = 26.0 + hotkey + duration + plays + volume + 34.0 + 28.0;
        Self {
            title: (total - fixed).max(150.0),
            hotkey,
            duration,
            plays,
            volume,
        }
    }
}

fn chip(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(20.0))
        .inner_margin(Margin::symmetric(7.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.0).color(fg).monospace());
        });
}

fn accent_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(ACCENT)
            .rounding(Rounding::same(8.0)),
    )
}

fn category_row_resp(
    ui: &mut egui::Ui,
    name: &str,
    count: usize,
    depth: usize,
    selected: bool,
) -> egui::Response {
    let text = format!("{}{}   {}", "    ".repeat(depth), name, count);
    let fill = if selected { CARD_SEL } else { Color32::TRANSPARENT };
    let color = if selected { TEXT } else { MUTED };
    ui.add_sized(
        [ui.available_width(), 30.0],
        egui::Button::new(RichText::new(text).color(color))
            .fill(fill)
            .rounding(Rounding::same(8.0)),
    )
}

fn category_row(
    ui: &mut egui::Ui,
    name: &str,
    count: usize,
    depth: usize,
    selected: bool,
) -> bool {
    category_row_resp(ui, name, count, depth, selected).clicked()
}

fn category_tree(categories: &[Category]) -> Vec<(Category, usize)> {
    let mut out = Vec::new();
    fn walk(categories: &[Category], parent: Option<u64>, depth: usize, out: &mut Vec<(Category, usize)>) {
        for cat in categories.iter().filter(|c| c.parent == parent) {
            out.push((cat.clone(), depth));
            walk(categories, Some(cat.id), depth + 1, out);
        }
    }
    walk(categories, None, 0, &mut out);
    out
}

fn sound_menu(ui: &mut egui::Ui, action: &mut Option<SoundAction>, sound: &crate::model::Sound) {
    if ui.button("Play on speakers + mic").clicked() {
        *action = Some(SoundAction::Play(true, true));
        ui.close_menu();
    }
    if ui.button("Play on microphone only").clicked() {
        *action = Some(SoundAction::Play(false, true));
        ui.close_menu();
    }
    if ui.button("Play on speakers only").clicked() {
        *action = Some(SoundAction::Play(true, false));
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Rename").clicked() {
        *action = Some(SoundAction::Rename);
        ui.close_menu();
    }
    if ui.button("Set hotkey").clicked() {
        *action = Some(SoundAction::SetHotkey);
        ui.close_menu();
    }
    if ui
        .button(if sound.looped { "Stop looping" } else { "Loop" })
        .clicked()
    {
        *action = Some(SoundAction::ToggleLoop);
        ui.close_menu();
    }
    ui.menu_button("Play mode", |ui| {
        for mode in [PlayMode::Default, PlayMode::Speakers, PlayMode::Microphone] {
            if ui
                .selectable_label(sound.play_mode == mode, mode.label())
                .clicked()
            {
                *action = Some(SoundAction::SetMode(mode));
                ui.close_menu();
            }
        }
    });
    ui.separator();
    if ui.button("Normalize volume").clicked() {
        *action = Some(SoundAction::Normalize);
        ui.close_menu();
    }
    if ui.button("Trim…").clicked() {
        *action = Some(SoundAction::Trim);
        ui.close_menu();
    }
    if ui.button("Duplicate").clicked() {
        *action = Some(SoundAction::Duplicate);
        ui.close_menu();
    }
    if ui.button("Show in Explorer").clicked() {
        *action = Some(SoundAction::Reveal);
        ui.close_menu();
    }
    ui.separator();
    if ui.button(RichText::new("Remove").color(RED)).clicked() {
        *action = Some(SoundAction::Remove);
        ui.close_menu();
    }
}

fn meter(ui: &mut egui::Ui, level: f32, width: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 8.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(4.0), Color32::from_rgb(0x0a, 0x0c, 0x11));
    let filled = Rect::from_min_size(
        rect.min,
        Vec2::new(rect.width() * level.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(filled, Rounding::same(4.0), color);
}

fn device_combo(ui: &mut egui::Ui, label: &str, value: &mut Option<String>, options: &[String]) {
    ui.horizontal(|ui| {
        ui.add_sized([140.0, 20.0], egui::Label::new(label));
        let current = value.clone().unwrap_or_else(|| "System default".to_string());
        egui::ComboBox::from_id_salt(format!("combo-{label}"))
            .selected_text(current)
            .width(300.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(value.is_none(), "System default")
                    .clicked()
                {
                    *value = None;
                }
                for device in options {
                    if ui
                        .selectable_label(value.as_deref() == Some(device.as_str()), device)
                        .clicked()
                    {
                        *value = Some(device.clone());
                    }
                }
            });
    });
}

fn media_filter() -> Vec<&'static str> {
    media::EXTENSIONS.to_vec()
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn pseudo_random() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize
}

fn egui_mods(mods: egui::Modifiers) -> u8 {
    let mut out = 0u8;
    if mods.ctrl {
        out |= MOD_CTRL;
    }
    if mods.shift {
        out |= MOD_SHIFT;
    }
    if mods.alt {
        out |= MOD_ALT;
    }
    out
}

fn egui_key_to_vk(key: egui::Key) -> Option<u32> {
    use egui::Key::*;
    Some(match key {
        ArrowDown => 0x28,
        ArrowLeft => 0x25,
        ArrowRight => 0x27,
        ArrowUp => 0x26,
        Escape => 0x1B,
        Tab => 0x09,
        Backspace => 0x08,
        Enter => 0x0D,
        Space => 0x20,
        Insert => 0x2D,
        Delete => 0x2E,
        Home => 0x24,
        End => 0x23,
        PageUp => 0x21,
        PageDown => 0x22,
        Minus => 0xBD,
        Plus | Equals => 0xBB,
        Semicolon => 0xBA,
        Quote => 0xDE,
        Comma => 0xBC,
        Period => 0xBE,
        Slash => 0xBF,
        Backslash => 0xDC,
        OpenBracket => 0xDB,
        CloseBracket => 0xDD,
        Backtick => 0xC0,
        A => 0x41,
        B => 0x42,
        C => 0x43,
        D => 0x44,
        E => 0x45,
        F => 0x46,
        G => 0x47,
        H => 0x48,
        I => 0x49,
        J => 0x4A,
        K => 0x4B,
        L => 0x4C,
        M => 0x4D,
        N => 0x4E,
        O => 0x4F,
        P => 0x50,
        Q => 0x51,
        R => 0x52,
        S => 0x53,
        T => 0x54,
        U => 0x55,
        V => 0x56,
        W => 0x57,
        X => 0x58,
        Y => 0x59,
        Z => 0x5A,
        Num0 => 0x30,
        Num1 => 0x31,
        Num2 => 0x32,
        Num3 => 0x33,
        Num4 => 0x34,
        Num5 => 0x35,
        Num6 => 0x36,
        Num7 => 0x37,
        Num8 => 0x38,
        Num9 => 0x39,
        F1 => 0x70,
        F2 => 0x71,
        F3 => 0x72,
        F4 => 0x73,
        F5 => 0x74,
        F6 => 0x75,
        F7 => 0x76,
        F8 => 0x77,
        F9 => 0x78,
        F10 => 0x79,
        F11 => 0x7A,
        F12 => 0x7B,
        F13 => 0x7C,
        F14 => 0x7D,
        F15 => 0x7E,
        F16 => 0x7F,
        F17 => 0x80,
        F18 => 0x81,
        F19 => 0x82,
        F20 => 0x83,
        _ => return None,
    })
}

#[allow(dead_code)]
fn _unused(_: &Library, _: &Settings, _: &Path) {}
