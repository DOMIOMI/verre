//! The line under a turn: stop reason, copy, fork and what the turn ran with
//! (`TurnEnd` and `AnswerFooter` in `apps/web/src/components/chat/Items.tsx`).

use chrono::Datelike as _;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    popover::Popover,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    composer::recorded_label,
    format::{duration, tokens},
    timeline,
};
use verre_proto::{ConfigCategory, Item, StopReason, TokenUsage, TurnRun};

use super::timeline::TimelineView;
use super::widgets::dp;
use super::{rows, widgets};
use crate::theme;

/// When a turn began: the time today, else the date too.
pub(super) fn start_time(ts: i64, chinese: bool) -> String {
    let Some(date) = chrono::DateTime::from_timestamp_millis(ts) else {
        return String::new();
    };
    let date = date.with_timezone(&chrono::Local);
    let today = chrono::Local::now();
    if date.date_naive() == today.date_naive() {
        return date.format("%H:%M").to_string();
    }
    let format = match (chinese, date.year() == today.year()) {
        (true, true) => "%-m月%-d日 %H:%M",
        (true, false) => "%Y年%-m月%-d日 %H:%M",
        (false, true) => "%b %-d, %H:%M",
        (false, false) => "%b %-d, %Y, %H:%M",
    };
    date.format(format).to_string()
}

/// The copy button shown for a whole answer, quiet until the footer is pointed at.
fn footer_buttons(opacity: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(dp(2.))
        .opacity(opacity)
        .hover(|s| s.opacity(1.))
}

/// Copy for an answer whose history recorded no turn end.
pub(super) fn answer_footer(id: &str, answer: String) -> Div {
    div()
        .flex()
        .pt(dp(2.))
        .child(footer_buttons(0.6).child(rows::copy_button(
            SharedString::from(format!("copy-answer:{id}")),
            answer,
        )))
}

