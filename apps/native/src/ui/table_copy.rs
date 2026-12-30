//! The copy menu under a Markdown table: Markdown, CSV or a rich table
//! (`MarkdownTable` in `apps/web/src/components/chat/Markdown.tsx`).

use std::time::Duration;

use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::{Scrollbar, ScrollbarMode},
    text::TableData,
};
use gpui_kit::*;
use verre_client::markdown::{Align, Table};

use super::widgets::{self, dp};
use crate::{desktop, model::Model};

/// The kit hands over plain cell text and the table's source, whose second line aligns.
fn table(data: &TableData) -> Table {
    let align = data
        .markdown
        .lines()
        .nth(1)
        .unwrap_or_default()
        .trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                (true, false) => Align::Left,
                (false, false) => Align::None,
            }
        })
        .collect();
    let mut rows = vec![data.headers.clone()];
    rows.extend(data.rows.iter().cloned());
    Table { rows, align }
}

#[derive(Clone, Copy)]
enum Format {
    Markdown,
    Csv,
    Rich,
}

fn copy(table: &Table, format: Format, window: &mut Window, cx: &mut App) {
    let text = match format {
        Format::Markdown => table.markdown(),
        Format::Csv => table.csv(),
        Format::Rich => {
            let html = table.html();
            if desktop::clipboard::write_html(window, &html, &table.markdown()) {
                return;
            }
            // Without a rich clipboard the HTML goes as text, as in the web app.
            html
        }
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

/// The scroll position the kit keeps for a table that scrolls sideways. This runs where the kit
/// draws the table, so the same key finds the same state.
fn table_scroll(data: &TableData, window: &mut Window, cx: &mut App) -> Option<ScrollHandle> {
    let start = data.span.as_ref()?.start;
    let state = window.use_keyed_state(("table-scroll", start), cx, |_, _| ScrollHandle::default());
    Some(state.read(cx).clone())
}

/// The row under one table: the scrollbar of a table wider than the chat, which a plain mouse
/// wheel cannot move, and the copy button.
pub fn menu(data: &TableData, model: &Entity<Model>, window: &mut Window, cx: &mut App) -> Div {
    let scroll = table_scroll(data, window, cx);
    let copied = window.use_keyed_state("table-copied", cx, |_, _| false);
    let done = *copied.read(cx);
    let store = &model.read(cx).store;
    let labels = [
        (Format::Markdown, store.tr("table.copyMarkdown")),
        (Format::Csv, store.tr("table.copyCsv")),
        (Format::Rich, store.tr("table.copyRich")),
    ];
    let tooltip = store.tr(if done { "common.copied" } else { "table.copy" });
    let table = table(data);
    let button = Button::new("table-copy")
        .on_click(|_, _, _| {})
        .ghost()
        .xsmall()
        .icon(widgets::lucide(if done { "check" } else { "copy" }))
        .tooltip(tooltip)
        .dropdown_menu(move |mut menu, _, _| {
            for (format, label) in labels {
                let (table, copied) = (table.clone(), copied.clone());
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    copy(&table, format, window, cx);
                    copied.update(cx, |done, cx| {
                        *done = true;
                        cx.notify();
                    });
                    let copied = copied.downgrade();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(1200))
                            .await;
                        let _ = copied.update(cx, |done, cx| {
                            *done = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }));
            }
            menu
        });
    div()
        .flex()
        .items_start()
        .gap(dp(8.))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(dp(16.))
                .children(scroll.map(|scroll| {
                    Scrollbar::horizontal(&scroll)
                        .id("table-scrollbar")
                        .mode(ScrollbarMode::Always)
                })),
        )
        .child(div().opacity(0.6).hover(|s| s.opacity(1.)).child(button))
}
