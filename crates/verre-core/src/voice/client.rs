//! The core's side of the voice worker: starts it on demand, carries concurrent requests to it, and
//! ends it once it holds no model.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot, Mutex as AsyncMutex, MutexGuard, OwnedRwLockReadGuard},
    time::timeout,
};
use verre_agent_api::{
    process::{PipedProcess, Pipes, SpawnSpec},
    AgentError, Result,
};
use verre_proto::rpc::ErrorCode;

use super::{
    protocol::{self, AccelReport, Op, Output, Reply, Request},
    worker::WORKER_ARG,
    TRANSCRIBE_TIMEOUT,
};
use crate::internal;

const EVICT_WAIT: Duration = Duration::from_secs(30);
const DRAIN_WAIT: Duration = Duration::from_secs(30);
const EXIT_WAIT: Duration = Duration::from_secs(10);
/// How long a worker whose pipe closed may take to exit on its own before it is ended.
const CRASH_EXIT_WAIT: Duration = Duration::from_secs(2);

pub(super) type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// Keeps the voice files from being moved or removed while a request uses them.
pub(super) type Hold = Arc<OwnedRwLockReadGuard<()>>;

#[derive(Clone)]
pub(super) struct Launcher {
    pub(super) program: PathBuf,
    pub(super) args: Vec<OsString>,
    pub(super) env: BTreeMap<OsString, OsString>,
}

impl Launcher {
    /// This executable, told to be the voice worker.
    #[cfg_attr(test, allow(dead_code))]
    fn this_executable() -> Self {
        // Linux keeps the running image reachable even after an update replaced its file.
        let program = if cfg!(target_os = "linux") {
            PathBuf::from("/proc/self/exe")
        } else {
            std::env::current_exe().unwrap_or_default()
        };
        Self {
            program,
            args: vec![WORKER_ARG.into()],
            env: BTreeMap::new(),
        }
    }
}

impl Default for Launcher {
    fn default() -> Self {
        #[cfg(not(test))]
        {
            Self::this_executable()
        }
        // The test harness does not handle the worker argument, so it serves through a test.
        #[cfg(test)]
        {
            super::worker::tests::launcher("native")
        }
    }
}

struct Pending {
    name: &'static str,
    sent: Instant,
    reply: oneshot::Sender<Result<Output>>,
    _hold: Option<Hold>,
}

/// One worker process.
struct Link {
    process: PipedProcess,
    frames: mpsc::UnboundedSender<Vec<u8>>,
    /// Requests awaiting a reply; `None` once the worker is gone.
    pending: Mutex<Option<HashMap<u64, Pending>>>,
    /// Whether the last reply said the worker holds a model.
    loaded: AtomicBool,
    /// Set once the end of the worker is expected or has been reported.
    stopping: AtomicBool,
}

impl Link {
    fn is_alive(&self) -> bool {
        !self.stopping.load(Ordering::Acquire) && self.pending.lock().unwrap().is_some()
    }

    fn pending_count(&self) -> usize {
        self.pending
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, HashMap::len)
    }

    fn is_idle(&self) -> bool {
        !self.loaded.load(Ordering::Acquire) && self.pending_count() == 0
    }

    fn overdue(&self, after: Duration) -> Option<&'static str> {
        self.pending
            .lock()
            .unwrap()
            .as_ref()?
            .values()
            .find(|pending| pending.sent.elapsed() >= after)
            .map(|pending| pending.name)
    }

    /// Ends the worker and returns once it has exited, having released its files.
    async fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.process.kill();
        let _ = timeout(EXIT_WAIT, self.process.wait()).await;
    }
}

struct Shared {
    launcher: Launcher,
    log: Log,
    /// Whoever holds this may start or end the worker, so there is never more than one.
    link: AsyncMutex<Option<Arc<Link>>>,
    report: Mutex<AccelReport>,
    next_id: AtomicU64,
    overdue_after: Duration,
}

pub(super) struct VoiceWorker(Arc<Shared>);

impl VoiceWorker {
    pub(super) fn new(launcher: Launcher, log: Log) -> Self {
        Self::with_overdue(launcher, log, TRANSCRIBE_TIMEOUT)
    }

