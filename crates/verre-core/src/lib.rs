use std::time::{SystemTime, UNIX_EPOCH};

use verre_agent_api::AgentError;
use verre_proto::rpc::ErrorCode;

mod attachments;
mod collapsed;
pub mod files;
mod history;
pub mod home;
mod hostname;
mod links;
mod locations;
mod manage;
mod memory;
mod presence;
mod push;
mod rate_limits;
pub mod registry;
#[cfg(target_os = "linux")]
pub mod self_update;
pub mod server;
pub mod service;
mod sessions;
pub mod storage;
mod touched;
pub mod update_feed;
pub mod updater;
mod voice;
mod watch;
pub mod workspace;

pub use hostname::hostname;
pub use service::{Core, WindowTheme};
pub use voice::run_voice_worker_if_requested;

/// Requests, events and timers need few threads, and anything that takes long runs on the blocking
/// pool. Four leave room for a worker held up by a slow disk while others serve. The default of one
/// per logical processor costs dozens of threads on a large machine and buys nothing here.
const RUNTIME_WORKERS: usize = 4;

/// The runtime every Verre executable runs the core on.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let processors = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(processors.min(RUNTIME_WORKERS))
        .enable_all()
        .build()
}

fn internal(error: impl std::fmt::Display) -> AgentError {
    AgentError::new(ErrorCode::Internal, error.to_string())
}

fn bad_request(message: impl Into<String>) -> AgentError {
    AgentError::new(ErrorCode::BadRequest, message)
}

fn not_found(message: impl Into<String>) -> AgentError {
    AgentError::new(ErrorCode::NotFound, message)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn page_limit(limit: Option<u32>, default: u32, max: u32) -> usize {
    limit.unwrap_or(default).clamp(1, max) as usize
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_runtime_has_a_few_workers_however_many_processors() {
        let runtime = super::runtime().unwrap();
        let processors = std::thread::available_parallelism().unwrap().get();
        assert_eq!(
            runtime.metrics().num_workers(),
            processors.min(super::RUNTIME_WORKERS)
        );
    }
}
