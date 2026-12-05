pub mod midi;
pub mod notes_text;

use std::path::PathBuf;

use piano_core::score::SongProject;
use thiserror::Error;

use crate::midi::MidiIngestor;
use crate::notes_text::TextNotesIngestor;

#[derive(Debug, Clone)]
pub enum IngestionSource {
    MidiFile(PathBuf),
    TextNotes(String),
    AudioFile(PathBuf),  // Phase 4
    YouTubeUrl(String),  // Phase 4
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
}

pub trait TrackIngestor: Send + Sync {
    fn supports(&self, source: &IngestionSource) -> bool;
    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError>;
}

/// Strategy dispatcher that routes any `IngestionSource` to the matching `TrackIngestor`.
pub struct IngestRouter {
    ingestors: Vec<Box<dyn TrackIngestor>>,
}

impl IngestRouter {
    pub fn default_router() -> Self {
        Self {
            ingestors: vec![
                Box::new(MidiIngestor::new()),
                Box::new(TextNotesIngestor::new()),
            ],
        }
    }

    pub fn register(&mut self, ingestor: Box<dyn TrackIngestor>) {
        self.ingestors.push(ingestor);
    }

    pub fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        for ingestor in &self.ingestors {
            if ingestor.supports(source) {
                return ingestor.ingest(source);
            }
        }
        Err(IngestError::UnsupportedSource)
    }
}