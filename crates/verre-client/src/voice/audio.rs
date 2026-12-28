//! Segmenting, resampling and WAV encoding, ported from `apps/web/src/lib/audioRecorder.ts`.

use std::sync::Arc;

const TARGET_RATE: u32 = 16_000;
const PREROLL_CHUNKS: usize = 4;
const TAIL_KEEP_CHUNKS: usize = 4;
const TRAILING_SILENCE_MS: f64 = 650.0;
const NATURAL_PAUSE_MS: f64 = 850.0;
const PREFERRED_SEGMENT_MS: f64 = 18_000.0;
const MAX_PAUSE_MS: f64 = 1_100.0;
const LONG_PAUSE_MS: f64 = 1_200.0;
const MAX_SEGMENT_MS: f64 = 28_000.0;
const CUT_WINDOW_MS: f64 = 10_000.0;
const OVERLAP_MS: f64 = 600.0;

/// One piece of audio ready to transcribe: 16 kHz mono 16-bit PCM WAV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSegment {
    pub wav: Vec<u8>,
    pub duration_ms: u64,
    /// A forced mid-speech cut carried overlapping boundary audio into this segment.
    pub overlapped: bool,
}

/// What is left when recording stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub audio: Option<AudioSegment>,
    /// Audio the microphone delivered, speech or not.
    pub captured_ms: u64,
    pub heard_speech: bool,
    /// Whether it ran to the moment recording stopped.
    pub complete: bool,
}

/// Turns the device's mono samples into blocks, levels and finished segments.
pub struct Recorder {
    rate: u32,
    block: usize,
    partial: Vec<f32>,
    segmenter: Segmenter,
    captured: usize,
}

impl Recorder {
    pub fn new(rate: u32) -> Self {
        let rate = rate.max(1);
        // The web reads 4096-sample blocks at 44.1 or 48 kHz; slower devices keep the duration.
        let block = if rate >= 44_100 {
            4096
        } else {
            (rate as usize * 4096 / 48_000).max(1)
        };
        Self {
            rate,
            block,
            partial: Vec::with_capacity(block),
            segmenter: Segmenter::new(rate),
            captured: 0,
        }
    }

    /// Takes samples; `level` hears each block's meter value and `segment` each finished phrase.
    pub fn push(
        &mut self,
        mut samples: &[f32],
        mut level: impl FnMut(f32),
        mut segment: impl FnMut(AudioSegment),
    ) {
        while !samples.is_empty() {
            let take = (self.block - self.partial.len()).min(samples.len());
            self.partial.extend_from_slice(&samples[..take]);
            samples = &samples[take..];
            if self.partial.len() == self.block {
                let block = std::mem::replace(&mut self.partial, Vec::with_capacity(self.block));
                let cut = self.block(block);
                level((self.segmenter.last_rms * 4.5).min(1.0));
                if let Some(cut) = cut {
                    segment(self.encode(cut));
                }
            }
        }
    }

    pub fn finish(mut self, complete: bool, segment: impl FnOnce(AudioSegment)) -> Recording {
        if !self.partial.is_empty() {
            let block = std::mem::take(&mut self.partial);
            if let Some(cut) = self.block(block) {
                segment(self.encode(cut));
            }
        }
        let audio = self.segmenter.finish().map(|rest| self.encode(rest));
        Recording {
            audio,
            captured_ms: millis(self.captured, self.rate).round() as u64,
            heard_speech: self.segmenter.heard_any_speech(),
            complete,
        }
    }

    fn block(&mut self, samples: Vec<f32>) -> Option<Segment> {
        self.captured += samples.len();
        self.segmenter.push(samples.into())
    }

    fn encode(&self, segment: Segment) -> AudioSegment {
        let merged: Vec<f32> = segment
            .chunks
            .iter()
            .flat_map(|chunk| chunk.iter().copied())
            .collect();
        AudioSegment {
            wav: encode_wav(
                &downsample(&merged, self.rate, TARGET_RATE),
                TARGET_RATE.min(self.rate),
            ),
            duration_ms: millis(merged.len(), self.rate).round() as u64,
            overlapped: segment.overlapped,
        }
    }
}

/// Averages interleaved frames into one channel.
pub fn mono(frames: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return frames.to_vec();
    }
    frames
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

fn millis(samples: usize, rate: u32) -> f64 {
    samples as f64 / f64::from(rate) * 1000.0
}

#[derive(Clone)]
struct Chunk {
    samples: Arc<[f32]>,
    rms: f32,
    speech: bool,
    /// Length of the pause ending at this chunk, counting chunks dropped from it.
    quiet_for: usize,
}

pub struct Segment {
    pub chunks: Vec<Arc<[f32]>>,
    pub overlapped: bool,
}

