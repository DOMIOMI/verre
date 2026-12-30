use tauri::{
    webview::WebviewBuilder, LogicalPosition, LogicalSize, Manager, Rect, Url, WebviewUrl,
    WebviewWindow,
};

use super::require_local_window;

const BROWSER_LABEL: &str = "browser-pane";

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

#[tauri::command]
pub async fn browser_open(
    window: WebviewWindow,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    let position = LogicalPosition::new(x.max(0.0), y.max(0.0));
    let size = LogicalSize::new(width.max(1.0), height.max(1.0));
    let bounds = Rect {
        position: position.into(),
        size: size.into(),
    };
    if let Some(existing) = window.app_handle().get_webview(BROWSER_LABEL) {
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
        existing
            .set_bounds(bounds)
            .map_err(|error| error.to_string())?;
        existing.show().map_err(|error| error.to_string())?;
        return Ok(final_url);
    }
    let builder = WebviewBuilder::new(BROWSER_LABEL, WebviewUrl::External(parsed));
    window
        .as_ref()
        .window()
        .add_child(builder, position, size)
        .map_err(|error| error.to_string())?;
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_bounds(
    window: WebviewWindow,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) -> Result<(), String> {
    require_local_window(&window)?;
    let Some(existing) = window.app_handle().get_webview(BROWSER_LABEL) else {
        return Ok(());
    };
    if !visible || width < 2.0 || height < 2.0 {
        existing.hide().map_err(|error| error.to_string())?;
        return Ok(());
    }
    let bounds = Rect {
        position: LogicalPosition::new(x.max(0.0), y.max(0.0)).into(),
        size: LogicalSize::new(width.max(1.0), height.max(1.0)).into(),
    };
    existing
        .set_bounds(bounds)
        .map_err(|error| error.to_string())?;
    existing.show().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn browser_navigate(window: WebviewWindow, url: String) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    if let Some(existing) = window.app_handle().get_webview(BROWSER_LABEL) {
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
    }
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_action(window: WebviewWindow, action: String) -> Result<(), String> {
    require_local_window(&window)?;
    let Some(existing) = window.app_handle().get_webview(BROWSER_LABEL) else {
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
pub async fn browser_close(window: WebviewWindow) -> Result<(), String> {
    require_local_window(&window)?;
    if let Some(existing) = window.app_handle().get_webview(BROWSER_LABEL) {
        existing.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}
