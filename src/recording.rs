use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::audio::Shared;
use crate::media;
use crate::media::SAMPLE_RATE;
use crate::model::{format_duration, today};
use crate::util;

/// Save a microphone recording as WAV and add it to the library.
pub fn save_recording(shared: &Arc<Mutex<Shared>>, samples: Vec<f32>) {
    if samples.len() < 2 {
        return;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let path = util::recordings_dir().join(format!("Recording {stamp}.wav"));
    if media::write_wav_16(&path, &samples, SAMPLE_RATE).is_err() {
        return;
    }
    let duration_ms = (samples.len() / 2) as u64 * 1000 / SAMPLE_RATE as u64;
    let mut s = shared.lock().unwrap();
    let title = format!("Recording {} ({})", today(), format_duration(duration_ms));
    let id = s
        .lib
        .add_sound(path.to_string_lossy().to_string(), title, String::new(), duration_ms);
    s.selected_sound = Some(id);
    s.dirty = true;
}
