//! A task's browser as a window of its own: the system's Edge started by Pado with the task's
//! own profile. The agent's browser tool attaches to it each turn, so the pages a task has open
//! stay open between turns, and the user can watch and take over in the window.
//!
//! For a shell that has no browser view of its own (the native app). The old shell shows its
//! task browsers inside its window instead (src-tauri/src/browser.rs).
//!
//! No DevTools port: a port on 127.0.0.1 has no password, and any program on the computer, another
//! Windows user's among them, could read the logins lent to the task there. Edge's DevTools are on
//! a pipe only Pado holds (`--remote-debugging-pipe`), and Pado relays them on a local WebSocket
//! whose address holds a random token ([`relay`]): `ws://127.0.0.1:<port>/devtools/browser/<token>`.
//! Only what Pado hands that address to can attach: the agent's browser tool (as a secret), a
//! flow run, and Pado itself. Each gets a browser session of its own, so their calls and pages
//! don't mix.
//!
//! A browser is known by the process Pado started, which holds the pipe: it is there while that
//! process runs, and closing it means ending that process.
//!
//! Bounded: at most [`MAX_OPEN`] at once, each a browser process of its own. A browser belongs
//! to its task and is closed with it, and all are closed when the shell ends. The profile stays
//! on disk under `browser/<task>` and is cleared by the storage rules (storage.rs).
use crate::Host;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::time::Duration;

/// How many task browsers may be open at once.
pub const MAX_OPEN: usize = 6;

/// The most one DevTools message may hold. A full-page screenshot is the largest a browser sends.
pub(crate) const MESSAGE_BYTES: usize = 256 << 20;

/// The task browsers open now, by task. Cloning gives another handle to the same set.
#[derive(Default, Clone)]
pub struct Browsers(Arc<Mutex<HashMap<String, Arc<Started>>>>);

/// The system's Edge, where Windows installs it.
pub fn edge() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join("Microsoft").join("Edge").join("Application").join("msedge.exe"))
        .find(|path| path.is_file())
}