    /// A request unanswered for `overdue_after` means the worker is stuck.
    pub(super) fn with_overdue(launcher: Launcher, log: Log, overdue_after: Duration) -> Self {
        Self(Arc::new(Shared {
            launcher,
            log,
            link: AsyncMutex::new(None),
            report: Mutex::default(),
            next_id: AtomicU64::new(1),
            overdue_after,
        }))
    }

    /// What the workers so far have found out about the accelerator.
    pub(super) fn report(&self) -> AccelReport {
        self.0.report.lock().unwrap().clone()
    }

    /// Sends a request, starting the worker if none is running. Dropping the future leaves the
    /// request running, and its `hold` in place, until the worker answers.
    pub(super) async fn call(&self, op: Op, body: &[u8], hold: Option<Hold>) -> Result<Output> {
        let mut slot = self.0.link.lock().await;
        let reply = self.0.send(&mut slot, op, body, hold).await?;
        drop(slot);
        reply.await.unwrap_or_else(|_| Err(stopped()))
    }

    /// Has the worker drop the models idle for `max_idle`, and ends it if none are left.
    pub(super) async fn evict_idle(&self, max_idle: Duration) {
        let Ok(mut slot) = self.0.link.try_lock() else {
            return;
        };
        let Some(link) = slot.clone() else {
            return;
        };
        if let Some(name) = link.overdue(self.0.overdue_after) {
            (self.0.log)(&format!(
                "voice worker did not answer {name} in time; ending it"
            ));
        } else if link.is_alive() {
            let max_idle_ms = u64::try_from(max_idle.as_millis()).unwrap_or(u64::MAX);
            if let Ok(reply) = self
                .0
                .send(&mut slot, Op::Evict { max_idle_ms }, &[], None)
                .await
            {
                let _ = timeout(EVICT_WAIT, reply).await;
            }
            if !link.is_idle() {
                return;
            }
        }
        slot.take();
        link.stop().await;
    }

    /// Ends the worker after letting the requests in progress finish, and returns once it has
    /// exited. Requests made meanwhile wait and then start a new one.
    pub(super) async fn unload(&self) {
        let mut slot = self.0.link.lock().await;
        if let Some(link) = slot.take() {
            let drained = async {
                while link.pending_count() > 0 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            let _ = timeout(DRAIN_WAIT, drained).await;
            link.stop().await;
        }
        *self.0.report.lock().unwrap() = AccelReport::default();
    }

    /// Ends a worker that has stopped answering.
    pub(super) async fn end_stuck(&self, during: &str) {
        let mut slot = self.0.link.lock().await;
        if let Some(link) = slot.take() {
            (self.0.log)(&format!(
                "voice worker did not answer {during} in time; ending it"
            ));
            link.stop().await;
        }
    }

    #[cfg(test)]
    pub(super) async fn running(&self) -> Option<u32> {
        let slot = self.0.link.lock().await;
        slot.as_ref()
            .filter(|link| link.is_alive())
            .map(|link| link.process.id())
    }

    #[cfg(test)]
    pub(super) async fn pending(&self) -> usize {
        let slot = self.0.link.lock().await;
        slot.as_ref().map_or(0, |link| link.pending_count())
    }
}

impl Drop for VoiceWorker {
    fn drop(&mut self) {
        if let Ok(slot) = self.0.link.try_lock() {
            if let Some(link) = slot.as_ref() {
                link.stopping.store(true, Ordering::Release);
                let _ = link.process.kill();
            }
        }
    }
}

impl Shared {
    async fn send(
        self: &Arc<Self>,
        slot: &mut MutexGuard<'_, Option<Arc<Link>>>,
        op: Op,
        body: &[u8],
        hold: Option<Hold>,
    ) -> Result<oneshot::Receiver<Result<Output>>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let name = op.name();
        let frame = protocol::encode(&Request { id, op }, body).map_err(internal)?;
        let link = match slot.as_ref() {
            Some(link) if link.is_alive() => Arc::clone(link),
            _ => {
                if let Some(dead) = slot.take() {
                    dead.stop().await;
                }
                let link = self.start()?;
                **slot = Some(Arc::clone(&link));
                link
            }
        };
        let (reply, receiver) = oneshot::channel();
        link.pending
            .lock()
            .unwrap()
            .as_mut()
            .ok_or_else(stopped)?
            .insert(
                id,
                Pending {
                    name,
                    sent: Instant::now(),
                    reply,
                    _hold: hold,
                },
            );
        // Should the worker be gone, its reader answers every pending request.
        let _ = link.frames.send(frame);
        Ok(receiver)
    }

