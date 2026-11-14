//! Pado's own browser: WebView2 (Chromium) views inside the Pado window, a set of tabs per task
//! space, for looking at what is being built. Each space has its own profile (never the user's
//! browser) and so its own browser process, which opens the DevTools protocol on 127.0.0.1 only,
//! on a free port, while it exists; the task's agents drive it through Playwright MCP while the
//! user watches. It closes, and its profile is deleted, with the task's space.
//!
//! Every command here is async, so it runs off the main thread: making a view waits for the main
//! thread, which a synchronous command would be holding.
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, WebviewUrl};

/// More than this many tabs in one task is a page opening windows in a loop.
const MAX_TABS: usize = 20;

#[derive(Clone, Serialize, Default)]
pub struct Tab {
    id: String,
    url: String,
    title: String,
    loading: bool,
}

#[derive(Default)]
struct SpaceBrowser {
    port: u16,
    tabs: Vec<Tab>,
    active: Option<String>,
    /// The tab the agent last worked in, as far as Pado can tell (see ollow_agent).
    agent: Option<String>,
    /// Where the pane is, while it is shown (CSS pixels of the Pado window).
    bounds: Option<(f64, f64, f64, f64)>,
    next: u32,
}

#[derive(Default)]
pub struct Browsers {
    spaces: Mutex<HashMap<String, SpaceBrowser>>,
}

#[derive(Clone, Serialize)]
pub struct TabsEvent {
    space: String,
    tabs: Vec<Tab>,
    active: Option<String>,
    agent: Option<String>,
}

#[derive(Clone, Serialize)]
struct CommandEvent {
    space: String,
    command: String,
}

#[derive(Clone, Serialize)]
struct DownloadDone {
    space: String,
    path: String,
    success: bool,
}

