//! Embedded native WebView2 browser panel for the right drawer (Windows).

use std::time::Duration;

use gpui_kit::component::{
    Sizable as _,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::widgets::{self, dp};
use crate::theme;

#[cfg(windows)]
mod imp {
    use std::sync::{Arc, Mutex};

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    };
    use webview2_com::{
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, SourceChangedEventHandler, take_pwstr,
    };
    use windows::Win32::Foundation::{HWND, RECT};
    use windows_core::{HSTRING, PCWSTR, PWSTR};

    pub(super) struct WebViewState {
        pub(super) controller: Option<ICoreWebView2Controller>,
        pub(super) webview: Option<ICoreWebView2>,
        pub(super) pending_url: String,
        pub(super) current_url: String,
        pub(super) last_bounds: Option<RECT>,
        pub(super) closed: bool,
        pub(super) error: Option<String>,
    }

    pub(super) type SharedState = Arc<Mutex<WebViewState>>;

    pub(super) fn new_state(url: String) -> SharedState {
        Arc::new(Mutex::new(WebViewState {
            controller: None,
            webview: None,
            pending_url: url.clone(),
            current_url: url,
            last_bounds: None,
            closed: false,
            error: None,
        }))
    }

    pub(super) fn init_webview(hwnd_raw: isize, state: SharedState) {
        let user_data_dir = verre_core::home::Home::default_root()
            .map(|root| root.join("webview-browser"))
            .unwrap_or_else(|| std::env::temp_dir().join("verre-webview-browser"));
        let _ = std::fs::create_dir_all(&user_data_dir);
        let user_data_h = HSTRING::from(user_data_dir.as_os_str());

        let env_state = Arc::clone(&state);
        let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                if let Err(err) = result {
                    if let Ok(mut s) = env_state.lock() {
                        s.error = Some(format!("WebView2 environment error: {err}"));
                    }
                    return Ok(());
                }
                let Some(environment) = environment else {
                    if let Ok(mut s) = env_state.lock() {
                        s.error = Some("WebView2 runtime not available".into());
                    }
                    return Ok(());
                };
                if env_state.lock().map(|s| s.closed).unwrap_or(true) {
                    return Ok(());
                }

                let ctrl_state = Arc::clone(&env_state);
                let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |result, controller| {
                        if let Err(err) = result {
                            if let Ok(mut s) = ctrl_state.lock() {
                                s.error = Some(format!("WebView2 controller error: {err}"));
                            }
                            return Ok(());
                        }
                        let Some(controller) = controller else {
                            if let Ok(mut s) = ctrl_state.lock() {
                                s.error = Some("WebView2 controller creation failed".into());
                            }
                            return Ok(());
                        };

                        let closed = ctrl_state.lock().map(|s| s.closed).unwrap_or(true);
                        if closed {
                            unsafe {
                                let _ = controller.SetIsVisible(false);
                                let _ = controller.Close();
                            }
                            return Ok(());
                        }

                        let webview = match unsafe { controller.CoreWebView2() } {
                            Ok(wv) => wv,
                            Err(err) => {
                                if let Ok(mut s) = ctrl_state.lock() {
                                    s.error = Some(format!("CoreWebView2 error: {err}"));
                                }
                                unsafe {
                                    let _ = controller.Close();
                                }
                                return Ok(());
                            }
                        };

                        let url_state = Arc::clone(&ctrl_state);
                        let source_handler = SourceChangedEventHandler::create(Box::new(
                            move |sender, _| {
                                if let Some(wv) = sender {
                                    let mut uri = PWSTR::null();
                                    if unsafe { wv.Source(&mut uri) }.is_ok() {
                                        let next = take_pwstr(uri);
                                        if !next.is_empty()
                                            && let Ok(mut s) = url_state.lock()
                                        {
                                            s.current_url = next;
                                        }
                                    }
                                }
                                Ok(())
                            },
                        ));
                        let mut token = 0i64;
                        unsafe {
                            let _ = webview.add_SourceChanged(&source_handler, &mut token);
                        }

                        let (bounds, url) = {
                            let Ok(mut s) = ctrl_state.lock() else {
                                return Ok(());
                            };
                            if s.closed {
                                drop(s);
                                unsafe {
                                    let _ = controller.SetIsVisible(false);
                                    let _ = controller.Close();
                                }
                                return Ok(());
                            }
                            let b = s.last_bounds;
                            let u = s.pending_url.clone();
                            s.controller = Some(controller.clone());
                            s.webview = Some(webview.clone());
                            (b, u)
                        };

                        unsafe {
                            if let Some(rect) = bounds {
                                let _ = controller.SetBounds(rect);
                                let visible = rect.right > rect.left && rect.bottom > rect.top;
                                let _ = controller.SetIsVisible(visible);
                            } else {
                                let _ = controller.SetIsVisible(true);
                            }
                            let url_h = HSTRING::from(url.as_str());
                            let _ = webview.Navigate(&url_h);
                        }
                        Ok(())
                    },
                ));

                unsafe {
                    if let Err(err) = environment
                        .CreateCoreWebView2Controller(HWND(hwnd_raw as *mut std::ffi::c_void), &ctrl_handler)
                        && let Ok(mut s) = env_state.lock()
                    {
                        s.error = Some(format!("CreateCoreWebView2Controller failed: {err}"));
                    }
                }
                Ok(())
            },
        ));

        unsafe {
            if let Err(err) = CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &user_data_h,
                None,
                &env_handler,
            ) && let Ok(mut s) = state.lock()
            {
                s.error = Some(format!("CreateCoreWebView2EnvironmentWithOptions failed: {err}"));
            }
        }
    }

    pub(super) fn set_bounds(state: &SharedState, left: i32, top: i32, right: i32, bottom: i32) {
        let rect = RECT {
            left,
            top,
            right,
            bottom,
        };
        let Ok(mut s) = state.lock() else {
            return;
        };
        if s.closed || s.last_bounds == Some(rect) {
            return;
        }
        s.last_bounds = Some(rect);
        if let Some(ctrl) = s.controller.clone() {
            drop(s);
            unsafe {
                let visible = rect.right > rect.left && rect.bottom > rect.top;
                let _ = ctrl.SetBounds(rect);
                let _ = ctrl.SetIsVisible(visible);
            }
        }
    }

    pub(super) fn navigate(state: &SharedState, url: &str) {
        let Ok(mut s) = state.lock() else {
            return;
        };
        s.pending_url = url.to_owned();
        s.current_url = url.to_owned();
        if let Some(wv) = s.webview.clone() {
            drop(s);
            let url_h = HSTRING::from(url);
            unsafe {
                let _ = wv.Navigate(&url_h);
            }
        }
    }

    pub(super) fn go_back(state: &SharedState) {
        let wv = state.lock().ok().and_then(|s| s.webview.clone());
        if let Some(wv) = wv {
            unsafe {
                let _ = wv.GoBack();
            }
        }
    }

    pub(super) fn go_forward(state: &SharedState) {
        let wv = state.lock().ok().and_then(|s| s.webview.clone());
        if let Some(wv) = wv {
            unsafe {
                let _ = wv.GoForward();
            }
        }
    }

    pub(super) fn reload(state: &SharedState) {
        let wv = state.lock().ok().and_then(|s| s.webview.clone());
        if let Some(wv) = wv {
            unsafe {
                let _ = wv.Reload();
            }
        }
    }

    pub(super) fn close(state: &SharedState) {
        let ctrl = {
            let Ok(mut s) = state.lock() else {
                return;
            };
            s.closed = true;
            s.webview = None;
            s.controller.take()
        };
        if let Some(ctrl) = ctrl {
            unsafe {
                let _ = ctrl.SetIsVisible(false);
                let _ = ctrl.Close();
            }
        }
    }
}

