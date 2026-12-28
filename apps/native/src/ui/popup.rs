//! A menu opened at a point, for targets drawn inside text that no element stands for. The
//! shell shows one at a time above everything.

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;

use crate::model::MenuBuilder;

pub struct Popup {
    at: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _dismiss: Subscription,
}

impl Popup {
    /// `closed` drops the popup; focus goes back to where it was unless a command moved it.
    pub fn open<T: 'static>(
        at: Point<Pixels>,
        build: MenuBuilder,
        window: &mut Window,
        cx: &mut Context<T>,
        closed: impl Fn(&mut T) + 'static,
    ) -> Self {
        let previous = window.focused(cx);
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| build(menu, window, cx));
        menu.focus_handle(cx).focus(window, cx);
        let dismiss = cx.subscribe_in(
            &menu,
            window,
            move |this, menu, _: &DismissEvent, window, cx| {
                if let Some(previous) = &previous
                    && menu.focus_handle(cx).contains_focused(window, cx)
                {
                    previous.focus(window, cx);
                }
                closed(this);
                cx.notify();
            },
        );
        Self {
            at,
            menu,
            _dismiss: dismiss,
        }
    }

    pub fn element(&self) -> AnyElement {
        deferred(
            anchored()
                .position(self.at)
                .snap_to_window_with_margin(px(8.))
                .child(div().occlude().child(self.menu.clone())),
        )
        .with_priority(5)
        .into_any_element()
    }
}
