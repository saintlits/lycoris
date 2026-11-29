use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::Serialize;
use tauri::{AppHandle, Manager, Window};
use tauri_plugin_dialog::DialogExt;
use tempfile::NamedTempFile;

use super::{audio::append_clip, sqlite::Sqlite};

#[derive(Serialize)]
pub struct AudioExport {
    exported: usize,
    missing: usize,
}

#[tauri::command]
pub async fn export_note_audio_command(
    app_handle: AppHandle,
    window: Window,
    note_id: u64,
    file_name: String,
) -> Result<Option<AudioExport>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = Sqlite::new(app_handle.clone())
            .select_audio_paths(note_id)
            .map_err(|e| e.to_string())?;
        let audio_dir = app_handle
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?;
        let audio_dir = audio_dir.canonicalize().map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        let mut missing = 0;
        let mut clips: Vec<(PathBuf, WavSpec)> = paths
            .into_iter()
            .filter_map(|path| {
                if !seen.insert(path.clone()) {
                    return None;
                }
                match Path::new(&path).canonicalize() {
                    Ok(path)
                        if path.starts_with(&audio_dir)
                            && path.extension().and_then(|ext| ext.to_str()) == Some("wav")
                            && path.is_file() =>
                    {
                        match WavReader::open(&path) {
                            Ok(reader) if reader.duration() > 0 => Some((path, reader.spec())),
                            _ => {
                                missing += 1;
                                None
                            }
                        }
                    }
                    _ => {
                        missing += 1;
                        None
                    }
                }
            })
            .collect();

        if clips.is_empty() {
            return Err("エクスポートできる録音ファイルがありません。".into());
        }

        let Some(destination) = app_handle
            .dialog()
            .file()
            .set_parent(&window)
            .set_file_name(file_name)
            .add_filter("WAV", &["wav"])
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let destination = destination.into_path().map_err(|e| e.to_string())?;
        if destination
            .canonicalize()
            .is_ok_and(|path| clips.iter().any(|(clip, _)| clip == &path))
        {
            return Err("元の録音とは別のファイル名を指定してください。".into());
        }
        clips.sort_by_key(|(path, _)| clip_start(path));
        write_audio_wav(&destination, &clips).map_err(|e| e.to_string())?;
        Ok(Some(AudioExport {
            exported: clips.len(),
            missing,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn clip_start(path: &Path) -> Option<(i64, u32)> {
    let stem = path.file_stem()?.to_str()?;
    let stem = stem.strip_suffix("_desktop").unwrap_or(stem);
    match stem.split_once('-') {
        Some((seconds, nanos)) => Some((seconds.parse().ok()?, nanos.parse().ok()?)),
        None => Some((stem.parse().ok()?, 0)),
    }
}

fn write_audio_wav(
    destination: &Path,
    clips: &[(PathBuf, WavSpec)],
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = destination
        .parent()
        .ok_or("保存先のフォルダーを指定してください。")?;
    let spec = if clips.iter().all(|(_, spec)| *spec == clips[0].1) {
        clips[0].1
    } else {
        // A single WAV uses one format. Keep its bytes per second at or below every clip.
        WavSpec {
            channels: 1,
            sample_rate: clips
                .iter()
                .map(|(_, spec)| spec.sample_rate)
                .min()
                .unwrap(),
            bits_per_sample: clips
                .iter()
                .map(|(_, spec)| spec.bits_per_sample)
                .min()
                .unwrap(),
            sample_format: SampleFormat::Int,
        }
    };
    let file = NamedTempFile::new_in(directory)?;
    let mut writer = WavWriter::new(file.reopen()?, spec)?;
    for (path, _) in clips {
        append_clip(&mut writer, path)?;
    }
    writer.finalize()?;
    file.as_file().sync_all()?;
    file.persist(destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn export_concatenates_mixed_formats_at_source_size_or_less() {
        let dir = tempdir().unwrap();
        let first = dir.path().join("100-000000001_desktop.wav");
        let second = dir.path().join("100-000000002.wav");
        assert!(clip_start(&first) < clip_start(&second));
        assert!(clip_start(Path::new("99_desktop.wav")) < clip_start(&first));
        let desktop = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mic = WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(&first, desktop).unwrap();
        for _ in 0..48_000 {
            writer.write_sample(0.25_f32).unwrap();
        }
        writer.finalize().unwrap();
        let mut writer = WavWriter::create(&second, mic).unwrap();
        for _ in 0..16_000 {
            writer.write_sample(-8_192_i16).unwrap();
        }
        writer.finalize().unwrap();

        let output = dir.path().join("export.wav");
        write_audio_wav(&output, &[(first.clone(), desktop), (second.clone(), mic)]).unwrap();
        assert!(
            output.metadata().unwrap().len()
                < first.metadata().unwrap().len() + second.metadata().unwrap().len()
        );
        let mut reader = WavReader::open(output).unwrap();
        assert_eq!(reader.spec(), mic);
        assert_eq!(reader.duration(), 32_000);
        let samples = reader
            .samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!((i32::from(samples[8_000]) - 8_192).abs() < 20);
        assert_eq!(samples[16_000], -8_192);
        assert_eq!(samples[31_999], -8_192);
    }
}
