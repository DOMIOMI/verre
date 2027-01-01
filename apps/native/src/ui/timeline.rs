//! The conversation of one thread: a virtual list over the rows `verre_client::timeline` derives.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::PopupMenuItem,
    scroll::Scrollbar,
    text::TextViewState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{duration, one_line, reveal_hidden},
    markdown::Files,
    store::{OpenThread, Paged, Stage},
    thread_state::is_catalog_stub,
    timeline::{self, EditAction, FoldSummary, Segment, Timeline, TurnTail},
    unfinished,
};
use verre_proto::{
    ContentBlock, Item, ItemKind, NoticeLevel, PlanStatus, RequestBody, RequestResolution,
    ThreadStatus, ToolCall, ToolContent, ToolKind, ToolStatus,
};

use super::widgets::dp;
use super::{
    code, history,
    markdown::{Links, MarkdownCache, Parsed, Scroller, Source},
    motion, rows,
    timeline_find::{FIND_ROOM, Matches},
    timeline_quote::Quoting,
    timeline_scroll::{PREFETCH_ROWS, Reach, Scroll, Touched, Toward, next_page},
    timeline_select::{Selecting, Slot},
    timeline_turns::Turns,
    turn_footer, widgets,
};
use crate::{
    model::{MenuBuilder, Model, ModelEvent, now_ms},
    theme,
};

/// Past this a reply shows as it is written: closing its marks replaces the text instead of adding
/// to it, and parsing a long one again with every piece would fall behind.
const LONGEST_COMPLETED: usize = 24 * 1024;

/// How a row is drawn where it is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Plain,
    /// A reply later work has moved past: muted colour, same layout.
    Muted,
    /// A step inside a subagent's own list.
    Nested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Segment(usize),
    Outgoing,
    Working,
    /// The button reading on from a window over older history.
    Newer,
}

/// Which messages can be edited or have their files rewound, derived again when the items or
/// what the agent allows change.
#[derive(Default)]
struct Edits {
    seen: (u64, usize, [bool; 4]),
    actions: HashMap<String, EditAction>,
    last_user_message: Option<String>,
}

impl Edits {
    fn rewind(&self) -> bool {
        self.seen.2[2]
    }

    fn preview(&self) -> bool {
        self.seen.2[3]
    }
}

/// Folds the reader opened, kept in memory like the reading position.
#[derive(Default)]
struct OpenFolds(HashMap<String, HashSet<String>>);

impl Global for OpenFolds {}

fn user_content(model: &Model, thread: &str, item: &str) -> Option<Vec<ContentBlock>> {
    let thread = model.store.open.get(thread)?;
    let found = thread.timeline().0.iter().find(|i| i.id == item)?;
    match &found.kind {
        ItemKind::UserMessage { content } => Some(content.clone()),
        _ => None,
    }
}

pub enum TimelineEvent {
    /// A block to put in the message box.
    Quote(String),
}

impl EventEmitter<TimelineEvent> for TimelineView {}

/// What the texts of the rows still wait for. Until a row is settled its height is not final: a
/// long text shows nothing before it is parsed, and a diagram is a stub until it is drawn. The
/// list asks, so a reader scrolling up does not skip a reply it took for an empty line.
#[derive(Default)]
struct Settling {
    /// The texts of the row being drawn.
    drawn: Vec<Entity<TextViewState>>,
    /// The texts of each row drawn so far, by row key.
    texts: HashMap<String, Vec<WeakEntity<TextViewState>>>,
    /// Watches over the texts being parsed.
    parsing: HashMap<EntityId, Subscription>,
}

/// The height of a typical row before any is measured, in pixels at 100%, so the scrollbar is
/// about right from the start.
fn guessed_height(items: &[Item], segments: &[Segment]) -> f32 {
    const COLUMN: f32 = 736.;
    const LINE: f32 = 24.;
    const STEP: f32 = 32.;
    // Three bytes make a wide character of 14 pixels, one makes a narrow one of about 7.
    const BYTE: f32 = 5.5;
    let height = |text: &str| {
        let lines = text.lines().filter(|line| !line.is_empty());
        lines
            .map(|line| (line.len() as f32 * BYTE / COLUMN).ceil() * LINE)
            .sum::<f32>()
    };
    let total: f32 = segments
        .iter()
        .map(|segment| match segment {
            Segment::Item { at, .. } => match &items[*at].kind {
                ItemKind::AgentMessage { text, .. } => STEP + height(text),
                ItemKind::UserMessage { .. } => 3. * STEP,
                _ => STEP,
            },
            Segment::Steps {
                items: group,
                limit,
            } => STEP * limit.map_or(group.len(), |limit| limit.min(group.len())) as f32,
            Segment::Fold { .. } => STEP,
        })
        .sum();
    total / segments.len().max(1) as f32
}

/// The exit code a call ended with, when a command reported one.
fn exit_code(call: &ToolCall) -> Option<i32> {
    call.content.iter().find_map(|content| match content {
        ToolContent::Terminal { exit_code, .. } | ToolContent::Omitted { exit_code, .. } => {
            *exit_code
        }
        _ => None,
    })
}

/// Fades text to the muted grey: the Markdown view ignores its container's colour.
fn muted_opacity(cx: &App) -> f32 {
    if theme::is_dark(cx) { 0.65 } else { 0.6 }
}

/// When a work row happened, shown while it is pointed at.
fn row_time(id: &str, ts: Option<i64>, muted: Hsla) -> Option<Div> {
    let group = SharedString::from(format!("work-row:{id}"));
    ts.map(|ts| {
        div()
            .flex_none()
            .text_size(rems(11. / 16.))
            .text_color(muted.opacity(0.7))
            .invisible()
            .group_hover(group, |s| s.visible())
            .child(rows::clock(ts))
    })
}

pub struct TimelineView {
    pub model: Entity<Model>,
    pub thread_id: String,
    pub list: ListState,
    keys: Vec<String>,
    entries: Vec<Entry>,
    pub timeline: Timeline,
    pub markdown: MarkdownCache,
    settling: Settling,
    /// Expanded rows and folds, by item or fold id.
    pub expanded: HashSet<String>,
    /// A fold closed: follow again if that left the reader at the end.
    refollow: bool,
    seen: (u64, u64, usize),
    /// Whether each user message's text is too tall to show whole, as last laid out.
    tall: Rc<RefCell<HashMap<String, bool>>>,
    /// The scroll boxes following their newest content, by item id.
    follows: HashMap<String, (ScrollHandle, Rc<Cell<bool>>)>,
    scroll_signal: u64,
    working_since: HashMap<String, i64>,
    pub(super) scroll: Scroll,
    /// Whether the rows are a window over older history, where the end is not the latest.
    detached: bool,
    edits: Edits,
    /// A newer page failed; only the button asks again.
    newer_failed: Rc<Cell<bool>>,
    /// Whether this is the thread's own view rather than a drawer: only that one has find,
    /// the turn rail and selection actions.
    pub(super) primary: bool,
    pub(super) matches: Matches,
    pub(super) turns: Turns,
    pub(super) quoting: Quoting,
    pub(super) selecting: Selecting,
    /// Bumped to abandon a jump that has not landed.
    pub(super) jumps: Rc<Cell<u64>>,
    _observe: Subscription,
    /// Clears the rail's preview when keyboard focus leaves it.
    _blur: Option<Subscription>,
    _clock: Task<()>,
}

impl TimelineView {
    pub fn new(
        model: Entity<Model>,
        thread_id: String,
        primary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe_in(&model, window, |this, _, window, cx| {
            // Wheel handlers use the last painted row indices. Splice pages only
            // during render, when those handlers are replaced in the same frame.
            if this.stamp(cx) != this.seen {
                cx.notify();
            }
            this.sync_find(window, cx);
        });
        // Aligned to the top, as the web shows a short thread, and so that rows have known
        // bounds while following.
        let list = ListState::new(0, ListAlignment::Top, px(600.));
        list.set_follow_mode(FollowMode::Tail);
        {
            let entity = cx.weak_entity();
            list.set_scroll_handler(move |event, _, cx| {
                let near_top = event.visible_range.start < PREFETCH_ROWS;
                // The list is still borrowed here.
                let entity = entity.clone();
                cx.defer(move |cx| {
                    cx.set_global(Touched(Some(entity.clone())));
                    let _ = entity.update(cx, |this, cx| {
                        if near_top {
                            this.near_top_reached(cx);
                        }
                        this.after_scroll(cx);
                    });
                });
            });
        }
        {
            let entity = cx.weak_entity();
            list.set_item_measurement_readiness(move |row, cx| {
                entity
                    .read_with(cx, |this, cx| this.is_settled(row, cx))
                    .unwrap_or(true)
            });
        }
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.entries.last() == Some(&Entry::Working) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let expanded = cx
            .try_global::<OpenFolds>()
            .and_then(|folds| folds.0.get(&thread_id).cloned())
            .unwrap_or_default();
        let mut this = Self {
            model,
            thread_id,
            list,
            keys: Vec::new(),
            entries: Vec::new(),
            timeline: Timeline::default(),
            markdown: MarkdownCache::default(),
            settling: Settling::default(),
            expanded,
            refollow: false,
            seen: (u64::MAX, 0, 0),
            follows: HashMap::new(),
            tall: Rc::default(),
            scroll_signal: 0,
            working_since: HashMap::new(),
            scroll: Scroll::new(cx),
            detached: false,
            edits: Edits::default(),
            newer_failed: Rc::default(),
            primary,
            matches: Matches::default(),
            turns: Turns::new(cx),
            quoting: Quoting::new(cx),
            selecting: Selecting::default(),
            jumps: Rc::default(),
            _observe: observe,
            _blur: None,
            _clock: clock,
        };
        this.refresh(cx);
        this.sync_find(window, cx);
        let focus = this.turns.focus.clone();
        this._blur = Some(cx.on_blur(&focus, window, |this, _, cx| this.blur_rail(cx)));
        this
    }

