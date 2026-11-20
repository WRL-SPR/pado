//! The code mode's runner (docs/code-mode-plan.md): runs a saved flow (library/<name>/flow.js) in a
//! task's browser without any AI, through runner.mjs on a pinned playwright-core. Every acting
//! step goes through the verification gate (gate.rs), so a risky one stops and asks as it would
//! for an agent.
//!
//! A shell says which browser (a task browser's relay, taskbrowser.rs) and which gate; this module
//! installs the runner, starts it under Node's permission model and reads its steps.
//!
//! Installing downloads playwright-core from npm: [`ensure_runner`] does that only when the
//! pinned version isn't there, and a shell that wants to ask first looks at [`installed`].
use crate::proc::hidden_command;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The exact playwright-core the runner is written for.
pub const PLAYWRIGHT_CORE: &str = "playwright-core@1.64.1";
const RUNNER: &str = include_str!("runner.mjs");
/// The runner stops itself after two minutes of running time (not counting the gate's
/// questions); this is the hard stop in case it hangs.
pub const LIMIT: Duration = Duration::from_secs(15 * 60);
/// The most a flow's input may hold: names and values, as text.
pub const MAX_INPUT: usize = 32;

/// Where the runner and its playwright-core live, in Pado's data folder.
pub fn runner_dir(host: &dyn crate::Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("servers").join("flow-runner"))
}

/// Whether the pinned playwright-core is there, so running needs no download.
pub fn installed(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("node_modules").join("playwright-core").join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["version"].as_str().map(String::from))
        .as_deref()
        == PLAYWRIGHT_CORE.split('@').nth(1)
}

/// Installs the pinned playwright-core the first time (a download from npm), and writes this
/// version's runner. Returns the runner script.
pub fn ensure_runner(dir: &Path) -> Result<PathBuf, String> {
    static INSTALLING: Mutex<()> = Mutex::new(());
    let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !installed(dir) {
        crate::net::allow("https://registry.npmjs.org/")?;
        if !dir.join("package.json").is_file() {
            std::fs::write(dir.join("package.json"), r#"{ "private": true, "type": "module" }"#).map_err(|e| e.to_string())?;
        }
        let out = hidden_command("cmd")
            .current_dir(dir)
            .args(["/C", "npm", "install", "--no-fund", "--no-audit", "--save-exact", PLAYWRIGHT_CORE])
            .output()
            .map_err(|e| format!("npm을 실행하지 못했어요 (Node.js가 필요해요): {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("흐름 실행기를 설치하지 못했어요: {}", err.lines().last().unwrap_or("")));
        }
    }
    let script = dir.join("runner.mjs");
    if std::fs::read_to_string(&script).ok().as_deref() != Some(RUNNER) {
        std::fs::write(&script, RUNNER).map_err(|e| e.to_string())?;
    }
    Ok(script)
}

/// A flow's file in the library, when there is such a flow.
pub fn flow_file(library: &Path, name: &str) -> Result<PathBuf, String> {
    let flow = library.join(name).join("flow.js");
    if !crate::library::valid_name(name) || !flow.is_file() {
        return Err("그런 흐름이 없어요".into());
    }
    Ok(flow)
}

/// A flow's input typed on one line: `name=value`, more after " || ". Names are plain words; at
/// most [`MAX_INPUT`] of them, each value up to 2,000 characters.
pub fn parse_input(line: &str) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut input = serde_json::Map::new();
    for part in line.split(" || ").map(str::trim).filter(|p| !p.is_empty()) {
        let (name, value) = part.split_once('=').map(|(n, v)| (n.trim(), v.trim())).filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_')).ok_or("입력값은 이름=값 꼴로 적어 주세요 (여럿이면 \" || \"로 나눠요)")?;
        if input.len() >= MAX_INPUT || value.chars().count() > 2000 {
            return Err(format!("입력값은 {MAX_INPUT}개까지, 값마다 2,000자까지예요"));
        }
        input.insert(name.to_string(), serde_json::Value::String(value.to_string()));
    }
    Ok(input)
}

/// One thing a flow asks for when it runs.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Input {
    pub name: String,
    /// A value typed into a secret field: never recorded, asked for at each run.
    pub secret: bool,
    /// What was typed when the flow was recorded (never for a secret).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
}

