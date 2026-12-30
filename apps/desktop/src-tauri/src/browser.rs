use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use tauri::{
    webview::WebviewBuilder, PhysicalPosition, PhysicalSize, Rect, State, Url, Webview, WebviewUrl,
    WebviewWindow,
};

use super::require_local_window;

static BROWSER_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(crate) struct BrowserState(Mutex<Option<Webview>>);

impl BrowserState {
    pub(crate) fn close_all(&self) {
        if let Ok(mut guard) = self.0.lock() {
            if let Some(webview) = guard.take() {
                let _ = webview.hide();
                let _ = webview.close();
            }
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

fn physical_bounds(
    window: &WebviewWindow,
    x_ratio: f64,
    y_ratio: f64,
    width_ratio: f64,
    height_ratio: f64,
) -> Result<(PhysicalPosition<i32>, PhysicalSize<u32>), String> {
    let inner = window
        .as_ref()
        .window()
        .inner_size()
        .map_err(|error| error.to_string())?;
    let w = f64::from(inner.width);
    let h = f64::from(inner.height);
    let px = (x_ratio.clamp(0.0, 1.0) * w).round() as i32;
    let py = (y_ratio.clamp(0.0, 1.0) * h).round() as i32;
    let pw = (width_ratio.clamp(0.0, 1.0) * w).round().max(1.0) as u32;
    let ph = (height_ratio.clamp(0.0, 1.0) * h).round().max(1.0) as u32;
    Ok((PhysicalPosition::new(px, py), PhysicalSize::new(pw, ph)))
}

#[tauri::command]
pub async fn browser_open(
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
    let (position, size) = physical_bounds(&window, x, y, width, height)?;
    let bounds = Rect {
        position: position.into(),
        size: size.into(),
    };
    let existing = state
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    if let Some(webview) = existing {
        webview
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
        webview
            .set_bounds(bounds)
            .map_err(|error| error.to_string())?;
        webview.show().map_err(|error| error.to_string())?;
        return Ok(final_url);
    }
    let label = format!("browser-pane-{}", BROWSER_SEQ.fetch_add(1, Ordering::Relaxed));
    let builder = WebviewBuilder::new(label, WebviewUrl::External(parsed));
    let created = window
        .as_ref()
        .window()
        .add_child(builder, position, size)
        .map_err(|error| error.to_string())?;
    *state.0.lock().map_err(|error| error.to_string())? = Some(created);
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_bounds(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) -> Result<(), String> {
    require_local_window(&window)?;
    let existing = state
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let Some(webview) = existing else {
        return Ok(());
    };
    if !visible || width <= 0.001 || height <= 0.001 {
        webview.hide().map_err(|error| error.to_string())?;
        return Ok(());
    }
    let (position, size) = physical_bounds(&window, x, y, width, height)?;
    let bounds = Rect {
        position: position.into(),
        size: size.into(),
    };
    webview
        .set_bounds(bounds)
        .map_err(|error| error.to_string())?;
    webview.show().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn browser_navigate(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    url: String,
) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    let existing = state
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    if let Some(webview) = existing {
        webview
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
    }
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_action(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
    action: String,
) -> Result<(), String> {
    require_local_window(&window)?;
    let existing = state
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone();
    let Some(webview) = existing else {
        return Ok(());
    };
    let script = match action.as_str() {
        "back" => "window.history.back()",
        "forward" => "window.history.forward()",
        "reload" => "window.location.reload()",
        _ => return Err("Unsupported browser action".into()),
    };
    webview.eval(script).map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn browser_close(
    window: WebviewWindow,
    state: State<'_, BrowserState>,
) -> Result<(), String> {
    require_local_window(&window)?;
    state.close_all();
    Ok(())
}
