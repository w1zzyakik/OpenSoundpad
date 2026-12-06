//! Soundpad-compatible remote control named pipe (`\\.\pipe\sp_remote_control`).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::audio::{self, Shared};
use crate::model::PlayMode;
use crate::util;

type Handle = *mut std::ffi::c_void;

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
const PIPE_WAIT: u32 = 0x0000_0000;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const ERROR_PIPE_CONNECTED: u32 = 535;

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer_size: u32,
        in_buffer_size: u32,
        default_timeout: u32,
        security: *mut std::ffi::c_void,
    ) -> Handle;
    fn ConnectNamedPipe(pipe: Handle, overlapped: *mut std::ffi::c_void) -> i32;
    fn DisconnectNamedPipe(pipe: Handle) -> i32;
    fn ReadFile(
        file: Handle,
        buffer: *mut u8,
        to_read: u32,
        read: *mut u32,
        overlapped: *mut std::ffi::c_void,
    ) -> i32;
    fn WriteFile(
        file: Handle,
        buffer: *const u8,
        to_write: u32,
        written: *mut u32,
        overlapped: *mut std::ffi::c_void,
    ) -> i32;
    fn FlushFileBuffers(file: Handle) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

pub fn spawn(shared: Arc<Mutex<Shared>>) -> Arc<Mutex<Option<String>>> {
    let status = Arc::new(Mutex::new(None));
    let state = status.clone();
    std::thread::Builder::new()
        .name("soundpad-api".into())
        .spawn(move || server_loop(shared, state))
        .ok();
    status
}

fn server_loop(shared: Arc<Mutex<Shared>>, status: Arc<Mutex<Option<String>>>) {
    let name = wide(r"\\.\pipe\sp_remote_control");
    loop {
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                16,
                64 * 1024,
                64 * 1024,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            if let Ok(mut s) = status.lock() {
                *s = Some(
                    "Pipe busy (is Soundpad running?) — retrying every 2 s".to_string(),
                );
            }
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        if let Ok(mut s) = status.lock() {
            *s = Some("Listening for remote control clients".to_string());
        }
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if connected == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
            unsafe {
                CloseHandle(handle);
            }
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }

        // Serve each client on its own thread so several apps can talk at once.
        let client_shared = shared.clone();
        let client_handle = handle as usize;
        std::thread::Builder::new()
            .name("soundpad-api-client".into())
            .spawn(move || serve_client(client_shared, client_handle as Handle))
            .ok();
    }
}

fn serve_client(shared: Arc<Mutex<Shared>>, handle: Handle) {
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        pending.extend_from_slice(&chunk[..read as usize]);
        while let Some(end) = command_end(&pending) {
            let request = String::from_utf8_lossy(&pending[..end]).trim().to_string();
            pending.drain(..end);
            let response = handle_request(&shared, &request);
            let bytes = response.as_bytes();
            let mut written = 0u32;
            unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                );
                FlushFileBuffers(handle);
            }
        }
    }
    unsafe {
        FlushFileBuffers(handle);
        DisconnectNamedPipe(handle);
        CloseHandle(handle);
    }
}

/// Find the end of the first `Name(...)` request, respecting quoted strings.
fn command_end(buf: &[u8]) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut started = false;
    for (i, &b) in buf.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b'(' if !in_quote => {
                depth += 1;
                started = true;
            }
            b')' if !in_quote && started => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in input.chars() {
        match c {
            '"' => in_quote = !in_quote,
            ',' if !in_quote => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur.trim().to_string());
    }
    out.retain(|s| !s.is_empty());
    out
}

fn ok() -> String {
    "R-200".to_string()
}

