//! The voice worker: a second copy of Verre's executable that holds the speech libraries and models.
//! Ending the process is the only way to give their memory back, and a native fault there cannot
//! take the core down.

use std::{
    fs::File,
    io::{self, BufReader, Read, Write},
    sync::{Arc, Mutex},
};

use crate::internal;

use super::{
    engines::{Engines, NativeEngines},
    protocol::{self, Reply, Request},
};

/// The hidden argument that turns a Verre executable into the voice worker.
pub(super) const WORKER_ARG: &str = "--verre-voice-worker";

/// Serves the local speech engines and never returns, when this process was started as Verre's voice
/// worker. Every Verre executable calls this first in `main`, before any runtime, window or lock.
pub fn run_voice_worker_if_requested() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == WORKER_ARG)
    {
        run(NativeEngines::default());
    }
}

/// Serves requests from the core until it closes the pipe, then ends the process.
pub(super) fn run(engines: impl Engines) -> ! {
    let served = protocol_pipes().and_then(|(input, output)| serve(engines, input, output));
    if let Err(error) = served {
        eprintln!("verre voice worker: {error}");
    }
    exit_now()
}

fn serve(
    engines: impl Engines,
    input: impl Read,
    mut output: impl Write + Send + 'static,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()?;
    output.write_all(protocol::GREETING)?;
    output.flush()?;
    let output = Arc::new(Mutex::new(output));
    let engines = Arc::new(engines);
    let mut input = BufReader::new(input);
    while let Some((Request { id, op }, body)) = protocol::read::<Request>(&mut input)? {
        let engines = Arc::clone(&engines);
        let output = Arc::clone(&output);
        runtime.spawn(async move {
            let result = tokio::spawn(Arc::clone(&engines).run(op, body))
                .await
                .unwrap_or_else(|error| Err(internal(error)));
            // Read the state under the writer lock so that replies report it in the order sent.
            let mut output = output.lock().unwrap();
            let reply = Reply {
                id,
                result: result.map_err(Into::into),
                state: engines.state(),
            };
            let sent = protocol::encode(&reply, &[])
                .and_then(|frame| output.write_all(&frame))
                .and_then(|()| output.flush());
            if sent.is_err() {
                exit_now();
            }
        });
    }
    Ok(())
}

/// Takes over standard input and output for the protocol and points standard output at standard
/// error, so that nothing a native library prints can reach the frames.
fn protocol_pipes() -> io::Result<(File, File)> {
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        use windows_sys::Win32::System::Console::{SetStdHandle, STD_OUTPUT_HANDLE};

        extern "C" {
            fn _dup2(from: std::ffi::c_int, to: std::ffi::c_int) -> std::ffi::c_int;
        }

        let input = File::from(io::stdin().as_handle().try_clone_to_owned()?);
        let output = File::from(io::stdout().as_handle().try_clone_to_owned()?);
        // Libraries reach standard output through a C runtime's descriptor 1 or the Win32 handle.
        unsafe { _dup2(2, 1) };
        if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, io::stderr().as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((input, output))
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;

        let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        if unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok((input, output))
    }
}

