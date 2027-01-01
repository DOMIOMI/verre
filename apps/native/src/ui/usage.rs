//! Context and rate limit chips beside the composer, and the sidebar's usage overview
//! (`RateLimits.tsx`, `ContextMeter`).

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    popover::Popover,
    progress::ProgressCircle,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    Store,
    format::tokens,
    limits::{self, Level, Reset, Source, Span},
};
use verre_proto::RateLimit;

use super::{widgets, widgets::dp};
use crate::{
    model::{Model, now_ms},
    theme,
};

fn span(store: &Store, span: Span) -> String {
    store.trv(span.key, &[("n", &span.n.to_string())])
}

fn short_reset_span(limit: &RateLimit, now: i64) -> Option<String> {
    let resets_at = limit.resets_at?;
    if resets_at <= now {
        return None;
    }
    let total_minutes = (((resets_at - now) as f64) / 60_000.0).round().max(1.0) as i64;
    if total_minutes < 60 {
        return Some(format!("{total_minutes}m"));
    }
    if total_minutes < 24 * 60 {
        let hours = total_minutes / 60;
        let minutes = total_minutes % 60;
        return Some(if minutes > 0 && hours < 10 {
            format!("{hours}h {minutes}m")
        } else {
            format!("{hours}h")
        });
    }
    let days = total_minutes / (24 * 60);
    let hours = (total_minutes % (24 * 60)) / 60;
    Some(if hours > 0 && days < 7 {
        format!("{days}d {hours}h")
    } else {
        format!("{days}d")
    })
}

fn reset_text(store: &Store, limit: &RateLimit, now: i64) -> Option<String> {
    Some(match limits::reset(limit, now)? {
        Reset::Done => store.tr("usage.reset").to_owned(),
        Reset::In(left) => store.trv("usage.resetsIn", &[("time", &span(store, left))]),
    })
}

fn age_text(store: &Store, updated_at: Option<i64>, now: i64) -> Option<String> {
    Some(match limits::age(updated_at, now)? {
        None => store.tr("usage.updatedNow").to_owned(),
        Some(age) => store.trv("usage.updated", &[("time", &span(store, age))]),
    })
}

fn value_color(level: Level, cx: &App) -> Hsla {
    match level {
        Level::Error => theme::color(cx, "errorForeground"),
        Level::Warning => theme::color(cx, "warningForeground"),
        Level::Normal => theme::color(cx, "foreground").opacity(0.8),
    }
}

fn hairline(fill: u32, level: Level, width: f32, cx: &App) -> Div {
    let color = match level {
        Level::Error => theme::color(cx, "error"),
        Level::Warning => theme::color(cx, "warning"),
        Level::Normal => theme::color(cx, "foreground").opacity(0.8),
    };
    div()
        .relative()
        .flex_none()
        .w(dp(width))
        .h(dp(3.))
        .rounded_full()
        .bg(theme::color(cx, "mutedForeground").opacity(0.25))
        .when(fill > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(fill as f32 / 100.0))
                    .min_w(dp(3.))
                    .rounded_full()
                    .bg(color),
            )
        })
}

/// One window as the tooltip and the overview spell it out.
struct Window_ {
    label: String,
    percent: u32,
    level: Level,
    shown: String,
    other: String,
    reset: Option<String>,
    detail: Option<String>,
}

fn windows(store: &Store, list: &[RateLimit], now: i64) -> Vec<Window_> {
    let used = store.ui.usage_shows_used;
    let keys = if used {
        ("usage.used", "usage.remaining")
    } else {
        ("usage.remaining", "usage.used")
    };
    list.iter()
        .map(|limit| {
            let percent = limits::percent(limit, used);
            Window_ {
                label: limit.label.clone(),
                percent,
                level: limits::level(limit),
                shown: store.trv(keys.0, &[("n", &percent.to_string())]),
                other: store.trv(keys.1, &[("n", &limits::percent(limit, !used).to_string())]),
                reset: reset_text(store, limit, now),
                detail: limit.detail.clone(),
            }
        })
        .collect()
}

