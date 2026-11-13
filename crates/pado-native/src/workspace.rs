//! Native workbench state. Reuses pado-core stores/processes and pado-index; no webview bridge.
use pado_core::{Confirm, Host, agent, board, places};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub struct NativeHost {
    pub data: PathBuf,
    tx: SyncSender<(String, Value)>,
}
impl Host for NativeHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.data.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    } // No rule is loosened without a native confirmation UI.
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.into(), payload));
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Tasks,
    Agents,
    Board,
    Chart,
    Review,
    Settings,
}

pub struct Workspace {
    pub open: bool,
    pub view: View,
    pub root: Option<PathBuf>,
    pub input: Option<crate::ai::Prompt>,
    pub typing: bool,
    pub agent: String,
    pub writable: bool,
    pub tasks: Vec<Value>,
    pub selected: Option<String>,
    pub busy: HashMap<String, String>,
    pub board: board::Board,
    pub flow: board::Flow,
    pub chart: Value,
    pub error: String,
    pub pending: Option<Value>,
    pub review: String,
    pub installed: Vec<(String, bool)>,
    pub loading: bool,
    pub host: Arc<NativeHost>,
    pub places: places::Workspaces,
    rx: Receiver<(String, Value)>,
    state: agent::AgentState,
    pub index: Arc<pado_index::service::Service>,
    runs: HashMap<String, (String, String)>,
    snapshots: HashMap<String, String>,
    cancelled: HashMap<String, Arc<AtomicBool>>,
    permissions: VecDeque<Value>,
    chart_version: u64,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn text_item(text: &str, kind: &str) -> Value {
    json!({"kind":kind,"id":format!("n-{}",now()),"text":text})
}
fn append(task: &mut Value, item: Value) {
    if let Some(items) = task["state"]["items"].as_array_mut() {
        items.push(item);
        if items.len() > 200 {
            items.drain(..items.len() - 200);
        }
    }
}
fn save(host: &dyn Host, root: &str, task: &Value) -> Result<(), String> {
    pado_core::taskstore::save(
        host,
        root,
        task["id"].as_str().ok_or("작업 id 없음")?,
        &task.to_string(),
    )
}

impl Workspace {
    pub fn new(root: Option<PathBuf>) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(256);
        let data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or("앱 데이터 폴더를 찾지 못했어요")?
            .join("dev.pado.app");
        let host = Arc::new(NativeHost { data, tx });
        let mut this = Self {
            open: true,
            view: View::Tasks,
            root: None,
            input: None,
            typing: false,
            agent: "codex".into(),
            writable: false,
            tasks: vec![],
            selected: None,
            busy: HashMap::new(),
            board: board::Board::default(),
            flow: board::Flow::default(),
            chart: Value::Null,
            error: String::new(),
            pending: None,
            review: String::new(),
            installed: vec![],
            loading: false,
            host,
            places: places::Workspaces::default(),
            rx,
            state: agent::AgentState::default(),
            index: Arc::new(pado_index::service::Service::start()?),
            runs: HashMap::new(),
            snapshots: HashMap::new(),
            cancelled: HashMap::new(),
            permissions: VecDeque::new(),
            chart_version: 0,
        };
        if let Some(root) = root {
            this.set_root(root)?;
        }
        Ok(this)
    }
    pub fn set_root(&mut self, root: PathBuf) -> Result<(), String> {
        if !self.busy.is_empty() {
            return Err("실행 중인 작업을 멈춘 뒤 폴더를 바꿔 주세요".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let root = {
            let text = root.to_string_lossy();
            PathBuf::from(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{unc}")
            } else {
                text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
            })
        };
        let root_text = root.to_string_lossy().to_string();
        places::trust(&*self.host, &root_text)?;
        places::open(&*self.host, &self.places, root_text.clone())?;
        self.root = Some(root);
        self.tasks.clear();
        self.selected = None;
        self.chart = Value::Null;
        self.loading = true;
        self.chart_version += 1;
        let (host, places) = (self.host.clone(), self.places.clone());
        std::thread::spawn(move || {
            let result = (|| -> Result<Value, String> {
                let tasks = pado_core::taskstore::load(&*host, &root_text)?
                    .into_iter()
                    .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
                    .collect::<Vec<_>>();
                let loaded = board::board_load(&*host, &places, root_text.clone())?;
                let installed = ["codex", "claude"]
                    .into_iter()
                    .map(|id| json!([id, agent::on_path(id).is_some()]))
                    .collect::<Vec<_>>();
                Ok(
                    json!({"root":root_text,"tasks":tasks,"board":loaded.board,"flow":loaded.flow,"installed":installed}),
                )
            })();
            host.emit(
                "workspace-loaded",
                result.unwrap_or_else(|e| json!({"error":e,"root":root_text})),
            );
        });
        Ok(())
    }
    pub fn active(&self) -> Option<&Value> {
        self.selected
            .as_ref()
            .and_then(|id| self.tasks.iter().find(|t| t["id"].as_str() == Some(id)))
    }
    pub fn selected_busy(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|id| self.busy.contains_key(id))
    }
    pub fn send(&mut self, prompt: String) -> Result<(), String> {
        if prompt.trim().is_empty() || prompt.len() > 16000 {
            return Err("요청을 16,000바이트 안으로 적어 주세요".into());
        }
        if self.loading {
            return Err("저장된 작업을 읽고 있어요".into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("프로젝트 폴더를 먼저 열어 주세요")?
            .to_string_lossy()
            .to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        if self.selected_busy() {
            return Err("작업이 진행 중이에요".into());
        }
        if self.selected.is_none() {
            if self.tasks.len() >= 200 {
                return Err("작업이 200개예요. 기존 작업을 정리해 주세요".into());
            }
            let id = format!("native-{}-{}", std::process::id(), now());
            self.tasks.insert(0,json!({"v":1,"id":id,"title":prompt.chars().take(28).collect::<String>(),"createdAt":now(),"agent":{"kind":self.agent,"cwd":root},"state":{"items":[],"status":"idle","mode":if self.writable{"workspace-write"}else{"read-only"},"changes":[],"log":[]}}));
            self.selected = Some(id);
        }
        let id = self.selected.clone().unwrap();
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).unwrap();
        let kind = task["agent"]["kind"]
            .as_str()
            .unwrap_or("codex")
            .to_string();
        if task["agent"]["cwd"].as_str().is_some_and(|cwd|!pado_lsp::same_file(Path::new(cwd),Path::new(&root))){return Err("복사본에 있는 작업은 호환 모드에서 이어가 주세요. 다른 폴더에서 재개하지 않았어요".into());}
        if !["claude", "codex"].contains(&kind.as_str()) {
            return Err(
                "이 ACP 작업의 네이티브 연결은 아직 준비 중이에요. 기존 기록은 보존돼요".into(),
            );
        }
        if !task["state"]["changes"]
            .as_array()
            .is_none_or(|v| v.is_empty())
        {
            return Err("기존 변경 검토가 남은 작업은 먼저 기존 앱에서 확인해 주세요".into());
        }
        append(task, text_item(&prompt, "user"));
        task["state"]["status"] = json!("starting");
        let resume = task["state"]["sessionId"].as_str().map(str::to_string);
        let initial_task = task.clone();
        let run = format!("{}-{}", id, now());
        self.busy.insert(id.clone(), run.clone());
        self.runs.insert(run.clone(), (id.clone(), kind.clone()));
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancelled.insert(run.clone(), cancelled.clone());
        self.error.clear();
        let (host, state, index) = (self.host.clone(), self.state.clone(), self.index.clone());
        let writable = self.writable;
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let snapshot = pado_core::checkpoint::take(&*host, &root)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err("시작 전에 중지됐어요".into());
                }
                let mut task = initial_task;
                task["state"]["nativeSnapshot"] = json!(snapshot);
                save(&*host, &root, &task)?;
                host.emit("native-snapshot", json!({"run":run,"snapshot":snapshot}));
                let mode = if kind == "claude" {
                    if writable { "default" } else { "plan" }
                } else if writable {
                    "workspace-write"
                } else {
                    "read-only"
                };
                let mut args = agent::cli_args(&kind, Some(mode), resume.as_deref(), None, None)?;
                let capability = index.client_env(Path::new(&root))?;
                let exe = std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                let mut env = vec![];
                if kind == "codex" {
                    args.pop();
                    // The only attached MCP server is Pado's read-only chart. Capabilities stay in env.
                    env.extend(capability.clone());
                    if exe.contains('\'') {
                        return Err("실행 경로에 작은따옴표가 있어요".into());
                    }
                    args.extend([
                        "-c".into(),
                        format!("mcp_servers.chart.command='{}'", exe.replace('\\', "/")),
                        "-c".into(),
                        "mcp_servers.chart.args=['--mcp-chart']".into(),
                        "-c".into(),
                        "mcp_servers.chart.env_vars=['PADO_CHART_ADDRESS','PADO_CHART_KEY']".into(),
                        "-c".into(),
                        "mcp_servers.chart.default_tools_approval_mode='approve'".into(),
                        "-".into(),
                    ]);
                } else {
                    // Windows .cmd shims do not preserve inline JSON; keep only env references on disk.
                    env.extend(capability);
                    let config = host.data.join("mcp").join(format!("claude-mcp-{id}.json"));
                    std::fs::create_dir_all(config.parent().unwrap()).map_err(|e| e.to_string())?;
                    std::fs::write(&config,json!({"mcpServers":{"chart":{"command":exe,"args":["--mcp-chart"],"env":{"PADO_CHART_ADDRESS":"${PADO_CHART_ADDRESS}","PADO_CHART_KEY":"${PADO_CHART_KEY}"}}}}).to_string()).map_err(|e|e.to_string())?;
                    args.extend(["--mcp-config".into(), config.to_string_lossy().to_string()]);
                }
                let program = agent::on_path(&kind)
                    .ok_or(format!("{kind} CLI를 먼저 설치하고 로그인해 주세요"))?;
                agent::start(
                    host.clone(),
                    &state,
                    run.clone(),
                    agent::Launch {
                        program,
                        args,
                        env,
                        first_env: vec![],
                        cwd: root.clone(),
                        mcp: None,
                    },
                )?;
                if cancelled.load(Ordering::Relaxed) {
                    agent::kill(&state, &run);
                    return Err("중지됐어요".into());
                }
                let message = if kind == "claude" {
                    json!({"type":"user","message":{"role":"user","content":prompt}}).to_string()
                } else {
                    prompt
                };
                agent::send(&state, &run, message)?;
                if kind == "codex" {
                    agent::close_input(&state, &run);
                }
                Ok(())
            })();
            if let Err(error) = result {
                host.emit("native-failed", json!({"id":run,"error":error}));
            }
        });
        Ok(())
    }
    pub fn stop(&mut self) {
        if let Some(run) = self.selected.as_ref().and_then(|id| self.busy.get(id)) {
            if let Some(c) = self.cancelled.get(run) {
                c.store(true, Ordering::Relaxed);
            }
            agent::kill(&self.state, run);
        }
    }
    pub fn remove_task(&mut self, id: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err("실행 중인 작업은 먼저 멈춰 주세요".into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("폴더 없음")?
            .to_string_lossy()
            .to_string();
        pado_core::taskstore::delete(&*self.host, &root, id)?;
        self.tasks.retain(|t| t["id"] != id);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        Ok(())
    }
    pub fn request_review(&mut self) {
        let Some(task) = self.active() else { return };
        let task_id = task["id"].clone();
        let snapshot = task["state"]["nativeSnapshot"].as_str().map(str::to_string);
        let Some(root) = self.root.clone() else {
            return;
        };
        let host = self.host.clone();
        self.view = View::Review;
        std::thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let snapshot=snapshot.ok_or("이 작업에는 네이티브 체크포인트가 없어요. 기존 기록은 원본 앱에서 검토해 주세요")?;
                let root_text = root.to_string_lossy();
                let changes = pado_core::checkpoint::diff(&*host, &root_text, &snapshot)?;
                if changes.is_empty() {
                    return Ok("바뀐 파일이 없어요".into());
                }
                let mut out = vec![format!(
                    "바뀐 파일 {}개 · 변경을 승인하기 전에 원문과 테스트를 확인하세요",
                    changes.len()
                )];
                for change in changes.iter().take(20) {
                    let path = root.join(&change.path);
                    if !pado_core::places::inside(&root, &path) {
                        continue;
                    }
                    let before =
                        pado_core::checkpoint::read(&*host, &root_text, &snapshot, &change.path)?
                            .unwrap_or_default();
                    let after = std::fs::read_to_string(&path).unwrap_or_default();
                    out.push(format!(
                        "\n{} {}\n이전:\n{}\n이후:\n{}",
                        change.status,
                        change.path,
                        before.chars().take(2000).collect::<String>(),
                        after.chars().take(2000).collect::<String>()
                    ));
                }
                Ok(out.join("\n").chars().take(32000).collect())
            })();
            host.emit(
                "native-review",
                json!({"id":task_id,"text":result.unwrap_or_else(|e|e)}),
            );
        });
    }
    pub fn permission(&mut self, allow: bool) -> Result<(), String> {
        let p = self.pending.take().ok_or("기다리는 권한 요청이 없어요")?;
        self.pending = self.permissions.pop_front();
        let run = p["run"].as_str().ok_or("작업 id 없음")?;
        let response = if allow {
            json!({"behavior":"allow","updatedInput":p["input"]})
        } else {
            json!({"behavior":"deny","message":"사용자가 거부했어요"})
        };
        agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":p["request_id"],"response":response}}).to_string())
    }
    pub fn query_chart(&mut self, goal: String) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.chart_version += 1;
        let version = self.chart_version;
        let (index, host) = (self.index.clone(), self.host.clone());
        std::thread::spawn(move || {
            let result = index
                .with_chart(&root, |c| c.visual(&goal, "", "calls", "both", 2))
                .and_then(|v| v);
            host.emit(
                "native-chart",
                json!({"version":version,"result":result.unwrap_or_else(|e|json!({"error":e}))}),
            );
        });
    }
    pub fn add_board(&mut self, title: String) -> Result<(), String> {
        if self.board.items.len() >= 200 || title.trim().is_empty() {
            return Err("할 일을 확인해 주세요 (최대 200개)".into());
        }
        let id = format!("native-{}", now());
        self.board.items.push(board::Item {
            id,
            title: title.chars().take(100).collect(),
            goal: title,
            manual: "네이티브 변경 검토에서 사용자가 확인".into(),
            status: "todo".into(),
            ..Default::default()
        });
        self.save_board()
    }
    pub fn assign(&mut self, id: &str) -> Result<(), String> {
        let b: pado_board::Board =
            serde_json::from_value(serde_json::to_value(&self.board).unwrap())
                .map_err(|e| e.to_string())?;
        let f: pado_board::Flow = serde_json::from_value(serde_json::to_value(&self.flow).unwrap())
            .map_err(|e| e.to_string())?;
        let item = b.item(id).ok_or("할 일이 없어요")?;
        if item.tests||self.board.commit||self.flow.cross_review!="off"||!item.profile.is_empty(){return Err("설정된 테스트·교차 검토·커밋·프로필을 생략할 수 없어요. 이 작업은 호환 모드에서 실행해 주세요".into());}
        if !pado_board::rules::is_ready(item, &b) {
            return Err("선행 작업이나 결정을 먼저 완료해 주세요".into());
        }
        if !pado_board::rules::clashes(item, &b).is_empty() {
            return Err("진행 중인 일과 파일 범위가 겹쳐요".into());
        }
        if f.review_limit > 0
            && b.items
                .iter()
                .filter(|i| i.status == pado_board::Status::Review)
                .count()
                >= f.review_limit as usize
        {
            return Err("검토 줄이 찼어요. 먼저 결과를 확인해 주세요".into());
        }
        let prompt = pado_board::rules::brief(item, &b, &Default::default(), &f);
        self.selected = None;
        self.send(prompt)?;
        let item = self.board.items.iter_mut().find(|i| i.id == id).unwrap();
        item.session = self.selected.clone().unwrap();
        item.status = "doing".into();
        self.save_board()
    }
    pub fn approve(&mut self, id: &str) -> Result<(), String> {
        let item = self
            .board
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or("할 일이 없어요")?;
        if item.status != "review" {
            return Err("확인 대기 중인 일만 완료할 수 있어요".into());
        }
        item.status = "done".into();
        item.reason = "사용자가 직접 검토해 완료".into();
        self.save_board()
    }
    fn save_board(&self) -> Result<(), String> {
        let root = self
            .root
            .as_ref()
            .ok_or("폴더 없음")?
            .to_string_lossy()
            .to_string();
        board::board_save(&*self.host, &self.places, root, self.board.clone())
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..128 {
            let Ok((event, p)) = self.rx.try_recv() else {
                break;
            };
            changed = true;
            if event == "workspace-loaded" {
                if p["root"].as_str().is_some_and(|root| {
                    self.root
                        .as_ref()
                        .is_none_or(|r| r.to_string_lossy() != root)
                }) {
                    continue;
                }
                self.loading = false;
                if let Some(e) = p["error"].as_str() {
                    self.error = e.into();
                    continue;
                }
                self.tasks = p["tasks"].as_array().cloned().unwrap_or_default();
                self.tasks
                    .sort_by_key(|t| std::cmp::Reverse(t["createdAt"].as_u64().unwrap_or(0)));
                self.tasks.truncate(200);
                self.board = serde_json::from_value(p["board"].clone()).unwrap_or_default();
                self.flow = serde_json::from_value(p["flow"].clone()).unwrap_or_default();
                self.installed = p["installed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| Some((v[0].as_str()?.into(), v[1].as_bool()?)))
                    .collect();
                continue;
            }
            if event == "native-chart" {
                if p["version"].as_u64() == Some(self.chart_version) {
                    self.chart = p["result"].clone();
                }
                continue;
            }
            if event == "native-review" {
                if p["id"].as_str() == self.selected.as_deref() {
                    self.review = p["text"].as_str().unwrap_or("").into();
                }
                continue;
            }
            if event == "native-snapshot" {
                if let (Some(run), Some(s)) = (p["run"].as_str(), p["snapshot"].as_str()) {
                    self.snapshots.insert(run.into(), s.into());
                    if let Some((id, _)) = self.runs.get(run) {
                        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == *id) {
                            task["state"]["nativeSnapshot"] = json!(s);
                        }
                    }
                }
                continue;
            }
            let Some(run) = p["id"].as_str() else {
                continue;
            };
            let Some((id, kind)) = self.runs.get(run).cloned() else {
                continue;
            };
            let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else {
                continue;
            };
            if event == "agent-line" {
                let Ok(message) = serde_json::from_str::<Value>(p["line"].as_str().unwrap_or(""))
                else {
                    continue;
                };
                if matches!(message["type"].as_str(), Some("turn.failed" | "error"))
                    || message["is_error"] == true
                {
                    task["state"]["status"] = json!("error");
                    append(
                        task,
                        text_item(
                            &message["error"]
                                .to_string()
                                .chars()
                                .take(2000)
                                .collect::<String>(),
                            "notice",
                        ),
                    );
                }
                if let Some(session) = message["session_id"]
                    .as_str()
                    .or(message["thread_id"].as_str())
                {
                    task["state"]["sessionId"] = json!(session);
                }
                if message["type"] == "control_request"
                    && message["request"]["subtype"] == "can_use_tool"
                {
                    let ask = json!({"run":run,"request_id":message["request_id"],"tool":message["request"]["tool_name"],"input":message["request"]["input"]});
                    if self.permissions.len() >= 32 || ask["input"].to_string().len() > 128 * 1024 {
                        let _=agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":message["request_id"],"response":{"behavior":"deny","message":"권한 요청 대기 한도 초과"}}}).to_string());
                    } else if self.pending.is_none() {
                        self.pending = Some(ask);
                    } else {
                        self.permissions.push_back(ask);
                    }
                    task["state"]["status"] = json!("waiting");
                }
                for text in output_text(&message, &kind) {
                    append(task, text_item(&text, "text"));
                }
                if kind == "claude" && message["type"] == "result" {
                    agent::close_input(&self.state, run);
                }
            } else if event == "agent-exit" || event == "native-failed" {
                self.busy.remove(&id);
                self.runs.remove(run);
                self.cancelled.remove(run);
                self.snapshots.remove(run);
                self.permissions.retain(|p| p["run"] != run);
                if self.pending.as_ref().is_some_and(|p| p["run"] == run) {
                    self.pending = self.permissions.pop_front();
                }
                let failed = event == "native-failed"
                    || p["code"].as_i64().is_some_and(|n| n != 0)
                    || task["state"]["status"] == "error";
                task["state"]["status"] = json!(if failed { "error" } else { "idle" });
                if failed {
                    append(
                        task,
                        text_item(
                            p["error"]
                                .as_str()
                                .or(p["stderr"].as_str())
                                .unwrap_or("에이전트 실행 오류"),
                            "notice",
                        ),
                    );
                }
                for item in self
                    .board
                    .items
                    .iter_mut()
                    .filter(|i| i.session == id && i.status == "doing")
                {
                    item.status = if failed { "blocked" } else { "review" }.into();
                    item.reason="테스트·위험 신호 자동 검사는 아직 이관 중이에요. 사용자가 변경과 검사를 직접 확인해야 해요".into();
                    item.result = task["state"]["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .rev()
                        .filter(|i| i["kind"] == "text")
                        .find_map(|i| i["text"].as_str())
                        .unwrap_or("")
                        .chars()
                        .take(300)
                        .collect();
                }
                let snapshot = task.clone();
                if let Some(root) = self.root.as_ref() {
                    if let Err(error) = save(&*self.host, &root.to_string_lossy(), &snapshot) {
                        self.error = error;
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
            }
        }
        changed
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        for c in self.cancelled.values() {
            c.store(true, Ordering::Relaxed);
        }
        for run in self.busy.values() {
            agent::kill(&self.state, run);
        }
    }
}

fn output_text(message: &Value, kind: &str) -> Vec<String> {
    let mut texts = vec![];
    if kind == "claude" && message["type"] == "assistant" {
        for block in message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if block["type"] == "text" {
                if let Some(text) = block["text"].as_str() {
                    texts.push(text.chars().take(16000).collect());
                }
            }
        }
    }
    if kind == "codex"
        && message["type"] == "item.completed"
        && message["item"]["type"] == "agent_message"
    {
        if let Some(text) = message["item"]["text"].as_str() {
            texts.push(text.chars().take(16000).collect());
        }
    }
    texts
}

/// Exercises the native backend without driving a GUI or marking GUI checks as passed.
pub fn verify(root: PathBuf, with_agent: bool) -> Result<Value, String> {
    let mut w = Workspace::new(Some(root))?;
    let start = std::time::Instant::now();
    while w.loading && start.elapsed() < std::time::Duration::from_secs(10) {
        w.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if w.loading || !w.error.is_empty() {
        return Err(format!("작업 공간 읽기 실패: {}", w.error));
    }
    let tasks = w.tasks.len();
    let items = w.board.items.len();
    w.query_chart("total".into());
    while w.chart.is_null() && start.elapsed() < std::time::Duration::from_secs(20) {
        w.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if w.chart["error"].is_string() || w.chart.is_null() {
        return Err(format!("해도 검증 실패: {}", w.chart));
    }
    if with_agent {
        w.send("네이티브 연결 검증입니다. 파일 수정과 셸 명령 없이 chart MCP의 chart_calls(name: add, direction: incoming)와 chart_trace(from: total, to: add)를 사용하고 호출 위치를 한 문장으로 알려 주세요.".into())?;
        let run = std::time::Instant::now();
        while !w.busy.is_empty() && run.elapsed() < std::time::Duration::from_secs(120) {
            w.poll();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !w.busy.is_empty() {
            w.stop();
            return Err("에이전트 왕복 시간 초과".into());
        }
        let task = w.active().ok_or("에이전트 작업이 없어요")?;
        if task["state"]["status"] == "error" {
            return Err(task["state"]["items"].to_string());
        }
        let reply = task["state"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|i| i["kind"] == "text")
            .and_then(|i| i["text"].as_str())
            .ok_or("에이전트 응답이 없어요")?;
        return Ok(
            json!({"stored_tasks_loaded":tasks,"board_items_loaded":items,"graph_nodes":w.chart["nodes"].as_array().map(Vec::len),"agent_reply":reply,"gui_verified":false}),
        );
    }
    Ok(
        json!({"stored_tasks_loaded":tasks,"board_items_loaded":items,"graph_nodes":w.chart["nodes"].as_array().map(Vec::len),"gui_verified":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_task_items_are_compatible_and_bounded() {
        let mut t = json!({"state":{"items":[]}});
        for i in 0..250 {
            append(&mut t, text_item(&i.to_string(), "text"));
        }
        assert_eq!(t["state"]["items"].as_array().unwrap().len(), 200);
        assert_eq!(t["state"]["items"][0]["text"], "50");
    }
    #[test]
    fn protocol_text_does_not_execute_tool_requests() {
        let m = json!({"type":"control_request","request":{"tool_name":"Bash","input":{"command":"danger"}}});
        assert!(output_text(&m, "claude").is_empty());
        let m = json!({"type":"item.completed","item":{"type":"agent_message","text":"안녕"}});
        assert_eq!(output_text(&m, "codex"), ["안녕"]);
    }
}
