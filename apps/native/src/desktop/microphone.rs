//! Records from the default input device on its own thread, which exists only while recording.
//! The thread owns the stream, so dropping it releases the device.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use verre_client::voice::{AudioSegment, Recorder, Recording, mono};

/// How long the device may take to deliver its first samples.
const START_TIMEOUT: Duration = Duration::from_secs(6);
/// Audio still on its way from the driver when recording stops.
const TAIL: Duration = Duration::from_millis(60);

pub enum Event {
    Started,
    Level(f32),
    Segment(AudioSegment),
    /// Recording ended, on request or because the device went away.
    Stopped(Recording),
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    NoDevice,
    Denied,
    NoAudio,
    Other(String),
}

impl From<cpal::Error> for Failure {
    fn from(error: cpal::Error) -> Self {
        match error.kind() {
            cpal::ErrorKind::PermissionDenied => Failure::Denied,
            cpal::ErrorKind::DeviceNotAvailable => Failure::NoDevice,
            _ => Failure::Other(error.to_string()),
        }
    }
}

enum Message {
    Samples(Vec<f32>),
    Error(cpal::Error),
    Stop,
    Cancel,
}

pub struct Microphone {
    control: mpsc::Sender<Message>,
}

impl Microphone {
    pub fn open() -> (Self, UnboundedReceiver<Event>) {
        let (control, inbox) = mpsc::channel();
        let (events, receiver) = unbounded_channel();
        let feed = control.clone();
        // A thread that cannot start drops `events`, which the receiver reports as a failure.
        let _ = std::thread::Builder::new()
            .name("voice-capture".into())
            .spawn(move || {
                if let Err(failure) = record(inbox, feed, &events) {
                    let _ = events.send(Event::Failed(failure));
                }
            });
        (Self { control }, receiver)
    }

    /// Releases the device and reports what was recorded.
    pub fn stop(&self) {
        let _ = self.control.send(Message::Stop);
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        let _ = self.control.send(Message::Cancel);
    }
}

fn record(
    inbox: mpsc::Receiver<Message>,
    feed: mpsc::Sender<Message>,
    events: &UnboundedSender<Event>,
) -> Result<(), Failure> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(Failure::NoDevice)?;
    let supported = device.default_input_config()?;
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, feed),
        SampleFormat::F64 => build::<f64>(&device, config, feed),
        SampleFormat::I16 => build::<i16>(&device, config, feed),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, feed),
        SampleFormat::I32 => build::<i32>(&device, config, feed),
        SampleFormat::U8 => build::<u8>(&device, config, feed),
        SampleFormat::U16 => build::<u16>(&device, config, feed),
        other => return Err(Failure::Other(format!("unsupported sample format {other}"))),
    }?;
    stream.play()?;

    let mut recorder = Recorder::new(rate);
    let send = |event| drop(events.send(event));
    let push = |recorder: &mut Recorder, samples: Vec<f32>| {
        recorder.push(
            &samples,
            |level| send(Event::Level(level)),
            |segment| send(Event::Segment(segment)),
        );
    };
    let deadline = Instant::now() + START_TIMEOUT;
    let mut started = false;
    let complete = loop {
        let message = if started {
            inbox.recv().ok()
        } else {
            match inbox.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(Failure::NoAudio),
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
            }
        };
        match message {
            Some(Message::Samples(samples)) => {
                if !std::mem::replace(&mut started, true) {
                    send(Event::Started);
                }
                push(&mut recorder, samples);
            }
            Some(Message::Error(error)) => {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                eprintln!("Microphone: {error}");
                if !matches!(error.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                    if !started {
                        return Err(error.into());
                    }
                    break false;
                }
            }
            Some(Message::Stop) => {
                let until = Instant::now() + TAIL;
                while let Ok(message) =
                    inbox.recv_timeout(until.saturating_duration_since(Instant::now()))
                {
                    if let Message::Samples(samples) = message {
                        push(&mut recorder, samples);
                    }
                    if Instant::now() >= until {
                        break;
                    }
                }
                break true;
            }
            Some(Message::Cancel) | None => return Ok(()),
        }
    };
    drop(stream);
    let recording = recorder.finish(complete, |segment| send(Event::Segment(segment)));
    send(Event::Stopped(recording));
    Ok(())
}

fn build<T: SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    feed: mpsc::Sender<Message>,
) -> Result<cpal::Stream, Failure>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let failed = feed.clone();
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let samples: Vec<f32> = data.iter().map(|s| f32::from_sample_(*s)).collect();
            let _ = feed.send(Message::Samples(mono(&samples, channels)));
        },
        move |error: cpal::Error| {
            let _ = failed.send(Message::Error(error));
        },
        None,
    )?)
}
