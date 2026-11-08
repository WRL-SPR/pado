//! Lending a login to a task, site by site (the idea comes from Ego Lite, built Pado's way). The
//! user signs in to sites in Pado's personal browser: a window with a profile of its own that is
//! never deleted and has no DevTools port, so no agent can drive it. When the user lends a site to a
//! task, that site's cookies are copied from the personal profile into the task's browser (and its
//! light browsers); nothing goes back the other way. Cookies of the user's Chrome or Edge are never
//! read. On a lent site the gate always asks before submitting, paying or deleting (gate.rs).
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};

const PERSONAL: &str = "personal-browser";

/// One cookie as plain data, to carry it from one profile to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    /// Seconds since 1970; none for a session cookie.
    expires: Option<f64>,
    http_only: bool,
    secure: bool,
    same_site: i32,
}

/// Sites lent to each task, with the cookies copied for them (to take them back).
#[derive(Default)]
pub struct Logins {
    lent: Mutex<HashMap<(String, String), Vec<Cookie>>>,
}

/// Second-level names under which sites register (so "shop.co.kr" is the site, not "co.kr").
const SHARED_SUFFIXES: &[&str] = &[
    "co.kr", "or.kr", "go.kr", "ac.kr", "ne.kr", "re.kr", "pe.kr", "co.uk", "org.uk", "ac.uk", "co.jp", "ne.jp", "or.jp", "com.au", "com.cn", "com.tw", "com.br",
];

/// The site a host belongs to: its last two labels, three under a shared suffix.
pub fn site_of(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') || !host.contains('.') {
        return host;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let two = labels[labels.len() - 2..].join(".");
    let keep = if SHARED_SUFFIXES.contains(&two.as_str()) { 3 } else { 2 };
    labels[labels.len().saturating_sub(keep)..].join(".")
}

/// Whether `host` is on a site lent to task `space`.
pub fn is_lent(app: &AppHandle, space: &str, host: &str) -> bool {
    let site = site_of(host);
    app.try_state::<Logins>().is_some_and(|l| l.lent.lock().unwrap().contains_key(&(space.to_string(), site)))
}

/// The personal browser window, made the first time (hidden unless `show`).
fn personal(app: &AppHandle, show: bool, url: Option<Url>) -> Result<tauri::WebviewWindow, String> {
    if let Some(w) = app.get_webview_window(PERSONAL) {
        if let Some(url) = url {
            w.navigate(url).map_err(|e| e.to_string())?;
        }
        if show {
            let _ = w.show();
            let _ = w.set_focus();
        }
        return Ok(w);
    }
    let dir = crate::agent::browser_dir(app, Some("personal"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let start = url.unwrap_or_else(|| "about:blank".parse().unwrap());
    WebviewWindowBuilder::new(app, PERSONAL, WebviewUrl::External(start))
        .title("Pado 개인 브라우저 — 여기서 로그인한 사이트만 작업에 빌려줄 수 있어요")
        .inner_size(1100.0, 760.0)
        .visible(show)
        .data_directory(dir.join("profile"))
        // No DevTools port: nothing but the user drives this browser.
        .additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection")
        .devtools(false)
        .on_navigation(|url| crate::browser::allowed(url))
        // Sign-in pop-ups (OAuth) need a window of their own that can talk back to the page.
        .on_new_window(|url, _| if crate::browser::allowed(&url) { NewWindowResponse::Allow } else { NewWindowResponse::Deny })
        .build()
        .map_err(|e| e.to_string())
        .inspect(|_| {
            // It goes when Pado's window goes, so Pado doesn't stay running behind it.
            if let Some(main) = app.get_window("main") {
                let app = app.clone();
                main.on_window_event(move |e| {
                    if matches!(e, tauri::WindowEvent::Destroyed) {
                        if let Some(w) = app.get_webview_window(PERSONAL) {
                            let _ = w.destroy();
                        }
                    }
                });
            }
        })
}

/// Addresses whose cookies make up a site's login: the host itself and the site's root.
fn site_uris(host: &str) -> Vec<String> {
    let site = site_of(host);
    let mut uris = vec![format!("https://{host}/")];
    if site != host {
        uris.push(format!("https://{site}/"));
    }
    uris
}

#[cfg(windows)]
fn cookie_manager(p: &tauri::webview::PlatformWebview) -> windows::core::Result<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CookieManager> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
    use windows::core::Interface;
    unsafe { p.controller().CoreWebView2()?.cast::<ICoreWebView2_2>()?.CookieManager() }
}

/// The cookies a profile would send to `uris`, without duplicates.
#[cfg(windows)]
fn read_cookies(webview: &tauri::Webview, uris: Vec<String>) -> Result<Vec<Cookie>, String> {
    use webview2_com::{take_pwstr, GetCookiesCompletedHandler};
    use windows::core::{BOOL, HSTRING, PWSTR};
    let (tx, rx) = mpsc::channel::<Vec<Cookie>>();
    let n = uris.len();
    webview
        .with_webview(move |p| unsafe {
            let Ok(manager) = cookie_manager(&p) else { return };
            for uri in uris {
                let tx = tx.clone();
                let handler = GetCookiesCompletedHandler::create(Box::new(move |_, list| {
                    let mut out = Vec::new();
                    if let Some(list) = list {
                        let mut count = 0u32;
                        list.Count(&mut count)?;
                        for i in 0..count {
                            let c = list.GetValueAtIndex(i)?;
                            let text = |f: &dyn Fn(*mut PWSTR) -> windows::core::Result<()>| {
                                let mut s = PWSTR::null();
                                f(&mut s).map(|_| take_pwstr(s))
                            };
                            let (mut expires, mut session, mut http_only, mut secure) = (0f64, BOOL::default(), BOOL::default(), BOOL::default());
                            let mut same_site = Default::default();
                            c.Expires(&mut expires)?;
                            c.IsSession(&mut session)?;
                            c.IsHttpOnly(&mut http_only)?;
                            c.IsSecure(&mut secure)?;
                            c.SameSite(&mut same_site)?;
                            out.push(Cookie {
                                name: text(&|s| c.Name(s))?,
                                value: text(&|s| c.Value(s))?,
                                domain: text(&|s| c.Domain(s))?,
                                path: text(&|s| c.Path(s))?,
                                expires: (!session.as_bool()).then_some(expires),
                                http_only: http_only.as_bool(),
                                secure: secure.as_bool(),
                                same_site: same_site.0,
                            });
                        }
                    }
                    let _ = tx.send(out);
                    Ok(())
                }));
                let _ = manager.GetCookies(&HSTRING::from(uri), &handler);
            }
        })
        .map_err(|e| e.to_string())?;
    let mut all: Vec<Cookie> = Vec::new();
    for _ in 0..n {
        let got = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "개인 브라우저에서 쿠키를 읽지 못했어요".to_string())?;
        for c in got {
            if !all.iter().any(|a| a.name == c.name && a.domain == c.domain && a.path == c.path) {
                all.push(c);
            }
        }
    }
    Ok(all)
}