fn normalize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "https://google.com".into();
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
        || trimmed.starts_with("about:")
    {
        return trimmed.to_owned();
    }
    if trimmed.contains(' ') || !trimmed.contains('.') {
        let query = trimmed.replace(' ', "+");
        return format!("https://www.google.com/search?q={query}");
    }
    format!("https://{trimmed}")
}

pub(super) struct BrowserView {
    input: Entity<InputState>,
    shown_url: String,
    error: Option<String>,
    #[cfg(windows)]
    state: imp::SharedState,
    _sub: Subscription,
    _poll: Task<()>,
}

impl BrowserView {
    pub(super) fn new(url: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = normalize_url(&url);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://...")
                .default_value(initial.clone())
        });
        let sub = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let raw = input.read(cx).value().to_string();
                let next = normalize_url(&raw);
                this.navigate(next, window, cx);
            }
        });

        #[cfg(windows)]
        let state = {
            let state = imp::new_state(initial.clone());
            if let Some(native) = crate::desktop::window::native(window) {
                imp::init_webview(native.hwnd() as isize, std::sync::Arc::clone(&state));
            } else if let Ok(mut s) = state.lock() {
                s.error = Some("Could not access native window handle".into());
            }
            state
        };

        #[cfg(windows)]
        let poll = {
            let poll_state = std::sync::Arc::clone(&state);
            cx.spawn_in(window, async move |entity, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let snapshot = poll_state
                        .lock()
                        .ok()
                        .map(|s| (s.current_url.clone(), s.error.clone()));
                    let Some((url, err)) = snapshot else {
                        break;
                    };
                    let keep = entity.update_in(cx, |this, window, cx| {
                        let mut changed = false;
                        if this.error != err {
                            this.error = err;
                            changed = true;
                        }
                        if this.shown_url != url {
                            this.shown_url = url.clone();
                            let focused = this.input.read(cx).focus_handle(cx).is_focused(window);
                            if !focused {
                                this.input
                                    .update(cx, |state, cx| state.set_value(url, window, cx));
                            }
                            changed = true;
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                    if keep.is_err() {
                        break;
                    }
                }
            })
        };

        #[cfg(not(windows))]
        let poll = cx.spawn(async move |_, _| {});

        Self {
            input,
            shown_url: initial,
            error: None,
            #[cfg(windows)]
            state,
            _sub: sub,
            _poll: poll,
        }
    }

    pub(super) fn url(&self) -> &str {
        &self.shown_url
    }

    pub(super) fn navigate(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let next = normalize_url(&url);
        self.shown_url = next.clone();
        self.input
            .update(cx, |state, cx| state.set_value(next.clone(), window, cx));
        #[cfg(windows)]
        imp::navigate(&self.state, &next);
        cx.notify();
    }

    pub(super) fn go_back(&self) {
        #[cfg(windows)]
        imp::go_back(&self.state);
    }

    pub(super) fn go_forward(&self) {
        #[cfg(windows)]
        imp::go_forward(&self.state);
    }

    pub(super) fn reload(&self) {
        #[cfg(windows)]
        imp::reload(&self.state);
    }
}