/// A flow drafted from a task's browser actions.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub skill_md: String,
    pub flow_js: String,
    pub inputs: Vec<Input>,
}

/// The most recorded steps a draft is made from (the gate keeps 500 for a task).
pub const MAX_DRAFT_STEPS: usize = 500;

fn js(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}
/// An input's name from a field's label: letters, digits and _ only, not taken yet.
fn input_name(label: &str, taken: &mut Vec<String>) -> String {
    let mut base = String::new();
    for c in label.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c) {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('_') {
            base.push('_');
        }
    }
    let mut base: String = base.trim_end_matches('_').chars().take(40).collect();
    if base.is_empty() {
        base = "value".into();
    }
    if base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("v_{base}");
    }
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base}_{n}");
        n += 1;
    }
    taken.push(name.clone());
    name
}
/// Playwright's locator for a recorded element: by role and accessible name when known.
fn locate(t: &serde_json::Value) -> String {
    match (t["role"].as_str().filter(|r| !r.is_empty()), t["name"].as_str().filter(|n| !n.is_empty())) {
        (Some(role), Some(name)) => format!("page.getByRole({}, {{ name: {} }})", js(role), js(name)),
        (None, Some(name)) => format!("page.getByText({})", js(name)),
        _ => format!("page.getByText({}) /* 요소를 확인해 주세요 */", js(t["element"].as_str().filter(|e| !e.is_empty()).unwrap_or("?"))),
    }
}

