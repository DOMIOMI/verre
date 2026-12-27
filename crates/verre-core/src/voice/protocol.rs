//! Frames between the core and the voice worker: two little-endian `u32` lengths, a JSON header and
//! a raw body, which carries the audio of a transcription.

use std::{
    io::{self, Read},
    path::PathBuf,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};
use verre_agent_api::AgentError;
use verre_proto::rpc::ErrorCode;

use super::{hardware::Accelerator, ModelFiles, MAX_AUDIO_BYTES};

/// The worker writes this before its first frame. Whatever the process printed on the way there is
/// skipped.
pub(super) const GREETING: &[u8] = b"\0verre-voice-worker/1\n";
const MAX_NOISE: usize = 64 * 1024;
const MAX_HEADER: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum AsrKey {
    Sherpa {
        lib_path: PathBuf,
        model_id: String,
        files: ModelFiles,
        punct_model: Option<PathBuf>,
        vad_model: Option<PathBuf>,
        language: Option<String>,
        hotwords: String,
        threads: i32,
    },
    CrispAsr {
        lib_path: PathBuf,
        model_label: String,
        model_path: PathBuf,
        vad_model: Option<PathBuf>,
        threads: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CleanupKey {
    pub(super) lib_path: PathBuf,
    pub(super) model_path: PathBuf,
    pub(super) threads: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Op {
    /// Which accelerator the host has, asked here so that only the worker loads the CUDA driver.
    Probe,
    WarmAsr {
        key: AsrKey,
    },
    WarmCleanup {
        key: CleanupKey,
    },
    Transcribe {
        key: AsrKey,
        language: Option<String>,
        vocabulary: Vec<String>,
    },
    Polish {
        key: CleanupKey,
        prompt: String,
        input: String,
        max_tokens: i32,
    },
    Evict {
        max_idle_ms: u64,
    },
}

impl Op {
    /// For diagnostics, which never carry what was said or typed.
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Probe => "probe",
            Self::WarmAsr { .. } => "speech model load",
            Self::WarmCleanup { .. } => "polishing model load",
            Self::Transcribe { .. } => "transcribe",
            Self::Polish { .. } => "polish",
            Self::Evict { .. } => "evict",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Request {
    pub(super) id: u64,
    pub(super) op: Op,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Output {
    Done,
    Text(String),
    Accelerator(Accelerator),
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Failure {
    code: ErrorCode,
    message: String,
}

impl From<AgentError> for Failure {
    fn from(error: AgentError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

impl From<Failure> for AgentError {
    fn from(failure: Failure) -> Self {
        Self::new(failure.code, failure.message)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub(super) struct AccelReport {
    pub(super) asr_backend: Option<Accelerator>,
    pub(super) asr_warning: Option<String>,
    pub(super) cleanup_backend: Option<Accelerator>,
    pub(super) cleanup_warning: Option<String>,
}

impl AccelReport {
    /// Takes what a worker learned, keeping what it has not loaded from earlier workers.
    pub(super) fn absorb(&mut self, latest: AccelReport) {
        if latest.asr_backend.is_some() {
            self.asr_backend = latest.asr_backend;
            self.asr_warning = latest.asr_warning;
        }
        if latest.cleanup_backend.is_some() {
            self.cleanup_backend = latest.cleanup_backend;
            self.cleanup_warning = latest.cleanup_warning;
        }
    }
}

/// What the worker holds after a request. A model being loaded or used counts as held.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct State {
    pub(super) asr_loaded: bool,
    pub(super) cleanup_loaded: bool,
    pub(super) accel: AccelReport,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Reply {
    pub(super) id: u64,
    pub(super) result: Result<Output, Failure>,
    pub(super) state: State,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn encode<T: Serialize>(header: &T, body: &[u8]) -> io::Result<Vec<u8>> {
    let header = serde_json::to_vec(header).map_err(io::Error::other)?;
    if header.len() > MAX_HEADER || body.len() > MAX_AUDIO_BYTES {
        return Err(invalid("voice frame is too large"));
    }
    let mut frame = Vec::with_capacity(8 + header.len() + body.len());
    frame.extend_from_slice(&(header.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&header);
    frame.extend_from_slice(body);
    Ok(frame)
}

fn lengths(prefix: [u8; 8]) -> io::Result<(usize, usize)> {
    let [a, b, c, d, e, f, g, h] = prefix;
    let header = u32::from_le_bytes([a, b, c, d]) as usize;
    let body = u32::from_le_bytes([e, f, g, h]) as usize;
    if header > MAX_HEADER || body > MAX_AUDIO_BYTES {
        return Err(invalid("voice frame is too large"));
    }
    Ok((header, body))
}

/// Reads one frame, or nothing when the stream ends between frames.
pub(super) fn read<T: DeserializeOwned>(
    reader: &mut impl Read,
) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut prefix = [0; 8];
    let first = loop {
        match reader.read(&mut prefix) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => break result?,
        }
    };
    if first == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut prefix[first..])?;
    let (header, body) = lengths(prefix)?;
    let mut header = vec![0; header];
    reader.read_exact(&mut header)?;
    let mut body = vec![0; body];
    reader.read_exact(&mut body)?;
    let header = serde_json::from_slice(&header).map_err(io::Error::other)?;
    Ok(Some((header, body)))
}

/// [`read`] for the core's side, where no frame has a body.
pub(super) async fn read_async<T: DeserializeOwned>(
    reader: &mut (impl AsyncRead + Unpin),
) -> io::Result<Option<T>> {
    let mut prefix = [0; 8];
    let first = reader.read(&mut prefix).await?;
    if first == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut prefix[first..]).await?;
    let (header, body) = lengths(prefix)?;
    if body != 0 {
        return Err(invalid("unexpected voice frame body"));
    }
    let mut header = vec![0; header];
    reader.read_exact(&mut header).await?;
    serde_json::from_slice(&header)
        .map(Some)
        .map_err(io::Error::other)
}

/// Discards everything up to and including [`GREETING`].
pub(super) async fn skip_greeting(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<()> {
    let mut matched = 0;
    for _ in 0..MAX_NOISE {
        let byte = reader.read_u8().await?;
        // The first byte of the greeting occurs nowhere else in it, so a mismatch can only
        // restart the match there.
        matched = if byte == GREETING[matched] {
            matched + 1
        } else {
            usize::from(byte == GREETING[0])
        };
        if matched == GREETING.len() {
            return Ok(());
        }
    }
    Err(invalid("the voice worker did not greet"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request {
            id: 7,
            op: Op::Transcribe {
                key: AsrKey::CrispAsr {
                    lib_path: "runtime/crispasr.dll".into(),
                    model_label: "model".into(),
                    model_path: "models/模型.gguf".into(),
                    vad_model: None,
                    threads: 4,
                },
                language: Some("zh".into()),
                vocabulary: vec!["Verre".into()],
            },
        }
    }

    #[test]
    fn frames_carry_a_header_and_raw_bytes() {
        let audio = [0u8, 255, 10, 13, 0];
        let mut stream = encode(&request(), &audio).unwrap();
        stream.extend(encode(&request(), &[]).unwrap());
        let mut reader = &stream[..];
        let (first, body) = read::<Request>(&mut reader).unwrap().unwrap();
        assert_eq!(first.id, 7);
        assert_eq!(first.op.name(), "transcribe");
        assert_eq!(body, audio);
        let (_, body) = read::<Request>(&mut reader).unwrap().unwrap();
        assert!(body.is_empty());
        assert!(read::<Request>(&mut reader).unwrap().is_none());
    }

    #[test]
    fn cut_off_and_oversized_frames_are_errors() {
        let stream = encode(&request(), &[1, 2, 3]).unwrap();
        for end in [1, 7, 8, 20, stream.len() - 1] {
            assert!(
                read::<Request>(&mut &stream[..end]).is_err(),
                "cut at {end}"
            );
        }
        let mut huge = stream.clone();
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read::<Request>(&mut &huge[..]).is_err());
        assert!(encode(&request(), &vec![0; MAX_AUDIO_BYTES + 1]).is_err());
    }

    #[tokio::test]
    async fn output_printed_before_the_greeting_is_skipped() {
        let reply = Reply {
            id: 1,
            result: Ok(Output::Text("ok".into())),
            state: State::default(),
        };
        let mut stream = b"\nrunning 1 test\n\0verre-vo".to_vec();
        stream.extend_from_slice(GREETING);
        stream.extend(encode(&reply, &[]).unwrap());
        let mut reader = &stream[..];
        skip_greeting(&mut reader).await.unwrap();
        let read = read_async::<Reply>(&mut reader).await.unwrap().unwrap();
        assert_eq!(read.result.unwrap(), Output::Text("ok".into()));
        assert!(read_async::<Reply>(&mut reader).await.unwrap().is_none());
        assert!(skip_greeting(&mut &b"no greeting here"[..]).await.is_err());
    }
}
