//! The UI state of a Verre client, without any I/O: the rules of the web client
//! (`apps/web/src/state`), driven by the frames of a core connection.

pub mod agents;
pub mod composer;
pub mod drafts;
pub mod export;
pub mod format;
pub mod i18n;
pub mod keyboard;
pub mod limits;
pub mod notify;
pub mod prefs;
pub mod questions;
pub mod sidebar;
pub mod store;
pub mod theme;
pub mod thread_state;
pub mod timeline;
pub mod transport;
pub mod updates;

pub use store::Store;
pub use transport::{Conn, Frame, RequestError, Transport};
