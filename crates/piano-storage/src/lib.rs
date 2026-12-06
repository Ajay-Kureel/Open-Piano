use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use piano_core::practice::song_end_tick;
use piano_core::score::SongProject;
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("score serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("song id {0} not found in library")]
    NotFound(i64),
}

#[derive(Debug, Clone)]
pub struct SongSummary {
    pub id: i64,
    pub title: String,
    pub source_kind: String,
    pub note_count: usize,
    pub duration_secs: f64,
    pub best_accuracy: f64,
    pub best_streak: u32,
    pub play_count: u32,
}

pub struct SongLibrary {
    conn: Connection,
    db_path: Option<PathBuf>,
}

impl SongLibrary {
    /// Opens (or creates) the user's persistent SQLite song library in the OS app-data folder.
    pub fn open_default() -> Result<Self, StorageError> {
        let dir = ProjectDirs::from("org", "open-piano", "OpenPiano")
            .map(|p| p.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".open-piano-data"));
        fs::create_dir_all(&dir)?;
        Self::open_path(&dir.join("library.db"))
    }

    pub fn open_path(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let lib = Self {
            conn,
            db_path: Some(path.to_path_buf()),
        };
        lib.init_schema()?;
        Ok(lib)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        let lib = Self {
            conn,
            db_path: None,
        };
        lib.init_schema()?;
        Ok(lib)
    }

    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    fn init_schema(&self) -> Result<(), StorageError> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS songs (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 title TEXT NOT NULL,
                 source_kind TEXT NOT NULL,
                 note_count INTEGER NOT NULL,
                 duration_secs REAL NOT NULL,
                 project_json TEXT NOT NULL,
                 best_accuracy REAL NOT NULL DEFAULT 0.0,
                 best_streak INTEGER NOT NULL DEFAULT 0,
                 play_count INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_songs_updated ON songs(updated_at DESC);",
        )?;
        Ok(())
    }

    /// Saves a `SongProject` (updating in place if an entry with the same title + source exists).
    pub fn save_project(
        &self,
        project: &SongProject,
        source_kind: &str,
    ) -> Result<i64, StorageError> {
        let note_count: usize = project.tracks.iter().map(|t| t.notes.len()).sum();
        let end_tick = song_end_tick(project);
        let duration_secs = project.tempo_map.tick_to_us(end_tick) as f64 / 1_000_000.0;
        let json = serde_json::to_string(project)?;
        let now = unix_now_secs();

        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM songs WHERE title = ?1 AND source_kind = ?2 LIMIT 1",
                params![project.title, source_kind],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE songs
                 SET note_count = ?1, duration_secs = ?2, project_json = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![note_count as i64, duration_secs, json, now, id],
            )?;
            Ok(id)
        } else {
            self.conn.execute(
                "INSERT INTO songs (title, source_kind, note_count, duration_secs, project_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    project.title,
                    source_kind,
                    note_count as i64,
                    duration_secs,
                    json,
                    now
                ],
            )?;
            Ok(self.conn.last_insert_rowid())
        }
    }

    pub fn list_songs(&self) -> Result<Vec<SongSummary>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, source_kind, note_count, duration_secs, best_accuracy, best_streak, play_count
             FROM songs
             ORDER BY updated_at DESC, id DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(SongSummary {
                id: row.get(0)?,
                title: row.get(1)?,
                source_kind: row.get(2)?,
                note_count: row.get::<_, i64>(3)?.max(0) as usize,
                duration_secs: row.get(4)?,
                best_accuracy: row.get(5)?,
                best_streak: row.get::<_, i64>(6)?.max(0) as u32,
                play_count: row.get::<_, i64>(7)?.max(0) as u32,
            })
        })?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn load_project(&self, id: i64) -> Result<SongProject, StorageError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT project_json FROM songs WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;

        let json = json.ok_or(StorageError::NotFound(id))?;
        let project: SongProject = serde_json::from_str(&json)?;
        Ok(project)
    }

    /// Records a practice attempt, preserving each song's all-time best accuracy and streak.
    pub fn record_practice(
        &self,
        id: i64,
        accuracy_percent: f64,
        best_streak: u32,
    ) -> Result<(), StorageError> {
        let now = unix_now_secs();
        let updated = self.conn.execute(
            "UPDATE songs
             SET best_accuracy = MAX(best_accuracy, ?1),
                 best_streak = MAX(best_streak, ?2),
                 play_count = play_count + 1,
                 updated_at = ?3
             WHERE id = ?4",
            params![accuracy_percent, best_streak as i64, now, id],
        )?;
        if updated == 0 {
            return Err(StorageError::NotFound(id));
        }
        Ok(())
    }

    pub fn delete_song(&self, id: i64) -> Result<(), StorageError> {
        self.conn
            .execute("DELETE FROM songs WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use piano_core::score::{Hand, InstrumentProfile, NoteEvent, TimeSignature, Track, TrackRole};
    use piano_core::tempo::TempoMap;
    use piano_core::types::{MidiPitch, NoteId, TrackId, Velocity};

    use super::*;

    fn sample_project() -> SongProject {
        SongProject {
            title: "Nocturne Study".into(),
            ppq: 480,
            tempo_map: TempoMap::new(480, vec![]),
            time_signatures: vec![TimeSignature {
                tick: 0,
                numerator: 4,
                denominator: 4,
            }],
            tracks: vec![Track {
                id: TrackId(0),
                name: "Right Hand".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: vec![NoteEvent {
                    id: NoteId(1),
                    pitch: MidiPitch::new(60).unwrap(),
                    start_tick: 480,
                    duration_ticks: 480,
                    velocity: Velocity::new(96),
                    hand: Hand::Right,
                    finger: None,
                }],
            }],
        }
    }

    #[test]
    fn save_list_load_practice_and_delete_roundtrip() {
        let lib = SongLibrary::open_in_memory().expect("in-memory sqlite");
        let id = lib.save_project(&sample_project(), "MIDI").expect("save");

        // Re-saving same title + source updates in place without duplicating
        let id2 = lib.save_project(&sample_project(), "MIDI").expect("upsert");
        assert_eq!(id, id2);

        lib.record_practice(id, 92.5, 14).expect("record high");
        lib.record_practice(id, 70.0, 5).expect("record lower");

        let list = lib.list_songs().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].play_count, 2);
        assert!((list[0].best_accuracy - 92.5).abs() < 0.01);
        assert_eq!(list[0].best_streak, 14);

        let loaded = lib.load_project(id).expect("load");
        assert_eq!(loaded.title, "Nocturne Study");
        assert_eq!(loaded.tracks[0].notes.len(), 1);

        lib.delete_song(id).expect("delete");
        assert!(lib.list_songs().expect("list empty").is_empty());
    }
}