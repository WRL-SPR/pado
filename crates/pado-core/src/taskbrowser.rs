//! A task's browser as a window of its own: the system's Edge started by Pado with the task's
//! own profile and a DevTools port on 127.0.0.1. The agent's browser tool attaches to that port
//! each turn, so the pages a task has open stay open between turns, and the user can watch and
//! take over in the window.
//!
//! For a shell that has no browser view of its own (the native app). The old shell shows its
//! task browsers inside its window instead (src-tauri/src/browser.rs).
//!
//! A browser is known by its port, not by the process Pado started: Edge hands over to another
//! process of its own and the one that was started ends at once. Whether a browser is still there
//! is whether its port answers, and closing it means closing whichever Edge process listens there.
//!
//! Bounded: at most [`MAX_OPEN`] at once, each a browser process of its own. A browser belongs
//! to its task and is closed with it, and all are closed when the shell ends. The profile stays
//! on disk under `browser/<task>` and is cleared by the storage rules (storage.rs).
use crate::Host;
use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many task browsers may be open at once.
pub const MAX_OPEN: usize = 6;

/// The task browsers open now, by task: each one's DevTools port. Cloning gives another handle
/// to the same set.
#[derive(Default, Clone)]
pub struct Browsers(Arc<Mutex<HashMap<String, u16>>>);

/// The system's Edge, where Windows installs it.
pub fn edge() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join("Microsoft").join("Edge").join("Application").join("msedge.exe"))
        .find(|path| path.is_file())
}

/// The browser's arguments: its own profile, a DevTools port only this computer can reach, and
/// nothing fetched in the background that the storage rules would have to clear again.
fn args(profile: &std::path::Path, port: u16) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        format!("--remote-debugging-port={port}"),
        format!("--remote-allow-origins=http://127.0.0.1:{port}"),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-component-update".into(),
        // Never the user's account. Without these, Edge signs a new profile in with the Windows
        // account by itself and syncs it: on 2026-11-15 a fresh task profile held the user's 90
        // saved passwords, 607 history entries and favourites. `msImplicitSignin` stops the
        // sign-in (`msEdgeImplicitSignin` does not); `--disable-sync` stops syncing should one
        // happen anyway.
        "--disable-features=msImplicitSignin".into(),
        "--disable-sync".into(),
        // The window is often behind Pado's. A browser that stops drawing when it is covered
        // never tells the tool a button has settled, and every click then times out.
        "--disable-backgrounding-occluded-windows".into(),
        "--disable-renderer-backgrounding".into(),
        "--disable-background-timer-throttling".into(),
        "about:blank".into(),
    ]
}

fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).is_ok()
}