/// Ends the process without running library destructors, which can hang or crash inside GPU
/// runtimes.
fn exit_now() -> ! {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
        std::process::abort()
    }
    #[cfg(unix)]
    unsafe {
        libc::_exit(0)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::{
        collections::BTreeMap,
        ffi::{c_char, c_int, c_void},
        future::Future,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    use verre_agent_api::{AgentError, Result};
    use verre_proto::rpc::ErrorCode;

    use super::*;
    use crate::voice::{
        client::{Launcher, Log, VoiceWorker},
        hardware::Accelerator,
        protocol::{AccelReport, AsrKey, CleanupKey, Op, Output, State},
    };

    const ROLE: &str = "VERRE_VOICE_TEST_ROLE";

    /// The test harness, started again to run `worker_process` as `role`.
    pub(in super::super) fn launcher(role: &str) -> Launcher {
        Launcher {
            program: std::env::current_exe().unwrap(),
            args: [
                "voice::worker::tests::worker_process",
                "--exact",
                "--ignored",
                "--nocapture",
            ]
            .map(Into::into)
            .into(),
            env: BTreeMap::from([(ROLE.into(), role.into())]),
        }
    }

    #[test]
    #[ignore = "entry point of the processes the other voice tests start"]
    fn worker_process() {
        match std::env::var(ROLE).as_deref() {
            Ok("native") => run(NativeEngines::default()),
            Ok("fake") => run(FakeEngines::default()),
            Ok("deaf") => deaf(),
            Ok("parent") => parent(),
            _ => {}
        }
    }

    /// Never reads, so the closing pipe cannot end it.
    fn deaf() {
        let (_input, mut output) = protocol_pipes().unwrap();
        output.write_all(protocol::GREETING).unwrap();
        loop {
            std::thread::park();
        }
    }

    /// Stands in for the models; the words of a request make it misbehave.
    #[derive(Default)]
    struct FakeEngines {
        asr: Mutex<Option<Instant>>,
        cleanup: Mutex<Option<Instant>>,
    }

    async fn act(word: &str) {
        match word {
            "crash" => std::process::abort(),
            "hang" => std::future::pending().await,
            "slow" => tokio::task::spawn_blocking(|| {
                std::thread::sleep(Duration::from_millis(500));
            })
            .await
            .unwrap(),
            "print" => {
                extern "C" {
                    fn puts(text: *const c_char) -> c_int;
                    fn fflush(stream: *mut c_void) -> c_int;
                }
                println!("printed by Rust");
                unsafe {
                    puts(c"printed by the C runtime".as_ptr());
                    fflush(std::ptr::null_mut());
                }
            }
            _ => {}
        }
    }

    impl Engines for FakeEngines {
        async fn run(self: Arc<Self>, op: Op, body: Vec<u8>) -> Result<Output> {
            let now = Some(Instant::now());
            match op {
                Op::Probe => return Ok(Output::Accelerator(Accelerator::Cpu)),
                Op::WarmAsr {
                    key: AsrKey::CrispAsr { model_label, .. },
                } => {
                    if model_label == "missing" {
                        return Err(AgentError::new(ErrorCode::AgentUnavailable, "no model"));
                    }
                    *self.asr.lock().unwrap() = now;
                }
                Op::WarmAsr { .. } => unreachable!(),
                Op::WarmCleanup { .. } => *self.cleanup.lock().unwrap() = now,
                Op::Transcribe { vocabulary, .. } => {
                    for word in &vocabulary {
                        act(word).await;
                    }
                    *self.asr.lock().unwrap() = now;
                    return Ok(Output::Text(format!("heard {} bytes", body.len())));
                }
                Op::Polish { prompt, input, .. } => {
                    act(&prompt).await;
                    *self.cleanup.lock().unwrap() = now;
                    return Ok(Output::Text(input.to_uppercase()));
                }
                Op::Evict { max_idle_ms } => {
                    for slot in [&self.asr, &self.cleanup] {
                        let mut slot = slot.lock().unwrap();
                        if slot.is_some_and(|used| {
                            used.elapsed() >= Duration::from_millis(max_idle_ms)
                        }) {
                            *slot = None;
                        }
                    }
                }
            }
            Ok(Output::Done)
        }

        fn state(&self) -> State {
            let asr_loaded = self.asr.lock().unwrap().is_some();
            State {
                asr_loaded,
                cleanup_loaded: self.cleanup.lock().unwrap().is_some(),
                accel: AccelReport {
                    asr_backend: asr_loaded.then_some(Accelerator::Cpu),
                    ..AccelReport::default()
                },
            }
        }
    }

    type Lines = Arc<Mutex<Vec<String>>>;

    fn worker_with(role: &str, overdue_after: Duration) -> (Arc<VoiceWorker>, Lines) {
        let lines = Lines::default();
        let sink = Arc::clone(&lines);
        let log: Log = Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_owned()));
        let worker = VoiceWorker::with_overdue(launcher(role), log, overdue_after);
        (Arc::new(worker), lines)
    }

    fn fake() -> (Arc<VoiceWorker>, Lines) {
        worker_with("fake", Duration::from_secs(120))
    }

    fn asr_key(label: &str) -> AsrKey {
        AsrKey::CrispAsr {
            lib_path: "no-such-library".into(),
            model_label: label.into(),
            model_path: "no-such-model".into(),
            vad_model: None,
            threads: 1,
        }
    }

    fn cleanup_key() -> CleanupKey {
        CleanupKey {
            lib_path: "no-such-library".into(),
            model_path: "no-such-model".into(),
            threads: 1,
        }
    }

    fn transcribe(words: &[&str]) -> Op {
        Op::Transcribe {
            key: asr_key("model"),
            language: None,
            vocabulary: words.iter().map(|word| (*word).to_owned()).collect(),
        }
    }

    async fn load(worker: &VoiceWorker) -> u32 {
        let op = Op::WarmAsr {
            key: asr_key("model"),
        };
        assert_eq!(worker.call(op, &[], None).await.unwrap(), Output::Done);
        worker.running().await.expect("a warm worker keeps running")
    }

    async fn heard(worker: &VoiceWorker, words: &[&str]) -> Result<Output> {
        worker.call(transcribe(words), b"wav", None).await
    }

    async fn eventually<F: Future<Output = bool>>(what: &str, mut done: impl FnMut() -> F) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done().await {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[cfg(windows)]
    fn with_process<T>(pid: u32, access: u32, call: impl FnOnce(*mut c_void) -> T) -> Option<T> {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::OpenProcess};
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let result = call(handle);
        unsafe { CloseHandle(handle) };
        Some(result)
    }

    pub(in super::super) fn alive(pid: u32) -> bool {
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::WAIT_TIMEOUT,
                System::Threading::{WaitForSingleObject, PROCESS_SYNCHRONIZE},
            };
            with_process(pid, PROCESS_SYNCHRONIZE, |handle| unsafe {
                WaitForSingleObject(handle, 0) == WAIT_TIMEOUT
            })
            .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
        }
    }

    fn kill(pid: u32) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{TerminateProcess, PROCESS_TERMINATE};
            let killed = with_process(pid, PROCESS_TERMINATE, |handle| unsafe {
                TerminateProcess(handle, 1)
            });
            assert_eq!(killed, Some(1));
        }
        #[cfg(unix)]
        {
            assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) }, 0);
        }
    }

    #[tokio::test]
    async fn a_worker_runs_only_while_it_holds_a_model() {
        let (worker, lines) = fake();
        assert_eq!(worker.running().await, None);
        let pid = load(&worker).await;
        let cleanup = Op::WarmCleanup { key: cleanup_key() };
        worker.call(cleanup, &[], None).await.unwrap();
        worker.evict_idle(Duration::from_secs(3600)).await;
        assert_eq!(worker.running().await, Some(pid));
        assert_eq!(worker.report().asr_backend, Some(Accelerator::Cpu));

        worker.evict_idle(Duration::ZERO).await;
        assert_eq!(worker.running().await, None);
        assert!(!alive(pid));
        assert_eq!(worker.report().asr_backend, Some(Accelerator::Cpu));
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    #[tokio::test]
    async fn a_request_that_loads_nothing_leaves_no_worker() {
        let (worker, lines) = fake();
        let missing = Op::WarmAsr {
            key: asr_key("missing"),
        };
        let error = worker.call(missing, &[], None).await.unwrap_err();
        assert_eq!(error.message, "no model");
        eventually("the empty worker is gone", || async {
            worker.running().await.is_none()
        })
        .await;
        assert_eq!(
            worker.call(Op::Probe, &[], None).await.unwrap(),
            Output::Accelerator(Accelerator::Cpu)
        );
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    #[tokio::test]
    async fn a_crash_fails_the_request_logs_one_line_and_the_next_one_starts_afresh() {
        let (worker, lines) = fake();
        let pid = load(&worker).await;
        let polish = Op::Polish {
            key: cleanup_key(),
            prompt: "crash".into(),
            input: "private words".into(),
            max_tokens: 1,
        };
        let error = worker.call(polish, &[], None).await.unwrap_err();
        assert_eq!(
            error.message,
            "The voice engine process stopped unexpectedly"
        );
        assert!(!alive(pid));
        {
            let lines = lines.lock().unwrap();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(lines[0].contains("stopped unexpectedly"), "{lines:?}");
            assert!(lines[0].ends_with("during polish"), "{lines:?}");
            assert!(!lines[0].contains("private"), "{lines:?}");
        }
        assert_eq!(
            heard(&worker, &[]).await.unwrap(),
            Output::Text("heard 3 bytes".into())
        );
        assert_ne!(worker.running().await.unwrap(), pid);
    }

    #[tokio::test]
    async fn a_killed_worker_is_replaced() {
        let (worker, lines) = fake();
        let pid = load(&worker).await;
        kill(pid);
        eventually("the loss is noticed", || async {
            !lines.lock().unwrap().is_empty()
        })
        .await;
        assert_eq!(worker.running().await, None);
        assert_ne!(load(&worker).await, pid);
        assert_eq!(lines.lock().unwrap().len(), 1, "{lines:?}");
    }

    #[tokio::test]
    async fn unload_returns_once_the_worker_has_exited() {
        let (worker, lines) = fake();
        let pid = load(&worker).await;
        worker.unload().await;
        assert!(!alive(pid));
        assert_eq!(worker.report().asr_backend, None);
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    #[tokio::test]
    async fn unload_lets_a_request_in_progress_finish() {
        let (worker, lines) = fake();
        let pid = load(&worker).await;
        let busy = Arc::clone(&worker);
        let request = tokio::spawn(async move { heard(&busy, &["slow"]).await });
        eventually("the request is sent", || async {
            worker.pending().await == 1
        })
        .await;
        worker.unload().await;
        assert!(!alive(pid));
        assert_eq!(
            request.await.unwrap().unwrap(),
            Output::Text("heard 3 bytes".into())
        );
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    #[tokio::test]
    async fn what_native_code_prints_does_not_reach_the_protocol() {
        let (worker, lines) = fake();
        let pid = load(&worker).await;
        for words in [&["print"][..], &[]] {
            assert_eq!(
                heard(&worker, words).await.unwrap(),
                Output::Text("heard 3 bytes".into())
            );
        }
        assert_eq!(worker.running().await, Some(pid));
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    #[tokio::test]
    async fn a_stuck_worker_is_ended() {
        let (worker, lines) = worker_with("fake", Duration::from_millis(100));
        let pid = load(&worker).await;
        let busy = Arc::clone(&worker);
        let request = tokio::spawn(async move { heard(&busy, &["hang"]).await });
        eventually("the request is sent", || async {
            worker.pending().await == 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        worker.evict_idle(Duration::from_secs(3600)).await;
        assert!(!alive(pid));
        assert!(request.await.unwrap().is_err());
        assert_eq!(
            *lines.lock().unwrap(),
            ["voice worker did not answer transcribe in time; ending it"]
        );
    }

    #[tokio::test]
    async fn the_native_worker_serves_and_reports_a_missing_library() {
        let (worker, lines) = worker_with("native", Duration::from_secs(120));
        assert!(matches!(
            worker.call(Op::Probe, &[], None).await.unwrap(),
            Output::Accelerator(_)
        ));
        let op = Op::WarmAsr {
            key: asr_key("model"),
        };
        let error = worker.call(op, &[], None).await.unwrap_err();
        assert!(
            error.message.contains("no-such-library"),
            "{}",
            error.message
        );
        assert!(lines.lock().unwrap().is_empty(), "{lines:?}");
    }

    /// Stands in for Verre: starts a worker, says which, and waits to be killed.
    fn parent() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (worker, _lines) = worker_with("deaf", Duration::from_secs(120));
            let busy = Arc::clone(&worker);
            tokio::spawn(async move { busy.call(Op::Probe, &[], None).await });
            eventually("the request is sent", || async {
                worker.pending().await == 1
            })
            .await;
            println!("\nvoice-worker-pid {}", worker.running().await.unwrap());
            std::future::pending::<()>().await;
        });
    }

    #[tokio::test]
    async fn the_worker_dies_with_verre() {
        let launcher = launcher("parent");
        let mut parent = Command::new(launcher.program)
            .args(launcher.args)
            .envs(launcher.env)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(parent.stdout.take().unwrap());
        let pid = std::io::BufRead::lines(output)
            .map(|line| line.unwrap())
            .find_map(|line| {
                line.strip_prefix("voice-worker-pid ")
                    .map(|pid| pid.parse::<u32>().unwrap())
            })
            .expect("the parent reports its worker");
        assert!(alive(pid));
        parent.kill().unwrap();
        parent.wait().unwrap();
        eventually("the worker is gone", || async { !alive(pid) }).await;
    }
}
