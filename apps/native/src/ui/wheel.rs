//! A wheel notch moves as far as in the WebView shell. Chromium on Windows scrolls 100 px for the
//! usual three-line notch, while gpui's lists take a line as 20 px and a scroll box takes its own
//! line height, so the lines are turned into pixels before anything reads them.

use gpui_kit::{
    DispatchPhase, IntoElement, PlatformInput, ScrollDelta, ScrollEvent, Styled, canvas, point, px,
};

/// Chromium's pixels for one line of the system's "lines per notch" setting.
const LINE: f32 = 100. / 3.;

/// To be painted before everything that scrolls, so that it hears the wheel first.
pub fn as_webview() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, window, _| {
            window.on_mouse_event(|event: &ScrollEvent, phase, window, cx| {
                let ScrollDelta::Lines(lines) = event.delta else {
                    return;
                };
                if !cfg!(windows) || phase != DispatchPhase::Capture {
                    return;
                }
                cx.stop_propagation();
                let mut scaled = event.clone();
                scaled.delta = ScrollDelta::Pixels(point(px(lines.x * LINE), px(lines.y * LINE)));
                window.defer(cx, move |window, cx| {
                    window.dispatch_event(PlatformInput::Scroll(scaled), cx);
                });
            });
        },
    )
    .absolute()
    .size_0()
}
