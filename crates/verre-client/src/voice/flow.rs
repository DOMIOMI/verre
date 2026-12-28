//! Tap-or-hold, the hold shortcut and what a dictation session has typed so far.

use super::{stitch_transcript, Recording, Span};
use crate::keyboard::Press;

/// A shorter press toggles; a longer one is push-to-talk.
const HOLD_MS: i64 = 300;
/// Longer than any gap between a keyboard's repeats, so a lost key release cannot wedge the key.
const REPEAT_GAP_MS: i64 = 1_100;
/// Clips shorter than this are noise, unless they finish a phrase already sent.
const MIN_CLIP_MS: u64 = 250;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Starting,
    Recording,
    Transcribing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Pointer,
    Keyboard,
}

/// What a press or release asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Begin,
    Stop,
    Cancel,
}

/// Turns presses and releases into starting and stopping.
#[derive(Debug, Default)]
pub struct Gesture {
    hold: Option<(i64, Source, String)>,
    pressed_at: i64,
    /// The shortcut last seen held down, and when.
    key_down: Option<(i64, Press)>,
}

impl Gesture {
    /// `shortcut` is remembered so that rebinding during a hold cannot strand it.
    pub fn press(
        &mut self,
        now: i64,
        source: Source,
        shortcut: &str,
        phase: Phase,
        can_begin: bool,
    ) -> Act {
        if source == Source::Keyboard {
            let pressed = Press::parse(shortcut).unwrap_or_default();
            let repeat = self
                .key_down
                .replace((now, pressed))
                .is_some_and(|(seen, _)| now - seen < REPEAT_GAP_MS);
            if repeat {
                return Act::Nothing;
            }
        }
        // A new pointer press means the previous one ended, even if its release never arrived.
        let held = self.hold.as_ref().is_some_and(|(_, held_by, _)| {
            source == Source::Keyboard || *held_by == Source::Keyboard
        });
        match phase {
            Phase::Recording if !held => {
                self.hold = None;
                Act::Stop
            }
            // The second press of a double click must not undo the first.
            Phase::Starting if !held && now - self.pressed_at >= HOLD_MS => {
                self.hold = None;
                Act::Cancel
            }
            Phase::Idle if can_begin => {
                self.pressed_at = now;
                self.hold = Some((now, source, shortcut.to_owned()));
                Act::Begin
            }
            _ => Act::Nothing,
        }
    }

    fn release(&mut self, now: i64, interrupted: bool, phase: Phase) -> Act {
        let Some((started, source, _)) = self.hold.take() else {
            return Act::Nothing;
        };
        // A short tap stays recording; only an interrupted keyboard hold ends even when short.
        if now - started < HOLD_MS && (!interrupted || source == Source::Pointer) {
            return Act::Nothing;
        }
        match phase {
            Phase::Recording => Act::Stop,
            Phase::Starting => Act::Cancel,
            _ => Act::Nothing,
        }
    }

    pub fn pointer_up(&mut self, now: i64, phase: Phase) -> Act {
        match self.hold {
            Some((_, Source::Pointer, _)) => self.release(now, false, phase),
            _ => Act::Nothing,
        }
    }

    /// A key that is not a modifier came up.
    pub fn key_up(&mut self, now: i64, key: &str, phase: Phase) -> Act {
        if self.key_down.as_ref().is_some_and(|(_, s)| s.key == key) {
            self.key_down = None;
        }
        if self.held_shortcut().is_some_and(|s| s.key == key) {
            self.release(now, false, phase)
        } else {
            Act::Nothing
        }
    }

    /// The modifiers now held, after one of them changed.
    pub fn modifiers(&mut self, now: i64, held: &Press, phase: Phase) -> Act {
        let lost = self.held_shortcut().is_some_and(|wanted| {
            (wanted.primary && !held.primary)
                || (wanted.ctrl && !held.ctrl)
                || (wanted.alt && !held.alt)
                || (wanted.shift && !held.shift)
        });
        // macOS sends no key release while ⌘ is held.
        if self.key_down.as_ref().is_some_and(|(_, s)| !s.is_bare())
            && !held.primary
            && !held.ctrl
            && !held.alt
        {
            self.key_down = None;
        }
        if lost {
            self.release(now, false, phase)
        } else {
            Act::Nothing
        }
    }

    /// The window lost the keyboard and pointer.
    pub fn blur(&mut self, now: i64, phase: Phase) -> Act {
        self.key_down = None;
        self.release(now, true, phase)
    }

    fn held_shortcut(&self) -> Option<Press> {
        match &self.hold {
            Some((_, Source::Keyboard, shortcut)) => Press::parse(shortcut),
            _ => None,
        }
    }

