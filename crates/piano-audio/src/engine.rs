use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, OutputCallbackInfo, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};
use thiserror::Error;

use crate::backend::{BackendError, FallbackPianoBackend, SoundFontBackend, SoundGenerator};
use crate::command::AudioCommand;

const COMMAND_QUEUE_CAPACITY: usize = 2048;
const SCRATCH_CHUNK_FRAMES: usize = 1024;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no default audio output device available")]
    NoOutputDevice,
    #[error("unsupported hardware sample format: {0:?}")]
    UnsupportedSampleFormat(SampleFormat),
    #[error("audio device error: {0}")]
    Cpal(#[from] cpal::Error),
    #[error("synthesizer backend error: {0}")]
    Backend(#[from] BackendError),
}

/// Thread-safe handle used by the UI, InputHub, and LessonController to push real-time audio events.
pub struct AudioHandle {
    producer: Producer<AudioCommand>,
    sample_rate: u32,
    frames_rendered: Arc<AtomicU64>,
}

impl AudioHandle {
    /// Wait-free push into the audio ring buffer. Never blocks the caller or audio thread.
    pub fn send(&mut self, cmd: AudioCommand) -> bool {
        self.producer.push(cmd).is_ok()
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Monotonic audio-hardware frame counter (foundation for Phase 2 A/V sync).
    pub fn frames_rendered(&self) -> u64 {
        self.frames_rendered.load(Ordering::Acquire)
    }

    pub fn elapsed_us(&self) -> u64 {
        let frames = self.frames_rendered() as u128;
        ((frames * 1_000_000) / self.sample_rate as u128) as u64
    }
}

/// Owns the live `cpal` output stream. Keep this alive for the lifetime of audio playback.
pub struct AudioEngine {
    _stream: Stream,
    sample_rate: u32,
    device_name: String,
}

impl AudioEngine {
    /// Starts the real-time audio stream using a `.sf2` SoundFont if provided,
    /// or falls back to the built-in pure-Rust polyphonic piano synthesizer.
    pub fn start(sf2_path: Option<&Path>) -> Result<(Self, AudioHandle), AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice)?;

        let device_name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "Default Output".to_string());

        let supported_config = device.default_output_config()?;
        let sample_format = supported_config.sample_format();
        let config: StreamConfig = supported_config.into();
        let sample_rate = config.sample_rate;

        let generator: Box<dyn SoundGenerator> = match sf2_path {
            Some(path) => Box::new(SoundFontBackend::from_sf2_file(path, sample_rate)?),
            None => Box::new(FallbackPianoBackend::new(sample_rate)),
        };

        let (producer, consumer) = RingBuffer::<AudioCommand>::new(COMMAND_QUEUE_CAPACITY);
        let frames_rendered = Arc::new(AtomicU64::new(0));

        let stream = match sample_format {
            SampleFormat::F32 => {
                Self::build_typed_stream::<f32>(&device, config, generator, consumer, &frames_rendered)?
            }
            SampleFormat::I16 => {
                Self::build_typed_stream::<i16>(&device, config, generator, consumer, &frames_rendered)?
            }
            SampleFormat::I32 => {
                Self::build_typed_stream::<i32>(&device, config, generator, consumer, &frames_rendered)?
            }
            SampleFormat::U16 => {
                Self::build_typed_stream::<u16>(&device, config, generator, consumer, &frames_rendered)?
            }
            other => return Err(AudioError::UnsupportedSampleFormat(other)),
        };

        // Explicit play() is mandatory across all backends in cpal 0.18
        stream.play()?;

        let handle = AudioHandle {
            producer,
            sample_rate,
            frames_rendered,
        };
        let engine = Self {
            _stream: stream,
            sample_rate,
            device_name,
        };

        Ok((engine, handle))
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    fn build_typed_stream<T>(
        device: &cpal::Device,
        config: StreamConfig,
        mut generator: Box<dyn SoundGenerator>,
        mut consumer: Consumer<AudioCommand>,
        frames_rendered: &Arc<AtomicU64>,
    ) -> Result<Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32>,
    {
        let channels = config.channels as usize;
        let frames_counter = Arc::clone(frames_rendered);

        // Pre-allocated once before audio thread starts -> zero runtime allocations
        let mut scratch_left = vec![0.0_f32; SCRATCH_CHUNK_FRAMES];
        let mut scratch_right = vec![0.0_f32; SCRATCH_CHUNK_FRAMES];
        let mut master_volume = 0.85_f32;

        let err_fn = |err: cpal::Error| {
            eprintln!("[piano-audio] stream error: {err}");
        };

        device.build_output_stream(
            config,
            move |output: &mut [T], _info: &OutputCallbackInfo| {
                // 1. Wait-free drain of pending commands
                while let Ok(cmd) = consumer.pop() {
                    if let AudioCommand::SetMasterVolume(vol) = cmd {
                        master_volume = vol.clamp(0.0, 1.5);
                    } else {
                        generator.handle_command(cmd);
                    }
                }

                // 2. Render in bounded chunks so we never allocate even for huge OS buffers
                let total_frames = output.len() / channels.max(1);
                let mut frame_offset = 0;

                while frame_offset < total_frames {
                    let chunk = (total_frames - frame_offset).min(SCRATCH_CHUNK_FRAMES);
                    let left = &mut scratch_left[..chunk];
                    let right = &mut scratch_right[..chunk];

                    left.fill(0.0);
                    right.fill(0.0);
                    generator.render_stereo(left, right);

                    for i in 0..chunk {
                        let base = (frame_offset + i) * channels;
                        let l = (left[i] * master_volume).clamp(-1.0, 1.0);
                        let r = (right[i] * master_volume).clamp(-1.0, 1.0);

                        if channels == 1 {
                            output[base] = T::from_sample((l + r) * 0.5);
                        } else {
                            output[base] = T::from_sample(l);
                            output[base + 1] = T::from_sample(r);
                            for extra in 2..channels {
                                output[base + extra] = T::from_sample(0.0);
                            }
                        }
                    }

                    frame_offset += chunk;
                }

                frames_counter.fetch_add(total_frames as u64, Ordering::Release);
            },
            err_fn,
            None,
        )
    }
}