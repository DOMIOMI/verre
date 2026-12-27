//! GPUI prototype: the same code builds against official GPUI (default) and
//! GPUI Fast (`--no-default-features --features fast`).
#![cfg_attr(windows, windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod scenarios;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    time::Instant,
};

use eval_common::{
    self as eval, Args, Scenario,
    data::{self, Message, Role},
    json,
};
use gpui_kit::component::{
    ActiveTheme as _,
    input::{Textarea, TextareaState},
    text::{SelectionFormat, TextView, TextViewState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const ENGINE: &str = if cfg!(feature = "fast") {
    "gpui-fast"
} else {
    "gpui"
};

/// Parsed Markdown kept for recently drawn rows.
const STATE_CACHE: usize = 300;

pub struct Chat {
    args: Args,
    pub messages: Vec<Message>,
    pub list: ListState,
    states: HashMap<usize, Entity<TextViewState>>,
    recent: VecDeque<usize>,
    composer: Entity<TextareaState>,
    pub rendered_rows: HashSet<usize>,
    first_frame: bool,
    pub recording: bool,
    pub frame_starts: Vec<Instant>,
    pub frame_cpu: Rc<RefCell<Vec<f64>>>,
    /// Where the newest row was last painted.
    pub tail: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Chat {
    fn new(args: Args, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let messages = match args.scenario {
            Scenario::Big if args.chunk => data::blocks(&data::big_message())
                .into_iter()
                .enumerate()
                .map(|(id, markdown)| Message {
                    id,
                    role: Role::Assistant,
                    markdown,
                })
                .collect(),
            Scenario::Big => vec![Message {
                id: 0,
                role: Role::Assistant,
                markdown: data::big_message(),
            }],
            _ => data::thread(),
        };
        let list = ListState::new(messages.len(), ListAlignment::Bottom, px(1000.));
        list.set_follow_mode(FollowMode::Tail);
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder("Message Assistant…")
        });
        cx.spawn_in(window, async move |this, cx| scenarios::run(this, cx).await)
            .detach();
        Self {
            args,
            messages,
            list,
            states: HashMap::new(),
            recent: VecDeque::new(),
            composer,
            rendered_rows: HashSet::new(),
            first_frame: false,
            recording: false,
            frame_starts: Vec::new(),
            frame_cpu: Rc::default(),
            tail: Rc::default(),
        }
    }

    pub fn args(&self) -> Args {
        self.args.clone()
    }

    pub fn state(&mut self, ix: usize, cx: &mut Context<Self>) -> Entity<TextViewState> {
        if let Some(state) = self.states.get(&ix) {
            return state.clone();
        }
        let text = self.messages[ix].markdown.clone();
        let state = cx.new(|cx| TextViewState::markdown(&text, cx).hit_testable(true));
        self.states.insert(ix, state.clone());
        self.recent.push_back(ix);
        while self.recent.len() > STATE_CACHE {
            if let Some(old) = self.recent.pop_front() {
                if old != self.messages.len() - 1 {
                    self.states.remove(&old);
                }
            }
        }
        state
    }

    pub fn cached(&self, ix: usize) -> Option<Entity<TextViewState>> {
        self.states.get(&ix).cloned()
    }

    pub fn append(&mut self, chunk: &str, cx: &mut Context<Self>) {
        let last = self.messages.len() - 1;
        self.messages[last].markdown.push_str(chunk);
        if let Some(state) = self.states.get(&last).cloned() {
            state.update(cx, |state, cx| state.push_str(chunk, cx));
        }
        cx.notify();
    }

    fn row(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.rendered_rows.insert(ix);
        let state = self.state(ix, cx);
        let message = &self.messages[ix];
        let user = message.role == Role::User;
        let muted = cx.theme().muted;
        let tail = (ix == self.messages.len() - 1).then(|| self.tail.clone());
        div()
            .id(message.id)
            .w_full()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .relative()
            .when_some(tail, |d, tail| {
                d.child(
                    canvas(|_, _, _| (), move |bounds, _, _, _| tail.set(Some(bounds)))
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(message.role.label()),
            )
            .child(
                div()
                    .w_full()
                    .when(user, |d| d.rounded_md().bg(muted).p_2())
                    .child(
                        TextView::new(&state)
                            .selectable(true)
                            .selection_format(SelectionFormat::Source),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let start = Instant::now();
        if !self.first_frame {
            self.first_frame = true;
            let args = self.args.clone();
            window.on_next_frame(move |_, _| {
                eval::emit(
                    &args,
                    "first_frame",
                    json!({ "ms": eval::process_age_ms() }),
                );
            });
        }
        if self.recording {
            self.frame_starts.push(start);
        }
        let samples = self.frame_cpu.clone();
        let recording = self.recording;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .child(
                div().flex_1().min_h_0().child(
                    list(self.list.clone(), cx.processor(Self::row))
                        .with_sizing_behavior(ListSizingBehavior::Auto)
                        .size_full(),
                ),
            )
            .when(self.args.composer, |d| {
                d.child(
                    div()
                        .w_full()
                        .p_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(Textarea::new(&self.composer)),
                )
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        if recording {
                            samples
                                .borrow_mut()
                                .push(start.elapsed().as_secs_f64() * 1000.0);
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

fn main() {
    eval::mark_start();
    let args = eval::args();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
            // Scripted runs must not steal focus from the user, and are not
            // throttled to 30 fps for being in the background.
            let manual = args.scenario == Scenario::Idle && args.hold == 0;
            let options = WindowOptions {
                focus: manual,
                inactive_frame_interval: None,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(format!("Verre eval - {ENGINE}").into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Chat::new(args, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
