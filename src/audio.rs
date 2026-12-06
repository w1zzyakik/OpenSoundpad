//! Real-time audio: microphone passthrough, sound mixing and output routing.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;

use crate::media::{self, SAMPLE_RATE};
use crate::model::{Library, PlayMode, Settings};

pub struct Track {
    pub sound_id: u64,
    pub samples: Arc<Vec<f32>>,
    pub pos_render: f64,
    pub pos_capture: f64,
    pub render: bool,
    pub capture: bool,
    pub capture_delay: usize,
    pub gain: f32,
    pub looped: bool,
    pub paused: bool,
    pub done_render: bool,
    pub done_capture: bool,
}

impl Track {
    fn finished(&self) -> bool {
        (!self.render || self.done_render) && (!self.capture || self.done_capture)
    }
}

pub struct Mixer {
    pub tracks: Vec<Track>,
    pub volume: f32,
    pub muted: bool,
    pub paused: bool,
    pub mic_enabled: bool,
    pub mic_gain: f32,
    pub mic_ring: VecDeque<[f32; 2]>,
    pub mic_phase: f64,
    pub mic_level: f32,
    pub play_level: f32,
    pub current: Option<u64>,
    pub last_error: Option<String>,
    pub recording: Option<Vec<f32>>,
    pub record_limit_frames: usize,
    pub record_full: bool,
    pub record_peak: f32,
    pub in_phase: f64,
    pub in_last: [f32; 2],
    pub capture_delay_frames: usize,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            volume: 0.8,
            muted: false,
            paused: false,
            mic_enabled: true,
            mic_gain: 1.0,
            mic_ring: VecDeque::with_capacity(8192),
            mic_phase: 0.0,
            mic_level: 0.0,
            play_level: 0.0,
            current: None,
            last_error: None,
            recording: None,
            record_limit_frames: 300 * SAMPLE_RATE as usize,
            record_full: false,
            record_peak: 0.0,
            in_phase: 0.0,
            in_last: [0.0, 0.0],
            capture_delay_frames: 0,
        }
    }
}

pub struct Cache {
    map: HashMap<u64, Arc<Vec<f32>>>,
    order: VecDeque<u64>,
    bytes: usize,
    limit: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            limit: 256 * 1024 * 1024,
        }
    }
}

impl Cache {
    fn get(&self, id: u64) -> Option<Arc<Vec<f32>>> {
        self.map.get(&id).cloned()
    }

    fn insert(&mut self, id: u64, samples: Arc<Vec<f32>>) {
        let size = samples.len() * 4;
        if self.map.contains_key(&id) {
            return;
        }
        self.bytes += size;
        self.map.insert(id, samples);
        self.order.push_back(id);
        while self.bytes > self.limit {
            if let Some(old) = self.order.pop_front() {
                if let Some(v) = self.map.remove(&old) {
                    self.bytes = self.bytes.saturating_sub(v.len() * 4);
                }
            } else {
                break;
            }
        }
    }

    fn remove(&mut self, id: u64) {
        if let Some(v) = self.map.remove(&id) {
            self.bytes = self.bytes.saturating_sub(v.len() * 4);
            self.order.retain(|x| *x != id);
        }
    }
}

pub struct Shared {
    pub lib: Library,
    pub settings: Settings,
    pub cache: Cache,
    pub mixer: Arc<Mutex<Mixer>>,
    pub web: Arc<Mutex<crate::webimport::WebImport>>,
    pub dirty: bool,
    pub selected_category: Option<u64>,
    pub selected_sound: Option<u64>,
    pub search: String,
}

impl Shared {
    pub fn new(lib: Library, settings: Settings) -> Arc<Mutex<Self>> {
        let mut mixer = Mixer::default();
        mixer.volume = settings.volume as f32 / 100.0;
        mixer.muted = settings.muted;
        mixer.mic_enabled = settings.mic_passthrough;
        mixer.mic_gain = settings.mic_gain;
        Arc::new(Mutex::new(Self {
            lib,
            settings,
            cache: Cache::default(),
            mixer: Arc::new(Mutex::new(mixer)),
            web: Arc::new(Mutex::new(crate::webimport::WebImport::default())),
            dirty: false,
            selected_category: None,
            selected_sound: None,
            search: String::new(),
        }))
    }