/// Pages the browser may show: the web, and nothing of Pado's own. Pado's pages (its window, its
/// extension server) would run with Pado's rights if loaded here, and other schemes (file:,
/// javascript:, data:) are not for viewing a site.
pub(crate) fn allowed(url: &Url) -> bool {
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

/// Keys pressed inside a page never reach Pado, and WebView2 doesn't report new windows from these
/// embedded views, so the page asks for both with a navigation to this scheme, which is caught
/// below and never loads. Only harmless commands exist: a page that sends them itself can at most
/// open a tab with a page it could have opened anyway (up to the limit) or move the focus.
const COMMAND_SCHEME: &str = "pado-browser";
const COMMANDS: [&str; 4] = ["focus-address", "new-tab", "close-tab", "devtools"];
const PAGE_SCRIPT: &str = r##"
(() => {
  const send = (cmd, url) => { location.href = "pado-browser://" + cmd + (url ? "?u=" + encodeURIComponent(url) : ""); };
  // Sent after the click has finished: a navigation started during it (even one that never loads)
  // makes automation (Playwright) wait for it until it gives up.
  const later = (cmd, url) => setTimeout(() => send(cmd, url), 50);
  addEventListener("keydown", (e) => {
    const k = e.key.toLowerCase(), c = e.ctrlKey || e.metaKey;
    const cmd = c && k === "l" ? "focus-address" : c && k === "t" ? "new-tab" : c && k === "w" ? "close-tab"
      : k === "f12" || (c && e.shiftKey && k === "i") ? "devtools" : null;
    if (!cmd) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    send(cmd);
  }, true);
  // Links meant for a new window, Ctrl+click and middle click open a Pado tab.
  const onLink = (e) => {
    if (e.defaultPrevented) return;
    const a = e.target instanceof Element && e.target.closest("a[href]");
    if (!a || a.hasAttribute("download") || !/^https?:/.test(a.href)) return;
    const blank = (a.target && a.target !== "_self" && a.target !== "_top" && a.target !== "_parent");
    if (!(blank || e.ctrlKey || e.metaKey || e.button === 1)) return;
    e.preventDefault();
    later("open", a.href);
  };
  addEventListener("click", onLink, true);
  addEventListener("auxclick", (e) => e.button === 1 && onLink(e), true);
  // Input reaching a tab that isn't the one in front can only come from automation, i.e. the
  // agent: Pado then brings this tab forward (Pado knows which tab is in front; input in that one
  // is ignored). Told by a request Pado answers itself, not a navigation, so the agent's own
  // action isn't held up.
  let last = 0;
  const agent = () => {
    if (Date.now() - last < 500) return;
    last = Date.now();
    fetch("https://padobrowser.localhost/agent", { mode: "no-cors" }).catch(() => {});
  };
  for (const t of ["pointerdown", "keydown", "input", "wheel"]) addEventListener(t, agent, true);
  // The agent's cursor: each pointer event's screen point goes to Pado, which compares it with
  // where the real mouse is; when they differ the event was the agent's, and its cursor (and a
  // ring on a click) is drawn there. Drawn in a closed shadow root that takes no clicks, so neither
  // the page nor the agent's own clicks are affected; it fades when the agent stops.
  let host = null, arrow = null, hide = 0, moved = 0;
  const draw = (x, y, down) => {
    if (!host) {
      host = document.createElement("pado-agent-cursor");
      host.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483647;";
      const root = host.attachShadow({ mode: "closed" });
      root.innerHTML = '<style>.c{position:fixed;left:0;top:0;transition:transform .12s ease-out,opacity .3s;will-change:transform}'
        + '.r{position:fixed;width:28px;height:28px;margin:-14px 0 0 -14px;border:2px solid #3b82f6;border-radius:50%;animation:p .5s ease-out forwards}'
        + '@keyframes p{from{transform:scale(.3);opacity:1}to{transform:scale(1.4);opacity:0}}</style>'
        + '<svg class="c" width="22" height="22" viewBox="0 0 22 22"><path d="M3 2l14 8-6 1.5L8 18z" fill="#3b82f6" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>';
      arrow = root.querySelector(".c");
      (document.documentElement || document).appendChild(host);
    }
    if (!host.isConnected) document.documentElement.appendChild(host);
    arrow.style.opacity = "1";
    arrow.style.transform = "translate(" + x + "px," + y + "px)";
    if (down) {
      const r = document.createElement("div");
      r.className = "r";
      r.style.left = x + "px";
      r.style.top = y + "px";
      arrow.getRootNode().appendChild(r);
      setTimeout(() => r.remove(), 600);
    }
    clearTimeout(hide);
    hide = setTimeout(() => { arrow.style.opacity = "0"; }, 2000);
  };
  const pointer = (e) => {
    const down = e.type === "pointerdown";
    if (!down && Date.now() - moved < 40) return;
    moved = Date.now();
    const d = devicePixelRatio, x = e.clientX, y = e.clientY;
    fetch("https://padobrowser.localhost/pointer?x=" + Math.round(e.screenX * d) + "&y=" + Math.round(e.screenY * d) + (down ? "&down=1" : ""))
      .then((r) => r.text()).then((v) => { if (v === "agent") draw(x, y, down); }).catch(() => {});
  };
  addEventListener("pointermove", pointer, { capture: true, passive: true });
  addEventListener("pointerdown", pointer, { capture: true, passive: true });
  window.open = (url) => {
    if (url) later("open", new URL(String(url), location.href).href);
    return null;
  };
})();
"##;

fn label(space: &str, n: u32) -> String {
    format!("browser-{space}-{n}")
}

/// A port free on 127.0.0.1 right now.
pub(crate) fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

fn emit_tabs(app: &AppHandle, space: &str) {
    let all = app.state::<Browsers>();
    let all = all.spaces.lock().unwrap();
    if let Some(b) = all.get(space) {
        let _ = app.emit("browser-tabs", TabsEvent { space: space.into(), tabs: b.tabs.clone(), active: b.active.clone(), agent: b.agent.clone() });
    }
}

fn update_tab(app: &AppHandle, space: &str, tab: &str, f: impl FnOnce(&mut Tab)) {
    {
        let all = app.state::<Browsers>();
        let mut all = all.spaces.lock().unwrap();
        let Some(t) = all.get_mut(space).and_then(|b| b.tabs.iter_mut().find(|t| t.id == tab)) else { return };
        f(t);
    }
    emit_tabs(app, space);
}

/// Puts the active tab over the pane and every other tab far outside the window. Tabs are never
/// hidden: a hidden page stops drawing, and automation (the agent's clicks) waits for drawing, so
/// an agent working in a tab the user isn't looking at would just stall.
fn arrange(app: &AppHandle, space: &str) {
    let (tabs, active, bounds) = {
        let all = app.state::<Browsers>();
        let all = all.spaces.lock().unwrap();
        let Some(b) = all.get(space) else { return };
        (b.tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), b.active.clone(), b.bounds)
    };
    // Off-screen tabs keep the pane's size, so pages lay out as they would in front.
    let (width, height) = bounds.map(|(_, _, w, h)| (w.max(320.0), h.max(240.0))).unwrap_or((1280.0, 800.0));
    for id in tabs {
        let Some(w) = app.get_webview(&id) else { continue };
        let (x, y) = match (Some(&id) == active.as_ref(), bounds) {
            (true, Some((x, y, _, _))) => (x, y),
            _ => (-20000.0, 0.0),
        };
        let _ = w.set_position(LogicalPosition::new(x, y));
        let _ = w.set_size(LogicalSize::new(width, height));
        let _ = w.show();
    }
}

