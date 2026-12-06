use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use piano_core::score::SongProject;
use stem_splitter_core::{SplitOptions, ensure_model, set_download_progress_callback, split_file};

use crate::IngestError;
use crate::arranger::{PianoArranger, StemNoteBundle};
use crate::audio_file::decode_stereo_audio;
use crate::extractor::{SpectralStemExtractor, StemNoteExtractor, StemRole};
use crate::transcriber::{AudioBuffer, AudioTranscriber};

pub const DEFAULT_STEM_MODEL: &str = "htdemucs_ort_v1";

/// Explicitly downloads, SHA-256 verifies, and caches the HTDemucs ONNX model (~200 MB).
pub fn prefetch_htdemucs_model<F>(on_progress: F) -> Result<(), IngestError>
where
    F: Fn(u64, u64) + Send + Sync + 'static,
{
    set_download_progress_callback(on_progress);
    ensure_model(DEFAULT_STEM_MODEL, None)
        .map_err(|e| IngestError::ExternalTool(format!("model download failed: {e}")))?;
    Ok(())
}

/// Pure-Rust Full-Song Piano Cover Pipeline:
/// 1. HTDemucs ONNX 4-stem separation (vocals / drums / bass / other)
/// 2. Discards drums completely
/// 3. Role-specific note extraction per stem (ready for Basic Pitch swap in Step 4B.2)
/// 4. Musical two-hand arrangement via `PianoArranger`
pub struct StemCoverTranscriber {
    extractor: Arc<dyn StemNoteExtractor>,
}

impl StemCoverTranscriber {
    pub fn new() -> Self {
        Self::with_extractor(Arc::new(SpectralStemExtractor))
    }

    pub fn with_extractor(extractor: Arc<dyn StemNoteExtractor>) -> Self {
        Self { extractor }
    }
}

impl Default for StemCoverTranscriber {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioTranscriber for StemCoverTranscriber {
    fn name(&self) -> &'static str {
        "Full Song -> Piano Cover (AI HTDemucs Stems)"
    }

    fn transcribe(
        &self,
        audio: &AudioBuffer,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let work_dir = std::env::temp_dir()
            .join("open-piano-stems")
            .join(format!("job_{stamp}"));
        let stems_dir = work_dir.join("stems");
        fs::create_dir_all(&stems_dir)?;

        struct TempGuard(PathBuf);
        impl Drop for TempGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = TempGuard(work_dir.clone());

        on_progress(0.38, "Preparing clean stereo WAV for HTDemucs...");
        let input_wav = work_dir.join("input.wav");
        write_stereo_wav_16bit(&input_wav, audio.sample_rate, &audio.left, &audio.right)?;

        on_progress(
            0.42,
            "Running HTDemucs AI stem separation (downloads model on 1st run)...",
        );

        let opts = SplitOptions {
            output_dir: stems_dir.to_string_lossy().into_owned(),
            ..SplitOptions::default()
        };

        let input_str = input_wav.to_string_lossy();
        let split = split_file(&input_str, opts)
            .map_err(|e| IngestError::TranscriptionFailed(format!("HTDemucs failed: {e}")))?;

        // Drums stem (`split.drums_path`) is intentionally discarded!
        on_progress(0.72, "Extracting melody from isolated vocals stem...");
        let vocals_buf = decode_stereo_audio(Path::new(&split.vocals_path))?;
        let (vocals_notes, vocals_bpm) = self.extractor.extract_stem_notes(
            &vocals_buf.to_mono(),
            vocals_buf.sample_rate,
            StemRole::Vocals,
            0.72,
            0.80,
            "Transcribing isolated vocal melody...",
            on_progress,
        )?;

        on_progress(0.80, "Extracting root bassline from isolated bass stem...");
        let bass_buf = decode_stereo_audio(Path::new(&split.bass_path))?;
        let (bass_notes, bass_bpm) = self.extractor.extract_stem_notes(
            &bass_buf.to_mono(),
            bass_buf.sample_rate,
            StemRole::Bass,
            0.80,
            0.87,
            "Transcribing isolated bass stem...",
            on_progress,
        )?;

        on_progress(0.87, "Extracting chords from isolated harmony stem...");
        let other_buf = decode_stereo_audio(Path::new(&split.other_path))?;
        let (harmony_notes, other_bpm) = self.extractor.extract_stem_notes(
            &other_buf.to_mono(),
            other_buf.sample_rate,
            StemRole::Harmony,
            0.87,
            0.94,
            "Transcribing isolated harmony stem...",
            on_progress,
        )?;

        if vocals_notes.is_empty() && bass_notes.is_empty() && harmony_notes.is_empty() {
            return Err(IngestError::TranscriptionFailed(
                "separated stems contained no detectable tonal notes".into(),
            ));
        }

        // Prefer bass/harmony rhythm pulse for BPM, falling back to vocal BPM
        let bpm = if !bass_notes.is_empty() {
            bass_bpm
        } else if !harmony_notes.is_empty() {
            other_bpm
        } else {
            vocals_bpm
        };

        on_progress(0.95, "Arranging playable two-hand piano cover...");
        let project = PianoArranger::arrange_cover(&StemNoteBundle {
            title: audio.title.clone(),
            bpm,
            vocals: vocals_notes,
            bass: bass_notes,
            harmony: harmony_notes,
        });

        on_progress(1.0, "Piano cover ready!");
        Ok(project)
    }
}

/// Pure-Rust 16-bit stereo RIFF WAV writer (zero extra crate dependencies).
fn write_stereo_wav_16bit(
    path: &Path,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
) -> Result<(), IngestError> {
    let frames = left.len().min(right.len());
    let data_bytes = (frames * 4) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);

    let file = File::create(path)?;
    let mut w = BufWriter::new(file);

    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;

    w.write_all(b"fmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&2u16.to_le_bytes())?;
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * 4).to_le_bytes())?;
    w.write_all(&4u16.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;

    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;

    for i in 0..frames {
        let l = (left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let r = (right[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&l.to_le_bytes())?;
        w.write_all(&r.to_le_bytes())?;
    }

    w.flush()?;
    Ok(())
}