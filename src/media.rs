//! Decoding and media probing: symphonia for common audio, ffmpeg as a fallback
//! that also unlocks video containers and exotic codecs.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const SAMPLE_RATE: u32 = 48_000;

/// Formats offered in file pickers and accepted from web imports.
pub const EXTENSIONS: &[&str] = &[
    "mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "aiff", "aif", "m4b", "mp4",
    "mkv", "webm", "mov", "avi", "wmv", "m4v", "ts", "flv", "mp2", "mp1", "ac3", "amr", "spx",
    "caf", "3gp",
];

pub fn is_supported_file(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|ext| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

#[derive(Clone, Debug, Default)]
pub struct ProbeInfo {
    pub duration_ms: u64,
    pub title: String,
    pub artist: String,
}

pub fn ffmpeg_path() -> Option<String> {
    static PATH: OnceLock<Option<String>> = OnceLock::new();
    PATH.get_or_init(|| {
        if let Ok(p) = std::env::var("FFMPEG_PATH") {
            if !p.is_empty() {
                return Some(p);
            }
        }
        match Command::new("ffmpeg").arg("-version").output() {
            Ok(out) if out.status.success() => Some("ffmpeg".to_string()),
            _ => None,
        }
    })
    .clone()
}

fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd;
}

pub fn probe(path: &Path) -> ProbeInfo {
    let mut info = ProbeInfo::default();
    if let Some(ms) = probe_symphonia(path) {
        info.duration_ms = ms;
    }
    if info.duration_ms == 0 {
        if let Some(ms) = probe_ffprobe(path) {
            info.duration_ms = ms;
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    info.title = stem;
    info
}

fn probe_symphonia(path: &Path) -> Option<u64> {
    let file = std::fs::File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let track = probed.format.default_track()?;
    let cp = &track.codec_params;
    let (frames, rate) = (cp.n_frames?, cp.sample_rate?);
    if rate == 0 {
        return None;
    }
    Some(frames * 1000 / rate as u64)
}

fn probe_ffprobe(path: &Path) -> Option<u64> {
    let exe = ffmpeg_path()?;
    let ffprobe = if exe == "ffmpeg" {
        "ffprobe".to_string()
    } else {
        exe.replace("ffmpeg.exe", "ffprobe.exe").replace("ffmpeg", "ffprobe")
    };
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let secs: f64 = text.trim().parse().ok()?;
    if secs > 0.0 {
        Some((secs * 1000.0) as u64)
    } else {
        None
    }
}

/// Decode any supported file into interleaved stereo f32 at 48 kHz.
pub fn decode(path: &Path) -> Result<Vec<f32>, String> {
    match decode_symphonia(path) {
        Ok(v) if v.len() >= 2 => Ok(v),
        _ => decode_ffmpeg(path),
    }
}

fn decode_symphonia(path: &Path) -> Result<Vec<f32>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "no audio track".to_string())?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut interleaved: Vec<f32> = Vec::new();
    let mut channels = 0usize;
    let mut rate = SAMPLE_RATE;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                rate = spec.rate;
                channels = spec.channels.count();
                if channels == 0 || rate == 0 {
                    continue;
                }
                let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                sbuf.copy_interleaved_ref(decoded);
                interleaved.extend_from_slice(sbuf.samples());
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    if interleaved.is_empty() || channels == 0 {
        return Err("empty audio stream".to_string());
    }
    Ok(to_stereo_48k(&interleaved, channels, rate))
}

fn to_stereo_48k(src: &[f32], channels: usize, rate: u32) -> Vec<f32> {
    let frames = src.len() / channels;
    let ratio = SAMPLE_RATE as f64 / rate as f64;
    let out_frames = (frames as f64 * ratio).round() as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let pos = i as f64 / ratio;
        let i0 = pos.floor() as usize;
        let i1 = (i0 + 1).min(frames - 1);
        let frac = (pos - i0 as f64) as f32;
        let frame = |idx: usize| -> (f32, f32) {
            let base = idx * channels;
            let l = src[base];
            let r = if channels > 1 { src[base + 1] } else { l };
            (l, r)
        };
        let (l0, r0) = frame(i0);
        let (l1, r1) = frame(i1);
        out.push(l0 + (l1 - l0) * frac);
        out.push(r0 + (r1 - r0) * frac);
    }
    out
}

