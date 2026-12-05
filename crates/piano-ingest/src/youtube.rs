use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use piano_core::score::SongProject;

use crate::audio_file::AudioFileIngestor;
use crate::transcriber::AudioTranscriber;
use crate::{IngestError, IngestionSource, TrackIngestor};

pub struct YouTubeIngestor {
    audio_ingestor: AudioFileIngestor,
}

impl YouTubeIngestor {
    pub fn new(
        cover_transcriber: Arc<dyn AudioTranscriber>,
        solo_transcriber: Arc<dyn AudioTranscriber>,
    ) -> Self {
        Self {
            audio_ingestor: AudioFileIngestor::new(cover_transcriber, solo_transcriber),
        }
    }

    pub fn with_defaults() -> Self {
        Self {
            audio_ingestor: AudioFileIngestor::with_defaults(),
        }
    }
}

impl Default for YouTubeIngestor {
    fn default() -> Self {
        Self::with_defaults()
    }
}


impl TrackIngestor for YouTubeIngestor {
    fn supports(&self, source: &IngestionSource) -> bool {
        matches!(source, IngestionSource::YouTubeUrl { .. })
    }

    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        self.ingest_with_progress(source, &mut |_, _| {})
    }

    fn ingest_with_progress(
        &self,
        source: &IngestionSource,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        let IngestionSource::YouTubeUrl { url: raw_url, mode } = source else {
            return Err(IngestError::UnsupportedSource);
        };

        let url = raw_url.trim();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(IngestError::ExternalTool(
                "please paste a valid YouTube URL starting with https://".into(),
            ));
        }

        if !tool_available("yt-dlp") {
            return Err(IngestError::ExternalTool(
                "yt-dlp not found on PATH. Install via: winget install yt-dlp.yt-dlp".into(),
            ));
        }

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let job_dir = std::env::temp_dir()
            .join("open-piano-yt")
            .join(format!("job_{stamp}"));
        fs::create_dir_all(&job_dir)?;

        // Always clean up temporary downloaded media when ingestion exits
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = TempDirGuard(job_dir.clone());

        let has_ffmpeg = tool_available("ffmpeg");
        on_progress(
            0.08,
            if has_ffmpeg {
                "Downloading YouTube audio via yt-dlp + ffmpeg..."
            } else {
                "Downloading YouTube M4A audio via yt-dlp..."
            },
        );

        let out_template = job_dir.join("%(title).80s.%(ext)s");
        let mut cmd = Command::new("yt-dlp");
        cmd.arg("--no-playlist")
            .arg("--restrict-filenames")
            .arg("--no-progress");

        if has_ffmpeg {
            cmd.args(["-x", "--audio-format", "wav", "--audio-quality", "0"]);
        } else {
            cmd.args(["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/bestaudio"]);
        }

        cmd.arg("-o").arg(&out_template).arg(url);

        let output = cmd
            .output()
            .map_err(|e| IngestError::ExternalTool(format!("failed to spawn yt-dlp: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = stderr.lines().last().unwrap_or("unknown yt-dlp error").trim();
            return Err(IngestError::ExternalTool(format!("yt-dlp failed: {hint}")));
        }

        let audio_file = find_downloaded_audio(&job_dir).ok_or_else(|| {
            IngestError::ExternalTool(
                "yt-dlp finished, but no supported audio file (wav/m4a/mp3/ogg/flac) was found"
                    .into(),
            )
        })?;

        let clean_title = audio_file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("YouTube Song")
            .replace('_', " ");

        self.audio_ingestor
            .ingest_path(&audio_file, *mode, Some(&clean_title), on_progress)
    }
}

fn tool_available(binary: &str) -> bool {
    Command::new(binary)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn find_downloaded_audio(dir: &Path) -> Option<PathBuf> {
    let allowed = ["wav", "m4a", "mp3", "flac", "ogg"];
    fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if !path.is_file() {
            return None;
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        allowed.contains(&ext.as_str()).then_some(path)
    })
}