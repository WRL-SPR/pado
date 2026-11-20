//! The agent's cursor in a task's browser: a blue arrow where the agent points and a ring where it
//! presses, fading when it stops (ROADMAP.md, "작업 공간" step 3). One rule for every shell:
//!
//! - which pointer events were the agent's ([`from_agent`]): the user's own events happen where
//!   the real mouse is ([`mouse_position`]), while the agent's (sent through the DevTools
//!   protocol) leave the mouse where it was;
//! - how the cursor is drawn ([`page_script`], `agentcursor.js`): in a closed shadow root that
//!   takes no clicks, so neither the page nor anyone's clicks are affected.
//!
//! Only how a page asks differs. The old shell's pages ask Pado over its own scheme
//! (src-tauri/src/browser.rs). A task browser that is a window of its own (the native app's,
//! [`crate::taskbrowser`]) is watched over its DevTools relay ([`watch`], feature `cdp`): Pado puts
//! the script in a world of its own beside each page's, which the page can't see or reach, and
//! answers there. Pado never sends input, never takes the focus and never moves the mouse.

/// How far (physical pixels) an event may be from the real mouse and still be the user's.
const SLACK: f64 = 6.0;

/// The drawing, as a function of how the page asks (see agentcursor.js).
const DRAW: &str = include_str!("agentcursor.js");

/// The script that draws the agent's cursor in a page. `ask` is a JavaScript function
/// `(x, y, down) => bool | Promise<bool>`: whether a pointer event at physical screen point
/// (x, y) was the agent's.
pub fn page_script(ask: &str) -> String {
    format!("{DRAW}({ask});\n")
}

/// Whether a pointer event at physical screen point (x, y) came from the agent, given where the
/// real mouse is. Without the mouse's position nothing counts as the agent's.
pub fn from_agent(x: f64, y: f64, mouse: Option<(f64, f64)>) -> bool {
    mouse.is_some_and(|(mx, my)| (mx - x).abs() > SLACK || (my - y).abs() > SLACK)
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetCursorPos(point: *mut [i32; 2]) -> i32;
}

/// Where the real mouse is, in physical screen pixels (in a process that is aware of the
/// screen's scale, as both shells are). Read straight from Windows, so it may be called from any
/// thread.
#[cfg(windows)]
pub fn mouse_position() -> Option<(f64, f64)> {
    let mut point = [0i32; 2];
    // Safety: GetCursorPos writes one POINT (two i32s) into the buffer it is given.
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point[0] as f64, point[1] as f64))
}
#[cfg(not(windows))]
pub fn mouse_position() -> Option<(f64, f64)> {
    None
}

/// The world Pado's script runs in, beside each page's own.
#[cfg(feature = "cdp")]
const WORLD: &str = "pado-agent-cursor";
/// The function the script reports through; it exists only in Pado's world.
#[cfg(feature = "cdp")]
const BINDING: &str = "__padoPointer";

/// How the script asks in a watched browser: through the binding, answered by [`watch`] calling
/// `__padoPointerReply` in the same world. An answer that doesn't come within a second is "no".
/// The binding is looked up at each event: in a new page the script may run before the browser
/// has added it to the world.
#[cfg(feature = "cdp")]
const CDP_ASK: &str = r#"(() => {
  const wait = new Map();
  let n = 0;
  globalThis.__padoPointerReply = (id, agent) => { const done = wait.get(id); wait.delete(id); if (done) done(agent); };
  return (x, y, down) => typeof globalThis.__padoPointer !== "function" ? false : new Promise((done) => {
    const id = n = (n + 1) % 1000000;
    wait.set(id, done);
    setTimeout(() => { if (wait.delete(id)) done(false); }, 1000);
    globalThis.__padoPointer(JSON.stringify([id, x, y, down ? 1 : 0]));
  });
})()"#;

/// Draws the agent's cursor in every page of the task browser reached at `endpoint` (its relay,
/// [`crate::taskbrowser::ensure`]), from now until the browser ends: one thread, which ends with
/// the browser's connection.
#[cfg(feature = "cdp")]
pub fn watch(endpoint: String) {
    let _ = std::thread::Builder::new().name("pado-agent-cursor".into()).spawn(move || {
        // The address holds the browser's token: never printed.
        if let Err(e) = cdp::run(&endpoint) {
            eprintln!("agent cursor: {e}");
        }
    });
}

#[cfg(feature = "cdp")]
mod cdp {
    use super::{BINDING, CDP_ASK, WORLD};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use tungstenite::Message;

    /// What an answer from the browser is for.
    enum Then {
        Nothing,
        /// The page's frames: make Pado's world in its main frame.
        Frames(String),
    }

