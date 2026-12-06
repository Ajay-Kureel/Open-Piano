mod keymap;
mod stage_view;

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Instant;

use iced::keyboard;
use iced::widget::{button, canvas, column, container, row, scrollable, slider, text, text_input};
use iced::window;
use iced::{Alignment, Element, Length, Size, Subscription, Theme};
use piano_audio::backend::{FallbackPianoBackend, SoundFontBackend};
use piano_audio::command::AudioCommand;
use piano_audio::engine::{AudioEngine, AudioHandle};
use piano_audio::profiler::SampleProfile;
use piano_audio::sampler::{CustomSamplerBackend, SamplerAdsr};
use piano_core::controller::{AutoPlayEvent, LessonController};
use piano_core::policy::{LessonMode, NoteFeedback};
use piano_core::practice::{SectionLoop, song_end_tick};
use piano_core::score::{
    Hand, InstrumentProfile, NoteEvent, SongProject, TimeSignature, Track, TrackRole,
};
use piano_core::tempo::TempoMap;
use piano_core::types::{MidiPitch, NoteId, Tick, TrackId, Velocity};
use piano_ingest::{IngestRouter, IngestionSource, TranscribeMode};
use piano_input::qwerty::{QwertyAdapter, TwoRowPianoMap};
use piano_input::types::{ControlChange, DeviceId, InputAction};
use piano_render::keyboard::{KeyboardRange, pitch_name_with_octave};
use piano_render::stage::StageConfig;
use piano_storage::{SongLibrary, SongSummary};
use piano_ingest::midi_export::{export_project_to_midi_file, sanitize_midi_filename};
use crate::keymap::iced_physical_to_piano;
use crate::stage_view::{PianoStageProgram, StageMessage};

const SAMPLE_NOTES_PRESET: &str = "TITLE: Fur Elise Intro; BPM: 105; RH: E5:0.5 D#5:0.5 E5:0.5 D#5:0.5 E5:0.5 B4:0.5 D5:0.5 C5:0.5 A4:1.5 R:0.5 C4:0.5 E4:0.5 A4:0.5 B4:1.5; LH: R:4 [A2 E3 A3]:1.5 R:2 [E2 E3 G#3]:1.5";

