pub mod backend;
pub mod command;
pub mod engine;

#[cfg(test)]
mod tests {
    use piano_core::types::{MidiPitch, Velocity};

    use crate::backend::{FallbackPianoBackend, SoundGenerator};
    use crate::command::AudioCommand;

    #[test]
    fn fallback_synth_generates_audio_and_decays_after_release() {
        let mut synth = FallbackPianoBackend::new(48_000);
        synth.handle_command(AudioCommand::NoteOn {
            channel: 0,
            pitch: MidiPitch::new(60).unwrap(),
            velocity: Velocity::new(110),
        });

        let mut left = vec![0.0_f32; 1024];
        let mut right = vec![0.0_f32; 1024];
        synth.render_stereo(&mut left, &mut right);

        let peak_active = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak_active > 0.05, "expected audible waveform on NoteOn");

        // Release and render ~1 second of silence tail
        synth.handle_command(AudioCommand::NoteOff {
            channel: 0,
            pitch: MidiPitch::new(60).unwrap(),
        });
        for _ in 0..48 {
            synth.render_stereo(&mut left, &mut right);
        }

        let peak_tail = left.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak_tail < 0.01, "expected voice to decay cleanly after NoteOff");
    }
}