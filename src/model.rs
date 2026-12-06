use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Bit flags for modifier keys.
pub const MOD_CTRL: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_WIN: u8 = 8;

pub const VK_CTRL: u32 = 0x11;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_ALT: u32 = 0x12;
pub const VK_WIN: u32 = 0x5B;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hotkey {
    pub modifiers: u8,
    /// Windows virtual-key code.
    pub vk: u32,
}

impl Hotkey {
    pub fn new(modifiers: u8, vk: u32) -> Self {
        Self { modifiers, vk }
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.modifiers & MOD_CTRL != 0 {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift".to_string());
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt".to_string());
        }
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win".to_string());
        }
        parts.push(key_name(self.vk));
        parts.join("+")
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut modifiers = 0u8;
        let mut key = None;
        for raw in text.split('+') {
            let part = raw.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "lctrl" | "rctrl" => modifiers |= MOD_CTRL,
                "shift" | "lshift" | "rshift" => modifiers |= MOD_SHIFT,
                "alt" | "lalt" | "ralt" => modifiers |= MOD_ALT,
                "win" | "lwin" | "rwin" => modifiers |= MOD_WIN,
                other => {
                    key = parse_key_name(other);
                }
            }
        }
        key.map(|vk| Self { modifiers, vk })
    }
}

pub fn parse_key_name(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let c = lower.chars().next().unwrap().to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u32);
        }
        return match c {
            '+' => Some(0xBB),
            '-' => Some(0xBD),
            _ => None,
        };
    }
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    Some(match lower.as_str() {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "insert" | "ins" => 0x2D,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "num0" | "numpad0" => 0x60,
        "num1" | "numpad1" => 0x61,
        "num2" | "numpad2" => 0x62,
        "num3" | "numpad3" => 0x63,
        "num4" | "numpad4" => 0x64,
        "num5" | "numpad5" => 0x65,
        "num6" | "numpad6" => 0x66,
        "num7" | "numpad7" => 0x67,
        "num8" | "numpad8" => 0x68,
        "num9" | "numpad9" => 0x69,
        "num*" | "numpad*" => 0x6A,
        "num+" | "numpad+" => 0x6B,
        "num-" | "numpad-" => 0x6D,
        "num." | "numpad." => 0x6E,
        "num/" | "numpad/" => 0x6F,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "pause" => 0x13,
        "capslock" => 0x14,
        "multiply" => 0x6A,
        "add" => 0x6B,
        "subtract" => 0x6D,
        "decimal" => 0x6E,
        "divide" => 0x6F,
        "oem1" | ";" => 0xBA,
        "oem2" | "/" => 0xBF,
        "oem3" | "`" => 0xC0,
        "oem4" | "[" => 0xDB,
        "oem5" | "\\" => 0xDC,
        "oem6" | "]" => 0xDD,
        "oem7" | "'" => 0xDE,
        "oemcomma" | "," => 0xBC,
        "oemperiod" | "." => 0xBE,
        "oemminus" => 0xBD,
        "oemplus" => 0xBB,
        "lbutton" | "mouse1" => 0x01,
        "rbutton" | "mouse2" => 0x02,
        "mbutton" | "mouse3" => 0x04,
        "xbutton1" | "mouse4" => 0x05,
        "xbutton2" | "mouse5" => 0x06,
        _ => return None,
    })
}

