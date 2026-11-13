//! Opt-in Windows Servo child-window experiment, not yet the cross-platform WebView backend.
//! No WebDriver listener here. Only disposable local test pages; no account/profile sharing.
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct Servos(Mutex<HashMap<String, Worker>>);

#[derive(Serialize)]
pub struct Info { available: bool, mode: &'static str }

fn executable() -> Result<PathBuf, String> {
    let path = std::env::var_os("PADO_SERVO_EXECUTABLE").map(PathBuf::from)
        .ok_or("Servo 시험 실행 파일을 지정하지 않았어요. PADO_SERVO_EXECUTABLE로 servoshell 실행 파일을 지정한 뒤 Pado를 다시 열어 주세요")?;
    if !path.is_absolute() || !path.is_file() { return Err("Servo 실행 파일은 존재하는 절대 경로여야 해요".into()); }
    Ok(path)
}

fn allowed(url: &str) -> bool {
    if url == "about:blank" { return true; }
    tauri::Url::parse(url).is_ok_and(|u| u.scheme() == "http" && u.username().is_empty() && u.password().is_none()
        && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) && u.port_or_known_default() != Some(1420))
}

fn bounds(x: f64, y: f64, width: f64, height: f64, scale: f64) -> Result<[i32; 4], String> {
    if ![x, y, width, height, scale].iter().all(|n| n.is_finite()) || x < 0.0 || y < 0.0 || width < 1.0 || height < 1.0
        || width > 8192.0 || height > 8192.0 || scale <= 0.0 || scale > 8.0 || x > 65536.0 || y > 65536.0 {
        return Err("Servo 화면 크기가 올바르지 않아요".into());
    }
    Ok([x, y, width, height].map(|n| (n * scale).round() as i32))
}

#[tauri::command]
pub fn servo_info() -> Info {
    Info { available: cfg!(windows) && std::env::var("PADO_SERVO_EMBED_EXPERIMENT").as_deref() == Ok("1") && executable().is_ok(), mode: "windows-child-window-experiment" }
}

#[cfg(windows)]
struct Worker {
    child: std::process::Child,
    window: usize,
    job: usize,
    url: String,
    profile: PathBuf,
    cache_root: PathBuf,
}
#[cfg(not(windows))]
struct Worker;

