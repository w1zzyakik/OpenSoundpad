//! Global hotkeys via polling `GetAsyncKeyState` — supports chords and key-up
//! semantics without a low-level hook or admin rights.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::audio;
use crate::model::{
    Hotkey, Library, Settings, VK_ALT, VK_CTRL, VK_SHIFT, VK_WIN, MOD_ALT, MOD_CTRL, MOD_SHIFT,
    MOD_WIN,
};

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

#[cfg(not(windows))]
unsafe fn GetAsyncKeyState(_vkey: i32) -> i16 {
    0
}

pub struct Hotkeys {
    pub suspended: Arc<AtomicBool>,
}

pub fn spawn(shared: Arc<Mutex<crate::audio::Shared>>) -> Hotkeys {
    let suspended = Arc::new(AtomicBool::new(false));
    let flag = suspended.clone();
    std::thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || poll_loop(shared, flag))
        .ok();
    Hotkeys { suspended }
}

fn modifiers_down() -> u8 {
    let mut mods = 0u8;
    unsafe {
        if GetAsyncKeyState(VK_CTRL as i32) as u16 & 0x8000 != 0 {
            mods |= MOD_CTRL;
        }
        if GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0 {
            mods |= MOD_SHIFT;
        }
        if GetAsyncKeyState(VK_ALT as i32) as u16 & 0x8000 != 0 {
            mods |= MOD_ALT;
        }
        if GetAsyncKeyState(VK_WIN as i32) as u16 & 0x8000 != 0 {
            mods |= MOD_WIN;
        }
    }
    mods
}

fn poll_loop(shared: Arc<Mutex<crate::audio::Shared>>, suspended: Arc<AtomicBool>) {
    let mut previous = [false; 256];

    loop {
        std::thread::sleep(Duration::from_millis(12));

        if suspended.load(Ordering::Relaxed) {
            // Keep the state fresh so releasing during capture doesn't fire later.
            for vk in 8..256usize {
                let down = unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 };
                previous[vk] = down;
            }
            continue;
        }

        let mods = modifiers_down();
        let (hotkeys_enabled, sound_hotkeys, specials, index_mod, library) = {
            let Ok(s) = shared.lock() else { continue };
            let settings = &s.settings;
            let mut map: Vec<(Hotkey, u64)> = Vec::new();
            for sound in &s.lib.sounds {
                if let Some(hk) = sound.hotkey {
                    map.push((hk, sound.id));
                }
            }
            (
                settings.hotkeys_enabled,
                map,
                settings.special_hotkeys.clone(),
                settings.index_hotkey_modifier,
                s.lib.clone(),
            )
        };

        for vk in 8..256usize {
            let down = unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 };
            let was = previous[vk];
            previous[vk] = down;
            if !down || was {
                continue;
            }
            let pressed = Hotkey::new(mods, vk as u32);

            // Toggle hotkeys works even when hotkeys are disabled.
            if specials
                .get("hotkeys_toggle")
                .and_then(|h| *h)
                .map(|h| h == pressed)
                .unwrap_or(false)
            {
                if let Ok(mut s) = shared.lock() {
                    s.settings.hotkeys_enabled = !s.settings.hotkeys_enabled;
                }
                continue;
            }
            if !hotkeys_enabled {
                continue;
            }

            let mut handled = false;
            for (name, hk) in &specials {
                if let Some(hk) = hk {
                    if *hk == pressed {
                        special_action(&shared, name, &library);
                        handled = true;
                        break;
                    }
                }
            }
            if handled {
                continue;
            }

            if let Some((_, id)) = sound_hotkeys.iter().find(|(hk, _)| *hk == pressed) {
                audio::play_sound(&shared, *id, None);
                continue;
            }

            // Index hotkeys: Ctrl+1..9 play the nth sound, Ctrl+0 the 10th.
            if mods == index_mod {
                let n = match vk as u32 {
                    0x31..=0x39 => Some(vk - 0x31),
                    0x30 => Some(9),
                    _ => None,
                };
                if let Some(n) = n {
                    if let Some(sound) = library.sounds.get(n) {
                        audio::play_sound(&shared, sound.id, None);
                    }
                }
            }
        }
    }
}

fn special_action(shared: &Arc<Mutex<crate::audio::Shared>>, name: &str, library: &Library) {
    match name {
        "stop" => audio::stop_all(shared),
        "pause" => audio::toggle_pause(shared),
        "mute" => {
            if let Ok(mut s) = shared.lock() {
                s.settings.muted = !s.settings.muted;
                s.sync_settings();
            }
        }
        "record" => toggle_recording(shared),
        "volume_up" => adjust_volume(shared, 5),
        "volume_down" => adjust_volume(shared, -5),
        "next" => {
            let (current, ids) = {
                let Ok(s) = shared.lock() else { return };
                (
                    s.mixer.lock().ok().and_then(|m| m.current),
                    s.lib.sounds.iter().map(|x| x.id).collect::<Vec<_>>(),
                )
            };
            if let Some(cur) = current {
                if let Some(i) = ids.iter().position(|id| *id == cur) {
                    if let Some(next) = ids.get(i + 1) {
                        audio::play_sound(shared, *next, None);
                    }
                }
            } else if let Some(first) = ids.first() {
                audio::play_sound(shared, *first, None);
            }
        }
        "prev" => {
            let (current, ids) = {
                let Ok(s) = shared.lock() else { return };
                (
                    s.mixer.lock().ok().and_then(|m| m.current),
                    s.lib.sounds.iter().map(|x| x.id).collect::<Vec<_>>(),
                )
            };
            if let Some(cur) = current {
                if let Some(i) = ids.iter().position(|id| *id == cur) {
                    if i > 0 {
                        audio::play_sound(shared, ids[i - 1], None);
                    }
                }
            } else if let Some(last) = ids.last() {
                audio::play_sound(shared, *last, None);
            }
        }
        "random" => {
            let ids: Vec<u64> = library.sounds.iter().map(|s| s.id).collect();
            if !ids.is_empty() {
                let idx = pseudo_random() % ids.len();
                audio::play_sound(shared, ids[idx], None);
            }
        }
        "play_again" => {
            if let Some((id, _, _)) = audio::playback_info(shared) {
                audio::seek_ms(shared, 0);
                audio::play_sound(shared, id, None);
            }
        }
        "search" => {}
        _ => {}
    }
}

fn adjust_volume(shared: &Arc<Mutex<crate::audio::Shared>>, delta: i32) {
    if let Ok(mut s) = shared.lock() {
        s.settings.volume = (s.settings.volume + delta).clamp(0, 100);
        s.sync_settings();
    }
}

fn pseudo_random() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize
}

pub fn toggle_recording(shared: &Arc<Mutex<crate::audio::Shared>>) {
    if audio::is_recording(shared) {
        if let Some(samples) = audio::stop_recording(shared) {
            crate::recording::save_recording(shared, samples);
        }
    } else {
        audio::start_recording(shared);
    }
}

pub fn default_specials() -> Vec<(&'static str, &'static str)> {
    vec![
        ("stop", "Stop all playback"),
        ("pause", "Pause / resume"),
        ("next", "Next sound"),
        ("prev", "Previous sound"),
        ("random", "Random sound"),
        ("mute", "Mute speakers"),
        ("volume_up", "Volume up"),
        ("volume_down", "Volume down"),
        ("record", "Record microphone"),
        ("play_again", "Play current again"),
        ("hotkeys_toggle", "Toggle hotkeys"),
    ]
}

#[allow(dead_code)]
fn _settings(_: &Settings) {}
