//! A wheel notch moves as in the WebView shell: as far, and as smoothly.
//!
//! Chromium on Windows scrolls 100 px for the usual three-line notch, while gpui's lists take a
//! line as 20 px and a scroll box takes its own line height, so the lines are turned into pixels
//! before anything reads them. Chromium also eases each notch in and out, so the pixels are handed
//! on a frame at a time, to whatever is under the pointer. A touchpad sends pixels already, which
//! scroll at once. Nothing runs between two turns of the wheel.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use gpui_kit::{
    App, DispatchPhase, IntoElement, KeyDownEvent, MouseDownEvent, PlatformInput, Point,
    ScrollDelta, ScrollEvent, Styled, Window, WindowId, canvas, point, px,
};

/// Chromium's pixels for one line of the system's "lines per notch" setting.
const LINE: f32 = 100. / 3.;

/// The control points of CSS `ease-in-out`, which Chromium's wheel animation uses.
const X1: f32 = 0.42;
const X2: f32 = 0.58;

/// Chromium's `ScrollOffsetAnimationCurve` as it runs for a wheel. Positions are pixels moved since
/// the glide began.
struct Glide {
    from: Point<f32>,
    to: Point<f32>,
    /// What has been handed on, in whole pixels.
    shown: Point<f32>,
    began: Instant,
    seconds: f32,
    /// Height of the first control point, which gives a retargeted glide the speed it had.
    lift: f32,
}

/// Chromium's `INVERSE_DELTA` duration: 200 ms for a short way down to 100 ms for a long one.
fn seconds_for(distance: f32) -> f32 {
    (14. - distance.abs() / 60.).clamp(6., 12.) / 60.
}

/// The component that moves further.
fn major(vector: Point<f32>) -> f32 {
    if vector.x.abs() > vector.y.abs() {
        vector.x
    } else {
        vector.y
    }
}

/// Height and slope at `x` of the Bézier curve from (0, 0) through (X1, `lift`) and (X2, 1) to
/// (1, 1).
fn bezier(x: f32, lift: f32) -> (f32, f32) {
    let at = |t: f32, a: f32, b: f32| {
        let s = 1. - t;
        3. * s * s * t * a + 3. * s * t * t * b + t * t * t
    };
    let slope = |t: f32, a: f32, b: f32| {
        let s = 1. - t;
        3. * s * s * a + 6. * s * t * (b - a) + 3. * t * t * (1. - b)
    };
    // The curve only moves forward along x, so halving finds its parameter.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if at(middle, X1, X2) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    let t = (low + high) / 2.;
    (at(t, lift, 1.), slope(t, lift, 1.) / slope(t, X1, X2))
}

impl Glide {
    fn new(delta: Point<f32>, now: Instant) -> Self {
        Self {
            from: Point::default(),
            to: delta,
            shown: Point::default(),
            began: now,
            seconds: seconds_for(major(delta)),
            lift: 0.,
        }
    }

    fn share(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.began).as_secs_f32();
        (elapsed / self.seconds).min(1.)
    }

    fn position(&self, now: Instant) -> Point<f32> {
        let share = self.share(now);
        if share >= 1. {
            return self.to;
        }
        let eased = bezier(share, self.lift).0;
        point(
            self.from.x + (self.to.x - self.from.x) * eased,
            self.from.y + (self.to.y - self.from.y) * eased,
        )
    }

    /// Another notch while moving: on from here, to further away, without losing speed.
    fn retarget(&mut self, delta: Point<f32>, now: Instant) {
        let share = self.share(now);
        let way = point(self.to.x - self.from.x, self.to.y - self.from.y);
        let mut velocity = if share < 1. {
            bezier(share, self.lift).1 * major(way) / self.seconds
        } else {
            0.
        };
        let at = self.position(now);
        let left = point(self.to.x - at.x, self.to.y - at.y);
        let mut to = point(self.to.x + delta.x, self.to.y + delta.y);
        // A wheel turned back drops what was left of the old way. Chromium clamps its target to
        // the page, which keeps a turn back at an edge from being swallowed; the edge is not
        // known here.
        if left.x * delta.x + left.y * delta.y < 0. {
            to = point(at.x + delta.x, at.y + delta.y);
            velocity = 0.;
        }
        let distance = major(point(to.x - at.x, to.y - at.y));
        let mut seconds = seconds_for(distance);
        // Chromium's bound, so that a fast glide is not slowed down by the next notch.
        let bound = distance / velocity * 2.5;
        if velocity != 0. && bound > 0. {
            seconds = seconds.min(bound);
        }
        self.lift = if distance == 0. {
            0.
        } else {
            (velocity * seconds / distance).clamp(-1000., 1000.) * X1
        };
        self.from = at;
        self.to = to;
        self.began = now;
        self.seconds = seconds.max(0.001);
    }

    /// The whole pixels to move now, and whether nothing is left after them.
    fn step(&mut self, now: Instant) -> (Point<f32>, bool) {
        let done = self.share(now) >= 1.;
        let at = self.position(now);
        let at = point(at.x.round(), at.y.round());
        let moved = point(at.x - self.shown.x, at.y - self.shown.y);
        self.shown = at;
        (moved, done)
    }
}