/// Splits a microphone stream into phrases on natural pauses, or with an overlap when speech
/// runs past the ceiling.
pub struct Segmenter {
    pub last_rms: f32,
    rate: u32,
    pending: Vec<Chunk>,
    pending_samples: usize,
    silent_run: usize,
    quiet_for: usize,
    silence_samples: usize,
    speaking: bool,
    heard_speech: bool,
    ever_heard_speech: bool,
    noise_floor: f32,
    fallback: std::collections::VecDeque<Arc<[f32]>>,
    fallback_samples: usize,
    next_overlapped: bool,
}

impl Segmenter {
    pub fn new(rate: u32) -> Self {
        Self {
            last_rms: 0.0,
            rate,
            pending: Vec::new(),
            pending_samples: 0,
            silent_run: 0,
            quiet_for: 0,
            silence_samples: 0,
            speaking: false,
            heard_speech: false,
            ever_heard_speech: false,
            noise_floor: 0.008,
            fallback: Default::default(),
            fallback_samples: 0,
            next_overlapped: false,
        }
    }

    pub fn heard_any_speech(&self) -> bool {
        self.ever_heard_speech
    }

    fn ms(&self, samples: usize) -> f64 {
        millis(samples, self.rate)
    }

    pub fn push(&mut self, samples: Arc<[f32]>) -> Option<Segment> {
        let len = samples.len();
        let sum: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
        let rms = (sum / len.max(1) as f64).sqrt() as f32;
        self.last_rms = rms;

        let onset = (self.noise_floor * 2.5).max(0.015);
        let keep_on = (self.noise_floor * 1.7).max(0.01);
        let speech = rms > if self.speaking { keep_on } else { onset };
        if speech {
            self.speaking = true;
            self.silence_samples = 0;
        } else if self.speaking {
            self.silence_samples += len;
            if self.ms(self.silence_samples) >= TRAILING_SILENCE_MS {
                self.speaking = false;
            }
        } else {
            self.noise_floor = (self.noise_floor * 0.96 + rms * 0.04).clamp(0.004, 0.035);
        }

        if !self.ever_heard_speech {
            self.fallback.push_back(samples.clone());
            self.fallback_samples += len;
            while self.ms(self.fallback_samples) > MAX_SEGMENT_MS && self.fallback.len() > 1 {
                if let Some(oldest) = self.fallback.pop_front() {
                    self.fallback_samples -= oldest.len();
                }
            }
        }
        if speech {
            self.heard_speech = true;
            self.ever_heard_speech = true;
            self.fallback.clear();
            self.fallback_samples = 0;
        }

        self.quiet_for = if speech { 0 } else { self.quiet_for + 1 };
        self.pending.push(Chunk {
            samples,
            rms,
            speech,
            quiet_for: self.quiet_for,
        });
        self.pending_samples += len;
        self.silent_run = if speech { 0 } else { self.silent_run + 1 };
        let pause_limit = if self.heard_speech {
            let long = (f64::from(self.rate) * MAX_PAUSE_MS / 1000.0 / len.max(1) as f64).ceil();
            (PREROLL_CHUNKS + TAIL_KEEP_CHUNKS).max(long as usize)
        } else {
            PREROLL_CHUNKS
        };
        if self.silent_run > pause_limit {
            let keep_head = pause_limit - PREROLL_CHUNKS;
            let at = self.pending.len() - self.silent_run + keep_head;
            let dropped = self.pending.remove(at);
            self.pending_samples -= dropped.samples.len();
            self.silent_run -= 1;
        }

        if self.heard_speech
            && !speech
            && self.ms(self.pending_samples) >= PREFERRED_SEGMENT_MS
            && self.ms(self.quiet_for * len) >= NATURAL_PAUSE_MS
            && self.silent_run >= TAIL_KEEP_CHUNKS
        {
            let back = PREROLL_CHUNKS.min(self.silent_run / 2);
            let cut = self.pending.len().saturating_sub(back).max(1);
            let overlapped = std::mem::take(&mut self.next_overlapped);
            return self.cut(cut, cut, overlapped);
        }

        if self.ms(self.pending_samples) < MAX_SEGMENT_MS {
            return None;
        }
        let (cut, forced) = self.cut_index();
        let overlapped = self.next_overlapped;
        let mut rest = cut;
        self.next_overlapped = false;
        if forced {
            let mut overlap = 0;
            while rest > 0 && self.ms(overlap) < OVERLAP_MS {
                rest -= 1;
                overlap += self.pending[rest].samples.len();
            }
            self.next_overlapped = rest < cut;
        }
        self.cut(cut, rest, overlapped)
    }

