//! Markdown views, one parsed state per piece of text, updated in place while it streams.

use std::collections::{HashMap, VecDeque};

use gpui_kit::component::{
    clipboard::Clipboard,
    text::{SelectionFormat, TextView, TextViewState, TextViewStyle},
};
use gpui_kit::*;

use super::widgets::dp;
use crate::theme;

/// Parsed documents kept for recently shown rows.
const KEPT: usize = 400;

struct Parsed {
    state: Entity<TextViewState>,
    text: String,
}

#[derive(Default)]
pub struct MarkdownCache {
    states: HashMap<String, Parsed>,
    recent: VecDeque<String>,
}

impl MarkdownCache {
    /// The state already kept for `key`.
    pub fn get(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.states.get(key).map(|parsed| parsed.state.clone())
    }

    /// The state showing `text` under `key`, parsing only what changed.
    pub fn state(&mut self, key: &str, text: &str, cx: &mut App) -> Entity<TextViewState> {
        if let Some(parsed) = self.states.get_mut(key) {
            if parsed.text != text {
                let appended = text.strip_prefix(parsed.text.as_str()).map(str::to_owned);
                parsed.state.update(cx, |state, cx| match appended {
                    Some(appended) => state.push_str(&appended, cx),
                    None => state.set_text(text, cx),
                });
                parsed.text = text.to_owned();
            }
            return parsed.state.clone();
        }
        let state = cx.new(|cx| TextViewState::markdown(text, cx).hit_testable(true));
        self.states.insert(
            key.to_owned(),
            Parsed {
                state: state.clone(),
                text: text.to_owned(),
            },
        );
        self.recent.push_back(key.to_owned());
        while self.recent.len() > KEPT {
            if let Some(old) = self.recent.pop_front() {
                self.states.remove(&old);
            }
        }
        state
    }
}

/// Opens links in the system browser.
pub fn open_link(url: &str, cx: &mut App) {
    let lower = url.trim().to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        cx.open_url(url);
    }
}

pub fn view(state: &Entity<TextViewState>, cx: &App) -> TextView {
    let code_background = theme::color(cx, "codeBackground");
    let border = theme::color(cx, "border");
    TextView::new(state)
        .selectable(true)
        .selection_format(SelectionFormat::Source)
        .style(
            TextViewStyle::default().code_block(
                StyleRefinement::default()
                    .bg(code_background)
                    .border_1()
                    .border_color(border)
                    .rounded(dp(10.)),
            ),
        )
        .on_link_click(|url, _, _, cx| open_link(url, cx))
        .code_block_actions(|block, _, _| {
            let code = block.code();
            let lang = block.lang().unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .child(div().text_xs().opacity(0.6).child(lang))
                .child(Clipboard::new("copy-code").value(code))
        })
}
