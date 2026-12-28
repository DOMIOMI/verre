//! Voice input rules without I/O, ported from the web's recorder and voice button.

mod audio;
mod flow;
mod text;

pub use audio::{mono, AudioSegment, Recorder, Recording};
pub use flow::{Act, Gesture, Phase, Polish, Session, Source};
pub use text::{context_terms, insert_transcript, size_label, stitch_transcript, Inserted, Span};
