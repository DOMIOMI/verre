use tauri::{Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use super::require_local_window;

const BROWSER_LABEL: &str = "verre-browser";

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
pub async fn browser_open(window: WebviewWindow, url: String) -> Result<String, String> {
    require_local_window(&window)?;
    let parsed = parse_http_url(&url)?;
    let final_url = parsed.to_string();
    if let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) {
        existing
            .navigate(parsed)
            .map_err(|error| error.to_string())?;
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(final_url);
    }
    WebviewWindowBuilder::new(window.app_handle(), BROWSER_LABEL, WebviewUrl::External(parsed))
        .title("Verre Browser")
        .inner_size(960.0, 720.0)
        .resizable(true)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(final_url)
}

#[tauri::command]
pub async fn browser_close(window: WebviewWindow) -> Result<(), String> {
    require_local_window(&window)?;
    if let Some(existing) = window.app_handle().get_webview_window(BROWSER_LABEL) {
        let _ = existing.close();
    }
    Ok(())
}