fn main() -> iced::Result {
    iced::application(App::boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(Theme::Dark)
        .window(window::Settings {
            size: Size::new(1360.0, 840.0),
            ..Default::default()
        })
        .run()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveToneKind {
    BuiltInPiano,
    SoundFont(String),
    CustomTone {
        name: String,
        detected_summary: String,
    },
}

enum IngestWorkerEvent {
    Progress { fraction: f32, stage: String },
    Finished(Result<SongProject, String>),
}

#[derive(Debug, Clone)]
enum Message {
    FrameTick(Instant),
    Keyboard(keyboard::Event),
    Stage(StageMessage),
    TogglePlay,
    Restart,
    SetMode(LessonMode),
    SetTempo(f64),
    ShiftOctave(i8),
    ToggleFull88,
    OpenMidiDialog,
    ExportMidiDialog,
    ToggleNotesDrawer,
    NotesDraftChanged(String),
    LoadTextNotes,
    CycleTrackRole(TrackId),
    // Phase 3: Tone Studio
    ToggleToneDrawer,
    UseBuiltInPiano,
    LoadCustomToneDialog,
    LoadSoundFontDialog,
    ShiftToneRoot(f32),
    ToggleToneLoop,
    SetAttackMs(f32),
    SetDecayMs(f32),
    SetSustainLevel(f32),
    SetReleaseMs(f32),
    // Phase 4: Audio Song & YouTube Importer
    ToggleImportDrawer,
    SetTranscribeMode(TranscribeMode),
    ImportAudioSongDialog,
    YouTubeUrlChanged(String),
    ImportYouTubeUrl,
    // Phase 5: Timeline Scrubber, A-B Loop & SQLite Library
    SeekTick(f64),
    SetLoopA,
    SetLoopB,
    ToggleLoopEnabled,
    ClearLoop,
    ToggleLibraryDrawer,
    SaveCurrentToLibrary,
    LoadLibrarySong(i64),
    DeleteLibrarySong(i64),
}

struct App {
    _audio_engine: Option<AudioEngine>,
    audio: Option<AudioHandle>,
    ingest_router: Arc<IngestRouter>,
    controller: LessonController,
    qwerty: QwertyAdapter,
    user_held: [bool; 128],
    auto_held: [bool; 128],
    last_frame: Instant,
    is_holding: bool,
    last_feedback: String,
    stage_config: StageConfig,
    audio_status: String,
    show_notes_drawer: bool,
    notes_draft: String,
    // Phase 3 Tone Studio state
    show_tone_drawer: bool,
    active_tone: ActiveToneKind,
    sampler_root_midi: f32,
    sampler_loop_sustain: bool,
    sampler_adsr: SamplerAdsr,
    // Phase 4 Audio / YouTube Import state
    show_import_drawer: bool,
    transcribe_mode: TranscribeMode,
    youtube_url_draft: String,
    pending_import_kind: String,
    ingest_rx: Option<Receiver<IngestWorkerEvent>>,
    ingest_progress: Option<(f32, String)>,
    // Phase 5 Practice & Persistence state
    library: Option<SongLibrary>,
    library_songs: Vec<SongSummary>,
    active_song_id: Option<i64>,
    show_library_drawer: bool,
    section_loop: SectionLoop,
    song_end_tick: Tick,
    session_best_streak: u32,
    session_recorded_notes: u32,
}

impl App {
    fn boot() -> Self {
        let ingest_router = Arc::new(IngestRouter::default_router());
        let project = load_initial_project(&ingest_router);
        let end_tick = song_end_tick(&project);

        let (audio_engine, audio_handle, audio_status) = match AudioEngine::start(None) {
            Ok((eng, handle)) => {
                let status = format!("{} @ {} Hz", eng.device_name(), eng.sample_rate());
                (Some(eng), Some(handle), status)
            }
            Err(err) => (None, None, format!("Audio offline: {err}")),
        };

        let (library, library_songs) = match SongLibrary::open_default() {
            Ok(lib) => {
                let songs = lib.list_songs().unwrap_or_default();
                (Some(lib), songs)
            }
            Err(err) => {
                eprintln!("[piano-storage] failed to open SQLite library: {err}");
                (None, Vec::new())
            }
        };

        Self {
            _audio_engine: audio_engine,
            audio: audio_handle,
            ingest_router,
            controller: LessonController::new(project, LessonMode::Wait),
            qwerty: QwertyAdapter::new(DeviceId(1), Box::new(TwoRowPianoMap)),
            user_held: [false; 128],
            auto_held: [false; 128],
            last_frame: Instant::now(),
            is_holding: false,
            last_feedback: "Ready — Press Play, open Library, or import any Song / MIDI".into(),
            stage_config: StageConfig::default(),
            audio_status,
            show_notes_drawer: false,
            notes_draft: SAMPLE_NOTES_PRESET.to_string(),
            show_tone_drawer: false,
            active_tone: ActiveToneKind::BuiltInPiano,
            sampler_root_midi: 60.0,
            sampler_loop_sustain: false,
            sampler_adsr: SamplerAdsr::default(),
            show_import_drawer: false,
            transcribe_mode: TranscribeMode::FullSongAiCover,
            youtube_url_draft: String::new(),
            pending_import_kind: "AI Cover".into(),
            ingest_rx: None,
            ingest_progress: None,
            library,
            library_songs,
            active_song_id: None,
            show_library_drawer: false,
            section_loop: SectionLoop::new(),
            song_end_tick: end_tick,
            session_best_streak: 0,
            session_recorded_notes: 0,
        }
    }

    fn title(&self) -> String {
        format!("Open Piano — {}", self.controller.project().title)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            window::frames().map(Message::FrameTick),
            keyboard::listen().map(Message::Keyboard),
        ])
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::FrameTick(now) => {
                if let Some(audio) = &mut self.audio {
                    audio.collect_retired();
                }
                self.poll_background_ingest();

                let delta_us = now
                    .saturating_duration_since(self.last_frame)
                    .as_micros()
                    .min(100_000) as u64;
                self.last_frame = now;

                let step = self.controller.step(delta_us);
                self.is_holding = step.is_holding;
                self.dispatch_autoplay(step.auto_play_events);
                for fb in step.feedback {
                    self.record_feedback_text(fb);
                }

                // Track peak streak during live play
                self.session_best_streak = self
                    .session_best_streak
                    .max(self.controller.stats().current_streak);
                // A-B Section Loop wrap
                if self.controller.is_playing()
                    && let Some(loop_start) = self.section_loop.should_wrap(self.controller.current_tick())
                {
                    let stop = self.controller.seek(loop_start);
                    self.dispatch_autoplay(stop);
                    self.is_holding = false;
                }
            }
            Message::Keyboard(ev) => {
                if self.show_notes_drawer || self.show_import_drawer {
                    return;
                }
                match ev {
                    keyboard::Event::KeyPressed { physical_key, .. } => {
                        if let Some(pk) = iced_physical_to_piano(physical_key)
                            && let Some(input) = self.qwerty.on_key_down(pk, 0)
                        {
                            self.handle_input_action(input.action);
                        }
                    }
                    keyboard::Event::KeyReleased { physical_key, .. } => {
                        if let Some(pk) = iced_physical_to_piano(physical_key)
                            && let Some(input) = self.qwerty.on_key_up(pk, 0)
                        {
                            self.handle_input_action(input.action);
                        }
                    }
                    _ => {}
                }
            }
            Message::Stage(stage_msg) => match stage_msg {
                StageMessage::PointerKeyDown(pitch) => {
                    self.handle_input_action(InputAction::NoteOn {
                        pitch,
                        velocity: Velocity::new(100),
                        channel: 0,
                    });
                }
                StageMessage::PointerKeyUp(pitch) => {
                    self.handle_input_action(InputAction::NoteOff { pitch, channel: 0 });
                }
            },
            Message::TogglePlay => {
                if self.controller.is_playing() {
                    let stop = self.controller.pause();
                    self.dispatch_autoplay(stop);
                    self.is_holding = false;
                    self.commit_practice_stats();
                } else {
                    self.last_frame = Instant::now();
                    self.controller.play();
                }
            }
            Message::Restart => {
                self.commit_practice_stats();
                let target = if self.section_loop.is_enabled() {
                    self.section_loop.point_a().unwrap_or(0)
                } else {
                    0
                };
                let stop = self.controller.seek(target);
                self.dispatch_autoplay(stop);
                self.is_holding = false;
            }
            Message::SetMode(mode) => {
                let stop = self.controller.set_mode(mode);
                self.dispatch_autoplay(stop);
                self.is_holding = false;
            }
            Message::SetTempo(mult) => {
                self.controller.set_tempo_multiplier(mult);
            }
            Message::ShiftOctave(delta) => {
                let next = self.controller.global_octave_shift() + delta;
                let stop = self.controller.set_global_octave_shift(next);
                self.dispatch_autoplay(stop);
            }
            Message::ToggleFull88 => {
                self.stage_config.range = if self.stage_config.range == KeyboardRange::COMPACT_61 {
                    KeyboardRange::FULL_88
                } else {
                    KeyboardRange::COMPACT_61
                };
            }
            Message::OpenMidiDialog => {
                let stop = self.controller.pause();
                self.dispatch_autoplay(stop);

                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Open MIDI Track")
                    .add_filter("MIDI Files", &["mid", "midi"])
                    .pick_file()
                {
                    self.load_source_sync(IngestionSource::MidiFile(path), "MIDI");
                }
                self.last_frame = Instant::now();
            }
            Message::ToggleNotesDrawer => {
                self.show_notes_drawer = !self.show_notes_drawer;
                if self.show_notes_drawer {
                    self.show_tone_drawer = false;
                    self.show_import_drawer = false;
                    self.show_library_drawer = false;
                    let stop = self.controller.pause();
                    self.dispatch_autoplay(stop);
                }
            }
            Message::NotesDraftChanged(val) => {
                self.notes_draft = val;
            }
            Message::LoadTextNotes => {
                let source = IngestionSource::TextNotes(self.notes_draft.clone());
                if self.load_source_sync(source, "Notes") {
                    self.show_notes_drawer = false;
                }
            }
            Message::CycleTrackRole(track_id) => {
                if let Some(current) = self
                    .controller
                    .project()
                    .tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .map(|t| t.role)
                {
                    let next = match current {
                        TrackRole::UserPractice => TrackRole::AutoPlay,
                        TrackRole::AutoPlay => TrackRole::Muted,
                        TrackRole::Muted => TrackRole::UserPractice,
                    };
                    let stop = self.controller.set_track_role(track_id, next);
                    self.dispatch_autoplay(stop);
                    self.is_holding = false;
                }
            }
            Message::ToggleToneDrawer => {
                self.show_tone_drawer = !self.show_tone_drawer;
                if self.show_tone_drawer {
                    self.show_notes_drawer = false;
                    self.show_import_drawer = false;
                    self.show_library_drawer = false;
                }
            }
            Message::UseBuiltInPiano => {
                if let Some(audio) = &mut self.audio {
                    let sr = audio.sample_rate();
                    audio.swap_generator(Box::new(FallbackPianoBackend::new(sr)));
                    self.active_tone = ActiveToneKind::BuiltInPiano;
                    self.last_feedback = "Switched to Built-In Piano".into();
                }
            }
            Message::LoadCustomToneDialog => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Select Custom Tone Audio Clip")
                    .add_filter("Audio Files", &["wav", "mp3", "flac", "ogg", "m4a"])
                    .pick_file()
                {
                    match SampleProfile::from_file(&path) {
                        Ok(profile) => {
                            let name = profile.name.clone();
                            let dur = profile.duration_secs();
                            let root = profile.root_midi;
                            let detected_summary = match profile.detected_hz {
                                Some(hz) => {
                                    let nearest = root.round().clamp(0.0, 127.0) as u8;
                                    let cents = ((root - nearest as f32) * 100.0).round() as i32;
                                    format!(
                                        "{hz:.1} Hz -> {} ({cents:+} ct) | {dur:.2}s",
                                        pitch_name_with_octave(nearest)
                                    )
                                }
                                None => format!("Unpitched -> mapped to C4 | {dur:.2}s"),
                            };

                            if let Some(audio) = &mut self.audio {
                                let sr = audio.sample_rate();
                                let backend = CustomSamplerBackend::new(profile, sr).with_settings(
                                    root,
                                    self.sampler_loop_sustain,
                                    self.sampler_adsr,
                                );
                                audio.swap_generator(Box::new(backend));
                                self.sampler_root_midi = root;
                                self.active_tone = ActiveToneKind::CustomTone {
                                    name: name.clone(),
                                    detected_summary: detected_summary.clone(),
                                };
                                self.last_feedback =
                                    format!("Custom Tone '{name}' active ({detected_summary})");
                            }
                        }
                        Err(err) => {
                            self.last_feedback = format!("Custom Tone error: {err}");
                        }
                    }
                }
                self.last_frame = Instant::now();
            }
            Message::LoadSoundFontDialog => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Load SoundFont (.sf2)")
                    .add_filter("SoundFont", &["sf2"])
                    .pick_file()
                    && let Some(audio) = &mut self.audio
                {
                    let sr = audio.sample_rate();
                    match SoundFontBackend::from_sf2_file(&path, sr) {
                        Ok(sf) => {
                            let name = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("SoundFont")
                                .to_string();
                            audio.swap_generator(Box::new(sf));
                            self.active_tone = ActiveToneKind::SoundFont(name.clone());
                            self.last_feedback = format!("Loaded SoundFont '{name}'");
                        }
                        Err(err) => {
                            self.last_feedback = format!("SoundFont error: {err}");
                        }
                    }
                }
                self.last_frame = Instant::now();
            }
            Message::ShiftToneRoot(semitones) => {
                self.sampler_root_midi = (self.sampler_root_midi + semitones).clamp(12.0, 108.0);
                self.push_sampler_options();
            }
            Message::ToggleToneLoop => {
                self.sampler_loop_sustain = !self.sampler_loop_sustain;
                self.push_sampler_options();
            }
            Message::SetAttackMs(v) => {
                self.sampler_adsr.attack_ms = v;
                self.push_sampler_adsr();
            }
            Message::SetDecayMs(v) => {
                self.sampler_adsr.decay_ms = v;
                self.push_sampler_adsr();
            }
            Message::SetSustainLevel(v) => {
                self.sampler_adsr.sustain_level = v;
                self.push_sampler_adsr();
            }
            Message::SetReleaseMs(v) => {
                self.sampler_adsr.release_ms = v;
                self.push_sampler_adsr();
            }
            Message::ToggleImportDrawer => {
                self.show_import_drawer = !self.show_import_drawer;
                if self.show_import_drawer {
                    self.show_notes_drawer = false;
                    self.show_tone_drawer = false;
                    self.show_library_drawer = false;
                }
            }
            Message::SetTranscribeMode(mode) => {
                self.transcribe_mode = mode;
            }
            Message::ImportAudioSongDialog => {
                if self.ingest_rx.is_some() {
                    return;
                }
                let stop = self.controller.pause();
                self.dispatch_autoplay(stop);

                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Import Song Audio for Transcription")
                    .add_filter("Audio Songs", &["mp3", "wav", "flac", "ogg", "m4a"])
                    .pick_file()
                {
                    let kind = match self.transcribe_mode {
                        TranscribeMode::FullSongAiCover => "AI Cover",
                        TranscribeMode::SoloInstrumentFast => "Solo AI",
                    };
                    self.start_background_ingest(
                        IngestionSource::AudioFile {
                            path,
                            mode: self.transcribe_mode,
                        },
                        kind,
                    );
                }
                self.last_frame = Instant::now();
            }
            Message::YouTubeUrlChanged(url) => {
                self.youtube_url_draft = url;
            }
            Message::ImportYouTubeUrl => {
                if self.ingest_rx.is_some() {
                    return;
                }
                let url = self.youtube_url_draft.trim().to_string();
                if url.is_empty() {
                    self.last_feedback = "Paste a YouTube song URL first".into();
                    return;
                }
                let stop = self.controller.pause();
                self.dispatch_autoplay(stop);
                let kind = match self.transcribe_mode {
                    TranscribeMode::FullSongAiCover => "YT AI Cover",
                    TranscribeMode::SoloInstrumentFast => "YT Solo AI",
                };
                self.start_background_ingest(
                    IngestionSource::YouTubeUrl {
                        url,
                        mode: self.transcribe_mode,
                    },
                    kind,
                );
            }
            // Phase 5: Timeline Scrubber, A-B Loop & Song Library
            Message::SeekTick(tick_f64) => {
                let tick = tick_f64.max(0.0).round() as Tick;
                let stop = self.controller.seek(tick);
                self.dispatch_autoplay(stop);
                self.is_holding = false;
            }
            Message::SetLoopA => {
                let cur = self.controller.current_tick();
                self.section_loop.set_a(cur);
                self.last_feedback = format!(
                    "Loop point A set at {}",
                    format_tick_mmss(self.controller.project(), cur)
                );
            }
            Message::SetLoopB => {
                let cur = self.controller.current_tick();
                self.section_loop.set_b(cur);
                if let (Some(a), Some(b)) = (self.section_loop.point_a(), self.section_loop.point_b()) {
                    self.last_feedback = format!(
                        "A-B Loop active: {} -> {}",
                        format_tick_mmss(self.controller.project(), a),
                        format_tick_mmss(self.controller.project(), b)
                    );
                }
            }
            Message::ToggleLoopEnabled => {
                self.section_loop.toggle();
            }
            Message::ClearLoop => {
                self.section_loop.clear();
                self.last_feedback = "A-B Loop cleared".into();
            }
            Message::ToggleLibraryDrawer => {
                self.show_library_drawer = !self.show_library_drawer;
                if self.show_library_drawer {
                    self.show_notes_drawer = false;
                    self.show_tone_drawer = false;
                    self.show_import_drawer = false;
                    self.refresh_library_list();
                }
            }
            Message::SaveCurrentToLibrary => {
                if let Some(lib) = &self.library {
                    match lib.save_project(self.controller.project(), "Saved") {
                        Ok(id) => {
                            self.active_song_id = Some(id);
                            self.refresh_library_list();
                            self.last_feedback = format!(
                                "Saved '{}' to Library",
                                self.controller.project().title
                            );
                        }
                        Err(err) => {
                            self.last_feedback = format!("Library save error: {err}");
                        }
                    }
                }
            }
            Message::LoadLibrarySong(id) => {
                let loaded = self.library.as_ref().map(|lib| lib.load_project(id));
                match loaded {
                    Some(Ok(project)) => {
                        self.install_project(project, Some(id));
                        self.show_library_drawer = false;
                    }
                    Some(Err(err)) => {
                        self.last_feedback = format!("Library load error: {err}");
                    }
                    None => {}
                }
            }
            Message::DeleteLibrarySong(id) => {
                if let Some(lib) = &self.library
                    && let Err(err) = lib.delete_song(id)
                {
                    self.last_feedback = format!("Delete failed: {err}");
                }
                if self.active_song_id == Some(id) {
                    self.active_song_id = None;
                }
                self.refresh_library_list();
            }

            Message::ExportMidiDialog => {
                let stop = self.controller.pause();
                self.dispatch_autoplay(stop);

                let default_name = sanitize_midi_filename(&self.controller.project().title);
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Export Standard MIDI File (.mid)")
                    .set_file_name(&default_name)
                    .add_filter("MIDI Files", &["mid"])
                    .save_file()
                {
                    match export_project_to_midi_file(
                        self.controller.project(),
                        &path,
                        self.controller.global_octave_shift(),
                    ) {
                        Ok(()) => {
                            self.last_feedback = format!("Exported MIDI to {}", path.display());
                        }
                        Err(err) => {
                            self.last_feedback = format!("MIDI export failed: {err}");
                        }
                    }
                }
                self.last_frame = Instant::now();
            }
        }
    }

    fn refresh_library_list(&mut self) {
        if let Some(lib) = &self.library {
            self.library_songs = lib.list_songs().unwrap_or_default();
        }
    }

    fn commit_practice_stats(&mut self) {
        let Some(song_id) = self.active_song_id else {
            return;
        };
        let stats = self.controller.stats();
        let total = stats.hits + stats.misses;
        if total == 0 || total == self.session_recorded_notes {
            return;
        }
        let acc = f64::from(stats.accuracy_percent());
        let streak = self.session_best_streak.max(stats.current_streak);

        if let Some(lib) = &self.library
            && lib.record_practice(song_id, acc, streak).is_ok()
        {
            self.session_recorded_notes = total;
            self.refresh_library_list();
        }
    }

    fn start_background_ingest(&mut self, source: IngestionSource, kind: &str) {
        let (tx, rx) = mpsc::channel();
        let router = Arc::clone(&self.ingest_router);
        self.pending_import_kind = kind.to_string();
        self.ingest_rx = Some(rx);
        self.ingest_progress = Some((0.05, "Starting ingestion...".into()));
        self.last_feedback = "Transcribing song in background...".into();

        thread::spawn(move || {
            let result = router
                .ingest_with_progress(&source, &mut |fraction, stage| {
                    let _ = tx.send(IngestWorkerEvent::Progress {
                        fraction,
                        stage: stage.to_string(),
                    });
                })
                .map_err(|e| e.to_string());

            let _ = tx.send(IngestWorkerEvent::Finished(result));
        });
    }

    fn poll_background_ingest(&mut self) {
        let mut finished: Option<Result<SongProject, String>> = None;
        let mut disconnected = false;

        if let Some(rx) = &self.ingest_rx {
            loop {
                match rx.try_recv() {
                    Ok(IngestWorkerEvent::Progress { fraction, stage }) => {
                        self.ingest_progress = Some((fraction, stage));
                    }
                    Ok(IngestWorkerEvent::Finished(res)) => {
                        finished = Some(res);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        if let Some(res) = finished {
            self.ingest_rx = None;
            self.ingest_progress = None;
            match res {
                Ok(project) => {
                    let saved_id = self
                        .library
                        .as_ref()
                        .and_then(|lib| lib.save_project(&project, &self.pending_import_kind).ok());
                    self.install_project(project, saved_id);
                    self.refresh_library_list();
                    self.show_import_drawer = false;
                }
                Err(err) => {
                    self.last_feedback = format!("Import failed: {err}");
                }
            }
        } else if disconnected {
            self.ingest_rx = None;
            self.ingest_progress = None;
            self.last_feedback = "Background import terminated unexpectedly".into();
        }
    }

    fn push_sampler_options(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.send(AudioCommand::SetSamplerOptions {
                root_midi: self.sampler_root_midi,
                loop_sustain: self.sampler_loop_sustain,
            });
        }
    }

    fn push_sampler_adsr(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.send(AudioCommand::SetSamplerAdsr {
                attack_ms: self.sampler_adsr.attack_ms,
                decay_ms: self.sampler_adsr.decay_ms,
                sustain_level: self.sampler_adsr.sustain_level,
                release_ms: self.sampler_adsr.release_ms,
            });
        }
    }

    fn install_project(&mut self, project: SongProject, library_id: Option<i64>) {
        self.commit_practice_stats();

        let mode = self.controller.mode();
        let tempo = self.controller.tempo_multiplier();
        let title = project.title.clone();
        let track_count = project.tracks.len();
        let note_count: usize = project.tracks.iter().map(|t| t.notes.len()).sum();
        let end_tick = song_end_tick(&project);

        self.dispatch_autoplay(vec![AutoPlayEvent::AllNotesOff]);
        self.controller = LessonController::new(project, mode);
        self.controller.set_tempo_multiplier(tempo);
        self.song_end_tick = end_tick;
        self.section_loop.clear();
        self.active_song_id = library_id;
        self.session_best_streak = 0;
        self.session_recorded_notes = 0;
        self.is_holding = false;
        self.last_frame = Instant::now();

        let cached_tag = if library_id.is_some() {
            " | Saved to Library"
        } else {
            ""
        };
        self.last_feedback =
            format!("Loaded '{title}' ({track_count} track(s), {note_count} notes){cached_tag}");
    }

    fn load_source_sync(&mut self, source: IngestionSource, kind: &str) -> bool {
        match self.ingest_router.ingest(&source) {
            Ok(project) => {
                let saved_id = self
                    .library
                    .as_ref()
                    .and_then(|lib| lib.save_project(&project, kind).ok());
                self.install_project(project, saved_id);
                self.refresh_library_list();
                true
            }
            Err(err) => {
                self.last_feedback = format!("Load error: {err}");
                false
            }
        }
    }

    fn handle_input_action(&mut self, action: InputAction) {
        match action {
            InputAction::NoteOn {
                pitch,
                velocity,
                channel,
            } => {
                self.user_held[pitch.raw() as usize] = true;
                if let Some(audio) = &mut self.audio {
                    audio.send(AudioCommand::NoteOn {
                        channel,
                        pitch,
                        velocity,
                    });
                }
                if let Some(fb) = self.controller.on_user_note_on(pitch) {
                    self.record_feedback_text(fb);
                }
            }
            InputAction::NoteOff { pitch, channel } => {
                self.user_held[pitch.raw() as usize] = false;
                if let Some(audio) = &mut self.audio {
                    audio.send(AudioCommand::NoteOff { channel, pitch });
                }
            }
            InputAction::Control(ControlChange::SustainPedal(down)) => {
                if let Some(audio) = &mut self.audio {
                    audio.send(AudioCommand::SustainPedal { channel: 0, down });
                }
            }
            InputAction::Control(ControlChange::OctaveShift(_)) => {
                self.last_feedback = format!(
                    "QWERTY base shifted: Z = {}",
                    pitch_name_with_octave(self.qwerty.base_midi_c())
                );
            }
            _ => {}
        }
    }

    fn dispatch_autoplay(&mut self, events: Vec<AutoPlayEvent>) {
        for ev in events {
            match ev {
                AutoPlayEvent::NoteOn {
                    track_id,
                    pitch,
                    velocity,
                } => {
                    self.auto_held[pitch.raw() as usize] = true;
                    if let Some(audio) = &mut self.audio {
                        audio.send(AudioCommand::NoteOn {
                            channel: (track_id.0 % 16) as u8,
                            pitch,
                            velocity,
                        });
                    }
                }
                AutoPlayEvent::NoteOff { track_id, pitch } => {
                    self.auto_held[pitch.raw() as usize] = false;
                    if let Some(audio) = &mut self.audio {
                        audio.send(AudioCommand::NoteOff {
                            channel: (track_id.0 % 16) as u8,
                            pitch,
                        });
                    }
                }
                AutoPlayEvent::AllNotesOff => {
                    self.auto_held = [false; 128];
                    if let Some(audio) = &mut self.audio {
                        audio.send(AudioCommand::AllNotesOff);
                    }
                }
            }
        }
    }

    fn record_feedback_text(&mut self, fb: NoteFeedback) {
        self.last_feedback = match fb {
            NoteFeedback::Hit {
                timing_error_ms, ..
            } => format!("Hit ({timing_error_ms:+} ms)"),
            NoteFeedback::WrongPitch { pitch } => {
                format!("Wrong key: {}", pitch_name_with_octave(pitch.raw()))
            }
            NoteFeedback::Missed { .. } => "Missed note".to_string(),
        };
    }

    fn active_tone_label(&self) -> String {
        match &self.active_tone {
            ActiveToneKind::BuiltInPiano => "Built-In Piano".into(),
            ActiveToneKind::SoundFont(name) => format!("SF2: {name}"),
            ActiveToneKind::CustomTone { name, .. } => format!("Tone: {name}"),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let mode = self.controller.mode();
        let stats = self.controller.stats();
        let tempo = self.controller.tempo_multiplier();
        let is_importing = self.ingest_rx.is_some();

        let mode_btn = |label: &'static str, target: LessonMode| {
            let style = if mode == target {
                button::primary
            } else {
                button::secondary
            };
            button(text(label).size(13))
                .style(style)
                .on_press(Message::SetMode(target))
        };

        let transport_bar = container(
            row![
                button(
                    text(if self.controller.is_playing() {
                        "Pause"
                    } else {
                        "Play"
                    })
                    .size(13)
                )
                .style(button::primary)
                .on_press(Message::TogglePlay),
                button(text("Restart").size(13))
                    .style(button::secondary)
                    .on_press(Message::Restart),
                mode_btn("Demo", LessonMode::Demo),
                mode_btn("Flow", LessonMode::Flow),
                mode_btn("Wait", LessonMode::Wait),
                text(format!("Speed {:.0}%", tempo * 100.0)).size(12),
                slider(0.25..=2.0, tempo, Message::SetTempo)
                    .step(0.05)
                    .width(85),
                button(text("Oct -").size(12))
                    .style(button::secondary)
                    .on_press(Message::ShiftOctave(-1)),
                text(format!("Oct {:+}", self.controller.global_octave_shift())).size(12),
                button(text("Oct +").size(12))
                    .style(button::secondary)
                    .on_press(Message::ShiftOctave(1)),
                button(
                    text(if self.stage_config.range == KeyboardRange::COMPACT_61 {
                        "61 Keys"
                    } else {
                        "88 Keys"
                    })
                    .size(12)
                )
                .style(button::secondary)
                .on_press(Message::ToggleFull88),
                button(text(format!("Library ({})", self.library_songs.len())).size(12))
                    .style(if self.show_library_drawer {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::ToggleLibraryDrawer),
                button(text("Open MIDI").size(12))
                    .style(button::secondary)
                    .on_press(Message::OpenMidiDialog),
                button(text("Export MIDI").size(12))
                    .style(button::secondary)
                    .on_press(Message::ExportMidiDialog),
                button(text("Import Song / YT").size(12))
                    .style(if self.show_import_drawer || is_importing {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::ToggleImportDrawer),
                button(text("Paste Notes").size(12))
                    .style(if self.show_notes_drawer {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::ToggleNotesDrawer),
                button(text("Tone Studio").size(12))
                    .style(if self.show_tone_drawer {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::ToggleToneDrawer),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([8, 10])
        .width(Length::Fill);

        // Timeline scrubber + A-B Section Loop bar
        let max_tick = self.song_end_tick.max(480);
        let cur_tick = self.controller.current_tick().min(max_tick);
        let cur_time = format_tick_mmss(self.controller.project(), cur_tick);
        let end_time = format_tick_mmss(self.controller.project(), max_tick);

        let a_label = match self.section_loop.point_a() {
            Some(a) => format!("A: {}", format_tick_mmss(self.controller.project(), a)),
            None => "Set A".into(),
        };
        let b_label = match self.section_loop.point_b() {
            Some(b) => format!("B: {}", format_tick_mmss(self.controller.project(), b)),
            None => "Set B".into(),
        };

        let timeline_bar = container(
            row![
                text(format!("{cur_time} / {end_time}")).size(12),
                slider(0.0..=(max_tick as f64), cur_tick as f64, Message::SeekTick)
                    .step(120.0)
                    .width(Length::Fill),
                button(text(a_label).size(12))
                    .style(if self.section_loop.point_a().is_some() {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::SetLoopA),
                button(text(b_label).size(12))
                    .style(if self.section_loop.point_b().is_some() {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::SetLoopB),
                button(
                    text(if self.section_loop.is_enabled() {
                        "Loop: ON"
                    } else {
                        "Loop: OFF"
                    })
                    .size(12)
                )
                .style(if self.section_loop.is_enabled() {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press_maybe(self.section_loop.is_ready().then_some(Message::ToggleLoopEnabled)),
                button(text("Clear").size(12))
                    .style(button::secondary)
                    .on_press_maybe(
                        (self.section_loop.point_a().is_some() || self.section_loop.point_b().is_some())
                            .then_some(Message::ClearLoop)
                    ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([4, 12])
        .width(Length::Fill);

        let mut track_row = row![text("Tracks:").size(12)]
            .spacing(8)
            .align_y(Alignment::Center);
        for track in &self.controller.project().tracks {
            let (role_label, style): (&str, fn(&Theme, button::Status) -> button::Style) =
                match track.role {
                    TrackRole::UserPractice => ("Practice", button::primary),
                    TrackRole::AutoPlay => ("AutoPlay", button::secondary),
                    TrackRole::Muted => ("Muted", button::danger),
                };
            track_row = track_row.push(
                button(text(format!("{}: {role_label}", track.name)).size(12))
                    .style(style)
                    .on_press(Message::CycleTrackRole(track.id)),
            );
        }

        let wait_badge = if self.is_holding {
            " | WAITING FOR KEY"
        } else {
            ""
        };
        let status_bar = container(
            row![
                track_row,
                text(format!(
                    "  |  {}  |  Hits: {}  Miss: {}  Streak: {}  Acc: {:.0}%{}  |  {}  |  {}",
                    self.active_tone_label(),
                    stats.hits,
                    stats.misses,
                    stats.current_streak,
                    stats.accuracy_percent(),
                    wait_badge,
                    self.last_feedback,
                    self.audio_status
                ))
                .size(12),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([4, 12])
        .width(Length::Fill);

        let stage_canvas = canvas(PianoStageProgram {
            project: self.controller.project(),
            current_tick: self.controller.current_tick(),
            global_octave_shift: self.controller.global_octave_shift(),
            user_held: &self.user_held,
            auto_held: &self.auto_held,
            qwerty_base_c: self.qwerty.base_midi_c(),
            config: self.stage_config,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let mut layout = column![transport_bar, timeline_bar, status_bar];

        if self.show_library_drawer {
            let header = row![
                text(format!(
                    "Saved Song Library ({} tracks) — Imported covers & MIDI files are cached here automatically",
                    self.library_songs.len()
                ))
                .size(12),
                button(text("Save Current Song").size(12))
                    .style(button::primary)
                    .on_press(Message::SaveCurrentToLibrary),
                button(text("Close").size(12))
                    .style(button::secondary)
                    .on_press(Message::ToggleLibraryDrawer),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let mut songs_list = column![].spacing(4);
            if self.library_songs.is_empty() {
                songs_list = songs_list.push(
                    text("No saved songs yet. Click 'Save Current Song' or import a MIDI / Audio / YouTube track.")
                        .size(12),
                );
            } else {
                for song in &self.library_songs {
                    let is_active = self.active_song_id == Some(song.id);
                    let mins = (song.duration_secs as u64) / 60;
                    let secs = (song.duration_secs as u64) % 60;
                    let meta = format!(
                        "[{}]  {}  |  {} notes  |  {:02}:{:02}  |  Best: {:.0}%  Streak: {}  Plays: {}",
                        song.source_kind,
                        song.title,
                        song.note_count,
                        mins,
                        secs,
                        song.best_accuracy,
                        song.best_streak,
                        song.play_count
                    );
                    songs_list = songs_list.push(
                        row![
                            button(text(if is_active { "Reload" } else { "Load" }).size(12))
                                .style(if is_active {
                                    button::primary
                                } else {
                                    button::secondary
                                })
                                .on_press(Message::LoadLibrarySong(song.id)),
                            text(meta).size(12).width(Length::Fill),
                            button(text("Delete").size(12))
                                .style(button::danger)
                                .on_press(Message::DeleteLibrarySong(song.id)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
            }

            let drawer = container(
                column![header, scrollable(songs_list).height(Length::Fixed(150.0))].spacing(6),
            )
            .padding([6, 12])
            .width(Length::Fill);

            layout = layout.push(drawer);
        }

        if self.show_import_drawer || is_importing {
            let mode_row = row![
                text("Engine:").size(12),
                button(text("Full Song -> Piano Cover (HTDemucs + Basic Pitch)").size(12))
                    .style(if self.transcribe_mode == TranscribeMode::FullSongAiCover {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press_maybe((!is_importing).then_some(Message::SetTranscribeMode(
                        TranscribeMode::FullSongAiCover
                    ))),
                button(text("Solo Instrument (Fast Basic Pitch)").size(12))
                    .style(if self.transcribe_mode == TranscribeMode::SoloInstrumentFast {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press_maybe((!is_importing).then_some(Message::SetTranscribeMode(
                        TranscribeMode::SoloInstrumentFast
                    ))),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            let mut import_controls = row![
                button(text("Import Audio File (MP3/WAV/FLAC/OGG/M4A)").size(12))
                    .style(button::primary)
                    .on_press_maybe((!is_importing).then_some(Message::ImportAudioSongDialog)),
                text_input(
                    "Paste YouTube song URL (https://www.youtube.com/watch?v=...)",
                    &self.youtube_url_draft,
                )
                .on_input(Message::YouTubeUrlChanged)
                .on_submit(Message::ImportYouTubeUrl)
                .width(Length::Fill),
                button(text(if is_importing { "Working..." } else { "Import YouTube" }).size(12))
                    .style(button::primary)
                    .on_press_maybe((!is_importing).then_some(Message::ImportYouTubeUrl)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if !is_importing {
                import_controls = import_controls.push(
                    button(text("Close").size(12))
                        .style(button::secondary)
                        .on_press(Message::ToggleImportDrawer),
                );
            }

            let mut import_col = column![mode_row, import_controls].spacing(6);
            if let Some((frac, stage)) = &self.ingest_progress {
                import_col = import_col.push(
                    text(format!("Progress: {:3.0}% — {stage}", frac * 100.0)).size(12),
                );
            }

            layout = layout.push(container(import_col).padding([6, 12]).width(Length::Fill));
        }

        if self.show_notes_drawer {
            let notes_drawer = container(
                row![
                    text_input(
                        "TITLE: My Song; BPM: 120; RH: C4 D4 E4 [C4 E4 G4]:2; LH: C3:2 G3:2",
                        &self.notes_draft,
                    )
                    .on_input(Message::NotesDraftChanged)
                    .on_submit(Message::LoadTextNotes)
                    .width(Length::Fill),
                    button(text("Load Notes").size(13))
                        .style(button::primary)
                        .on_press(Message::LoadTextNotes),
                    button(text("Close").size(13))
                        .style(button::secondary)
                        .on_press(Message::ToggleNotesDrawer),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .width(Length::Fill);

            layout = layout.push(notes_drawer);
        }

        if self.show_tone_drawer {
            let source_row = row![
                button(text("Built-In Piano").size(12))
                    .style(if matches!(self.active_tone, ActiveToneKind::BuiltInPiano) {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::UseBuiltInPiano),
                button(text("Load Custom Tone (WAV/MP3/FLAC/OGG)").size(12))
                    .style(
                        if matches!(self.active_tone, ActiveToneKind::CustomTone { .. }) {
                            button::primary
                        } else {
                            button::secondary
                        }
                    )
                    .on_press(Message::LoadCustomToneDialog),
                button(text("Load .SF2 SoundFont").size(12))
                    .style(if matches!(self.active_tone, ActiveToneKind::SoundFont(_)) {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::LoadSoundFontDialog),
                text(match &self.active_tone {
                    ActiveToneKind::CustomTone {
                        name,
                        detected_summary,
                    } => format!("Active: {name} ({detected_summary})"),
                    ActiveToneKind::SoundFont(name) => format!("SoundFont: {name}"),
                    ActiveToneKind::BuiltInPiano => {
                        "Tip: Load any short sound clip (hum, bell, synth, guitar pluck) to map across all keys"
                            .into()
                    }
                })
                .size(12),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            let mut tone_panel = column![source_row].spacing(6);

            if matches!(self.active_tone, ActiveToneKind::CustomTone { .. }) {
                let root_note = pitch_name_with_octave(
                    self.sampler_root_midi.round().clamp(0.0, 127.0) as u8,
                );
                let dsp_row = row![
                    button(text("Root -1").size(12))
                        .style(button::secondary)
                        .on_press(Message::ShiftToneRoot(-1.0)),
                    text(format!("Root: {root_note}")).size(12),
                    button(text("Root +1").size(12))
                        .style(button::secondary)
                        .on_press(Message::ShiftToneRoot(1.0)),
                    button(
                        text(if self.sampler_loop_sustain {
                            "Loop Sustain: ON"
                        } else {
                            "Loop Sustain: OFF"
                        })
                        .size(12)
                    )
                    .style(if self.sampler_loop_sustain {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press(Message::ToggleToneLoop),
                    text(format!("Atk {:.0}ms", self.sampler_adsr.attack_ms)).size(12),
                    slider(1.0..=300.0, self.sampler_adsr.attack_ms, Message::SetAttackMs)
                        .width(75),
                    text(format!("Dec {:.0}ms", self.sampler_adsr.decay_ms)).size(12),
                    slider(10.0..=1500.0, self.sampler_adsr.decay_ms, Message::SetDecayMs)
                        .width(75),
                    text(format!("Sus {:.0}%", self.sampler_adsr.sustain_level * 100.0)).size(12),
                    slider(
                        0.05..=1.0,
                        self.sampler_adsr.sustain_level,
                        Message::SetSustainLevel
                    )
                    .step(0.05_f32)
                    .width(70),
                    text(format!("Rel {:.0}ms", self.sampler_adsr.release_ms)).size(12),
                    slider(
                        20.0..=2000.0,
                        self.sampler_adsr.release_ms,
                        Message::SetReleaseMs
                    )
                    .width(75),
                ]
                .spacing(7)
                .align_y(Alignment::Center);

                tone_panel = tone_panel.push(dsp_row);
            }

            layout = layout.push(container(tone_panel).padding([6, 12]).width(Length::Fill));
        }

        layout
            .push(Element::from(stage_canvas).map(Message::Stage))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

fn format_tick_mmss(project: &SongProject, tick: Tick) -> String {
    let total_secs = project.tempo_map.tick_to_us(tick) / 1_000_000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

fn load_initial_project(router: &IngestRouter) -> SongProject {
    if let Some(arg) = env::args().nth(1) {
        let path = PathBuf::from(arg);
        if let Ok(project) = router.ingest(&IngestionSource::MidiFile(path)) {
            return project;
        }
    }

    let note = |id, pitch, start_tick, dur, hand| NoteEvent {
        id: NoteId(id),
        pitch: MidiPitch::new(pitch).unwrap(),
        start_tick,
        duration_ticks: dur,
        velocity: Velocity::new(98),
        hand,
        finger: None,
    };

    SongProject {
        title: "Built-In Two-Hand Study (C Major)".into(),
        ppq: 480,
        tempo_map: TempoMap::new(480, vec![]),
        time_signatures: vec![TimeSignature {
            tick: 0,
            numerator: 4,
            denominator: 4,
        }],
        tracks: vec![
            Track {
                id: TrackId(0),
                name: "Right Hand".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: vec![
                    note(1, 60, 480, 440, Hand::Right),
                    note(2, 62, 960, 440, Hand::Right),
                    note(3, 64, 1440, 440, Hand::Right),
                    note(4, 65, 1920, 440, Hand::Right),
                    note(5, 67, 2400, 900, Hand::Right),
                    note(6, 64, 3360, 440, Hand::Right),
                    note(7, 60, 3840, 900, Hand::Right),
                    note(8, 64, 3840, 900, Hand::Right),
                    note(9, 67, 3840, 900, Hand::Right),
                ],
            },
            Track {
                id: TrackId(1),
                name: "Left Hand".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::AutoPlay,
                octave_offset: 0,
                notes: vec![
                    note(10, 48, 480, 1800, Hand::Left),
                    note(11, 55, 2400, 1400, Hand::Left),
                    note(12, 48, 3840, 900, Hand::Left),
                ],
            },
        ],
    }
}