/// Opens a new tab in the space's browser (starting the browser the first time) and makes it the
/// active one; returns the tab's id.
fn new_tab(app: &AppHandle, space: &str, url: Option<Url>) -> Result<String, String> {
    let (n, port) = {
        let all = app.state::<Browsers>();
        let mut all = all.spaces.lock().unwrap();
        let b = all.entry(space.to_string()).or_default();
        if b.tabs.len() >= MAX_TABS {
            return Err(format!("탭은 {MAX_TABS}개까지 열 수 있어요"));
        }
        if b.port == 0 {
            b.port = free_port()?;
        }
        b.next += 1;
        (b.next, b.port)
    };
    let id = label(space, n);
    let window = app.get_window("main").ok_or("Pado 창을 찾을 수 없어요")?;
    let dir = crate::agent::browser_dir(app, Some(space))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let start = url.unwrap_or_else(|| "about:blank".parse().unwrap());
    let downloads = dirs_downloads();

    let (nav_app, nav_space) = (app.clone(), space.to_string());
    let (pop_app, pop_space) = (app.clone(), space.to_string());
    let (load_app, load_space, load_id) = (app.clone(), space.to_string(), id.clone());
    let (title_app, title_space, title_id) = (app.clone(), space.to_string(), id.clone());
    let (dl_app, dl_space) = (app.clone(), space.to_string());
    let builder = WebviewBuilder::new(&id, WebviewUrl::External(start.clone()))
        // Its own profile, so its own browser process: the debugging port reaches this one only.
        // Every tab of the space uses the same profile and so the same process.
        .data_directory(dir.join("profile"))
        // Replacing the arguments drops Tauri's defaults, so they are repeated here.
        .additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-component-update --remote-debugging-port={port} --remote-allow-origins=http://127.0.0.1:{port}"
        ))
        // Developer tools open in a window of Pado's own (open_devtools), the same in every build.
        .devtools(false)
        // Pado's own schemes as https://…localhost, so https pages may reach `padobrowser`.
        .use_https_scheme(true)
        .zoom_hotkeys_enabled(true)
        .initialization_script(PAGE_SCRIPT)
        .on_navigation(move |url| {
            if url.scheme() == COMMAND_SCHEME {
                let command = url.host_str().unwrap_or("").to_string();
                if command == "open" {
                    let target = url.query_pairs().find(|(k, _)| k == "u").and_then(|(_, v)| v.parse::<Url>().ok());
                    if let Some(target) = target.filter(allowed) {
                        open_in_tab(&nav_app, &nav_space, target);
                    }
                } else if COMMANDS.contains(&command.as_str()) {
                    // The keyboard stays with the page's view until Pado's own view takes it back.
                    if command == "focus-address" {
                        let app = nav_app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Some(main) = app.get_webview("main") {
                                let _ = main.set_focus();
                            }
                        });
                    }
                    let _ = nav_app.emit("browser-command", CommandEvent { space: nav_space.clone(), command });
                }
                return false;
            }
            allowed(url)
        })
        // Should WebView2 report a new window after all, it opens as a tab here too, not as a
        // window outside Pado.
        .on_new_window(move |url, _| {
            if allowed(&url) {
                open_in_tab(&pop_app, &pop_space, url);
            }
            NewWindowResponse::Deny
        })
        .on_page_load(move |_, payload| {
            let loading = matches!(payload.event(), PageLoadEvent::Started);
            let url = payload.url().to_string();
            // Only automation navigates a tab that isn't in front: that's the agent, so follow it.
            if loading && !is_active(&load_app, &load_space, &load_id) {
                follow_agent(&load_app, &load_space, &load_id);
            }
            update_tab(&load_app, &load_space, &load_id, |t| {
                t.loading = loading;
                t.url = url;
            });
        })
        .on_document_title_changed(move |_, title| update_tab(&title_app, &title_space, &title_id, |t| t.title = title))
        // Downloads go to the user's Downloads folder, and Pado says when one is done.
        .on_download(move |_, event| {
            match event {
                DownloadEvent::Requested { destination, .. } => {
                    if let (Some(dir), Some(name)) = (&downloads, destination.file_name()) {
                        *destination = dir.join(name);
                    }
                }
                DownloadEvent::Finished { path, success, .. } => {
                    let path = path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    let _ = dl_app.emit("browser-download", DownloadDone { space: dl_space.clone(), path, success });
                }
                _ => {}
            }
            true
        });
    let webview = window.add_child(builder, LogicalPosition::new(0.0, 0.0), LogicalSize::new(0.0, 0.0)).map_err(|e| e.to_string())?;
    let _ = webview.hide();
    {
        let all = app.state::<Browsers>();
        let mut all = all.spaces.lock().unwrap();
        let b = all.entry(space.to_string()).or_default();
        b.tabs.push(Tab { id: id.clone(), url: start.to_string(), ..Default::default() });
        b.active = Some(id.clone());
    }
    Ok(id)
}

