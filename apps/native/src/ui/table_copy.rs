//! The copy menu under a Markdown table: Markdown, CSV or a rich table
//! (`MarkdownTable` in `apps/web/src/components/chat/Markdown.tsx`).

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::{Scrollbar, ScrollbarMode},
    text::{TableData, TextViewState},
};
use gpui_kit::*;
use verre_client::tables::Table;

use super::widgets::{self, dp};
use crate::{desktop, model::Model};

#[derive(Clone, Copy)]
enum Format {
    Markdown,
    Csv,
    Rich,
}

fn copy(table: &Table, format: Format, window: &mut Window, cx: &mut App) {
    let text = match format {
        Format::Markdown => table.markdown().to_owned(),
        Format::Csv => table.csv(),
        Format::Rich => {
            let html = table.html();
            if desktop::clipboard::write_html(window, &html, table.markdown()) {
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
pub fn menu(
    data: &TableData,
    written: &Arc<str>,
    shown: &Entity<TextViewState>,
    model: &Entity<Model>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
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
    let start = data.span.as_ref().map(|span| span.start);
    let (written, shown, drawn) = (written.clone(), shown.clone(), data.markdown.clone());
    let table = Rc::new(move |cx: &App| {
        let text = shown.read(cx).rendered_text();
        start
            .and_then(|start| Table::at(&written, text.source(), start))
            .or_else(|| Table::first(&drawn))
    });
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
                    let Some(table) = table(cx) else {
                        return;
                    };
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
