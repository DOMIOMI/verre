//! The core inside this process, and the tasks that carry frames and effects between it and the
//! UI thread.

use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, anyhow};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use verre_client::{
    Conn, Frame,
    store::{AttachmentSource, Request, UploadError, Uploaded},
};
use verre_core::{
    Core,
    home::Home,
    registry::Registry,
    server::{AttachError, LocalFrame, LocalServer, Server},
};
use verre_proto::{
    PROTOCOL_VERSION,
    rpc::{AppInfo, RpcRequest, RpcResponse},
};

/// What arrives on the UI thread.
pub enum Incoming {
    Frame(Conn, Frame),
    Uploaded(u64, Result<Uploaded, UploadError>),
    Attachment(u64, Result<Arc<[u8]>, UploadError>),
}

pub struct Backend {
    pub core: Arc<Core>,
    pub local: LocalServer,
    runtime: tokio::runtime::Runtime,
    incoming: mpsc::UnboundedSender<Incoming>,
    receiver: std::sync::Mutex<Option<mpsc::UnboundedReceiver<Incoming>>>,
    device: std::sync::Mutex<mpsc::UnboundedSender<Request>>,
    recovery: mpsc::UnboundedSender<Value>,
    shutdown: std::sync::Mutex<Option<(oneshot::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

impl Backend {
    pub fn start() -> anyhow::Result<Arc<Self>> {
        let runtime = verre_core::runtime().context("Could not start the async runtime")?;
        let home = Home::discover().map_err(|error| anyhow!("{error}"))?;
        let registry =
            Registry::from_settings(&home.settings()).map_err(|error| anyhow!("{error}"))?;
        let core = Core::new(home, registry);
        let server = runtime
            .block_on(Server::bind(core.clone(), None))
            .map_err(|error| anyhow!("{error}"))?;
        let local = {
            let _context = runtime.enter();
            server.local()
        };
        let (stop, stopped) = oneshot::channel::<()>();
        let (done_tx, done) = std::sync::mpsc::channel();
        runtime.spawn(async move {
            if let Err(error) = server
                .serve(async move {
                    let _ = stopped.await;
                })
                .await
            {
                eprintln!("verre core stopped: {error}");
            }
            let _ = done_tx.send(());
        });
        let (incoming, receiver) = mpsc::unbounded_channel();
        let device = connect_local(&runtime, &local, incoming.clone());
        let (recovery, mut writes) = mpsc::unbounded_channel::<Value>();
        let writer = core.clone();
        runtime.spawn(async move {
            // One writer, so a later snapshot never lands before an earlier one.
            while let Some(mut value) = writes.recv().await {
                while let Ok(newer) = writes.try_recv() {
                    value = newer;
                }
                let core = writer.clone();
                let written = tokio::task::spawn_blocking(move || {
                    core.home.desktop_recovery(Some(value)).map(|_| ())
                })
                .await;
                if let Ok(Err(error)) = written {
                    eprintln!("Could not store drafts: {error}");
                }
            }
        });
        Ok(Arc::new(Self {
            core,
            local,
            runtime,
            incoming,
            receiver: std::sync::Mutex::new(Some(receiver)),
            device: std::sync::Mutex::new(device),
            recovery,
            shutdown: std::sync::Mutex::new(Some((stop, done))),
        }))
    }

    /// The frames for the UI thread; taken once.
    pub fn take_receiver(&self) -> Option<mpsc::UnboundedReceiver<Incoming>> {
        self.receiver.lock().unwrap().take()
    }

    pub fn recovery_snapshot(&self) -> Option<Value> {
        self.core.home.desktop_recovery(None).ok().flatten()
    }

    pub fn send(&self, request: Request) {
        match request.conn {
            Conn::Device | Conn::Host => {
                let _ = self.device.lock().unwrap().send(request);
            }
        }
    }

    pub fn write_recovery(&self, value: Value) {
        let _ = self.recovery.send(value);
    }

    pub fn upload(&self, attachment: u64, source: AttachmentSource) {
        let local = self.local.clone();
        let incoming = self.incoming.clone();
        self.runtime.spawn(async move {
            let stored = match source {
                AttachmentSource::Bytes(bytes) => local.add_image(bytes.to_vec()).await,
                AttachmentSource::Path(path) => local.add_image_file(path).await,
            };
            let result = stored
                .map(|stored| Uploaded {
                    reference: stored.id,
                    mime_type: stored.mime_type,
                    size: stored.size_bytes,
                })
                .map_err(|error| match error {
                    AttachError::TooLarge => UploadError::TooLarge,
                    AttachError::NotAnImage => UploadError::NotImage,
                    AttachError::Failed(error) => UploadError::Failed(error.to_string()),
                });
            let _ = incoming.send(Incoming::Uploaded(attachment, result));
        });
    }

    pub fn read_attachment(&self, attachment: u64, reference: String) {
        let local = self.local.clone();
        let incoming = self.incoming.clone();
        self.runtime.spawn(async move {
            let result = local
                .attachment(reference)
                .await
                .map(|(_, bytes)| Arc::<[u8]>::from(bytes))
                .map_err(|error| {
                    if error.code == verre_proto::rpc::ErrorCode::NotFound {
                        UploadError::Gone
                    } else {
                        UploadError::Failed(error.to_string())
                    }
                });
            let _ = incoming.send(Incoming::Attachment(attachment, result));
        });
    }

    pub fn remove_attachment(&self, reference: &str) {
        if let Err(error) = self.local.remove_attachment(reference) {
            eprintln!("Could not remove an attachment: {error}");
        }
    }

    /// Stops agents and the server, waiting at most a few seconds.
    pub fn shutdown(&self) {
        let Some((stop, done)) = self.shutdown.lock().unwrap().take() else {
            return;
        };
        let _ = stop.send(());
        let _ = done.recv_timeout(Duration::from_secs(3));
    }
}

fn connect_local(
    runtime: &tokio::runtime::Runtime,
    local: &LocalServer,
    incoming: mpsc::UnboundedSender<Incoming>,
) -> mpsc::UnboundedSender<Request> {
    let (requests, mut outgoing) = mpsc::unbounded_channel::<Request>();
    let _context = runtime.enter();
    let mut connection = local.connect();
    runtime.spawn(async move {
        let hello = RpcRequest {
            id: 0,
            method: "app.hello".into(),
            params: json!({"clientName": "verre-native", "protocolVersion": PROTOCOL_VERSION}),
        };
        if connection.requests.send(hello).await.is_err() {
            return;
        }
        let info = match connection.frames.recv().await {
            Some(LocalFrame::Response(RpcResponse {
                result: Some(result),
                ..
            })) => serde_json::from_value::<AppInfo>(result).map_err(|error| error.to_string()),
            other => Err(format!("unexpected answer: {other:?}")),
        };
        let info = match info {
            Ok(info) => info,
            Err(error) => {
                eprintln!("Could not connect to the core: {error}");
                let closed = Frame::Closed { lost: vec![] };
                let _ = incoming.send(Incoming::Frame(Conn::Device, closed));
                return;
            }
        };
        let open = Frame::Open {
            info: Some(Box::new(info)),
            reconnected: false,
        };
        let _ = incoming.send(Incoming::Frame(Conn::Device, open));
        loop {
            tokio::select! {
                request = outgoing.recv() => {
                    let Some(request) = request else { return };
                    let request = RpcRequest {
                        id: request.id,
                        method: request.method.into(),
                        params: request.params,
                    };
                    if connection.requests.send(request).await.is_err() {
                        break;
                    }
                }
                frame = connection.frames.recv() => {
                    let frame = match frame {
                        Some(LocalFrame::Response(response)) => Frame::Response(response),
                        Some(LocalFrame::Event(event)) => Frame::Event(event),
                        None => break,
                    };
                    if incoming.send(Incoming::Frame(Conn::Device, frame)).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = incoming.send(Incoming::Frame(
            Conn::Device,
            Frame::Closed { lost: vec![] },
        ));
    });
    requests
}