/// The browser's arguments: its own profile, DevTools on a pipe and on no port, and nothing
/// fetched in the background that the storage rules would have to clear again.
fn args(profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--remote-debugging-pipe".into(),
        // Edge otherwise starts itself again through a compatibility layer, and the process
        // holding the pipe ends at once (seen with Edge 157, 2026-11-20).
        "--edge-skip-compat-layer-relaunch".into(),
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

/// The address a task's browser is reached at, starting the browser when it isn't running (or was
/// closed by the user). Waits for it to answer: call off the UI thread.
pub fn ensure(host: &dyn Host, browsers: &Browsers, space: &str) -> Result<String, String> {
    crate::space::check_id(space)?;
    let mut open = browsers.0.lock().unwrap();
    if let Some(browser) = open.get(space) {
        // Still running: the same browser, with its pages as they were.
        if browser.alive() {
            return Ok(browser.endpoint());
        }
        open.remove(space);
    }
    // Ones the user closed no longer count.
    open.retain(|_, browser| browser.alive());
    if open.len() >= MAX_OPEN {
        return Err(format!("작업 브라우저가 이미 {MAX_OPEN}개 열려 있어요. 쓰지 않는 작업의 브라우저 창을 닫아 주세요"));
    }
    let program = edge().ok_or("Microsoft Edge를 찾지 못했어요. 작업 브라우저는 Edge로 띄워요")?;
    let profile = crate::space::browser_dir(host, Some(space))?.join("profile");
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    // The new window takes the keyboard from whatever had it; given back below.
    #[cfg(windows)]
    let had_focus = win::foreground();
    let browser = Arc::new(Started::launch(&program, &args(&profile)).map_err(|e| format!("브라우저가 준비되지 않았어요. 같은 프로필의 Edge 창이 이미 떠 있으면 닫고 다시 해 주세요 ({e})"))?);
    let endpoint = browser.endpoint();
    open.insert(space.to_string(), browser.clone());
    // The agent's cursor in its pages, for as long as this browser lives.
    #[cfg(feature = "cdp")]
    crate::agentcursor::watch(endpoint.clone());
    // Beside Pado's window, and the keyboard back with Pado when it had it: the agent opening a
    // browser doesn't take the user's typing away.
    #[cfg(windows)]
    if let Some(window) = win::wait_for_window(browser.pid(), Duration::from_secs(3)) {
        if let Some((own, frame, screen)) = win::own_window() {
            win::place(window, beside(frame, screen), false);
            if had_focus == Some(own) {
                win::focus(own);
            }
        }
    }
    Ok(endpoint)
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
    let browser = browsers.0.lock().unwrap().get(space).cloned().filter(|b| b.alive()).ok_or("이 작업의 브라우저 창이 닫혀 있어요. 에이전트가 브라우저를 쓰면 다시 열려요")?;
    #[cfg(windows)]
    {
        let window = win::wait_for_window(browser.pid(), Duration::from_millis(500)).ok_or("브라우저 창을 찾지 못했어요")?;
        if let Some((_, frame, screen)) = win::own_window() {
            win::place(window, beside(frame, screen), true);
        }
        win::focus(window);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = browser;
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

/// A browser Pado started: DevTools on a pipe only Pado holds, and the relay that reaches it. The
/// browser ends when this is dropped.
#[cfg(all(windows, feature = "cdp"))]
struct Started {
    relay: relay::Relay,
    child: Arc<pipe::Child>,
}

#[cfg(all(windows, feature = "cdp"))]
impl Started {
    /// Starts a browser and waits until it answers.
    fn launch(program: &Path, args: &[String]) -> Result<Started, String> {
        let (child, messages, write) = pipe::spawn(program, args)?;
        let relay = match relay::Relay::start(messages, Box::new(write)) {
            Ok(relay) => relay,
            Err(e) => {
                child.end();
                return Err(e);
            }
        };
        let started = Started { relay, child };
        // Ready when it answers; one that handed over to another browser on the profile ends
        // instead, and the pipe with it.
        started.relay.call("Browser.getVersion", serde_json::json!({}), Duration::from_secs(20))?;
        Ok(started)
    }

    fn alive(&self) -> bool {
        self.relay.alive() && self.child.running()
    }

    fn endpoint(&self) -> String {
        self.relay.endpoint().to_string()
    }

    fn pid(&self) -> u32 {
        self.child.pid()
    }

    /// Closes the browser and waits for it to end; ends it, and what it started, when it doesn't.
    fn end(&self) {
        if self.child.running() {
            self.relay.tell("Browser.close", serde_json::json!({}));
        }
        self.child.end();
        self.relay.stop();
    }
}

#[cfg(all(windows, feature = "cdp"))]
impl Drop for Started {
    fn drop(&mut self) {
        self.end();
    }
}

/// Without the relay (or off Windows) no browser is started.
#[cfg(not(all(windows, feature = "cdp")))]
enum Started {}

#[cfg(not(all(windows, feature = "cdp")))]
impl Started {
    fn launch(_: &Path, _: &[String]) -> Result<Started, String> {
        Err("이 빌드에서는 작업 브라우저를 띄우지 못해요".into())
    }
    fn alive(&self) -> bool {
        match *self {}
    }
    fn endpoint(&self) -> String {
        match *self {}
    }
    #[cfg(windows)]
    fn pid(&self) -> u32 {
        match *self {}
    }
    fn end(&self) {
        match *self {}
    }
}

/// A light browser for work nobody watches (a flow run): Edge without a window, with a profile of
/// its own that holds no logins, and no images fetched. It ends, and its profile is deleted, when
/// this is dropped.
pub struct Light {
    /// Where it is reached, as a task browser is ([`ensure`]).
    pub endpoint: String,
    browser: Started,
    profile: PathBuf,
}

impl Drop for Light {
    fn drop(&mut self) {
        self.browser.end();
        // The browser lets go of its files a moment after it ends.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
}

/// What the light browser adds to a task browser's arguments.
fn light_args(profile: &Path) -> Vec<String> {
    let mut list = args(profile);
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
    let browser = Started::launch(&program, &light_args(&profile)).map_err(|e| format!("가벼운 브라우저가 준비되지 않았어요 ({e})"))?;
    Ok(Light { endpoint: browser.endpoint(), browser, profile })
}

/// Closes a task's browser, when it has one open. Off the caller's thread: a browser may take a
/// moment to close.
pub fn close(browsers: &Browsers, space: &str) {
    let gone = browsers.0.lock().unwrap().remove(space);
    if let Some(browser) = gone {
        std::thread::spawn(move || browser.end());
    }
}

/// Closes every task browser and waits for them: the shell is ending.
pub fn close_all(browsers: &Browsers) {
    let all: Vec<Arc<Started>> = browsers.0.lock().unwrap().drain().map(|(_, browser)| browser).collect();
    let ending: Vec<_> = all.into_iter().map(|browser| std::thread::spawn(move || browser.end())).collect();
    for one in ending {
        let _ = one.join();
    }
}

/// Where a task's browser is reached when it is open; never starts one.
pub fn endpoint(browsers: &Browsers, space: &str) -> Option<String> {
    browsers.0.lock().unwrap().get(space).filter(|browser| browser.alive()).map(|browser| browser.endpoint())
}

/// Which tasks have a browser open.
pub fn open(browsers: &Browsers) -> Vec<String> {
    browsers.0.lock().unwrap().keys().cloned().collect()
}

/// DevTools messages as a pipe carries them (JSON, each ending in a NUL byte), read on a thread of
/// their own. The receiver ends when the pipe does, or when a message is longer than
/// [`MESSAGE_BYTES`].
pub(crate) fn messages(mut read: impl Read + Send + 'static) -> (Receiver<Vec<u8>>, std::thread::JoinHandle<()>) {
    let (send, receive) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 << 10];
        // How much of `buf` is known to hold no NUL.
        let mut seen = 0;
        loop {
            while let Some(at) = buf[seen..].iter().position(|b| *b == 0) {
                let rest = buf.split_off(seen + at + 1);
                let mut message = std::mem::replace(&mut buf, rest);
                message.pop();
                seen = 0;
                if send.send(message).is_err() {
                    return;
                }
            }
            seen = buf.len();
            if buf.len() > MESSAGE_BYTES {
                return;
            }
            match read.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    });
    (receive, thread)
}

/// A child process with two pipes as its descriptors 3 and 4, the way Chromium reads
/// `--remote-debugging-pipe`, and no other handle of Pado's.
#[cfg(windows)]
pub(crate) mod pipe {
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};

    type Handle = isize;
    #[repr(C)]
    struct StartupInfo {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_chars: u32,
        y_chars: u32,
        fill: u32,
        flags: u32,
        show: u16,
        cb_reserved2: u16,
        reserved2: *mut u8,
        stdin: Handle,
        stdout: Handle,
        stderr: Handle,
    }
    #[repr(C)]
    struct StartupInfoEx {
        info: StartupInfo,
        attributes: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        pid: u32,
        tid: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *const c_void, size: u32) -> i32;
        fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
        fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *const c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(app: *const u16, command: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32, env: *const c_void, dir: *const u16, info: *const StartupInfoEx, out: *mut ProcessInformation) -> i32;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn CancelSynchronousIo(thread: Handle) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x20002;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const INFINITE: u32 = u32::MAX;
    /// The C runtime's marks for a descriptor that is open and a pipe.
    const FOPEN_PIPE: u8 = 0x01 | 0x08;

    /// One of Pado's own pipe ends is inheritable at a time, for one child.
    static SPAWNING: Mutex<()> = Mutex::new(());

    /// A process Pado started, held by its handle: while this is here, its id can't pass to
    /// another process.
    pub struct Child {
        process: Handle,
        pid: u32,
    }

    // Without the relay only the lending of a login starts one, and ends it.
    #[cfg_attr(not(feature = "cdp"), allow(dead_code))]
    impl Child {
        pub fn pid(&self) -> u32 {
            self.pid
        }

        pub fn running(&self) -> bool {
            // Safety: the handle is this Child's own until it is dropped.
            unsafe { WaitForSingleObject(self.process, 0) != WAIT_OBJECT_0 }
        }

        fn wait(&self, ms: u32) -> bool {
            unsafe { WaitForSingleObject(self.process, ms) == WAIT_OBJECT_0 }
        }

        /// Waits a moment for the process to end by itself, then ends it and what it started.
        pub fn end(&self) {
            if self.wait(5000) {
                return;
            }
            // Still running, so the id is still this process's.
            let _ = crate::proc::hidden_command("taskkill").args(["/PID", &self.pid.to_string(), "/T", "/F"]).output();
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.process) };
        }
    }

    /// One argument as Windows splits a command line back.
    pub(crate) fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        let mut out = String::from("\"");
        let mut slashes = 0;
        for ch in arg.chars() {
            match ch {
                '\\' => slashes += 1,
                '"' => {
                    out.push_str(&"\\".repeat(slashes * 2 + 1));
                    slashes = 0;
                }
                _ => {
                    out.push_str(&"\\".repeat(slashes));
                    slashes = 0;
                }
            }
            if ch != '\\' {
                out.push(ch);
            }
        }
        out.push_str(&"\\".repeat(slashes * 2));
        out.push('"');
        out
    }

    /// A started browser: the process, what it sends ([`super::messages`]), and Pado's end of the
    /// pipe it reads.
    pub type Spawned = (Arc<Child>, Receiver<Vec<u8>>, std::fs::File);

    /// Starts `program` with its DevTools on the two pipes.
    pub fn spawn(program: &Path, args: &[String]) -> Result<Spawned, String> {
        let (mut child_in, mut to_child, mut from_child, mut child_out) = (0, 0, 0, 0);
        // Not inheritable: a process Pado starts meanwhile (git, a shell) gets no end of these.
        // Safety: each call writes two handles.
        unsafe {
            if CreatePipe(&mut child_in, &mut to_child, std::ptr::null(), 0) == 0 {
                return Err("파이프를 만들지 못했어요".into());
            }
            if CreatePipe(&mut from_child, &mut child_out, std::ptr::null(), 0) == 0 {
                CloseHandle(child_in);
                CloseHandle(to_child);
                return Err("파이프를 만들지 못했어요".into());
            }
        }
        // Descriptors 0–4 for the C runtime: three closed, then the two pipes.
        let mut fds = Vec::with_capacity(4 + 5 + 5 * 8);
        fds.extend_from_slice(&5i32.to_le_bytes());
        fds.extend_from_slice(&[0, 0, 0, FOPEN_PIPE, FOPEN_PIPE]);
        for handle in [-1isize, -1, -1, child_in, child_out] {
            fds.extend_from_slice(&handle.to_le_bytes());
        }
        // Only these two are inherited, whatever else Pado has open that could be.
        let inherited = [child_in, child_out];
        let one = SPAWNING.lock().unwrap_or_else(|e| e.into_inner());
        let mut size = 0usize;
        let result = unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut list = vec![0u8; size];
            let list = list.as_mut_ptr() as *mut c_void;
            let made = InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0
                && UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited.as_ptr() as *const c_void, std::mem::size_of_val(&inherited), std::ptr::null_mut(), std::ptr::null_mut()) != 0;
            let result = if made {
                let info = StartupInfoEx {
                    info: StartupInfo {
                        cb: std::mem::size_of::<StartupInfoEx>() as u32,
                        reserved: std::ptr::null_mut(),
                        desktop: std::ptr::null_mut(),
                        title: std::ptr::null_mut(),
                        x: 0,
                        y: 0,
                        x_size: 0,
                        y_size: 0,
                        x_chars: 0,
                        y_chars: 0,
                        fill: 0,
                        flags: 0,
                        show: 0,
                        cb_reserved2: fds.len() as u16,
                        reserved2: fds.as_mut_ptr(),
                        stdin: 0,
                        stdout: 0,
                        stderr: 0,
                    },
                    attributes: list,
                };
                let line = std::iter::once(program.to_string_lossy().into_owned()).chain(args.iter().cloned()).map(|a| quote(&a)).collect::<Vec<_>>().join(" ");
                let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
                let mut out = ProcessInformation::default();
                // The child's two ends are inheritable only for the moment it is started.
                SetHandleInformation(child_in, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                SetHandleInformation(child_out, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                let ok = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, std::ptr::null(), std::ptr::null(), &info, &mut out) != 0;
                ok.then(|| {
                    CloseHandle(out.thread);
                    (out.process, out.pid)
                })
            } else {
                None
            };
            if made {
                DeleteProcThreadAttributeList(list);
            }
            // The child has its own copies now (or there is no child).
            CloseHandle(child_in);
            CloseHandle(child_out);
            result
        };
        drop(one);
        let Some((process, pid)) = result else {
            unsafe {
                CloseHandle(to_child);
                CloseHandle(from_child);
            }
            return Err("브라우저를 띄우지 못했어요".into());
        };
        let child = Arc::new(Child { process, pid });
        // Safety: both handles are Pado's own and owned by the files from here on.
        let (read, write) = unsafe { (std::fs::File::from_raw_handle(from_child as _), std::fs::File::from_raw_handle(to_child as _)) };
        let (messages, reader) = super::messages(read);
        // The pipe ends only once every process holding its other end has. A process another of
        // Pado's threads started in the moment above holds one too, and may outlive the browser:
        // so the browser's own end is what counts, and the reading is called off then.
        let watched = child.clone();
        std::thread::spawn(move || {
            watched.wait(INFINITE);
            for _ in 0..250 {
                if reader.is_finished() {
                    return;
                }
                // Safety: the reading thread's own handle, held by `reader` for this long.
                unsafe { CancelSynchronousIo(reader.as_raw_handle() as Handle) };
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
        Ok((child, messages, write))
    }

    #[cfg(test)]
    #[test]
    fn arguments_reach_the_child_whole() {
        assert_eq!(quote("--headless=new"), "--headless=new");
        assert_eq!(quote(r"--user-data-dir=C:\My Data\profile"), r#""--user-data-dir=C:\My Data\profile""#);
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(""), r#""""#);
    }
}

/// A browser's DevTools pipe on a local WebSocket whose address holds a random token. Only an
/// upgrade on `/devtools/browser/<token>` is answered; any other request (`/json/version`, a
/// wrong token, none, a page's, which says where it comes from) is cut off without a word. The
/// request is read within the gate's bounds (gate.rs `FIRST_LINE_BYTES`, `FIRST_LINE_TIME`) and
/// the token compared in constant time.
///
/// Several clients share the one pipe (the agent's browser tool, a flow run, the agent's cursor,
/// Pado's lending of a login). Each is given a browser session of its own
/// (`Target.attachToBrowserTarget`): what it sends without a session goes to that one, the ids
/// it uses are renumbered on the pipe and given back with the answers, and events go only to the
/// client whose session they are on, or whose session opened theirs. A client can't use another's
/// session.
#[cfg(feature = "cdp")]
pub(crate) mod relay {
    use crate::gate::{FIRST_LINE_BYTES, FIRST_LINE_TIME, read_line_within, same_token};
    use serde_json::{Map, Value, json};
    use std::collections::HashMap;
    use std::io::{BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tungstenite::protocol::{Role, WebSocketConfig};
    use tungstenite::{Message, WebSocket};

    const PATH: &str = "/devtools/browser/";

    /// Who an answer on the pipe is for.
    enum Waiting {
        Pado(Sender<Result<Value, String>>),
        Nobody,
        /// A client, and the id it gave.
        Client(u64, Value),
    }

    struct Client {
        session: String,
        out: Sender<String>,
        stream: TcpStream,
    }

    #[derive(Default)]
    struct State {
        clients: HashMap<u64, Client>,
        calls: HashMap<u64, Waiting>,
        /// Each session and the client it belongs to.
        owners: HashMap<String, u64>,
        gone: bool,
    }

    impl State {
        fn to(&self, client: u64, mut message: Map<String, Value>) {
            let Some(c) = self.clients.get(&client) else { return };
            // The client's own browser session is the one it never named.
            if message.get("sessionId").and_then(Value::as_str) == Some(&c.session) {
                message.remove("sessionId");
            }
            let _ = c.out.send(Value::Object(message).to_string());
        }
    }

    struct Hub {
        write: Mutex<Box<dyn Write + Send>>,
        state: Mutex<State>,
        next: AtomicU64,
        token: String,
        port: u16,
        stop: AtomicBool,
    }

    impl Hub {
        /// Sends one call down the pipe under an id of the pipe's own.
        fn send(&self, mut message: Map<String, Value>, waiting: Waiting) -> Result<(), String> {
            let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            message.insert("id".into(), json!(id));
            {
                let mut state = self.state.lock().unwrap();
                if state.gone {
                    return Err("브라우저가 끝났어요".into());
                }
                state.calls.insert(id, waiting);
            }
            let mut bytes = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
            bytes.push(0);
            let sent = {
                let mut write = self.write.lock().unwrap();
                write.write_all(&bytes).and_then(|_| write.flush())
            };
            if let Err(e) = sent {
                self.state.lock().unwrap().calls.remove(&id);
                return Err(e.to_string());
            }
            Ok(())
        }

        fn call(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
            let (done, answer) = mpsc::channel();
            let message = json!({ "method": method, "params": params });
            self.send(message.as_object().cloned().unwrap_or_default(), Waiting::Pado(done))?;
            answer.recv_timeout(wait).map_err(|_| "브라우저가 답하지 않아요".to_string())?
        }

        /// One message from the browser, to whoever it is for.
        fn deliver(&self, message: &[u8]) {
            let Ok(Value::Object(mut message)) = serde_json::from_slice::<Value>(message) else { return };
            let mut state = self.state.lock().unwrap();
            if let Some(id) = message.get("id").and_then(Value::as_u64) {
                match state.calls.remove(&id) {
                    Some(Waiting::Pado(done)) => {
                        let _ = done.send(match message.get("error") {
                            Some(e) => Err(format!("DevTools: {}", e["message"].as_str().unwrap_or("error"))),
                            None => Ok(message.remove("result").unwrap_or(Value::Null)),
                        });
                    }
                    Some(Waiting::Client(client, given)) => {
                        // A session the client opened is the client's.
                        if let Some(session) = message.get("result").and_then(|r| r.get("sessionId")).and_then(Value::as_str).map(String::from)
                            && state.clients.contains_key(&client)
                        {
                            state.owners.insert(session, client);
                        }
                        message.insert("id".into(), given);
                        state.to(client, message);
                    }
                    _ => {}
                }
                return;
            }
            // An event: only for the client whose session it is on.
            let Some(&client) = message.get("sessionId").and_then(Value::as_str).and_then(|s| state.owners.get(s)) else { return };
            let opened = message.get("params").and_then(|p| p.get("sessionId")).and_then(Value::as_str).map(String::from);
            match (message.get("method").and_then(Value::as_str), opened) {
                (Some("Target.attachedToTarget"), Some(opened)) => {
                    state.owners.insert(opened, client);
                }
                (Some("Target.detachedFromTarget"), Some(opened)) => {
                    state.owners.remove(&opened);
                }
                _ => {}
            }
            state.to(client, message);
        }

        /// A call from a client: on its own session unless it names one of its others.
        fn forward(&self, client: u64, session: &str, text: &str) -> Result<(), String> {
            let Ok(Value::Object(mut message)) = serde_json::from_str::<Value>(text) else { return Err("not a DevTools call".into()) };
            let Some(given) = message.remove("id").filter(Value::is_number) else { return Err("a call without an id".into()) };
            match message.get("sessionId") {
                None => {
                    message.insert("sessionId".into(), json!(session));
                }
                Some(named) => {
                    let state = self.state.lock().unwrap();
                    if named.as_str().and_then(|s| state.owners.get(s)) != Some(&client) {
                        let refused = json!({ "id": given, "sessionId": named, "error": { "code": -32001, "message": "Session with given id not found." } });
                        state.to(client, refused.as_object().cloned().unwrap_or_default());
                        return Ok(());
                    }
                }
            }
            self.send(message, Waiting::Client(client, given))
        }

        /// A client went: its sessions end with it.
        fn leave(&self, client: u64) {
            let session = {
                let mut state = self.state.lock().unwrap();
                state.owners.retain(|_, owner| *owner != client);
                state.calls.retain(|_, waiting| !matches!(waiting, Waiting::Client(c, _) if *c == client));
                state.clients.remove(&client).map(|c| {
                    let _ = c.stream.shutdown(Shutdown::Both);
                    c.session
                })
            };
            if let Some(session) = session {
                let message = json!({ "method": "Target.detachFromTarget", "params": { "sessionId": session } });
                let _ = self.send(message.as_object().cloned().unwrap_or_default(), Waiting::Nobody);
            }
        }

        /// The browser ended, or the relay is stopped: every client is let go.
        fn end(&self) {
            let mut state = self.state.lock().unwrap();
            state.gone = true;
            for (_, client) in state.clients.drain() {
                let _ = client.stream.shutdown(Shutdown::Both);
            }
            state.calls.clear();
            state.owners.clear();
        }
    }

    /// Reading on one copy of a connection and writing on another: one thread reads a client's
    /// calls while another sends it what the browser says. Each write is whole, so frames from
    /// the two never interleave.
    struct Half {
        read: TcpStream,
        write: Arc<Mutex<TcpStream>>,
    }

    impl Read for Half {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.read.read(buf)
        }
    }

    impl Write for Half {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.write.lock().unwrap().write_all(buf)?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.write.lock().unwrap().flush()
        }
    }

    /// The `Sec-WebSocket-Key` of a request head that asks for the relay with its token, and
    /// nothing else: an upgrade, on the browser's path, not sent by a web page.
    pub(super) fn upgrade(head: &[String], token: &str) -> Option<String> {
        let mut first = head.first()?.split(' ');
        let (method, target, version) = (first.next()?, first.next()?, first.next()?);
        if method != "GET" || !version.starts_with("HTTP/1.1") || first.next().is_some() {
            return None;
        }
        if !same_token(target.strip_prefix(PATH)?, token) {
            return None;
        }
        let mut key = None;
        let mut upgrade = false;
        for line in &head[1..] {
            let (name, value) = line.split_once(':')?;
            match name.trim().to_ascii_lowercase().as_str() {
                "upgrade" => upgrade = value.trim().eq_ignore_ascii_case("websocket"),
                "sec-websocket-key" => key = Some(value.trim().to_string()),
                // A page in some browser on this computer; no tool of Pado's says where it is.
                "origin" => return None,
                _ => {}
            }
        }
        key.filter(|_| upgrade)
    }

    /// The request head, within the gate's bounds, and whatever came after it.
    fn read_head(stream: &TcpStream) -> std::io::Result<(Vec<String>, Vec<u8>)> {
        let mut reader = BufReader::new(stream);
        let mut left = FIRST_LINE_BYTES;
        let mut head = Vec::new();
        loop {
            let mut line = String::new();
            let n = read_line_within(&mut reader, &mut line, left)?;
            if n == 0 || head.len() > 100 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            left -= n as u64;
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            head.push(line.to_string());
        }
        Ok((head, reader.buffer().to_vec()))
    }

    /// One connection: the request first, then the client's calls until it goes.
    fn serve(hub: &Arc<Hub>, client: u64, stream: TcpStream) -> Result<(), String> {
        stream.set_read_timeout(Some(FIRST_LINE_TIME)).map_err(|e| e.to_string())?;
        let (head, rest) = read_head(&stream).map_err(|e| e.to_string())?;
        let key = upgrade(&head, &hub.token).ok_or("refused")?;
        let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
        (&stream).write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
        stream.set_read_timeout(None).map_err(|e| e.to_string())?;
        let session = hub.call("Target.attachToBrowserTarget", json!({}), Duration::from_secs(10))?["sessionId"].as_str().ok_or("no browser session")?.to_string();
        let config = WebSocketConfig::default().max_message_size(Some(super::MESSAGE_BYTES)).max_frame_size(Some(super::MESSAGE_BYTES));
        let shared = Arc::new(Mutex::new(stream.try_clone().map_err(|e| e.to_string())?));
        let mut reading = WebSocket::from_partially_read(Half { read: stream.try_clone().map_err(|e| e.to_string())?, write: shared.clone() }, rest, Role::Server, Some(config));
        let mut writing = WebSocket::from_raw_socket(Half { read: stream.try_clone().map_err(|e| e.to_string())?, write: shared }, Role::Server, Some(config));
        let (out, outgoing) = mpsc::channel::<String>();
        {
            let mut state = hub.state.lock().unwrap();
            if state.gone {
                return Err("브라우저가 끝났어요".into());
            }
            state.clients.insert(client, Client { session: session.clone(), out, stream: stream.try_clone().map_err(|e| e.to_string())? });
            state.owners.insert(session.clone(), client);
        }
        std::thread::spawn(move || {
            for text in outgoing {
                if writing.send(Message::Text(text.into())).is_err() {
                    break;
                }
            }
        });
        loop {
            match reading.read() {
                Ok(Message::Text(text)) => {
                    if hub.forward(client, &session, &text).is_err() {
                        break;
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => {}
            }
        }
        hub.leave(client);
        Ok(())
    }

    /// The relay of one browser. Stops when dropped; the browser is not ended by that.
    pub struct Relay {
        hub: Arc<Hub>,
        endpoint: String,
    }

    impl Relay {
        /// Starts relaying a pipe: what the browser sends, and where to write to it.
        pub fn start(messages: Receiver<Vec<u8>>, write: Box<dyn Write + Send>) -> Result<Relay, String> {
            let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            // 32 bytes, from the same source as the gate's token.
            let token = format!("{:032x}{:032x}", crate::gate::rand_u128(), crate::gate::rand_u128());
            let hub = Arc::new(Hub { write: Mutex::new(write), state: Mutex::new(State::default()), next: AtomicU64::new(0), token: token.clone(), port, stop: AtomicBool::new(false) });
            let routing = hub.clone();
            std::thread::Builder::new()
                .name("pado-browser-relay".into())
                .spawn(move || {
                    for message in messages {
                        routing.deliver(&message);
                    }
                    routing.end();
                })
                .map_err(|e| e.to_string())?;
            let listening = hub.clone();
            std::thread::spawn(move || {
                let clients = AtomicU64::new(0);
                for stream in listener.incoming() {
                    if listening.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (hub, client) = (listening.clone(), clients.fetch_add(1, Ordering::Relaxed) + 1);
                    std::thread::spawn(move || {
                        let _ = serve(&hub, client, stream);
                    });
                }
            });
            Ok(Relay { hub, endpoint: format!("ws://127.0.0.1:{port}{PATH}{token}") })
        }

        /// The address, token and all: given only to what may drive the browser.
        pub fn endpoint(&self) -> &str {
            &self.endpoint
        }

        /// Whether the browser is still on the pipe.
        pub fn alive(&self) -> bool {
            !self.hub.state.lock().unwrap().gone
        }

        /// A call of Pado's own, on the pipe's own session.
        pub fn call(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
            self.hub.call(method, params, wait)
        }

        /// A call of Pado's own whose answer nobody waits for.
        pub fn tell(&self, method: &str, params: Value) {
            let message = json!({ "method": method, "params": params });
            let _ = self.hub.send(message.as_object().cloned().unwrap_or_default(), Waiting::Nobody);
        }

        /// Stops listening and lets every client go.
        pub fn stop(&self) {
            if !self.hub.stop.swap(true, Ordering::Relaxed) {
                // The listening thread waits on the next connection: this one.
                let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.hub.port).into(), Duration::from_millis(500));
            }
            self.hub.end();
        }
    }

    impl Drop for Relay {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_task_browser_has_no_port_and_its_own_profile() {
        let list = args(Path::new("C:/data/browser/t1/profile"));
        assert!(list[0].starts_with("--user-data-dir=") && list[0].ends_with("profile"));
        // DevTools on the pipe only: no port, from this computer or any other.
        assert!(list.contains(&"--remote-debugging-pipe".to_string()) && list.contains(&"--edge-skip-compat-layer-relaunch".to_string()));
        assert!(!list.iter().any(|a| a.contains("remote-debugging-port") || a.contains("remote-debugging-address") || a.contains("remote-allow-origins")));
        // Nothing fetched behind the user's back, and it keeps drawing while another window covers it.
        assert!(list.contains(&"--disable-component-update".to_string()) && list.contains(&"--disable-backgrounding-occluded-windows".to_string()));
        // Never signed in to the user's account, never syncing it.
        assert!(list.contains(&"--disable-features=msImplicitSignin".to_string()) && list.contains(&"--disable-sync".to_string()));
        // The light one has no window and fetches no images; the page to open stays last.
        let light = light_args(Path::new("C:/data/browser/t1/light"));
        assert!(light.contains(&"--headless=new".to_string()) && light.contains(&"--blink-settings=imagesEnabled=false".to_string()) && light.contains(&"--remote-debugging-pipe".to_string()));
        assert_eq!(light.last().map(String::as_str), Some("about:blank"));
        assert!(super::light(&crate::DirHost(std::env::temp_dir()), "../x").is_err());
        // A task's name can't lead out of the browsers' folder, and nothing is started for one that tries.
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-taskbrowser-{}", std::process::id())));
        let browsers = Browsers::default();
        assert!(ensure(&host, &browsers, "../x").is_err() && open(&browsers).is_empty());
        assert_eq!(endpoint(&browsers, "nothing"), None);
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

    #[test]
    fn messages_on_a_pipe_are_split_at_their_nul() {
        let (read, mut write) = std::io::pipe().unwrap();
        let (messages, reader) = messages(read);
        use std::io::Write;
        write.write_all(b"{\"a\":1}\0{\"b\"").unwrap();
        write.write_all(b":2}\0\0").unwrap();
        drop(write);
        let got: Vec<Vec<u8>> = messages.iter().collect();
        assert_eq!(got, [b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec(), vec![]]);
        reader.join().unwrap();
    }

    /// A browser on a pipe, for the relay: a session per `Target.attachToBrowserTarget`, a page
    /// attached on `Target.setAutoAttach` (an event on the session that asked), and `Echo`, which
    /// answers with the id and session it came with.
    #[cfg(feature = "cdp")]
    fn fake_browser() -> relay::Relay {
        use serde_json::{Value, json};
        use std::io::Write;
        let (from_pado, pado_writes) = std::io::pipe().unwrap();
        let (pado_reads, mut to_pado) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            let (calls, _) = messages(from_pado);
            let (mut sessions, mut pages) = (0, 0);
            let mut cookies = json!([{ "name": "sid", "value": "s", "domain": ".github.com", "path": "/" }]);
            for call in calls {
                let call: Value = serde_json::from_slice(&call).unwrap();
                let session = call.get("sessionId").cloned();
                let mut out = Vec::new();
                let result = match call["method"].as_str().unwrap_or("") {
                    "Target.attachToBrowserTarget" => {
                        sessions += 1;
                        json!({ "sessionId": format!("B{sessions}") })
                    }
                    "Target.setAutoAttach" => {
                        pages += 1;
                        out.push(json!({ "method": "Target.attachedToTarget", "sessionId": session, "params": { "sessionId": format!("P{pages}"), "targetInfo": { "type": "page" } } }));
                        json!({})
                    }
                    "Storage.getCookies" => json!({ "cookies": cookies }),
                    "Storage.setCookies" => {
                        cookies = call["params"]["cookies"].clone();
                        json!({})
                    }
                    "Echo" => json!({ "id": call["id"], "session": session }),
                    _ => json!({}),
                };
                let mut answer = json!({ "id": call["id"], "result": result });
                if let Some(session) = session {
                    answer["sessionId"] = session;
                }
                out.push(answer);
                for message in out {
                    let mut bytes = message.to_string().into_bytes();
                    bytes.push(0);
                    if to_pado.write_all(&bytes).is_err() {
                        return;
                    }
                }
            }
        });
        let (messages, _) = messages(pado_reads);
        relay::Relay::start(messages, Box::new(pado_writes)).unwrap()
    }

    /// Whatever the relay sends back to a raw connection before it closes it.
    #[cfg(feature = "cdp")]
    fn refused(port: u16, request: &[u8]) -> Vec<u8> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = s.write_all(request);
        let mut got = Vec::new();
        // Closed (an end or a reset), not waited on: a read that times out fails the test.
        match s.read_to_end(&mut got) {
            Ok(_) => got,
            Err(e) => {
                assert_ne!(e.kind(), std::io::ErrorKind::TimedOut, "the relay kept the connection open");
                assert_ne!(e.kind(), std::io::ErrorKind::WouldBlock, "the relay kept the connection open");
                got
            }
        }
    }

    #[cfg(feature = "cdp")]
    type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

    #[cfg(feature = "cdp")]
    fn connect(url: &str) -> Ws {
        let (ws, _) = tungstenite::connect(url).unwrap();
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        }
        ws
    }

    #[cfg(feature = "cdp")]
    fn next(ws: &mut Ws) -> serde_json::Value {
        loop {
            if let tungstenite::Message::Text(text) = ws.read().unwrap() {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    #[cfg(feature = "cdp")]
    fn send(ws: &mut Ws, message: serde_json::Value) {
        ws.send(tungstenite::Message::Text(message.to_string().into())).unwrap();
    }

    /// Only the address with the token reaches the browser: no token, a wrong one, the DevTools
    /// HTTP pages, a web page's request and an endless first line all get nothing.
    #[cfg(feature = "cdp")]
    #[test]
    fn only_the_token_reaches_a_task_browser() {
        use serde_json::json;
        let relay = fake_browser();
        let url = relay.endpoint().to_string();
        let (base, token) = url.rsplit_once('/').unwrap();
        assert!(base.starts_with("ws://127.0.0.1:") && base.ends_with("/devtools/browser") && token.len() == 64);
        let port: u16 = base["ws://127.0.0.1:".len()..].split('/').next().unwrap().parse().unwrap();
        let upgrade = |path: &str, extra: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n");
        let wrong = format!("{}{}", &token[..63], if token.ends_with('0') { '1' } else { '0' });
        for request in [
            "GET /json/version HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_string(),
            "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_string(),
            upgrade("/devtools/browser/", ""),
            upgrade("/devtools/browser", ""),
            upgrade(&format!("/devtools/browser/{wrong}"), ""),
            upgrade(&format!("/devtools/browser/{}", &token[..32]), ""),
            upgrade(&format!("/devtools/page/{token}"), ""),
            upgrade(&format!("/devtools/browser/{token}"), "Origin: https://evil.example\r\n"),
        ] {
            assert!(refused(port, request.as_bytes()).is_empty(), "{}", request.lines().next().unwrap());
        }
        // A first line without end is cut off, not read on.
        assert!(refused(port, &vec![b'a'; 2 * crate::gate::FIRST_LINE_BYTES as usize]).is_empty());
        assert!(tungstenite::connect(format!("{base}/{wrong}")).is_err());
        // The token: the browser answers.
        let mut ws = connect(&url);
        send(&mut ws, json!({ "id": 7, "method": "Storage.getCookies", "params": {} }));
        let answer = next(&mut ws);
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["cookies"][0]["domain"], ".github.com");
        assert!(answer.get("sessionId").is_none());
        drop(relay);
        // Stopped: the connection is let go.
        assert!(ws.read().is_err());
    }

    /// Two clients at once: the ids each uses come back to it alone, each has a browser session
    /// of its own, and the pages one attaches are neither seen nor usable by the other.
    #[cfg(feature = "cdp")]
    #[test]
    fn clients_of_one_browser_dont_mix() {
        use serde_json::json;
        let relay = fake_browser();
        let (mut a, mut b) = (connect(relay.endpoint()), connect(relay.endpoint()));
        send(&mut a, json!({ "id": 1, "method": "Echo" }));
        send(&mut b, json!({ "id": 1, "method": "Echo" }));
        let (to_a, to_b) = (next(&mut a), next(&mut b));
        assert_eq!((to_a["id"].clone(), to_b["id"].clone()), (json!(1), json!(1)));
        // Renumbered on the pipe, on two sessions.
        assert_ne!(to_a["result"]["id"], to_b["result"]["id"]);
        assert_ne!(to_a["result"]["session"], to_b["result"]["session"]);
        assert!(to_a.get("sessionId").is_none() && to_b.get("sessionId").is_none());
        // A attaches a page: the event is A's only.
        send(&mut a, json!({ "id": 2, "method": "Target.setAutoAttach", "params": { "autoAttach": true, "flatten": true } }));
        let event = next(&mut a);
        assert_eq!(event["method"], "Target.attachedToTarget");
        assert!(event.get("sessionId").is_none());
        let page = event["params"]["sessionId"].as_str().unwrap().to_string();
        assert_eq!(next(&mut a)["id"], 2);
        // B can't use A's page, nor A's browser session.
        send(&mut b, json!({ "id": 3, "method": "Echo", "sessionId": page }));
        let no = next(&mut b);
        assert_eq!((no["id"].clone(), no["error"]["code"].clone()), (json!(3), json!(-32001)));
        send(&mut b, json!({ "id": 4, "method": "Echo", "sessionId": to_a["result"]["session"] }));
        assert_eq!(next(&mut b)["error"]["code"], -32001);
        // A can, and the answer names the page.
        send(&mut a, json!({ "id": 5, "method": "Echo", "sessionId": page }));
        let on_page = next(&mut a);
        assert_eq!((on_page["id"].clone(), on_page["sessionId"].clone()), (json!(5), json!(page)));
        // What isn't a call ends that client only.
        b.send(tungstenite::Message::Text("not json".into())).unwrap();
        assert!(b.read().is_err());
        send(&mut a, json!({ "id": 6, "method": "Echo" }));
        assert_eq!(next(&mut a)["id"], 6);
        assert!(relay.alive());
    }

    #[cfg(feature = "cdp")]
    #[test]
    fn the_relay_upgrades_only_its_own_request() {
        let head = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let token = "ab".repeat(32);
        let path = format!("GET /devtools/browser/{token} HTTP/1.1");
        assert_eq!(relay::upgrade(&head(&[&path, "Upgrade: WebSocket", "Sec-WebSocket-Key: k"]), &token).as_deref(), Some("k"));
        assert_eq!(relay::upgrade(&head(&[&path, "Sec-WebSocket-Key: k"]), &token), None);
        assert_eq!(relay::upgrade(&head(&[&path, "Upgrade: websocket"]), &token), None);
        assert_eq!(relay::upgrade(&head(&[&path, "Upgrade: websocket", "Sec-WebSocket-Key: k", "origin: null"]), &token), None);
        assert_eq!(relay::upgrade(&head(&[&path.replace("GET", "POST"), "Upgrade: websocket", "Sec-WebSocket-Key: k"]), &token), None);
        assert_eq!(relay::upgrade(&head(&[&format!("GET /devtools/browser/{token}x HTTP/1.1"), "Upgrade: websocket", "Sec-WebSocket-Key: k"]), &token), None);
        assert_eq!(relay::upgrade(&head(&[&path, "a header without its colon"]), &token), None);
        assert_eq!(relay::upgrade(&[], &token), None);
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
        close_all(&browsers);
        let _ = std::fs::remove_dir_all(&host.0);
        assert_eq!(accounts, 0, "the task browser signed in to an account");
        assert!(!bookmarks.contains("\"type\": \"url\""), "the task browser has synced favourites");
    }

    /// The process ids of the Edge processes whose command line names `dir`.
    #[cfg(all(windows, feature = "cdp"))]
    fn edge_processes(dir: &Path) -> Vec<u32> {
        let script = format!("Get-CimInstance Win32_Process -Filter \"name='msedge.exe'\" | Where-Object {{ $_.CommandLine -like '*{}*' }} | ForEach-Object {{ $_.ProcessId }}", dir.display());
        let out = crate::proc::hidden_command("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect()
    }

    /// The local TCP ports `pids` listen on.
    #[cfg(all(windows, feature = "cdp"))]
    fn listening(pids: &[u32]) -> Vec<String> {
        let out = crate::proc::hidden_command("netstat").args(["-ano", "-p", "TCP"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split_whitespace().collect();
                (parts.len() == 5 && parts[3].eq_ignore_ascii_case("LISTENING") && parts[4].parse::<u32>().is_ok_and(|pid| pids.contains(&pid))).then(|| format!("{} (pid {})", parts[1], parts[4]))
            })
            .collect()
    }

    /// A real task browser (a window) and a light one: neither Edge listens on any port, only
    /// the token reaches them, and both end when closed. Not run by default:
    /// `cargo test --features cdp -- --ignored real_task_browser`.
    #[cfg(all(windows, feature = "cdp"))]
    #[test]
    #[ignore]
    fn real_task_browser_has_no_port() {
        use serde_json::json;
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-taskbrowser-real-{}", std::process::id())));
        let browsers = Browsers::default();
        let result = (|| -> Result<(), String> {
            let url = ensure(&host, &browsers, "port-test")?;
            assert_eq!(ensure(&host, &browsers, "port-test")?, url, "the same browser is used again");
            let light = light(&host, "port-test")?;
            std::thread::sleep(Duration::from_secs(3));
            let edges = edge_processes(&host.0);
            assert!(!edges.is_empty(), "no Edge found");
            assert_eq!(listening(&edges), Vec::<String>::new(), "an Edge of Pado's listens on a port");
            for endpoint in [url.as_str(), light.endpoint.as_str()] {
                let (base, _) = endpoint.rsplit_once('/').ok_or("no token")?;
                assert!(tungstenite::connect(format!("{base}/x")).is_err() && tungstenite::connect(base).is_err());
                let mut ws = connect(endpoint);
                send(&mut ws, json!({ "id": 1, "method": "Target.getTargets", "params": {} }));
                let targets = next(&mut ws);
                assert!(targets["result"]["targetInfos"].as_array().ok_or("no targets")?.iter().any(|t| t["type"] == "page"), "{targets}");
                send(&mut ws, json!({ "id": 2, "method": "Storage.getCookies", "params": {} }));
                assert!(next(&mut ws)["result"]["cookies"].is_array());
            }
            // The user closes the window: the browser is forgotten, and the next use opens one.
            let mut ws = connect(&url);
            send(&mut ws, json!({ "id": 1, "method": "Target.getTargets", "params": {} }));
            for target in next(&mut ws)["result"]["targetInfos"].as_array().ok_or("no targets")?.iter().filter(|t| t["type"] == "page") {
                send(&mut ws, json!({ "id": 2, "method": "Target.closeTarget", "params": { "targetId": target["targetId"] } }));
            }
            let start = std::time::Instant::now();
            while endpoint(&browsers, "port-test").is_some() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(200));
            }
            assert!(endpoint(&browsers, "port-test").is_none(), "a closed window still counts as open");
            assert_ne!(ensure(&host, &browsers, "port-test")?, url, "a closed browser was used again");
            drop(light);
            close_all(&browsers);
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(edge_processes(&host.0), Vec::<u32>::new(), "an Edge of Pado's is still running");
            assert!(endpoint(&browsers, "port-test").is_none());
            Ok(())
        })();
        close_all(&browsers);
        let _ = std::fs::remove_dir_all(&host.0);
        result.unwrap();
    }

    /// The agent's browser tool (Playwright MCP, pinned) on a real task browser, given the
    /// address as Pado gives it: in its environment, as a secret. It opens a page and reads it,
    /// while the agent's cursor is attached to the same browser. Needs npx; starts Edge. Not run
    /// by default: `cargo test --features cdp -- --ignored real_playwright`.
    #[cfg(all(windows, feature = "cdp"))]
    #[test]
    #[ignore]
    fn real_playwright_attaches_through_the_relay() {
        use serde_json::{Value, json};
        use std::io::{BufRead, BufReader, Write};
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-taskbrowser-mcp-{}", std::process::id())));
        let browsers = Browsers::default();
        let result = (|| -> Result<String, String> {
            let url = ensure(&host, &browsers, "mcp-test")?;
            let command = crate::gate::playwright(vec!["--output-dir".into(), host.0.join("output").to_string_lossy().into_owned()]);
            let mut child = crate::proc::hidden_command(&command[0])
                .args(&command[1..])
                .env(crate::gate::PLAYWRIGHT_CDP_ENDPOINT, &url)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let mut stdin = child.stdin.take().ok_or("no stdin")?;
            let mut lines = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
            let mut ask = |id: u64, method: &str, params: Value| -> Result<Value, String> {
                writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).map_err(|e| e.to_string())?;
                if id == 1 {
                    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).map_err(|e| e.to_string())?;
                }
                loop {
                    let line = lines.next().ok_or("the tool ended")?.map_err(|e| e.to_string())?;
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    if v["id"] == id {
                        return Ok(v);
                    }
                }
            };
            ask(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "pado-test", "version": "1" } }))?;
            let opened = ask(2, "tools/call", json!({ "name": "browser_navigate", "arguments": { "url": "data:text/html,<title>relay-mcp</title><button>press</button>" } }))?;
            let _ = crate::proc::hidden_command("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).output();
            Ok(opened.to_string())
        })();
        close_all(&browsers);
        std::thread::sleep(Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&host.0);
        let opened = result.unwrap();
        assert!(opened.contains("relay-mcp") && opened.contains("press"), "{opened}");
    }

}