/// Puts `cookies` into a profile (`add`), or deletes them from it.
#[cfg(windows)]
fn write_cookies(webview: &tauri::Webview, cookies: Vec<Cookie>, add: bool) -> Result<(), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_COOKIE_SAME_SITE_KIND;
    use windows::core::HSTRING;
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    webview
        .with_webview(move |p| unsafe {
            let result = (|| -> windows::core::Result<()> {
                let manager = cookie_manager(&p)?;
                for c in &cookies {
                    let (name, domain, path) = (HSTRING::from(&c.name), HSTRING::from(&c.domain), HSTRING::from(&c.path));
                    if !add {
                        manager.DeleteCookiesWithDomainAndPath(&name, &domain, &path)?;
                        continue;
                    }
                    let made = manager.CreateCookie(&name, &HSTRING::from(&c.value), &domain, &path)?;
                    if let Some(e) = c.expires {
                        made.SetExpires(e)?;
                    }
                    made.SetIsHttpOnly(c.http_only)?;
                    made.SetIsSecure(c.secure)?;
                    made.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND(c.same_site))?;
                    manager.AddOrUpdateCookie(&made)?;
                }
                Ok(())
            })();
            let _ = tx.send(result.map_err(|e| e.to_string()));
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "작업 브라우저에 쿠키를 넣지 못했어요".to_string())?
}

#[cfg(not(windows))]
fn read_cookies(_: &tauri::Webview, _: Vec<String>) -> Result<Vec<Cookie>, String> {
    Err("로그인 빌려주기는 아직 Windows에서만 돼요".into())
}
#[cfg(not(windows))]
fn write_cookies(_: &tauri::Webview, _: Vec<Cookie>, _: bool) -> Result<(), String> {
    Err("로그인 빌려주기는 아직 Windows에서만 돼요".into())
}

/// The task's browser profiles: one tab of its Pado browser (all tabs share a profile) and its
/// light browsers.
fn task_views(app: &AppHandle, space: &str) -> Result<Vec<tauri::Webview>, String> {
    crate::browser::ensure(app, space)?;
    let mut views = vec![crate::browser::active(app, space)?];
    views.extend(crate::lite::views(app, space));
    Ok(views)
}