    /// Apply settings that the real-time mixer needs to see.
    pub fn sync_settings(&self) {
        if let Ok(mut m) = self.mixer.lock() {
            m.volume = if self.settings.muted {
                0.0
            } else {
                self.settings.volume as f32 / 100.0
            };
            m.muted = self.settings.muted;
            m.mic_enabled = self.settings.mic_passthrough;
            m.mic_gain = self.settings.mic_gain;
            m.capture_delay_frames =
                (self.settings.mic_delay_ms as usize) * SAMPLE_RATE as usize / 1000;
            m.record_limit_frames =
                self.settings.record_seconds_limit as usize * SAMPLE_RATE as usize;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line {
    Speakers,
    Microphone,
    Both,
}

fn mix_into(mixer: &mut Mixer, line: Line, frames: usize, rate: f64, out: &mut [f32]) {
    let step = SAMPLE_RATE as f64 / rate;
    let volume = if mixer.muted { 0.0 } else { mixer.volume };
    // Only the microphone line carries the live mic; feeding it into a shared
    // speaker stream would create a feedback loop.
    let use_mic = line == Line::Microphone && mixer.mic_enabled && !mixer.paused;
    let mut peak = 0f32;

    for n in 0..frames {
        let mut mic = [0f32; 2];
        if use_mic {
            mixer.mic_phase += step;
            while mixer.mic_phase >= 1.0 {
                mixer.mic_phase -= 1.0;
                mixer.mic_ring.pop_front();
            }
            if let Some(a) = mixer.mic_ring.front().copied() {
                let b = mixer.mic_ring.get(1).copied().unwrap_or(a);
                let f = mixer.mic_phase as f32;
                mic = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
            }
        }
        let mut l = mic[0] * mixer.mic_gain;
        let mut r = mic[1] * mixer.mic_gain;

        for t in mixer.tracks.iter_mut() {
            let active = match line {
                Line::Both => t.render || t.capture,
                Line::Microphone => t.capture,
                Line::Speakers => t.render,
            };
            if !active || t.paused {
                continue;
            }
            let use_capture_pos = line == Line::Microphone || (line == Line::Both && t.capture);
            if use_capture_pos && t.capture_delay > 0 {
                t.capture_delay -= 1;
                continue;
            }
            let pos = if use_capture_pos {
                &mut t.pos_capture
            } else {
                &mut t.pos_render
            };
            let len = t.samples.len() / 2;
            if len == 0 {
                continue;
            }
            let idx = *pos as usize;
            if idx + 1 < len {
                let frac = (*pos - idx as f64) as f32;
                let l0 = t.samples[idx * 2];
                let r0 = t.samples[idx * 2 + 1];
                let l1 = t.samples[idx * 2 + 2];
                let r1 = t.samples[idx * 2 + 3];
                l += (l0 + (l1 - l0) * frac) * t.gain;
                r += (r0 + (r1 - r0) * frac) * t.gain;
            }
            *pos += step;
            if *pos as usize >= len {
                if t.looped {
                    *pos = 0.0;
                } else if line == Line::Both {
                    t.done_render = true;
                    t.done_capture = true;
                    *pos = len as f64;
                } else if use_capture_pos {
                    t.done_capture = true;
                } else {
                    t.done_render = true;
                }
            }
        }

        l = (l * volume).clamp(-1.0, 1.0);
        r = (r * volume).clamp(-1.0, 1.0);
        out[n * 2] = l;
        out[n * 2 + 1] = r;
        peak = peak.max(l.abs()).max(r.abs());
    }

    mixer.play_level = (mixer.play_level * 0.8).max(peak);
    mixer.tracks.retain(|t| !t.finished());
    if mixer.tracks.is_empty() {
        mixer.current = None;
        mixer.paused = false;
    } else if let Some(cur) = mixer.current {
        if !mixer.tracks.iter().any(|t| t.sound_id == cur) {
            mixer.current = mixer.tracks.last().map(|t| t.sound_id);
        }
    }
}

fn feed_input(mixer: &mut Mixer, samples: &[f32], channels: usize, rate: f64) {
    if channels == 0 {
        return;
    }
    let ratio = SAMPLE_RATE as f64 / rate;
    let frames = samples.len() / channels;
    let mut peak = 0f32;
    let recording = mixer.recording.is_some();
    let limit = mixer.record_limit_frames;
    let mut acc = mixer.in_phase;
    let mut last = mixer.in_last;

    for f in 0..frames {
        let base = f * channels;
        let cur = [
            samples[base],
            if channels > 1 {
                samples[base + 1]
            } else {
                samples[base]
            },
        ];
        while acc < 1.0 {
            let frac = acc as f32;
            let frame = [
                last[0] + (cur[0] - last[0]) * frac,
                last[1] + (cur[1] - last[1]) * frac,
            ];
            peak = peak.max(frame[0].abs()).max(frame[1].abs());
            if mixer.mic_ring.len() < 4800 {
                mixer.mic_ring.push_back(frame);
            } else {
                mixer.mic_ring.pop_front();
                mixer.mic_ring.push_back(frame);
            }
            if recording {
                if let Some(rec) = mixer.recording.as_mut() {
                    if rec.len() < limit * 2 {
                        rec.push(frame[0]);
                        rec.push(frame[1]);
                    } else {
                        mixer.record_full = true;
                    }
                }
            }
            acc += ratio;
        }
        acc -= 1.0;
        last = cur;
    }
    mixer.in_phase = acc;
    mixer.in_last = last;
    mixer.mic_level = (mixer.mic_level * 0.82).max(peak);
    mixer.record_peak = peak;
}

pub struct AudioEngine {
    speaker: Option<cpal::Stream>,
    mic_out: Option<cpal::Stream>,
    mic_in: Option<cpal::Stream>,
    key: (Option<String>, Option<String>, Option<String>),
    started: bool,
    pub error: Option<String>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self {
            speaker: None,
            mic_out: None,
            mic_in: None,
            key: (None, None, None),
            started: false,
            error: None,
        }
    }
}

pub fn output_device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// First output device that looks like a virtual cable, so sounds can be sent
/// to voice chat without manual setup.
pub fn find_virtual_output() -> Option<String> {
    const NEEDLES: [&str; 7] = [
        "cable input",
        "voicemeeter input",
        "voicemeeter vaio",
        "virtual audio cable",
        "virtual cable",
        "vb-audio",
        "line 1 (virtual",
    ];
    output_device_names().into_iter().find(|name| {
        let lower = name.to_lowercase();
        NEEDLES.iter().any(|needle| lower.contains(needle))
    })
}

pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

fn find_output(name: &Option<String>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(mut devs) = host.output_devices() {
            if let Some(d) = devs.find(|d| d.name().map(|n| n == *name).unwrap_or(false)) {
                return Ok(d);
            }
        }
    }
    host.default_output_device()
        .ok_or_else(|| "No audio output device found".to_string())
}

fn find_input(name: &Option<String>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(mut devs) = host.input_devices() {
            if let Some(d) = devs.find(|d| d.name().map(|n| n == *name).unwrap_or(false)) {
                return Ok(d);
            }
        }
    }
    host.default_input_device()
        .ok_or_else(|| "No microphone found".to_string())
}

