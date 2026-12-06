use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::thread;
use std::time::{Duration, Instant};

use piano_audio::command::AudioCommand;
use piano_audio::engine::AudioEngine;
use piano_core::chord::build_chord_gates;
use piano_core::controller::{AutoPlayEvent, LessonController};
use piano_core::policy::LessonMode;
use piano_ingest::midi::MidiIngestor;
use piano_ingest::{IngestionSource, TrackIngestor};
use piano_input::midi_hw::{MidiHardwareAdapter, list_midi_input_ports};
use piano_input::types::{ControlChange, DeviceId, InputAction};
use std::io::{self, Write};
use piano_ingest::stems::{DEFAULT_STEM_MODEL, prefetch_htdemucs_model};
use piano_ingest::IngestRouter;
use piano_ingest::TranscribeMode;
use piano_ingest::midi_export::export_project_to_midi_file;
fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(1);
    }

    match args[1].as_str() {
        "inspect" => cmd_inspect(&args[2..]),
        "midi-ports" => cmd_midi_ports(),
        "play" => cmd_play(&args[2..]),
        "midi-jam" => cmd_midi_jam(&args[2..]),
        "download-model" => cmd_download_model(),
        "export" => cmd_export(&args[2..]),
        _ => {
            print_usage();
            eprintln!("  piano-cli export <song.mp3|url|notes.txt|in.mid> <out.mid> [--solo]");
            process::exit(1);
        }
    }
}