/// Gives a light browser that just started the logins lent to its task.
pub fn give_lent(app: &AppHandle, space: &str, webview: &tauri::Webview) {
    let cookies: Vec<Cookie> = {
        let Some(l) = app.try_state::<Logins>() else { return };
        let all = l.lent.lock().unwrap();
        all.iter().filter(|((s, _), _)| s == space).flat_map(|(_, c)| c.clone()).collect()
    };
    if !cookies.is_empty() {
        let _ = write_cookies(webview, cookies, true);
    }
}

/// The task's space is closing: its loans end (its profiles are deleted with it).
pub fn close(app: &AppHandle, space: &str) {
    app.state::<Logins>().lent.lock().unwrap().retain(|(s, _), _| s != space);
}

fn host_from(url: &str) -> Result<(Url, String), String> {
    let url: Url = url.parse().map_err(|_| "주소가 올바르지 않아요".to_string())?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if !matches!(url.scheme(), "http" | "https") || host.is_empty() || !crate::browser::allowed(&url) {
        return Err("이 주소의 로그인은 빌려줄 수 없어요".into());
    }
    Ok((url, host))
}

/// Opens Pado's personal browser at the site of `url`, for the user to sign in there.
#[tauri::command]
pub async fn login_open(app: AppHandle, url: String) -> Result<(), String> {
    let (_, host) = host_from(&url)?;
    let start: Url = format!("https://{host}/").parse().map_err(|_| "주소가 올바르지 않아요".to_string())?;
    personal(&app, true, Some(start)).map(|_| ())
}

#[derive(Serialize)]
pub struct Lent {
    site: String,
    cookies: usize,
}

/// Lends the personal browser's login on the site of `url` to task `space`.
#[tauri::command]
pub async fn login_lend(app: AppHandle, space: String, url: String) -> Result<Lent, String> {
    crate::space::check_open(&app, &space)?;
    let (_, host) = host_from(&url)?;
    let site = site_of(&host);
    // Opened hidden just to read it, it closes again afterwards.
    let hidden = app.get_webview_window(PERSONAL).is_none();
    let window = personal(&app, false, None)?;
    let source = app.get_webview(PERSONAL).ok_or("개인 브라우저를 열지 못했어요")?;
    let cookies = read_cookies(&source, site_uris(&host));
    if hidden {
        let _ = window.destroy();
    }
    let cookies = cookies?;
    if cookies.is_empty() {
        return Err(format!("개인 브라우저에 {site} 로그인이 없어요. 먼저 개인 브라우저에서 로그인해 주세요."));
    }
    for view in task_views(&app, &space)? {
        write_cookies(&view, cookies.clone(), true)?;
    }
    let count = cookies.len();
    app.state::<Logins>().lent.lock().unwrap().insert((space, site.clone()), cookies);
    Ok(Lent { site, cookies: count })
}

/// Takes a lent login back: its cookies leave the task's browsers.
#[tauri::command]
pub async fn login_take_back(app: AppHandle, space: String, site: String) -> Result<(), String> {
    let cookies = app.state::<Logins>().lent.lock().unwrap().remove(&(space.clone(), site));
    if let Some(cookies) = cookies {
        for view in task_views(&app, &space)? {
            write_cookies(&view, cookies.clone(), false)?;
        }
    }
    Ok(())
}

/// The sites lent to task `space`.
#[tauri::command]
pub fn login_lent(app: AppHandle, space: String) -> Vec<String> {
    let mut sites: Vec<String> = app.state::<Logins>().lent.lock().unwrap().keys().filter(|(s, _)| *s == space).map(|(_, site)| site.clone()).collect();
    sites.sort();
    sites
}

#[cfg(test)]
mod tests {
    use super::{site_of, site_uris};

    #[test]
    fn sites_of_hosts() {
        assert_eq!(site_of("www.github.com"), "github.com");
        assert_eq!(site_of("accounts.google.com"), "google.com");
        assert_eq!(site_of("shop.example.co.kr"), "example.co.kr");
        assert_eq!(site_of("example.co.kr"), "example.co.kr");
        assert_eq!(site_of("localhost"), "localhost");
        assert_eq!(site_of("127.0.0.1"), "127.0.0.1");
        assert_eq!(site_of("GitHub.com."), "github.com");
    }

    #[test]
    fn asks_for_the_host_and_its_site() {
        assert_eq!(site_uris("www.github.com"), vec!["https://www.github.com/", "https://github.com/"]);
        assert_eq!(site_uris("github.com"), vec!["https://github.com/"]);
    }
}
