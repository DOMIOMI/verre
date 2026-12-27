//! One long-lived thread per native inference engine.
//!
//! The OpenMP runtime behind CrispASR keeps a worker team (one thread per logical CPU, less one)
//! for every OS thread that has ever called into it. Running engines on the blocking pool moved
//! them between threads, so the process grew by a team, and about 25 MB, with each dictation.

use std::{
    sync::{mpsc, Arc, OnceLock},
    thread::{self, ThreadId},
};

use verre_agent_api::Result;

use crate::internal;

type Job = Box<dyn FnOnce() + Send>;

pub(super) struct EngineThread {
    name: &'static str,
    worker: OnceLock<Option<(mpsc::Sender<Job>, ThreadId)>>,
}

impl EngineThread {
    pub(super) const fn new(name: &'static str) -> Self {
        Self {
            name,
            worker: OnceLock::new(),
        }
    }

    fn worker(&self) -> Option<&(mpsc::Sender<Job>, ThreadId)> {
        self.worker
            .get_or_init(|| {
                let (jobs, queue) = mpsc::channel::<Job>();
                let handle = thread::Builder::new()
                    .name(self.name.into())
                    .spawn(move || {
                        for job in queue {
                            // A panicking job must not take the engine thread with it.
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                        }
                    })
                    .ok()?;
                Some((jobs, handle.thread().id()))
            })
            .as_ref()
    }

    pub(super) async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        let (done, result) = tokio::sync::oneshot::channel();
        let (jobs, _) = self
            .worker()
            .ok_or_else(|| internal("Could not start the voice engine thread"))?;
        jobs.send(Box::new(move || {
            let _ = done.send(job());
        }))
        .map_err(|_| internal("The voice engine thread stopped"))?;
        result.await.map_err(internal)
    }

    /// Drops an engine where it has been running and returns once it is gone.
    pub(super) fn release<T: Send + 'static>(&self, engine: T) {
        let Some((jobs, id)) = self.worker() else {
            return;
        };
        if thread::current().id() == *id {
            return;
        }
        let (done, released) = mpsc::channel();
        if jobs
            .send(Box::new(move || {
                drop(engine);
                let _ = done.send(());
            }))
            .is_ok()
        {
            let _ = released.recv();
        }
    }
}

/// An engine that runs and is freed on its own thread, wherever its owner is dropped.
pub(super) struct Pinned<T: Send + 'static> {
    engine: Option<T>,
    thread: Arc<EngineThread>,
}

impl<T: Send + 'static> Pinned<T> {
    pub(super) fn new(engine: T, thread: Arc<EngineThread>) -> Self {
        Self {
            engine: Some(engine),
            thread,
        }
    }
}

impl<T: Send + 'static> std::ops::Deref for Pinned<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.engine.as_ref().expect("engine is present until drop")
    }
}

impl<T: Send + 'static> std::ops::DerefMut for Pinned<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.engine.as_mut().expect("engine is present until drop")
    }
}

impl<T: Send + 'static> Drop for Pinned<T> {
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            self.thread.release(engine);
        }
    }
}

/// Keeps the OpenMP runtime loaded once a speech library has brought it in. Unloading it with the
/// library strands its worker threads, and the next load starts a whole new team beside them.
#[cfg(target_os = "windows")]
pub(super) fn pin_openmp_runtime() {
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_PIN,
    };
    let name: Vec<u16> = "vcomp140.dll\0".encode_utf16().collect();
    let mut module = std::ptr::null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, name.as_ptr(), &mut module) };
}

#[cfg(not(target_os = "windows"))]
pub(super) fn pin_openmp_runtime() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn jobs_and_releases_share_one_thread() {
        let engine = Arc::new(EngineThread::new("verre-test-engine"));
        let first = engine.run(|| thread::current().id()).await.unwrap();
        let second = engine.run(|| thread::current().id()).await.unwrap();
        assert_eq!(first, second);
        assert_ne!(first, thread::current().id());

        struct Witness(mpsc::Sender<ThreadId>);
        impl Drop for Witness {
            fn drop(&mut self) {
                let _ = self.0.send(thread::current().id());
            }
        }
        let (seen, dropped_on) = mpsc::channel();
        engine.release(Witness(seen));
        assert_eq!(dropped_on.try_recv().unwrap(), first);
    }

    #[tokio::test]
    async fn releasing_from_the_engine_thread_does_not_deadlock() {
        let engine = Arc::new(EngineThread::new("verre-test-engine"));
        let inner = Arc::clone(&engine);
        engine.run(move || inner.release(())).await.unwrap();
    }

    #[tokio::test]
    async fn a_panicking_job_leaves_the_thread_usable() {
        let engine = EngineThread::new("verre-test-engine");
        assert!(engine.run(|| panic!("boom")).await.is_err());
        assert_eq!(engine.run(|| 7).await.unwrap(), 7);
    }
}