    pub(super) fn thread<'a>(&self, model: &'a Model) -> Option<&'a OpenThread> {
        model.store.open.get(&self.thread_id)
    }

    pub(super) fn rows(&self) -> usize {
        self.keys.len()
    }

    pub(super) fn key(&self, row: usize) -> Option<&str> {
        self.keys.get(row).map(String::as_str)
    }

    pub(super) fn detached(&self) -> bool {
        self.detached
    }

    fn refresh_edits(&mut self, cx: &App) {
        let model = self.model.read(cx);
        let caps = model.store.history_capabilities(&self.thread_id);
        let rollback = caps.is_some_and(|c| c.history_edit.rollback_conversation);
        let branch = self.primary && !rollback && caps.is_some_and(|c| c.fork.at_turn);
        let flags = [
            rollback,
            branch,
            caps.is_some_and(|c| c.history_edit.rewind_files),
            caps.is_some_and(|c| c.history_edit.preview_rewind_files),
        ];
        let Some(thread) = self.thread(model) else {
            self.edits = Edits::default();
            return;
        };
        let (items, has_more) = thread.timeline();
        let seen = (thread.revision, items.len(), flags);
        if seen == self.edits.seen {
            return;
        }
        let last_user_message = rollback
            .then(|| {
                thread
                    .items
                    .iter()
                    .rev()
                    .find(|i| matches!(i.kind, ItemKind::UserMessage { .. }))
                    .map(|i| i.id.clone())
            })
            .flatten();
        self.edits = Edits {
            seen,
            actions: timeline::edit_actions(
                items,
                has_more,
                rollback,
                branch,
                last_user_message.as_deref(),
            ),
            last_user_message,
        };
    }

    /// Right-clicking a selection offers to copy it; links and file references, which open
    /// their own menu on release, replace it.
    fn selection_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(copied) = self.selected(cx).map(Rc::new) else {
            return;
        };
        let store = &self.model.read(cx).store;
        let label = store.tr("common.copy");
        let quote = self.can_quote(cx).then(|| store.tr("selection.quote"));
        let view = cx.weak_entity();
        let build: MenuBuilder = Rc::new(move |menu, _, _| {
            let copied = copied.clone();
            let view = view.clone();
            menu.item(
                PopupMenuItem::new(label)
                    .icon(widgets::lucide("copy"))
                    .on_click(move |_, window, cx| {
                        super::timeline_select::write(&copied, window, cx)
                    }),
            )
            .when_some(quote, |menu, quote| {
                menu.item(
                    PopupMenuItem::new(quote)
                        .icon(widgets::lucide("quote"))
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |timeline, cx| {
                                timeline.quote_selection(window, cx);
                            });
                        }),
                )
            })
        });
        self.model
            .update(cx, |_, cx| cx.emit(ModelEvent::Menu(at, build)));
    }

    /// The rewind and edit buttons of a user message.
    fn history_buttons(&self, id: &str, cx: &App) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let mut buttons = Vec::new();
        if self.edits.rewind() {
            let (model, thread, message) =
                (self.model.clone(), self.thread_id.clone(), id.to_owned());
            let preview = self.edits.preview();
            buttons.push(
                widgets::icon_button_xs(
                    SharedString::from(format!("rewind:{id}")),
                    "rotate-ccw-clock",
                    store.tr("history.rewindFiles"),
                    cx,
                )
                .on_click(move |_, window, cx| {
                    history::rewind(
                        model.clone(),
                        thread.clone(),
                        message.clone(),
                        preview,
                        window,
                        cx,
                    )
                })
                .into_any_element(),
            );
        }
        if let Some(action) = self.edits.actions.get(id).cloned() {
            let label = store.tr(match action {
                EditAction::Rollback { .. } => "history.rollback",
                EditAction::Fork { .. } => "history.editInBranch",
                EditAction::NewThread => "history.editInNewChat",
            });
            let (model, thread, message) =
                (self.model.clone(), self.thread_id.clone(), id.to_owned());
            let last = self.edits.last_user_message.clone();
            buttons.push(
                widgets::icon_button_xs(
                    SharedString::from(format!("edit:{id}")),
                    "pencil",
                    label,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    let Some(content) = user_content(model.read(cx), &thread, &message) else {
                        return;
                    };
                    let edit = match &action {
                        EditAction::Rollback { turn_id } => {
                            let Some(last) = last.clone() else {
                                return;
                            };
                            history::Edit::Rollback {
                                turn: turn_id.clone(),
                                last_user_message: last,
                                content,
                            }
                        }
                        EditAction::Fork { turn_id } => history::Edit::Fork {
                            turn: turn_id.clone(),
                            content,
                        },
                        EditAction::NewThread => history::Edit::NewThread { content },
                    };
                    history::edit(model.clone(), thread.clone(), edit, window, cx)
                })
                .into_any_element(),
            );
        }
        buttons
    }

    fn stamp(&self, cx: &App) -> (u64, u64, usize) {
        let model = self.model.read(cx);
        let outgoing = model.store.shown_outgoing(&self.thread_id);
        (
            model
                .store
                .open
                .get(&self.thread_id)
                .map_or(0, |t| t.revision),
            outgoing.map_or(0, |o| {
                o.since as u64 + o.stage as u64 + 8 * u64::from(o.slow(now_ms()))
            }),
            model.store.outgoing.len(),
        )
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let stamp = self.stamp(cx);
        if stamp == self.seen {
            return;
        }
        self.seen = stamp;
        self.rebuild(cx);
    }

    pub(super) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let Some(thread) = self.thread(model) else {
            self.list.splice(0..self.keys.len(), 0);
            self.keys.clear();
            self.entries.clear();
            cx.notify();
            return;
        };
        let anchor = self.anchor();
        let had_older = self.scroll.has_older;
        let (items, has_more) = thread.timeline();
        let loading_older = thread.loading_older;
        let status = model
            .store
            .threads
            .get(&self.thread_id)
            .map_or(thread.summary.status, |t| t.status);
        let running = status == ThreadStatus::Running;
        let tail = TurnTail::of(status, thread.history.is_some());
        let built = timeline::build(items, tail, true, &self.expanded);
        let item_rows = Selecting::index(items, &built.segments);
        let mut keys: Vec<String> = built
            .segments
            .iter()
            .map(|segment| match segment {
                Segment::Item { at, .. } => items[*at].id.clone(),
                Segment::Steps { items: group, .. } => format!("g:{}", items[group[0]].id),
                Segment::Fold { id, .. } => id.clone(),
            })
            .collect();
        let mut entries: Vec<Entry> = (0..built.segments.len()).map(Entry::Segment).collect();
        let outgoing = model.store.shown_outgoing(&self.thread_id).is_some();
        if outgoing {
            keys.push("outgoing".into());
            entries.push(Entry::Outgoing);
        }
        if running
            && !outgoing
            && thread.history.is_none()
            && timeline::working(&thread.items).is_some()
        {
            keys.push("working".into());
            entries.push(Entry::Working);
        }
        let detached = thread.history.is_some();
        if detached {
            keys.push("newer".into());
            entries.push(Entry::Newer);
        }
        let prefix = self
            .keys
            .iter()
            .zip(&keys)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self.keys[prefix..]
            .iter()
            .rev()
            .zip(keys[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old = self.keys.len() - suffix;
        if self.keys.is_empty() {
            let guess = guessed_height(items, &built.segments) * self.scroll.zoom;
            let height = self.remembered_height(cx).unwrap_or(px(guess));
            self.list = self.list.clone().with_uniform_item_height(height);
        }
        self.list.splice(prefix..old, keys.len() - suffix - prefix);
        let jump = thread.scroll_signal != self.scroll_signal;
        self.scroll_signal = thread.scroll_signal;
        self.scroll.has_older = has_more;
        self.scroll.loading_older = loading_older;
        self.keys = keys;
        self.entries = entries;
        self.timeline = built;
        self.selecting.rows = item_rows;
        if detached != self.detached {
            self.detached = detached;
            if detached {
                self.list.set_follow_mode(FollowMode::Normal);
            } else {
                // Following resumes at the end, without moving a reader who is elsewhere.
                let top = self.list.logical_scroll_top();
                self.list.set_follow_mode(FollowMode::Tail);
                self.list.scroll_to(top);
            }
        }
        if jump {
            self.follow();
        } else if let Some(anchor) = anchor {
            self.reanchor(anchor, had_older, cx);
        }
        self.restore(cx);
        self.refresh_turns(cx);
        cx.notify();
    }

    pub(super) fn load_newer(&mut self, cx: &mut Context<Self>) {
        let id = self.thread_id.clone();
        let (failed, drawn) = (self.newer_failed.clone(), self.turns.drawn.clone());
        failed.set(false);
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.load_newer(&id, move |_, paged| {
                    failed.set(paged == Paged::Failed);
                    // A page folded into the rows already there changes none of them, so
                    // the next layout must look again.
                    drawn.take();
                })
            })
        });
    }

    /// The history to read next without being asked, when the rows drawn end near an edge of
    /// what is loaded. Asked again after each page, as a folded one adds no row.
    pub(super) fn wants_page(&self, cx: &App) -> Option<Toward> {
        let thread = self.thread(self.model.read(cx))?;
        if thread.loading_newer || thread.loading_older {
            return None;
        }
        let reach = Reach {
            older: self.may_read_older(),
            keeps_latest: thread.older_keeps_latest(),
            newer: self.detached && !self.scroll.upward.get() && !self.newer_failed.get(),
        };
        next_page(self.visible_rows()?, self.entries.len(), reach)
    }

    fn newer_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let loading = self
            .thread(self.model.read(cx))
            .is_some_and(|thread| thread.loading_newer);
        let label = self.model.read(cx).store.tr("thread.newer");
        div()
            .pt(dp(16.))
            .flex()
            .justify_center()
            .child(
                Button::new("load-newer")
                    .ghost()
                    .xsmall()
                    .label(label)
                    .loading(loading)
                    .on_click(cx.listener(|this, _, _, cx| this.load_newer(cx))),
            )
            .into_any_element()
    }

    /// `toggle` for a caller that has no view at hand.
    fn toggler(&self, id: &str, row: usize, cx: &Context<Self>) -> impl Fn(&mut App) + 'static {
        let (view, id) = (cx.weak_entity(), id.to_owned());
        move |cx| {
            let _ = view.update(cx, |this, cx| this.toggle(&id, row, cx));
        }
    }

    /// Thinking opens by itself while it streams, so closing it is remembered too.
    fn toggle_thought(&mut self, id: &str, streaming: bool, row: usize, cx: &mut Context<Self>) {
        let closed = timeline::closed_thought_key(id);
        if timeline::thought_open(id, streaming, &|key| self.expanded.contains(key)) {
            self.expanded.remove(id);
            self.expanded.insert(closed);
            // Opening again starts at the newest content.
            self.follows.remove(id);
        } else {
            self.expanded.remove(&closed);
            self.expanded.insert(id.to_owned());
        }
        self.list.remeasure_items(row..row + 1);
        cx.notify();
    }

    /// Collapsing a long message pulls the later conversation up, so its button stays where the
    /// reader clicked it, as far as scrolling allows.
    fn collapse_in_place(
        &mut self,
        id: &str,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self
            .list
            .bounds_for_item(row)
            .filter(|_| !self.list.is_following_tail());
        self.toggle(id, row, cx);
        let Some(before) = before else { return };
        cx.on_next_frame(window, move |_, window, cx| {
            // The frame after this one has measured the shorter row.
            cx.on_next_frame(window, move |this, _, cx| {
                if let Some(after) = this.list.bounds_for_item(row) {
                    this.list.scroll_by(after.bottom() - before.bottom());
                    cx.notify();
                }
            });
            cx.notify();
        });
    }

    pub fn toggle(&mut self, id: &str, row: usize, cx: &mut Context<Self>) {
        if self.expanded.remove(id) {
            // Opening again starts at the newest content.
            self.follows.remove(id);
        } else {
            self.expanded.insert(id.to_owned());
        }
        self.list.remeasure_items(row..row + 1);
        cx.notify();
    }

    /// Notes the texts just drawn in `row`, and draws again when the ones being parsed are done.
    fn watch_texts(&mut self, row: usize, cx: &mut Context<Self>) {
        let drawn = std::mem::take(&mut self.settling.drawn);
        for state in &drawn {
            let id = state.entity_id();
            if state.read(cx).is_parsing() && !self.settling.parsing.contains_key(&id) {
                let watch = cx.observe(state, |this, state, cx| {
                    if !state.read(cx).is_parsing() {
                        this.settling.parsing.remove(&state.entity_id());
                        cx.notify();
                    }
                });
                self.settling.parsing.insert(id, watch);
            }
        }
        let Some(key) = self.keys.get(row) else {
            return;
        };
        if drawn.is_empty() {
            self.settling.texts.remove(key);
        } else {
            let texts = drawn.iter().map(Entity::downgrade).collect();
            self.settling.texts.insert(key.clone(), texts);
        }
    }

    /// Whether the height `row` was last drawn at is the one it will keep.
    fn is_settled(&self, row: usize, cx: &App) -> bool {
        let texts = self
            .keys
            .get(row)
            .and_then(|key| self.settling.texts.get(key));
        texts.into_iter().flatten().all(|text| {
            text.upgrade().is_none_or(|text| {
                !text.read(cx).is_parsing() && super::rich::is_settled(text.entity_id(), cx)
            })
        })
    }

    fn render_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.entries.get(row).cloned() else {
            return div().into_any_element();
        };
        self.paint_row(row, cx);
        self.settling.drawn.clear();
        let older = (row == 0).then(|| self.older_button(cx)).flatten();
        let element = match entry {
            Entry::Segment(at) => self.segment(row, at, window, cx),
            Entry::Outgoing => self.outgoing_row(cx),
            Entry::Working => self.working_row(cx),
            Entry::Newer => self.newer_row(cx),
        };
        self.watch_texts(row, cx);
        let last = row + 1 == self.entries.len();
        let element = match older {
            Some(older) => div()
                .flex()
                .flex_col()
                .child(older)
                .child(element)
                .into_any_element(),
            None => element,
        };
        rows::message_column(self.model.read(cx), element)
            .when(row == 0, |d| {
                let top = if self.scroll.has_older { 16. } else { 12. };
                // An open find bar gets room of its own above the first line.
                let room = if self.matches.bar.is_some() {
                    FIND_ROOM
                } else {
                    0.
                };
                d.pt(dp(top + room))
            })
            .when(last, |d| d.pb(dp(24.)))
            .into_any_element()
    }

    fn segment(
        &mut self,
        row: usize,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let model = self.model.clone();
        let data = model.read(cx);
        let Some(thread) = self.thread(data) else {
            return div().into_any_element();
        };
        let (items, _) = thread.timeline();
        let Some(segment) = self.timeline.segments.get(at).cloned() else {
            return div().into_any_element();
        };
        let previous = at.checked_sub(1).map(|p| self.timeline.segments[p].clone());
        let gap = timeline::gap(items, previous.as_ref(), &segment).pixels();
        let element = match &segment {
            Segment::Item { at, muted } => {
                let item = items[*at].clone();
                let look = if *muted { Look::Muted } else { Look::Plain };
                self.item(row, &item, look, window, cx)
            }
            Segment::Steps {
                items: group,
                limit,
            } => {
                let steps: Vec<Item> = group.iter().map(|&i| items[i].clone()).collect();
                self.steps(row, &steps, *limit, window, cx)
            }
            Segment::Fold {
                id, open, summary, ..
            } => self.fold_row(row, id, *open, summary, cx),
        };
        div().pt(dp(gap)).child(element).into_any_element()
    }

    /// Consecutive steps, each as its own row; a running turn keeps the latest in view.
    fn steps(
        &mut self,
        row: usize,
        steps: &[Item],
        limit: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let earlier = timeline::earlier_steps(steps.len(), limit);
        let key = timeline::earlier_key(&steps[0].id);
        let all = self.expanded.contains(&key);
        let mut body = div().flex().flex_col();
        if earlier > 0 {
            let store = &self.model.read(cx).store;
            let label = store.trv("fold.earlier", &[("n", &earlier.to_string())]);
            let toggle = self.toggler(&key, row, cx);
            let muted = theme::color(cx, "mutedForeground");
            let id = key.clone();
            let header = rows::log_header(
                SharedString::from(key.clone()),
                widgets::icon("layers", 16., muted),
                div().min_w_0().truncate().child(label.clone()),
                Some(all),
                cx,
            )
            .children(rows::log_chevron(Some(all), cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, row, cx)));
            body = body.child(div().py(dp(2.)).child(rows::log_name(
                header,
                label,
                Some(all),
                toggle,
            )));
        }
        for step in &steps[if all { 0 } else { earlier }..] {
            let element = self.item(row, step, Look::Plain, window, cx);
            body = body.child(div().py(dp(2.)).child(element));
        }
        body.into_any_element()
    }

    /// One line per finished turn for the steps and narration it tucked away.
    fn fold_row(
        &mut self,
        row: usize,
        id: &str,
        open: bool,
        summary: &FoldSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let mut text = match summary.duration_ms {
            Some(ms) => {
                let spent = duration(ms, |key, vars| store.trv(key, vars));
                store.trv("fold.worked", &[("duration", &spent)])
            }
            None => store.tr("fold.workedUnknown").to_owned(),
        };
        // Only turns that ended well fold, so a step that failed on the way is no alarm.
        for (count, key) in [
            (summary.steps, "fold.steps"),
            (summary.failed, "group.failed"),
            (summary.notes, "fold.notes"),
        ] {
            if count == 0 {
                continue;
            }
            text.push_str(" · ");
            text.push_str(&store.trv(key, &[("n", &count.to_string())]));
        }
        let muted = theme::color(cx, "mutedForeground");
        let foreground = theme::color(cx, "foreground");
        let ring = theme::color(cx, "ring");
        let fold = id.to_owned();
        let toggle = {
            let (view, fold) = (cx.weak_entity(), id.to_owned());
            move |cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.toggle_fold(&fold, row, cx));
            }
        };
        let button = div()
            .id(SharedString::from(id.to_owned()))
            .tab_index(0)
            .flex()
            .items_center()
            .gap(dp(4.))
            .min_w_0()
            .min_h(dp(24.))
            .px(dp(1.))
            .rounded(dp(6.))
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |s| s.border_color(ring.opacity(0.7)))
            .cursor_pointer()
            .text_sm()
            .text_color(muted)
            .hover(|s| s.text_color(foreground))
            .child(div().min_w_0().truncate().child(text.clone()))
            .child(widgets::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                muted,
            ))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&fold, row, cx)));
        div()
            .flex()
            .pb(dp(6.))
            .border_b_1()
            .border_color(theme::color(cx, "border").opacity(0.6))
            .child(rows::log_name(button, text, Some(open), toggle))
            .into_any_element()
    }

    /// Opening a fold releases following and keeps the clicked line where it is; closing one at
    /// the end follows again.
    pub(super) fn toggle_fold(&mut self, id: &str, row: usize, cx: &mut Context<Self>) {
        let opening = !self.expanded.remove(id);
        if opening {
            self.expanded.insert(id.to_owned());
            self.list.pause_following_tail();
        }
        self.refollow = !opening;
        self.remember_folds(cx);
        self.list.remeasure_items(row..row + 1);
        self.rebuild(cx);
    }

    pub(super) fn remember_folds(&self, cx: &mut App) {
        let folds = self
            .expanded
            .iter()
            .filter(|id| id.starts_with("fold:"))
            .cloned()
            .collect();
        cx.default_global::<OpenFolds>()
            .0
            .insert(self.thread_id.clone(), folds);
    }
    pub fn item(
        &mut self,
        row: usize,
        item: &Item,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &item.kind {
            ItemKind::UserMessage { content } => self.user_message(row, item, content, cx),
            ItemKind::AgentMessage {
                text, streaming, ..
            } => self.agent_message(item, text, *streaming, look, cx),
            ItemKind::AgentContent { content } => self.agent_content(item, content, cx),
            ItemKind::Reasoning { text, streaming } => {
                self.reasoning(row, item, text, *streaming, cx)
            }
            ItemKind::ToolCall(call) => self.tool(row, item, call, window, cx),
            ItemKind::Plan { entries } => self.plan(&item.id, entries, cx),
            ItemKind::Notice {
                level,
                text,
                detail,
            } => {
                let text = self.model.read(cx).store.notice_text(text, detail.as_ref());
                self.notice(&item.id, *level, &text, cx)
            }
            ItemKind::Request(request) => self.resolved_request(request, cx),
            ItemKind::TurnEnd {
                stop_reason,
                duration_ms,
                usage,
                run,
            } => self.turn_end(item, *stop_reason, *duration_ms, usage.as_ref(), run, cx),
        }
    }

    fn user_message(
        &mut self,
        row: usize,
        item: &Item,
        content: &[ContentBlock],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.id.clone();
        let text = content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let images = rows::images(content, &format!("img:{id}"), &self.model, cx);
        let files: Vec<String> = content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::File { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect();
        // Taller than 188px is clipped; before the first layout a guess keeps long text clipped.
        let long = self
            .tall
            .borrow()
            .get(&id)
            .copied()
            .unwrap_or_else(|| text.lines().count() > 8 || text.len() > 700);
        let expanded = self.expanded.contains(&id);
        let store = &self.model.read(cx).store;
        let more = store.tr(if expanded {
            "item.showLess"
        } else {
            "item.showFull"
        });
        let toggle_id = id.clone();
        let copy_text = text.clone();
        let history_buttons = self.history_buttons(&id, cx);
        let time = item.ts.map(rows::clock).unwrap_or_default();
        let group = SharedString::from(format!("user-row:{id}"));
        let highlights = self.mark_text(&id, &text, cx);
        let active = self
            .active_in(&id)
            .and_then(|n| highlights.get(n.min(highlights.len().saturating_sub(1))))
            .map(|(range, _)| range.clone());
        let paint = self.selecting.paint.clone();
        let slot = Slot {
            paint: &paint,
            item: &id,
            part: String::new(),
        };
        let len = text.len();
        let (mut plain, layout) = slot.run(0, len, len, text.clone().into(), highlights);
        if let Some(range) = active {
            let line = self.matches.line.clone();
            plain = plain.on_prepaint(move |_, _, _| {
                if let Some(at) = layout.position_for_index(range.start) {
                    line.set(Some(Bounds::new(at, size(px(0.), layout.line_height()))));
                }
            });
        }
        let said = self.said(true, &text, cx);
        let bubble = div()
            .max_w(relative(0.8))
            .flex()
            .flex_col()
            .gap(dp(6.))
            .rounded(dp(16.))
            .px(dp(14.))
            .py(dp(10.))
            .bg(theme::color(cx, "messageSurface"))
            .text_color(theme::color(cx, "messageForeground"))
            .child({
                let (tall, measured, view) = (self.tall.clone(), id.clone(), cx.weak_entity());
                let limit = px(188. * self.scroll.zoom);
                let surface = theme::color(cx, "messageSurface");
                div()
                    .id(ElementId::Name(format!("user-text:{id}").into()))
                    // The styled text has no node of its own.
                    .role(Role::Label)
                    .aria_value(SharedString::from(said))
                    .relative()
                    .flex()
                    .flex_col()
                    .when(long && !expanded, |d| d.max_h(dp(176.)).overflow_hidden())
                    .child(div().flex_none().relative().child(plain).on_prepaint(
                        move |bounds, window, _| {
                            let is = bounds.size.height > limit;
                            if tall.borrow_mut().insert(measured, is) != Some(is) {
                                window.on_next_frame(move |_, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.list.remeasure_items(row..row + 1);
                                        cx.notify();
                                    });
                                });
                            }
                        },
                    ))
                    .when(long && !expanded, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(dp(28.))
                                .bg(linear_gradient(
                                    180.,
                                    linear_color_stop(surface.opacity(0.), 0.),
                                    linear_color_stop(surface, 1.),
                                )),
                        )
                    })
            })
            .children(files.iter().map(|path| rows::file_chip(path, cx)))
            .when(long, |d| {
                d.child(
                    div()
                        .id(ElementId::Name(format!("show-more:{id}").into()))
                        .role(Role::Button)
                        .aria_label(SharedString::from(more))
                        .tab_index(0)
                        .text_xs()
                        .opacity(0.7)
                        .cursor_pointer()
                        .child(more)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if expanded {
                                this.collapse_in_place(&toggle_id, row, window, cx);
                            } else {
                                this.toggle(&toggle_id, row, cx);
                            }
                        })),
                )
            });
        div()
            .group(group.clone())
            .flex()
            .flex_col()
            .items_end()
            .gap(dp(4.))
            .children(images.map(|images| images.justify_end()))
            .child(bubble)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .h(dp(20.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .text_xs()
                    .text_color(theme::color(cx, "mutedForeground"))
                    .child(time)
                    .child(rows::copy_button(
                        SharedString::from(format!("copy:{id}")),
                        copy_text,
                    ))
                    .children(history_buttons),
            )
            .into_any_element()
    }

    fn agent_message(
        &mut self,
        item: &Item,
        text: &str,
        streaming: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if text.is_empty() && streaming {
            return rows::cursor(cx).into_any_element();
        }
        let shown = if streaming && text.len() <= LONGEST_COMPLETED {
            unfinished::complete(text)
        } else {
            text.into()
        };
        // A long reply is parsed aside, and a replacement discards the parse before it: with pieces
        // coming faster than that takes, nothing would show. Its row is drawn again when it is done.
        let pending = self.markdown.parsing(&item.id, cx).filter(|_| streaming);
        let shown = match pending {
            Some(pending) if !shown.starts_with(pending) => pending.to_owned().into(),
            _ => shown,
        };
        let (mut parsed, links) = self.parsed(&item.id, &shown, true, cx);
        parsed.streaming = streaming;
        let muted = theme::color(cx, "mutedForeground");
        self.mark_message(&item.id, &item.id, "", &parsed.state, cx);
        let fallback = self.timeline.fallbacks.get(&item.id).cloned();
        let caret = streaming.then(|| {
            let color = theme::color(cx, "foreground");
            motion::caret(item.id.clone(), parsed.state.clone(), parsed.end, color)
        });
        let size = if look == Look::Nested {
            super::markdown::SMALL
        } else {
            self.model.read(cx).store.ui.chat_font_size as f32
        };
        let said = self.said(false, text, cx);
        div()
            .id(ElementId::Name(format!("reply:{}", item.id).into()))
            // Text drawn from Markdown has no node of its own.
            .role(Role::Label)
            .aria_value(SharedString::from(said))
            .w_full()
            // Faded as a whole, so links and code keep their own colours, as on the web.
            .when(look != Look::Plain, |d| d.opacity(muted_opacity(cx)))
            .when(look == Look::Nested, |d| {
                d.text_sm().text_color(muted).py(dp(4.))
            })
            .child(self.selecting.paint.markdown(
                &item.id,
                "",
                &parsed.state,
                super::markdown::view(&parsed, &links, size, cx).selectable(false),
            ))
            .children(caret)
            .children(fallback.map(|answer| turn_footer::answer_footer(&item.id, answer)))
            .into_any_element()
    }

    /// What an agent put in its reply besides text.
    fn agent_content(
        &mut self,
        item: &Item,
        content: &[ToolContent],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().w_full().min_w_0().flex().flex_col().gap(dp(8.));
        for (index, block) in content.iter().enumerate() {
            let key = format!("{}:{index}", item.id);
            body = body.child(match block {
                ToolContent::Text { text } => {
                    let paint = self.selecting.paint.clone();
                    let slot = Slot {
                        paint: &paint,
                        item: &item.id,
                        part: format!("c{index}"),
                    };
                    code::text_block(&key, text, Some(slot), cx)
                }
                _ => self.media(&key, block, cx),
            });
        }
        body.into_any_element()
    }

    /// A picture, a link, or a line on something Verre has no view for.
    fn media(&mut self, key: &str, block: &ToolContent, cx: &mut Context<Self>) -> AnyElement {
        match block {
            ToolContent::Image { mime_type, data } => {
                rows::inline_image(key, mime_type, data, &self.model)
            }
            ToolContent::Link { uri, name } => {
                let text = verre_client::format::link_markdown(uri, name.as_deref());
                let (parsed, links) = self.parsed(key, &text, true, cx);
                div()
                    .w_full()
                    .text_sm()
                    .child(super::markdown::view(
                        &parsed,
                        &links,
                        super::markdown::SMALL,
                        cx,
                    ))
                    .into_any_element()
            }
            ToolContent::Unsupported {
                kind,
                mime_type,
                bytes,
            } => {
                let what = [
                    Some(kind.clone()),
                    mime_type.clone(),
                    bytes.map(verre_client::format::bytes),
                ];
                let what = what.into_iter().flatten().collect::<Vec<_>>().join(" · ");
                let store = &self.model.read(cx).store;
                div()
                    .text_xs()
                    .text_color(theme::color(cx, "mutedForeground"))
                    .child(store.trv("item.unsupported", &[("what", &what)]))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    /// Scrolls until `line` is near the top, no longer following the end.
    pub fn show_line(&mut self, line: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.cancel_jump();
        self.list
            .scroll_by(line.top() - self.list.viewport_bounds().top() - px(48.));
        cx.notify();
    }

    /// Markdown of this thread, whose relative paths name files in its folder.
    fn parsed(
        &mut self,
        key: &str,
        text: &str,
        agent: bool,
        cx: &mut Context<Self>,
    ) -> (Parsed, Links) {
        let mut links = self.links(cx);
        links.scroller = Some(Scroller::Timeline(cx.weak_entity()));
        let source = Source {
            agent,
            files: if links.cwd.is_some() {
                Files::Folder
            } else {
                Files::Absolute
            },
        };
        let parsed = self.markdown.parsed(key, text, source, cx);
        self.settling.drawn.push(parsed.state.clone());
        (parsed, links)
    }

    /// A message with who wrote it, as a screen reader says it.
    fn said(&self, user: bool, text: &str, cx: &App) -> String {
        let model = self.model.read(cx);
        let Some(thread) = self.thread(model).map(|thread| &thread.summary) else {
            return text.to_owned();
        };
        let who = match user {
            // What a subagent was asked came from an agent, not from the user.
            true if thread.parent.is_some() => return text.to_owned(),
            true => model.store.tr("item.you"),
            false => super::thread::agent_name(&model.store, &thread.agent_id),
        };
        model
            .store
            .trv("item.said", &[("who", who), ("text", text)])
    }

    /// What names of files in this thread lead to.
    fn links(&self, cx: &App) -> Links {
        Links {
            thread: Some(self.thread_id.clone()),
            ..Links::new(&self.model, self.cwd(cx))
        }
    }

    pub(super) fn cwd(&self, cx: &App) -> Option<String> {
        self.thread(self.model.read(cx))?
            .summary
            .cwd
            .clone()
            .filter(|cwd| !cwd.trim().is_empty())
    }

    fn reasoning(
        &mut self,
        row: usize,
        item: &Item,
        text: &str,
        streaming: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.id.clone();
        let preview = timeline::reasoning_preview(text, streaming);
        let expandable = !preview.is_empty();
        // Thinking shows while it streams and folds to its preview line after.
        let open = expandable
            && timeline::thought_open(&id, streaming, &|key| self.expanded.contains(key));
        let store = &self.model.read(cx).store;
        let label = store.tr(if streaming {
            "item.thinking"
        } else {
            "item.thought"
        });
        let muted = theme::color(cx, "mutedForeground");
        let spoken = format!("{label} {preview}");
        let header_id = id.clone();
        let header = rows::log_header(
            SharedString::from(format!("reasoning:{id}")),
            widgets::icon("brain", 16., muted),
            div()
                .flex()
                .gap(dp(8.))
                .min_w_0()
                .child(div().flex_none().map(|d| {
                    if streaming {
                        let bright = theme::color(cx, "foreground");
                        d.child(motion::shine(id.clone(), label.to_owned(), muted, bright))
                    } else {
                        d.child(label)
                    }
                }))
                .when(!open, |d| {
                    d.child(div().min_w_0().truncate().opacity(0.7).child(preview))
                }),
            expandable.then_some(open),
            cx,
        )
        .group(SharedString::from(format!("work-row:{id}")))
        .children(row_time(&id, item.ts, muted))
        .children(rows::log_chevron(expandable.then_some(open), cx))
        .when(expandable, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_thought(&header_id, streaming, row, cx)
            }))
        });
        let toggle = {
            let (view, id) = (cx.weak_entity(), id.clone());
            move |cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.toggle_thought(&id, streaming, row, cx));
            }
        };
        let header = rows::log_name(header, spoken, expandable.then_some(open), toggle);
        let body = open.then(|| {
            let key = format!("thought:{id}");
            let (parsed, links) = self.parsed(&key, text, false, cx);
            self.mark_message(&key, &id, "thought", &parsed.state, cx);
            let body = div()
                .id(ElementId::Name(format!("thought-body:{id}").into()))
                .ml(dp(32.))
                // Five lines while it streams.
                .map(|d| {
                    if streaming {
                        d.h(dp(112.))
                    } else {
                        d.max_h(dp(384.))
                    }
                })
                .overflow_y_scroll()
                .text_sm()
                .text_color(muted)
                .opacity(muted_opacity(cx))
                .child(
                    self.selecting.paint.markdown(
                        &id,
                        "thought",
                        &parsed.state,
                        super::markdown::view(&parsed, &links, super::markdown::SMALL, cx)
                            .selectable(false),
                    ),
                );
            if !streaming {
                return body.into_any_element();
            }
            let body = self.follow_box(&id, body, cx);
            let scrolled = self.follows.get(&id).is_some_and(|(handle, follow)| {
                handle.offset().y < px(-1.) || (follow.get() && handle.max_offset().y > px(1.))
            });
            let background = theme::color(cx, "background");
            div()
                .relative()
                .child(body)
                .when(scrolled, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(dp(32.))
                            .right_0()
                            .h(dp(24.))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(background, 0.),
                                linear_color_stop(background.opacity(0.), 1.),
                            )),
                    )
                })
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(body)
            .into_any_element()
    }

    fn tool(
        &mut self,
        row: usize,
        item: &Item,
        call: &ToolCall,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.id.clone();
        let open = self.expanded.contains(&id);
        let expandable = !call.content.is_empty() || call.input.is_some() || call.output.is_some();
        let nested = timeline::subagent_items(call, item.ordinal);
        let running = self.running_call(item, call, cx);
        let store = &self.model.read(cx).store;
        let failed = call.status == ToolStatus::Failed;
        let muted = theme::color(cx, "mutedForeground");
        let error = theme::color(cx, "errorForeground");
        let icon = match call.kind {
            ToolKind::Read => "file-text",
            ToolKind::Edit => "file-pen",
            ToolKind::Delete => "trash",
            ToolKind::Move => "folder-input",
            ToolKind::Search => "search",
            ToolKind::Execute => "square-terminal",
            ToolKind::Think => "brain",
            ToolKind::Fetch => "globe",
            ToolKind::Agent => "bot",
            ToolKind::Mcp => "plug",
            ToolKind::Other => "wrench",
        };
        let icon = if running {
            widgets::spinner().small().color(muted).into_any_element()
        } else {
            widgets::icon(icon, 16., if failed { error } else { muted }).into_any_element()
        };
        let mut title = reveal_hidden(&timeline::tool_title(call)).into_owned();
        if nested.is_some() {
            title = format!("{} · {title}", store.tr("item.subagent"));
        }
        let activity = nested
            .as_deref()
            .filter(|_| running && !open)
            .map(|steps| timeline::subagent_activity(call, steps))
            .filter(|a| !a.is_empty());
        let (added, removed) = timeline::diff_stats(&call.content);

        let status_label = match call.status {
            ToolStatus::Pending => Some(store.tr("item.pending").to_owned()),
            ToolStatus::Cancelled => Some(store.tr("item.stop.cancelled").to_owned()),
            ToolStatus::Failed => exit_code(call)
                .map(|code| store.trv("item.exitCode", &[("code", &code.to_string())])),
            _ => None,
        };
        let pending = call.status == ToolStatus::Pending;
        let title_full = reveal_hidden(&call.title).into_owned();
        let shown_title = one_line(&title);
        let found = self.mark_text(&id, &shown_title, cx);
        let spoken = [Some(&title), activity.as_ref(), status_label.as_ref()]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        let header_id = id.clone();
        let header = rows::log_header(
            SharedString::from(format!("tool:{id}")),
            icon,
            div()
                .flex()
                .gap(dp(8.))
                .min_w_0()
                .when(failed, |d| d.text_color(error))
                .child(if running && found.is_empty() {
                    let base = if failed { error } else { muted };
                    let bright = theme::color(cx, "foreground");
                    motion::shine(id.clone(), shown_title, base, bright)
                } else {
                    div()
                        .min_w_0()
                        .truncate()
                        .child(StyledText::new(shown_title).with_highlights(found))
                        .into_any_element()
                })
                .when_some(activity, |d, activity| {
                    let activity = one_line(&activity);
                    d.child(div().min_w_0().truncate().opacity(0.6).child(activity))
                }),
            expandable.then_some(open),
            cx,
        )
        .group(SharedString::from(format!("work-row:{id}")))
        .when(added + removed > 0, |d| {
            d.child(rows::diff_counts(added, removed, cx))
        })
        .when_some(status_label, |d, label| {
            let color = if pending {
                theme::color(cx, "warningForeground")
            } else if failed {
                error
            } else {
                muted
            };
            d.child(div().flex_none().text_xs().text_color(color).child(label))
        })
        .when(failed, |d| d.child(widgets::icon("x", 14., error)))
        .children(row_time(&id, item.ts, muted))
        .children(rows::log_chevron(expandable.then_some(open), cx))
        .when(expandable, |d| {
            let header_id = header_id.clone();
            d.on_click(cx.listener(move |this, _, _, cx| this.toggle(&header_id, row, cx)))
        });
        let toggle = self.toggler(&item.id, row, cx);
        let header = rows::log_name(header, spoken, expandable.then_some(open), toggle);
        let header = if title_full.is_empty() {
            header
        } else {
            widgets::with_tooltip(header, title_full)
        };
        let line = self.active_in(&id).map(|_| self.matches.line.clone());
        let header = div()
            .child(header)
            // The one file a step is about has the menu its links have.
            .when_some(timeline::file_of(call), |d, file| {
                let (links, path) = (self.links(cx), file.to_owned());
                d.on_mouse_down(MouseButton::Right, move |event, _, cx| {
                    links.file_menu(event.position, &path, cx)
                })
            })
            .when_some(line, |d, line| {
                d.on_prepaint(move |bounds, _, _| line.set(Some(bounds)))
            });
        let body = open.then(|| self.tool_body(row, item, call, nested, window, cx));
        let inline_images = (!open).then(|| self.tool_inline_images(item, call, window, cx)).flatten();
        let children = self.delegations(&item.id, call, cx);
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(inline_images)
            .children(body)
            .children(children)
            .into_any_element()
    }

    /// Shows generated images directly below a collapsed tool call row so users never have to expand it.
    fn tool_inline_images(
        &mut self,
        item: &Item,
        call: &ToolCall,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut previews: Vec<AnyElement> = Vec::new();
        for (index, block) in call.content.iter().enumerate() {
            if let ToolContent::Image { mime_type, data } = block {
                let key = format!("inline:{}:{index}", item.id);
                previews.push(rows::inline_image(&key, mime_type, data, &self.model));
            }
        }
        if previews.is_empty() && call.name.as_deref() == Some("imageGeneration") {
            let links = self.links(cx);
            let view = cx.entity_id();
            for (index, loc) in call.locations.iter().enumerate() {
                let ext = loc
                    .path
                    .rsplit('.')
                    .next()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                    let place = super::picture::Place {
                        view,
                        links: &links,
                        streaming: false,
                        at: (item.ordinal as usize).saturating_mul(16) + index,
                        in_line: false,
                    };
                    let named = super::picture::Named {
                        url: loc.path.clone(),
                        alt: String::new(),
                    };
                    previews.push(super::picture::picture(&place, &named, window, cx));
                }
            }
        }
        if previews.is_empty() {
            return None;
        }
        Some(
            div()
                .ml(dp(32.))
                .mt(dp(4.))
                .mb(dp(4.))
                .flex()
                .flex_wrap()
                .gap(dp(8.))
                .children(previews)
                .into_any_element(),
        )
    }

    /// Whether the call is still shown as running: not once nothing watches its thread and
    /// the turn it belongs to has ended.
    fn running_call(&self, item: &Item, call: &ToolCall, cx: &App) -> bool {
        if call.status != ToolStatus::InProgress {
            return false;
        }
        let Some(thread) = self.thread(self.model.read(cx)) else {
            return false;
        };
        let observed = thread.summary.live || thread.summary.status == ThreadStatus::Running;
        timeline::unobserved_before(thread.timeline().0, observed)
            .is_none_or(|ended| item.ordinal > ended)
    }

    /// A short scroll box that stays at its newest content until the reader scrolls up.
    fn follow_box(
        &mut self,
        id: &str,
        content: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (handle, follow) = self
            .follows
            .entry(id.to_owned())
            .or_insert_with(|| (ScrollHandle::new(), Rc::new(Cell::new(true))))
            .clone();
        if follow.get() {
            handle.scroll_to_bottom();
        }
        let zoom = self.scroll.zoom;
        content.track_scroll(&handle).on_scroll(cx.listener(
            move |_, event: &ScrollEvent, window, cx| {
                // Scrolling up lets go at once, before the box is pinned again.
                if event.delta.pixel_delta(px(20.)).y > px(0.) {
                    follow.set(false);
                }
                let (handle, follow) = (handle.clone(), follow.clone());
                cx.defer_in(window, move |_, _, _| {
                    let left = handle.max_offset().y + handle.offset().y;
                    follow.set(left < px(24. * zoom));
                });
            },
        ))
    }

    fn delegations(
        &mut self,
        item: &str,
        call: &ToolCall,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let exit = exit_code(call);
        let shown = match &self.model.read(cx).store.right_drawer {
            Some(verre_client::store::RightDrawer::Child { thread, .. }) => Some(thread.clone()),
            _ => None,
        };
        call.child_thread_ids
            .iter()
            .map(|child| {
                let failed_mark = (call.status == ToolStatus::Failed)
                    .then(|| self.failed_mark(format!("failed:{item}:{child}"), exit, cx));
                let selected = shown.as_ref() == Some(child);
                let store = &self.model.read(cx).store;
                let thread = store.threads.get(child);
                let agent_id = thread
                    .map(|t| t.agent_id.clone())
                    .unwrap_or_else(|| child.split(':').next().unwrap_or_default().to_owned());
                let agent = store
                    .agents
                    .iter()
                    .find(|a| a.id == agent_id)
                    .map_or_else(|| agent_id.clone(), |a| a.name.clone());
                let title = thread.map(|t| t.label().to_owned()).unwrap_or_default();
                let running = thread.is_some_and(|t| {
                    matches!(
                        t.status,
                        ThreadStatus::Running | ThreadStatus::AwaitingInput
                    )
                }) || call.status == ToolStatus::InProgress;
                let failed = thread.is_some_and(|t| t.status == ThreadStatus::Error);
                let outcome = if let Some(mark) = failed_mark {
                    Some(mark)
                } else if failed {
                    Some(
                        widgets::icon("circle-alert", 14., theme::color(cx, "error"))
                            .into_any_element(),
                    )
                } else if call.status == ToolStatus::Cancelled {
                    Some(
                        widgets::icon("circle-dashed", 14., theme::color(cx, "mutedForeground"))
                            .into_any_element(),
                    )
                } else if running {
                    Some(
                        widgets::spinner()
                            .small()
                            .color(theme::color(cx, "infoForeground"))
                            .into_any_element(),
                    )
                } else if call.status == ToolStatus::Completed {
                    Some(
                        widgets::icon("check", 14., theme::color(cx, "success")).into_any_element(),
                    )
                } else {
                    None
                };
                let id = child.clone();
                let parent = self.thread_id.clone();
                let model = self.model.clone();
                div()
                    .ml(dp(32.))
                    .mt(dp(4.))
                    .child(
                        div()
                            .id(ElementId::Name(format!("delegated:{item}:{child}").into()))
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .px(dp(10.))
                            .py(dp(6.))
                            .rounded(dp(10.))
                            .border_1()
                            .border_color(theme::color(cx, "border"))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::color(cx, "accent")))
                            .when(selected, |d| d.bg(theme::color(cx, "accent")))
                            .child(widgets::agent_icon(&agent_id, 14., cx))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::color(cx, "mutedForeground"))
                                    .child(store.trv("item.delegatedTo", &[("agent", &agent)])),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(one_line(&title)))
                            .children(outcome)
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::color(cx, "mutedForeground"))
                                    .child(format!("{} →", store.tr("item.inspect"))),
                            )
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                let parent = parent.clone();
                                model.update(cx, |model, cx| {
                                    model.act(cx, |store| {
                                        store.open_drawer(verre_client::store::RightDrawer::Child {
                                            thread: id,
                                            from_parent: Some(parent),
                                        })
                                    })
                                });
                            }),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn tool_body(
        &mut self,
        row: usize,
        item: &Item,
        call: &ToolCall,
        nested: Option<Vec<Item>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .ml(dp(32.))
            .mt(dp(4.))
            .mb(dp(8.));
        if timeline::omitted(call) {
            // What is on screen while a newer body is read: the one read before, if it had any.
            let shown = timeline::has_body(call);
            let id = self.thread_id.clone();
            let item_id = item.id.clone();
            let store = &self.model.read(cx).store;
            if let Some(error) = store.tool_body_error(&id, &item_id) {
                let (error, retry) = (error.to_owned(), store.tr("common.retry"));
                let model = self.model.clone();
                body = body
                    .child(
                        div()
                            .text_color(theme::color(cx, "errorForeground"))
                            .child(error),
                    )
                    .child(
                        div().child(
                            Button::new(SharedString::from(format!("retry-body:{item_id}")))
                                .outline()
                                .xsmall()
                                .label(retry)
                                .on_click(move |_, _, cx| {
                                    model.update(cx, |model, cx| {
                                        model.act(cx, |store| store.retry_tool_body(&id, &item_id))
                                    });
                                }),
                        ),
                    );
            } else {
                if !store.loading_tool_body(&id, &item_id) {
                    let model = self.model.clone();
                    cx.defer(move |cx| {
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| store.load_tool_body(&id, &item_id))
                        });
                    });
                }
                if !shown || call.status != ToolStatus::InProgress {
                    body = body.child(widgets::spinner().small());
                }
            }
            if !shown {
                return body.into_any_element();
            }
        }
        if let Some(steps) = &nested
            && !steps.is_empty()
        {
            let mut list = div()
                .id(ElementId::Name(format!("steps:{}", item.id).into()))
                .flex()
                .flex_col()
                .max_h(dp(384.))
                .overflow_y_scroll()
                .rounded(dp(10.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .p(dp(8.));
            let outer = self.selecting.paint.nest.clone();
            self.selecting.paint.nest = outer.clone().or_else(|| Some(item.id.clone()));
            for step in steps {
                list = list.child(self.item(row, step, Look::Nested, window, cx));
            }
            self.selecting.paint.nest = outer;
            body = body.child(self.follow_box(&item.id, list, cx));
        }
        let paint = self.selecting.paint.clone();
        let slot = |part: String| {
            Some(Slot {
                paint: &paint,
                item: &item.id,
                part,
            })
        };
        let hide_content =
            nested.as_ref().is_some_and(|s| !s.is_empty()) && call.status != ToolStatus::Failed;
        if !hide_content {
            let links = self.links(cx);
            let running = self.running_call(item, call, cx);
            for (index, content) in timeline::body(call).iter().enumerate() {
                let key = format!("{}:{index}", item.id);
                body = body.child(match content {
                    ToolContent::Text { text } => {
                        code::text_block(&key, text, slot(format!("c{index}")), cx)
                    }
                    ToolContent::Diff { .. } => {
                        let select = slot(format!("c{index}"));
                        {
                            let mark = |text: &str| self.mark_text(&item.id, text, cx);
                            code::diff_block(&key, content, &links, false, select, &mark, cx)
                        }
                    }
                    ToolContent::Terminal {
                        command,
                        output,
                        exit_code,
                        ..
                    } => code::terminal_block(
                        &key,
                        command.as_deref(),
                        output,
                        *exit_code,
                        running,
                        &self.model,
                        slot(format!("c{index}")),
                        &|command| self.mark_text(&item.id, command, cx),
                        cx,
                    ),
                    ToolContent::Image { .. }
                    | ToolContent::Link { .. }
                    | ToolContent::Unsupported { .. } => self.media(&key, content, cx),
                    ToolContent::Omitted { .. } => div().into_any_element(),
                });
            }
        }
        let raw_key = format!("raw:{}", item.id);
        let show_raw = self.expanded.contains(&raw_key);
        if call.input.is_some() || call.output.is_some() {
            if show_raw {
                let name = call.name.clone().unwrap_or_else(|| "tool".into());
                let store = &self.model.read(cx).store;
                let input_label = format!("{} · {name}", store.tr("item.input"));
                let output_label = store.tr("item.output").to_owned();
                if let Some(input) = &call.input {
                    body = body.child(code::json_block(
                        &format!("{raw_key}:in"),
                        &input_label,
                        input,
                        slot("raw:in".into()),
                        cx,
                    ));
                }
                if let Some(output) = &call.output {
                    body = body.child(code::json_block(
                        &format!("{raw_key}:out"),
                        &output_label,
                        output,
                        slot("raw:out".into()),
                        cx,
                    ));
                }
            } else {
                let name = call
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("{:?}", call.kind).to_lowercase());
                let label = self
                    .model
                    .read(cx)
                    .store
                    .trv("item.raw", &[("name", &name)]);
                body = body.child(
                    div().child(
                        Button::new(SharedString::from(raw_key.clone()))
                            .ghost()
                            .xsmall()
                            .label(label)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle(&raw_key, row, cx)),
                            ),
                    ),
                );
            }
        }
        body.into_any_element()
    }

    fn plan(
        &mut self,
        id: &str,
        entries: &[verre_proto::PlanEntry],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paint = self.selecting.paint.clone();
        let store = &self.model.read(cx).store;
        let done = entries
            .iter()
            .filter(|e| e.status == PlanStatus::Completed)
            .count();
        let title = store.tr("item.plan");
        let progress = store.trv(
            "item.planProgress",
            &[
                ("done", &done.to_string()),
                ("total", &entries.len().to_string()),
            ],
        );
        let muted = theme::color(cx, "mutedForeground");
        let foreground = theme::color(cx, "foreground");
        div()
            .flex()
            .flex_col()
            .gap(dp(4.))
            .px(dp(12.))
            .py(dp(10.))
            .rounded(dp(12.))
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "card").opacity(0.6))
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .mb(dp(2.))
                    .child(widgets::icon("list-todo", 16., muted))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_xs().text_color(muted).child(progress)),
            )
            .children(entries.iter().enumerate().map(|(at, entry)| {
                let (icon, color) = match entry.status {
                    PlanStatus::Completed => ("circle-check", theme::color(cx, "success")),
                    PlanStatus::InProgress => ("circle-dot", theme::color(cx, "info")),
                    PlanStatus::Pending => ("circle-dashed", muted),
                };
                div()
                    .flex()
                    .items_start()
                    .gap(dp(8.))
                    .child(div().pt(dp(4.)).child(widgets::icon(icon, 14., color)))
                    .child(
                        div()
                            .flex_1()
                            .text_color(foreground.opacity(0.8))
                            .when(entry.status == PlanStatus::Completed, |d| {
                                d.line_through().text_color(muted)
                            })
                            .when(entry.status == PlanStatus::InProgress, |d| {
                                d.font_weight(FontWeight::MEDIUM).text_color(foreground)
                            })
                            .child(
                                Slot {
                                    paint: &paint,
                                    item: id,
                                    part: format!("plan:{at}"),
                                }
                                .text(entry.content.clone(), Vec::new()),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn notice(
        &mut self,
        id: &str,
        level: NoticeLevel,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (icon, role) = match level {
            NoticeLevel::Error => ("circle-alert", "errorForeground"),
            NoticeLevel::Warning => ("triangle-alert", "warningForeground"),
            NoticeLevel::Info => ("info", "mutedForeground"),
        };
        let color = theme::color(cx, role);
        let full: SharedString = text.to_owned().into();
        div()
            .id(ElementId::Name(format!("notice:{id}").into()))
            .flex()
            .items_start()
            .gap(dp(8.))
            .min_h(dp(24.))
            .text_sm()
            .text_color(color)
            .child(rows::icon_box(widgets::icon(icon, 16., color)))
            .child(div().min_w_0().flex_1().py(dp(2.)).child(full))
            .into_any_element()
    }

    fn resolved_request(
        &mut self,
        request: &verre_proto::InteractionRequest,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let title = match &request.body {
            RequestBody::Questions { questions } => questions
                .first()
                .map_or_else(|| request.title.clone(), |q| q.text.clone()),
            _ => reveal_hidden(&request.title).into_owned(),
        };
        let (outcome, negative) = match &request.resolution {
            Some(RequestResolution::Cancelled) => (store.tr("request.cancelled").to_owned(), true),
            Some(RequestResolution::TimedOut) => (store.tr("request.timedOut").to_owned(), true),
            Some(RequestResolution::Answered { answers }) => {
                let list = answers
                    .values()
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                (store.trv("request.answered", &[("answers", &list)]), false)
            }
            Some(RequestResolution::Selected { option_id }) => {
                let option = match &request.body {
                    RequestBody::Permission { options } => {
                        options.iter().find(|o| o.id == *option_id)
                    }
                    _ => None,
                };
                let label = option.map_or_else(|| option_id.clone(), |o| o.label.clone());
                let negative = option.is_some_and(|o| {
                    matches!(
                        o.kind,
                        verre_proto::PermissionOptionKind::RejectOnce
                            | verre_proto::PermissionOptionKind::RejectAlways
                    )
                });
                (store.trv("request.chosen", &[("label", &label)]), negative)
            }
            None => (String::new(), false),
        };
        let outcome = if request.auto_allowed
            && matches!(
                request.resolution,
                None | Some(RequestResolution::Selected { .. })
            ) {
            store.tr("request.autoAllowed").to_owned()
        } else {
            outcome
        };
        let muted = theme::color(cx, "mutedForeground");
        div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .h(dp(24.))
            .text_sm()
            .text_color(muted)
            .child(rows::icon_box(widgets::icon("shield", 16., muted)))
            .child(div().min_w_0().truncate().child(one_line(&title)))
            .child(
                div()
                    .flex_none()
                    .when(negative, |d| {
                        d.text_color(theme::color(cx, "errorForeground"))
                    })
                    .child(outcome),
            )
            .into_any_element()
    }

    pub(super) fn fork_button(
        &mut self,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.model.read(cx);
        let capabilities = model.store.history_capabilities(&self.thread_id)?;
        let turn = item.turn_id.clone();
        let at_turn = capabilities.fork.at_turn && timeline::is_native_turn_id(turn.as_deref());
        let whole = capabilities.fork.whole
            && self.timeline.last_turn_end.as_deref() == Some(item.id.as_str());
        if !at_turn && !whole {
            return None;
        }
        let label = model.store.tr(if at_turn {
            "item.forkFromHere"
        } else {
            "thread.fork"
        });
        let thread_id = self.thread_id.clone();
        let entity = self.model.clone();
        let turn = turn.filter(|_| at_turn);
        let forking = model.store.forking.get(&self.thread_id).cloned();
        Some(
            widgets::icon_button_xs(
                SharedString::from(format!("fork:{}", item.id)),
                "git-fork",
                label,
                cx,
            )
            .disabled(forking.is_some())
            .loading(forking.is_some_and(|from| from == turn))
            .on_click(move |_, _, cx| {
                let thread_id = thread_id.clone();
                let turn = turn.clone();
                entity.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        store.fork_thread(&thread_id, turn.as_deref(), None, |_, _| {})
                    })
                });
            })
            .into_any_element(),
        )
    }

    fn outgoing_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let Some(outgoing) = model.store.shown_outgoing(&self.thread_id).cloned() else {
            return div().into_any_element();
        };
        let agent = model
            .store
            .threads
            .get(&self.thread_id)
            .and_then(|t| model.store.agents.iter().find(|a| a.id == t.agent_id))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let status = if model.store.connection != verre_client::store::Status::Open {
            model.store.tr("composer.waitingConnection").to_owned()
        } else if outgoing.starting {
            model.store.trv("composer.starting", &[("agent", &agent)])
        } else {
            model.store.tr("composer.sending").to_owned()
        };
        let hint = outgoing.slow(now_ms()).then(|| {
            model
                .store
                .trv("composer.startingSlow", &[("agent", &agent)])
        });
        let cancel = model.store.tr("common.cancel");
        let pictures = rows::sent_pictures(&model.store, &outgoing.draft.attachments);
        let connected = model.store.connection == verre_client::store::Status::Open;
        rows::outgoing(
            &outgoing,
            pictures,
            status,
            hint,
            (connected && outgoing.stage != Stage::Delivered).then(|| {
                let entity = self.model.clone();
                let id = self.thread_id.clone();
                Button::new("cancel-send")
                    .ghost()
                    .xsmall()
                    .label(cancel)
                    .on_click(move |_, _, cx| {
                        let id = id.clone();
                        entity.update(cx, |model, cx| {
                            model.act(cx, |store| store.cancel_send(&id))
                        });
                    })
            }),
            cx,
        )
    }

    fn working_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let Some(working) = self
            .thread(model)
            .and_then(|thread| timeline::working(&thread.items))
        else {
            return div().into_any_element();
        };
        let now = now_ms();
        let remote = model.store.app.as_ref().is_some_and(|a| a.remote_client);
        let key = format!("{}:{}", self.thread_id, working.turn_key);
        let since = *self
            .working_since
            .entry(key)
            .or_insert_with(|| match working.seed {
                Some(seed) if !remote && (now - seed).abs() < 3_600_000 => now.min(seed),
                _ => now,
            });
        let label = model.store.trv(
            "item.working",
            &[(
                "duration",
                &duration((now - since).max(0) as u64, |key, vars| {
                    model.store.trv(key, vars)
                }),
            )],
        );
        let muted = theme::color(cx, "mutedForeground");
        div()
            .pt(dp(8.))
            .flex()
            .items_center()
            .gap(dp(8.))
            .h(dp(32.))
            .text_sm()
            .text_color(muted)
            .child(rows::icon_box(widgets::spinner().small().color(muted)))
            .child(motion::shine(
                "working".into(),
                label,
                muted,
                theme::color(cx, "foreground"),
            ))
            .into_any_element()
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.model.read(cx);
        let thread = self.thread(model);
        if thread.is_some() && !self.entries.is_empty() {
            return None;
        }
        let muted = theme::color(cx, "mutedForeground");
        let center = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(muted);
        Some(match thread {
            None => center.child(widgets::spinner()).into_any_element(),
            Some(thread) if thread.summary.status == ThreadStatus::Running => {
                center.child(widgets::spinner()).into_any_element()
            }
            Some(thread) if is_catalog_stub(&thread.summary) => {
                let remote =
                    thread.summary.origin.as_deref() == Some("Codex desktop catalog (remote)");
                let key = if remote {
                    "thread.emptyCatalogRemote"
                } else {
                    "thread.emptyCatalogCloud"
                };
                center
                    .flex_col()
                    .gap(dp(8.))
                    .px(dp(24.))
                    .text_center()
                    .child(div().max_w(dp(448.)).child(model.store.tr(key)))
                    .when_some(thread.summary.preview.clone(), |d, preview| {
                        d.child(
                            div()
                                .max_w(dp(448.))
                                .font_family(rows::mono(cx))
                                .text_xs()
                                .text_color(muted.opacity(0.8))
                                .child(preview),
                        )
                    })
                    .into_any_element()
            }
            Some(_) => center
                .child(model.store.tr("thread.empty"))
                .into_any_element(),
        })
    }
}

