//! "Export all sounds as a single file" with optional re-encoding.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::audio::Shared;
use crate::media;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Opus,
    Mp3,
    M4a,
    Wav,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::Opus => "Opus (smallest)",
            ExportFormat::Mp3 => "MP3 128k",
            ExportFormat::M4a => "AAC / M4A 128k",
            ExportFormat::Wav => "WAV (lossless, big)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Opus => "opus",
            ExportFormat::Mp3 => "mp3",
            ExportFormat::M4a => "m4a",
            ExportFormat::Wav => "wav",
        }
    }

    fn codec_args(self) -> Vec<String> {
        match self {
            ExportFormat::Opus => vec!["-c:a".into(), "libopus".into(), "-b:a".into(), "64k".into()],
            ExportFormat::Mp3 => {
                vec!["-c:a".into(), "libmp3lame".into(), "-b:a".into(), "128k".into()]
            }
            ExportFormat::M4a => vec!["-c:a".into(), "aac".into(), "-b:a".into(), "128k".into()],
            ExportFormat::Wav => vec!["-c:a".into(), "pcm_s16le".into()],
        }
    }
}

pub struct ExportResult {
    pub path: PathBuf,
    pub bytes: u64,
}

pub fn export_single(
    shared: &Arc<Mutex<Shared>>,
    out: &Path,
    format: ExportFormat,
    normalize: bool,
) -> Result<ExportResult, String> {
    let paths: Vec<PathBuf> = {
        let s = shared.lock().map_err(|_| "state lock failed".to_string())?;
        s.lib
            .sounds
            .iter()
            .filter(|s| Path::new(&s.url).exists())
            .map(|s| PathBuf::from(&s.url))
            .collect()
    };
    if paths.is_empty() {
        return Err("The library has no readable sound files".to_string());
    }

    if media::ffmpeg_path().is_some() {
        let mut args: Vec<String> = vec!["-y".into(), "-v".into(), "error".into()];
        for p in &paths {
            args.push("-i".into());
            args.push(p.to_string_lossy().to_string());
        }
        let mut filters = Vec::new();
        for i in 0..paths.len() {
            filters.push(format!(
                "[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}]"
            ));
        }
        let inputs: String = (0..paths.len()).map(|i| format!("[a{i}]")).collect();
        let mut chain = format!(
            "{inputs}concat=n={}:v=0:a=1[concat]",
            paths.len()
        );
        if normalize {
            chain.push_str(";[concat]loudnorm=I=-16:TP=-1.5:LRA=11[out]");
        } else {
            chain.push_str(";[concat]anull[out]");
        }
        filters.push(chain);
        args.push("-filter_complex".into());
        args.push(filters.join(";"));
        args.push("-map".into());
        args.push("[out]".into());
        args.extend(format.codec_args());
        args.push(out.to_string_lossy().to_string());
        media::run_ffmpeg(&args)?;
    } else {
        if format != ExportFormat::Wav {
            return Err(
                "Install FFmpeg to export as Opus/MP3/M4A, or choose WAV.".to_string(),
            );
        }
        let mut all: Vec<f32> = Vec::new();
        for path in &paths {
            match media::decode(path) {
                Ok(mut samples) => all.append(&mut samples),
                Err(_) => continue,
            }
        }
        if all.is_empty() {
            return Err("No sound could be decoded".to_string());
        }
        media::write_wav_16(out, &all, media::SAMPLE_RATE)?;
    }

    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    Ok(ExportResult {
        path: out.to_path_buf(),
        bytes,
    })
}

pub fn human_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} TB")
}

#[allow(dead_code)]
fn _unused(p: &str, f: ExportFormat) -> String {
    format!("{p} {}", f.extension())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Library, Settings};

    #[test]
    fn joins_library_into_one_file() {
        let dir = std::env::temp_dir().join(format!(
            "osp-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut lib = Library::default();
        for (i, freq) in [220.0f32, 440.0].iter().enumerate() {
            let path = dir.join(format!("tone{i}.wav"));
            let samples: Vec<f32> = (0..4800)
                .flat_map(|n| {
                    let v = (n as f32 / media::SAMPLE_RATE as f32 * freq * std::f32::consts::TAU)
                        .sin()
                        * 0.3;
                    [v, v]
                })
                .collect();
            media::write_wav_16(&path, &samples, media::SAMPLE_RATE).unwrap();
            lib.add_sound(path.to_string_lossy().into(), format!("Tone {i}"), String::new(), 100);
        }
        let shared = Shared::new(lib, Settings::default());
        let out = dir.join("mix.wav");
        let result = export_single(&shared, &out, ExportFormat::Wav, false).unwrap();
        assert!(result.bytes > 1000, "exported {} bytes", result.bytes);
        assert!(media::probe(&out).duration_ms >= 150, "too short");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}