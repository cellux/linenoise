//! WAV output: convert the validated float mix to signed 16-bit PCM and write
//! it through a temporary file so a failed render never leaves a partial or
//! replaced destination.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::eval::Render;

/// Write `render` to `path`, replacing any existing file only on success.
pub fn write(path: &Path, render: &Render) -> Result<()> {
    let spec = hound::WavSpec {
        channels: render.channels,
        sample_rate: render.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let temporary = temporary_path(path);
    let result = (|| -> Result<()> {
        let mut writer = hound::WavWriter::create(&temporary, spec)
            .map_err(|e| Error::new(format!("cannot create '{}': {}", temporary.display(), e)))?;
        for &sample in &render.samples {
            let pcm = to_i16(sample);
            writer
                .write_sample(pcm)
                .map_err(|e| Error::new(format!("cannot write WAV data: {}", e)))?;
            if render.channels == 2 {
                writer
                    .write_sample(pcm)
                    .map_err(|e| Error::new(format!("cannot write WAV data: {}", e)))?;
            }
        }
        writer
            .finalize()
            .map_err(|e| Error::new(format!("cannot finalize WAV: {}", e)))?;
        std::fs::rename(&temporary, path)
            .map_err(|e| Error::new(format!("cannot replace '{}': {}", path.display(), e)))?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Convert a validated float sample in `[-1.0, 1.0]` to signed 16-bit PCM.
pub fn to_i16(sample: f64) -> i16 {
    let scaled = (sample * 32768.0).round();
    scaled.clamp(-32768.0, 32767.0) as i16
}

fn temporary_path(path: &Path) -> PathBuf {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output.wav".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    parent.join(format!(".{}.tmp-{}-{}", file, std::process::id(), nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_mapping() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.0), -32768);
        assert_eq!(to_i16(0.5), 16384);
        assert_eq!(to_i16(-0.5), -16384);
    }

    #[test]
    fn writes_and_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.wav");
        let render = Render {
            samples: vec![0.0, 0.5, -0.5, 1.0, -1.0],
            sample_rate: 8000,
            channels: 1,
        };
        write(&path, &render).unwrap();
        assert!(path.exists());

        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_rate, 8000);
        assert_eq!(reader.spec().bits_per_sample, 16);
        let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples, vec![0, 16384, -16384, 32767, -32768]);

        // A second write replaces the file.
        let render2 = Render {
            samples: vec![0.0],
            sample_rate: 8000,
            channels: 1,
        };
        write(&path, &render2).unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.len(), 1);
    }

    #[test]
    fn stereo_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stereo.wav");
        let render = Render {
            samples: vec![0.25, -0.25],
            sample_rate: 8000,
            channels: 2,
        };
        write(&path, &render).unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples, vec![8192, 8192, -8192, -8192]);
    }
}