fn limits_chip(store: &Store, source: &Source<'_>, cx: &App) -> Option<AnyElement> {
    if source.limits.is_empty() {
        return None;
    }
    let now = now_ms();
    let used = store.ui.usage_shows_used;
    // The two most constrained windows, kept in the agent's order.
    let mut top: Vec<usize> = (0..source.limits.len()).collect();
    top.sort_by(|&a, &b| {
        source.limits[b]
            .used_percent
            .total_cmp(&source.limits[a].used_percent)
    });
    top.truncate(2);
    let labels: Vec<&str> = source.limits.iter().map(|l| l.label.as_str()).collect();
    let muted = theme::color(cx, "mutedForeground");
    let shown: Vec<AnyElement> = source
        .limits
        .iter()
        .enumerate()
        .filter(|(index, _)| top.contains(index))
        .map(|(_, limit)| {
            let percent = limits::percent(limit, used);
            let level = limits::level(limit);
            let reset = short_reset_span(limit, now);
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .child(limits::short_label(&limit.label, labels.iter().copied()))
                .child(hairline(percent, level, 20., cx))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(value_color(level, cx))
                        .child(format!("{percent}%")),
                )
                .when_some(reset, |d, text| {
                    d.child(div().text_color(muted.opacity(0.8)).child(format!("· {text}")))
                })
                .into_any_element()
        })
        .collect();
    let title = store.tr("usage.limits").to_owned();
    let rows = std::rc::Rc::new(windows(store, source.limits, now));
    let mut notes: Vec<String> = Vec::new();
    notes.extend(source.source.map(str::to_owned));
    notes.extend(age_text(store, source.updated_at, now));
    if source.source.is_none()
        && let Some(provider) = source.provider
    {
        notes.push(store.trv("usage.routed", &[("provider", provider)]));
    }
    Some(
        div()
            .id("rate-limits")
            .flex()
            .items_center()
            .gap(dp(10.))
            .h(dp(24.))
            .px(dp(8.))
            .rounded(dp(8.))
            .text_xs()
            .text_color(muted)
            .hover(|d| d.bg(theme::color(cx, "accent")))
            .tab_index(0)
            .focus_visible(|d| d.border_1().border_color(theme::color(cx, "ring")))
            .children(shown)
            .tooltip(move |window, cx| {
                let (title, rows, notes) = (title.clone(), rows.clone(), notes.clone());
                Tooltip::element(move |_, cx| {
                    let muted = theme::color(cx, "mutedForeground");
                    div()
                        .flex()
                        .flex_col()
                        .gap(dp(4.))
                        .text_xs()
                        .child(div().font_weight(FontWeight::MEDIUM).child(title.clone()))
                        .children(rows.iter().map(|row| {
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(dp(10.))
                                        .child(
                                            div()
                                                .w(dp(112.))
                                                .truncate()
                                                .text_color(muted)
                                                .child(row.label.clone()),
                                        )
                                        .child(hairline(row.percent, row.level, 40., cx))
                                        .child(
                                            div()
                                                .text_color(value_color(row.level, cx))
                                                .child(row.shown.clone()),
                                        )
                                        .child(div().text_color(muted).child(row.other.clone()))
                                        .children(
                                            row.reset
                                                .clone()
                                                .map(|r| div().text_color(muted).child(r)),
                                        ),
                                )
                                .children(
                                    row.detail
                                        .clone()
                                        .map(|d| div().text_color(muted.opacity(0.8)).child(d)),
                                )
                        }))
                        .children(
                            notes
                                .iter()
                                .map(|note| div().text_color(muted).child(note.clone())),
                        )
                })
                .build(window, cx)
            })
            .into_any_element(),
    )
}

fn context_chip(store: &Store, thread_id: &str, cx: &App) -> Option<AnyElement> {
    if !store.ui.composer_show_context {
        return None;
    }
    let usage = store.open.get(thread_id)?.usage.last_turn.as_ref()?;
    let (percent, counts) = match (usage.context_used, usage.context_window) {
        (Some(used), Some(window)) if window > 0 => (
            ((used as f64 / window as f64) * 100.0).round().min(100.0) as u64,
            Some((used, window)),
        ),
        _ => (u64::from(usage.context_percent?), None),
    };
    let level = if percent >= 90 {
        Level::Error
    } else if percent >= 80 {
        Level::Warning
    } else {
        Level::Normal
    };
    let muted = theme::color(cx, "mutedForeground");
    let ring = match level {
        Level::Error => theme::color(cx, "error"),
        Level::Warning => theme::color(cx, "warning"),
        Level::Normal => muted,
    };
    let summary = store.trv("composer.contextUsed", &[("n", &percent.to_string())]);
    let tooltip = counts.map_or_else(
        || summary.clone(),
        |(used, window)| {
            let detail = store.trv(
                "composer.contextTokens",
                &[("used", &tokens(used)), ("window", &tokens(window))],
            );
            format!("{summary}\n{detail}")
        },
    );
    Some(
        widgets::with_tooltip(
            div()
                .id("context")
                .flex()
                .items_center()
                .gap(dp(6.))
                .h(dp(24.))
                .px(dp(8.))
                .rounded(dp(8.))
                .text_xs()
                .text_color(muted)
                .hover(|d| d.bg(theme::color(cx, "accent")))
                .tab_index(0)
                .focus_visible(|d| d.border_1().border_color(theme::color(cx, "ring")))
                .child(
                    ProgressCircle::new("context-ring")
                        .size(dp(14.))
                        .color(ring)
                        .value(percent as f32),
                )
                .child(store.tr("composer.contextShort").to_owned())
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(value_color(level, cx))
                        .child(format!("{percent}%")),
                ),
            tooltip,
        )
        .into_any_element(),
    )
}