    pub(super) fn run(endpoint: &str) -> Result<(), String> {
        if !endpoint.starts_with("ws://127.0.0.1:") {
            return Err("the browser's endpoint is not on this computer".into());
        }
        let (mut socket, _) = tungstenite::connect(endpoint).map_err(|e| e.to_string())?;
        // Once per world, however many times it is handed over.
        let script = format!("if (!globalThis.__padoPointerReply) {{ {} }}", super::page_script(CDP_ASK));
        let mut next = 0u64;
        let mut waiting: HashMap<u64, Then> = HashMap::new();
        let mut send = |socket: &mut tungstenite::WebSocket<_>, waiting: &mut HashMap<u64, Then>, session: Option<&str>, method: &str, params: Value, then: Then| -> Result<(), String> {
            next += 1;
            let mut message = json!({"id": next, "method": method, "params": params});
            if let Some(session) = session {
                message["sessionId"] = json!(session);
            }
            waiting.insert(next, then);
            socket.send(Message::Text(message.to_string().into())).map_err(|e| e.to_string())
        };
        // Every page there is and every page opened from now on, without holding any of them up.
        send(&mut socket, &mut waiting, None, "Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true}), Then::Nothing)?;
        loop {
            let text = match socket.read().map_err(|e| e.to_string())? {
                Message::Text(text) => text,
                Message::Close(_) => return Ok(()),
                _ => continue,
            };
            let Ok(message) = serde_json::from_str::<Value>(&text) else { continue };
            if let Some(id) = message["id"].as_u64() {
                match waiting.remove(&id) {
                    Some(Then::Frames(s)) => {
                        if let Some(frame) = message["result"]["frameTree"]["frame"]["id"].as_str() {
                            send(&mut socket, &mut waiting, Some(&s), "Page.createIsolatedWorld", json!({"frameId": frame, "worldName": WORLD}), Then::Nothing)?;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let params = &message["params"];
            match message["method"].as_str() {
                Some("Target.attachedToTarget") if params["targetInfo"]["type"] == "page" => {
                    let Some(s) = params["sessionId"].as_str().map(String::from) else { continue };
                    // The page's runtime reports its worlds (and its console, which is passed
                    // by): a binding for a world by name reaches it only then, and each new world
                    // of Pado's is where the script is put. The browser makes one in every new
                    // document for the script added here, but doesn't reliably run it there.
                    send(&mut socket, &mut waiting, Some(&s), "Runtime.enable", json!({}), Then::Nothing)?;
                    send(&mut socket, &mut waiting, Some(&s), "Runtime.addBinding", json!({"name": BINDING, "executionContextName": WORLD}), Then::Nothing)?;
                    send(&mut socket, &mut waiting, Some(&s), "Page.addScriptToEvaluateOnNewDocument", json!({"source": script, "worldName": WORLD}), Then::Nothing)?;
                    send(&mut socket, &mut waiting, Some(&s), "Page.getFrameTree", json!({}), Then::Frames(s.clone()))?;
                }
                Some("Runtime.executionContextCreated") if params["context"]["name"] == WORLD => {
                    let (Some(s), Some(context)) = (message["sessionId"].as_str().map(String::from), params["context"]["id"].as_i64()) else { continue };
                    send(&mut socket, &mut waiting, Some(&s), "Runtime.evaluate", json!({"expression": script, "contextId": context}), Then::Nothing)?;
                }
                Some("Runtime.bindingCalled") if params["name"] == BINDING => {
                    let (Some(s), Some(context)) = (message["sessionId"].as_str().map(String::from), params["executionContextId"].as_i64()) else { continue };
                    let Some((id, x, y)) = report(params["payload"].as_str().unwrap_or("")) else { continue };
                    let agent = super::from_agent(x, y, super::mouse_position());
                    send(&mut socket, &mut waiting, Some(&s), "Runtime.evaluate", json!({"expression": format!("__padoPointerReply({id},{agent})"), "contextId": context}), Then::Nothing)?;
                }
                _ => {}
            }
            // Answers nobody waits for (a page that went away) are not kept.
            if waiting.len() > 256 {
                waiting.retain(|_, then| !matches!(then, Then::Nothing));
            }
        }
    }

    /// A report from the script: `[id, x, y, down]`, plain numbers only.
    pub(super) fn report(payload: &str) -> Option<(u32, f64, f64)> {
        let v: Vec<f64> = serde_json::from_str(payload).ok()?;
        let (id, x, y) = (*v.first()?, *v.get(1)?, *v.get(2)?);
        (v.len() == 4 && id.fract() == 0.0 && (0.0..1e6).contains(&id) && x.is_finite() && y.is_finite()).then_some((id as u32, x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_agent_pointer_from_users() {
        // The user's own event happens where the mouse is (give or take rounding).
        assert!(!from_agent(500.0, 300.0, Some((502.0, 299.0))));
        // The agent's lands elsewhere; the mouse stays put.
        assert!(from_agent(500.0, 300.0, Some((1200.0, 40.0))));
        // Without the mouse position nothing is drawn as the agent's.
        assert!(!from_agent(500.0, 300.0, None));
    }

    #[test]
    fn the_cursor_is_drawn_apart_from_the_page() {
        let script = page_script("() => false");
        // Called with the shell's way of asking; drawn where it takes no clicks and the page can't reach.
        assert!(script.trim_end().ends_with("(() => false);"));
        assert!(script.contains("pointer-events:none") && script.contains(r#"mode: "closed""#));
    }

    #[cfg(feature = "cdp")]
    #[test]
    fn only_plain_reports_are_read() {
        assert_eq!(cdp::report("[7,500,300,1]"), Some((7, 500.0, 300.0)));
        assert_eq!(cdp::report("[7,500,300]"), None);
        assert_eq!(cdp::report("[1.5,500,300,0]"), None);
        assert_eq!(cdp::report(r#"[1,"x",300,0]"#), None);
        assert_eq!(cdp::report("not json"), None);
        // The script reports through the binding and is answered in its own world.
        assert!(CDP_ASK.contains(BINDING) && CDP_ASK.contains("__padoPointerReply"));
    }

    /// Starts a real task browser (the system's Edge, a window), clicks in it the way an agent
    /// does (DevTools input, the mouse stays put) and looks for the cursor. Opens a window, so
    /// not run by default: `cargo test --features cdp -- --ignored agent_cursor`.
    #[cfg(all(feature = "cdp", windows))]
    #[test]
    #[ignore]
    fn agent_cursor_is_drawn_in_a_task_browser() {
        use serde_json::{Value, json};
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-agentcursor-{}", std::process::id())));
        let browsers = crate::taskbrowser::Browsers::default();
        let endpoint = crate::taskbrowser::ensure(&host, &browsers, "cursor-test").unwrap();
        let result = (|| -> Result<(bool, String, bool), String> {
            // Through the relay, as the agent's browser tool: the page on a session of this connection's.
            let (mut ws, _) = tungstenite::connect(&endpoint).map_err(|e| e.to_string())?;
            let mut id = 0;
            let mut call = |method: &str, params: Value, session: &Option<String>| -> Result<Value, String> {
                id += 1;
                let mut message = json!({"id": id, "method": method, "params": params});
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
            let targets = call("Target.getTargets", json!({}), &None)?;
            let page = targets["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page" && t["url"] == "about:blank").ok_or("no page")?;
            let session = Some(call("Target.attachToTarget", json!({"targetId": page["targetId"], "flatten": true}), &None)?["sessionId"].as_str().ok_or("no session")?.to_string());
            let mut call = |method: &str, params: Value| call(method, params, &session);
            call("Page.navigate", json!({"url": "data:text/html,<body style='margin:0'><button style='width:400px;height:300px'>press</button></body>"}))?;
            std::thread::sleep(std::time::Duration::from_millis(1500));
            for (kind, x) in [("mouseMoved", 150), ("mouseMoved", 200), ("mousePressed", 200), ("mouseReleased", 200)] {
                call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": 150, "button": if kind == "mouseMoved" { "none" } else { "left" }, "clickCount": 1}))?;
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            let eval = |call: &mut dyn FnMut(&str, Value) -> Result<Value, String>, e: &str| call("Runtime.evaluate", json!({"expression": e, "returnByValue": true})).map(|r| r["result"]["value"].clone());
            let drawn = eval(&mut call, "!!document.querySelector('pado-agent-cursor')")?.as_bool().unwrap_or(false);
            let seen = eval(&mut call, "typeof __padoPointer + ',' + typeof __padoPointerReply")?.as_str().unwrap_or("").to_string();
            // The page went on as before: its button got the agent's click.
            let clicked = eval(&mut call, "document.activeElement && document.activeElement.tagName === 'BUTTON'")?.as_bool().unwrap_or(false);
            Ok((drawn, seen, clicked))
        })();
        crate::taskbrowser::close_all(&browsers);
        let (drawn, seen, clicked) = result.unwrap();
        assert!(drawn, "the agent's cursor was not drawn");
        assert_eq!(seen, "undefined,undefined", "the page can see Pado's functions");
        assert!(clicked, "the agent's click did not reach the page");
    }
}