    pub fn held_by(&self) -> Option<Source> {
        self.hold.as_ref().map(|(_, source, _)| *source)
    }

    /// Recording ended some other way; its release has nothing left to do.
    pub fn clear(&mut self) {
        self.hold = None;
    }
}

/// What polishing does to the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Polish {
    Nothing,
    KeptOriginal,
    /// The span now holding the polished text, for undoing it.
    Applied(Span),
}

/// What one recording has recognised and typed.
#[derive(Debug, Default)]
pub struct Session {
    raw: String,
    span: Option<Span>,
    inserted: bool,
    /// A segment was sent while recording.
    emitted: bool,
    /// A transcription error was already shown.
    pub failed: bool,
}

impl Session {
    pub fn keep_live(&mut self, duration_ms: u64) -> bool {
        let keep = duration_ms >= MIN_CLIP_MS;
        self.emitted |= keep;
        keep
    }

    pub fn keep_final(&self, duration_ms: u64) -> bool {
        self.emitted || duration_ms >= MIN_CLIP_MS
    }

    /// Types a recognised segment. `write` returns `None` when the span it was given no longer
    /// holds what it did.
    pub fn add(
        &mut self,
        piece: &str,
        overlapped: bool,
        mut write: impl FnMut(&str, Option<&Span>) -> Option<Span>,
    ) {
        let piece = piece.trim();
        if piece.is_empty() {
            return;
        }
        self.inserted = true;
        let next = stitch_transcript(&self.raw, piece, overlapped);
        if let Some(span) = &self.span {
            if let Some(updated) = write(&next, Some(span)) {
                self.span = Some(updated);
                self.raw = next;
            } else {
                // The user edited it; only the new piece is added.
                self.span = write(piece, None);
                self.raw = piece.to_owned();
            }
        } else {
            self.span = write(&next, None);
            self.raw = next;
        }
    }

    /// Everything recognised, for polishing.
    pub fn transcript(&self) -> &str {
        self.raw.trim()
    }

    pub fn polish(
        &mut self,
        text: &str,
        changed: bool,
        fell_back: bool,
        mut write: impl FnMut(&str, Option<&Span>) -> Option<Span>,
    ) -> Polish {
        if fell_back {
            return Polish::KeptOriginal;
        }
        let polished = text.trim();
        let updated = match &self.span {
            Some(span) if changed && !polished.is_empty() => write(polished, Some(span)),
            _ => None,
        };
        match updated {
            Some(span) => {
                self.span = Some(span.clone());
                Polish::Applied(span)
            }
            None => Polish::Nothing,
        }
    }

