// crates/piano-ingest/src/lib.rs
pub mod midi;

use std::path::PathBuf;
use piano_core::score::SongProject;
use thiserror::Error;

#[derive(Debug, Clone)]
pub enum IngestionSource {
    MidiFile(PathBuf),
    TextNotes(String),      // Phase 2
    AudioFile(PathBuf),     // Phase 4
    YouTubeUrl(String),     // Phase 4
}

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("unsupported source for this ingestor")]
    UnsupportedSource,
    #[error("failed to read input: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid MIDI data: {0}")]
    InvalidMidi(String),
}

pub trait TrackIngestor: Send + Sync {
    fn supports(&self, source: &IngestionSource) -> bool;
    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError>;
}