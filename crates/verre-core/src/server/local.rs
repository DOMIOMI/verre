//! The core as a UI in the same process uses it: the sessions, permissions and ordering of the
//! local WebSocket client, exchanging typed values over channels instead of encoded frames.

use std::{fs::File, path::PathBuf, sync::Arc, time::Duration};

use tokio::sync::{broadcast, mpsc};
use verre_agent_api::{AgentError, Result};
use verre_proto::rpc::{
    Attachment, ErrorCode, RpcRequest, RpcResponse, ServerEvent, WorkspaceFileParams,
};

use super::{
    auth::Client,
    rpc,
    session::{is_recoverable_by_resync, Reply, Session},
    HttpState, RequestHost,
};
use crate::{attachments, internal};

const REQUEST_QUEUE: usize = 64;
const FRAME_QUEUE: usize = 1024;
/// Room kept for answers and other events when thread events back up.
const FRAME_RESERVE: usize = 64;
/// A connection that sends nothing for 75 s no longer counts as on screen. A channel cannot lose
/// its network, so this end keeps it alive on the UI's behalf.
const PRESENCE_INTERVAL: Duration = Duration::from_secs(25);

#[derive(Debug)]
pub enum LocalFrame {
    Response(RpcResponse),
    /// `app.resync` arrives here too, as [`ServerEvent::AppResync`].
    Event(Arc<ServerEvent>),
}

pub struct LocalConnection {
    /// The first request must be `app.hello`; its `session` is ignored.
    pub requests: mpsc::Sender<RpcRequest>,
    pub frames: mpsc::Receiver<LocalFrame>,
}

/// Why an image could not be attached.
#[derive(Debug)]
pub enum AttachError {
    TooLarge,
    NotAnImage,
    Failed(AgentError),
}

/// Access to a running server from inside its process.
#[derive(Clone)]
pub struct LocalServer {
    pub(super) state: Arc<HttpState>,
    pub(super) runtime: tokio::runtime::Handle,
}

impl LocalServer {
    pub fn connect(&self) -> LocalConnection {
        let (requests, incoming) = mpsc::channel(REQUEST_QUEUE);
        let (outgoing, frames) = mpsc::channel(FRAME_QUEUE);
        self.runtime
            .spawn(run(self.state.clone(), incoming, outgoing));
        LocalConnection { requests, frames }
    }

    fn client(&self) -> Result<Client> {
        local_client(&self.state)
    }

    /// Stores an image the UI holds in memory, as `POST /api/attachments` does.
    pub async fn add_image(&self, data: Vec<u8>) -> std::result::Result<Attachment, AttachError> {
        if data.len() > attachments::IMAGE_LIMIT {
            return Err(AttachError::TooLarge);
        }
        let device = self
            .client()
            .map_err(AttachError::Failed)?
            .device_key()
            .to_owned();
        let core = self.state.core.clone();
        self.blocking(move || attachments::store(&core.home, &device, &data))
            .await
    }

    /// Stores an image file on this machine.
    pub async fn add_image_file(
        &self,
        path: PathBuf,
    ) -> std::result::Result<Attachment, AttachError> {
        let device = self
            .client()
            .map_err(AttachError::Failed)?
            .device_key()
            .to_owned();
        let core = self.state.core.clone();
        self.blocking(move || attachments::store_file(&core.home, &device, &path))
            .await
    }

    async fn blocking(
        &self,
        store: impl FnOnce() -> Result<std::result::Result<Attachment, attachments::Rejected>>
            + Send
            + 'static,
    ) -> std::result::Result<Attachment, AttachError> {
        let stored = self
            .runtime
            .spawn_blocking(store)
            .await
            .map_err(|error| AttachError::Failed(internal(error)))?
            .map_err(AttachError::Failed)?;
        stored.map_err(|rejected| match rejected {
            attachments::Rejected::TooLarge => AttachError::TooLarge,
            attachments::Rejected::NotAnImage => AttachError::NotAnImage,
        })
    }