#[cfg(windows)]
impl Drop for Worker {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.job as _); }
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Only this experiment's generated immediate child directory can be removed.
        if self.profile.parent() == Some(self.cache_root.as_path()) {
            let _ = std::fs::remove_dir_all(&self.profile);
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, LPARAM, SetLastError};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const PREFS: &str = "{ \"fonts_default\": \"맑은 고딕\" }\n";

    struct Search { pid: u32, window: usize }
    unsafe extern "system" fn find(window: HWND, data: LPARAM) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, &mut pid); }
        let mut rect = unsafe { std::mem::zeroed() };
        // Servo also creates a visible, untitled helper window. Only attach the page window.
        if pid == search.pid && unsafe { IsWindowVisible(window) } != 0 && unsafe { GetWindow(window, GW_OWNER) }.is_null()
            && unsafe { GetWindowTextLengthW(window) } > 0 && unsafe { GetClientRect(window, &mut rect) } != 0
            && rect.right - rect.left > 100 && rect.bottom - rect.top > 100 {
            search.window = window as usize;
            return 0;
        }
        1
    }

    fn job(child: &std::process::Child) -> Result<usize, String> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, std::mem::size_of_val(&limits) as u32) != 0
                && AssignProcessToJobObject(job, child.as_raw_handle()) != 0;
            if !ok { let error = std::io::Error::last_os_error().to_string(); CloseHandle(job); return Err(error); }
            Ok(job as usize)
        }
    }

    pub fn start(binary: &Path, profile: PathBuf, cache_root: PathBuf, url: &str) -> Result<Worker, String> {
        std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
        // Servo 0.8 finds a Windows font only by the name the system shows it under, and its own
        // last-resort list asks for "Malgun Gothic": on Korean Windows that font is "맑은 고딕",
        // so Hangul came out as boxes on every page that doesn't name a Korean font itself. Naming
        // it as the default fills in the Hangul and leaves a page's own Latin fonts alone; where
        // the name isn't found the setting does nothing. The file goes away with the profile.
        let prefs = profile.join("pado-prefs.json");
        std::fs::write(&prefs, PREFS).map_err(|e| e.to_string())?;
        let mut child = std::process::Command::new(binary)
            // Use an opaque window; remove native decorations only after attaching it.
            .args(["--temporary-storage", "--window-size=1000x700"])
            .arg(format!("--config-dir={}", profile.display()))
            .arg(format!("--prefs-file={}", prefs.display())).arg(url)
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .creation_flags(0x08000000).spawn().map_err(|e| format!("Servo를 시작하지 못했어요: {e}"))?;
        let job = match job(&child) {
            Ok(job) => job,
            Err(e) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("Servo 종료 관리를 만들지 못했어요: {e}")); }
        };
        let mut worker = Worker { child, window: 0, job, url: url.into(), profile, cache_root };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while std::time::Instant::now() < deadline {
            if let Some(status) = worker.child.try_wait().map_err(|e| e.to_string())? { return Err(format!("Servo가 종료됐어요: {status}")); }
            let mut search = Search { pid: worker.child.id(), window: 0 };
            unsafe { EnumWindows(Some(find), &mut search as *mut _ as isize); }
            if search.window != 0 { worker.window = search.window; return Ok(worker); }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        Err("Servo 창이 나타나지 않았어요".into())
    }

    pub fn place(worker: &Worker, parent: HWND, rect: [i32; 4]) -> Result<(), String> {
        unsafe {
            let window = worker.window as HWND;
            if IsWindow(window) == 0 { return Err("Servo 창이 닫혔어요".into()); }
            if GetParent(window) != parent {
                SetLastError(0);
                let old = SetParent(window, parent);
                if old.is_null() && GetLastError() != 0 { return Err(std::io::Error::last_os_error().to_string()); }
                let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
                SetWindowLongPtrW(window, GWL_STYLE, ((style & !(WS_POPUP | WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX)) | WS_CHILD) as isize);
            }
            if SetWindowPos(window, HWND_TOP, rect[0], rect[1], rect[2], rect[3], SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
    pub fn hide(worker: &Worker) { unsafe { ShowWindow(worker.window as HWND, SW_HIDE); } }
}

#[tauri::command]
pub async fn servo_show(app: AppHandle, space: String, url: String, x: f64, y: f64, width: f64, height: f64) -> Result<u32, String> {
    crate::space::check_open(&app, &space)?;
    if !servo_info().available { return Err("Servo 창 내장은 검증 중인 실험이에요. 재현하려면 PADO_SERVO_EMBED_EXPERIMENT=1과 실행 파일 경로를 지정해 주세요".into()); }
    if !allowed(&url) { return Err("Servo 시험은 about:blank 또는 로컬 HTTP 개발 페이지만 열어요. Pado 자신의 페이지는 열 수 없어요".into()); }
    #[cfg(not(windows))]
    { let _ = (app, space, x, y, width, height); Err("창 내부 Servo 시험은 현재 Windows에서만 돼요".into()) }
    #[cfg(windows)]
    tauri::async_runtime::spawn_blocking(move || {
        let window = app.get_window("main").ok_or("Pado 창을 찾지 못했어요")?;
        let rect = bounds(x, y, width, height, window.scale_factor().map_err(|e| e.to_string())?)?;
        let parent = window.hwnd().map_err(|e| e.to_string())?.0;
        let state = app.state::<Servos>();
        let mut all = state.0.lock().map_err(|_| "Servo 상태 잠금 오류")?;
        if all.get(&space).is_some_and(|w| w.url != url) { all.remove(&space); }
        if !all.contains_key(&space) {
            if all.len() >= 2 { return Err("Servo 시험 작업자는 동시에 2개까지만 열어요".into()); }
            let root = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("servo-experiment");
            pado_core::space::check_id(&space)?;
            let worker = native::start(&executable()?, root.join(&space), root, &url)?;
            all.insert(space.clone(), worker);
        }
        let worker = all.get(&space).unwrap();
        native::place(worker, parent, rect)?;
        Ok(worker.child.id())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn servo_hide(app: AppHandle, space: String) {
    #[cfg(windows)]
    if let Ok(all) = app.state::<Servos>().0.lock() { if let Some(worker) = all.get(&space) { native::hide(worker); } }
    #[cfg(not(windows))]
    let _ = (app, space);
}

#[tauri::command]
pub async fn servo_stop(app: AppHandle, space: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || close(&app, &space)).await;
}

pub fn close(app: &AppHandle, space: &str) {
    if let Ok(mut all) = app.state::<Servos>().0.lock() { all.remove(space); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_experiment_accepts_only_local_pages_and_finite_bounds() {
        for url in ["about:blank", "http://127.0.0.1:3000/", "http://localhost:3000/x"] { assert!(allowed(url)); }
        for url in ["file:///secret", "https://example.com", "http://127.0.0.1:1420", "http://localhost.evil.test", "http://u:p@127.0.0.1"] { assert!(!allowed(url)); }
        assert_eq!(bounds(2.0, 3.0, 600.0, 400.0, 1.5).unwrap(), [3, 5, 900, 600]);
        assert!(bounds(f64::NAN, 0.0, 1.0, 1.0, 1.0).is_err());
        assert!(bounds(0.0, 0.0, 0.0, 1.0, 1.0).is_err());
    }
}