fn decode_ffmpeg(path: &Path) -> Result<Vec<f32>, String> {
    let exe = ffmpeg_path().ok_or_else(|| {
        "Cannot decode this format: install FFmpeg or convert the file to MP3/WAV.".to_string()
    })?;
    let mut cmd = Command::new(exe);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("FFmpeg failed: {}", err.trim()));
    }
    let bytes = out.stdout;
    let mut samples = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    if samples.is_empty() {
        return Err("FFmpeg produced no audio".to_string());
    }
    Ok(samples)
}

pub fn write_wav_16(path: &Path, samples: &[f32], sample_rate: u32) -> Result<(), String> {
    use std::io::Write;
    let channels = 2u16;
    let bits = 16u16;
    let data_len = (samples.len() * 2) as u32;
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    file.write_all(b"RIFF").map_err(|e| e.to_string())?;
    file.write_all(&(36 + data_len).to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"WAVEfmt ").map_err(|e| e.to_string())?;
    file.write_all(&16u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&channels.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&sample_rate.to_le_bytes()).map_err(|e| e.to_string())?;
    let byte_rate = sample_rate * channels as u32 * (bits as u32 / 8);
    file.write_all(&byte_rate.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&(channels * bits / 8).to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&bits.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"data").map_err(|e| e.to_string())?;
    file.write_all(&data_len.to_le_bytes()).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }
    file.write_all(&buf).map_err(|e| e.to_string())?;
    Ok(())
}

/// Run ffmpeg with the given arguments, returning stderr on failure.
pub fn run_ffmpeg(args: &[String]) -> Result<(), String> {
    let exe = ffmpeg_path().ok_or_else(|| "FFmpeg is not installed".to_string())?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

pub fn normalize_file(src: &Path, dst: &Path, target_db: f32) -> Result<(), String> {
    let filter = format!("loudnorm=I={}:TP=-1.5:LRA=11", target_db);
    run_ffmpeg(&[
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-i".into(),
        src.to_string_lossy().into(),
        "-af".into(),
        filter,
        "-ar".into(),
        "48000".into(),
        dst.to_string_lossy().into(),
    ])
}

pub fn trim_file(src: &Path, dst: &Path, start_s: f64, end_s: f64) -> Result<(), String> {
    if end_s <= start_s {
        return Err("end must be after start".into());
    }
    run_ffmpeg(&[
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{start_s:.3}"),
        "-to".into(),
        format!("{end_s:.3}"),
        "-i".into(),
        src.to_string_lossy().into(),
        "-ar".into(),
        "48000".into(),
        dst.to_string_lossy().into(),
    ])
}

pub fn text_to_speech_wav(text: &str, dst: &Path) -> Result<(), String> {
    let escaped_text = text.replace('\'', "''");
    let escaped_path = dst.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile('{escaped_path}'); $s.Speak('{escaped_text}'); $s.Dispose()"
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    if !dst.exists() {
        return Err("TTS produced no file".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip_through_decoder() {
        let path = std::env::temp_dir().join(format!(
            "osp-wav-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let frames = 4800;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (i as f32 / SAMPLE_RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            samples.push(v);
            samples.push(v);
        }
        write_wav_16(&path, &samples, SAMPLE_RATE).unwrap();

        let decoded = decode(&path).unwrap();
        assert!(decoded.len() >= frames, "decoded {} samples", decoded.len());
        let ms = probe(&path).duration_ms;
        assert!((90..=110).contains(&ms), "probed {ms} ms");

        std::fs::remove_file(&path).unwrap();
    }
}