    /// The MIME type and bytes of a stored attachment.
    pub async fn attachment(&self, id: String) -> Result<(&'static str, Vec<u8>)> {
        let device = self.client()?.device_key().to_owned();
        let core = self.state.core.clone();
        self.runtime
            .spawn_blocking(move || attachments::read(&core.home, &device, &id))
            .await
            .map_err(internal)?
    }

    pub fn remove_attachment(&self, id: &str) -> Result<()> {
        let device = self.client()?.device_key().to_owned();
        attachments::remove(&self.state.core.home, &device, id)
    }

    /// Opens a workspace PDF, as `GET /api/workspace/file` does: the file, its size and name.
    pub async fn workspace_pdf(&self, params: WorkspaceFileParams) -> Result<(File, u64, String)> {
        let core = self.state.core.clone();
        self.runtime
            .spawn(async move { core.open_workspace_pdf(params, false).await })
            .await
            .map_err(internal)?
    }
}

fn local_client(state: &HttpState) -> Result<Client> {
    state
        .auth
        .client(state, &state.core.home.local_token(), &RequestHost::Local)
        .ok_or_else(|| AgentError::new(ErrorCode::Unauthorized, "The local session is not valid"))
}

async fn run(
    state: Arc<HttpState>,
    mut requests: mpsc::Receiver<RpcRequest>,
    frames: mpsc::Sender<LocalFrame>,
) {
    let mut stopping = state.stopping.clone();
    let Ok(client) = local_client(&state) else {
        return;
    };
    let mut connection = rpc::Connection::default();
    while !connection.hello {
        let request = tokio::select! {
            _ = stopping.changed() => return,
            request = requests.recv() => request,
        };
        let Some(request) = request else { return };
        let response = rpc::dispatch(&state, &client, &mut connection, request).await;
        if frames.send(LocalFrame::Response(response)).await.is_err() {
            return;
        }
    }
    let mut events = state.core.events.subscribe();
    let mut session = Session::new(state.clone(), client, connection);
    let mut alive = tokio::time::interval(PRESENCE_INTERVAL);
    let mut resync = false;
    while !*stopping.borrow() {
        tokio::select! {
            _ = stopping.changed() => return,
            _ = alive.tick() => state.core.heard_from(session.presence_id()),
            permit = frames.reserve(), if resync => {
                let Ok(permit) = permit else { return };
                resync = false;
                permit.send(LocalFrame::Event(Arc::new(ServerEvent::AppResync {})));
            }
            request = requests.recv() => {
                let Some(request) = request else { return };
                if let Some(reply) = session.receive(request).await {
                    if !deliver(&frames, reply, &mut resync).await {
                        return;
                    }
                }
            }
            reply = session.finished(), if session.has_requests() => {
                if let Some(reply) = reply {
                    if !deliver(&frames, reply, &mut resync).await {
                        return;
                    }
                }
            }
            event = events.recv() => {
                let event = match event {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        resync = true;
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                let Some(event) = session.event(event) else { continue };
                if matches!(*event, ServerEvent::AppResync {}) {
                    resync = true;
                } else if is_recoverable_by_resync(&event) {
                    if !resync
                        && (frames.capacity() <= FRAME_RESERVE
                            || frames.try_send(LocalFrame::Event(event)).is_err())
                    {
                        resync = true;
                    }
                } else if frames.send(LocalFrame::Event(event)).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn deliver(frames: &mpsc::Sender<LocalFrame>, reply: Reply, resync: &mut bool) -> bool {
    let close = reply.close;
    *resync |= reply.resync;
    if frames
        .send(LocalFrame::Response(reply.response))
        .await
        .is_err()
    {
        return false;
    }
    for event in reply.replay {
        if frames.send(LocalFrame::Event(event)).await.is_err() {
            return false;
        }
    }
    !close
}