struct Running {
    serial: u64,
    window: WindowId,
    glide: Glide,
    event: ScrollEvent,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
    /// Set while an event made here is dispatched, which must not be taken for the user's.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
}

fn stop() {
    RUNNING.with_borrow_mut(|running| *running = None);
}

fn replay(event: ScrollEvent, window: &mut Window, cx: &mut App) {
    REPLAYING.set(true);
    window.dispatch_event(PlatformInput::Scroll(event), cx);
    REPLAYING.set(false);
}

fn glide(event: &ScrollEvent, delta: Point<f32>, window: &mut Window) {
    let now = Instant::now();
    let id = window.window_handle().window_id();
    let started = RUNNING.with_borrow_mut(|running| match running {
        Some(running) if running.window == id => {
            running.glide.retarget(delta, now);
            running.event = event.clone();
            None
        }
        _ => {
            let serial = SERIAL.get() + 1;
            SERIAL.set(serial);
            *running = Some(Running {
                serial,
                window: id,
                glide: Glide::new(delta, now),
                event: event.clone(),
            });
            Some(serial)
        }
    });
    if let Some(serial) = started {
        next_step(serial, window);
    }
}

fn next_step(serial: u64, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let step = RUNNING.with_borrow_mut(|slot| {
            let running = slot.as_mut().filter(|running| running.serial == serial)?;
            let (moved, done) = running.glide.step(Instant::now());
            let event = (moved != Point::default()).then(|| {
                let mut event = running.event.clone();
                event.delta = ScrollDelta::Pixels(point(px(moved.x), px(moved.y)));
                event.position = window.mouse_position();
                event
            });
            if done {
                *slot = None;
            }
            Some((event, done))
        });
        let Some((event, done)) = step else {
            return;
        };
        if let Some(event) = event {
            replay(event, window, cx);
        }
        if !done {
            next_step(serial, window);
        }
    });
}

/// To be painted before everything that scrolls, so that it hears the wheel first.
pub fn as_webview() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, window, _| {
            window.on_mouse_event(|event: &ScrollEvent, phase, window, cx| {
                if !cfg!(windows) || phase != DispatchPhase::Capture || REPLAYING.get() {
                    return;
                }
                let ScrollDelta::Lines(lines) = event.delta else {
                    stop();
                    return;
                };
                cx.stop_propagation();
                let delta = point(lines.x * LINE, lines.y * LINE);
                if event.modifiers.control || super::motion::reduced() {
                    stop();
                    let mut scaled = event.clone();
                    scaled.delta = ScrollDelta::Pixels(point(px(delta.x), px(delta.y)));
                    window.defer(cx, move |window, cx| replay(scaled, window, cx));
                } else {
                    glide(event, delta, window);
                }
            });
            // A press or a key takes over from a glide still under way.
            window.on_mouse_event(|_: &MouseDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    stop();
                }
            });
            window.on_key_event(|_: &KeyDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    stop();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui_kit::point;

    use super::Glide;

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_notch_eases_over_200_ms_and_lands_on_its_pixel() {
        let start = Instant::now();
        let mut glide = Glide::new(point(0., -100.), start);
        let mut moved = 0.;
        let mut steps = Vec::new();
        for frame in 1..=20 {
            let (step, done) = glide.step(after(start, frame * 10));
            moved += step.y;
            steps.push(-step.y);
            assert_eq!(done, frame == 20);
        }
        assert_eq!(moved, -100.);
        assert!(steps[0] < steps[9] && steps[19] < steps[9]);
        assert!(steps.iter().all(|step| *step >= 0.));
    }

    #[test]
    fn a_second_notch_goes_further_without_slowing_down() {
        let start = Instant::now();
        let mut glide = Glide::new(point(0., 100.), start);
        let before = glide.step(after(start, 90)).0.y;
        let speed = glide.step(after(start, 100)).0.y;
        glide.retarget(point(0., 100.), after(start, 100));
        let next = glide.step(after(start, 110)).0.y;
        assert!(next >= speed - 1. && speed > 0. && before > 0.);
        let (rest, done) = glide.step(after(start, 400));
        assert!(done && rest.y > 0.);
        assert_eq!(glide.shown.y, 200.);
    }

    #[test]
    fn turning_back_moves_back_at_once() {
        let start = Instant::now();
        let mut glide = Glide::new(point(0., 100.), start);
        let gone = glide.step(after(start, 60)).0.y;
        glide.retarget(point(0., -100.), after(start, 60));
        assert!(glide.step(after(start, 100)).0.y < 0.);
        glide.step(after(start, 400));
        assert_eq!(glide.shown.y, (gone - 100.).round());
    }
}