/// The DevTools port of a task's browser, starting the browser when it isn't running (or was
/// closed by the user). Waits for it to answer: call off the UI thread.
pub fn ensure(host: &dyn Host, browsers: &Browsers, space: &str) -> Result<u16, String> {
    crate::space::check_id(space)?;
    let mut open = browsers.0.lock().unwrap();
    if let Some(port) = open.get(space).copied() {
        // Still answering: the same browser, with its pages as they were.
        if answers(port) {
            return Ok(port);
        }
        open.remove(space);
    }
    // Ones the user closed no longer count.
    open.retain(|_, port| answers(*port));
    if open.len() >= MAX_OPEN {
        return Err(format!("작업 브라우저가 이미 {MAX_OPEN}개 열려 있어요. 쓰지 않는 작업의 브라우저 창을 닫아 주세요"));
    }
    let program = edge().ok_or("Microsoft Edge를 찾지 못했어요. 작업 브라우저는 Edge로 띄워요")?;
    let profile = crate::space::browser_dir(host, Some(space))?.join("profile");
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    // A port nobody is using right now; the browser takes it a moment later.
    let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    // The new window takes the keyboard from whatever had it; given back below.
    #[cfg(windows)]
    let had_focus = win::foreground();
    // What is started here hands over to the browser proper and ends; it is not kept.
    std::process::Command::new(program).args(args(&profile, port)).spawn().map_err(|e| format!("브라우저를 띄우지 못했어요: {e}"))?;
    let start = Instant::now();
    while !answers(port) {
        if start.elapsed() > Duration::from_secs(20) {
            return Err("브라우저가 준비되지 않았어요. 같은 프로필의 Edge 창이 이미 떠 있으면 닫고 다시 해 주세요".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    open.insert(space.to_string(), port);
    // The agent's cursor in its pages, for as long as this browser lives.
    #[cfg(feature = "cdp")]
    crate::agentcursor::watch(port);
    // Beside Pado's window, and the keyboard back with Pado when it had it: the agent opening a
    // browser doesn't take the user's typing away.
    #[cfg(windows)]
    if let Some(window) = edge_on(port).and_then(|pid| win::wait_for_window(pid, Duration::from_secs(3))) {
        if let Some((own, frame, screen)) = win::own_window() {
            win::place(window, beside(frame, screen), false);
            if had_focus == Some(own) {
                win::focus(own);
            }
        }
    }
    Ok(port)
}

/// A rectangle on the screen, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Where a task browser goes beside Pado's window (`window`) on its screen's work area: in the
/// free room to its right or left when there is enough, otherwise over the left part of Pado's
/// window, so the task panel on its right, where the conversation is, stays in view.
pub fn beside(window: Rect, screen: Rect) -> Rect {
    const NARROWEST: i32 = 480;
    const WIDEST: i32 = 1100;
    let top = window.y.max(screen.y);
    let height = (window.y + window.height).min(screen.y + screen.height) - top;
    let right = screen.x + screen.width - (window.x + window.width);
    let left = window.x - screen.x;
    if right >= NARROWEST {
        return Rect { x: window.x + window.width, y: top, width: right.min(WIDEST), height };
    }
    if left >= NARROWEST {
        let width = left.min(WIDEST);
        return Rect { x: window.x - width, y: top, width, height };
    }
    let x = window.x.max(screen.x);
    let width = (window.width * 11 / 20).max(NARROWEST).min(screen.x + screen.width - x);
    Rect { x, y: top, width, height }
}

/// Brings a task's open browser window forward beside Pado's window. For the user's own click
/// (the keyboard is Pado's then, so Windows lets it hand it over).
pub fn show(browsers: &Browsers, space: &str) -> Result<(), String> {
    let port = browsers.0.lock().unwrap().get(space).copied().filter(|port| answers(*port)).ok_or("이 작업의 브라우저 창이 닫혀 있어요. 에이전트가 브라우저를 쓰면 다시 열려요")?;
    #[cfg(windows)]
    {
        let window = edge_on(port).and_then(|pid| win::wait_for_window(pid, Duration::from_millis(500))).ok_or("브라우저 창을 찾지 못했어요")?;
        if let Some((_, frame, screen)) = win::own_window() {
            win::place(window, beside(frame, screen), true);
        }
        win::focus(window);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        Err("이 운영체제에서는 아직 창을 가져오지 못해요".into())
    }
}

/// Windows' own window calls, for placing a task browser and handing the keyboard back.
#[cfg(windows)]
mod win {
    use super::Rect;
    use std::time::{Duration, Instant};

    type Hwnd = isize;
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct WinRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct MonitorInfo {
        size: u32,
        monitor: WinRect,
        work: WinRect,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(each: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
        fn GetWindowThreadProcessId(window: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(window: Hwnd) -> i32;
        fn IsIconic(window: Hwnd) -> i32;
        fn GetWindow(window: Hwnd, cmd: u32) -> Hwnd;
        fn GetWindowRect(window: Hwnd, rect: *mut WinRect) -> i32;
        fn MonitorFromWindow(window: Hwnd, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
        fn SetWindowPos(window: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn ShowWindow(window: Hwnd, cmd: i32) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn SetForegroundWindow(window: Hwnd) -> i32;
    }
    const GW_OWNER: u32 = 4;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SW_RESTORE: i32 = 9;

    fn rect_of(window: Hwnd) -> Option<Rect> {
        let mut r = WinRect::default();
        // Safety: GetWindowRect writes one RECT.
        (unsafe { GetWindowRect(window, &mut r) } != 0).then(|| Rect { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top })
    }

    /// The largest visible top-level window (not owned by another) of a process.
    fn largest(pid: u32) -> Option<Hwnd> {
        struct Search {
            pid: u32,
            best: Option<(Hwnd, i64)>,
        }
        unsafe extern "system" fn each(window: Hwnd, data: isize) -> i32 {
            // Safety: `data` is the Search below, alive for the whole of EnumWindows.
            let search = unsafe { &mut *(data as *mut Search) };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            if pid == search.pid && unsafe { IsWindowVisible(window) } != 0 && unsafe { GetWindow(window, GW_OWNER) } == 0 {
                if let Some(r) = rect_of(window) {
                    let area = r.width as i64 * r.height as i64;
                    if area > 0 && search.best.is_none_or(|(_, a)| area > a) {
                        search.best = Some((window, area));
                    }
                }
            }
            1
        }
        let mut search = Search { pid, best: None };
        // Safety: the callback only reads the windows Windows hands it and writes `search`.
        unsafe { EnumWindows(each, &mut search as *mut Search as isize) };
        search.best.map(|(w, _)| w)
    }

    /// The browser's window, once it has one.
    pub fn wait_for_window(pid: u32, wait: Duration) -> Option<Hwnd> {
        let start = Instant::now();
        loop {
            if let Some(w) = largest(pid) {
                return Some(w);
            }
            if start.elapsed() > wait {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// This app's main window, its frame, and the work area of the screen it is on.
    pub fn own_window() -> Option<(Hwnd, Rect, Rect)> {
        let window = largest(std::process::id())?;
        let frame = rect_of(window)?;
        let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, monitor: WinRect::default(), work: WinRect::default(), flags: 0 };
        // Safety: the size field is set, as GetMonitorInfoW requires.
        let ok = unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info) } != 0;
        let w = info.work;
        ok.then_some((window, frame, Rect { x: w.left, y: w.top, width: w.right - w.left, height: w.bottom - w.top }))
    }

    /// Moves a window; brought to the top when `raise`, otherwise left where it is in the stack.
    /// Never activates it.
    pub fn place(window: Hwnd, r: Rect, raise: bool) {
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetWindowPos(window, 0, r.x, r.y, r.width, r.height, SWP_NOACTIVATE | if raise { 0 } else { SWP_NOZORDER });
        }
    }

    pub fn foreground() -> Option<Hwnd> {
        Some(unsafe { GetForegroundWindow() }).filter(|w| *w != 0)
    }

    pub fn focus(window: Hwnd) {
        unsafe { SetForegroundWindow(window) };
    }
}

/// GET on a browser's own DevTools server (127.0.0.1 only): its targets and its endpoint.
pub fn devtools_get(port: u16, path: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    // The server may keep the connection open, so read as much as Content-Length says.
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
            if let Some(len) = len.filter(|n| data.len() >= end + 4 + n) {
                return Ok(String::from_utf8_lossy(&data[end + 4..end + 4 + len]).into_owned());
            }
        }
        // Nothing this server sends is this large.
        if data.len() > 4 << 20 {
            return Err("DevTools answer too large".into());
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

/// A light browser for work nobody watches (a flow run): Edge without a window, with a profile of
/// its own that holds no logins, and no images fetched. It ends, and its profile is deleted, when
/// this is dropped.
pub struct Light {
    pub port: u16,
    profile: PathBuf,
}

impl Drop for Light {
    fn drop(&mut self) {
        end(self.port);
        // The browser lets go of its files a moment after it ends.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}

/// What the light browser adds to a task browser's arguments.
fn light_args(profile: &std::path::Path, port: u16) -> Vec<String> {
    let mut list = args(profile, port);
    let page = list.pop();
    list.extend(["--headless=new", "--blink-settings=imagesEnabled=false", "--mute-audio", "--disable-extensions"].map(String::from));
    list.extend(page);
    list
}

/// Starts a light browser for a task. One at a time for a task: a profile left by a run that
/// was cut off is cleared first. Waits for it to answer: call off the UI thread.
pub fn light(host: &dyn Host, space: &str) -> Result<Light, String> {
    crate::space::check_id(space)?;
    let program = edge().ok_or("Microsoft Edge를 찾지 못했어요. 가벼운 브라우저는 Edge로 띄워요")?;
    let profile = crate::space::browser_dir(host, Some(space))?.join("light");
    if profile.exists() && std::fs::remove_dir_all(&profile).is_err() {
        return Err("이 작업의 가벼운 브라우저가 아직 돌고 있어요. 끝난 뒤에 다시 해 주세요".into());
    }
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    std::process::Command::new(program).args(light_args(&profile, port)).spawn().map_err(|e| format!("브라우저를 띄우지 못했어요: {e}"))?;
    // From here on, dropping this ends the browser and clears the profile.
    let light = Light { port, profile };
    let start = Instant::now();
    while !answers(port) {
        if start.elapsed() > Duration::from_secs(20) {
            return Err("가벼운 브라우저가 준비되지 않았어요".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(light)
}

/// The process listening on a local port, when it is Edge. Never anything else: this is what
/// gets closed.
#[cfg(windows)]
fn edge_on(port: u16) -> Option<u32> {
    let out = crate::proc::hidden_command("netstat").args(["-ano", "-p", "TCP"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let pid = text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let (_, local, _, state, pid) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        (local == format!("127.0.0.1:{port}") && state.eq_ignore_ascii_case("LISTENING")).then(|| pid.parse::<u32>().ok()).flatten()
    })?;
    let named = crate::proc::hidden_command("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).output().ok()?;
    String::from_utf8_lossy(&named.stdout).to_ascii_lowercase().contains("msedge.exe").then_some(pid)
}

/// Ends the browser on a port and the processes it started.
fn end(port: u16) {
    #[cfg(windows)]
    if let Some(pid) = edge_on(port) {
        let _ = crate::proc::hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }
    #[cfg(not(windows))]
    let _ = port;
}

/// Closes a task's browser, when it has one open.
pub fn close(browsers: &Browsers, space: &str) {
    let gone = browsers.0.lock().unwrap().remove(space);
    if let Some(port) = gone {
        end(port);
    }
}

/// Closes every task browser: the shell is ending.
pub fn close_all(browsers: &Browsers) {
    let all: Vec<u16> = browsers.0.lock().unwrap().drain().map(|(_, port)| port).collect();
    for port in all {
        end(port);
    }
}

/// The DevTools port of a task's browser when it is open and answering; never starts one.
pub fn port(browsers: &Browsers, space: &str) -> Option<u16> {
    browsers.0.lock().unwrap().get(space).copied().filter(|port| answers(*port))
}

/// Which tasks have a browser open.
pub fn open(browsers: &Browsers) -> Vec<String> {
    browsers.0.lock().unwrap().keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_browser_is_reached_only_from_this_computer_with_its_own_profile() {
        let list = args(std::path::Path::new("C:/data/browser/t1/profile"), 9333);
        assert!(list.contains(&"--remote-debugging-port=9333".to_string()) && list.contains(&"--remote-allow-origins=http://127.0.0.1:9333".to_string()));
        assert!(list[0].starts_with("--user-data-dir=") && list[0].ends_with("profile"));
        // Never reachable from another computer, and nothing fetched behind the user's back.
        assert!(!list.iter().any(|a| a.contains("remote-debugging-address")) && list.contains(&"--disable-component-update".to_string()));
        // It keeps drawing while another window covers it.
        assert!(list.contains(&"--disable-backgrounding-occluded-windows".to_string()));
        // Never signed in to the user's account, never syncing it.
        assert!(list.contains(&"--disable-features=msImplicitSignin".to_string()) && list.contains(&"--disable-sync".to_string()));
        // The light one has no window and fetches no images; the page to open stays last.
        let light = light_args(std::path::Path::new("C:/data/browser/t1/light"), 9334);
        assert!(light.contains(&"--headless=new".to_string()) && light.contains(&"--blink-settings=imagesEnabled=false".to_string()) && light.contains(&"--remote-debugging-port=9334".to_string()));
        assert_eq!(light.last().map(String::as_str), Some("about:blank"));
        assert!(super::light(&crate::DirHost(std::env::temp_dir()), "../x").is_err());
        // A task's name can't lead out of the browsers' folder, and nothing is started for one that tries.
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-taskbrowser-{}", std::process::id())));
        let browsers = Browsers::default();
        assert!(ensure(&host, &browsers, "../x").is_err() && open(&browsers).is_empty());
        close(&browsers, "nothing");
        close_all(&browsers);
    }

    #[test]
    fn a_task_browser_goes_beside_pado() {
        let screen = Rect { x: 0, y: 0, width: 2560, height: 1400 };
        // Room on the right: it goes there, as tall as Pado's window.
        let small = Rect { x: 100, y: 50, width: 1400, height: 1000 };
        assert_eq!(beside(small, screen), Rect { x: 1500, y: 50, width: 1060, height: 1000 });
        // Room on the left only.
        let right = Rect { x: 900, y: 0, width: 1600, height: 1400 };
        assert_eq!(beside(right, screen), Rect { x: 0, y: 0, width: 900, height: 1400 });
        // No room: over the left part of Pado, so the task panel on the right stays in view.
        let full = Rect { x: 0, y: 0, width: 2560, height: 1400 };
        assert_eq!(beside(full, screen), Rect { x: 0, y: 0, width: 1408, height: 1400 });
        // A window partly off the screen still gets a browser on it.
        let off = Rect { x: -200, y: -30, width: 2900, height: 1500 };
        let r = beside(off, screen);
        assert!(r.x >= 0 && r.y >= 0 && r.x + r.width <= 2560 && r.y + r.height <= 1400);
        assert!(show(&Browsers::default(), "none").is_err());
    }

    /// Starts a real task browser and waits: its new profile must hold no account and nothing
    /// synced from the user's own Edge. Opens a window, so not run by default.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn a_task_browser_never_signs_in_to_the_users_account() {
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-signin-{}", std::process::id())));
        let browsers = Browsers::default();
        ensure(&host, &browsers, "signin-test").unwrap();
        std::thread::sleep(Duration::from_secs(25));
        let default = crate::space::browser_dir(&host, Some("signin-test")).unwrap().join("profile").join("Default");
        let prefs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(default.join("Preferences")).unwrap()).unwrap();
        let accounts = prefs["account_info"].as_array().map(|a| a.len()).unwrap_or(0);
        let bookmarks = std::fs::read_to_string(default.join("Bookmarks")).unwrap_or_default();
        close(&browsers, "signin-test");
        std::thread::sleep(Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&host.0);
        assert_eq!(accounts, 0, "the task browser signed in to an account");
        assert!(!bookmarks.contains("\"type\": \"url\""), "the task browser has synced favourites");
    }

    #[cfg(windows)]
    #[test]
    fn only_edge_is_ever_closed() {
        // Something else listening on a port (this test) is not Edge, so it is left alone.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(edge_on(port), None);
        end(port);
        assert!(listener.local_addr().is_ok() && answers(port));
        // A browser the user closed is forgotten rather than counted.
        let browsers = Browsers::default();
        drop(listener);
        browsers.0.lock().unwrap().insert("gone".into(), port);
        close(&browsers, "gone");
        assert!(open(&browsers).is_empty());
    }
}
