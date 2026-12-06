//! Web import: `soundpad://` links used by websites plus the download queue.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::audio::Shared;
use crate::media;
use crate::util;

const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Status {
    Queued,
    Downloading,
    Done(PathBuf),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub url: String,
    pub name: String,
    pub status: Status,
}

pub struct WebImport {
    /// While true, downloads are queued instead of added immediately.
    pub collecting: bool,
    pub items: Vec<Item>,
    pub message: Option<String>,
}

impl Default for WebImport {
    fn default() -> Self {
        Self {
            collecting: false,
            items: Vec::new(),
            message: None,
        }
    }
}

/// Handle a `soundpad://sound/url/<url>` link (optionally with `/internal-sound-id/<id>/`).
pub fn handle_uri(shared: &Arc<Mutex<Shared>>, uri: &str) {
    let Some(url) = parse_link(uri) else {
        set_message(shared, format!("Unsupported link: {uri}"));
        return;
    };
    let collecting = shared
        .lock()
        .ok()
        .and_then(|s| s.web.lock().ok().map(|w| w.collecting))
        .unwrap_or(false);

    if collecting {
        let index = shared
            .lock()
            .ok()
            .and_then(|s| s.web.lock().ok().and_then(|mut w| {
                w.items.push(Item {
                    name: guess_name(&url),
                    url: url.clone(),
                    status: Status::Queued,
                });
                Some(w.items.len() - 1)
            }));
        spawn_download(shared.clone(), url, index);
    } else {
        spawn_download(shared.clone(), url, None);
    }
}

/// Move finished downloads out of the queue and stop collecting.
pub fn take_done(shared: &Arc<Mutex<Shared>>) -> Vec<PathBuf> {
    let Ok(s) = shared.lock() else {
        return Vec::new();
    };
    let Ok(mut w) = s.web.lock() else {
        return Vec::new();
    };
    w.collecting = false;
    let mut paths = Vec::new();
    w.items.retain(|item| match &item.status {
        Status::Done(path) => {
            paths.push(path.clone());
            false
        }
        _ => true,
    });
    paths
}

/// Close the queue without adding anything. Downloaded files stay on disk.
pub fn cancel(shared: &Arc<Mutex<Shared>>) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut w) = s.web.lock() {
            w.collecting = false;
            w.items.clear();
            w.message = None;
        }
    }
}

pub fn parse_link(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("soundpad") {
        return None;
    }
    let rest = rest.strip_prefix("sound/url/")?;
    let target = rest.split("/internal-sound-id/").next().unwrap_or(rest);
    let mut target = target.trim().to_string();
    if !(target.starts_with("https://") || target.starts_with("http://")) {
        // Some sites percent-encode the whole target URL.
        let decoded = percent_decode(&target);
        if decoded.starts_with("https://") || decoded.starts_with("http://") {
            target = decoded;
        } else {
            return None;
        }
    }
    Some(target)
}

fn set_message(shared: &Arc<Mutex<Shared>>, message: String) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut w) = s.web.lock() {
            w.message = Some(message);
        }
    }
}

fn set_status(shared: &Arc<Mutex<Shared>>, index: usize, status: Status) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut w) = s.web.lock() {
            if let Some(item) = w.items.get_mut(index) {
                item.status = status;
            }
        }
    }
}

fn spawn_download(shared: Arc<Mutex<Shared>>, url: String, index: Option<usize>) {
    std::thread::Builder::new()
        .name("web-import".into())
        .spawn(move || {
            if let Some(i) = index {
                set_status(&shared, i, Status::Downloading);
            }
            match download(&url) {
                Ok(path) => match index {
                    Some(i) => set_status(&shared, i, Status::Done(path)),
                    None => {
                        add_to_library(&shared, &path);
                    }
                },
                Err(e) => match index {
                    Some(i) => set_status(&shared, i, Status::Failed(e)),
                    None => set_message(&shared, e),
                },
            }
        })
        .ok();
}

fn add_to_library(shared: &Arc<Mutex<Shared>>, path: &Path) {
    let info = media::probe(path);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let title = if info.title.trim().is_empty() {
        stem
    } else {
        info.title
    };
    let Ok(mut s) = shared.lock() else {
        return;
    };
    let id = s.lib.add_sound(
        path.to_string_lossy().to_string(),
        title,
        info.artist,
        info.duration_ms,
    );
    s.selected_sound = Some(id);
    s.dirty = true;
}

fn download(url: &str) -> Result<PathBuf, String> {
    let resp = ureq::get(url)
        .timeout(std::time::Duration::from_secs(60))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;
    let final_url = resp.get_url().to_string();
    let disposition = resp.header("content-disposition").map(|s| s.to_string());
    let content_type = resp.header("content-type").map(|s| s.to_string());
    let name = file_name(disposition.as_deref(), content_type.as_deref(), &final_url);
    if !media::is_supported_file(&name) {
        return Err("File format is not supported.".to_string());
    }

    let dir = util::recordings_dir();
    let path = unique_path(&dir, &name);
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&path).map_err(|e| format!("Cannot save file: {e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(format!("Download failed: {e}"));
            }
        };
        total += read as u64;
        if total > MAX_DOWNLOAD_BYTES {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err("Download failed: file is too large".to_string());
        }
        if let Err(e) = file.write_all(&buf[..read]) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(format!("Cannot save file: {e}"));
        }
    }
    if total == 0 {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err("Download failed: empty file".to_string());
    }
    Ok(path)
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let name = util::sanitize_file_name(name);
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "sound".to_string());
    let ext = Path::new(&name)
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut path = dir.join(&name);
    let mut n = 2;
    while path.exists() {
        let candidate = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        path = dir.join(candidate);
        n += 1;
    }
    path
}