fn print_usage() {
    eprintln!("Usage:");
    eprintln!("  piano-cli inspect <song.mid> [--json <out.json>]");
    eprintln!("  piano-cli play <song.mid> [--sf2 <piano.sf2>] [--tempo <0.25..2.0>]");
    eprintln!("  piano-cli midi-ports");
    eprintln!("  piano-cli midi-jam <port_index> [--sf2 <piano.sf2>]");
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn cmd_inspect(args: &[String]) {
    let Some(path_str) = args.first() else {
        print_usage();
        process::exit(1);
    };
    let project = MidiIngestor::new()
        .ingest(&IngestionSource::MidiFile(PathBuf::from(path_str)))
        .unwrap_or_else(|e| {
            eprintln!("Ingestion failed: {e}");
            process::exit(1);
        });

    let max_tick = project
        .tracks
        .iter()
        .flat_map(|t| t.notes.iter())
        .map(|n| n.end_tick())
        .max()
        .unwrap_or(0);
    let duration_sec = project.tempo_map.tick_to_us(max_tick) as f64 / 1_000_000.0;
    let gates = build_chord_gates(&project, 0, 30);

    println!("Title:        {}", project.title);
    println!("PPQ:          {}", project.ppq);
    println!("Duration:     {duration_sec:.2}s ({max_tick} ticks)");
    println!("Tempo Events: {}", project.tempo_map.events().len());
    println!("Chord Gates:  {} (30ms epsilon)", gates.len());
    for track in &project.tracks {
        println!(
            "  [{}] {} | {:?} | {:?} | {} notes",
            track.id.0, track.name, track.instrument, track.role, track.notes.len()
        );
    }

    if let Some(out) = flag_value(args, "--json") {
        let json = serde_json::to_string_pretty(&project).expect("serialize SongProject");
        fs::write(&out, json).expect("write score.json");
        println!("Exported canonical score to {out}");
    }
}

fn cmd_midi_ports() {
    match list_midi_input_ports() {
        Ok(ports) if ports.is_empty() => println!("No MIDI input devices detected."),
        Ok(ports) => {
            println!("Detected MIDI input devices:");
            for p in ports {
                println!("  [{}] {}", p.index, p.name);
            }
        }
        Err(e) => eprintln!("MIDI scan failed: {e}"),
    }
}

fn cmd_play(args: &[String]) {
    let Some(path_str) = args.first() else {
        print_usage();
        process::exit(1);
    };
    let sf2 = flag_value(args, "--sf2").map(PathBuf::from);
    let tempo: f64 = flag_value(args, "--tempo")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);

    let project = MidiIngestor::new()
        .ingest(&IngestionSource::MidiFile(PathBuf::from(path_str)))
        .unwrap_or_else(|e| {
            eprintln!("Ingestion failed: {e}");
            process::exit(1);
        });

    let max_tick = project
        .tracks
        .iter()
        .flat_map(|t| t.notes.iter())
        .map(|n| n.end_tick())
        .max()
        .unwrap_or(0);

    let (engine, mut audio) = AudioEngine::start(sf2.as_deref()).unwrap_or_else(|e| {
        eprintln!("Audio startup failed: {e}");
        process::exit(1);
    });
    println!(
        "Audio: {} @ {} Hz | Playing '{}' at {:.2}x",
        engine.device_name(),
        engine.sample_rate(),
        project.title,
        tempo
    );

    let mut ctrl = LessonController::new(project, LessonMode::Demo);
    ctrl.set_tempo_multiplier(tempo);
    ctrl.play();

    let mut last = Instant::now();
    loop {
        let now = Instant::now();
        let delta_us = now.duration_since(last).as_micros() as u64;
        last = now;

        let step = ctrl.step(delta_us);
        for ev in step.auto_play_events {
            match ev {
                AutoPlayEvent::NoteOn {
                    track_id,
                    pitch,
                    velocity,
                } => {
                    audio.send(AudioCommand::NoteOn {
                        channel: (track_id.0 % 16) as u8,
                        pitch,
                        velocity,
                    });
                }
                AutoPlayEvent::NoteOff { track_id, pitch } => {
                    audio.send(AudioCommand::NoteOff {
                        channel: (track_id.0 % 16) as u8,
                        pitch,
                    });
                }
                AutoPlayEvent::AllNotesOff => {
                    audio.send(AudioCommand::AllNotesOff);
                }
            }
        }

        if step.current_tick > max_tick + 960 {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }

    // Let the final chord tail ring out cleanly
    thread::sleep(Duration::from_millis(800));
}

fn cmd_midi_jam(args: &[String]) {
    let Some(port_index) = args.first().and_then(|s| s.parse::<usize>().ok()) else {
        print_usage();
        process::exit(1);
    };
    let sf2 = flag_value(args, "--sf2").map(PathBuf::from);
    let (engine, mut audio) = AudioEngine::start(sf2.as_deref()).unwrap_or_else(|e| {
        eprintln!("Audio startup failed: {e}");
        process::exit(1);
    });

    let adapter = MidiHardwareAdapter::connect(DeviceId(1), port_index, move |event| match event.action
    {
        InputAction::NoteOn {
            pitch,
            velocity,
            channel,
        } => {
            audio.send(AudioCommand::NoteOn {
                channel,
                pitch,
                velocity,
            });
        }
        InputAction::NoteOff { pitch, channel } => {
            audio.send(AudioCommand::NoteOff { channel, pitch });
        }
        InputAction::Control(ControlChange::SustainPedal(down)) => {
            audio.send(AudioCommand::SustainPedal { channel: 0, down });
        }
        _ => {}
    })
    .unwrap_or_else(|e| {
        eprintln!("MIDI connect failed: {e}");
        process::exit(1);
    });

    println!(
        "Live MIDI Jam | Input: '{}' -> Audio: {} @ {} Hz (Press Ctrl+C to quit)",
        adapter.port_name,
        engine.device_name(),
        engine.sample_rate()
    );
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

fn cmd_download_model() {
    println!("Downloading & verifying AI stem model '{DEFAULT_STEM_MODEL}' (~200 MB)...");

    let result = prefetch_htdemucs_model(|downloaded, total| {
        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
        if total > 0 {
            let total_mb = total as f64 / (1024.0 * 1024.0);
            let pct = (downloaded as f64 / total as f64) * 100.0;
            print!("\r  Progress: {pct:5.1}% ({dl_mb:.1} / {total_mb:.1} MB)");
        } else {
            print!("\r  Downloaded: {dl_mb:.1} MB");
        }
        let _ = io::stdout().flush();
    });

    println!();
    match result {
        Ok(()) => println!("Model '{DEFAULT_STEM_MODEL}' verified and cached. Ready to split songs!"),
        Err(err) => {
            eprintln!("Download failed: {err}");
            process::exit(1);
        }
    }
}


fn cmd_export(args: &[String]) {
    if args.len() < 2 {
        print_usage();
        process::exit(1);
    }
    let input = &args[0];
    let out_path = PathBuf::from(&args[1]);
    let mode = if args.iter().any(|a| a == "--solo") {
        TranscribeMode::SoloInstrumentFast
    } else {
        TranscribeMode::FullSongAiCover
    };

    let source = if input.starts_with("http://") || input.starts_with("https://") {
        IngestionSource::YouTubeUrl {
            url: input.clone(),
            mode,
        }
    } else {
        let path = PathBuf::from(input);
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("mid" | "midi") => IngestionSource::MidiFile(path),
            Some("txt") => {
                let text = fs::read_to_string(&path).unwrap_or_else(|e| {
                    eprintln!("Failed to read notes file: {e}");
                    process::exit(1);
                });
                IngestionSource::TextNotes(text)
            }
            _ => IngestionSource::AudioFile { path, mode },
        }
    };

    let router = IngestRouter::default_router();
    let project = router
        .ingest_with_progress(&source, &mut |frac, stage| {
            println!("[{:3.0}%] {stage}", frac * 100.0);
        })
        .unwrap_or_else(|e| {
            eprintln!("Ingestion failed: {e}");
            process::exit(1);
        });

    export_project_to_midi_file(&project, &out_path, 0).unwrap_or_else(|e| {
        eprintln!("MIDI export failed: {e}");
        process::exit(1);
    });
    println!(
        "Exported '{}' ({} tracks) -> {}",
        project.title,
        project.tracks.len(),
        out_path.display()
    );
}