fn build_output(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mixer: Arc<Mutex<Mixer>>,
    line: Line,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let rate = config.sample_rate.0 as f64;
    let fmt = device
        .default_output_config()
        .map(|c| c.sample_format())
        .unwrap_or(SampleFormat::F32);

    macro_rules! make {
        ($ty:ty, $to:expr) => {{
            let shared = mixer.clone();
            let err_shared = mixer.clone();
            let mut scratch: Vec<f32> = Vec::new();
            device
                .build_output_stream(
                    config,
                    move |data: &mut [$ty], _| {
                        let frames = data.len() / channels.max(1);
                        scratch.resize(frames * 2, 0.0);
                        if let Ok(mut m) = shared.try_lock() {
                            mix_into(&mut m, line, frames, rate, &mut scratch);
                        } else {
                            for v in scratch.iter_mut() {
                                *v = 0.0;
                            }
                        }
                        for i in 0..frames {
                            let l = scratch[i * 2];
                            let r = scratch[i * 2 + 1];
                            for c in 0..channels {
                                let v = if c == 0 { l } else if c == 1 { r } else { 0.0 };
                                data[i * channels + c] = $to(v);
                            }
                        }
                    },
                    move |err| {
                        if let Ok(mut m) = err_shared.lock() {
                            m.last_error = Some(err.to_string());
                        }
                    },
                    None,
                )
                .map_err(|e| e.to_string())
        }};
    }

    match fmt {
        SampleFormat::F32 => make!(f32, |v: f32| v),
        SampleFormat::I16 => make!(i16, |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
        SampleFormat::U16 => {
            make!(u16, |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16)
        }
        other => Err(format!("unsupported sample format {other:?}")),
    }
}

fn build_input(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mixer: Arc<Mutex<Mixer>>,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let rate = config.sample_rate.0 as f64;
    let fmt = device
        .default_input_config()
        .map(|c| c.sample_format())
        .unwrap_or(SampleFormat::F32);

    macro_rules! make {
        ($ty:ty, $to:expr) => {{
            let shared = mixer.clone();
            let err_shared = mixer.clone();
            let mut converted: Vec<f32> = Vec::new();
            device
                .build_input_stream(
                    config,
                    move |data: &[$ty], _| {
                        converted.clear();
                        converted.extend(data.iter().map(|&s| $to(s)));
                        if let Ok(mut m) = shared.try_lock() {
                            feed_input(&mut m, &converted, channels, rate);
                        }
                    },
                    move |err| {
                        if let Ok(mut m) = err_shared.lock() {
                            m.last_error = Some(err.to_string());
                        }
                    },
                    None,
                )
                .map_err(|e| e.to_string())
        }};
    }

    match fmt {
        SampleFormat::F32 => make!(f32, |v: f32| v),
        SampleFormat::I16 => make!(i16, |v: i16| v as f32 / 32768.0),
        SampleFormat::U16 => make!(u16, |v: u16| (v as f32 - 32768.0) / 32768.0),
        SampleFormat::I32 => make!(i32, |v: i32| v as f32 / 2147483648.0),
        other => Err(format!("unsupported sample format {other:?}")),
    }
}

impl AudioEngine {
    pub fn sync(&mut self, shared: &Arc<Mutex<Shared>>) {
        let (settings, mixer) = {
            let s = shared.lock().unwrap();
            (s.settings.clone(), s.mixer.clone())
        };
        let key = (
            settings.speakers_device.clone(),
            settings.mic_out_device.clone(),
            settings.mic_in_device.clone(),
        );
        if self.started && key == self.key {
            return;
        }
        self.restart(&settings, &mixer);
    }

    /// Force a stream rebuild (used by the "Apply audio devices" button).
    pub fn restart_now(&mut self, shared: &Arc<Mutex<Shared>>) {
        self.started = false;
        self.sync(shared);
    }

    fn restart(&mut self, settings: &Settings, mixer: &Arc<Mutex<Mixer>>) {
        self.speaker = None;
        self.mic_out = None;
        self.mic_in = None;
        self.error = None;
        self.key = (
            settings.speakers_device.clone(),
            settings.mic_out_device.clone(),
            settings.mic_in_device.clone(),
        );
        self.started = true;

        let speaker_dev = find_output(&settings.speakers_device);
        let mic_dev = find_output(&settings.mic_out_device);
        let same_device = match (&speaker_dev, &mic_dev) {
            (Ok(a), Ok(b)) => a.name().ok() == b.name().ok(),
            _ => false,
        };

        match speaker_dev {
            Ok(dev) => match dev.default_output_config() {
                Ok(cfg) => {
                    let stream_cfg = cfg.config();
                    let line = if same_device { Line::Both } else { Line::Speakers };
                    match build_output(&dev, &stream_cfg, mixer.clone(), line) {
                        Ok(s) => {
                            if let Err(e) = s.play() {
                                self.error = Some(e.to_string());
                            }
                            self.speaker = Some(s);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Err(e) => self.error = Some(e.to_string()),
            },
            Err(e) => self.error = Some(e),
        }

        if !same_device {
            match mic_dev {
                Ok(dev) => match dev.default_output_config() {
                    Ok(cfg) => {
                        let stream_cfg = cfg.config();
                        match build_output(&dev, &stream_cfg, mixer.clone(), Line::Microphone) {
                            Ok(s) => {
                                if let Err(e) = s.play() {
                                    self.error = Some(e.to_string());
                                }
                                self.mic_out = Some(s);
                            }
                            Err(e) => self.error = Some(e),
                        }
                    }
                    Err(e) => self.error = Some(e.to_string()),
                },
                Err(e) => {
                    if self.error.is_none() {
                        self.error = Some(e);
                    }
                }
            }
        }

        match find_input(&settings.mic_in_device) {
            Ok(dev) => match dev.default_input_config() {
                Ok(cfg) => {
                    let stream_cfg = cfg.config();
                    match build_input(&dev, &stream_cfg, mixer.clone()) {
                        Ok(s) => {
                            if let Err(e) = s.play() {
                                self.error = Some(e.to_string());
                            }
                            self.mic_in = Some(s);
                        }
                        Err(e) => {
                            if self.error.is_none() {
                                self.error = Some(e);
                            }
                        }
                    }
                }
                Err(e) => {
                    if self.error.is_none() {
                        self.error = Some(e.to_string());
                    }
                }
            },
            Err(e) => {
                if self.error.is_none() {
                    self.error = Some(e);
                }
            }
        }
    }
}

fn resolve_lines(sound_mode: PlayMode, settings: &Settings) -> (bool, bool) {
    sound_mode.lines(settings)
}

/// Start playing a library sound. Decoding happens on a worker thread.
pub fn play_sound(shared: &Arc<Mutex<Shared>>, sound_id: u64, force: Option<(bool, bool)>) {
    let (path, title, spk, mic, gain, looped, cached, stop_others) = {
        let s = shared.lock().unwrap();
        let Some(sound) = s.lib.sound(sound_id).cloned() else {
            return;
        };
        let (spk, mic) = force.unwrap_or_else(|| resolve_lines(sound.play_mode, &s.settings));
        let norm = if s.settings.auto_normalize {
            10f32.powf(s.settings.normalization_db / 20.0)
        } else {
            1.0
        };
        let gain = (sound.volume as f32 / 100.0) * norm;
        (
            PathBuf::from(&sound.url),
            sound.title.clone(),
            spk,
            mic,
            gain,
            sound.looped,
            s.cache.get(sound_id),
            s.settings.stop_others,
        )
    };

    if let Some(samples) = cached {
        add_track(shared, sound_id, samples, spk, mic, gain, looped, stop_others);
        return;
    }

    let shared = shared.clone();
    std::thread::spawn(move || {
        match media::decode(&path) {
            Ok(samples) => {
                let samples = Arc::new(samples);
                {
                    let mut s = shared.lock().unwrap();
                    s.cache.insert(sound_id, samples.clone());
                }
                add_track(
                    &shared, sound_id, samples, spk, mic, gain, looped, stop_others,
                );
            }
            Err(e) => {
                if let Ok(s) = shared.lock() {
                    if let Ok(mut m) = s.mixer.lock() {
                        m.last_error = Some(format!("{title}: {e}"));
                    }
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn add_track(
    shared: &Arc<Mutex<Shared>>,
    sound_id: u64,
    samples: Arc<Vec<f32>>,
    spk: bool,
    mic: bool,
    gain: f32,
    looped: bool,
    stop_others: bool,
) {
    let mut s = shared.lock().unwrap();
    let delay = s.settings.mic_delay_ms as usize * SAMPLE_RATE as usize / 1000;
    {
        let mut m = s.mixer.lock().unwrap();
        if stop_others {
            m.tracks.clear();
        }
        m.paused = false;
        m.tracks.push(Track {
            sound_id,
            samples,
            pos_render: 0.0,
            pos_capture: 0.0,
            render: spk,
            capture: mic,
            capture_delay: delay,
            gain,
            looped,
            paused: false,
            done_render: false,
            done_capture: false,
        });
        m.current = Some(sound_id);
    }
    if let Some(sound) = s.lib.sound_mut(sound_id) {
        sound.play_count += 1;
        sound.last_played_on = crate::model::today();
    }
}

pub fn stop_all(shared: &Arc<Mutex<Shared>>) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut m) = s.mixer.lock() {
            m.tracks.clear();
            m.current = None;
            m.paused = false;
        }
    }
}

pub fn toggle_pause(shared: &Arc<Mutex<Shared>>) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut m) = s.mixer.lock() {
            if m.tracks.is_empty() {
                return;
            }
            m.paused = !m.paused;
            let paused = m.paused;
            for t in &mut m.tracks {
                t.paused = paused;
            }
        }
    }
}

pub fn seek_ms(shared: &Arc<Mutex<Shared>>, ms: u64) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut m) = s.mixer.lock() {
            let pos = ms as f64 * SAMPLE_RATE as f64 / 1000.0;
            for t in &mut m.tracks {
                t.pos_render = pos;
                t.pos_capture = pos;
                t.done_render = false;
                t.done_capture = false;
            }
        }
    }
}

pub fn jump_ms(shared: &Arc<Mutex<Shared>>, delta: i64) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut m) = s.mixer.lock() {
            for t in &mut m.tracks {
                let len = t.samples.len() as f64 / 2.0;
                let cur = t.pos_capture.max(t.pos_render);
                let next = (cur + delta as f64 * SAMPLE_RATE as f64 / 1000.0)
                    .clamp(0.0, len.max(0.0));
                t.pos_render = next;
                t.pos_capture = next;
            }
        }
    }
}

