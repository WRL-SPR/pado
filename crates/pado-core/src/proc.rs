//! Starting other programs: without a console window, and with the PATH Windows has now.
use std::process::Command;

/// Builds a command that never opens a console window on Windows.
pub fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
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
    let read = |key: &str| -> Option<String> {
        use std::os::windows::process::CommandExt;
        let out = Command::new("reg").args(["query", key, "/v", "Path"]).creation_flags(0x0800_0000).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let line = text.lines().find(|l| l.trim_start().to_ascii_lowercase().starts_with("path "))?;
        let value = line.splitn(2, "REG_").nth(1)?.split_once(char::is_whitespace)?.1.trim().to_string();
        Some(expand(&value))
    };
    let machine = read(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment")?;
    let user = read(r"HKCU\Environment").unwrap_or_default();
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

