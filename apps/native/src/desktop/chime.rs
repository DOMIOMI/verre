//! The alert chimes, synthesised from the same table as `apps/web/src/lib/notifications.ts`:
//! sine partials per tap, a linear attack and an exponential decay. No sound files.

use std::{
    f64::consts::TAU,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use tokio::sync::oneshot;
use verre_client::thread_state::NotificationKind;
use verre_proto::rpc::NotificationSound;

struct Chime {
    complete: &'static [f64],
    input: &'static [f64],
    error: &'static [f64],
    /// Seconds between taps.
    gap: f64,
    /// Seconds for a tap to reach full level.
    attack: f64,
    /// What rings in one tap, as (frequency ratio, level, seconds to fade by 80 dB).
    modes: &'static [(f64, f64, f64)],
}

/// In each one, done rises and failure falls to lower notes. Levels are set so that all three
/// sound about as loud.
const GLASS: Chime = Chime {
    complete: &[830.61, 1108.73],
    input: &[1108.73, 1108.73],
    error: &[554.37, 415.3],
    gap: 0.11,
    attack: 0.003,
    modes: &[(1.0, 0.24, 1.1), (2.32, 0.05, 0.5), (4.25, 0.018, 0.2)],
};
const CLASSIC: Chime = Chime {
    complete: &[523.25, 659.25],
    input: &[587.33, 783.99],
    error: &[392.0, 311.13],
    gap: 0.095,
    attack: 0.008,
    modes: &[(1.0, 0.3, 0.265)],
};
const MARIMBA: Chime = Chime {
    complete: &[440.0, 587.33, 739.99],
    input: &[739.99, 739.99],
    error: &[369.99, 293.66],
    gap: 0.1,
    attack: 0.002,
    modes: &[(1.0, 0.38, 0.5), (3.93, 0.06, 0.14), (9.24, 0.016, 0.05)],
};

/// Silence before the first tap.
const LEAD: f64 = 0.01;
/// Another chime of the same kind within this is not played.
const THROTTLE: Duration = Duration::from_millis(400);
/// A chime that could not start within this is dropped rather than played late.
const LIFETIME: Duration = Duration::from_millis(1000);
/// How long a sleeping output device, such as a Bluetooth headset, may hold a chime back.
const DEVICE_WAKE: Duration = Duration::from_secs(3);
/// Left for the device to play what it has buffered.
const TAIL: Duration = Duration::from_millis(200);

/// The chime as mono samples at `rate`.
pub fn render(kind: NotificationKind, sound: NotificationSound, rate: u32) -> Vec<f32> {
    let chime = match sound {
        NotificationSound::Glass => &GLASS,
        NotificationSound::Classic => &CLASSIC,
        NotificationSound::Marimba => &MARIMBA,
    };
    let taps = match kind {
        NotificationKind::Complete => chime.complete,
        NotificationKind::Input => chime.input,
        NotificationKind::Error => chime.error,
    };
    let rate = f64::from(rate);
    let longest = chime.modes.iter().fold(0.0, |all, mode| mode.2.max(all));
    let seconds = LEAD + (taps.len() - 1) as f64 * chime.gap + longest;
    let mut out = vec![0.0f32; (seconds * rate).ceil() as usize];
    for (index, &frequency) in taps.iter().enumerate() {
        let start = LEAD + index as f64 * chime.gap;
        let first = (start * rate).ceil() as usize;
        for &(ratio, level, fade) in chime.modes {
            let end = (((start + fade) * rate) as usize).min(out.len());
            for (at, sample) in out.iter_mut().enumerate().take(end).skip(first) {
                let time = at as f64 / rate - start;
                let gain = if time < chime.attack {
                    level * time / chime.attack
                } else {
                    level * 1e-4f64.powf((time - chime.attack) / (fade - chime.attack))
                };
                *sample += (gain * (TAU * frequency * ratio * time).sin()) as f32;
            }
        }
    }
    out
}

/// What became of a request to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Played {
    Scheduled,
    /// Too soon after, or overtaken by, another of its kind, or too late to be of use.
    Skipped,
    /// The output device could not be used.
    Failed,
}

