//! Copying or saving a whole conversation, paging back through all of it first.

use std::collections::HashSet;

use gpui_kit::*;
use verre_client::export;
use verre_proto::{Item, ThreadSummary, rpc::ThreadItemsResult};

use crate::model::Model;

struct Source {
    summary: ThreadSummary,
    agent: String,
    items: Vec<Item>,
    has_more: bool,
    open: bool,
}

fn source(model: &Entity<Model>, id: &str, cx: &App) -> Option<Source> {
    let store = &model.read(cx).store;
    let open = store.open.get(id);
    let summary = store
        .threads
        .get(id)
        .or_else(|| open.map(|o| &o.summary))?
        .clone();
    let agent = store
        .agents
        .iter()
        .find(|a| a.id == summary.agent_id)
        .map_or_else(|| summary.agent_id.clone(), |a| a.name.clone());
    Some(Source {
        summary,
        agent,
        items: open.map(|o| o.items.clone()).unwrap_or_default(),
        has_more: open.is_none_or(|o| o.has_more),
        open: open.is_some(),
    })
}

/// Reads every older page, failing rather than truncating silently.
async fn all_items(
    model: &Entity<Model>,
    mut source: Source,
    cx: &mut AsyncApp,
) -> Result<Source, String> {
    let mut seen: HashSet<String> = source.items.iter().map(|i| i.id.clone()).collect();
    let mut before = if source.open {
        source.items.first().map(|i| i.ordinal)
    } else {
        Some(u64::MAX >> 11)
    };
    let id = source.summary.id.clone();
    while source.has_more {
        let Some(at) = before else {
            return Err("Incomplete thread history".into());
        };
        let receiver = model.update(cx, |model, cx| {
            model.ask::<ThreadItemsResult>(
                cx,
                "threads.items",
                serde_json::json!({"threadId": id, "before": at, "limit": 500, "collapsed": true}),
            )
        });
        let page = receiver
            .await
            .map_err(|_| "Connection lost".to_owned())?
            .map_err(|e| e.message)?;
        let oldest = page.items.first().map(|i| i.ordinal);
        if oldest.is_none() && !source.open && !page.has_more {
            break;
        }
        match oldest {
            Some(oldest) if oldest < at => before = Some(oldest),
            _ => return Err("Thread history changed during export".into()),
        }
        source
            .items
            .extend(page.items.into_iter().filter(|i| seen.insert(i.id.clone())));
        source.has_more = page.has_more;
    }
    source.items.sort_by_key(|i| i.ordinal);
    Ok(source)
}

fn report(model: &Entity<Model>, message: Result<&'static str, String>, cx: &mut AsyncApp) {
    model.update(cx, |model, cx| {
        model.act(cx, |store| match message {
            Ok(key) => {
                let text = store.tr(key);
                store.toast_success(text);
            }
            Err(error) => store.toast_error(error),
        })
    });
}

pub fn copy_markdown(model: Entity<Model>, id: &str, cx: &mut App) {
    let Some(source) = source(&model, id, cx) else {
        return;
    };
    cx.spawn(async move |cx| match all_items(&model, source, cx).await {
        Ok(source) => {
            if !export::has_conversation(&source.items) {
                model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        let text = store.tr("thread.empty").to_owned();
                        store.toast_info(text);
                    })
                });
                return;
            }
            let text = export::markdown(&source.summary, &source.items, &source.agent);
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
            report(&model, Ok("common.copied"), cx);
        }
        Err(error) => report(&model, Err(error), cx),
    })
    .detach();
}

pub fn save_markdown(model: Entity<Model>, id: &str, _: &mut Window, cx: &mut App) {
    let Some(source) = source(&model, id, cx) else {
        return;
    };
    let name = export::file_name(source.summary.label());
    let folder = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join("Downloads");
    let receiver = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        match all_items(&model, source, cx).await {
            Ok(source) => {
                let text = export::markdown(&source.summary, &source.items, &source.agent);
                match std::fs::write(&path, text) {
                    Ok(()) => report(&model, Ok("download.saved"), cx),
                    Err(error) => report(&model, Err(error.to_string()), cx),
                }
            }
            Err(error) => report(&model, Err(error), cx),
        }
    })
    .detach();
}
