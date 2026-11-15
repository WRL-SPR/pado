//! The agent's desktop tool (ROADMAP.md 13, "여러 커서로 컴퓨터 사용"): Cua-Driver (MIT,
//! github.com/trycua/cua), an MCP server that works desktop apps through Windows UI Automation and
//! window messages without taking the user's mouse or keyboard, and draws each agent's own cursor
//! in a click-through window of its own.
//!
//! Pado neither bundles nor downloads it: it uses a copy the user put in place ([`driver`]).
//! Each agent run starts its own `cua-driver mcp` (one process, gone when the run ends), behind
//! the gate's relay like the browser tool, so a risky desktop action waits for the user. The
//! rules for which actions are risky are here ([`classify`]); the relay applies them.
//!
//! What the driver would fetch or report by itself is turned off for the runs Pado starts
//! ([`env`]): usage reports, the update check, and its script tool.

use crate::Host;
use crate::gate::{Finding, Level};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;

/// The release Pado was checked with (docs/native-editor.md), and the one it offers to fetch.
pub const CHECKED_VERSION: &str = "0.51.5";
/// Where that release's Windows build is, as Cua published it.
pub const RELEASE_URL: &str = "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.51.5/cua-driver-rs-0.51.5-windows-x86_64.zip";
/// Its SHA-256 from the release's SHA256SUMS: nothing else is ever unpacked.
pub const RELEASE_SHA256: &str = "ea15aa5d1c6701a142a3377d023af72aa65c2a62fc862a8ad68c8700e81dce18";
/// Its size, for the question asked before fetching it.
pub const RELEASE_BYTES: u64 = 32_366_334;
/// A download larger than this is given up on.
pub const DOWNLOAD_MAX: u64 = 64 << 20;
/// The driver Pado fetched is offered for removal (storage.rs) after this long unused.
pub const UNUSED_DAYS: u64 = 30;

/// Pado's own copy of the driver: one version only, replaced whole by the next.
pub fn own_dir(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("tools").join("cua-driver"))
}

/// Where the driver is: `PADO_CUA_DRIVER` (a path to `cua-driver.exe`), Pado's own copy
/// ([`own_dir`]), or where Cua's own installer puts it.
pub fn driver(host: &dyn Host) -> Option<PathBuf> {
    let named = std::env::var_os("PADO_CUA_DRIVER").map(PathBuf::from);
    let own = own_dir(host).ok().map(|d| d.join("cua-driver.exe"));
    let installed = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("Cua").join("cua-driver").join("bin").join("cua-driver.exe"));
    [named, own, installed].into_iter().flatten().find(|p| p.is_file())
}

/// Notes that Pado's own copy was used now: what the storage rule goes by.
pub fn mark_used(host: &dyn Host) {
    if let Some(dir) = own_dir(host).ok().filter(|d| d.is_dir()) {
        let _ = std::fs::write(dir.join(".used"), b"");
    }
}