/// A draft flow from a task's browser actions as the gate recorded them (`gate::steps`). The
/// first page opened becomes the `url` input; what was typed becomes inputs too, and a secret
/// field's value was never recorded. The user checks the draft before using it.
pub fn draft(name: &str, description: &str, steps: &[serde_json::Value]) -> Result<Draft, String> {
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if !crate::library::valid_name(name) {
        return Err("이름은 영문, 숫자, -, _로 64자까지 적어 주세요".into());
    }
    if description.is_empty() || description.chars().count() > 300 {
        return Err("무엇을 하는 흐름인지 300자 안으로 적어 주세요".into());
    }
    if steps.is_empty() {
        return Err("이 작업에서 에이전트가 브라우저로 한 동작이 아직 없어요".into());
    }
    let steps = &steps[..steps.len().min(MAX_DRAFT_STEPS)];
    let mut taken = vec!["url".to_string()];
    let mut inputs: Vec<Input> = vec![];
    let mut lines: Vec<String> = vec![];
    let mut first_url: Option<String> = None;
    let mut ask = |label: &str, secret: bool, example: Option<&str>, inputs: &mut Vec<Input>| {
        let name = input_name(label, &mut taken);
        // An example stays on one line of SKILL.md.
        inputs.push(Input { name: name.clone(), secret, example: example.filter(|_| !secret).map(|e| e.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()) });
        name
    };
    let label = |t: &serde_json::Value, or: &str| ["field", "name", "element"].iter().find_map(|k| t[*k].as_str().filter(|v| !v.is_empty())).unwrap_or(or).to_string();
    for s in steps {
        let tool = s["tool"].as_str().unwrap_or("");
        match tool {
            "browser_navigate" => {
                let to = s["to"].as_str().unwrap_or("");
                if first_url.is_none() {
                    first_url = Some(to.to_string());
                    lines.push("await page.goto(input.url);".into());
                } else {
                    lines.push(format!("await page.goto({});", js(to)));
                }
            }
            "browser_click" => lines.push(format!("await {}.click();", locate(&s["target"]))),
            "browser_hover" => lines.push(format!("await {}.hover();", locate(&s["target"]))),
            "browser_type" => {
                let n = ask(&label(&s["target"], "text"), s["secret"] == true, s["text"].as_str(), &mut inputs);
                lines.push(format!("await {}.fill(input.{n});", locate(&s["target"])));
                if s["submit"] == true {
                    lines.push("await page.keyboard.press(\"Enter\");".into());
                }
            }
            "browser_fill_form" => {
                for f in s["fields"].as_array().into_iter().flatten() {
                    let n = ask(&label(f, "field"), f["secret"] == true, f["value"].as_str(), &mut inputs);
                    lines.push(format!("await {}.fill(input.{n});", locate(f)));
                }
            }
            "browser_select_option" => lines.push(format!("await {}.selectOption({});", locate(&s["target"]), if s["values"].is_array() { s["values"].to_string() } else { "[]".into() })),
            "browser_press_key" => lines.push(format!("await page.keyboard.press({});", js(s["key"].as_str().unwrap_or("")))),
            "browser_drag" => lines.push(format!("await {}.dragTo({});", locate(&s["from"]), locate(&s["to"]))),
            "browser_handle_dialog" => lines.push(format!("page.once(\"dialog\", (d) => d.{}());", if s["accept"] == true { "accept" } else { "dismiss" })),
            "browser_file_upload" | "browser_drop" => lines.push("// 파일 올리기: 이 단계는 사용자가 고른 파일로 바꿔 주세요 (input.files).".into()),
            // A tool's name is the agent's word: only plain names go into the script's comment.
            other => lines.push(format!("// {}: 자동으로 옮기지 못한 단계예요. 확인해 주세요.", other.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect::<String>())),
        }
    }
    let flow_js = format!(
        "// Pado가 작업의 브라우저 동작으로 만든 초안이에요. 실행 전에 확인해 주세요.\n// page: 작업의 브라우저 탭, input: SKILL.md의 입력값.\nexport default async function run(page, input) {{\n{}\n}}\n",
        lines.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
    );
    let mut input_lines = vec![format!("- `url`: 시작 주소{}", first_url.as_deref().filter(|u| !u.is_empty()).map(|u| format!(" (녹화할 때: {u})")).unwrap_or_default())];
    input_lines.extend(inputs.iter().map(|i| match (&i.example, i.secret) {
        (_, true) => format!("- `{}`: 비밀값이에요. 녹화하지 않았으니 실행할 때 받아야 해요.", i.name),
        (Some(example), _) => format!("- `{}` (녹화할 때: {example})", i.name),
        _ => format!("- `{}`", i.name),
    }));
    let skill_md = format!(
        "---\nname: {name}\ndescription: {description}\npado-kind: flow\n---\n\n# {name}\n\n{description}\n\n## 입력값\n\n{}\n\n## 쓰는 법\n\n`flow.js`를 Pado 브라우저에서 실행해요. 단계마다 검증 관문이 위험한 동작(결제, 삭제, 비밀번호 입력 등)을 물어요.\n녹화된 {}단계로 만든 초안이라, 처음 쓰기 전에 각 단계의 요소가 맞는지 확인해 주세요.\n",
        input_lines.join("\n"),
        steps.len()
    );
    Ok(Draft { skill_md, flow_js, inputs })
}

/// A flow's inputs, read back from the "## 입력값" list of its SKILL.md (as [`draft`] writes it).
pub fn inputs(skill_md: &str) -> Vec<Input> {
    let mut found = vec![];
    let mut inside = false;
    for line in skill_md.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            inside = title.trim() == "입력값";
            continue;
        }
        let Some((name, rest)) = line.strip_prefix("- `").filter(|_| inside).and_then(|l| l.split_once('`')) else { continue };
        if found.len() >= MAX_INPUT || name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let secret = rest.contains("비밀");
        let example = rest.rsplit_once("녹화할 때: ").and_then(|(_, e)| e.trim_end().strip_suffix(')')).filter(|_| !secret).map(String::from);
        found.push(Input { name: name.to_string(), secret, example });
    }
    found
}

/// The inputs as the line a run is typed on (`parse_input` reads it back): the recorded values to
/// start from, a secret left empty to fill in.
pub fn input_line(inputs: &[Input]) -> String {
    inputs.iter().map(|i| format!("{}={}", i.name, i.example.as_deref().unwrap_or("").replace(" || ", " | "))).collect::<Vec<_>>().join(" || ")
}

