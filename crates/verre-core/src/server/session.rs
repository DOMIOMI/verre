//! What one client connection does with its requests and events, whatever carries them: the
//! WebSocket that browsers and phones use, or channels to a UI inside this process.

use std::{collections::HashMap, sync::Arc};

use tokio::task::JoinSet;
use verre_proto::rpc::{ErrorCode, RpcError, RpcRequest, RpcResponse, ServerEvent};

use super::{auth, rpc, HttpState};
use crate::presence::PresenceGuard;

const MAX_REQUESTS: usize = 32;

pub(super) struct Session {
    state: Arc<HttpState>,
    client: auth::Client,
    connection: rpc::Connection,
    presence: PresenceGuard,
    requests: JoinSet<Finished>,
    /// The latest `threads.open` or `threads.rollback` of a thread, so that an older one finishing
    /// later does not take over the subscription.
    pending_opens: HashMap<String, u64>,
}

struct Finished {
    response: RpcResponse,
    connection: rpc::Connection,
    opened: Option<String>,
    priority: bool,
}

pub(super) struct Reply {
    pub(super) response: RpcResponse,
    pub(super) priority: bool,
    /// The client revoked its own pairing: close once this answer is delivered.
    pub(super) close: bool,
    /// Events the threads raised while the request ran, to deliver right after the answer.
    pub(super) replay: Vec<Arc<ServerEvent>>,
    /// Some of those events are gone, so the client must reload what it shows.
    pub(super) resync: bool,
}

impl Reply {
    fn new(response: RpcResponse, priority: bool) -> Self {
        Self {
            response,
            priority,
            close: false,
            replay: Vec::new(),
            resync: false,
        }
    }
}

impl Session {
    /// `connection` must already have completed `app.hello`.
    pub(super) fn new(
        state: Arc<HttpState>,
        client: auth::Client,
        mut connection: rpc::Connection,
    ) -> Self {
        let presence = state.core.presence_join(client.device_key());
        connection.presence = Some(presence.id());
        connection.remote = client.remote();
        Self {
            state,
            client,
            connection,
            presence,
            requests: JoinSet::new(),
            pending_opens: HashMap::new(),
        }
    }

    pub(super) fn presence_id(&self) -> u64 {
        self.presence.id()
    }

    /// Answers in order the requests that change what the connection follows. The others run
    /// concurrently and are answered by [`Session::finished`].
    pub(super) async fn receive(&mut self, request: RpcRequest) -> Option<Reply> {
        let self_revoke = request.method == "remote.revokeDevice"
            && request.params["deviceId"] == self.client.device_key();
        let thread_id = request.params["threadId"].as_str().map(str::to_owned);
        if request.method != "app.presence" {
            self.state.core.heard_from(self.presence.id());
            if request.method != "app.ping" {
                self.state.core.presence.used();
            }
        }
        let closes_thread = request.method == "threads.close";
        let priority = is_priority_method(&request.method);
        if self_revoke
            || matches!(
                request.method.as_str(),
                "threads.close" | "prefs.set" | "app.presence"
            )
        {
            if closes_thread {
                if let Some(id) = thread_id {
                    self.pending_opens.remove(&id);
                }
            }
            let response =
                rpc::dispatch(&self.state, &self.client, &mut self.connection, request).await;
            let mut reply = Reply::new(response, priority);
            reply.close = self_revoke && reply.response.error.is_none();
            if closes_thread {
                self.publish_open_threads();
            }
            return Some(reply);
        }
        if self.requests.len() >= MAX_REQUESTS {
            let response = RpcResponse {
                id: request.id,
                result: None,
                error: Some(RpcError {
                    code: ErrorCode::Busy,
                    message: "Too many concurrent requests".into(),
                }),
            };
            return Some(Reply::new(response, true));
        }
        let opened = thread_id
            .filter(|_| matches!(request.method.as_str(), "threads.open" | "threads.rollback"));
        if let Some(id) = &opened {
            self.pending_opens.insert(id.clone(), request.id);
        }
        let state = self.state.clone();
        let client = self.client.clone();
        let bodies_on_demand = self.connection.bodies_on_demand;
        self.requests.spawn(async move {
            let mut connection = rpc::Connection::default();
            connection.hello = true;
            connection.bodies_on_demand = bodies_on_demand;
            let response = rpc::dispatch(&state, &client, &mut connection, request).await;
            Finished {
                response,
                connection,
                opened,
                priority,
            }
        });
        None
    }

    pub(super) fn has_requests(&self) -> bool {
        !self.requests.is_empty()
    }

    /// The next concurrent request to finish. Only call while [`Session::has_requests`].
    pub(super) async fn finished(&mut self) -> Option<Reply> {
        let finished = self.requests.join_next().await?.ok()?;
        let mut reply = Reply::new(finished.response, finished.priority);
        let current = finished.opened.is_none_or(|id| {
            if self.pending_opens.get(&id) != Some(&reply.response.id) {
                return false;
            }
            self.pending_opens.remove(&id);
            true
        });
        if current {
            match self.connection.merge(finished.connection) {
                Some(events) => {
                    reply.replay = events
                        .into_iter()
                        .filter(|event| self.connection.accepts(event))
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|event| self.connection.shaped(event))
                        .collect();
                }
                None => reply.resync = true,
            }
            self.publish_open_threads();
        }
        Some(reply)
    }

    /// The form of a broadcast event this client receives, if it receives it at all.
    pub(super) fn event(&mut self, event: Arc<ServerEvent>) -> Option<Arc<ServerEvent>> {
        if !self.connection.accepts(&event) {
            return None;
        }
        if matches!(&*event, ServerEvent::RemoteUpdated { .. }) {
            return Some(Arc::new(ServerEvent::RemoteUpdated {
                status: auth::status(&self.state, Some(&self.client)),
            }));
        }
        Some(self.connection.shaped(event))
    }

    fn publish_open_threads(&self) {
        self.state
            .core
            .presence
            .set_open(self.presence.id(), self.connection.open_threads());
    }
}

/// Events a client can get back by reloading what it shows, so they are dropped under
/// backpressure in favour of one `app.resync`.
pub(super) fn is_recoverable_by_resync(event: &ServerEvent) -> bool {
    matches!(
        event,
        ServerEvent::AppResync {}
            | ServerEvent::Thread { .. }
            | ServerEvent::ThreadCompleted { .. }
            | ServerEvent::ThreadsUpserted { .. }
            | ServerEvent::ThreadsRemoved { .. }
            | ServerEvent::AgentsUpdated { .. }
            | ServerEvent::AgentChanged { .. }
            | ServerEvent::AgentOptionsChanged { .. }
            | ServerEvent::ProjectsUpdated { .. }
            | ServerEvent::IndexProgress { .. }
    )
}

fn is_priority_method(method: &str) -> bool {
    matches!(
        method,
        "app.ping"
            | "app.presence"
            | "threads.close"
            | "prefs.get"
            | "prefs.set"
            | "projects.list"
            | "threads.list"
            | "threads.active"
            | "agents.list"
            | "settings.get"
            | "voice.status"
            | "remote.revokeDevice"
    )
}
