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
    Ok(port)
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
    list.extend(["--headless=new", "--blink-settings=imagesEnabled=false", "--mute-audio", "--disable-extensions", "--disable-sync"].map(String::from));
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