    /// The message for a recording that typed nothing.
    pub fn nothing_heard(&self, recording: &Recording) -> Option<&'static str> {
        (!self.inserted && !self.failed).then_some(if recording.captured_ms == 0 {
            "voice.noAudio"
        } else if recording.heard_speech {
            "voice.empty"
        } else {
            "voice.silent"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::insert_transcript;

    const KEY: &str = "mod+shift+m";

    fn modifiers(primary: bool, shift: bool) -> Press {
        Press {
            primary,
            shift,
            ..Press::default()
        }
    }

    #[test]
    fn a_tap_toggles_and_a_hold_is_push_to_talk() {
        let mut gesture = Gesture::default();
        let pointer = Source::Pointer;
        assert_eq!(
            gesture.press(0, pointer, KEY, Phase::Idle, true),
            Act::Begin
        );
        assert_eq!(gesture.pointer_up(100, Phase::Recording), Act::Nothing);
        assert_eq!(
            gesture.press(900, pointer, KEY, Phase::Recording, true),
            Act::Stop
        );
        assert_eq!(
            gesture.press(2000, pointer, KEY, Phase::Idle, true),
            Act::Begin
        );
        assert_eq!(gesture.pointer_up(2300, Phase::Recording), Act::Stop);
        assert_eq!(
            gesture.press(3000, pointer, KEY, Phase::Idle, false),
            Act::Nothing
        );
    }

    #[test]
    fn releasing_before_the_microphone_starts_cancels() {
        let mut gesture = Gesture::default();
        gesture.press(0, Source::Pointer, KEY, Phase::Idle, true);
        assert_eq!(gesture.pointer_up(500, Phase::Starting), Act::Cancel);
    }

    #[test]
    fn a_double_click_does_not_cancel_the_start() {
        let mut gesture = Gesture::default();
        let pointer = Source::Pointer;
        gesture.press(0, pointer, KEY, Phase::Idle, true);
        gesture.pointer_up(50, Phase::Starting);
        assert_eq!(
            gesture.press(120, pointer, KEY, Phase::Starting, true),
            Act::Nothing
        );
        assert_eq!(
            gesture.press(400, pointer, KEY, Phase::Starting, true),
            Act::Cancel
        );
    }

    #[test]
    fn releasing_any_key_of_the_shortcut_ends_its_hold() {
        let start = |gesture: &mut Gesture, at| {
            assert_eq!(
                gesture.press(at, Source::Keyboard, KEY, Phase::Idle, true),
                Act::Begin
            );
        };
        let mut gesture = Gesture::default();
        start(&mut gesture, 0);
        // Repeats while held do nothing, and a pointer press does not end a keyboard hold.
        assert_eq!(
            gesture.press(500, Source::Keyboard, KEY, Phase::Recording, true),
            Act::Nothing
        );
        assert_eq!(
            gesture.press(530, Source::Pointer, KEY, Phase::Recording, true),
            Act::Nothing
        );
        assert_eq!(gesture.pointer_up(540, Phase::Recording), Act::Nothing);
        assert_eq!(gesture.key_up(550, "x", Phase::Recording), Act::Nothing);
        assert_eq!(gesture.key_up(600, "m", Phase::Recording), Act::Stop);
        start(&mut gesture, 2000);
        assert_eq!(
            gesture.modifiers(2400, &modifiers(true, true), Phase::Recording),
            Act::Nothing
        );
        assert_eq!(
            gesture.modifiers(2500, &modifiers(true, false), Phase::Recording),
            Act::Stop
        );
    }

    #[test]
    fn a_tapped_shortcut_toggles_even_when_its_release_is_lost() {
        let mut gesture = Gesture::default();
        let key = Source::Keyboard;
        gesture.press(0, key, KEY, Phase::Idle, true);
        assert_eq!(gesture.key_up(80, "m", Phase::Recording), Act::Nothing);
        assert_eq!(
            gesture.press(600, key, KEY, Phase::Recording, true),
            Act::Stop
        );
        // No key_up: a press after longer than any repeat gap still counts.
        assert_eq!(gesture.press(2000, key, KEY, Phase::Idle, true), Act::Begin);
    }

    #[test]
    fn blur_ends_a_keyboard_hold_but_keeps_a_short_pointer_tap() {
        let mut gesture = Gesture::default();
        gesture.press(0, Source::Keyboard, KEY, Phase::Idle, true);
        assert_eq!(gesture.blur(50, Phase::Recording), Act::Stop);
        gesture.press(1000, Source::Pointer, KEY, Phase::Idle, true);
        assert_eq!(gesture.blur(1050, Phase::Recording), Act::Nothing);
    }

    #[test]
    fn types_segments_live_and_keeps_an_edit() {
        let mut draft = String::new();
        let mut session = Session::default();
        let add = |session: &mut Session, draft: &mut String, piece: &str| {
            session.add(piece, false, |text, previous| {
                let inserted = insert_transcript(draft, draft.len()..draft.len(), text, previous)?;
                *draft = inserted.draft;
                Some(inserted.span)
            });
        };
        add(&mut session, &mut draft, "one");
        add(&mut session, &mut draft, "two");
        assert_eq!(
            (draft.as_str(), session.transcript()),
            ("one two", "one two")
        );
        draft = "1 two".into();
        add(&mut session, &mut draft, "three");
        assert_eq!(
            (draft.as_str(), session.transcript()),
            ("1 two three", "three")
        );
        assert_eq!(
            session.polish("Three.", true, false, |text, previous| {
                let inserted = insert_transcript(&draft, 0..0, text, previous)?;
                draft = inserted.draft;
                Some(inserted.span)
            }),
            Polish::Applied(Span {
                start: 6,
                text: "Three.".into()
            })
        );
        assert_eq!(draft, "1 two Three.");
        assert_eq!(
            session.polish("x", true, true, |_, _| None),
            Polish::KeptOriginal
        );
        assert_eq!(
            session.polish("x", false, false, |_, _| None),
            Polish::Nothing
        );
    }

    #[test]
    fn drops_short_clips_and_says_why_nothing_was_typed() {
        let mut session = Session::default();
        assert!(!session.keep_final(249));
        assert!(!session.keep_live(100));
        assert!(session.keep_live(250));
        assert!(session.keep_final(10));
        let recording = |captured_ms, heard_speech| Recording {
            audio: None,
            captured_ms,
            heard_speech,
            complete: true,
        };
        assert_eq!(
            session.nothing_heard(&recording(0, false)),
            Some("voice.noAudio")
        );
        assert_eq!(
            session.nothing_heard(&recording(9, true)),
            Some("voice.empty")
        );
        assert_eq!(
            session.nothing_heard(&recording(9, false)),
            Some("voice.silent")
        );
        session.failed = true;
        assert_eq!(session.nothing_heard(&recording(9, false)), None);
    }
}