    fn start(self: &Arc<Self>) -> Result<Arc<Link>> {
        let mut spec = SpawnSpec::new(&self.launcher.program);
        spec.args = self.launcher.args.clone();
        spec.env = self.launcher.env.clone();
        let (process, pipes) = PipedProcess::spawn(spec).map_err(|error| {
            AgentError::new(
                ErrorCode::AgentUnavailable,
                format!("Could not start the voice engine process: {error}"),
            )
        })?;
        let (frames, queue) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            process,
            frames,
            pending: Mutex::new(Some(HashMap::new())),
            loaded: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let Pipes {
            stdin,
            stdout,
            stderr,
        } = pipes;
        tokio::spawn(write_frames(stdin, queue));
        tokio::spawn(forward_stderr(stderr));
        tokio::spawn(read_replies(Arc::clone(self), Arc::clone(&link), stdout));
        Ok(link)
    }

    /// Ends a worker that holds no model, so that its memory goes back to the system.
    async fn retire(self: Arc<Self>, link: Arc<Link>) {
        let mut slot = self.link.lock().await;
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &link))
            && link.is_idle()
        {
            slot.take();
            link.stop().await;
        }
    }
}

fn stopped() -> AgentError {
    AgentError::new(
        ErrorCode::AgentUnavailable,
        "The voice engine process stopped unexpectedly",
    )
}

/// A task of its own, so that a caller that gives up cannot leave half a frame in the pipe.
async fn write_frames(
    mut stdin: Box<dyn AsyncWrite + Send + Unpin>,
    mut queue: mpsc::UnboundedReceiver<Vec<u8>>,
) {
    while let Some(frame) = queue.recv().await {
        if stdin.write_all(&frame).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
    }
}

/// Passes what the native libraries print on to Verre's own standard error.
async fn forward_stderr(mut from: Box<dyn AsyncRead + Send + Unpin>) {
    let mut to = tokio::io::stderr();
    let mut buffer = [0; 4096];
    while let Ok(read @ 1..) = from.read(&mut buffer).await {
        let _ = to.write_all(&buffer[..read]).await;
    }
}

async fn read_replies(
    shared: Arc<Shared>,
    link: Arc<Link>,
    stdout: Box<dyn AsyncRead + Send + Unpin>,
) {
    let mut stdout = BufReader::new(stdout);
    let read = async {
        protocol::skip_greeting(&mut stdout).await?;
        while let Some(reply) = protocol::read_async::<Reply>(&mut stdout).await? {
            let loaded = reply.state.asr_loaded || reply.state.cleanup_loaded;
            shared.report.lock().unwrap().absorb(reply.state.accel);
            link.loaded.store(loaded, Ordering::Release);
            let pending = link
                .pending
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|pending| pending.remove(&reply.id));
            if let Some(pending) = pending {
                let _ = pending.reply.send(reply.result.map_err(Into::into));
            }
            if !loaded {
                tokio::spawn(Arc::clone(&shared).retire(Arc::clone(&link)));
            }
        }
        Ok::<_, std::io::Error>(())
    };
    let _ = read.await;
    let abandoned = link.pending.lock().unwrap().take().unwrap_or_default();
    if !link.stopping.swap(true, Ordering::AcqRel) {
        let mut exit = timeout(CRASH_EXIT_WAIT, link.process.wait()).await;
        if exit.is_err() {
            let _ = link.process.kill();
            exit = timeout(EXIT_WAIT, link.process.wait()).await;
        }
        let status = match exit {
            Ok(Ok(status)) => status.to_string(),
            _ => "exit status unknown".into(),
        };
        let mut during: Vec<_> = abandoned.values().map(|pending| pending.name).collect();
        during.sort_unstable();
        during.dedup();
        let during = if during.is_empty() {
            String::new()
        } else {
            format!(" during {}", during.join(", "))
        };
        (shared.log)(&format!(
            "voice worker stopped unexpectedly ({status}){during}"
        ));
    }
    for pending in abandoned.into_values() {
        let _ = pending.reply.send(Err(stopped()));
    }
}