/// When each kind was last asked for.
#[derive(Default)]
struct Requests([Option<Instant>; 3]);

impl Requests {
    fn admit(&mut self, kind: NotificationKind, now: Instant) -> bool {
        let last = &mut self.0[kind as usize];
        if last.is_some_and(|last| now.duration_since(last) < THROTTLE) {
            return false;
        }
        *last = Some(now);
        true
    }

    fn latest(&self, kind: NotificationKind, at: Instant) -> bool {
        self.0[kind as usize] == Some(at)
    }
}

static REQUESTS: Mutex<Requests> = Mutex::new(Requests([None; 3]));

/// Plays a chime on the default output device. The answer says whether it was started; callers
/// that do not report failures may drop it.
pub fn play(kind: NotificationKind, sound: NotificationSound) -> oneshot::Receiver<Played> {
    let (report, outcome) = oneshot::channel();
    let at = Instant::now();
    if !REQUESTS.lock().unwrap().admit(kind, at) {
        let _ = report.send(Played::Skipped);
        return outcome;
    }
    // Each chime has its own thread and stream, so two of them overlap and no device stays open
    // between alerts.
    let spawned = std::thread::Builder::new()
        .name("chime".into())
        .spawn(move || ring(kind, sound, at, report));
    if let Err(error) = spawned {
        eprintln!("Could not play a notification sound: {error}");
    }
    outcome
}

#[derive(Default)]
struct Progress {
    position: AtomicUsize,
    failed: AtomicBool,
}

fn ring(
    kind: NotificationKind,
    sound: NotificationSound,
    at: Instant,
    report: oneshot::Sender<Played>,
) {
    let progress = Arc::new(Progress::default());
    let (stream, length, rate) = match open(kind, sound, progress.clone()) {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("Could not play a notification sound: {error}");
            let _ = report.send(Played::Failed);
            return;
        }
    };
    // Opening a device can take long enough for this chime to be stale.
    if !REQUESTS.lock().unwrap().latest(kind, at) || at.elapsed() > LIFETIME {
        let _ = report.send(Played::Skipped);
        return;
    }
    if let Err(error) = stream.play() {
        eprintln!("Could not play a notification sound: {error}");
        let _ = report.send(Played::Failed);
        return;
    }
    let _ = report.send(Played::Scheduled);
    let started = Instant::now();
    let limit = DEVICE_WAKE + Duration::from_secs_f64(length as f64 / f64::from(rate));
    loop {
        std::thread::sleep(Duration::from_millis(20));
        let position = progress.position.load(Ordering::Relaxed);
        if position >= length {
            std::thread::sleep(TAIL);
            break;
        }
        let stalled = position == 0 && started.elapsed() > DEVICE_WAKE;
        if stalled || started.elapsed() > limit || progress.failed.load(Ordering::Relaxed) {
            break;
        }
    }
}

