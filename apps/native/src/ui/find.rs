//! The find bar over a thread (`apps/web/src/components/chat/threadFind.tsx`): the core counts
//! the matches in the whole thread, the timeline marks and reveals them.

use std::time::Duration;

use gpui_kit::base::input::{Enter, Escape};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::Button,
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::find::{self, Occurrence};
use verre_proto::rpc::ThreadFindResult;

use super::widgets::{self, dp};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

const DEBOUNCE: Duration = Duration::from_millis(120);
/// While a reply streams in, the results are read again at most this often.
const REFRESH: Duration = Duration::from_secs(1);

/// The query and the message a search result asked to land on.
type Key = (String, Option<String>);

pub enum FindEvent {
    /// Show this match, or none.
    Reveal(Option<Occurrence>),
}

pub struct FindBar {
    model: Entity<Model>,
    thread_id: String,
    input: Entity<InputState>,
    focus_seen: u64,
    asked: Option<Key>,
    result: Option<(Key, Vec<Occurrence>)>,
    active: usize,
    /// The match last asked to be shown.
    current: Option<Occurrence>,
    /// The ordinal being read when a search starts, supplied by the timeline.
    reading: Box<dyn Fn(&App) -> u64>,
    items_seen: u64,
    search: Option<Task<()>>,
    refresh: Option<Task<()>>,
    /// The query whose search failed, and why.
    failure: Option<(String, SharedString)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FindEvent> for FindBar {}

impl FindBar {
    pub fn new(
        model: Entity<Model>,
        thread_id: String,
        reading: impl Fn(&App) -> u64 + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = model.read(cx).store.tr("find.placeholder");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    let kept = this.query(cx);
                    if kept.is_some_and(|query| query != value) {
                        this.model.update(cx, |model, cx| {
                            model.act(cx, |store| store.set_find_query(value))
                        });
                    }
                }
            }),
            cx.observe_in(&model, window, |this, _, window, cx| this.sync(window, cx)),
        ];
        let mut this = Self {
            model,
            thread_id,
            input,
            focus_seen: 0,
            asked: None,
            result: None,
            active: 0,
            current: None,
            reading: Box::new(reading),
            items_seen: 0,
            search: None,
            refresh: None,
            failure: None,
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this
    }

    fn query(&self, cx: &App) -> Option<String> {
        self.model
            .read(cx)
            .store
            .find
            .as_ref()
            .filter(|find| find.thread_id == self.thread_id)
            .map(|find| find.query.clone())
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let Some(find) = store
            .find
            .as_ref()
            .filter(|find| find.thread_id == self.thread_id)
            .cloned()
        else {
            return;
        };
        let loaded = store.open.get(&self.thread_id).map(|open| open.revision);
        if self.input.read(cx).value() != find.query {
            let query = find.query.clone();
            self.input
                .update(cx, |input, cx| input.set_value(query, window, cx));
            cx.notify();
        }
        if find.focus != self.focus_seen {
            self.focus_seen = find.focus;
            // After whatever opened the bar has placed its own focus.
            let input = self.input.clone();
            window.defer(cx, move |window, cx| {
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            });
        }
        if find.query.trim().is_empty() {
            self.asked = None;
            self.result = None;
            self.search = None;
            self.refresh = None;
            if self.current.take().is_some() {
                cx.emit(FindEvent::Reveal(None));
            }
            cx.notify();
            return;
        }
        let Some(revision) = loaded else {
            return;
        };
        let key: Key = (find.query, find.target);
        if self.asked.as_ref() != Some(&key) {
            self.items_seen = revision;
            self.refresh = None;
            self.search(key, DEBOUNCE, cx);
            cx.notify();
        } else if revision != self.items_seen {
            self.items_seen = revision;
            if self.result.is_some() && self.refresh.is_none() {
                self.refresh = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(REFRESH).await;
                    let _ = this.update(cx, |this, cx| {
                        this.refresh = None;
                        if let Some(key) = this.asked.clone() {
                            this.search(key, Duration::ZERO, cx);
                        }
                    });
                }));
            }
        }
    }

    fn search(&mut self, key: Key, delay: Duration, cx: &mut Context<Self>) {
        self.asked = Some(key.clone());
        self.search = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(receiver) = this.update(cx, |this, cx| {
                let params = serde_json::json!({"threadId": this.thread_id, "query": key.0});
                this.model.update(cx, |model, cx| {
                    model.ask::<ThreadFindResult>(cx, "threads.find", params)
                })
            }) else {
                return;
            };
            let Ok(result) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // A failed search says so; it must not read as "nothing found".
                let found = match result {
                    Ok(result) => {
                        this.failure = None;
                        find::occurrences(&result.matches)
                    }
                    Err(error) => {
                        this.failure = Some((key.0.clone(), error.message.into()));
                        Vec::new()
                    }
                };
                this.found(key, found, cx);
            });
        }));
    }

    fn found(&mut self, key: Key, occurrences: Vec<Occurrence>, cx: &mut Context<Self>) {
        let refreshed = self.result.as_ref().is_some_and(|(old, _)| *old == key);
        let same =
            |a: &Occurrence, b: &Occurrence| a.item_id == b.item_id && a.occurrence == b.occurrence;
        let kept = self
            .current
            .as_ref()
            .and_then(|kept| occurrences.iter().position(|o| same(o, kept)));
        let index = match kept {
            Some(index) if refreshed => index,
            _ => find::start_index(&occurrences, key.1.as_deref(), (self.reading)(cx)),
        };
        let next = occurrences.get(index).cloned();
        let moved = match (&next, &self.current) {
            (Some(next), Some(current)) => !same(next, current),
            (next, current) => next.is_some() != current.is_some(),
        };
        self.result = Some((key, occurrences));
        self.active = index;
        if !refreshed || moved {
            self.current = next.clone();
            cx.emit(FindEvent::Reveal(next));
        }
        cx.notify();
    }

    /// The matches of what is typed now; `None` while searching.
    fn occurrences(&self, cx: &App) -> Option<&[Occurrence]> {
        let query = self.query(cx)?;
        self.result
            .as_ref()
            .filter(|(key, _)| key.0 == query)
            .map(|(_, found)| found.as_slice())
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(found) = self.occurrences(cx) else {
            return;
        };
        if found.is_empty() {
            return;
        }
        let index = find::step(self.active, delta, found.len());
        let next = found[index].clone();
        self.active = index;
        self.current = Some(next.clone());
        cx.emit(FindEvent::Reveal(Some(next)));
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let thread = self.thread_id.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.close_find());
            cx.emit(ModelEvent::FocusComposer(thread));
        });
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let typed = self.query(cx).is_some_and(|q| !q.trim().is_empty());
        let found = self.occurrences(cx);
        let total = found.map_or(0, <[_]>::len);
        let failure = self
            .failure
            .as_ref()
            .filter(|(query, _)| self.query(cx).as_ref() == Some(query))
            .map(|(_, message)| message.clone());
        let label = match found {
            _ if !typed => String::new(),
            _ if failure.is_some() => store.tr("item.failed").into(),
            None => "…".into(),
            Some([]) => store.tr("find.noResults").into(),
            Some(_) => format!("{}/{total}", self.active + 1),
        };
        let missing = typed && found.is_some_and(<[_]>::is_empty);
        let enter = if cfg!(target_os = "macos") {
            "↩"
        } else {
            "Enter"
        };
        let previous = format!("{} (Shift {enter})", store.tr("find.previous"));
        let next = format!("{} ({enter})", store.tr("find.next"));
        let close = format!("{} (Esc)", store.tr("find.close"));
        let button = |id: &'static str, icon: &str, label: String, off: bool| -> Button {
            widgets::icon_button(id, icon, label).xsmall().disabled(off)
        };
        div()
            .occlude()
            .w(dp(352.))
            .max_w_full()
            .flex()
            .items_center()
            .gap(dp(4.))
            .rounded(dp(12.))
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "popover"))
            .shadow_lg()
            .py(dp(4.))
            .pl(dp(12.))
            .pr(dp(4.))
            .capture_action(cx.listener(|this, action: &Enter, _, cx| {
                cx.stop_propagation();
                if !this.input.read(cx).is_composing() {
                    this.step(if action.shift { -1 } else { 1 }, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if !this.input.read(cx).is_composing() {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(Input::new(&self.input).appearance(false).small()),
            )
            .child(
                div()
                    .id("find-status")
                    .when_some(failure, |d, message| {
                        d.tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx))
                    })
                    .flex_none()
                    .px(dp(4.))
                    .text_xs()
                    .text_color(theme::color(
                        cx,
                        if missing {
                            "errorForeground"
                        } else {
                            "mutedForeground"
                        },
                    ))
                    .when(!label.is_empty(), |d| d.child(label)),
            )
            .child(
                button("find-previous", "chevron-up", previous, total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
            )
            .child(
                button("find-next", "chevron-down", next, total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
            )
            .child(
                button("find-close", "x", close, false)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
    }
}
