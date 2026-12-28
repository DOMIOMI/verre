//! The core as a UI in the same process uses it: the sessions, permissions and ordering of the
//! local WebSocket client, exchanging typed values over channels instead of encoded frames.

use std::{fs::File, path::PathBuf, sync::Arc, time::Duration};

use tokio::sync::{broadcast, mpsc};
use verre_agent_api::{AgentError, Result};
use verre_proto::rpc::{Attachment, RpcRequest, RpcResponse, ServerEvent, WorkspaceFileParams};

use super::{
    auth::Client,
    hosts, rpc,
    session::{is_recoverable_by_resync, Reply, Session},
    HttpState,
};
use crate::{attachments, internal};

/// The UI inside this process is the machine's own user, so it needs no session token.
const IN_PROCESS: Client = Client::Local { token_hash: None };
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

    /// The same connection to a saved host, relayed through this machine's pairing there. It
    /// closes when the host cannot be reached; `app.hello` is answered by the host.
    pub fn connect_host(&self, id: &str) -> LocalConnection {
        let (requests, incoming) = mpsc::channel(REQUEST_QUEUE);
        let (outgoing, frames) = mpsc::channel(FRAME_QUEUE);
        self.runtime.spawn(hosts::relay_local(
            self.state.clone(),
            id.to_owned(),
            incoming,
            outgoing,
        ));
        LocalConnection { requests, frames }
    }

    /// Stores an image on a saved host. Call on the server's runtime.
    pub async fn add_host_image(
        &self,
        id: &str,
        data: Vec<u8>,
    ) -> std::result::Result<Attachment, AttachError> {
        if data.len() > attachments::IMAGE_LIMIT {
            return Err(AttachError::TooLarge);
        }
        hosts::upload_image(&self.state, id, data).await
    }

    pub async fn host_attachment(&self, id: &str, reference: &str) -> Result<Vec<u8>> {
        hosts::read_image(&self.state, id, reference).await
    }

    pub async fn remove_host_attachment(&self, id: &str, reference: &str) -> Result<()> {
        hosts::remove_image(&self.state, id, reference).await
    }

    /// Stores an image the UI holds in memory, as `POST /api/attachments` does.
    pub async fn add_image(&self, data: Vec<u8>) -> std::result::Result<Attachment, AttachError> {
        if data.len() > attachments::IMAGE_LIMIT {
            return Err(AttachError::TooLarge);
        }
        let core = self.state.core.clone();
        self.blocking(move || attachments::store(&core.home, IN_PROCESS.device_key(), &data))
            .await
    }

    /// Stores an image file on this machine.
    pub async fn add_image_file(
        &self,
        path: PathBuf,
    ) -> std::result::Result<Attachment, AttachError> {
        let core = self.state.core.clone();
        self.blocking(move || attachments::store_file(&core.home, IN_PROCESS.device_key(), &path))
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
        let device = IN_PROCESS.device_key();
        let core = self.state.core.clone();
        self.runtime
            .spawn_blocking(move || attachments::read(&core.home, device, &id))
            .await
            .map_err(internal)?
    }

    pub fn remove_attachment(&self, id: &str) -> Result<()> {
        let device = IN_PROCESS.device_key();
        attachments::remove(&self.state.core.home, device, id)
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

async fn run(
    state: Arc<HttpState>,
    mut requests: mpsc::Receiver<RpcRequest>,
    frames: mpsc::Sender<LocalFrame>,
) {
    let mut stopping = state.stopping.clone();
    let client = IN_PROCESS;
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

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::{home::Home, registry::Registry, server::Server, Core};

    async fn answer(
        connection: &mut LocalConnection,
        id: u64,
        method: &str,
        params: Value,
    ) -> Value {
        let request = RpcRequest {
            id,
            method: method.into(),
            params,
        };
        connection.requests.send(request).await.unwrap();
        loop {
            match connection
                .frames
                .recv()
                .await
                .expect("the connection stays open")
            {
                LocalFrame::Response(response) if response.id == id => {
                    assert!(response.error.is_none(), "{method}: {:?}", response.error);
                    return response.result.unwrap_or_default();
                }
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn the_ui_in_this_process_connects_without_a_stored_session() {
        let root = tempfile::tempdir().unwrap();
        let home = Home::open(root.path().join(".verre"), root.path().into()).unwrap();
        let core = Core::new(home, Registry::default());
        let server = Server::bind(core.clone(), Some(0)).await.unwrap();
        let local = server.local();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve(async {
            let _ = stopped.await;
        }));
        let mut connection = local.connect();
        let hello = answer(
            &mut connection,
            1,
            "app.hello",
            json!({"clientName": "test", "protocolVersion": verre_proto::PROTOCOL_VERSION}),
        )
        .await;
        assert_eq!(hello["remoteClient"], false);
        answer(&mut connection, 2, "settings.get", json!({})).await;
        assert!(core
            .home
            .read_state(|state| state.local_session_hashes.is_empty()));
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
    }
}
