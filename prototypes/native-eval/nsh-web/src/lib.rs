//! The NSH prototype's transcript as a web app, to judge phone suitability:
//! `nsh package --target web`.

use std::rc::Rc;

use eval_common::data::{self, Role};
use nsh_base::text_view;
use nsh_core::{element::input, prelude::*};

#[native_module("eval/web")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    let rows = Rc::new(data::thread());
    let count = rows.len();
    let list = list(move || count, move |at: Position| row(rows.clone(), at))
        .key_at(|i| i)
        .estimated_item_size(px(300.0))
        .alignment(ListAlignment::Bottom)
        .follow_end(px(40.0))
        .flex_1();
    view()
        .size_full()
        .flex_col()
        .bg(rgb(0xffffff))
        .child(view().selectable(true).flex_1().child(list))
        .child(
            view()
                .p(px(8.0))
                .border_t_1()
                .border_color(rgb(0xe5e7eb))
                .child(input().multiline(true).placeholder("Message Assistant…")),
        )
}

fn row(rows: Rc<Vec<data::Message>>, at: Position) -> impl IntoElement + use<> {
    let ix = computed(move || at.index());
    let (labels, texts) = (rows.clone(), rows.clone());
    view()
        .px(px(16.0))
        .py(px(8.0))
        .gap_1()
        .child(
            text(move || labels[ix.get()].role.label())
                .select_none()
                .text_size(px(12.0))
                .text_color(rgb(0x6b7280)),
        )
        .child(
            view()
                .bg(move || {
                    if rows[ix.get()].role == Role::User {
                        rgb(0xf3f4f6)
                    } else {
                        rgb(0xffffff)
                    }
                })
                .child(
                    text_view()
                        .markdown(move || {
                            Some(SharedString::from(texts[ix.get()].markdown.clone()))
                        })
                        .selectable(true)
                        .text_size(px(16.0))
                        .line_height(px(26.0)),
                ),
        )
}