impl Drop for BrowserView {
    fn drop(&mut self) {
        #[cfg(windows)]
        imp::close(&self.state);
    }
}

impl Render for BrowserView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = theme::color(cx, "border");
        let bg = theme::color(cx, "background");
        let muted = theme::color(cx, "mutedForeground");
        let external_url = self.shown_url.clone();

        let toolbar = div()
            .flex_none()
            .h(dp(38.))
            .px(dp(8.))
            .flex()
            .items_center()
            .gap(dp(4.))
            .border_b_1()
            .border_color(border)
            .child(
                widgets::icon_button("browser-back", "arrow-left", "Back", cx)
                    .on_click(cx.listener(|this, _, _, _| this.go_back())),
            )
            .child(
                widgets::icon_button("browser-forward", "arrow-right", "Forward", cx)
                    .on_click(cx.listener(|this, _, _, _| this.go_forward())),
            )
            .child(
                widgets::icon_button("browser-reload", "refresh-cw", "Reload", cx)
                    .on_click(cx.listener(|this, _, _, _| this.reload())),
            )
            .child(div().flex_1().min_w_0().child(Input::new(&self.input).small()))
            .child(
                widgets::icon_button("browser-external", "external-link", "Open in browser", cx)
                    .on_click(move |_, _, cx| cx.open_url(&external_url)),
            );

        #[cfg(windows)]
        let viewport = {
            let state = std::sync::Arc::clone(&self.state);
            let error = self.error.clone();
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .pl(dp(4.))
                .bg(bg)
                .map(|d| {
                    if let Some(err) = error {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .p(dp(16.))
                            .text_xs()
                            .text_color(muted)
                            .child(err)
                            .into_any_element()
                    } else {
                        d.child(
                            canvas(
                                |bounds, _, _| bounds,
                                move |bounds, _, window, _| {
                                    let scale = window.scale_factor();
                                    let left = (f32::from(bounds.origin.x) * scale).round() as i32;
                                    let top = (f32::from(bounds.origin.y) * scale).round() as i32;
                                    let right = (f32::from(bounds.origin.x + bounds.size.width)
                                        * scale)
                                        .round()
                                        as i32;
                                    let bottom = (f32::from(bounds.origin.y + bounds.size.height)
                                        * scale)
                                        .round()
                                        as i32;
                                    imp::set_bounds(&state, left, top, right, bottom);
                                },
                            )
                            .size_full(),
                        )
                        .into_any_element()
                    }
                })
        };

        #[cfg(not(windows))]
        let viewport = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p(dp(16.))
            .text_xs()
            .text_color(muted)
            .child("Embedded browser panel is only available on Windows.");

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .child(toolbar)
            .child(viewport)
    }
}
