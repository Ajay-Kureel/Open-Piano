use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use piano_core::score::SongProject;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::stems::StemCoverTranscriber;
use crate::transcriber::{AudioBuffer, AudioTranscriber, SpectralDspTranscriber};
use crate::{IngestError, IngestionSource, TrackIngestor, TranscribeMode};

const MAX_SONG_SECONDS: usize = 600;

pub struct AudioFileIngestor {
    cover_transcriber: Arc<dyn AudioTranscriber>,
    solo_transcriber: Arc<dyn AudioTranscriber>,
}

impl AudioFileIngestor {
    pub fn new(
        cover_transcriber: Arc<dyn AudioTranscriber>,
        solo_transcriber: Arc<dyn AudioTranscriber>,
    ) -> Self {
        Self {
            cover_transcriber,
            solo_transcriber,
        }
    }

    pub fn with_defaults() -> Self {
        Self::new(
            Arc::new(StemCoverTranscriber::new()),
            Arc::new(SpectralDspTranscriber::new()),
        )
    }

    pub fn ingest_path(
        &self,
        path: &Path,
        mode: TranscribeMode,
        title_override: Option<&str>,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        on_progress(0.15, "Decoding stereo audio...");
        let mut buffer = decode_stereo_audio(path)?;
        if let Some(title) = title_override
            && !title.trim().is_empty()
        {
            buffer.title = title.trim().to_string();
        }
        on_progress(0.32, "Audio decoded — starting cover pipeline...");

        match mode {
            TranscribeMode::FullSongAiCover => {
                self.cover_transcriber.transcribe(&buffer, on_progress)
            }
            TranscribeMode::SoloInstrumentFast => {
                self.solo_transcriber.transcribe(&buffer, on_progress)
            }
        }
    }
}

impl Default for AudioFileIngestor {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl TrackIngestor for AudioFileIngestor {
    fn supports(&self, source: &IngestionSource) -> bool {
        matches!(source, IngestionSource::AudioFile { .. })
    }

    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        self.ingest_with_progress(source, &mut |_, _| {})
    }

    fn ingest_with_progress(
        &self,
        source: &IngestionSource,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        let IngestionSource::AudioFile { path, mode } = source else {
            return Err(IngestError::UnsupportedSource);
        };
        self.ingest_path(path, *mode, None, on_progress)
    }
}

pub fn decode_stereo_audio(path: &Path) -> Result<AudioBuffer, IngestError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| IngestError::AudioDecode(e.to_string()))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| IngestError::AudioDecode("no supported audio track found".into()))?;

    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| IngestError::AudioDecode(e.to_string()))?;

    let mut sample_rate: Option<u32> = track.codec_params.sample_rate;
    let mut left: Vec<f32> = Vec::new();
    let mut right: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(IngestError::AudioDecode(e.to_string())),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(IngestError::AudioDecode(e.to_string())),
        };

        let spec = *decoded.spec();
        let sr = sample_rate.get_or_insert(spec.rate);
        let max_frames = (*sr as usize).saturating_mul(MAX_SONG_SECONDS);
        let ch_count = spec.channels.count().max(1);

        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);

        for frame in buf.samples().chunks(ch_count) {
            if left.len() >= max_frames {
                break;
            }
            let l = frame[0];
            let r = if ch_count > 1 { frame[1] } else { l };
            left.push(l);
            right.push(r);
        }

        if left.len() >= max_frames {
            break;
        }
    }

    if left.is_empty() {
        return Err(IngestError::AudioDecode(
            "decoded zero audio samples".into(),
        ));
    }

    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Song")
        .replace('_', " ");

    Ok(AudioBuffer {
        title,
        sample_rate: sample_rate.unwrap_or(44_100),
        left,
        right,
    })
}