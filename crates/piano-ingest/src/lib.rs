pub mod arranger;
pub mod audio_file;
pub mod midi;
pub mod notes_text;
pub mod stems;
pub mod transcriber;
pub mod youtube;
pub mod extractor;
pub mod midi_export;
use std::path::PathBuf;
use std::sync::Arc;

use piano_core::score::SongProject;
use thiserror::Error;

use crate::audio_file::AudioFileIngestor;
use crate::extractor::{BasicPitchExtractor, SoloNeuralTranscriber};
use crate::midi::MidiIngestor;
use crate::notes_text::TextNotesIngestor;
use crate::stems::StemCoverTranscriber;
use crate::transcriber::AudioTranscriber;
use crate::youtube::YouTubeIngestor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscribeMode {
    /// Full mixed song -> HTDemucs AI stem split (drops drums) -> Two-Hand Piano Cover Arranger.
    FullSongAiCover,
    /// Fast path for solo piano / clean single-instrument recordings.
    SoloInstrumentFast,
}

#[derive(Debug, Clone)]
pub enum IngestionSource {
    MidiFile(PathBuf),
    TextNotes(String),
    AudioFile { path: PathBuf, mode: TranscribeMode },
    YouTubeUrl { url: String, mode: TranscribeMode },
}

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("unsupported source for this ingestor")]
    UnsupportedSource,
    #[error("failed to read input: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid MIDI data: {0}")]
    InvalidMidi(String),
    #[error("invalid piano notes syntax: {0}")]
    InvalidNotes(String),
    #[error("failed to decode audio: {0}")]
    AudioDecode(String),
    #[error("external tool error: {0}")]
    ExternalTool(String),
    #[error("transcription failed: {0}")]
    TranscriptionFailed(String),
}

pub trait TrackIngestor: Send + Sync {
    fn supports(&self, source: &IngestionSource) -> bool;
    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError>;

    fn ingest_with_progress(
        &self,
        source: &IngestionSource,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        on_progress(0.1, "Loading track...");
        let res = self.ingest(source)?;
        on_progress(1.0, "Ready");
        Ok(res)
    }
}

pub struct IngestRouter {
    ingestors: Vec<Box<dyn TrackIngestor>>,
}

impl IngestRouter {
    pub fn with_transcribers(
        cover: Arc<dyn AudioTranscriber>,
        solo: Arc<dyn AudioTranscriber>,
    ) -> Self {
        Self {
            ingestors: vec![
                Box::new(MidiIngestor::new()),
                Box::new(TextNotesIngestor::new()),
                Box::new(AudioFileIngestor::new(Arc::clone(&cover), Arc::clone(&solo))),
                Box::new(YouTubeIngestor::new(cover, solo)),
            ],
        }
    }

    pub fn register(&mut self, ingestor: Box<dyn TrackIngestor>) {
        self.ingestors.push(ingestor);
    }

    pub fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        self.ingest_with_progress(source, &mut |_, _| {})
    }

    pub fn ingest_with_progress(
        &self,
        source: &IngestionSource,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        for ingestor in &self.ingestors {
            if ingestor.supports(source) {
                return ingestor.ingest_with_progress(source, on_progress);
            }
        }
        Err(IngestError::UnsupportedSource)
    }

    pub fn default_router() -> Self {
        let extractor = BasicPitchExtractor::new_or_fallback();
        let cover: Arc<dyn AudioTranscriber> =
            Arc::new(StemCoverTranscriber::with_extractor(Arc::clone(&extractor)));
        let solo: Arc<dyn AudioTranscriber> = Arc::new(SoloNeuralTranscriber::new(extractor));
        Self::with_transcribers(cover, solo)
    }
}