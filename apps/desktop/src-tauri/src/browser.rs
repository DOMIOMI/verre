use std::sync::Mutex;

use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use super::require_local_window;

const BROWSER_LABEL: &str = "verre-browser";

#[derive(Clone, Copy)]
struct DockRatios {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
}

#[derive(Default)]
struct BrowserInner {
    docked: bool,
    ratios: Option<DockRatios>,
}

#[derive(Default)]
pub(crate) struct BrowserState(Mutex<BrowserInner>);

impl BrowserState {
    pub(crate) fn close_all(&self, app: &AppHandle) {
        if let Ok(mut guard) = self.0.lock() {
            guard.docked = false;
            guard.ratios = None;
        }
        if let Some(wv) = app.get_webview_window(BROWSER_LABEL) {
            let _ = wv.close();
        }
    }

    pub(crate) fn sync_with_main(&self, main: &WebviewWindow) {
        let ratios = {
            let Ok(guard) = self.0.lock() else {
                return;
            };
            if !guard.docked {
                return;
            }
            guard.ratios
        };
        let Some(ratios) = ratios else {
            return;
        };
        let Some(wv) = main.app_handle().get_webview_window(BROWSER_LABEL) else {
            return;
        };
        let minimized = main.is_minimized().unwrap_or(false);
        let main_visible = main.is_visible().unwrap_or(true);
        if minimized || !main_visible || !ratios.visible || ratios.width <= 0.001 || ratios.height <= 0.001 {
            let _ = wv.hide();
            return;
        }
        if let Ok((pos, size)) = screen_bounds(main, ratios.x, ratios.y, ratios.width, ratios.height) {
            let _ = wv.set_position(pos);
            let _ = wv.set_size(size);
            let _ = wv.show();
        }
    }

    pub(crate) fn on_main_focus(&self, main: &WebviewWindow, focused: bool) {
        let docked = self.0.lock().map(|guard| guard.docked).unwrap_or(false);
        if !docked {
            return;
        }
        let Some(wv) = main.app_handle().get_webview_window(BROWSER_LABEL) else {
            return;
        };
        if focused {
            let _ = wv.set_always_on_top(true);
            self.sync_with_main(main);
        } else if !wv.is_focused().unwrap_or(false) {
            let _ = wv.set_always_on_top(false);
        }
    }
}

fn parse_http_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL is empty".into());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&with_scheme).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http and https URLs are supported".into());
    }
    Ok(url)
}

fn screen_bounds(
    main: &WebviewWindow,
    x_ratio: f64,
    y_ratio: f64,
    width_ratio: f64,
    height_ratio: f64,
) -> Result<(PhysicalPosition<i32>, PhysicalSize<u32>), String> {
    let origin = main.inner_position().map_err(|error| error.to_string())?;
    let inner = main.inner_size().map_err(|error| error.to_string())?;
    let w = f64::from(inner.width);
    let h = f64::from(inner.height);
    let px = origin.x + (x_ratio.clamp(0.0, 1.0) * w).round() as i32;
    let py = origin.y + (y_ratio.clamp(0.0, 1.0) * h).round() as i32;
    let pw = (width_ratio.clamp(0.0, 1.0) * w).round().max(1.0) as u32;
    let ph = (height_ratio.clamp(0.0, 1.0) * h).round().max(1.0) as u32;
    Ok((PhysicalPosition::new(px, py), PhysicalSize::new(pw, ph)))
}

#[tauri::command]
pub async fn browser_open_docked(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    let (pos, size) = screen_bounds(&window, x, y, width, height)?;
    {
        let mut guard = state.0.lock().map_err(|error| error.to_string())?;
        guard.docked = true;
        guard.ratios = Some(DockRatios {
            x,
            y,
            width,
            height,
            visible: true,
        });
    }
    if let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) {
        let _ = existing.set_decorations(false);
        let _ = existing.set_skip_taskbar(true);
        let _ = existing.set_always_on_top(true);
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
        let _ = existing.set_position(pos);
        let _ = existing.set_size(size);
        let _ = existing.unminimize();
        let _ = existing.show();
        return Ok(final_url);
    }
    let created = WebviewWindowBuilder::new(
        window.app_handle(),
        BROWSER_LABEL,
        WebviewUrl::External(parsed),
    )
    .title("Verre Browser")
    .decorations(false)
    .shadow(false)
    .skip_taskbar(true)
    .always_on_top(true)
    .resizable(false)
    .visible(false)
    .build()
    .map_err(|error| error.to_string())?;
    let _ = created.set_position(pos);
    let _ = created.set_size(size);
    let _ = created.show();
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_dock_bounds(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) -> Result<(), String> {
    require_local_window(&window)?;
    {
        let mut guard = state.0.lock().map_err(|error| error.to_string())?;
        if !guard.docked {
            return Ok(());
        }
        guard.ratios = Some(DockRatios {
            x,
            y,
            width,
            height,
            visible,
        });
    }
    state.sync_with_main(&window);
    Ok(())
}

#[tauri::command]
pub async fn browser_open_floating(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    url: String,
) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    {
        let mut guard = state.0.lock().map_err(|error| error.to_string())?;
        guard.docked = false;
        guard.ratios = None;
    }
    if let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) {
        let _ = existing.set_always_on_top(false);
        let _ = existing.set_skip_taskbar(false);
        let _ = existing.set_decorations(true);
        let _ = existing.set_resizable(true);
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(final_url);
    }
    WebviewWindowBuilder::new(
        window.app_handle(),
        BROWSER_LABEL,
        WebviewUrl::External(parsed),
    )
    .title("Verre Browser")
    .inner_size(960.0, 720.0)
    .resizable(true)
    .build()
    .map_err(|error| error.to_string())?;
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_navigate(window: WebviewWindow, url: String) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    if let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) {
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
    }
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_action(window: WebviewWindow, action: String) -> Result<(), String> {
    require_local_window(&window)?;
    let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) else {
        return Ok(());
    };
    let script = match action.as_str() {
        "back" => "window.history.back()",
        "forward" => "window.history.forward()",
        "reload" => "window.location.reload()",
        _ => return Err("Unsupported browser action".into()),
    };
    existing.eval(script).map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn browser_close(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
) -> Result<(), String> {
    require_local_window(&window)?;
    state.close_all(window.app_handle());
    Ok(())
}