fn is_active(app: &AppHandle, space: &str, tab: &str) -> bool {
    app.state::<Browsers>().spaces.lock().unwrap().get(space).is_some_and(|b| b.active.as_deref() == Some(tab))
}

/// The agent is working in `tab`: bring it forward and mark it as the agent's.
fn follow_agent(app: &AppHandle, space: &str, tab: &str) {
    {
        let all = app.state::<Browsers>();
        let mut all = all.spaces.lock().unwrap();
        let Some(b) = all.get_mut(space) else { return };
        if !b.tabs.iter().any(|t| t.id == tab) {
            return;
        }
        b.active = Some(tab.to_string());
        b.agent = Some(tab.to_string());
    }
    // From a page's event (the main thread): moving views waits for it, so do it elsewhere.
    let (app, space) = (app.clone(), space.to_string());
    tauri::async_runtime::spawn(async move {
        arrange(&app, &space);
        emit_tabs(&app, &space);
    });
}

/// Where the real mouse is, in physical screen pixels. Read straight from Windows: this runs inside
/// a page's request on the main thread, where asking Tauri would wait on that same thread.
#[cfg(windows)]
fn mouse_position() -> Option<(f64, f64)> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x as f64, p.y as f64))
}
#[cfg(not(windows))]
fn mouse_position() -> Option<(f64, f64)> {
    None
}

/// Whether a pointer event at physical screen point (x, y) came from automation: the user's own
/// events happen where the mouse is, while the agent's (sent through CDP) leave it where it was.
fn from_agent(x: f64, y: f64, mouse: Option<(f64, f64)>) -> bool {
    mouse.is_some_and(|(mx, my)| (mx - x).abs() > 6.0 || (my - y).abs() > 6.0)
}

#[cfg(test)]
mod tests {
    use super::from_agent;

