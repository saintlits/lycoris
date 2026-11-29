use std::{
    fs::File,
    io::BufWriter,
    sync::{Arc, Mutex},
};

use chrono::Local;
use hound::{SampleFormat, WavSpec, WavWriter};

use super::audio::pcm_sample;

pub struct Writer {}

type WavWriterHandle = Arc<Mutex<Option<(WavWriter<BufWriter<File>>, String)>>>;

impl Writer {
    pub fn build(path: &str, spec: WavSpec) -> (WavWriter<BufWriter<File>>, String) {
        (WavWriter::create(path, spec).unwrap(), path.to_string())
    }

    pub fn wav_spec_from_config(config: &cpal::SupportedStreamConfig) -> WavSpec {
        WavSpec {
            channels: 1,
            sample_rate: config.sample_rate().0 as _,
            bits_per_sample: (config.sample_format().sample_size() * 8) as _,
            sample_format: Self::sample_format(config.sample_format()),
        }
    }

    pub fn clip_name(desktop: bool) -> String {
        let now = Local::now();
        let source = if desktop { "_desktop" } else { "" };
        format!(
            "{}-{:09}{source}.wav",
            now.timestamp(),
            now.timestamp_subsec_nanos()
        )
    }

    pub fn write_input_data<T: cpal::Sample>(input: &[T], channels: u16, writer: &WavWriterHandle) {
        if let Ok(mut guard) = writer.try_lock() {
            if let Some((writer, _)) = guard.as_mut() {
                let spec = writer.spec();
                let channels = usize::from(channels);
                let mut silence_passed = false;
                for frame in input.chunks_exact(channels) {
                    let sample =
                        frame.iter().map(|sample| sample.to_f32()).sum::<f32>() / channels as f32;
                    silence_passed |= sample.abs() > 0.01;
                    if silence_passed {
                        match spec.sample_format {
                            SampleFormat::Float => writer.write_sample(sample).ok(),
                            SampleFormat::Int => writer
                                .write_sample(pcm_sample(sample, spec.bits_per_sample))
                                .ok(),
                        };
                    }
                }
            }
        }
    }

    fn sample_format(format: cpal::SampleFormat) -> hound::SampleFormat {
        match format {
            cpal::SampleFormat::U16 => hound::SampleFormat::Int,
            cpal::SampleFormat::I16 => hound::SampleFormat::Int,
            cpal::SampleFormat::F32 => hound::SampleFormat::Float,
        }
    }
}
