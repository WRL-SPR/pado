//! Light mode (the idea comes from Lightpanda, built Pado's way): Pado browsers for work nobody
//! needs to watch (replaying a flow, collecting from pages, checking several pages at once). Each is
//! a Pado browser view kept outside the window, with its own profile and so its own process, that
//! never loads images, fonts or media. Whoever uses one gets only a DevTools port on 127.0.0.1, so
//! a lighter engine of Pado's own (docs/pado-engine-plan.md) can later take its place behind that
//! same port. They belong to a task's space and close, profiles deleted, with it.
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl};

/// Light browsers one task may run at once; each is a browser process of its own.
const MAX_PER_SPACE: usize = 3;

#[derive(Clone, Serialize)]
pub struct Lite {
    id: String,
    pub port: u16,
}

#[derive(Default)]
pub struct Lites {
    spaces: Mutex<HashMap<String, (u32, Vec<Lite>)>>,
}

/// The browser's arguments. Replacing them drops Tauri's defaults, so those are repeated here.
fn browser_args(port: u16) -> String {
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-component-update --remote-debugging-port={port} --remote-allow-origins=http://127.0.0.1:{port} \
         --mute-audio --autoplay-policy=user-gesture-required --disable-background-timer-throttling --disable-renderer-backgrounding"
    )
}

/// Starts a light browser for space `space` on about:blank; returns it with its DevTools port.
pub fn start(app: &AppHandle, space: &str) -> Result<Lite, String> {
    crate::space::check_open(app, space)?;
    let port = crate::browser::free_port()?;
    // Its place is taken before the slow part, so starts at the same moment can't pass the limit.
    let (n, lite) = {
        let all = app.state::<Lites>();
        let mut all = all.spaces.lock().unwrap();
        let (next, list) = all.entry(space.to_string()).or_default();
        if list.len() >= MAX_PER_SPACE {
            return Err(format!("가벼운 브라우저는 작업마다 {MAX_PER_SPACE}개까지 띄울 수 있어요"));
        }
        *next += 1;
        let lite = Lite { id: format!("lite-{space}-{next}"), port };
        list.push(lite.clone());
        (*next, lite)
    };
    open(app, space, n, &lite).inspect_err(|_| stop(app, space, &lite.id))?;
    Ok(lite)
}

fn open(app: &AppHandle, space: &str, n: u32, lite: &Lite) -> Result<(), String> {
    let (id, port) = (&lite.id, lite.port);
    let window = app.get_window("main").ok_or("Pado 창을 찾을 수 없어요")?;
    // Inside the space's browser folder, so it goes with the space.
    let dir = crate::agent::browser_dir(app, Some(space))?.join(format!("lite-{n}"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let builder = WebviewBuilder::new(id, WebviewUrl::External("about:blank".parse().unwrap()))
        .data_directory(dir)
        .additional_browser_args(&browser_args(port))
        .devtools(false)
        // The same pages as the Pado browser: the web, nothing of Pado's own.
        .on_navigation(|url| crate::browser::allowed(url))
        .on_new_window(|_, _| NewWindowResponse::Deny);
    // Outside the window but shown, as the Pado browser keeps its background tabs: a hidden page
    // stops drawing, and automation waits for drawing.
    let webview = window.add_child(builder, LogicalPosition::new(-20000.0, 0.0), LogicalSize::new(1280.0, 800.0)).map_err(|e| e.to_string())?;
    block_heavy(&webview);
    crate::login::give_lent(app, space, &webview);
    Ok(())
}

/// Images, fonts and media are answered with an empty 403 before they are fetched.
#[cfg(windows)]
fn block_heavy(webview: &tauri::Webview) {
    let _ = webview.with_webview(|platform| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use webview2_com::WebResourceRequestedEventHandler;
        use windows::core::{Interface, HSTRING};
        let Ok(core) = platform.controller().CoreWebView2() else { return };
        let Ok(env) = core.cast::<ICoreWebView2_2>().and_then(|c| c.Environment()) else { return };
        for kind in [COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA] {
            let _ = core.AddWebResourceRequestedFilter(&HSTRING::from("*"), kind);
        }
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let empty = env.CreateWebResourceResponse(None::<&windows::Win32::System::Com::IStream>, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                args.SetResponse(&empty)?;
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = core.add_WebResourceRequested(&handler, &mut token);
    });
}
#[cfg(not(windows))]
fn block_heavy(_: &tauri::Webview) {}

/// Closes one light browser of a space.
pub fn stop(app: &AppHandle, space: &str, id: &str) {
    let found = {
        let all = app.state::<Lites>();
        let mut all = all.spaces.lock().unwrap();
        all.get_mut(space).and_then(|(_, list)| list.iter().position(|l| l.id == id).map(|i| list.remove(i)))
    };
    if let Some(w) = found.and_then(|l| app.get_webview(&l.id)) {
        let _ = w.close();
    }
}

/// The views of a space's light browsers.
pub fn views(app: &AppHandle, space: &str) -> Vec<tauri::Webview> {
    let ids: Vec<String> = app.state::<Lites>().spaces.lock().unwrap().get(space).map(|(_, l)| l.iter().map(|l| l.id.clone()).collect()).unwrap_or_default();
    ids.iter().filter_map(|id| app.get_webview(id)).collect()
}

/// A light browser that closes when this is dropped.
pub struct Borrowed {
    app: AppHandle,
    space: String,
    pub lite: Lite,
}

impl Drop for Borrowed {
    fn drop(&mut self) {
        stop(&self.app, &self.space, &self.lite.id);
    }
}

/// A light browser for one job, opened at `url` (when it is one the browser may open), closed
/// when the job lets go of it.
pub fn borrow(app: &AppHandle, space: &str, url: &str) -> Result<Borrowed, String> {
    let lite = start(app, space)?;
    let borrowed = Borrowed { app: app.clone(), space: space.to_string(), lite };
    if let Some(url) = url.parse().ok().filter(crate::browser::allowed) {
        if let Some(w) = app.get_webview(&borrowed.lite.id) {
            w.navigate(url).map_err(|e| e.to_string())?;
        }
    }
    Ok(borrowed)
}

/// Closes every light browser of a space (its profiles are deleted with the space's browser folder).
pub fn close(app: &AppHandle, space: &str) {
    let list = app.state::<Lites>().spaces.lock().unwrap().remove(space).map(|(_, l)| l).unwrap_or_default();
    for l in list {
        if let Some(w) = app.get_webview(&l.id) {
            let _ = w.close();
        }
    }
}

#[tauri::command]
pub async fn lite_start(app: AppHandle, space: String) -> Result<Lite, String> {
    start(&app, &space)
}

#[tauri::command]
pub async fn lite_stop(app: AppHandle, space: String, id: String) {
    stop(&app, &space, &id);
}

#[cfg(test)]
mod tests {
    use super::browser_args;

    #[test]
    fn debugging_port_only_for_itself() {
        let args = browser_args(9333);
        assert!(args.contains("--remote-debugging-port=9333"));
        assert!(args.contains("--remote-allow-origins=http://127.0.0.1:9333 "));
        assert!(!args.contains("--remote-debugging-address"));
    }
}
