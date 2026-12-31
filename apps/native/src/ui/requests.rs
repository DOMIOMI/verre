//! Approvals and questions that wait for the user, docked above the message box.

use std::{
    borrow::Cow,
    collections::HashMap,
    time::{Duration, Instant},
};

use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{countdown, request_heading, reveal_hidden},
    markdown::Files,
    questions::{self, Answer},
    timeline::is_pending_request,
};
use verre_proto::{
    InteractionRequest, ItemKind, PermissionOptionKind, Question, RequestBody, RequestResolution,
    ToolContent,
};

use super::widgets::dp;
use super::{
    code, dialogs, keys,
    markdown::{self, Links, MarkdownCache, Source},
    rows, widgets,
};
use crate::{
    model::{Model, ModelEvent, now_ms},
    theme,
};

const SETTLE: Duration = Duration::from_millis(500);

struct Card {
    page: usize,
    answers: HashMap<String, Answer>,
    inputs: HashMap<String, Entity<InputState>>,
    collapsed: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

pub struct RequestDock {
    model: Entity<Model>,
    thread_id: String,
    cards: HashMap<String, Card>,
    /// The row of answers of each approval, for its digit keys.
    options: HashMap<String, FocusHandle>,
    markdown: MarkdownCache,
    shown: Vec<InteractionRequest>,
    /// When each card came to its place, and the card below it there.
    placed: HashMap<String, (Instant, Option<String>)>,
    scroll: ScrollHandle,
    /// The card the keyboard is in.
    focused: Option<String>,
    /// The card answered from the keyboard. The keyboard goes back to the message box with it.
    left: Option<String>,
    _observe: Subscription,
    _clock: Task<()>,
}

impl RequestDock {
    pub fn new(model: Entity<Model>, thread_id: String, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&model, |this, _, cx| this.refresh(cx));
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.shown.iter().any(|r| r.expires_at.is_some()) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            model,
            thread_id,
            cards: HashMap::new(),
            options: HashMap::new(),
            markdown: MarkdownCache::default(),
            shown: Vec::new(),
            placed: HashMap::new(),
            scroll: ScrollHandle::new(),
            focused: None,
            left: None,
            _observe: observe,
            _clock: clock,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<InteractionRequest> = self
            .model
            .read(cx)
            .store
            .open
            .get(&self.thread_id)
            .map(|thread| {
                thread
                    .items
                    .iter()
                    .filter_map(|item| match &item.kind {
                        ItemKind::Request(request) if is_pending_request(item) => {
                            Some(request.clone())
                        }
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if pending == self.shown {
            return;
        }
        if self
            .left
            .take_if(|left| !pending.iter().any(|r| r.request_id == *left))
            .is_some()
        {
            let thread = self.thread_id.clone();
            self.model
                .update(cx, |_, cx| cx.emit(ModelEvent::FocusComposer(thread)));
        }
        self.cards
            .retain(|id, _| pending.iter().any(|r| r.request_id == *id));
        self.options
            .retain(|id, _| pending.iter().any(|r| r.request_id == *id));
        let mut below = None;
        let placed = pending.iter().map(|request| {
            let id = request.request_id.clone();
            let under = below.replace(id.clone());
            let stayed = self.placed.get(&id).filter(|(_, was)| *was == under);
            let at = stayed.map_or_else(Instant::now, |(at, _)| *at);
            (id, (at, under))
        });
        self.placed = placed.collect();
        self.shown = pending;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// A card that just appeared, or just moved into the place of an answered one, ignores the
    /// click that was meant for what was there before.
    fn settling(&self, request_id: &str) -> bool {
        self.placed
            .get(request_id)
            .is_some_and(|(at, _)| at.elapsed() < SETTLE)
    }

    fn submitting(&self, request_id: &str, cx: &App) -> bool {
        self.model.read(cx).store.answering.contains_key(request_id)
    }

    fn respond(&mut self, request_id: &str, resolution: RequestResolution, cx: &mut Context<Self>) {
        if self.settling(request_id) {
            return;
        }
        self.left = self
            .focused
            .take_if(|focused| focused == request_id)
            .or(self.left.take());
        let thread = self.thread_id.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.respond(&thread, request_id, resolution))
        });
        cx.notify();
    }

    /// Picks a choice of the shown question; a single choice moves on after a moment.
    fn choose(
        &mut self,
        request_id: &str,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let questions = self.questions_of(request_id);
        let submitting = self.submitting(request_id, cx) || self.settling(request_id);
        let Some(card) = self.cards.get_mut(request_id) else {
            return;
        };
        let page = card.page;
        let Some(question) = questions.get(page) else {
            return;
        };
        let Some(choice) = question.choices.get(index).filter(|_| !submitting) else {
            return;
        };
        let current = card.answers.get(&question.id).cloned().unwrap_or_default();
        let next = questions::select(question, &current, &choice.label);
        let advance = !question.multi_select && !next.selected.is_empty();
        card.answers.insert(question.id.clone(), next);
        if let Some(input) = card.inputs.get(&question.id).cloned()
            && !question.multi_select
        {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.save_progress(request_id, cx);
        cx.notify();
        if advance && page + 1 != questions.len() {
            let id = request_id.to_owned();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.cards.get(&id).is_some_and(|c| c.page == page) {
                        this.advance(&id, window, cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Keeps the keyboard in the card as it moves between questions.
    fn keep_focus(&self, request_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let questions = self.questions_of(request_id);
        let Some(card) = self.cards.get(request_id) else {
            return;
        };
        let text_only = questions
            .get(card.page)
            .filter(|q| q.choices.is_empty())
            .and_then(|q| card.inputs.get(&q.id));
        match text_only {
            Some(input) => input
                .clone()
                .update(cx, |input, cx| input.focus(window, cx)),
            None => card.focus.focus(window, cx),
        }
    }

    fn save_progress(&self, request_id: &str, cx: &mut Context<Self>) {
        let Some(card) = self.cards.get(request_id) else {
            return;
        };
        let value = serde_json::json!({"page": card.page, "answers": card.answers});
        let thread = self.thread_id.clone();
        let request = request_id.to_owned();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.save_question_progress(&thread, &request, value)
            })
        });
    }

    fn card(
        &mut self,
        request: &InteractionRequest,
        questions: &[Question],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut Card {
        if !self.cards.contains_key(&request.request_id) {
            let saved = self
                .model
                .read(cx)
                .store
                .question_progress(&self.thread_id, &request.request_id)
                .cloned();
            let page = saved
                .as_ref()
                .and_then(|v| v.get("page"))
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize;
            let answers: HashMap<String, Answer> = saved
                .and_then(|v| serde_json::from_value(v.get("answers")?.clone()).ok())
                .unwrap_or_else(|| {
                    questions
                        .iter()
                        .filter_map(|q| Some((q.id.clone(), questions::suggested(q)?)))
                        .collect()
                });
            let mut inputs = HashMap::new();
            let mut subscriptions = Vec::new();
            for question in questions.iter().filter(|q| q.allow_free_text) {
                let store = &self.model.read(cx).store;
                let placeholder = store.tr(if question.choices.is_empty() {
                    "request.otherPlaceholder"
                } else {
                    "request.customAnswerPlaceholder"
                });
                let value = answers
                    .get(&question.id)
                    .map(|a| a.free_text.clone())
                    .unwrap_or_default();
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value)
                });
                let (request_id, asked) = (request.request_id.clone(), question.clone());
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this, input, event: &InputEvent, window, cx| match event {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            if let Some(card) = this.cards.get_mut(&request_id) {
                                let current =
                                    card.answers.get(&asked.id).cloned().unwrap_or_default();
                                card.answers.insert(
                                    asked.id.clone(),
                                    questions::type_text(&asked, &current, &text),
                                );
                                this.save_progress(&request_id, cx);
                                cx.notify();
                            }
                        }
                        InputEvent::PressEnter { .. } => this.advance(&request_id, window, cx),
                        _ => {}
                    },
                ));
                inputs.insert(question.id.clone(), input);
            }
            self.cards.insert(
                request.request_id.clone(),
                Card {
                    page: page.min(questions.len().saturating_sub(1)),
                    answers,
                    inputs,
                    collapsed: false,
                    focus: cx.focus_handle().tab_stop(true),
                    _subscriptions: subscriptions,
                },
            );
        }
        self.cards.get_mut(&request.request_id).unwrap()
    }

    fn questions_of(&self, request_id: &str) -> Vec<Question> {
        self.shown
            .iter()
            .find(|r| r.request_id == request_id)
            .and_then(|r| match &r.body {
                RequestBody::Questions { questions } => Some(questions.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Next question, or submit on the last one.
    fn advance(&mut self, request_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let questions = self.questions_of(request_id);
        let Some(card) = self.cards.get_mut(request_id) else {
            return;
        };
        let Some(question) = questions.get(card.page) else {
            return;
        };
        let answer = card.answers.get(&question.id).cloned().unwrap_or_default();
        if !questions::satisfied(question, &answer) {
            return;
        }
        if card.page + 1 < questions.len() {
            card.page += 1;
            self.save_progress(request_id, cx);
            self.keep_focus(request_id, window, cx);
            cx.notify();
        } else if let Some(answers) = questions::answers(&questions, &card.answers) {
            self.respond(request_id, RequestResolution::Answered { answers }, cx);
        }
    }

    fn permission(
        &mut self,
        request: &InteractionRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let RequestBody::Permission { options } = &request.body else {
            return div().into_any_element();
        };
        let auto_allow = self.auto_allow_button(request, cx);
        let focus = self
            .options
            .entry(request.request_id.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let numbered = numbered(&focus, window, cx);
        let store = &self.model.read(cx).store;
        let waiting = store.tr("request.waiting");
        let remaining = request
            .expires_at
            .map(|at| {
                let left = countdown(at - store.host_now(now_ms()));
                store.trv("request.autoDenyIn", &[("time", &left)])
            })
            .or_else(|| {
                let thread = &store.open.get(&self.thread_id)?.summary;
                thread
                    .auto_deny
                    .then(|| store.tr("request.noAutoDeny").to_owned())
            });
        let no_details = store.tr("request.noDetails");
        let hidden_note = store.tr("request.hiddenCharacters");
        let cwd = store
            .open
            .get(&self.thread_id)
            .and_then(|thread| thread.summary.cwd.clone());
        let answering = store.answering.get(&request.request_id).cloned();
        let title = reveal_hidden(&request.title).into_owned();
        let detail = request
            .detail
            .as_deref()
            .map(|detail| reveal_hidden(detail).into_owned());
        let hides = |text: &str| matches!(reveal_hidden(text), Cow::Owned(_));
        let hidden = hides(&request.title)
            || request.detail.as_deref().is_some_and(hides)
            || request.content.iter().any(|content| match content {
                ToolContent::Text { text } => hides(text),
                ToolContent::Diff {
                    path,
                    old_text,
                    new_text,
                    unified,
                } => {
                    hides(path)
                        || [old_text, new_text, unified]
                            .into_iter()
                            .flatten()
                            .any(|text| hides(text))
                }
                _ => false,
            });
        let heading = request_heading(&title, detail.as_deref()).map(str::to_owned);
        let unknown = detail.is_none() && request.content.is_empty();
        let attached: Vec<AnyElement> = request
            .content
            .iter()
            .enumerate()
            .filter_map(|(index, content)| {
                let key = format!("request:{}:{index}", request.request_id);
                match content {
                    ToolContent::Diff { .. } => Some(code::diff_block(
                        &key,
                        content,
                        &Links::new(&self.model, cwd.clone()),
                        false,
                        None,
                        &|_| Vec::new(),
                        cx,
                    )),
                    ToolContent::Text { text }
                        if !text.trim().is_empty()
                            && request.detail.as_deref() != Some(text.as_str()) =>
                    {
                        Some(boxed_text(&key, reveal_hidden(text).into_owned(), cx))
                    }
                    _ => None,
                }
            })
            .collect();
        let warning = theme::color(cx, "warning");
        let mut primary_given = false;
        let buttons: Vec<AnyElement> = options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let primary = !primary_given && option.kind == PermissionOptionKind::AllowOnce;
                primary_given |= primary;
                let (request_id, option_id) = (request.request_id.clone(), option.id.clone());
                let button = Button::new(SharedString::from(format!(
                    "allow:{}:{}",
                    request.request_id, option.id
                )))
                .small()
                .h_auto()
                .min_h(dp(28.))
                .max_w_full()
                .px(dp(10.))
                .py(dp(4.))
                .font_weight(FontWeight::MEDIUM)
                .accessibility_label(option.label.clone())
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .child(option.label.clone()),
                )
                .loading(matches!(
                    &answering,
                    Some(RequestResolution::Selected { option_id }) if *option_id == option.id
                ))
                .disabled(answering.is_some())
                .when(numbered && index < 9, |b| b.child(badge(index, cx)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.respond(
                        &request_id,
                        RequestResolution::Selected {
                            option_id: option_id.clone(),
                        },
                        cx,
                    )
                }));
                if primary {
                    button.primary().into_any_element()
                } else {
                    button.outline().into_any_element()
                }
            })
            .collect();
        let caution = theme::color(cx, "warningForeground");
        let surface = theme::color(cx, "warningSurface").opacity(0.6);
        let head = div()
            .flex()
            .items_start()
            .gap(dp(10.))
            .child(
                div()
                    .pt(dp(2.))
                    .child(widgets::icon("shield-question-mark", 16., caution)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_between()
                            .gap(dp(8.))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(caution)
                            .child(waiting)
                            .when_some(remaining, |d, r| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(caution.opacity(0.8))
                                        .child(r),
                                )
                            }),
                    )
                    .when_some(heading, |d, heading| {
                        d.child(
                            div()
                                .mt(dp(2.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(heading),
                        )
                    })
                    .when_some(detail, |d, detail| {
                        let key = format!("detail:{}", request.request_id);
                        d.child(boxed_text(&key, detail, cx))
                    })
                    .children(
                        attached
                            .into_iter()
                            .map(|block| div().mt(dp(8.)).child(block)),
                    )
                    .when(unknown, |d| {
                        d.child(
                            div()
                                .mt(dp(4.))
                                .text_xs()
                                .text_color(theme::color(cx, "mutedForeground"))
                                .child(no_details),
                        )
                    })
                    .when(hidden, |d| {
                        d.child(
                            div()
                                .mt(dp(6.))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(caution)
                                .child(hidden_note),
                        )
                    }),
            );
        // The answers stay in view below, however long what they are about is.
        let tallest = dp(420.)
            .to_pixels(window.rem_size())
            .min(window.viewport_size().height * 0.4);
        card_frame(warning.opacity(0.4), surface, cx)
            .child(
                div()
                    .id(ElementId::Name(
                        format!("request-body:{}", request.request_id).into(),
                    ))
                    .max_h(tallest)
                    .overflow_y_scroll()
                    .child(head),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(dp(8.))
                    .pl(dp(26.))
                    .pt(dp(4.))
                    // The options take the focus for the number keys.
                    .id(ElementId::Name(
                        format!("options:{}", request.request_id).into(),
                    ))
                    .role(Role::Group)
                    .aria_label(SharedString::from(request.title.clone()))
                    .track_focus(&focus)
                    .on_key_down(cx.listener({
                        let (id, options) = (request.request_id.clone(), options.clone());
                        move |this, event: &KeyDownEvent, _, cx| {
                            let Some(index) = digit(event, cx) else {
                                return;
                            };
                            let Some(option) = options.get(index) else {
                                return;
                            };
                            cx.stop_propagation();
                            if !event.is_held {
                                let option_id = option.id.clone();
                                let resolution = RequestResolution::Selected { option_id };
                                this.respond(&id, resolution, cx);
                            }
                        }
                    }))
                    .children(buttons)
                    .children(auto_allow),
            )
            .into_any_element()
    }

    /// Turns on allowing by itself, after a warning, from a request it would cover.
    fn auto_allow_button(
        &self,
        request: &InteractionRequest,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let store = &self.model.read(cx).store;
        let thread = &store.open.get(&self.thread_id)?.summary;
        if !request.can_auto_allow
            || !store.can_auto_allow(thread)
            || store.answering.contains_key(&request.request_id)
        {
            return None;
        }
        let (model, id) = (self.model.clone(), self.thread_id.clone());
        let button = Button::new(SharedString::from(format!(
            "auto-allow:{}",
            request.request_id
        )))
        .small()
        .h(dp(28.))
        .ghost()
        .text_color(theme::color(cx, "mutedForeground"))
        .icon(widgets::lucide("shield-off"))
        .label(store.tr("request.autoAllow"))
        .on_click(move |_, window, cx| dialogs::auto_allow(model.clone(), &id, window, cx));
        Some(div().flex_1().flex().justify_end().child(button))
    }

    fn question_card(
        &mut self,
        request: &InteractionRequest,
        questions: &[Question],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if questions.is_empty() {
            return div().into_any_element();
        }
        let request_id = request.request_id.clone();
        let submitting = self.submitting(&request_id, cx);
        let card = self.card(request, questions, window, cx);
        let (page, collapsed) = (card.page, card.collapsed);
        let focus = card.focus.clone();
        let question = questions[page].clone();
        let answer = card.answers.get(&question.id).cloned().unwrap_or_default();
        let input = card.inputs.get(&question.id).cloned();
        let typing = input
            .as_ref()
            .is_some_and(|input| input.focus_handle(cx).is_focused(window));
        let numbered = numbered(&focus, window, cx) && !typing;
        let complete = questions::answers(questions, &card.answers).is_some();
        let parsed = self.markdown.parsed(
            &format!("question:{request_id}:{}", question.id),
            &question.text,
            Source {
                agent: false,
                files: Files::Off,
            },
            cx,
        );
        let links = Links::new(&self.model, None);
        let store = &self.model.read(cx).store;
        let agent = store
            .threads
            .get(&self.thread_id)
            .and_then(|t| store.agents.iter().find(|a| a.id == t.agent_id))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let title = if request.detail.as_deref() == Some(request.title.as_str()) {
            request.title.clone()
        } else {
            store.trv("request.agentQuestion", &[("agent", &agent)])
        };
        let heading = question
            .header
            .clone()
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| {
                if questions.len() > 1 {
                    store.trv("request.questionNumber", &[("n", &(page + 1).to_string())])
                } else {
                    title.clone()
                }
            });
        let labels = (
            store.tr("request.optional"),
            store.tr("request.previous"),
            store.tr("request.next"),
            store.tr(if submitting {
                "request.submitting"
            } else {
                "request.submit"
            }),
            store.tr("request.dismiss"),
        );
        let muted = theme::color(cx, "mutedForeground");
        let detail = request
            .detail
            .clone()
            .filter(|d| page == 0 && *d != heading && *d != question.text);
        let spoken_heading = SharedString::from(heading.clone());
        let header = div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(widgets::icon(
                "message-circle-question-mark",
                16.,
                theme::color(cx, "warningForeground"),
            ))
            .child(
                div()
                    .id(ElementId::Name(format!("q-head:{request_id}").into()))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(if collapsed {
                        format!("{heading} · {}", question.text)
                    } else {
                        heading
                    })
                    .on_click(cx.listener({
                        let id = request_id.clone();
                        move |this, _, _, cx| {
                            if let Some(card) = this.cards.get_mut(&id) {
                                card.collapsed = !card.collapsed;
                                cx.notify();
                            }
                        }
                    })),
            )
            .when(questions.len() > 1, |d| {
                d.child(div().text_xs().text_color(muted).child(format!(
                    "{}/{}",
                    page + 1,
                    questions.len()
                )))
            })
            .child(
                widgets::icon_button_xs(
                    SharedString::from(format!("dismiss:{request_id}")),
                    "x",
                    labels.4,
                    cx,
                )
                .disabled(submitting)
                .on_click(cx.listener({
                    let id = request_id.clone();
                    move |this, _, _, cx| this.respond(&id, RequestResolution::Cancelled, cx)
                })),
            );
        let dark = theme::is_dark(cx);
        let outline = theme::color(cx, "foreground").opacity(if dark { 0.06 } else { 0.08 });
        let surface = theme::color(cx, if dark { "surfaceRaised" } else { "card" }).opacity(0.9);
        let frame = card_frame(outline, surface, cx)
            .id(ElementId::Name(format!("question:{request_id}").into()))
            .role(Role::Group)
            .aria_label(spoken_heading)
            .track_focus(&focus)
            .on_key_down(cx.listener({
                let id = request_id.clone();
                move |this, event: &KeyDownEvent, window, cx| {
                    let Some(index) = digit(event, cx) else {
                        return;
                    };
                    let blocked = this.cards.get(&id).is_none_or(|card| {
                        card.collapsed
                            || card
                                .inputs
                                .values()
                                .any(|i| i.focus_handle(cx).is_focused(window))
                    });
                    if !blocked {
                        cx.stop_propagation();
                        if !event.is_held {
                            this.choose(&id, index, window, cx);
                        }
                    }
                }
            }))
            .child(header);
        if collapsed {
            return frame.into_any_element();
        }
        let tallest = dp(352.)
            .to_pixels(window.rem_size())
            .min(window.viewport_size().height * 0.36);
        let mut body = div()
            .id("q-body")
            .flex()
            .flex_col()
            .gap(dp(8.))
            .max_h(tallest)
            .overflow_y_scroll();
        if let Some(detail) = detail {
            body = body.child(
                div()
                    .id("q-detail")
                    .max_h(dp(96.))
                    .overflow_y_scroll()
                    .text_xs()
                    .text_color(muted)
                    .child(detail),
            );
        }
        body = body.child(
            div()
                .flex()
                .gap(dp(6.))
                .child(div().flex_1().min_w_0().child(markdown::view(
                    &parsed,
                    &links,
                    markdown::SMALL,
                    cx,
                )))
                .when(!question.required, |d| {
                    d.child(div().text_xs().text_color(muted).child(labels.0))
                }),
        );
        let free_text_active = !question.multi_select && !answer.free_text.trim().is_empty();
        for (index, choice) in question.choices.iter().enumerate() {
            let selected = !free_text_active && answer.selected.contains(&choice.label);
            let label = questions::yes_no(&question, &choice.label).map_or_else(
                || choice.label.clone(),
                |key| self.model.read(cx).store.tr(key).to_owned(),
            );
            let id = request_id.clone();
            body = body.child(
                div()
                    .id(("choice", index))
                    .role(if question.multi_select {
                        Role::CheckBox
                    } else {
                        Role::RadioButton
                    })
                    .aria_label(match &choice.description {
                        Some(more) if *more != choice.label && !more.is_empty() => {
                            format!("{label}. {more}")
                        }
                        _ => label.clone(),
                    })
                    .aria_toggled(selected.into())
                    .flex()
                    .flex_none()
                    .items_start()
                    .gap(dp(8.))
                    .p(dp(8.))
                    .rounded(dp(8.))
                    .border_1()
                    .border_color(if selected {
                        theme::color(cx, "primary")
                    } else {
                        theme::color(cx, "border")
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::color(cx, "accent")))
                    .tab_index(0)
                    .focus_visible(|s| s.bg(theme::color(cx, "accent")))
                    .child(div().pt(dp(3.)).child(widgets::icon(
                        match (question.multi_select, selected) {
                            (false, true) => "circle-dot",
                            (false, false) => "circle",
                            (true, true) => "square-check",
                            (true, false) => "square",
                        },
                        14.,
                        if selected {
                            theme::color(cx, "primary")
                        } else {
                            muted
                        },
                    )))
                    .child(
                        div().flex_1().child(label).when_some(
                            choice
                                .description
                                .clone()
                                .filter(|d| *d != choice.label && !d.is_empty()),
                            |d, description| {
                                d.child(div().text_xs().text_color(muted).child(description))
                            },
                        ),
                    )
                    .when(numbered && index < 9, |d| d.child(badge(index, cx)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.choose(&id, index, window, cx)),
                    ),
            );
        }
        if let Some(input) = input {
            body = body
                .child(Input::new(&input).disabled(submitting))
                .when_some(questions::problem(&question, &answer), |d, problem| {
                    let store = &self.model.read(cx).store;
                    d.child(
                        div()
                            .text_xs()
                            .text_color(theme::color(cx, "errorForeground"))
                            .child(store.tr(problem)),
                    )
                });
        }
        let satisfied = questions::satisfied(&question, &answer);
        let last = page + 1 == questions.len();
        let mut buttons = div().flex().justify_end().gap(dp(8.));
        if page > 0 {
            let id = request_id.clone();
            buttons = buttons.child(
                Button::new("previous")
                    .ghost()
                    .small()
                    .label(labels.1)
                    .disabled(submitting)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(card) = this.cards.get_mut(&id) {
                            card.page = card.page.saturating_sub(1);
                            this.save_progress(&id, cx);
                            this.keep_focus(&id, window, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let id = request_id.clone();
        buttons = buttons.child(
            Button::new("next")
                .primary()
                .small()
                .label(if last { labels.3 } else { labels.2 })
                .loading(submitting)
                .disabled(submitting || !satisfied || (last && !complete))
                .on_click(cx.listener(move |this, _, window, cx| this.advance(&id, window, cx))),
        );
        frame.child(body).child(buttons).into_any_element()
    }
}

/// The option a number key names, without modifiers.
fn digit(event: &KeyDownEvent, cx: &App) -> Option<usize> {
    let key = &event.keystroke;
    let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
    match keys::number_row(key, cx).unwrap_or(&key.key).as_bytes() {
        [n @ b'1'..=b'9'] if !held => Some(usize::from(n - b'1')),
        _ => None,
    }
}

/// Text of a request in the code font, scrolling past a few lines.
fn boxed_text(key: &str, text: String, cx: &App) -> AnyElement {
    div()
        .id(ElementId::Name(key.to_owned().into()))
        .mt(dp(8.))
        .max_h(dp(160.))
        .overflow_y_scroll()
        .px(dp(10.))
        .py(dp(6.))
        .rounded(dp(8.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .bg(theme::color(cx, "background").opacity(0.7))
        .font_family(rows::mono(cx))
        .text_xs()
        .text_color(theme::color(cx, "foreground").opacity(0.9))
        .child(gpui_kit::base::SelectableText::new(
            ElementId::Name(format!("text:{key}").into()),
            text,
        ))
        .into_any_element()
}

fn badge(index: usize, cx: &App) -> Div {
    div()
        .flex_none()
        .px(dp(5.))
        .rounded(dp(4.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .bg(theme::color(cx, "muted"))
        .text_color(theme::color(cx, "mutedForeground"))
        .text_xs()
        .child((index + 1).to_string())
}

fn card_frame(border: Hsla, surface: Hsla, cx: &App) -> Div {
    let surface = widgets::over_background(surface, cx);
    div()
        .flex()
        .flex_col()
        .gap(dp(8.))
        .px(dp(14.))
        .py(dp(12.))
        .rounded(dp(16.))
        .border_1()
        .border_color(border)
        .bg(surface)
        .shadow(widgets::composer_shadow(cx))
        .text_sm()
}

/// Whether the answers show the digits that choose them. A mouse press also moves the focus here;
/// numbers appearing then would move the buttons from under it, and the click would be lost.
fn numbered(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    window.last_input_was_keyboard() && focus.contains_focused(window, cx)
}

impl Render for RequestDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown.clone();
        self.focused = shown
            .iter()
            .map(|request| &request.request_id)
            .find(|id| {
                let card = self.cards.get(*id).map(|card| &card.focus);
                let options = self.options.get(*id);
                card.into_iter()
                    .chain(options)
                    .any(|focus| focus.contains_focused(window, cx))
            })
            .cloned();
        let cards: Vec<AnyElement> = shown
            .iter()
            .map(|request| {
                let card = match &request.body {
                    RequestBody::Permission { .. } => self.permission(request, window, cx),
                    RequestBody::Questions { questions } => {
                        self.question_card(request, questions, window, cx)
                    }
                };
                let waiting = self.model.read(cx).store.tr("request.waiting");
                let title = reveal_hidden(&request.title);
                let mut spoken = vec![waiting, &title];
                spoken.extend(request.detail.as_deref().filter(|d| *d != request.title));
                if let RequestBody::Questions { questions } = &request.body {
                    spoken.extend(questions.iter().map(|q| q.text.as_str()));
                }
                // Drawn nowhere; the card's own text has no accessibility nodes.
                let said = LiveRegion::new(
                    ElementId::Name(format!("request-said:{}", request.request_id).into()),
                    spoken.join(". "),
                )
                .absolute()
                .size_0()
                .overflow_hidden();
                // Two pending cards both have "next" and "choice" controls.
                div()
                    .id(ElementId::Name(
                        format!("request:{}", request.request_id).into(),
                    ))
                    .child(said)
                    .child(card)
                    .into_any_element()
            })
            .collect();
        div()
            .id("request-dock")
            .flex()
            .flex_col()
            .gap(dp(8.))
            .max_h(window.viewport_size().height * 0.55)
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            // The oldest stays next to the message box and newer ones stack above it, so none
            // ever takes the place of one the user is about to click.
            .children(cards.into_iter().rev())
    }
}
