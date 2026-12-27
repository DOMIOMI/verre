//! NSH (Native Shell) prototype: a Rust-only app on the Win32 backend.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod scenarios;
mod window_input;

use std::{
    collections::HashSet,
    rc::Rc,
    sync::{Mutex, OnceLock},
};

use eval_common::{
    self as eval, Args, Scenario,
    data::{self, Role},
};
use nsh_base::{MarkdownOptions, text_view};
use nsh_core::{
    element::{desktop::window as app_window, input},
    prelude::*,
};
use nsh_platform_windows as platform;

static ARGS: OnceLock<Args> = OnceLock::new();
/// The performance monitor's once-a-second lines.
static FPS_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == "nsh::fps"
    }

    fn log(&self, record: &log::Record) {
        if record.target() == "nsh::fps" {
            if let Ok(mut lines) = FPS_LINES.lock() {
                lines.push(record.args().to_string());
            }
        }
    }

    fn flush(&self) {}
}

pub struct Row {
    pub role: Role,
    pub text: Signal<String>,
}

#[derive(Clone, Default)]
pub struct Selected {
    pub text: String,
    pub anchor: Option<(String, u32)>,
    pub focus: Option<(String, u32)>,
}

/// What the scenarios drive and read.
#[derive(Clone)]
pub struct Chat {
    pub rows: Rc<Vec<Row>>,
    pub sources: Rc<Vec<data::Message>>,
    pub streaming: Signal<bool>,
    pub list: ElementRef,
    /// Each recycled cell: the row it shows and its Markdown's container.
    pub cells: Stored<Vec<(Memo<usize>, ElementRef)>>,
    pub bound: Stored<HashSet<usize>>,
    /// Offset, content height and viewport height of the last scroll event.
    pub scroll: Stored<Option<(f32, f32, f32)>>,
    pub selection: Stored<Selected>,
}

#[component]
fn App() -> impl IntoElement {
    let args = ARGS.get().cloned().unwrap_or_else(eval::args);
    let messages = match args.scenario {
        Scenario::Big => vec![data::Message {
            id: 0,
            role: Role::Assistant,
            markdown: data::big_message(),
        }],
        _ => data::thread(),
    };
    let rows = Rc::new(
        messages
            .iter()
            .map(|m| Row {
                role: m.role,
                text: signal(m.markdown.clone()),
            })
            .collect::<Vec<_>>(),
    );
    let chat = Chat {
        rows: rows.clone(),
        sources: Rc::new(messages),
        streaming: signal(false),
        list: element_ref(),
        cells: stored(Vec::new()),
        bound: stored(HashSet::new()),
        scroll: stored(None),
        selection: stored(Selected::default()),
    };
    spawn({
        let chat = chat.clone();
        async move { scenarios::run(chat, args).await }
    });

    // NSH's host window never shows: the app declares the window it uses.
    app_window()
        .id("main")
        .title("Verre eval - nsh")
        .default_size(size(px(1100.0), px(800.0)))
        .content(move || content(&chat))
}

fn content(chat: &Chat) -> impl IntoElement + use<> {
    let composer = ARGS.get().is_none_or(|args| args.composer);
    let count = chat.rows.len();
    let input_height = signal(20.0f32);
    let list = {
        let chat = chat.clone();
        let rows = chat.rows.clone();
        nsh_core::element::list(
            move || count,
            move |at: Position| row(&chat, rows.clone(), at),
        )
    }
    .key_at(|i| i)
    .estimated_item_size(px(300.0))
    .alignment(ListAlignment::Bottom)
    .follow_end(px(40.0))
    .flex_1()
    .element_ref(&chat.list)
    .on_scroll({
        let scroll = chat.scroll;
        move |e: &ScrollEvent| {
            scroll.with(|s| *s = Some((e.offset.y.0, e.content_size.height.0, e.size.height.0)));
        }
    });

    let selection = chat.selection;
    view()
        .size_full()
        .flex_col()
        .bg(rgb(0xffffff))
        .child(
            view()
                .selectable(true)
                .flex_1()
                .on_text_selection_change(move |e: &TextSelectionEvent| {
                    selection.with(|s| {
                        *s = Selected {
                            text: e.text.clone(),
                            anchor: e.anchor.as_ref().map(|a| (a.key.clone(), a.offset)),
                            focus: e.focus.as_ref().map(|f| (f.key.clone(), f.offset)),
                        }
                    });
                })
                .child(list),
        )
        .child(
            view()
                .p(px(8.0))
                .border_t_1()
                .border_color(rgb(0xe5e7eb))
                .when(composer, |v| {
                    v.child(
                        input()
                            .multiline(true)
                            .placeholder("Message Assistant…")
                            .h(move || px(input_height.get()))
                            .on_content_size_change(move |size: &Size<Points>| {
                                input_height.set(size.height.0.clamp(20.0, 160.0));
                            }),
                    )
                }),
        )
}
fn row(chat: &Chat, rows: Rc<Vec<Row>>, at: Position) -> impl IntoElement + use<> {
    let ix = computed(move || at.index());
    let holder = element_ref();
    chat.cells.with(|cells| cells.push((ix, holder)));
    let bound = chat.bound;
    effect(move || {
        let i = ix.get();
        bound.with(|b| b.insert(i));
    });
    let streaming = chat.streaming;
    let last = rows.len() - 1;
    let (label_rows, bg_rows, pad_rows, text_rows) =
        (rows.clone(), rows.clone(), rows.clone(), rows);
    view()
        .px(px(16.0))
        .py(px(8.0))
        .gap_1()
        .child(
            text(move || label_rows[ix.get()].role.label())
                .select_none()
                .text_size(px(12.0))
                .text_color(rgb(0x6b7280)),
        )
        .child(
            view()
                .rounded(px(6.0))
                .bg(move || {
                    if bg_rows[ix.get()].role == Role::User {
                        rgb(0xf3f4f6)
                    } else {
                        rgb(0xffffff)
                    }
                })
                .p(move || {
                    px(if pad_rows[ix.get()].role == Role::User {
                        8.0
                    } else {
                        0.0
                    })
                })
                .child(
                    view().element_ref(&holder).child(
                        text_view()
                            .markdown(move || {
                                Some(SharedString::from(text_rows[ix.get()].text.get()))
                            })
                            .options(move || MarkdownOptions {
                                streaming: streaming.get() && ix.get() == last,
                                ..MarkdownOptions::default()
                            })
                            .selectable(true)
                            // GPUI Component's default body text.
                            .text_size(px(16.0))
                            .line_height(px(26.0)),
                    ),
                ),
        )
}

fn main() -> std::process::ExitCode {
    eval::mark_start();
    let args = eval::args();
    let manual = args.scenario == Scenario::Idle && args.hold == 0;
    let _ = ARGS.set(args);
    let _ = log::set_logger(&Logger);
    log::set_max_level(log::LevelFilter::Info);
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<App>()),
        platform::AppOptions {
            title: "Verre eval - nsh".to_owned(),
            app_id: "dev.verre.eval.nsh".to_owned(),
            size: (1100, 800),
            // Scripted runs must not steal focus from the user.
            background: !manual,
            // Anything the runtime stores stays out of the profile.
            data_dir: Some(std::env::temp_dir().join("verre-eval-nsh")),
            ..Default::default()
        },
    )
}
