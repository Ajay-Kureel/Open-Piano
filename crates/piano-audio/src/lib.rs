pub mod backend;
pub mod command;
pub mod engine;
pub mod profiler;
pub mod sampler;

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use piano_core::types::{MidiPitch, Velocity};

    use crate::backend::{FallbackPianoBackend, SoundGenerator};
    use crate::command::AudioCommand;
    use crate::profiler::SampleProfile;
    use crate::sampler::CustomSamplerBackend;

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

    #[test]
    fn sample_profiler_detects_a4_and_trims_leading_silence() {
        let sr = 44_100;
        let mut pcm = vec![0.0_f32; 2000]; // Leading silence
        for i in 0..16_000 {
            pcm.push(0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin());
        }

        let profile = SampleProfile::from_pcm("SineA4".into(), sr, pcm.clone(), pcm)
            .expect("valid synthetic audio");

        let hz = profile.detected_hz.expect("YIN should detect 440Hz");
        assert!((hz - 440.0).abs() < 1.5, "expected ~440Hz, got {hz}");
        assert!((profile.root_midi - 69.0).abs() < 0.1);
        assert!(profile.left.len() < 16_100, "leading silence should be trimmed");
    }

    #[test]
    fn custom_sampler_transposes_octave_up_accurately() {
        let sr = 48_000;
        let pcm: Vec<f32> = (0..24_000)
            .map(|i| 0.8 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();

        let profile = SampleProfile::from_pcm("A4".into(), sr, pcm.clone(), pcm).unwrap();
        let mut sampler = CustomSamplerBackend::new(profile, sr);

        // Trigger A5 (MIDI 81 = 880 Hz, one octave above root A4 = MIDI 69)
        sampler.handle_command(AudioCommand::NoteOn {
            channel: 0,
            pitch: MidiPitch::new(81).unwrap(),
            velocity: Velocity::new(110),
        });

        let mut left = vec![0.0_f32; 4096];
        let mut right = vec![0.0_f32; 4096];
        sampler.render_stereo(&mut left, &mut right);

        // Measure upward zero-crossings in steady region [1024..3072] -> expect ~880 Hz
        let region = &left[1024..3072];
        let crossings = region
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        let est_hz = crossings as f32 * (sr as f32 / region.len() as f32);
        assert!(
            (est_hz - 880.0).abs() < 35.0,
            "expected ~880Hz for A5, got {est_hz}Hz"
        );
    }
}