/// When Pado's copy was last used (or put in place, if never used).
pub fn last_used(host: &dyn Host) -> Option<std::time::SystemTime> {
    let dir = own_dir(host).ok().filter(|d| d.is_dir())?;
    [dir.join(".used"), dir.join("cua-driver.exe")].iter().find_map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

/// Whether `zip` is the release Pado offers, byte for byte.
#[cfg(feature = "desktop-install")]
pub fn is_release(zip: &[u8]) -> bool {
    use sha2::{Digest, Sha256};
    let hex: String = Sha256::digest(zip).iter().map(|b| format!("{b:02x}")).collect();
    hex == RELEASE_SHA256
}

/// Puts the release in place as Pado's own copy, from the downloaded zip: only when it is the
/// release Pado offers ([`is_release`]). Unpacked aside first and then swapped in whole, so a
/// copy in use (a run holds it open) is left as it was. Nothing outside [`own_dir`] is touched:
/// no installer runs, so no start-up task, PATH or agent setting changes. Blocking.
#[cfg(feature = "desktop-install")]
pub fn install(host: &dyn Host, zip: &[u8]) -> Result<PathBuf, String> {
    if zip.len() as u64 > DOWNLOAD_MAX {
        return Err("받은 파일이 너무 커요. 설치하지 않았어요".into());
    }
    if !is_release(zip) {
        return Err("받은 파일이 Cua가 공개한 것과 달라요(SHA-256이 맞지 않아요). 설치하지 않았어요".into());
    }
    let target = own_dir(host)?;
    let tools = target.parent().ok_or("도구 폴더가 없어요")?.to_path_buf();
    let staging = tools.join("cua-driver.new");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| -> Result<PathBuf, String> {
        let file = staging.join("release.zip");
        std::fs::write(&file, zip).map_err(|e| e.to_string())?;
        // Windows' own tar reads zip files and refuses paths that lead out of the folder.
        let out = crate::proc::hidden_command("tar").arg("-xf").arg(&file).arg("-C").arg(&staging).output().map_err(|e| format!("압축을 풀지 못했어요: {e}"))?;
        if !out.status.success() {
            return Err(format!("압축을 풀지 못했어요: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        let _ = std::fs::remove_file(&file);
        // The zip holds one folder with the driver in it.
        let inner = std::fs::read_dir(&staging).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.join("cua-driver.exe").is_file()).ok_or("받은 파일에 드라이버가 없어요")?;
        let old = tools.join("cua-driver.old");
        let _ = std::fs::remove_dir_all(&old);
        if target.exists() {
            std::fs::rename(&target, &old).map_err(|_| "데스크톱 도구가 지금 쓰이고 있어요. 에이전트의 차례가 끝난 뒤에 다시 해 주세요".to_string())?;
        }
        std::fs::rename(&inner, &target).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&old);
        std::fs::write(target.join("VERSION"), CHECKED_VERSION).map_err(|e| e.to_string())?;
        Ok(target.join("cua-driver.exe"))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// What the driver is started with: no usage reports, no update check, no agent-written scripts,
/// no unrestricted mode.
pub fn env() -> BTreeMap<String, String> {
    [
        ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false"),
        ("CUA_TELEMETRY", "0"),
        ("DO_NOT_TRACK", "1"),
        ("CUA_DRIVER_RS_UPDATE_CHECK", "0"),
        ("CUA_DRIVER_DISABLE_RUN_SCRIPT", "1"),
        ("CUA_DRIVER_DISABLE_UNRESTRICTED", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// The command for one run: the driver's stdio MCP server, which owns its runtime and ends when
/// its input closes.
pub fn command(driver: &std::path::Path) -> Vec<String> {
    vec![driver.to_string_lossy().into_owned(), "mcp".into()]
}

/// Tools that only look, or only move the agent's own cursor: they pass without asking.
const LOOKING: &[&str] = &[
    "get_window_state", "get_screen_size", "get_cursor_position", "list_apps", "list_windows", "zoom", "get_guide", "get_config",
    "get_session", "list_sessions", "start_session", "end_session", "get_agent_cursor_state", "set_agent_cursor_enabled",
    "set_agent_cursor_motion", "set_agent_cursor_theme", "move_cursor", "verify_state", "health_report", "check_permissions",
    "debug_window_info", "get_recording_state", "parse_visual_regions", "get_accessibility_tree",
];

/// Why a tool is never run through Pado, or None when it may be.
pub fn refused(tool: &str) -> Option<&'static str> {
    match tool {
        "run_script" => Some("에이전트가 쓴 스크립트는 데스크톱에서 돌리지 않아요"),
        "install_extension" | "install_ffmpeg" | "set_config" | "check_for_update" => Some("도구의 설정이나 구성은 Pado가 정해요. 에이전트가 바꾸거나 받지 않아요"),
        "start_recording" | "stop_recording" | "replay_trajectory" => Some("화면 기록은 쓰지 않아요"),
        // Web pages go through the task's own browser, behind its own checks.
        t if t.starts_with("browser_") || t == "page" || t == "get_browser_state" => Some("웹 페이지는 Pado의 브라우저 도구로 다뤄요"),
        _ => None,
    }
}

/// Whether a tool only looks (passes the relay without asking, when nothing is found).
pub fn looking(tool: &str) -> bool {
    LOOKING.contains(&tool)
}

/// The elements of the windows the agent has read, by their token (`<snapshot>:<row>`): the role
/// and name each token stood for, so an action on a token can be judged by what it acts on.
/// Bounded: the last few snapshots only.
#[derive(Default)]
pub struct View {
    snapshots: VecDeque<(String, HashMap<u32, (String, String)>)>,
}

const SNAPSHOTS_KEPT: usize = 8;

impl View {
    /// Takes in one reply from the driver; a window read (`snapshot_id=…` and its rows) is kept.
    pub fn update(&mut self, text: &str) {
        let Some(at) = text.find("snapshot_id=") else { return };
        let id: String = text[at + 12..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if id.is_empty() {
            return;
        }
        let mut rows = HashMap::new();
        for line in text.lines() {
            let t = line.trim_start().trim_start_matches("- ");
            let Some(rest) = t.strip_prefix('[') else { continue };
            let Some((n, rest)) = rest.split_once(']') else { continue };
            let Ok(n) = n.parse::<u32>() else { continue };
            let rest = rest.trim_start();
            let role = rest.split_whitespace().next().unwrap_or("").to_string();
            let name = rest.split('"').nth(1).unwrap_or("").to_string();
            rows.insert(n, (role, name));
        }
        self.snapshots.retain(|(s, _)| *s != id);
        self.snapshots.push_back((id, rows));
        while self.snapshots.len() > SNAPSHOTS_KEPT {
            self.snapshots.pop_front();
        }
    }

    /// The role and name of an element token, when the agent's last reads had it.
    pub fn element(&self, token: &str) -> Option<(String, String)> {
        let (id, row) = token.split_once(':')?;
        let row = row.parse::<u32>().ok()?;
        self.snapshots.iter().find(|(s, _)| s == id).and_then(|(_, rows)| rows.get(&row).cloned())
    }
}

fn arg<'a>(args: &'a serde_json::Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// Keys whose combination reaches Windows itself rather than the app.
fn system_keys(keys: &[String]) -> bool {
    let has = |k: &str| keys.iter().any(|x| x.eq_ignore_ascii_case(k));
    has("win") || has("windows") || has("meta") || (has("alt") && (has("f4") || has("tab"))) || (has("ctrl") && has("alt") && (has("delete") || has("del"))) || (has("ctrl") && has("shift") && has("escape"))
}

/// What a desktop tool call is about to do and the rules it trips: (subject, findings).
pub fn classify(tool: &str, args: &serde_json::Value, view: &View) -> (String, Vec<Finding>) {
    let mut out = Vec::new();
    let mut f = |level, rule: &str, text: String| out.push(Finding { level, rule: rule.into(), text });
    let element = |args: &serde_json::Value| {
        let token = arg(args, "element_token");
        match view.element(token) {
            Some((role, name)) if !name.is_empty() => (format!("{role} {name}"), format!("\"{name}\"")),
            Some((role, _)) => (role.clone(), role),
            None if !token.is_empty() => (String::new(), "요소".into()),
            None => (String::new(), format!("창 안 ({}, {})", args.get("x").map(|v| v.to_string()).unwrap_or_default(), args.get("y").map(|v| v.to_string()).unwrap_or_default())),
        }
    };
    let foreground = args.get("delivery_mode").and_then(|v| v.as_str()) == Some("foreground") || args.get("foreground_fallback").and_then(|v| v.as_bool()) == Some(true);
    let whole_screen = arg(args, "scope") == "desktop" && args.get("pid").is_none();
    let subject = match tool {
        "click" | "double_click" | "right_click" => {
            let (all, label) = element(args);
            if let Some(w) = crate::gate::irreversible(&all) {
                f(Level::Warn, "irreversible", format!("되돌리기 어려운 동작일 수 있어요 (\"{w}\")"));
            }
            format!("{label} 누르기")
        }
        "type_text" | "set_value" => {
            let (all, label) = element(args);
            if crate::gate::sensitive(&all) {
                f(Level::Danger, "sensitive-input", "비밀번호·카드·주민등록번호 같은 칸에 입력해요".into());
            }
            if whole_screen {
                f(Level::Warn, "foreground-app", "지금 앞에 있는 앱에 입력해요".into());
            }
            format!("{label}에 입력")
        }
        "hotkey" => {
            let keys: Vec<String> = args.get("keys").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect()).unwrap_or_default();
            if system_keys(&keys) {
                f(Level::Danger, "system-key", "Windows에 직접 닿는 단축키예요(창 닫기, 앱 전환, 시작 메뉴 등)".into());
            }
            if whole_screen {
                f(Level::Warn, "foreground-app", "지금 앞에 있는 앱에 키를 보내요".into());
            }
            format!("{} 누르기", keys.join("+"))
        }
        "press_key" => format!("{} 키", arg(args, "key")),
        "invoke_menu" => {
            let path: Vec<String> = args.get("path").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect()).unwrap_or_default();
            if let Some(w) = crate::gate::irreversible(&path.join(" ")) {
                f(Level::Warn, "irreversible", format!("되돌리기 어려운 동작일 수 있어요 (\"{w}\")"));
            }
            format!("메뉴 {}", path.join(" › "))
        }
        "run_steps" => {
            // Steps name their targets by role and name, or by token: judged on all of it at once.
            let text = args.to_string();
            let tokens: Vec<String> = text.split('"').filter(|s| s.starts_with('s') && s.contains(':')).filter_map(|t| view.element(t).map(|(r, n)| format!("{r} {n}"))).collect();
            let all = format!("{text} {}", tokens.join(" "));
            if let Some(w) = crate::gate::irreversible(&all) {
                f(Level::Warn, "irreversible", format!("되돌리기 어려운 동작일 수 있어요 (\"{w}\")"));
            }
            if crate::gate::sensitive(&all) {
                f(Level::Danger, "sensitive-input", "비밀번호·카드·주민등록번호 같은 칸에 입력할 수 있어요".into());
            }
            for (inner, rule, what) in [("kill_app", "kill", "앱을 강제로 끝내요"), ("launch_app", "launch", "앱을 실행해요"), ("run_script", "script", "스크립트를 돌려요")] {
                if text_has_tool(&text, inner) {
                    f(if inner == "launch_app" { Level::Warn } else { Level::Danger }, rule, what.into());
                }
            }
            let n = args.get("steps").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
            format!("동작 {n}개 한꺼번에")
        }
        "launch_app" => {
            let what = [arg(args, "path"), arg(args, "launch_path"), arg(args, "name"), arg(args, "aumid"), arg(args, "bundle_id")].into_iter().find(|s| !s.is_empty()).unwrap_or("앱").to_string();
            f(Level::Warn, "launch", format!("앱을 실행해요: {what}"));
            format!("{what} 실행")
        }
        "kill_app" => {
            f(Level::Danger, "kill", "앱을 강제로 끝내요. 저장하지 않은 것을 잃을 수 있어요".into());
            "앱 강제 종료".into()
        }
        "bring_to_front" => {
            f(Level::Warn, "focus", "그 창을 앞으로 가져와요. 사용자가 쓰던 창이 뒤로 가요".into());
            "창을 앞으로".into()
        }
        "get_desktop_state" => {
            f(Level::Warn, "screen", "화면 전체를 찍어 에이전트에게 보내요. 다른 앱의 내용도 들어가요".into());
            "화면 전체 찍기".into()
        }
        "clipboard_read" => {
            f(Level::Warn, "clipboard", "클립보드 내용을 에이전트에게 보내요".into());
            "클립보드 읽기".into()
        }
        "clipboard_write" => {
            f(Level::Warn, "clipboard", "클립보드를 바꿔요".into());
            "클립보드 쓰기".into()
        }
        "drag" | "scroll" | "set_window_frame" => tool.to_string(),
        other if looking(other) => other.to_string(),
        // A tool this list doesn't know (a newer driver): asked, not guessed.
        other => {
            f(Level::Warn, "unknown", format!("Pado가 모르는 데스크톱 도구예요: {other}"));
            other.to_string()
        }
    };
    if foreground {
        f(Level::Warn, "foreground", "사용자의 마우스·키보드와 앞 창을 잠깐 가져가요".into());
    }
    (format!("데스크톱: {subject}"), out)
}

fn text_has_tool(text: &str, tool: &str) -> bool {
    text.contains(&format!("\"{tool}\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules(tool: &str, args: serde_json::Value, view: &View) -> Vec<(String, Level)> {
        classify(tool, &args, view).1.into_iter().map(|f| (f.rule, f.level)).collect()
    }

    #[test]
    fn desktop_actions_are_judged_by_what_they_act_on() {
        let mut view = View::default();
        view.update("window_id=1 pid=2 elements=3 snapshot_id=s0000002a\n  - [0] Window \"계산기\"\n    - [26] Button \"더하기\" [id=plusButton]\n    - [27] Button \"보내기\" [id=send]\n    - [28] Edit \"비밀번호\" [id=pw]\n");
        assert_eq!(view.element("s0000002a:26"), Some(("Button".into(), "더하기".into())));
        assert_eq!(view.element("s0000002b:26"), None);
        // An ordinary button goes through; one that sends asks; a password field is danger.
        assert!(rules("click", json!({ "element_token": "s0000002a:26" }), &view).is_empty());
        assert_eq!(rules("click", json!({ "element_token": "s0000002a:27" }), &view), [("irreversible".into(), Level::Warn)]);
        assert_eq!(rules("type_text", json!({ "element_token": "s0000002a:28", "text": "x" }), &view), [("sensitive-input".into(), Level::Danger)]);
        assert!(classify("click", &json!({ "element_token": "s0000002a:26" }), &view).0.contains("더하기"));
        // Taking the user's input or screen, or reaching Windows itself, always asks.
        assert!(rules("click", json!({ "x": 1, "y": 2, "pid": 3, "delivery_mode": "foreground" }), &view).iter().any(|(r, _)| r == "foreground"));
        assert_eq!(rules("hotkey", json!({ "keys": ["alt", "f4"], "pid": 3 }), &view), [("system-key".into(), Level::Danger)]);
        assert!(rules("hotkey", json!({ "keys": ["ctrl", "c"], "pid": 3 }), &view).is_empty());
        assert!(rules("type_text", json!({ "text": "x", "scope": "desktop" }), &view).iter().any(|(r, _)| r == "foreground-app"));
        assert_eq!(rules("kill_app", json!({ "pid": 3 }), &view), [("kill".into(), Level::Danger)]);
        assert_eq!(rules("launch_app", json!({ "name": "계산기" }), &view)[0].0, "launch");
        assert_eq!(rules("get_desktop_state", json!({}), &view)[0].0, "screen");
        assert_eq!(rules("brand_new_tool", json!({}), &view)[0].0, "unknown");
        let batch = rules("run_steps", json!({ "steps": [{ "click": { "role": "button", "name": "Submit" } }, { "kill_app": { "pid": 3 } }] }), &view);
        assert!(batch.iter().any(|(r, _)| r == "irreversible") && batch.iter().any(|(r, l)| r == "kill" && *l == Level::Danger));
        // Looking passes; scripts, the driver's own setup and web pages are refused outright.
        assert!(looking("get_window_state") && !looking("click"));
        assert!(refused("run_script").is_some() && refused("set_config").is_some() && refused("browser_click").is_some() && refused("click").is_none());
    }

    #[test]
    fn a_run_reports_nothing_and_checks_for_nothing() {
        let env = env();
        assert_eq!(env["CUA_DRIVER_RS_TELEMETRY_ENABLED"], "false");
        assert_eq!(env["CUA_DRIVER_RS_UPDATE_CHECK"], "0");
        assert_eq!(env["CUA_DRIVER_DISABLE_RUN_SCRIPT"], "1");
        assert_eq!(command(std::path::Path::new("C:/x/cua-driver.exe"))[1], "mcp");
        // Behind the gate's relay, in desktop mode, with those settings.
        let server = crate::gate::relayed_desktop("pado.exe".into(), "task-1", (1, "t".into()), command(std::path::Path::new("C:/x/cua-driver.exe")));
        assert_eq!(server.args[..5], ["--mcp-gate", "--desktop", "--space", "task-1", "--"]);
        assert_eq!((server.id.as_str(), server.name.as_str()), ("pado-desktop", "desktop"));
        assert_eq!(server.env.get("CUA_DRIVER_RS_UPDATE_CHECK").map(String::as_str), Some("0"));
        let mut view = View::default();
        for i in 0..20 {
            view.update(&format!("snapshot_id=s{i:08x}\n - [1] Button \"a\"\n"));
        }
        // Only the last snapshots are kept.
        assert!(view.element("s00000000:1").is_none() && view.element(&format!("s{:08x}:1", 19)).is_some());
    }

    #[test]
    fn an_unused_driver_is_offered_for_removal() {
        use crate::storage::{Why, clean, plan};
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-desktop-unused-{}", std::process::id())));
        let dir = own_dir(&host).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("cua-driver.exe");
        std::fs::write(&exe, b"x").unwrap();
        let now = std::time::SystemTime::now();
        // Just put in place: kept.
        assert!(!plan(&host, now).unwrap().iter().any(|r| r.why == Why::UnusedTool));
        // Unused past the limit: offered, and removed when the user says so.
        let later = now + std::time::Duration::from_secs((UNUSED_DAYS + 1) * 24 * 3600);
        let offered: Vec<_> = plan(&host, later).unwrap().into_iter().filter(|r| r.why == Why::UnusedTool).collect();
        assert_eq!(offered.len(), 1);
        // A run marks it as used.
        mark_used(&host);
        assert!(last_used(&host).is_some());
        assert_eq!(clean(&host, &offered).unwrap().removed, 1);
        assert!(!dir.exists() && driver(&host).is_none_or(|p| !p.starts_with(&host.0)));
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[cfg(feature = "desktop-install")]
    #[test]
    fn only_the_published_release_is_put_in_place() {
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-desktop-{}", std::process::id())));
        // Anything else is refused before it touches the disk.
        assert!(!is_release(b"not the release"));
        assert!(install(&host, b"not the release").unwrap_err().contains("SHA-256"));
        assert!(!own_dir(&host).unwrap().exists() && last_used(&host).is_none());
        let _ = std::fs::remove_dir_all(&host.0);
    }

    /// With the release zip at `PADO_CUA_ZIP` (fetched beforehand): unpacks it, finds the driver,
    /// and a second install replaces the first whole. Not run by default.
    #[cfg(feature = "desktop-install")]
    #[test]
    #[ignore]
    fn the_release_unpacks_into_pados_own_folder() {
        let zip = std::fs::read(std::env::var("PADO_CUA_ZIP").expect("PADO_CUA_ZIP")).unwrap();
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-desktop-real-{}", std::process::id())));
        let exe = install(&host, &zip).unwrap();
        assert!(exe.is_file() && exe.starts_with(own_dir(&host).unwrap()));
        assert_eq!(std::fs::read_to_string(own_dir(&host).unwrap().join("VERSION")).unwrap(), CHECKED_VERSION);
        assert!(last_used(&host).is_some());
        mark_used(&host);
        install(&host, &zip).unwrap();
        // Nothing left aside.
        let tools = own_dir(&host).unwrap().parent().unwrap().to_path_buf();
        assert!(!tools.join("cua-driver.new").exists() && !tools.join("cua-driver.old").exists());
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