    #[test]
    fn tells_agent_pointer_from_users() {
        // The user's own event happens where the mouse is (give or take rounding).
        assert!(!from_agent(500.0, 300.0, Some((502.0, 299.0))));
        // The agent's lands elsewhere; the mouse stays put.
        assert!(from_agent(500.0, 300.0, Some((1200.0, 40.0))));
        // Without the mouse position nothing is drawn as the agent's.
        assert!(!from_agent(500.0, 300.0, None));
    }
}

/// The `padobrowser` scheme (`https://padobrowser.localhost/…` from the browser's pages): how a
/// page tells Pado something without navigating. Only views of the Pado browser are heard.
/// - `/agent`: input reached this tab; if it isn't the one in front, that's the agent.
/// - `/pointer?x=&y=&down=`: a pointer event at that physical screen point; answers "agent" when it
///   wasn't the user's mouse, so the page can draw the agent's cursor there.
pub fn signal(app: &AppHandle, webview: &str, request: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let reply = |status: u16, body: &str| {
        tauri::http::Response::builder().status(status).header("Access-Control-Allow-Origin", "*").header("Content-Type", "text/plain").body(body.as_bytes().to_vec()).unwrap()
    };
    let path = request.uri().path();
    if !webview.starts_with("browser-") || !matches!(path, "/agent" | "/pointer") {
        return reply(404, "");
    }
    let space = {
        let all = app.state::<Browsers>();
        let all = all.spaces.lock().unwrap();
        all.iter().find(|(_, b)| b.tabs.iter().any(|t| t.id == webview)).map(|(s, _)| s.clone())
    };
    let Some(space) = space else { return reply(404, "") };
    if path == "/agent" {
        if !is_active(app, &space, webview) {
            follow_agent(app, &space, webview);
        }
        return reply(204, "");
    }
    // Plain numbers and a flag only, so no decoding is needed.
    let query: std::collections::HashMap<&str, &str> = request.uri().query().unwrap_or("").split('&').filter_map(|kv| kv.split_once('=')).collect();
    let num = |k: &str| query.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let (Some(x), Some(y)) = (num("x"), num("y")) else { return reply(400, "") };
    if !from_agent(x, y, mouse_position()) {
        return reply(200, "user");
    }
    // A click by the agent in the tab in front: mark the tab as the agent's too.
    let marked = app.state::<Browsers>().spaces.lock().unwrap().get(&space).is_some_and(|b| b.agent.as_deref() == Some(webview));
    if query.get("down") == Some(&"1") && !marked {
        follow_agent(app, &space, webview);
    }
    reply(200, "agent")
}

/// Opens `url` in a new tab from inside a page's event (which runs on the main thread, where a
/// view can't be made), so the work moves to another thread.
fn open_in_tab(app: &AppHandle, space: &str, url: Url) {
    let (app, space) = (app.clone(), space.to_string());
    tauri::async_runtime::spawn(async move {
        if new_tab(&app, &space, Some(url)).is_ok() {
            arrange(&app, &space);
            emit_tabs(&app, &space);
        }
    });
}

fn dirs_downloads() -> Option<std::path::PathBuf> {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok()?;
    let dir = std::path::Path::new(&home).join("Downloads");
    dir.is_dir().then_some(dir)
}

/// The space's browser, with one tab, made the first time; returns its DevTools port.
pub fn ensure(app: &AppHandle, space: &str) -> Result<u16, String> {
    let has = {
        let all = app.state::<Browsers>();
        let all = all.spaces.lock().unwrap();
        all.get(space).is_some_and(|b| !b.tabs.is_empty())
    };
    if !has {
        new_tab(app, space, None)?;
        arrange(app, space);
        emit_tabs(app, space);
    }
    Ok(app.state::<Browsers>().spaces.lock().unwrap().get(space).map(|b| b.port).unwrap_or(0))
}

/// The address of the tab in front in a space's browser (how the flow runner finds it over CDP).
pub fn active_url(app: &AppHandle, space: &str) -> Option<String> {
    active(app, space).ok()?.url().ok().map(|u| u.to_string())
}

