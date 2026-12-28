//! The shine of a running label and the caret after streaming text
//! (`live-tool-shine` and `caret-blink` in `apps/web/src/index.css`). Both exist only while
//! something runs, so an idle window draws no frames for them.

use std::{ops::Range, sync::OnceLock, time::Duration};

use gpui_kit::component::text::{CaretAffinity, TextViewState};
use gpui_kit::*;

/// Half the width of the highlight, in characters: the web's 4.5rem band of 14px text.
const HALF_BAND: f32 = 5.;
const STEPS: f32 = 30.;

/// Whether the system asks for no animations.
pub fn reduced() -> bool {
    static REDUCED: OnceLock<bool> = OnceLock::new();
    *REDUCED.get_or_init(system_reduced)
}

#[cfg(windows)]
fn system_reduced() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut animations: i32 = 1;
    // SAFETY: the action writes one BOOL through the pointer.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&raw mut animations).cast(),
            0,
        )
    };
    read != 0 && animations == 0
}

#[cfg(not(windows))]
fn system_reduced() -> bool {
    false
}

/// A status dot fading out and back every two seconds (`status-pulse`).
pub fn pulse(id: &str, dot: Div) -> AnyElement {
    if reduced() {
        return dot.into_any_element();
    }
    dot.with_animation(
        ElementId::Name(format!("pulse:{id}").into()),
        Animation::new(Duration::from_secs(2)).repeat(),
        |dot, delta| dot.opacity(pulse_opacity(delta)),
    )
    .into_any_element()
}

/// Full until 40%, half from 50% to 90%, with six steps between.
fn pulse_opacity(phase: f32) -> f32 {
    let step = |from: f32| ((phase - from) / 0.1 * 6.).floor() / 6.;
    match phase {
        p if p < 0.4 => 1.,
        p if p < 0.5 => 1. - 0.5 * step(0.4),
        p if p < 0.9 => 0.5,
        _ => 0.5 + 0.5 * step(0.9),
    }
}

/// The highlight at `phase` (0 to 1) of its way across `text`.
fn band(text: &str, phase: f32, base: Hsla, bright: Hsla) -> Vec<(Range<usize>, HighlightStyle)> {
    let count = text.chars().count() as f32;
    let centre = phase * (count + 2. * HALF_BAND) - HALF_BAND;
    text.char_indices()
        .enumerate()
        .filter_map(|(at, (start, c))| {
            let weight = 1. - (at as f32 - centre).abs() / HALF_BAND;
            (weight > 0.).then(|| {
                let color = HighlightStyle {
                    color: Some(base.blend(bright.opacity(weight))),
                    ..Default::default()
                };
                (start..start + c.len_utf8(), color)
            })
        })
        .collect()
}

/// The label of something running, lit by a passing highlight.
pub fn shine(id: String, text: String, base: Hsla, bright: Hsla) -> AnyElement {
    let label = div().min_w_0().truncate().text_color(base);
    if reduced() {
        return label.child(text).into_any_element();
    }
    label
        .with_animation(
            ElementId::Name(format!("shine:{id}").into()),
            Animation::new(Duration::from_millis(2200)).repeat(),
            move |label, delta| {
                let phase = (delta * STEPS).floor() / STEPS;
                let highlights = band(&text, phase, base, bright);
                label.child(StyledText::new(text.clone()).with_highlights(highlights))
            },
        )
        .into_any_element()
}

/// A blinking caret where the source `end` of a Markdown view was last drawn.
pub fn caret(id: String, state: Entity<TextViewState>, end: usize, color: Hsla) -> AnyElement {
    let drawn = move |shown: bool| {
        let state = state.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                if !shown {
                    return;
                }
                let Some(at) = state
                    .read(cx)
                    .bounds_for_source_offset(end, CaretAffinity::Upstream)
                else {
                    return;
                };
                let size = window.text_style().font_size.to_pixels(window.rem_size());
                let caret = Bounds::new(
                    point(at.right() + px(2.), at.center().y - size / 2.),
                    gpui_kit::size(size * 0.45, size),
                );
                window.paint_quad(fill(caret, color.opacity(0.55)).corner_radii(px(1.)));
            },
        )
        .absolute()
        .size_0()
    };
    if reduced() {
        return drawn(true).into_any_element();
    }
    div()
        .absolute()
        .size_0()
        .with_animation(
            ElementId::Name(format!("caret:{id}").into()),
            Animation::new(Duration::from_secs(1)).repeat(),
            move |holder, delta| holder.child(drawn(delta < 0.5)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::band;

    #[test]
    fn the_shine_enters_and_leaves_the_label() {
        let (base, bright) = (gpui_kit::black(), gpui_kit::white());
        assert!(band("running", 0., base, bright).is_empty());
        assert!(!band("running", 0.5, base, bright).is_empty());
        assert!(band("running", 1., base, bright).is_empty());
    }
}
