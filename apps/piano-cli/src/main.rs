use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use piano_core::chord::build_chord_gates;
use piano_ingest::midi::MidiIngestor;
use piano_ingest::{IngestionSource, TrackIngestor};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 || args[1] != "inspect" {
        eprintln!("Usage: piano-cli inspect <path/to/song.mid> [--json <output.json>]");
        process::exit(1);
    }

    let midi_path = PathBuf::from(&args[2]);
    let json_out = args
        .windows(2)
        .find(|w| w[0] == "--json")
        .map(|w| PathBuf::from(&w[1]));

    let ingestor = MidiIngestor::new();
    let project = match ingestor.ingest(&IngestionSource::MidiFile(midi_path)) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Ingestion failed: {err}");
            process::exit(1);
        }
    };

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
    println!("Tracks ({}):", project.tracks.len());

    for track in &project.tracks {
        println!(
            "  [{}] {} | {:?} | {:?} | {} notes",
            track.id.0,
            track.name,
            track.instrument,
            track.role,
            track.notes.len()
        );
    }

    if let Some(out_path) = json_out {
        let json = serde_json::to_string_pretty(&project).expect("serialize SongProject");
        fs::write(&out_path, json).expect("write score.json");
        println!("Exported canonical score to {}", out_path.display());
    }
}