/// What one run needs.
pub struct Run<'a> {
    /// The runner script ([`ensure_runner`]).
    pub script: &'a Path,
    pub flow: &'a Path,
    /// Where the browser to run in is reached (`taskbrowser::ensure`), its token and all.
    pub cdp: &'a str,
    /// The address of the tab to run in, when known; else the last tab.
    pub page_url: &'a str,
    /// Whose task this is: the gate's questions wait there.
    pub space: &'a str,
    /// The gate's port and token (`gate::ensure`).
    pub gate: (u16, String),
    pub input: serde_json::Map<String, serde_json::Value>,
}

/// Runs a flow and returns the runner's "done" line; each step is handed to `step` as it comes.
/// Waits for the run (and for the user's answers to the gate): never for a UI thread.
pub fn run(r: Run, mut step: impl FnMut(serde_json::Value)) -> Result<serde_json::Value, String> {
    let dir = r.script.parent().ok_or("흐름 실행기의 폴더를 찾지 못했어요")?;
    // Playwright writes a little when it connects; it gets a temp folder of its own for that.
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    // Node's permission model: the runner may read only its own folder and the flow, write only
    // its temp folder, and may not start processes, workers or addons. (Network stays open for
    // CDP and the gate.)
    let mut child = hidden_command("node")
        .args(["--permission", "--allow-net"])
        .arg(format!("--allow-fs-read={}", dir.display()))
        .arg(format!("--allow-fs-read={}", r.flow.display()))
        .arg(format!("--allow-fs-write={}", tmp.display()))
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .arg(r.script)
        .args([r.flow.to_string_lossy().into_owned(), r.space.to_string(), r.page_url.to_string()])
        // The browser's address holds its token: never on a command line.
        .env("PADO_CDP_ENDPOINT", r.cdp)
        .env("PADO_GATE_PORT", r.gate.0.to_string())
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Node.js로 실행하지 못했어요: {e}"))?;
    {
        // The gate token first (kept out of the environment), then the input.
        let mut stdin = child.stdin.take().ok_or("흐름 실행기에 입력을 주지 못했어요")?;
        let _ = stdin.write_all(format!("{}\n{}", r.gate.1, serde_json::Value::Object(r.input)).as_bytes());
    }
    let stderr = child.stderr.take().ok_or("흐름 실행기의 오류를 읽지 못했어요")?;
    let last_err = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last());
    let pid = child.id();
    // Ends the run after the limit, unless told it finished first (the id could be reused later).
    let (finished, wait) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(LIMIT) {
            let _ = hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
        }
    });
    let mut done = None;
    let stdout = child.stdout.take().ok_or("흐름 실행기의 답을 읽지 못했어요")?;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        if v["type"] == "done" {
            done = Some(v);
        } else {
            step(v);
        }
    }
    let _ = child.wait();
    let _ = finished.send(());
    // No "done" line: Node too old for --permission, or the runner died. Say what it said last.
    let err = last_err.join().ok().flatten().unwrap_or_default();
    done.ok_or_else(|| match err.contains("--permission") || err.contains("bad option") {
        true => "흐름 실행에는 Node.js 23 이상이 필요해요".to_string(),
        false if err.is_empty() => "흐름 실행기가 멈췄어요".to_string(),
        false => format!("흐름 실행기가 멈췄어요: {err}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_read_from_a_line_and_a_flow_must_be_there() {
        let input = parse_input("url=https://example.com/a?b=c || name = 한글 값 ").unwrap();
        assert_eq!((input["url"].as_str(), input["name"].as_str()), (Some("https://example.com/a?b=c"), Some("한글 값")));
        assert!(parse_input("").unwrap().is_empty());
        for bad in ["novalue", "=x", "a b=c", "x=1 || y"] {
            assert!(parse_input(bad).is_err(), "{bad}");
        }
        let many: Vec<String> = (0..=MAX_INPUT).map(|i| format!("k{i}=v")).collect();
        assert!(parse_input(&many.join(" || ")).is_err());

        let library = std::env::temp_dir().join(format!("pado-flows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&library);
        std::fs::create_dir_all(library.join("open-page")).unwrap();
        assert!(flow_file(&library, "open-page").is_err());
        std::fs::write(library.join("open-page").join("flow.js"), "export default async () => {}").unwrap();
        assert!(flow_file(&library, "open-page").is_ok());
        assert!(flow_file(&library, "../open-page").is_err() && flow_file(&library, "none").is_err());
        // Nothing installed there: running would need the download first.
        assert!(!installed(&library));
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn a_draft_is_made_from_recorded_steps_and_read_back() {
        use serde_json::json;
        let steps = vec![
            json!({ "tool": "browser_navigate", "to": "https://shop.test/login" }),
            json!({ "tool": "browser_type", "target": { "role": "textbox", "name": "이메일" }, "text": "a@b.test" }),
            json!({ "tool": "browser_type", "target": { "role": "textbox", "name": "Password" }, "text": null, "secret": true, "submit": true }),
            json!({ "tool": "browser_fill_form", "fields": [{ "field": "Search", "role": "textbox", "name": "Search", "value": "shoes || x" }, { "name": "Card number", "value": null, "secret": true }] }),
            json!({ "tool": "browser_click", "target": { "role": "button", "name": "Say \"hi\"" } }),
            json!({ "tool": "browser_click", "target": { "element": "the cart" } }),
            json!({ "tool": "browser_navigate", "to": "https://shop.test/cart" }),
            json!({ "tool": "browser_select_option", "target": { "role": "combobox", "name": "Size" }, "values": ["M"] }),
            json!({ "tool": "browser_handle_dialog", "accept": false }),
            json!({ "tool": "browser_weird\n}; evil()" }),
        ];
        let d = draft("checkout", "장바구니까지\n가요", &steps).unwrap();
        assert!(d.flow_js.contains("await page.goto(input.url);") && d.flow_js.contains("await page.goto(\"https://shop.test/cart\");"));
        assert!(d.flow_js.contains("page.getByRole(\"textbox\", { name: \"이메일\" }).fill(input.이메일);"));
        assert!(d.flow_js.contains(".fill(input.password);\n  await page.keyboard.press(\"Enter\");"));
        assert!(d.flow_js.contains("getByRole(\"button\", { name: \"Say \\\"hi\\\"\" }).click();") && d.flow_js.contains("page.getByText(\"the cart\") /* 요소를 확인해 주세요 */.click();"));
        assert!(d.flow_js.contains(".selectOption([\"M\"]);") && d.flow_js.contains("d.dismiss()"));
        // A tool's name can't end the comment and add code.
        assert!(d.flow_js.contains("// browser_weirdevil: ") && !d.flow_js.contains("evil()"));
        assert!(d.skill_md.contains("description: 장바구니까지 가요\npado-kind: flow") && d.skill_md.contains("녹화된 10단계"));
        assert!(!d.skill_md.contains("4111") && d.skill_md.contains("- `url`: 시작 주소 (녹화할 때: https://shop.test/login)"));
        let names: Vec<(&str, bool)> = d.inputs.iter().map(|i| (i.name.as_str(), i.secret)).collect();
        assert_eq!(names, [("이메일", false), ("password", true), ("search", false), ("card_number", true)]);

        // Read back from SKILL.md, and typed on a line a run can read.
        let back = inputs(&d.skill_md);
        assert_eq!(back.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["url", "이메일", "password", "search", "card_number"]);
        assert_eq!((back[0].example.as_deref(), back[2].secret, back[2].example.as_deref()), (Some("https://shop.test/login"), true, None));
        let line = input_line(&back);
        assert_eq!(line, "url=https://shop.test/login || 이메일=a@b.test || password= || search=shoes | x || card_number=");
        let read = parse_input(&line).unwrap();
        assert_eq!((read.len(), read["이메일"].as_str(), read["password"].as_str()), (5, Some("a@b.test"), Some("")));

        // Names stay apart, and nothing is drafted from nothing or under a bad name.
        let twice = [json!({ "tool": "browser_type", "target": { "name": "1 Name" }, "text": "a" }), json!({ "tool": "browser_type", "target": { "name": "1 name" }, "text": "b" }), json!({ "tool": "browser_type", "target": {}, "text": "c" })];
        assert_eq!(draft("x", "y", &twice).unwrap().inputs.iter().map(|i| i.name.clone()).collect::<Vec<_>>(), ["v_1_name", "v_1_name_2", "text"]);
        assert!(draft("x", "y", &[]).is_err() && draft("../x", "y", &twice).is_err() && draft("x", " ", &twice).is_err());
        assert!(inputs("# x\n\n입력값: url\n").is_empty());
    }

    /// The runner Pado installed (the app's data folder), copied: a test needs no download.
    #[cfg(all(windows, feature = "cdp"))]
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// A flow in a real task browser, reached through its relay: the runner gets the address in
    /// its environment and attaches with the token. Needs Node.js 23+ and the runner installed by
    /// Pado once; starts Edge. Not run by default: `cargo test --features cdp -- --ignored real_flow`.
    #[cfg(all(windows, feature = "cdp"))]
    #[test]
    #[ignore]
    fn real_flow_runs_through_a_task_browsers_relay() {
        use serde_json::{Value, json};
        let installed_at = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("dev.pado.app").join("servers").join("flow-runner");
        assert!(installed(&installed_at), "install the flow runner in Pado first");
        let host = std::sync::Arc::new(crate::DirHost(std::env::temp_dir().join(format!("pado-flows-real-{}", std::process::id()))));
        let dir = runner_dir(&*host).unwrap();
        copy_dir(&installed_at.join("node_modules"), &dir.join("node_modules"));
        std::fs::write(dir.join("package.json"), r#"{ "private": true, "type": "module" }"#).unwrap();
        let script = ensure_runner(&dir).unwrap();
        let flow = host.0.join("flow.js");
        std::fs::write(&flow, "export default async function run(page) { return await page.title(); }").unwrap();
        let browsers = crate::taskbrowser::Browsers::default();
        let result = (|| -> Result<Value, String> {
            let endpoint = crate::taskbrowser::ensure(&*host, &browsers, "flow-test")?;
            // A page with a title, opened through the relay too.
            let (mut ws, _) = tungstenite::connect(&endpoint).map_err(|e| e.to_string())?;
            let mut id = 0;
            let mut call = |method: &str, params: Value, session: Option<&str>| -> Result<Value, String> {
                id += 1;
                let mut message = json!({ "id": id, "method": method, "params": params });
                if let Some(s) = session {
                    message["sessionId"] = json!(s);
                }
                ws.send(tungstenite::Message::Text(message.to_string().into())).map_err(|e| e.to_string())?;
                loop {
                    if let tungstenite::Message::Text(t) = ws.read().map_err(|e| e.to_string())? {
                        let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
                        if v["id"] == id {
                            return Ok(v["result"].clone());
                        }
                    }
                }
            };
            let targets = call("Target.getTargets", json!({}), None)?;
            let page = targets["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page").ok_or("no page")?.clone();
            let session = call("Target.attachToTarget", json!({ "targetId": page["targetId"], "flatten": true }), None)?["sessionId"].as_str().ok_or("no session")?.to_string();
            call("Page.navigate", json!({ "url": "data:text/html,<title>relay-flow</title>" }), Some(&session))?;
            std::thread::sleep(Duration::from_secs(1));
            let gate = crate::gate::Gate::default();
            let way_in = crate::gate::ensure(host.clone(), &gate)?;
            run(Run { script: &script, flow: &flow, cdp: &endpoint, page_url: "", space: "flow-test", gate: way_in, input: Default::default() }, |_| {})
        })();
        crate::taskbrowser::close_all(&browsers);
        std::thread::sleep(Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&host.0);
        let done = result.unwrap();
        assert_eq!(done["ok"], true, "{done}");
        assert_eq!(done["result"], "relay-flow");
    }

}
