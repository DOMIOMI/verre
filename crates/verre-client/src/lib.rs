//! The UI state of a Verre client, without any I/O: the rules of the web client
//! (`apps/web/src/state`), driven by the frames of a core connection.

pub mod agents;
pub mod chart;
pub mod checks;
pub mod composer;
pub mod drafts;
pub mod export;
pub mod find;
pub mod format;
mod html;
pub mod i18n;
pub mod keyboard;
pub mod limits;
pub mod markdown;
pub mod math;
pub mod notify;
pub mod open_with;
pub mod outline;
pub mod palette;
pub mod prefs;
pub mod questions;
pub mod quote;
pub mod selection;
pub mod sidebar;
pub mod store;
pub mod tables;
pub mod terminal;
pub mod theme;
pub mod thread_state;
pub mod timeline;
pub mod transport;
pub mod turns;
pub mod unfinished;
pub mod updates;
pub mod voice;

pub use store::Store;
pub use transport::{Conn, Frame, RequestError, Transport};