fn file_name(disposition: Option<&str>, content_type: Option<&str>, url: &str) -> String {
    if let Some(value) = disposition {
        if let Some(name) = disposition_name(value) {
            let clean = util::sanitize_file_name(&name);
            if !clean.is_empty() {
                return with_extension(clean, content_type);
            }
        }
    }
    let from_url = guess_name(url);
    with_extension(util::sanitize_file_name(&from_url), content_type)
}

fn disposition_name(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if let Some(pos) = lower.find("filename*=") {
        let raw = value[pos + "filename*=".len()..].trim();
        let raw = raw.split(';').next().unwrap_or(raw).trim().trim_matches('"');
        // RFC 5987: charset'lang'percent-encoded-value
        let encoded = raw.splitn(3, '\'').nth(2).unwrap_or(raw);
        return Some(percent_decode(encoded));
    }
    if let Some(pos) = lower.find("filename=") {
        let raw = value[pos + "filename=".len()..].trim();
        let raw = raw.split(';').next().unwrap_or(raw).trim();
        let raw = raw.trim_matches('"');
        return Some(percent_decode(raw));
    }
    None
}

fn with_extension(mut name: String, content_type: Option<&str>) -> String {
    if media::is_supported_file(&name) {
        return name;
    }
    if let Some(ext) = content_type.and_then(extension_for_type) {
        name.push('.');
        name.push_str(ext);
    }
    name
}

fn extension_for_type(content_type: &str) -> Option<&'static str> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    Some(match mime.as_str() {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/ogg" | "audio/opus" | "application/ogg" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/mp4" | "audio/aac" | "audio/x-m4a" => "m4a",
        "audio/webm" | "video/webm" => "webm",
        "video/mp4" => "mp4",
        _ => return None,
    })
}

fn guess_name(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let last = without_query
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let decoded = percent_decode(last);
    if decoded.is_empty() {
        "sound".to_string()
    } else {
        decoded
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Register the `soundpad://` URL scheme for the current user (no admin needed).
pub fn register_protocol() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let command = format!("\"{}\" \"%1\"", exe.display());
    let base = r"Software\Classes\soundpad";
    set_reg_value(base, None, "URL:Soundpad protocol");
    set_reg_value(base, Some("URL Protocol"), "");
    set_reg_value(&format!(r"{base}\shell\open\command"), None, &command);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_reg_value(subkey: &str, name: Option<&str>, value: &str) -> bool {
    let Some(key) = create_reg_key(subkey) else {
        return false;
    };
    let wide_name = name.map(wide);
    let mut data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let ok = unsafe {
        RegSetValueExW(
            key,
            wide_name
                .as_ref()
                .map(|v| v.as_ptr())
                .unwrap_or(std::ptr::null()),
            0,
            REG_SZ,
            data.as_mut_ptr() as *const u8,
            (data.len() * 2) as u32,
        ) == 0
    };
    unsafe {
        RegCloseKey(key);
    }
    ok
}

fn create_reg_key(path: &str) -> Option<isize> {
    let mut current = HKEY_CURRENT_USER;
    let mut owned = false;
    for segment in path.split('\\') {
        let sub = wide(segment);
        let mut next: isize = 0;
        let mut disposition = 0u32;
        let rc = unsafe {
            RegCreateKeyExW(
                current,
                sub.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_WRITE,
                std::ptr::null(),
                &mut next,
                &mut disposition,
            )
        };
        if owned {
            unsafe {
                RegCloseKey(current);
            }
        }
        if rc != 0 {
            return None;
        }
        current = next;
        owned = true;
    }
    Some(current)
}

const HKEY_CURRENT_USER: isize = -2147483647;
const KEY_WRITE: u32 = 0x20006;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExW(
        key: isize,
        sub_key: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        sam: u32,
        security: *const u8,
        result: *mut isize,
        disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        key: isize,
        name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        len: u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_soundpad_links() {
        assert_eq!(
            parse_link("soundpad://sound/url/https://site.test/a.mp3"),
            Some("https://site.test/a.mp3".to_string())
        );
        assert_eq!(
            parse_link("soundpad://sound/url/https://site.test/get/internal-sound-id/42/"),
            Some("https://site.test/get".to_string())
        );
        assert_eq!(parse_link("soundpad://sound/url/file:///C:/a.mp3"), None);
        assert_eq!(parse_link("https://site.test/a.mp3"), None);
        assert_eq!(
            parse_link("soundpad://sound/url/https%3A%2F%2Fsite.test%2Fb.mp3"),
            Some("https://site.test/b.mp3".to_string())
        );
    }

    #[test]
    fn picks_names_from_disposition_and_url() {
        let utf = "attachment; filename*=UTF-8''%D0%9F%D1%80%D0%B8%D0%B2%D0%B5%D1%82.mp3";
        assert_eq!(file_name(Some(utf), None, "https://x/1"), "Привет.mp3");
        assert_eq!(
            file_name(Some("attachment; filename=\"sound.mp3\""), None, "https://x/1"),
            "sound.mp3"
        );
        assert_eq!(
            file_name(None, Some("audio/mpeg"), "https://x/download?id=1"),
            "download.mp3"
        );
        // Path traversal characters are neutralised.
        assert_eq!(
            file_name(Some("attachment; filename=\"../../evil.mp3\""), None, "https://x/"),
            ".._.._evil.mp3"
        );
    }
}