pub fn playback_info(shared: &Arc<Mutex<Shared>>) -> Option<(u64, u64, u64)> {
    let s = shared.lock().ok()?;
    let m = s.mixer.lock().ok()?;
    let id = m.current?;
    let track = m.tracks.iter().find(|t| t.sound_id == id)?;
    let len = (track.samples.len() / 2) as f64;
    let pos = track.pos_capture.max(track.pos_render).min(len);
    Some((
        id,
        (pos / SAMPLE_RATE as f64 * 1000.0) as u64,
        (len / SAMPLE_RATE as f64 * 1000.0) as u64,
    ))
}

pub fn play_status(shared: &Arc<Mutex<Shared>>) -> &'static str {
    match shared.lock() {
        Ok(s) => match s.mixer.lock() {
            Ok(m) => {
                if m.tracks.is_empty() {
                    "STOPPED"
                } else if m.paused {
                    "PAUSED"
                } else {
                    "PLAYING"
                }
            }
            Err(_) => "STOPPED",
        },
        Err(_) => "STOPPED",
    }
}

/// Start/stop microphone recording into a 48 kHz stereo buffer.
pub fn start_recording(shared: &Arc<Mutex<Shared>>) {
    if let Ok(s) = shared.lock() {
        if let Ok(mut m) = s.mixer.lock() {
            m.recording = Some(Vec::new());
            m.record_full = false;
            m.record_peak = 0.0;
        }
    }
}

pub fn stop_recording(shared: &Arc<Mutex<Shared>>) -> Option<Vec<f32>> {
    let s = shared.lock().ok()?;
    let mut m = s.mixer.lock().ok()?;
    m.recording.take()
}

pub fn is_recording(shared: &Arc<Mutex<Shared>>) -> bool {
    if let Ok(s) = shared.lock() {
        if let Ok(m) = s.mixer.lock() {
            return m.recording.is_some();
        }
    }
    false
}

pub fn remove_cached(shared: &Arc<Mutex<Shared>>, sound_id: u64) {
    if let Ok(mut s) = shared.lock() {
        s.cache.remove(sound_id);
    }
}