    /// Takes the chunks before `end` as a segment and keeps those from `rest` on.
    fn cut(&mut self, end: usize, rest: usize, overlapped: bool) -> Option<Segment> {
        let speech = self.pending[..end].iter().any(|chunk| chunk.speech);
        let chunks = self.pending[..end]
            .iter()
            .map(|chunk| chunk.samples.clone())
            .collect();
        self.pending.drain(..rest);
        self.pending_samples = self.pending.iter().map(|c| c.samples.len()).sum();
        self.heard_speech = self.pending.iter().any(|c| c.speech);
        self.silent_run = self.pending.iter().rev().take_while(|c| !c.speech).count();
        speech.then_some(Segment { chunks, overlapped })
    }

    /// What is left to transcribe when recording stops.
    pub fn finish(&mut self) -> Option<Segment> {
        let overlapped = std::mem::take(&mut self.next_overlapped);
        if !self.ever_heard_speech {
            return (self.ms(self.fallback_samples) >= 250.0).then(|| Segment {
                chunks: self.fallback.iter().cloned().collect(),
                overlapped: false,
            });
        }
        if !self.heard_speech {
            return None;
        }
        let trailing = self.silent_run.saturating_sub(TAIL_KEEP_CHUNKS);
        let chunks: Vec<_> = self.pending[..self.pending.len() - trailing]
            .iter()
            .map(|chunk| chunk.samples.clone())
            .collect();
        (!chunks.is_empty()).then_some(Segment { chunks, overlapped })
    }

    /// The middle of the last long pause after some speech; else the longest pause near the end;
    /// else, forced, just after the quietest chunk there.
    fn cut_index(&self) -> (usize, bool) {
        let mut last_long = 0;
        let (mut spoke, mut run) = (false, 0);
        for (index, chunk) in self.pending.iter().enumerate() {
            spoke |= chunk.speech;
            run = if chunk.speech { 0 } else { run + 1 };
            if spoke && run > 0 && self.ms(chunk.quiet_for * chunk.samples.len()) >= LONG_PAUSE_MS {
                last_long = index - run / 2;
            }
        }
        if last_long > 0 {
            return (last_long, false);
        }

        let mut start = self.pending.len();
        let mut samples = 0;
        while start > 1 && self.ms(samples) < CUT_WINDOW_MS {
            start -= 1;
            samples += self.pending[start].samples.len();
        }
        let mut best = None;
        let mut best_quiet = 0;
        let mut quietest = start;
        let mut run = 0;
        for index in start..self.pending.len() {
            let chunk = &self.pending[index];
            if chunk.rms <= self.pending[quietest].rms {
                quietest = index;
            }
            run = if chunk.speech { 0 } else { run + 1 };
            if run > 0 && chunk.quiet_for >= best_quiet {
                best_quiet = chunk.quiet_for;
                best = Some(index - run / 2);
            }
        }
        match best {
            Some(best) if self.ms(best_quiet * self.pending[start].samples.len()) >= 200.0 => {
                (best, false)
            }
            _ => ((self.pending.len() - 1).min(quietest + 1), true),
        }
    }
}

/// Hann-windowed sinc low-pass decimator, so energy above the new Nyquist does not alias.
pub fn downsample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if samples.is_empty() || from <= to {
        return samples.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let length = ((samples.len() as f64 / ratio).round() as usize).max(1);
    let cutoff = 0.45 / ratio;
    let half = ((4.0 * ratio).ceil() as isize).max(8);
    let taps = (half * 2 + 1) as usize;
    let phases = if (ratio - ratio.round()).abs() < 1e-6 {
        1
    } else {
        64
    };
    let two_pi_fc = 2.0 * std::f64::consts::PI * cutoff;
    let pi_over_half = std::f64::consts::PI / half as f64;

    let mut kernels = vec![0f32; phases * taps];
    for (p, kernel) in kernels.chunks_mut(taps).enumerate() {
        let frac = p as f64 / phases as f64;
        let mut sum = 0.0;
        for k in -half..=half {
            let dx = k as f64 - frac;
            if dx.abs() >= half as f64 {
                continue;
            }
            let sinc = if dx.abs() < 1e-6 {
                2.0 * cutoff
            } else {
                (two_pi_fc * dx).sin() / (std::f64::consts::PI * dx)
            };
            let w = sinc * 0.5 * (1.0 + (pi_over_half * dx).cos());
            kernel[(k + half) as usize] = w as f32;
            sum += w;
        }
        if sum > 0.0 {
            kernel
                .iter_mut()
                .for_each(|w| *w = (f64::from(*w) / sum) as f32);
        }
    }

    (0..length)
        .map(|index| {
            let center = index as f64 * ratio;
            let whole = center.floor();
            let phase = if phases == 1 {
                0
            } else {
                (((center - whole) * phases as f64) as usize).min(phases - 1)
            };
            let kernel = &kernels[phase * taps..(phase + 1) * taps];
            let start = whole as isize - half;
            let (mut sum, mut weight) = (0.0f64, 0.0f64);
            let mut all = true;
            for (k, w) in kernel.iter().enumerate() {
                let at = start + k as isize;
                if at < 0 || at >= samples.len() as isize {
                    all = false;
                    continue;
                }
                sum += f64::from(samples[at as usize]) * f64::from(*w);
                weight += f64::from(*w);
            }
            let value = if all {
                sum
            } else if weight > 0.0 {
                sum / weight
            } else {
                0.0
            };
            value as f32
        })
        .collect()
}

fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let scale = if clamped < 0.0 { 32768.0 } else { 32767.0 };
        wav.extend_from_slice(&((clamped * scale) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(size: usize, amplitude: f32) -> Arc<[f32]> {
        (0..size)
            .map(|i| (i as f32 * 0.15).sin() * amplitude)
            .collect()
    }

    #[test]
    fn keeps_normal_utterances_whole_and_cuts_on_a_pause_after_18_s() {
        let mut segmenter = Segmenter::new(16_000);
        for _ in 0..100 {
            assert!(segmenter.push(tone(1600, 0.2)).is_none());
        }
        for _ in 0..6 {
            assert!(segmenter.push(tone(1600, 0.001)).is_none());
        }
        for _ in 0..85 {
            assert!(segmenter.push(tone(1600, 0.2)).is_none());
        }
        let mut emitted = None;
        for _ in 0..9 {
            emitted = segmenter.push(tone(1600, 0.001)).or(emitted);
        }
        let emitted = emitted.expect("a pause cuts");
        assert!(!emitted.overlapped);
        assert!(emitted.chunks.len() >= 180);
    }

    #[test]
    fn carries_boundary_overlap_when_forced_to_cut_nonstop_speech() {
        let mut segmenter = Segmenter::new(16_000);
        let first = (0..285)
            .find_map(|_| segmenter.push(tone(1600, 0.25)))
            .expect("cut at 28 s");
        assert!(!first.overlapped);
        segmenter.push(tone(1600, 0.25));
        let tail = segmenter.finish().expect("tail");
        assert!(tail.overlapped);
        assert!(tail.chunks.len() >= 6);
    }

    #[test]
    fn a_quiet_microphone_still_sends_what_it_heard() {
        let mut recorder = Recorder::new(16_000);
        recorder.push(&vec![0.005; 16_000], |_| {}, |_| panic!("no cut"));
        let recording = recorder.finish(true, |_| panic!("no cut"));
        assert!(!recording.heard_speech);
        assert_eq!(recording.captured_ms, 1000);
        assert_eq!(recording.audio.expect("fallback").duration_ms, 1000);
        let silent = Recorder::new(48_000).finish(true, |_| {});
        assert!(silent.audio.is_none() && silent.captured_ms == 0);
    }

    #[test]
    fn records_16_khz_mono_pcm_wav_with_levels() {
        let mut recorder = Recorder::new(48_000);
        let samples: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        let mut levels = Vec::new();
        recorder.push(&samples, |level| levels.push(level), |_| {});
        assert_eq!(levels.len(), 48_000 / 4096);
        assert!(levels.iter().all(|level| *level > 0.5 && *level <= 1.0));
        let audio = recorder.finish(true, |_| {}).audio.expect("audio");
        assert_eq!(audio.duration_ms, 1000);
        assert_eq!(&audio.wav[..4], b"RIFF");
        assert_eq!(&audio.wav[8..16], b"WAVEfmt ");
        assert_eq!(audio.wav[22], 1);
        assert_eq!(
            u32::from_le_bytes(audio.wav[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(audio.wav[34], 16);
        assert_eq!(audio.wav.len(), 44 + 16_000 * 2);
        assert_eq!(mono(&[1.0, 0.0, 0.0, 1.0], 2), [0.5, 0.5]);
    }

    #[test]
    fn keeps_speech_band_and_removes_aliasing_energy() {
        let wave = |hz: f64| -> Vec<f32> {
            (0..4800)
                .map(|i| (2.0 * std::f64::consts::PI * hz * f64::from(i) / 48_000.0).sin() as f32)
                .collect()
        };
        let rms = |out: Vec<f32>| {
            let inner = &out[32..out.len() - 32];
            (inner.iter().map(|s| s * s).sum::<f32>() / inner.len() as f32).sqrt()
        };
        assert!(rms(downsample(&wave(1000.0), 48_000, 16_000)) > 0.68);
        assert!(rms(downsample(&wave(12_000.0), 48_000, 16_000)) < 0.02);
        assert!(rms(downsample(&wave(1000.0), 44_100, 16_000)) > 0.68);
    }
}