/// A stream on the default device that will play the chime once, its length in frames and the
/// device's sample rate.
fn open(
    kind: NotificationKind,
    sound: NotificationSound,
    progress: Arc<Progress>,
) -> Result<(cpal::Stream, usize, u32), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("there is no output device")?;
    let supported = device
        .default_output_config()
        .map_err(|error| error.to_string())?;
    let config: cpal::StreamConfig = supported.into();
    let samples = render(kind, sound, config.sample_rate);
    let (length, rate) = (samples.len(), config.sample_rate);
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, samples, progress),
        SampleFormat::F64 => build::<f64>(&device, config, samples, progress),
        SampleFormat::I16 => build::<i16>(&device, config, samples, progress),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, samples, progress),
        SampleFormat::I32 => build::<i32>(&device, config, samples, progress),
        SampleFormat::U8 => build::<u8>(&device, config, samples, progress),
        SampleFormat::U16 => build::<u16>(&device, config, samples, progress),
        other => Err(format!("unsupported sample format {other}")),
    }?;
    Ok((stream, length, rate))
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    samples: Vec<f32>,
    progress: Arc<Progress>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    let failed = progress.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    let at = progress.position.fetch_add(1, Ordering::Relaxed);
                    frame.fill(T::from_sample(samples.get(at).copied().unwrap_or(0.0)));
                }
            },
            move |error: cpal::Error| {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                eprintln!("Notification sound: {error}");
                if !matches!(error.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                    failed.failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn samples(seconds: f64) -> usize {
        (seconds * f64::from(RATE)).ceil() as usize
    }

    /// The frequency of a stretch of a mostly single sine, from its rising zero crossings.
    fn pitch(part: &[f32]) -> f64 {
        let crossings: Vec<f64> = part
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
            .map(|(at, pair)| at as f64 + f64::from(-pair[0]) / f64::from(pair[1] - pair[0]))
            .collect();
        let periods = (crossings.len() - 1) as f64;
        periods * f64::from(RATE) / (crossings[crossings.len() - 1] - crossings[0])
    }

    #[test]
    fn a_chime_lasts_until_its_last_tap_has_faded() {
        // lead + (taps - 1) * gap + the slowest mode
        for (sound, kind, seconds) in [
            (NotificationSound::Glass, NotificationKind::Complete, 1.22),
            (NotificationSound::Classic, NotificationKind::Error, 0.37),
            (NotificationSound::Marimba, NotificationKind::Complete, 0.71),
            (NotificationSound::Marimba, NotificationKind::Input, 0.61),
        ] {
            let chime = render(kind, sound, RATE);
            assert!(chime.len().abs_diff(samples(seconds)) <= 1, "{sound:?}");
            assert!(chime[..samples(LEAD) - 1].iter().all(|s| *s == 0.0));
        }
    }

    #[test]
    fn taps_have_the_pitch_and_level_of_the_table() {
        // Classic is one sine per tap: 0.3 at full level after 8 ms, 80 dB down after 265 ms.
        let chime = render(NotificationKind::Complete, NotificationSound::Classic, RATE);
        let peak = |from: f64, to: f64| {
            chime[samples(from)..samples(to)]
                .iter()
                .fold(0.0f32, |all, s| all.max(s.abs()))
        };
        // The first tap alone, around the end of its attack.
        assert!((pitch(&chime[samples(0.012)..samples(0.1)]) - 523.25).abs() < 1.0);
        assert!((peak(0.0175, 0.02) - 0.3).abs() < 0.01);
        // After the first tap ends at 275 ms only the second rings, 95 ms later.
        assert!((pitch(&chime[samples(0.28)..samples(0.36)]) - 659.25).abs() < 1.0);
        // 160 ms into the decay of 257 ms: 0.3 * 10^(-4 * 162 / 257).
        let expected = 0.3 * 10f32.powf(-4.0 * (0.28 - 0.105 - 0.008) / 0.257);
        assert!((peak(0.28, 0.283) / expected - 1.0).abs() < 0.1);
    }

    #[test]
    fn no_chime_clips_and_each_differs() {
        let mut all = Vec::new();
        for sound in [
            NotificationSound::Glass,
            NotificationSound::Classic,
            NotificationSound::Marimba,
        ] {
            for kind in [
                NotificationKind::Complete,
                NotificationKind::Input,
                NotificationKind::Error,
            ] {
                let chime = render(kind, sound, RATE);
                let peak = chime.iter().fold(0.0f32, |all, s| all.max(s.abs()));
                assert!((0.1..1.0).contains(&peak), "{sound:?} {kind:?}: {peak}");
                assert!(chime.last().unwrap().abs() < 1e-3);
                assert!(!all.contains(&chime));
                all.push(chime);
            }
        }
    }

    #[test]
    fn a_kind_repeats_no_sooner_than_the_throttle() {
        let mut requests = Requests::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(requests.admit(NotificationKind::Complete, at(0)));
        assert!(!requests.admit(NotificationKind::Complete, at(399)));
        assert!(requests.admit(NotificationKind::Input, at(10)));
        assert!(requests.latest(NotificationKind::Complete, at(0)));
        assert!(requests.admit(NotificationKind::Complete, at(400)));
        assert!(!requests.latest(NotificationKind::Complete, at(0)));
    }
}