impl TimelineView {
    pub(super) fn turn_end(
        &mut self,
        item: &Item,
        reason: StopReason,
        duration_ms: Option<u64>,
        usage: Option<&TokenUsage>,
        run: &TurnRun,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fork = self.fork_button(item, cx);
        let model = self.model.read(cx);
        let store = &model.store;
        let locale = store.language();
        let options = self.thread(model).map(|thread| &thread.options);
        let setup = [
            (ConfigCategory::Model, &run.model),
            (ConfigCategory::ThoughtLevel, &run.effort),
        ]
        .into_iter()
        .filter_map(|(category, value)| {
            let value = value.as_deref().filter(|value| !value.is_empty())?;
            let option = options
                .and_then(|options| options.iter().find(|option| option.category == category));
            Some(recorded_label(option, value, locale))
        })
        .collect::<Vec<_>>()
        .join(" · ");
        let turn = self.timeline.turns.get(&item.id);
        let label = timeline::stop_label(reason).map(|key| store.tr(key));
        let note = timeline::stop_note(reason, turn.is_some_and(|turn| turn.silent))
            .map(|key| store.tr(key));
        let spent = duration_ms.map(|ms| duration(ms, |key, vars| store.trv(key, vars)));
        let took = spent
            .as_ref()
            .map(|spent| store.trv("item.turnEnd", &[("duration", spent)]));
        let count = |n: Option<u64>| n.map_or_else(|| "–".to_owned(), tokens);
        let used = usage
            .filter(|usage| usage.input.is_some() || usage.output.is_some())
            .map(|usage| {
                store.trv(
                    "item.turnTokens",
                    &[
                        ("input", &count(usage.input)),
                        ("output", &count(usage.output)),
                    ],
                )
            });
        let answer = self
            .timeline
            .answers
            .get(&item.id)
            .filter(|answer| !answer.trim().is_empty())
            .cloned();
        if label.is_none()
            && note.is_none()
            && setup.is_empty()
            && took.is_none()
            && used.is_none()
            && answer.is_none()
            && fork.is_none()
        {
            return div().into_any_element();
        }
        let changed = turn.is_some_and(|turn| turn.changed);
        let mut meta = [
            changed.then_some(setup.as_str()),
            took.as_deref().or(used.as_deref()),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        if meta.is_empty() {
            meta.clone_from(&setup);
        }
        let started = turn.and_then(|turn| turn.started_at).map(|ts| {
            let time = start_time(ts, locale.starts_with("zh"));
            store.trv("item.turnStarted", &[("time", &time)])
        });
        let when = [
            started,
            spent
                .as_ref()
                .map(|spent| store.trv("item.turnTook", &[("duration", spent)])),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let thinking = run.thinking_ms.filter(|ms| *ms > 0).map(|ms| {
            store.trv(
                "item.turnThinking",
                &[(
                    "duration",
                    &duration(ms.max(1000), |key, vars| store.trv(key, vars)),
                )],
            )
        });
        let details: Vec<String> = [Some(when), thinking, used.clone()]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect();
        let muted = theme::color(cx, "mutedForeground");
        let foreground = theme::color(cx, "foreground");
        let last = self.timeline.last_turn_end.as_deref() == Some(item.id.as_str());
        let footer = div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .h(dp(24.))
            .text_size(rems(11. / 16.))
            .text_color(muted.opacity(0.75))
            .when_some(label, |d, label| {
                d.child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::color(
                            cx,
                            if reason == StopReason::Error {
                                "errorForeground"
                            } else {
                                "warningForeground"
                            },
                        ))
                        .child(label),
                )
            })
            .when(answer.is_some() || fork.is_some(), |d| {
                d.child(
                    footer_buttons(if last { 0.75 } else { 0.6 })
                        .when_some(answer, |d, answer| {
                            d.child(rows::copy_button(
                                SharedString::from(format!("copy-turn:{}", item.id)),
                                answer,
                            ))
                        })
                        .children(fork),
                )
            })
            .when(!meta.is_empty(), |d| {
                // Pointing shows the details as a tooltip; a click, Enter or Space opens them.
                let summary = (!setup.is_empty())
                    .then(|| setup.clone())
                    .into_iter()
                    .chain(details.iter().cloned())
                    .collect::<Vec<_>>()
                    .join("\n");
                let trigger = Button::new(SharedString::from(format!("turn-meta:{}", item.id)))
                    .ghost()
                    .xsmall()
                    .compact()
                    .tooltip(summary)
                    .child(
                        div()
                            .text_size(rems(11. / 16.))
                            .text_color(muted)
                            .child(meta),
                    );
                d.child(
                    Popover::new(SharedString::from(format!("turn-details:{}", item.id)))
                        .anchor(Anchor::BottomLeft)
                        .trigger(widgets::invocable(trigger))
                        .content(move |_, _, _| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(dp(2.))
                                .text_xs()
                                .text_color(muted)
                                .when(!setup.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(foreground)
                                            .child(setup.clone()),
                                    )
                                })
                                .children(details.iter().cloned())
                        }),
                )
            });
        let Some(note) = note else {
            return footer.into_any_element();
        };
        let color = if reason == StopReason::EndTurn {
            muted
        } else {
            theme::color(cx, "warningForeground")
        };
        div()
            .flex()
            .flex_col()
            .gap(dp(4.))
            .child(
                div()
                    .text_size(rems(14. / 16.))
                    .line_height(relative(1.625))
                    .text_color(color)
                    .child(note),
            )
            .child(footer)
            .into_any_element()
    }

    /// A failed child call's mark, naming the exit code it ended with.
    pub(super) fn failed_mark(
        &self,
        id: String,
        exit: Option<i32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let mut label = store.tr("item.launchFailed").to_owned();
        if let Some(code) = exit {
            let code = store.trv("item.exitCode", &[("code", &code.to_string())]);
            label = format!("{label} · {code}");
        }
        widgets::with_tooltip(
            div()
                .id(ElementId::Name(id.into()))
                .flex_none()
                .child(widgets::icon(
                    "circle-alert",
                    14.,
                    theme::color(cx, "error"),
                )),
            label,
        )
        .into_any_element()
    }
}