impl Render for TimelineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A frame can be drawn before the model's observers run; its rows must match the items.
        self.refresh(cx);
        self.refresh_edits(cx);
        if std::mem::take(&mut self.refollow) {
            // The closed fold's rows are measured once this frame is drawn.
            cx.on_next_frame(window, |this, _, cx| {
                if !this.detached() && this.at_bottom() {
                    this.follow();
                    cx.notify();
                }
            });
        }
        self.place_selection(cx);
        let rail = self.turn_rail(window, cx);
        // Placed by the texts of the last frame, which the rows then replace.
        let quote_bar = self.quote_bar(window, cx);
        self.forget_runs();
        let watch = self.watch_layout(cx);
        self.scroll.zoom = window.rem_size() / px(16.);
        let away = !self.at_bottom();
        let empty = self.empty_state(cx);
        let latest = self.model.read(cx).store.tr("thread.jumpLatest");
        div()
            .relative()
            .size_full()
            .track_focus(&self.scroll.focus)
            .on_key_down(cx.listener(Self::scroll_key_down))
            // Ahead of the views inside, which would copy a selection of their own.
            .capture_action(
                cx.listener(|this, _: &gpui_kit::base::input::Copy, window, cx| {
                    let typing = window
                        .context_stack()
                        .iter()
                        .any(|context| context.contains("Input"));
                    if !typing && this.copy_selection(window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.)).y;
                if delta != px(0.) && this.scroll.upward.replace(delta > px(0.)) != (delta > px(0.))
                {
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::select_press))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                let view = cx.weak_entity();
                cx.set_global(Touched(Some(view)));
                this.mouse_pressed();
                // Any press ends autoscroll; a middle press elsewhere starts it again.
                this.stop_autoscroll(cx);
                this.press_outside_bar(event.position, cx)
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if !window.default_prevented() {
                        this.start_autoscroll(event.position, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.selection_menu(event.position, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                if let Some(auto) = &mut this.scroll.autoscroll {
                    auto.pointer = event.position;
                }
            }))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.press_outside_bar(event.position, cx);
                // Typing elsewhere drops the selection, as focusing a field does in a browser.
                cx.on_next_frame(window, |this, window, cx| {
                    let typing = window
                        .context_stack()
                        .iter()
                        .any(|context| context.contains("Input"));
                    if typing {
                        this.clear_selection(cx);
                    }
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.selection_released(event.position, window, cx);
                    this.mouse_released(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.selection_released(event.position, window, cx);
                    this.mouse_released(cx);
                }),
            )
            .child(list(self.list.clone(), cx.processor(Self::render_row)).size_full())
            .child(watch)
            .child(self.drag_watch(cx))
            .child(Scrollbar::vertical(&self.list))
            .children(empty)
            .children(rail)
            .children(quote_bar)
            .children(self.scroll.autoscroll.as_ref().map(|auto| {
                let at = auto.origin - self.list.viewport_bounds().origin;
                div()
                    .absolute()
                    .left(at.x - px(5.))
                    .top(at.y - px(5.))
                    .size(px(10.))
                    .rounded_full()
                    .border_2()
                    .border_color(theme::color(cx, "mutedForeground"))
            }))
            .children(self.matches.bar.as_ref().map(|(bar, _)| {
                div()
                    .absolute()
                    .top(dp(8.))
                    .left(dp(12.))
                    .right(dp(20.))
                    .flex()
                    .justify_end()
                    .child(bar.clone())
            }))
            .when((away || self.detached) && !self.entries.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(dp(12.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            Button::new("jump-latest")
                                .outline()
                                .small()
                                .rounded(gpui_kit::component::button::ButtonRounded::Size(px(999.)))
                                .icon(widgets::lucide("arrow-down"))
                                .label(latest)
                                // Opaque: GPUI cannot blur what is behind it.
                                .bg(theme::color(cx, "background"))
                                .border_color(theme::color(cx, "border").opacity(0.6))
                                .text_size(dp(12.))
                                .shadow_sm()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let id = this.thread_id.clone();
                                    this.model.update(cx, |model, cx| {
                                        model.act(cx, |store| store.follow_latest(&id))
                                    });
                                    this.follow();
                                    cx.notify();
                                })),
                        ),
                )
            })
    }
}
