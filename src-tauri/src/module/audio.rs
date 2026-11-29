use std::{
    error::Error,
    io::{Seek, Write},
    path::Path,
};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use samplerate_rs::{ConverterType, Samplerate};
use tempfile::NamedTempFile;

#[derive(Clone, Copy)]
pub enum RecordingQuality {
    High,
    Medium,
    Low,
}

impl RecordingQuality {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "medium" => Self::Medium,
            "low" => Self::Low,
            _ => Self::High,
        }
    }

    pub fn finish_clip(self, path: &Path) {
        let max_rate = match self {
            Self::High => return,
            Self::Medium => 22_050,
            Self::Low => 16_000,
        };
        if let Err(error) = compact_clip(path, max_rate) {
            eprintln!("Could not compact recording. Keeping original WAV: {error}");
        }
    }
}

fn compact_clip(path: &Path, max_rate: u32) -> Result<(), Box<dyn Error>> {
    let original = WavReader::open(path)?.spec();
    let spec = WavSpec {
        channels: 1,
        sample_rate: original.sample_rate.min(max_rate),
        bits_per_sample: original.bits_per_sample.min(16),
        sample_format: SampleFormat::Int,
    };
    if original == spec {
        return Ok(());
    }

    let temporary = NamedTempFile::new_in(path.parent().ok_or("Missing audio directory")?)?;
    let mut writer = WavWriter::new(temporary.reopen()?, spec)?;
    append_clip(&mut writer, path)?;
    writer.finalize()?;
    temporary.persist(path)?;
    Ok(())
}

pub fn append_clip<W: Write + Seek>(
    writer: &mut WavWriter<W>,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut reader = WavReader::open(path)?;
    let source = reader.spec();
    let target = writer.spec();
    if source == target {
        match source.sample_format {
            SampleFormat::Float => {
                for sample in reader.samples::<f32>() {
                    writer.write_sample(sample?)?;
                }
            }
            SampleFormat::Int => {
                for sample in reader.samples::<i32>() {
                    writer.write_sample(sample?)?;
                }
            }
        }
        return Ok(());
    }

    let samples: Vec<f32> = match source.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            let scale = (1_i64 << (source.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 / scale))
                .collect::<Result<_, _>>()?
        }
    };
    let channels = usize::from(source.channels);
    let mono = if channels == 1 {
        samples
    } else {
        samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };
    if mono.is_empty() {
        return Ok(());
    }
    let mono = if source.sample_rate == target.sample_rate {
        mono
    } else {
        let frames = (mono.len() as u64 * u64::from(target.sample_rate)
            / u64::from(source.sample_rate)) as usize;
        let mut resampled = Samplerate::new(
            ConverterType::SincBestQuality,
            source.sample_rate,
            target.sample_rate,
            1,
        )?
        .process_last(&mono)?;
        // libsamplerate can round an exact frame boundary down by one frame.
        resampled.resize(frames, resampled.last().copied().unwrap_or(0.0));
        resampled
    };
    for sample in mono {
        match target.sample_format {
            SampleFormat::Float => writer.write_sample(sample)?,
            SampleFormat::Int => writer.write_sample(pcm_sample(sample, target.bits_per_sample))?,
        }
    }
    Ok(())
}

pub fn pcm_sample(sample: f32, bits: u16) -> i32 {
    let scale = (1_i64 << (bits - 1)) as f64;
    (f64::from(sample) * scale)
        .round()
        .clamp(-scale, scale - 1.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn recording_quality_reduces_size_without_changing_clip_duration() {
        let dir = tempdir().unwrap();
        let original = dir.path().join("high.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(&original, spec).unwrap();
        for index in 0..48_000 {
            let phase = index as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU;
            writer.write_sample(phase.sin() * 0.5).unwrap();
        }
        writer.finalize().unwrap();

        let high_size = original.metadata().unwrap().len();
        RecordingQuality::High.finish_clip(&original);
        assert_eq!(WavReader::open(&original).unwrap().spec(), spec);
        assert_eq!(original.metadata().unwrap().len(), high_size);

        let mut last_size = high_size;
        for (quality, rate) in [
            (RecordingQuality::Medium, 22_050),
            (RecordingQuality::Low, 16_000),
        ] {
            let path = dir.path().join(format!("{rate}.wav"));
            std::fs::copy(&original, &path).unwrap();
            quality.finish_clip(&path);
            let mut reader = WavReader::open(&path).unwrap();
            assert_eq!(reader.spec().sample_rate, rate);
            assert_eq!(reader.spec().bits_per_sample, 16);
            assert_eq!(reader.duration(), rate);
            assert!(reader
                .samples::<i16>()
                .any(|sample| sample.unwrap() > 10_000));
            let size = path.metadata().unwrap().len();
            assert!(size < last_size);
            last_size = size;
        }
    }
}