pub(crate) fn active(app: &AppHandle, space: &str) -> Result<tauri::Webview, String> {
    let id = app.state::<Browsers>().spaces.lock().unwrap().get(space).and_then(|b| b.active.clone()).ok_or("브라우저가 없어요")?;
    app.get_webview(&id).ok_or_else(|| "브라우저가 없어요".to_string())
}

/// Shows the space's browser over the given part of the Pado window (CSS pixels).
#[tauri::command]
pub async fn browser_show(app: AppHandle, space: String, x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    crate::space::check_open(&app, &space)?;
    ensure(&app, &space)?;
    if let Some(b) = app.state::<Browsers>().spaces.lock().unwrap().get_mut(&space) {
        b.bounds = Some((x, y, width, height));
    }
    arrange(&app, &space);
    Ok(())
}

#[tauri::command]
pub async fn browser_hide(app: AppHandle, space: String) {
    if let Some(b) = app.state::<Browsers>().spaces.lock().unwrap().get_mut(&space) {
        b.bounds = None;
    }
    arrange(&app, &space);
}

/// The space's tabs, and which is active (also sent as `browser-tabs` whenever they change).
#[tauri::command]
pub async fn browser_tabs(app: AppHandle, space: String) -> Option<TabsEvent> {
    let all = app.state::<Browsers>();
    let all = all.spaces.lock().unwrap();
    all.get(&space).map(|b| TabsEvent { space: space.clone(), tabs: b.tabs.clone(), active: b.active.clone(), agent: b.agent.clone() })
}

#[tauri::command]
pub async fn browser_new_tab(app: AppHandle, space: String, url: Option<String>) -> Result<(), String> {
    crate::space::check_open(&app, &space)?;
    let url = url.map(|u| parse(&u)).transpose()?;
    new_tab(&app, &space, url)?;
    arrange(&app, &space);
    emit_tabs(&app, &space);
    Ok(())
}

#[tauri::command]
pub async fn browser_select_tab(app: AppHandle, space: String, tab: String) {
    if let Some(b) = app.state::<Browsers>().spaces.lock().unwrap().get_mut(&space) {
        if b.tabs.iter().any(|t| t.id == tab) {
            b.active = Some(tab);
        }
    }
    arrange(&app, &space);
    emit_tabs(&app, &space);
}

/// Closes a tab; the last one is replaced by a blank tab, so the pane always shows one.
#[tauri::command]
pub async fn browser_close_tab(app: AppHandle, space: String, tab: String) -> Result<(), String> {
    let last = {
        let all = app.state::<Browsers>();
        let mut all = all.spaces.lock().unwrap();
        let Some(b) = all.get_mut(&space) else { return Ok(()) };
        let Some(i) = b.tabs.iter().position(|t| t.id == tab) else { return Ok(()) };
        b.tabs.remove(i);
        if b.agent.as_deref() == Some(tab.as_str()) {
            b.agent = None;
        }
        if b.active.as_deref() == Some(tab.as_str()) {
            b.active = b.tabs.get(i.min(b.tabs.len().saturating_sub(1))).map(|t| t.id.clone());
        }
        b.tabs.is_empty()
    };
    if let Some(w) = app.get_webview(&tab) {
        let _ = w.close();
    }
    if last {
        new_tab(&app, &space, None)?;
    }
    arrange(&app, &space);
    emit_tabs(&app, &space);
    Ok(())
}

/// An address typed by the user: a bare host gets http:// (dev servers mostly).
fn parse(text: &str) -> Result<Url, String> {
    let text = text.trim();
    let full = if text.contains("://") || text == "about:blank" { text.to_string() } else { format!("http://{text}") };
    let url: Url = full.parse().map_err(|_| format!("주소가 올바르지 않아요: {text}"))?;
    if !allowed(&url) {
        return Err("이 주소는 Pado 브라우저에서 열 수 없어요".into());
    }
    Ok(url)
}

#[tauri::command]
pub async fn browser_navigate(app: AppHandle, space: String, url: String) -> Result<(), String> {
    let url = parse(&url)?;
    crate::space::check_open(&app, &space)?;
    ensure(&app, &space)?;
    active(&app, &space)?.navigate(url).map_err(|e| e.to_string())
}