fn err(code: &str, message: &str) -> String {
    if message.is_empty() {
        format!("R-{code}")
    } else {
        format!("R-{code}: {message}")
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn duration_mmss(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

fn sound_xml(sound: &crate::model::Sound, index: usize) -> String {
    format!(
        "<Sound index=\"{}\" url=\"{}\" artist=\"{}\" title=\"{}\" duration=\"{}\" addedOn=\"{}\" lastPlayedOn=\"{}\" playCount=\"{}\" tag=\"\"/>",
        index,
        xml_escape(&sound.url),
        xml_escape(&sound.artist),
        xml_escape(&sound.title),
        duration_mmss(sound.duration_ms),
        xml_escape(&sound.added_on),
        xml_escape(&sound.last_played_on),
        sound.play_count
    )
}

/// Flat category list: index 0 is the hidden "All sounds" category, then the
/// user's categories in pre-order.
fn flat_categories(lib: &crate::model::Library) -> Vec<Option<u64>> {
    let mut out = vec![None];
    fn walk(lib: &crate::model::Library, parent: Option<u64>, out: &mut Vec<Option<u64>>) {
        for cat in lib.categories.iter().filter(|c| c.parent == parent) {
            out.push(Some(cat.id));
            walk(lib, Some(cat.id), out);
        }
    }
    walk(lib, None, &mut out);
    out
}

fn category_sound_ids(lib: &crate::model::Library, cat: Option<u64>) -> Vec<u64> {
    match cat {
        None => lib.sounds.iter().map(|s| s.id).collect(),
        Some(id) => lib
            .category(id)
            .map(|c| c.sounds.clone())
            .unwrap_or_default(),
    }
}

fn category_xml(
    lib: &crate::model::Library,
    cat: Option<u64>,
    index: usize,
    with_sounds: bool,
) -> String {
    let (name, icon, hidden, typ) = match cat {
        None => ("All sounds", "", true, Some(1)),
        Some(id) => match lib.category(id) {
            Some(c) => (c.name.as_str(), c.icon.as_str(), c.hidden, None),
            None => return String::new(),
        },
    };
    let mut attrs = format!(
        "index=\"{}\" name=\"{}\" icon=\"{}\"",
        index,
        xml_escape(name),
        xml_escape(icon)
    );
    if hidden {
        attrs.push_str(" hidden=\"true\"");
    }
    if let Some(t) = typ {
        attrs.push_str(&format!(" type=\"{t}\""));
    }
    let mut xml = format!("<Category {attrs}>");
    if with_sounds {
        for sid in category_sound_ids(lib, cat) {
            if let Some(sound) = lib.sound(sid) {
                if let Some(pos) = lib.sounds.iter().position(|s| s.id == sid) {
                    xml.push_str(&sound_xml(sound, pos + 1));
                }
            }
        }
    }
    if let Some(cat_id) = cat {
        for child in lib.categories.iter().filter(|c| c.parent == Some(cat_id)) {
            if let Some(child_index) =
                flat_categories(lib).iter().position(|c| c == &Some(child.id))
            {
                xml.push_str(&category_xml(
                    lib,
                    Some(child.id),
                    child_index + 1,
                    with_sounds,
                ));
            }
        }
    }
    xml.push_str("</Category>");
    xml
}

fn soundlist_xml(lib: &crate::model::Library, from: Option<usize>, to: Option<usize>) -> String {
    let mut xml = String::from("<Soundlist>");
    // Soundpad's remote control indices are one-based.
    let start = from.map(|v| v.saturating_sub(1)).unwrap_or(0);
    let end = to
        .unwrap_or(lib.sounds.len())
        .min(lib.sounds.len());
    for i in start..end {
        if let Some(sound) = lib.sounds.get(i) {
            xml.push_str(&sound_xml(sound, i + 1));
        }
    }
    xml.push_str("</Soundlist>");
    xml
}

fn save_library(lib: &crate::model::Library) {
    let _ = util::save_json(&util::library_path(), lib);
}

fn selected_sound_id(shared: &Arc<Mutex<Shared>>) -> Option<u64> {
    let s = shared.lock().ok()?;
    s.selected_sound.or_else(|| {
        s.lib
            .sounds_in(s.selected_category)
            .first()
            .map(|snd| snd.id)
    })
}

fn play_index(shared: &Arc<Mutex<Shared>>, index: usize, lines: Option<(bool, bool)>) -> String {
    // One-based index as used by the Soundpad remote control API.
    let Some(index) = index.checked_sub(1) else {
        return err("409", "sound not found");
    };
    let id = {
        let Ok(s) = shared.lock() else {
            return err("500", "internal error");
        };
        s.lib.sounds.get(index).map(|s| s.id)
    };
    match id {
        Some(id) => {
            audio::play_sound(shared, id, lines);
            ok()
        }
        None => err("409", "sound not found"),
    }
}

fn require_path(url: &str) -> Result<&str, String> {
    if url.trim().is_empty() {
        return Err(err("400", "missing file path"));
    }
    if !std::path::Path::new(url).exists() {
        return Err(err("500", "File does not exist."));
    }
    Ok(url)
}

fn parse_bool(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "1")
}

pub fn handle_request(shared: &Arc<Mutex<Shared>>, request: &str) -> String {
    let Some(open) = request.find('(') else {
        return err("404", "Command not found.");
    };
    let Some(close) = request.rfind(')') else {
        return err("404", "Command not found.");
    };
    let name = request[..open].trim();
    let args = parse_args(&request[open + 1..close]);

    match name {
        "IsAlive" => ok(),
        "GetVersion" => "4.0.0".to_string(),
        "GetRemoteControlVersion" => "1.1.2".to_string(),
        "IsTrial" => "0".to_string(),
        "GetTitleText" => "OpenSoundpad".to_string(),
        "GetStatusBarText" => {
            let s = shared.lock().unwrap();
            format!("{} sounds", s.lib.sounds.len())
        }
        "GetVolume" => shared.lock().unwrap().settings.volume.to_string(),
        "IsMuted" => {
            let s = shared.lock().unwrap();
            if s.settings.muted || s.settings.volume == 0 {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        "SetVolume" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let vol: i32 = args[0].parse().unwrap_or(-1);
            if !(0..=100).contains(&vol) {
                return err("400", "Volume must be between 0 and 100.");
            }
            let mut s = shared.lock().unwrap();
            s.settings.volume = vol;
            s.sync_settings();
            ok()
        }
        "DoToggleMute" => {
            let mut s = shared.lock().unwrap();
            s.settings.muted = !s.settings.muted;
            s.sync_settings();
            ok()
        }
        "GetSoundFileCount" => shared.lock().unwrap().lib.sounds.len().to_string(),
        "GetPlaybackPositionInMs" => audio::playback_info(shared)
            .map(|(_, pos, _)| pos)
            .unwrap_or(0)
            .to_string(),
        "GetPlaybackDurationInMs" => audio::playback_info(shared)
            .map(|(_, _, dur)| dur)
            .unwrap_or(0)
            .to_string(),
        "GetPlayStatus" => audio::play_status(shared).to_string(),
        "GetSoundlist" => {
            let from = args.first().and_then(|v| v.parse::<usize>().ok());
            let to = args.get(1).and_then(|v| v.parse::<usize>().ok());
            soundlist_xml(&shared.lock().unwrap().lib, from, to)
        }
        "GetCategories" => {
            let with_sounds = args.first().map(|v| parse_bool(v)).unwrap_or(false);
            let lib = shared.lock().unwrap().lib.clone();
            let flat = flat_categories(&lib);
            let mut xml = String::from("<Categories>");
            for (i, cat) in flat.iter().enumerate() {
                xml.push_str(&category_xml(&lib, *cat, i + 1, with_sounds));
            }
            xml.push_str("</Categories>");
            xml
        }
        "GetCategory" => {
            if args.is_empty() {
                return err("400", "Expects 2 params.");
            }
            let index: usize = args[0].parse().unwrap_or(usize::MAX);
            let with_sounds = args.get(1).map(|v| parse_bool(v)).unwrap_or(false);
            let lib = shared.lock().unwrap().lib.clone();
            let flat = flat_categories(&lib);
            match index.checked_sub(1).and_then(|i| flat.get(i)) {
                Some(cat) => format!(
                    "<Categories>{}</Categories>",
                    category_xml(&lib, *cat, index, with_sounds)
                ),
                None => err("409", "Category not found."),
            }
        }
        "DoPlaySound" => {
            if args.is_empty() {
                return err("400", "Expects 1 or 3 params.");
            }
            let index: usize = args[0].parse().unwrap_or(usize::MAX);
            let lines = if args.len() >= 3 {
                Some((parse_bool(&args[1]), parse_bool(&args[2])))
            } else {
                None
            };
            play_index(shared, index, lines)
        }
        "DoPlaySoundFromCategory" => {
            if args.len() < 2 {
                return err("400", "Expects 2 or 4 params.");
            }
            let cat_index: isize = args[0].parse().unwrap_or(-1);
            let sound_index: usize = args[1].parse().unwrap_or(0).max(1) - 1;
            let lines = if args.len() >= 4 {
                Some((parse_bool(&args[2]), parse_bool(&args[3])))
            } else {
                None
            };
            let (lib, selected) = {
                let s = shared.lock().unwrap();
                (s.lib.clone(), s.selected_category)
            };
            let flat = flat_categories(&lib);
            let cat = if cat_index < 0 {
                selected
            } else {
                flat.get((cat_index - 1) as usize)
                    .copied()
                    .flatten()
            };
            let ids = category_sound_ids(&lib, cat);
            match ids.get(sound_index) {
                Some(id) => {
                    audio::play_sound(shared, *id, lines);
                    ok()
                }
                None => err("409", "sound not found"),
            }
        }
        "DoPlayRandomSound" => {
            let lines = if args.len() >= 2 {
                Some((parse_bool(&args[0]), parse_bool(&args[1])))
            } else {
                None
            };
            let ids: Vec<u64> = shared.lock().unwrap().lib.sounds.iter().map(|s| s.id).collect();
            if ids.is_empty() {
                return err("409", "no sounds");
            }
            let idx = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as usize)
                % ids.len();
            audio::play_sound(shared, ids[idx], lines);
            ok()
        }
        "DoPlayRandomSoundFromCategory" => {
            if args.len() < 3 {
                return err("400", "Expects 3 params.");
            }
            let cat_index: isize = args[0].parse().unwrap_or(-1);
            let lines = Some((parse_bool(&args[1]), parse_bool(&args[2])));
            let (lib, selected) = {
                let s = shared.lock().unwrap();
                (s.lib.clone(), s.selected_category)
            };
            let flat = flat_categories(&lib);
            let cat = if cat_index < 0 {
                selected
            } else {
                flat.get((cat_index - 1) as usize).copied().flatten()
            };
            let ids = category_sound_ids(&lib, cat);
            if ids.is_empty() {
                return err("409", "no sounds");
            }
            let idx = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as usize)
                % ids.len();
            audio::play_sound(shared, ids[idx], lines);
            ok()
        }
        "DoStopSound" => {
            audio::stop_all(shared);
            ok()
        }
        "DoTogglePause" => {
            audio::toggle_pause(shared);
            ok()
        }
        "DoJumpMs" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let delta: i64 = args[0].parse().unwrap_or(0);
            audio::jump_ms(shared, delta);
            ok()
        }
        "DoSeekMs" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let ms: u64 = args[0].parse().unwrap_or(0);
            audio::seek_ms(shared, ms);
            ok()
        }
        "DoPlayNextSound" | "DoPlayPreviousSound" => {
            let forward = name == "DoPlayNextSound";
            let (current, ids, lines) = {
                let s = shared.lock().unwrap();
                let (spk, mic) = match s.mixer.lock().ok().and_then(|m| m.current) {
                    Some(id) => s
                        .lib
                        .sound(id)
                        .map(|snd| snd.play_mode.lines(&s.settings))
                        .unwrap_or((true, true)),
                    None => (s.settings.play_on_speakers, true),
                };
                (
                    s.mixer.lock().ok().and_then(|m| m.current),
                    s.lib.sounds.iter().map(|x| x.id).collect::<Vec<_>>(),
                    Some((spk, mic)),
                )
            };
            let pos = current
                .and_then(|c| ids.iter().position(|id| *id == c))
                .unwrap_or(0);
            let next = if forward {
                (pos + 1).min(ids.len().saturating_sub(1))
            } else {
                pos.saturating_sub(1)
            };
            match ids.get(next) {
                Some(id) => {
                    audio::play_sound(shared, *id, lines);
                    ok()
                }
                None => err("409", "no sounds"),
            }
        }
        "DoPlayCurrentSoundAgain" => {
            if let Some((id, _, _)) = audio::playback_info(shared) {
                audio::seek_ms(shared, 0);
                audio::play_sound(shared, id, None);
                ok()
            } else {
                err("409", "nothing playing")
            }
        }
        "DoPlayPreviouslyPlayedSound" | "DoPlaySelectedSound" => match selected_sound_id(shared) {
            Some(id) => {
                audio::play_sound(shared, id, None);
                ok()
            }
            None => err("409", "no sound selected"),
        },
        "DoStartRecording" | "DoStartRecordingMicrophone" | "DoStartRecordingSpeakers" => {
            audio::start_recording(shared);
            ok()
        }
        "DoStopRecording" => {
            if let Some(samples) = audio::stop_recording(shared) {
                crate::recording::save_recording(shared, samples);
            }
            ok()
        }
        "GetRecordingPositionInMs" => shared
            .lock()
            .ok()
            .and_then(|s| {
                s.mixer.lock().ok().map(|m| {
                    m.recording
                        .as_ref()
                        .map(|r| (r.len() / 2) as u64 * 1000 / 48000)
                        .unwrap_or(0)
                })
            })
            .unwrap_or(0)
            .to_string(),
        "GetRecordingPeak" => shared
            .lock()
            .ok()
            .and_then(|s| s.mixer.lock().ok().map(|m| (m.record_peak * 100.0) as u64))
            .unwrap_or(0)
            .to_string(),
        "DoAddSound" => {
            if args.is_empty() {
                return err("400", "Expects 1, 2 or 3 params.");
            }
            let url = match require_path(&args[0]) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let info = crate::media::probe(std::path::Path::new(url));
            let mut s = shared.lock().unwrap();
            let id = s.lib.add_sound(
                url.to_string(),
                info.title,
                info.artist,
                info.duration_ms,
            );
            if args.len() >= 3 {
                let cat_index: isize = args[1].parse().unwrap_or(-1);
                let insert_at: usize = args[2].parse().unwrap_or(1);
                if cat_index > 0 {
                    let flat = flat_categories(&s.lib);
                    if let Some(Some(cat_id)) = flat.get((cat_index - 1) as usize) {
                        if let Some(cat) = s.lib.categories.iter_mut().find(|c| c.id == *cat_id) {
                            let pos = insert_at.saturating_sub(1).min(cat.sounds.len());
                            cat.sounds.insert(pos, id);
                        }
                    }
                }
            } else if args.len() == 2 {
                // Two-argument form inserts into the global (All sounds) order.
                let insert_at: usize = args[1].parse().unwrap_or(1);
                if let Some(pos) = s.lib.sounds.iter().position(|x| x.id == id) {
                    let sound = s.lib.sounds.remove(pos);
                    let at = insert_at.saturating_sub(1).min(s.lib.sounds.len());
                    s.lib.sounds.insert(at, sound);
                }
            }
            s.dirty = true;
            ok()
        }
        "DoImportUrl" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let link = args[0].trim();
            let uri = if link.starts_with("http://") || link.starts_with("https://") {
                format!("soundpad://sound/url/{link}")
            } else {
                link.to_string()
            };
            if crate::webimport::parse_link(&uri).is_none() {
                return err("400", "Call has wrong format.");
            }
            crate::webimport::handle_uri(shared, &uri);
            ok()
        }
        "DoRemoveSelectedEntries" => {
            let remove_disk = args.first().map(|v| parse_bool(v)).unwrap_or(false);
            let mut s = shared.lock().unwrap();
            let id = s.selected_sound;
            if let Some(id) = id {
                if let Some(sound) = s.lib.sound(id).cloned() {
                    s.lib.remove_sound(id);
                    s.selected_sound = None;
                    s.dirty = true;
                    if remove_disk {
                        let _ = std::fs::remove_file(&sound.url);
                    }
                }
            }
            ok()
        }
        "DoAddCategory" => {
            if args.is_empty() {
                return err("400", "Expects 1 or 2 params.");
            }
            if args[0].trim().is_empty() {
                return err("400", "Category name must not be empty.");
            }
            let parent = args.get(1).and_then(|v| v.parse::<isize>().ok()).unwrap_or(-1);
            let mut s = shared.lock().unwrap();
            let parent_id = if parent > 0 {
                let flat = flat_categories(&s.lib);
                flat.get((parent - 1) as usize).copied().flatten()
            } else {
                None
            };
            s.lib.add_category(&args[0], parent_id);
            s.dirty = true;
            ok()
        }
        "DoRemoveCategory" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let index: usize = args[0].parse().unwrap_or(usize::MAX);
            let mut s = shared.lock().unwrap();
            let flat = flat_categories(&s.lib);
            if index <= 1 {
                return err("409", "The all sounds category cannot be removed.");
            }
            match flat.get(index - 1).copied().flatten() {
                Some(id) => {
                    s.lib.remove_category(id);
                    if s.selected_category == Some(id) {
                        s.selected_category = None;
                    }
                    s.dirty = true;
                    ok()
                }
                None => err("409", "Category not found."),
            }
        }
        "DoSelectCategory" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let index: usize = args[0].parse().unwrap_or(usize::MAX);
            let mut s = shared.lock().unwrap();
            let flat = flat_categories(&s.lib);
            match index.checked_sub(1).and_then(|i| flat.get(i)) {
                Some(cat) => {
                    s.selected_category = *cat;
                    ok()
                }
                None => err("409", "Category not found."),
            }
        }
        "DoSelectNextCategory" | "DoSelectPreviousCategory" => {
            let forward = name == "DoSelectNextCategory";
            let mut s = shared.lock().unwrap();
            let flat = flat_categories(&s.lib);
            let current = flat
                .iter()
                .position(|c| *c == s.selected_category)
                .unwrap_or(0);
            let next = if forward {
                (current + 1) % flat.len()
            } else {
                (current + flat.len() - 1) % flat.len()
            };
            s.selected_category = flat[next];
            ok()
        }
        "DoSelectIndex" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            let row: usize = args[0].parse().unwrap_or(usize::MAX);
            let mut s = shared.lock().unwrap();
            let ids: Vec<u64> = s.lib.sounds_in(s.selected_category).iter().map(|x| x.id).collect();
            match row.checked_sub(1).and_then(|i| ids.get(i)) {
                Some(id) => {
                    s.selected_sound = Some(*id);
                    ok()
                }
                None => err("409", "no such row"),
            }
        }
        "DoScrollBy" | "DoScrollTo" => ok(),
        "DoSearch" => {
            if args.is_empty() {
                return err("400", "Expects 1 param.");
            }
            shared.lock().unwrap().search = args[0].clone();
            ok()
        }
        "DoResetSearch" => {
            shared.lock().unwrap().search.clear();
            ok()
        }
        "DoSelectPreviousHit" | "DoSelectNextHit" => ok(),
        "DoUndo" | "DoRedo" => ok(),
        "DoSaveSoundlist" => {
            let s = shared.lock().unwrap();
            save_library(&s.lib);
            ok()
        }
        _ => err("404", "Command not found."),
    }
}

#[allow(dead_code)]
fn _unused(_: PlayMode, _: u64) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Library;

    #[test]
    fn splits_commands_and_quoted_arguments() {
        assert_eq!(command_end(b"DoPlaySound(1)"), Some(14));
        assert_eq!(command_end(b"DoSearch(\"a)b\")"), Some(15));
        assert_eq!(command_end(b"DoSearch(\"open"), None);
        assert_eq!(parse_args(r#"7, false,  "x, y""#), vec!["7", "false", "x, y"]);
    }

    #[test]
    fn soundlist_uses_one_based_indices() {
        let mut lib = Library::default();
        lib.add_sound("a.mp3".into(), "A".into(), String::new(), 0);
        let xml = soundlist_xml(&lib, None, None);
        assert!(xml.contains("index=\"1\""), "{xml}");
        assert!(!xml.contains("index=\"0\""), "{xml}");
    }

    #[test]
    fn all_sounds_is_index_zero_then_preorder() {
        let mut lib = Library::default();
        let home = lib.categories[0].id;
        let child = lib.add_category("Child", Some(home));
        let flat = flat_categories(&lib);
        assert_eq!(flat[0], None);
        assert_eq!(flat[1], Some(home));
        assert_eq!(flat[2], Some(child));
    }
}