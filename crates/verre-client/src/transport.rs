//! What the store needs from a connection to a core.

use std::{fmt, sync::Arc};

use serde_json::Value;
use verre_proto::rpc::{ErrorCode, RpcResponse, ServerEvent};

/// Which core a request goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Conn {
    /// The core of this computer.
    Device,
    /// The core the window shows: the same as `Device` unless another host is shown.
    Host,
    /// A saved host the window does not show, followed for what waits there.
    Watch(HostKey),
}

/// A saved host's id as the core issues it: 16 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostKey([u8; 16]);

impl HostKey {
    pub fn parse(id: &str) -> Option<Self> {
        if !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        id.as_bytes().try_into().ok().map(Self)
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("hexadecimal digits")
    }
}

pub trait Transport {
    /// Queues a request. While the connection is down it waits for the next one.
    fn send(&mut self, id: u64, method: &str, params: Value);
}

#[derive(Debug)]
pub enum Frame {
    Response(RpcResponse),
    Event(Arc<ServerEvent>),
    /// `reconnected` is true for every connection after the first.
    Open {
        info: Option<Box<verre_proto::rpc::AppInfo>>,
        reconnected: bool,
    },
    /// Requests already sent will never be answered; queued ones stay queued.
    Closed {
        lost: Vec<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestError {
    /// `None` when the connection dropped before an answer arrived.
    pub code: Option<ErrorCode>,
    pub message: String,
}

impl RequestError {
    pub fn disconnected() -> Self {
        Self {
            code: None,
            message: "Connection lost".into(),
        }
    }

    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn is(&self, code: ErrorCode) -> bool {
        self.code == Some(code)
    }

    pub fn is_disconnected(&self) -> bool {
        self.code.is_none()
    }

    /// Whether the agent asks the user to sign in.
    pub fn needs_sign_in(&self) -> bool {
        self.is(ErrorCode::AuthRequired)
            || self.message.to_ascii_lowercase().contains("authenticat")
    }
}

impl fmt::Display for RequestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
