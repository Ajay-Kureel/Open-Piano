import subprocess
import numpy as np
from scipy.io.wavfile import write

sample_rate = 44100
duration = 1.0  # seconds
t = np.linspace(0, duration, int(sample_rate * duration), endpoint=False)

# Bell-like harmonic partials with exponential decay
fundamental = 880.0  # A5
partials = [
    (1.0, 1.0, 4.5),
    (2.0, 0.5, 6.0),
    (2.76, 0.35, 8.0),
    (5.4, 0.2, 12.0),
]

signal = np.zeros_like(t)
for ratio, amp, decay in partials:
    signal += amp * np.sin(2 * np.pi * fundamental * ratio * t) * np.exp(-decay * t)

# Normalize to 16-bit PCM
signal = signal / np.max(np.abs(signal))
audio_16bit = np.int16(signal * 32767)

write("bell_1s.wav", sample_rate, audio_16bit)

# Convert WAV to a 1-second MP3 via ffmpeg
subprocess.run(
    ["ffmpeg", "-y", "-i", "bell_1s.wav", "-t", "1", "-q:a", "2", "bell_1s.mp3"],
    check=True,
)