/// Back, forward, reload, stop, or the developer tools of the active tab.
#[tauri::command]
pub async fn browser_go(app: AppHandle, space: String, action: String) -> Result<(), String> {
    let w = active(&app, &space)?;
    match action.as_str() {
        "back" => w.eval("history.back()"),
        "forward" => w.eval("history.forward()"),
        "reload" => w.reload(),
        "stop" => w.eval("window.stop()"),
        "devtools" => return open_devtools(&app, &space),
        _ => return Err(format!("알 수 없는 동작: {action}")),
    }
    .map_err(|e| e.to_string())
}

/// GET on the browser's own debugging server (127.0.0.1 only).
fn debug_get(port: u16, path: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(3))).map_err(|e| e.to_string())?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    // The server may keep the connection open, so read as much as Content-Length says.
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
            if len.is_some_and(|n| data.len() >= end + 4 + n) {
                return Ok(String::from_utf8_lossy(&data[end + 4..end + 4 + len.unwrap()]).into_owned());
            }
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) => return Err(e.to_string()),
        }
    }
    let text = String::from_utf8_lossy(&data);
    Ok(text.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
}

/// The developer tools for the active tab, in a window of their own. The tab's browser serves
/// them itself on its debugging port, so Pado's own window never needs developer tools turned on
/// in release builds. The window shows nothing else.
fn open_devtools(app: &AppHandle, space: &str) -> Result<(), String> {
    let (port, tab_url) = {
        let all = app.state::<Browsers>();
        let all = all.spaces.lock().unwrap();
        let b = all.get(space).ok_or("브라우저가 없어요")?;
        let url = b.tabs.iter().find(|t| Some(&t.id) == b.active.as_ref()).map(|t| t.url.clone()).unwrap_or_default();
        (b.port, url)
    };
    let targets: Vec<serde_json::Value> = serde_json::from_str(&debug_get(port, "/json/list")?).map_err(|e| e.to_string())?;
    let pages: Vec<_> = targets.iter().filter(|t| t["type"] == "page").collect();
    // Tabs can't be matched to targets by id from here; the address tells them apart.
    let target = pages.iter().find(|t| t["url"] == tab_url.as_str()).or(pages.first()).ok_or("열린 페이지가 없어요")?;
    let id = target["id"].as_str().ok_or("페이지를 찾지 못했어요")?;
    let url: Url = format!("http://127.0.0.1:{port}/devtools/inspector.html?ws=127.0.0.1:{port}/devtools/page/{id}").parse().map_err(|_| "주소 오류")?;
    let label = format!("devtools-{space}");
    if let Some(old) = app.get_webview_window(&label) {
        let _ = old.close();
    }
    let title = target["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(&tab_url).to_string();
    tauri::WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title(format!("개발자 도구 — {title}"))
        .inner_size(1100.0, 720.0)
        .on_navigation(move |u| u.host_str() == Some("127.0.0.1") && u.port() == Some(port))
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Shows a finished download in Explorer. Only files in the Downloads folder.
#[tauri::command]
pub async fn browser_reveal(path: String) -> Result<(), String> {
    let dir = dirs_downloads().ok_or("다운로드 폴더가 없어요")?;
    if !crate::fs::inside(&dir, std::path::Path::new(&path)) {
        return Err("다운로드 폴더 밖의 파일이에요".into());
    }
    crate::lsp::hidden_command("explorer").arg(format!("/select,{path}")).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Closes the space's browser: every tab (the browser process ends with the last one) and its
/// developer tools window.
pub fn close(app: &AppHandle, space: &str) {
    crate::gate::close_space(app, space);
    if let Some(w) = app.get_webview_window(&format!("devtools-{space}")) {
        let _ = w.close();
    }
    let tabs = app.state::<Browsers>().spaces.lock().unwrap().remove(space).map(|b| b.tabs).unwrap_or_default();
    for t in tabs {
        if let Some(w) = app.get_webview(&t.id) {
            let _ = w.close();
        }
    }
}