pub fn key_name(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "Num*".into(),
        0x6B => "Num+".into(),
        0x6D => "Num-".into(),
        0x6E => "Num.".into(),
        0x6F => "Num/".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x90 => "NumLock".into(),
        0x91 => "ScrollLock".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => {
            if (0x30..=0x5A).contains(&vk) {
                ((vk as u8) as char).to_string()
            } else {
                format!("VK{vk:02X}")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMode {
    Default,
    Speakers,
    Microphone,
}

impl PlayMode {
    pub fn label(self) -> &'static str {
        match self {
            PlayMode::Default => "Default",
            PlayMode::Speakers => "Speakers",
            PlayMode::Microphone => "Microphone",
        }
    }

    pub fn lines(self, settings: &Settings) -> (bool, bool) {
        match self {
            PlayMode::Default => (settings.play_on_speakers, true),
            PlayMode::Speakers => (true, false),
            PlayMode::Microphone => (false, true),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sound {
    pub id: u64,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub added_on: String,
    #[serde(default)]
    pub hotkey: Option<Hotkey>,
    #[serde(default = "default_play_mode")]
    pub play_mode: PlayMode,
    #[serde(default = "default_volume")]
    pub volume: i32,
    #[serde(default)]
    pub looped: bool,
    #[serde(default)]
    pub play_count: u32,
    #[serde(default)]
    pub last_played_on: String,
    /// Stable Soundpad-compatible fingerprint string, kept for *.spl round-trips.
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub color: Option<[u8; 3]>,
}

fn default_play_mode() -> PlayMode {
    PlayMode::Default
}

fn default_volume() -> i32 {
    100
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Category {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub parent: Option<u64>,
    #[serde(default)]
    pub sounds: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub sounds: Vec<Sound>,
    #[serde(default)]
    pub categories: Vec<Category>,
    /// Hotbar pages, 8 slots each. `None` = empty slot.
    #[serde(default)]
    pub hotbar: Vec<Vec<Option<u64>>>,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
}

fn default_next_id() -> u64 {
    1
}

impl Default for Library {
    fn default() -> Self {
        let mut lib = Self {
            sounds: Vec::new(),
            categories: Vec::new(),
            hotbar: vec![vec![None; 8]],
            next_id: 1,
        };
        let id = lib.new_id();
        lib.categories.push(Category {
            id,
            name: "Home".to_string(),
            icon: "home".to_string(),
            hidden: false,
            parent: None,
            sounds: Vec::new(),
        });
        lib
    }
}

impl Library {
    fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn sound(&self, id: u64) -> Option<&Sound> {
        self.sounds.iter().find(|s| s.id == id)
    }

    pub fn sound_mut(&mut self, id: u64) -> Option<&mut Sound> {
        self.sounds.iter_mut().find(|s| s.id == id)
    }

    pub fn category(&self, id: u64) -> Option<&Category> {
        self.categories.iter().find(|c| c.id == id)
    }

    pub fn add_sound(
        &mut self,
        url: String,
        title: String,
        artist: String,
        duration_ms: u64,
    ) -> u64 {
        let id = self.new_id();
        self.sounds.push(Sound {
            id,
            url,
            title,
            artist,
            duration_ms,
            added_on: today(),
            hotkey: None,
            play_mode: PlayMode::Default,
            volume: 100,
            looped: false,
            play_count: 0,
            last_played_on: String::new(),
            hash: random_hash(),
            color: None,
        });
        if let Some(cat) = self.categories.first_mut() {
            cat.sounds.push(id);
        }
        id
    }

    pub fn add_category(&mut self, name: &str, parent: Option<u64>) -> u64 {
        let id = self.new_id();
        self.categories.push(Category {
            id,
            name: name.to_string(),
            icon: "folder".to_string(),
            hidden: false,
            parent,
            sounds: Vec::new(),
        });
        id
    }

    pub fn remove_sound(&mut self, id: u64) {
        self.sounds.retain(|s| s.id != id);
        for cat in &mut self.categories {
            cat.sounds.retain(|s| *s != id);
        }
        for page in &mut self.hotbar {
            for slot in page {
                if *slot == Some(id) {
                    *slot = None;
                }
            }
        }
    }

    pub fn remove_category(&mut self, id: u64) {
        self.categories.retain(|c| c.id != id && c.parent != Some(id));
        for cat in &mut self.categories {
            cat.sounds.retain(|s| *s != id);
        }
    }

    pub fn sounds_in(&self, category: Option<u64>) -> Vec<&Sound> {
        match category {
            None => self.sounds.iter().collect(),
            Some(id) => match self.category(id) {
                Some(cat) => cat
                    .sounds
                    .iter()
                    .filter_map(|sid| self.sound(*sid))
                    .collect(),
                None => Vec::new(),
            },
        }
    }

    pub fn hotbar_slot(&mut self, page: usize, slot: usize) -> &mut Option<u64> {
        if self.hotbar.is_empty() {
            self.hotbar.push(vec![None; 8]);
        }
        if page >= self.hotbar.len() {
            self.hotbar.push(vec![None; 8]);
        }
        let p = &mut self.hotbar[page];
        while p.len() < 8 {
            p.push(None);
        }
        &mut p[slot]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub speakers_device: Option<String>,
    pub mic_out_device: Option<String>,
    pub mic_in_device: Option<String>,
    pub volume: i32,
    pub muted: bool,
    pub mic_passthrough: bool,
    pub mic_gain: f32,
    pub mic_delay_ms: u32,
    pub hotkeys_enabled: bool,
    pub api_enabled: bool,
    pub play_on_speakers: bool,
    pub stop_others: bool,
    pub auto_normalize: bool,
    pub normalization_db: f32,
    pub index_hotkey_modifier: u8,
    pub hotbar_enabled: bool,
    pub hotbar_page: usize,
    pub special_hotkeys: HashMap<String, Option<Hotkey>>,
    pub record_seconds_limit: u32,
    #[serde(default = "default_true")]
    pub web_import_enabled: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            speakers_device: None,
            mic_out_device: None,
            mic_in_device: None,
            volume: 80,
            muted: false,
            mic_passthrough: false,
            mic_gain: 1.0,
            mic_delay_ms: 0,
            hotkeys_enabled: true,
            api_enabled: true,
            play_on_speakers: true,
            stop_others: true,
            auto_normalize: false,
            normalization_db: 0.0,
            index_hotkey_modifier: MOD_CTRL,
            hotbar_enabled: true,
            hotbar_page: 0,
            special_hotkeys: HashMap::new(),
            record_seconds_limit: 300,
            web_import_enabled: true,
        }
    }
}

pub fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Civil date from Unix days (Howard Hinnant's algorithm), no chrono dependency.
    let days = (now / 86400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn random_hash() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let a = 7814816 + (n % 900_000);
    let b = (n >> 10) & 0xFF_FFFF;
    let c = (n >> 30) & 0xFF_FFFF;
    format!("{a}-{b}-{c}")
}

pub fn parse_duration(text: &str) -> u64 {
    // "m:ss" or "h:mm:ss" or plain milliseconds from Soundpad.
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() >= 2 {
        let mut total = 0u64;
        for p in parts {
            total = total * 60 + p.trim().parse::<u64>().unwrap_or(0);
        }
        total * 1000
    } else {
        text.trim().parse::<u64>().unwrap_or(0)
    }
}

pub fn format_duration(ms: u64) -> String {
    let total = ms / 1000;
    let m = total / 60;
    let s = total % 60;
    if m >= 60 {
        format!("{}:{:02}:{:02}", m / 60, m % 60, s)
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_round_trip() {
        assert_eq!(format_duration(65_000), "1:05");
        assert_eq!(parse_duration("1:05"), 65_000);
        assert_eq!(parse_duration("0:00"), 0);
        assert_eq!(parse_duration("bogus"), 0);
    }
}