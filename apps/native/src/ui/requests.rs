//! Approvals and questions that wait for the user, docked above the message box.

use std::collections::HashMap;

use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::countdown,
    markdown::Files,
    questions::{self, Answer},
    timeline::is_pending_request,
};
use verre_proto::{
    InteractionRequest, ItemKind, PermissionOptionKind, Question, RequestBody, RequestResolution,
};

use super::widgets::dp;
use super::{
    dialogs,
    markdown::{self, Links, MarkdownCache, Source},
    rows, widgets,
};
use crate::{
    model::{Model, now_ms},
    theme,
};

struct Card {
    page: usize,
    answers: HashMap<String, Answer>,
    inputs: HashMap<String, Entity<InputState>>,
    submitting: bool,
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
        self.cards
            .retain(|id, _| pending.iter().any(|r| r.request_id == *id));
        self.options
            .retain(|id, _| pending.iter().any(|r| r.request_id == *id));
        self.shown = pending;
        cx.notify();
    }

    fn respond(&mut self, request_id: &str, resolution: RequestResolution, cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get_mut(request_id) {
            card.submitting = true;
        }
        let thread = self.thread_id.clone();
        let request = request_id.to_owned();
        let params = serde_json::json!({
            "threadId": thread,
            "requestId": request,
            "resolution": resolution,
        });
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<serde_json::Value>(cx, "threads.respond", params)
        });
        cx.spawn(async move |this, cx| {
            let Ok(Err(error)) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // Refused: the card takes answers again.
                if let Some(card) = this.cards.get_mut(&request) {
                    card.submitting = false;
                }
                this.model.update(cx, |model, cx| {
                    model.act(cx, |store| store.toast_error(error.message))
                });
                cx.notify();
            });
        })
        .detach();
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
        let Some(card) = self.cards.get_mut(request_id) else {
            return;
        };
        let page = card.page;
        let Some(question) = questions.get(page) else {
            return;
        };
        let Some(choice) = question.choices.get(index).filter(|_| !card.submitting) else {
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
                .unwrap_or_default();
            let mut inputs = HashMap::new();
            let mut subscriptions = Vec::new();
            for question in questions.iter().filter(|q| q.allow_free_text) {
                let store = &self.model.read(cx).store;
                let placeholder = store.tr(if question.choices.is_empty() {
                    "request.customAnswerPlaceholder"
                } else {
                    "request.otherPlaceholder"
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
                    submitting: false,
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
        let numbered = focus.contains_focused(window, cx);
        let store = &self.model.read(cx).store;
        let waiting = store.tr("request.waiting");
        let remaining = request
            .expires_at
            .map(|at| store.trv("request.autoDenyIn", &[("time", &countdown(at - now_ms()))]));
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
                .h(dp(28.))
                .px(dp(10.))
                .font_weight(FontWeight::MEDIUM)
                .label(option.label.clone())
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
                    .child(
                        div()
                            .mt(dp(2.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(request.title.clone()),
                    )
                    .when_some(request.detail.clone(), |d, detail| {
                        d.child(
                            div()
                                .id(ElementId::Name(
                                    format!("detail:{}", request.request_id).into(),
                                ))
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
                                    ElementId::Name(
                                        format!("detail-text:{}", request.request_id).into(),
                                    ),
                                    detail,
                                )),
                        )
                    }),
            );
        card_frame(warning.opacity(0.4), surface, cx)
            .child(head)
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
                            let Some(index) = digit(event) else { return };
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
        if !request.can_auto_allow || !store.can_auto_allow(thread) {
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
        let card = self.card(request, questions, window, cx);
        let (page, collapsed, submitting) = (card.page, card.collapsed, card.submitting);
        let focus = card.focus.clone();
        let question = questions[page].clone();
        let answer = card.answers.get(&question.id).cloned().unwrap_or_default();
        let input = card.inputs.get(&question.id).cloned();
        let typing = input
            .as_ref()
            .is_some_and(|input| input.focus_handle(cx).is_focused(window));
        let numbered = focus.contains_focused(window, cx) && !typing;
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
        let links = Links {
            model: self.model.clone(),
            cwd: None,
        };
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
                    let Some(index) = digit(event) else { return };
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(markdown::view(&parsed, &links, cx)),
                )
                .when(!question.required, |d| {
                    d.child(div().text_xs().text_color(muted).child(labels.0))
                }),
        );
        let free_text_active = !question.multi_select && !answer.free_text.trim().is_empty();
        for (index, choice) in question.choices.iter().enumerate() {
            let selected = !free_text_active && answer.selected.contains(&choice.label);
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
                            format!("{}. {more}", choice.label)
                        }
                        _ => choice.label.to_string(),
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
                        div().flex_1().child(choice.label.clone()).when_some(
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
            body = body.child(Input::new(&input).disabled(submitting));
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
fn digit(event: &KeyDownEvent) -> Option<usize> {
    let key = &event.keystroke;
    let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
    match key.key.as_bytes() {
        [n @ b'1'..=b'9'] if !held => Some(usize::from(n - b'1')),
        _ => None,
    }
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

impl Render for RequestDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown.clone();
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
                let mut spoken = vec![waiting, request.title.as_str()];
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
            .overflow_y_scroll()
            .children(cards)
    }
}
