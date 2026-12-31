//! A second thread, or the New thread page, beside the page the route names. The route's pane is
//! the one in use: it is what the shortcuts, the drawer, the find bar and the sidebar are about. Switching to the other pane
//! trades their places in here while both stay where they are on screen.

use super::{Route, Store};

#[derive(Default)]
pub(super) struct Panes {
    /// The thread or New thread page in the pane that is not in use.
    beside: Option<Route>,
    /// The pane in use is the one on the right.
    right: bool,
    /// The window has room for both. Without it only the pane in use shows.
    fits: bool,
}

/// Where a pane is, while two are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane {
    pub right: bool,
    pub in_use: bool,
}

/// Only threads and the New thread page share the window; the rest takes all of it.
fn shares(route: &Route) -> bool {
    matches!(route, Route::Thread(_) | Route::New { .. })
}

impl Store {
    /// What the pane not in use holds, also while there is no room for it.
    pub fn beside_route(&self) -> Option<&Route> {
        self.panes.beside.as_ref()
    }

    /// The thread of the pane not in use, also while there is no room for it.
    pub fn beside(&self) -> Option<&str> {
        self.beside_route().and_then(Route::thread)
    }

    /// The New thread page, in either pane.
    pub fn composing(&self) -> Option<&Route> {
        std::iter::once(&self.route)
            .chain(self.beside_route())
            .find(|route| matches!(route, Route::New { .. }))
    }

    /// Whether two panes are on screen.
    pub fn split(&self) -> bool {
        self.panes.beside.is_some() && self.panes.fits && shares(&self.route)
    }

    /// The pane in use, when it shares the page.
    pub fn pane_in_use(&self) -> Option<Pane> {
        self.split().then_some(Pane {
            right: self.panes.right,
            in_use: true,
        })
    }

    /// The pane a thread is in, when it shares the page.
    pub fn pane_of(&self, thread_id: &str) -> Option<Pane> {
        self.pane_showing(|route| route.thread() == Some(thread_id))
    }

    /// The pane the New thread page is in, when it shares the window.
    pub fn pane_of_new(&self) -> Option<Pane> {
        self.pane_showing(|route| matches!(route, Route::New { .. }))
    }

    fn pane_showing(&self, shown: impl Fn(&Route) -> bool) -> Option<Pane> {
        let pane = self.pane_in_use()?;
        if shown(&self.route) {
            return Some(pane);
        }
        self.beside_route().is_some_and(shown).then_some(Pane {
            right: !pane.right,
            in_use: false,
        })
    }

    /// Whether either pane shows the thread.
    pub fn on_screen(&self, thread_id: &str) -> bool {
        self.route.thread() == Some(thread_id) || (self.split() && self.beside() == Some(thread_id))
    }

    pub(super) fn threads_on_screen(&self) -> Vec<String> {
        let beside = self.beside().filter(|_| self.split());
        let shown = self.route.thread().into_iter().chain(beside);
        shown.map(str::to_owned).collect()
    }

    /// Whether a thread can be shown next to what is open.
    pub fn can_open_beside(&self, thread_id: &str) -> bool {
        shares(&self.route) && !self.on_screen(thread_id)
    }

    /// Shows a thread to the right of the one that is open, in place of what was there.
    pub fn open_beside(&mut self, thread_id: &str) {
        if self.route.thread() == Some(thread_id) {
            return;
        }
        let shared = shares(&self.route);
        if shared && self.beside() != Some(thread_id) {
            if !self.panes.right || self.panes.beside.is_none() {
                self.panes.beside = Some(self.route.clone());
            }
            self.panes.right = true;
        }
        self.navigate(Route::Thread(thread_id.to_owned()), false);
        if shared && !self.panes.fits {
            self.toast_info(self.tr("native.besideNarrow").to_owned());
        }
    }

    /// Hands over to the other pane. It is not a step to go back to.
    pub fn use_other_pane(&mut self) {
        if let Some(beside) = self.panes.beside.clone().filter(|_| self.split()) {
            self.navigate(beside, true);
        }
    }

    /// Closes one of the two panes; the other takes the page. It goes by the side, as the press on
    /// its button may just have made it the one in use.
    pub fn close_pane(&mut self, right: bool) {
        if right == self.panes.right {
            self.use_other_pane();
        }
        self.panes.beside = None;
        self.touch_lists();
    }

    pub fn panes_fit(&self) -> bool {
        self.panes.fits
    }

    pub fn set_panes_fit(&mut self, fits: bool) {
        if self.panes.fits == fits {
            return;
        }
        self.panes.fits = fits;
        if self.panes.beside.is_some() {
            if self.visible && self.focused {
                self.seen();
            }
            self.touch_lists();
        }
    }

    /// Trades the panes' places when `route`, about to become the route, is in the other one.
    pub(super) fn settle_panes(&mut self, route: &Route) {
        let there = match (route, self.beside_route()) {
            (Route::Thread(id), Some(Route::Thread(beside))) => id == beside,
            (Route::New { .. }, Some(Route::New { .. })) => true,
            _ => false,
        };
        if there {
            self.panes.beside = shares(&self.route).then(|| self.route.clone());
            self.panes.right = !self.panes.right;
        }
    }

    /// With nothing left to show in the pane in use, the other one takes the page.
    pub(super) fn take_beside(&mut self) -> Option<Route> {
        self.panes.beside.take()
    }

    /// Puts the thread a first message started where that message was written.
    pub(super) fn started_beside(
        &mut self,
        thread_id: &str,
        wrote: impl Fn(&Route) -> bool,
    ) -> bool {
        let there = self.beside_route().is_some_and(wrote);
        if there {
            self.panes.beside = Some(Route::Thread(thread_id.to_owned()));
        }
        there
    }

    /// Drops the other pane when its thread is gone.
    pub(super) fn forget_beside(&mut self, thread_id: &str) {
        if self.beside() == Some(thread_id) {
            self.panes.beside = None;
        }
    }
}
