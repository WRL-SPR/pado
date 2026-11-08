//! Pado's own browser: a WebView2 (Chromium) view inside the Pado window, one per task space,
//! for looking at what is being built. Each has its own profile (never the user's browser) and
//! opens the DevTools protocol on 127.0.0.1 only, on a free port, while it exists, so the task's
//! agents can drive it through Playwright MCP while the user watches. It closes, and its profile
//! is deleted, with the task's space.
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, WebviewUrl};

#[derive(Default)]
pub struct Browsers {
    /// Space id → the DevTools port of its browser.
    ports: Mutex<HashMap<String, u16>>,
}

fn label(space: &str) -> String {
    format!("browser-{space}")
}

/// Pages the browser may show: the web, and nothing of Pado's own. Pado's pages (its window, its
/// extension server) would run with Pado's rights if loaded here, and other schemes (file:,
/// javascript:, data:) are not for viewing a site.
fn allowed(url: &Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let own = host.ends_with(".localhost") && host != "localhost";
    // In development Pado's own page is served from localhost:1420.
    let dev = cfg!(debug_assertions) && matches!(host.as_str(), "localhost" | "127.0.0.1") && url.port() == Some(1420);
    !own && !dev
}

/// A port free on 127.0.0.1 right now.
fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

#[derive(Clone, Serialize)]
struct BrowserUrl {
    space: String,
    url: String,
    loading: bool,
}

/// The space's browser, made (hidden, zero-sized) the first time; returns its DevTools port.
pub fn ensure(app: &AppHandle, space: &str) -> Result<u16, String> {
    if let Some(p) = app.state::<Browsers>().ports.lock().unwrap().get(space) {
        if app.get_webview(&label(space)).is_some() {
            return Ok(*p);
        }
    }
    let window = app.get_window("main").ok_or("Pado 창을 찾을 수 없어요")?;
    let dir = crate::agent::browser_dir(app, Some(space))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let port = free_port()?;
    let (emit_app, emit_space) = (app.clone(), space.to_string());
    let builder = WebviewBuilder::new(label(space), WebviewUrl::External("about:blank".parse().unwrap()))
        // Its own profile, so its own browser process: the debugging port reaches this one only.
        .data_directory(dir.join("profile"))
        // Replacing the arguments drops Tauri's defaults, so they are repeated here.
        .additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port} --remote-allow-origins=http://127.0.0.1:{port}"
        ))
        .on_navigation(allowed)
        // Pop-ups open in the same view instead of a window outside Pado.
        .on_new_window({
            let app = app.clone();
            let space = space.to_string();
            move |url, _| {
                if allowed(&url) {
                    if let Some(w) = app.get_webview(&label(&space)) {
                        let _ = w.navigate(url);
                    }
                }
                NewWindowResponse::Deny
            }
        })
        .on_page_load(move |_, payload| {
            let loading = matches!(payload.event(), PageLoadEvent::Started);
            let _ = emit_app.emit("browser-url", BrowserUrl { space: emit_space.clone(), url: payload.url().to_string(), loading });
        });
    let webview = window.add_child(builder, LogicalPosition::new(0.0, 0.0), LogicalSize::new(0.0, 0.0)).map_err(|e| e.to_string())?;
    let _ = webview.hide();
    app.state::<Browsers>().ports.lock().unwrap().insert(space.to_string(), port);
    Ok(port)
}

/// Shows the space's browser over the given part of the Pado window (CSS pixels).
// Async, so off the main thread: making the view waits for the main thread, which a synchronous
// command would be holding.
#[tauri::command]
pub async fn browser_show(app: AppHandle, space: String, x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    crate::space::check_open(&app, &space)?;
    ensure(&app, &space)?;
    let w = app.get_webview(&label(&space)).ok_or("브라우저가 없어요")?;
    w.set_position(LogicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    w.set_size(LogicalSize::new(width.max(0.0), height.max(0.0))).map_err(|e| e.to_string())?;
    w.show().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn browser_hide(app: AppHandle, space: String) {
    if let Some(w) = app.get_webview(&label(&space)) {
        let _ = w.hide();
    }
}

/// Opens an address typed by the user; a bare host gets http:// (dev servers mostly).
#[tauri::command]
pub async fn browser_navigate(app: AppHandle, space: String, url: String) -> Result<(), String> {
    let text = url.trim();
    let full = if text.contains("://") || text == "about:blank" { text.to_string() } else { format!("http://{text}") };
    let url: Url = full.parse().map_err(|_| format!("주소가 올바르지 않아요: {text}"))?;
    if !allowed(&url) {
        return Err("이 주소는 Pado 브라우저에서 열 수 없어요".into());
    }
    crate::space::check_open(&app, &space)?;
    ensure(&app, &space)?;
    app.get_webview(&label(&space)).ok_or("브라우저가 없어요")?.navigate(url).map_err(|e| e.to_string())
}

/// Back, forward or reload.
#[tauri::command]
pub async fn browser_go(app: AppHandle, space: String, action: String) -> Result<(), String> {
    let w = app.get_webview(&label(&space)).ok_or("브라우저가 없어요")?;
    match action.as_str() {
        "back" => w.eval("history.back()"),
        "forward" => w.eval("history.forward()"),
        "reload" => w.reload(),
        _ => return Err(format!("알 수 없는 동작: {action}")),
    }
    .map_err(|e| e.to_string())
}

/// The address it shows now.
#[tauri::command]
pub async fn browser_url(app: AppHandle, space: String) -> Option<String> {
    app.get_webview(&label(&space)).and_then(|w| w.url().ok()).map(|u| u.to_string())
}

/// Closes the space's browser (its browser process ends with it).
pub fn close(app: &AppHandle, space: &str) {
    app.state::<Browsers>().ports.lock().unwrap().remove(space);
    if let Some(w) = app.get_webview(&label(space)) {
        let _ = w.close();
    }
}