/// The chips at the right of the composer's second row; `None` when neither applies.
pub fn chips(model: &Model, thread_id: Option<&str>, agent_id: &str, cx: &App) -> Option<Div> {
    let store = &model.store;
    let context = thread_id.and_then(|id| context_chip(store, id, cx));
    let limits = store.ui.composer_show_limits.then(|| {
        let usage = thread_id
            .and_then(|id| store.open.get(id))
            .map(|t| &t.usage);
        let agent = store.agents.iter().find(|a| a.id == agent_id);
        limits_chip(store, &limits::source(usage, agent), cx)
    });
    let limits = limits.flatten();
    if context.is_none() && limits.is_none() {
        return None;
    }
    Some(
        div()
            .flex()
            .items_center()
            .gap(dp(2.))
            .min_w_0()
            .children(context)
            .children(limits),
    )
}

/// The sidebar footer's gauge: every agent's limits in one popup. Hidden when none reports any.
pub fn overview_button(model: &Entity<Model>, cx: &App) -> Option<AnyElement> {
    let store = &model.read(cx).store;
    if !store
        .agents
        .iter()
        .any(|a| a.installed && !a.rate_limits.is_empty())
    {
        return None;
    }
    let label = store.tr("usage.limits").to_owned();
    let model = model.clone();
    Some(
        Popover::new("usage-overview")
            .anchor(Anchor::BottomLeft)
            .p_0()
            .trigger(
                Button::new("usage-limits")
                    .on_click(|_, _, _| {})
                    .ghost()
                    .icon(widgets::lucide("gauge"))
                    .tooltip(label),
            )
            .content(move |_, _, cx| overview(model.read(cx), cx))
            .into_any_element(),
    )
}

fn overview(model: &Model, cx: &App) -> AnyElement {
    let store = &model.store;
    let now = now_ms();
    let muted = theme::color(cx, "mutedForeground");
    let border = theme::color(cx, "border");
    let agents: Vec<_> = store
        .agents
        .iter()
        .filter(|a| a.installed && !a.rate_limits.is_empty())
        .collect();
    let count = agents.len();
    let cards: Vec<AnyElement> = agents
        .into_iter()
        .map(|agent| {
            let source = limits::source(None, Some(agent));
            let mut meta: Vec<String> = Vec::new();
            meta.extend(source.source.map(str::to_owned).or_else(|| {
                source
                    .provider
                    .map(|p| store.trv("usage.viaLocal", &[("provider", p)]))
            }));
            meta.extend(age_text(store, source.updated_at, now));
            div()
                .flex()
                .flex_col()
                .gap(dp(6.))
                .px(dp(12.))
                .py(dp(10.))
                .border_t_1()
                .border_color(border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(dp(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(dp(6.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(widgets::agent_icon(&agent.id, 14., cx))
                                .child(agent.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(muted)
                                .child(meta.join(" · ")),
                        ),
                )
                .children(windows(store, source.limits, now).into_iter().map(|row| {
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(dp(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(muted)
                                        .child(row.label),
                                )
                                .child(hairline(row.percent, row.level, 48., cx))
                                .child(
                                    div()
                                        .w(dp(72.))
                                        .flex()
                                        .justify_end()
                                        .text_color(value_color(row.level, cx))
                                        .child(row.shown),
                                )
                                .child(
                                    div()
                                        .w(dp(96.))
                                        .flex()
                                        .justify_end()
                                        .truncate()
                                        .text_color(muted)
                                        .children(row.reset),
                                ),
                        )
                        .children(
                            row.detail
                                .map(|d| div().truncate().text_color(muted).child(d)),
                        )
                }))
                .into_any_element()
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .w(dp(384.))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(dp(12.))
                .py(dp(8.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(store.tr("usage.limits").to_owned()),
                )
                .child(div().text_color(muted).child(count.to_string())),
        )
        .child(
            div()
                .id("usage-list")
                .flex()
                .flex_col()
                .max_h(dp(512.))
                .overflow_y_scroll()
                .children(cards),
        )
        .into_any_element()
}
