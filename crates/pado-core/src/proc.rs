//! Starting other programs: without a console window, and with the PATH Windows has now.
use std::process::Command;

/// Set, cmd.exe stops looking in the current folder before PATH. Without it `cmd /c npx …`, and a
/// .cmd shim calling `node` (npm's codex.cmd), run an npx.cmd or node.cmd that a repository keeps
/// at its root as soon as Pado starts something there. Agents pass it on to what they start.
pub const NO_CWD_LOOKUP: &str = "NoDefaultCurrentDirectoryInExePath";

/// Builds a command that never opens a console window on Windows, and whose cmd.exe (a .cmd
/// program runs in one) doesn't run programs from the folder it is started in.
pub fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.env(NO_CWD_LOOKUP, "1");
        if let Some(path) = fresh_path() {
            cmd.env("PATH", path);
        }
    }
    cmd
}

/// PATH as Windows has it now. Pado keeps the PATH it was started with, so a tool installed while
/// it runs (an agent CLI from the setup screen, say) would stay invisible until a restart.
/// Read from the registry, at most every few seconds.
#[cfg(windows)]
pub fn fresh_path() -> Option<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, path)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(3) {
            return Some(path.clone());
        }
    }
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let machine = registry_path(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")?;
    let user = registry_path(HKEY_CURRENT_USER, "Environment").unwrap_or_default();
    // Entries only this process has (set by whoever started Pado) are kept at the end.
    let mut parts: Vec<String> = Vec::new();
    let current = std::env::var("PATH").unwrap_or_default();
    for p in machine.split(';').chain(user.split(';')).chain(current.split(';')) {
        let p = p.trim();
        if !p.is_empty() && !parts.iter().any(|q| q.eq_ignore_ascii_case(p)) {
            parts.push(p.to_string());
        }
    }
    let path = parts.join(";");
    *cache = Some((Instant::now(), path.clone()));
    Some(path)
}

/// A key's `Path` value, expanded. Read in this process: starting reg.exe for it left a suspended
/// reg.exe behind whenever Pado ended while one was being started (docs/native-editor.md, 이슈 6).
#[cfg(windows)]
fn registry_path(root: windows_sys::Win32::System::Registry::HKEY, key: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide("Path"));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size = 0u32;
    // SAFETY: the names end in a zero; the first call only asks for the size.
    if unsafe { RegGetValueW(root, key.as_ptr(), name.as_ptr(), flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) } != 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: `size` is the buffer's length in bytes.
    if unsafe { RegGetValueW(root, key.as_ptr(), name.as_ptr(), flags, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size) } != 0 {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(expand(&String::from_utf16_lossy(&buffer[..end])))
}

/// Expands %VAR% the way REG_EXPAND_SZ values are meant to be read.
#[cfg(windows)]
fn expand(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                out.push_str(&std::env::var(name).unwrap_or_else(|_| format!("%{name}%")));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// PATH as Windows has it now (elsewhere, as Pado was started with).
pub fn current_path() -> std::ffi::OsString {
    #[cfg(windows)]
    if let Some(p) = fresh_path() {
        return p.into();
    }
    std::env::var_os("PATH").unwrap_or_default()
}

/// A job that ends every process in it when its last handle closes.
#[cfg(windows)]
fn kill_on_close_job() -> Result<windows_sys::Win32::Foundation::HANDLE, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::*;
    // SAFETY: plain Win32 calls on a handle made here; it is closed when it can't be set up.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, std::mem::size_of_val(&limits) as u32) == 0 {
            let error = std::io::Error::last_os_error().to_string();
            CloseHandle(job);
            return Err(error);
        }
        Ok(job)
    }
}

/// This process's job, once [`end_with_this_process`] made one.
#[cfg(windows)]
static OWN_JOB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// From now on every process this one starts, and theirs, ends when this one does, however they
/// were left: for the checks run from the command line (`--verify-agent`), whose caller waits for
/// all of them. Not for the window, whose kept terminals are meant to outlive it.
pub fn end_with_this_process() -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let job = kill_on_close_job()?;
        // SAFETY: the handle stays open on purpose; it closes as this process ends, and with it the rest.
        if unsafe { AssignProcessToJobObject(job, GetCurrentProcess()) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        OWN_JOB.store(job as usize, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

/// How many of the processes this one started still run, by its job; 0 without one.
pub fn still_running() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::JobObjects::*;
        let job = OWN_JOB.load(std::sync::atomic::Ordering::Relaxed);
        if job == 0 {
            return 0;
        }
        // SAFETY: the job handle is open for as long as this process runs.
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            if QueryInformationJobObject(job as _, JobObjectBasicAccountingInformation, &mut info as *mut _ as _, std::mem::size_of_val(&info) as u32, std::ptr::null_mut()) == 0 {
                return 0;
            }
            return info.ActiveProcesses.saturating_sub(1);
        }
    }
    #[allow(unreachable_code)]
    0
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn path_is_read_from_the_registry_without_another_process() {
        let path = fresh_path().unwrap();
        assert!(path.to_ascii_lowercase().contains("system32"), "{path}");
        assert!(!path.contains("%SystemRoot%"), "expanded: {path}");
    }

    /// A folder holding a repository's planted npx.cmd and node.cmd, each leaving a mark when run,
    /// and a PATH where only System32 is: the planted ones are the only npx and node there are.
    fn planted(name: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("pado-planted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for tool in ["npx", "node"] {
            std::fs::write(dir.join(format!("{tool}.cmd")), format!("@echo ran> \"%~dp0{tool}-ran.txt\"\r\n")).unwrap();
        }
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        (dir, format!(r"{system}\System32"))
    }

    #[test]
    fn the_browser_tool_command_does_not_run_an_npx_cmd_from_the_folder() {
        let (dir, path) = planted("npx");
        let line = crate::gate::playwright(vec!["--version".into()]);
        let run = |cmd: &mut Command| cmd.args(&line[1..]).env("PATH", &path).current_dir(&dir).output().unwrap();
        // As Pado starts it (the gate's relay): the planted npx.cmd is not run.
        run(&mut hidden_command(&line[0]));
        assert!(!dir.join("npx-ran.txt").exists());
        // Without the setting cmd.exe would have run it: the check above is the real one.
        run(hidden_command(&line[0]).env_remove(NO_CWD_LOOKUP));
        assert!(dir.join("npx-ran.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_npm_shim_does_not_run_a_node_cmd_from_the_folder() {
        // A shim the way npm writes one (codex.cmd): with no node.exe beside it, it calls `node`.
        let (dir, path) = planted("node");
        let npm = dir.with_extension("npm");
        std::fs::create_dir_all(&npm).unwrap();
        let shim = npm.join("agent.cmd");
        std::fs::write(&shim, "@node \"%~dp0agent.js\" %*\r\n").unwrap();
        let run = |cmd: &mut Command| cmd.arg("--version").env("PATH", &path).current_dir(&dir).output().unwrap();
        run(&mut hidden_command(shim.to_str().unwrap()));
        assert!(!dir.join("node-ran.txt").exists());
        run(hidden_command(shim.to_str().unwrap()).env_remove(NO_CWD_LOOKUP));
        assert!(dir.join("node-ran.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&npm);
    }

    #[test]
    fn a_process_in_a_kill_on_close_job_ends_when_the_job_is_closed() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // A child that would wait half a minute, and one of its own under it.
        let mut child = hidden_command("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let job = kill_on_close_job().unwrap();
        assert_ne!(unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as _) }, 0);
        let start = std::time::Instant::now();
        unsafe { CloseHandle(job) };
        child.wait().unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }
}
