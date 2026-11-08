import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { BookOpen, Brain, Download, Library, LogIn, Plug2, Plus, RefreshCw, Search, Sparkles, Trash2, X } from "lucide-react";
import { SkillsPanel } from "./SkillsPanel";
import { ProcedurePanel } from "./ProcedurePanel";
import { MemoryPanel } from "./MemoryPanel";
import { MarketPanel } from "./MarketPanel";
import { Terminal } from "../components/Terminal";
import { gate, registry, tools, type GateFinding } from "../lib/ipc";
import { latestVersion } from "./market";
import { changelogUrl, cliFindings, mcpFindings } from "./incoming";
import { Findings } from "./Findings";
import { detectAgents, hasProgram, setLocalModel, type AgentInfo } from "./agents";
import { GROUP_LABEL, STATUS_TEXT } from "./NewTaskView";
import { addMcp, addRemoteMcp, listMcp, looksSecret, onMcpChange, removeMcp, setMcpEnabled } from "./mcp";
import { applyMcpUpdate, checkMcpUpdates, type McpUpdate } from "./updates";
import { CODEMAP_INFO, codemapEnabled, codemapState, onCodemapChange, setCodemapEnabled } from "./codemap";
import { AgentAvatar } from "./TaskView";
import { setSetting } from "../editor/settings";
import { useSetting } from "../editor/useSetting";

/** Which agents Pado can use, how each one runs, and where to sign in or add your own. */
export function AgentSetupView({ cwd, root, onStartTask }: { cwd: string; root: string | null; onStartTask: (agentId: string) => void }) {
  const [agents, setAgents] = useState<AgentInfo[] | null>(null);
  const [selected, setSelected] = useState<string>("claude");
  const [login, setLogin] = useState<{ id: string; command: string; key: number } | null>(null);
  const [adding, setAdding] = useState(false);
  const [common, setCommon] = useState<"market" | "mcp" | "skills" | "memory" | "library" | null>(null);
  // A skill picked in 찾아보기, which the skills panel then fetches and checks.
  const [skillAddress, setSkillAddress] = useState<string | undefined>();
  const mcpCount = useSyncExternalStore(onMcpChange, () => listMcp().filter((m) => m.enabled).length);
  const [checking, setChecking] = useState(false);

  const refresh = useCallback(async () => {
    setChecking(true);
    setAgents(await detectAgents());
    setChecking(false);
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  const agent = agents?.find((a) => a.id === selected) ?? agents?.[0];

  const setModel = (id: string, model: string) => {
    setLocalModel(id, model);
    refresh();
  };

  const removeCustom = async (id: string) => {
    await registry.remove(id).catch(() => {});
    setSelected("claude");
    refresh();
  };

  return (
    <div className="agent-setup">
      <aside className="agent-setup-list" aria-label="에이전트 목록">
        <div className="agent-setup-list-head">
          <b>에이전트 연결</b>
          <span className="spacer" />
          <button type="button" className="icon-button" aria-label="다시 확인" title="다시 확인" onClick={refresh} disabled={checking}>
            <RefreshCw size={13} className={checking ? "spin" : ""} />
          </button>
        </div>
        {!agents && <p className="muted agent-setup-empty">확인하는 중…</p>}
        {agents &&
          (["cloud", "local", "custom"] as const).map((group) => {
            const items = agents.filter((a) => a.group === group);
            if (!items.length && group !== "custom") return null;
            return (
              <div key={group}>
                <div className="task-group-label">{GROUP_LABEL[group]}</div>
                {items.map((a) => (
                  <button
                    type="button"
                    key={a.id}
                    className={"agent-setup-row" + (a.id === agent?.id && !adding && !common ? " active" : "")}
                    onClick={() => {
                      setSelected(a.id);
                      setAdding(false);
                      setCommon(null);
                    }}
                  >
                    <AgentAvatar id={a.id} size={24} />
                    <span className="agent-option-text">
                      <span>{a.label}</span>
                      <span className="muted">{a.note ?? a.via}</span>
                    </span>
                    <span className={`agent-option-status ${a.status}`}>{STATUS_TEXT[a.status]}</span>
                  </button>
                ))}
                {group === "custom" && (
                  <button type="button" className={"agent-setup-row add" + (adding ? " active" : "")} onClick={() => {
                    setAdding(true);
                    setCommon(null);
                  }}>
                    <span className="agent-setup-add-icon"><Plus size={14} /></span>
                    <span className="agent-option-text"><span>ACP 에이전트 추가</span><span className="muted">명령 한 줄로 연결해요</span></span>
                  </button>
                )}
              </div>
            );
          })}
        <div className="task-group-label">모든 에이전트 공통</div>
        <button type="button" className={"agent-setup-row add" + (common === "market" ? " active" : "")} onClick={() => {
          setCommon("market");
          setAdding(false);
        }}>
          <span className="agent-setup-add-icon"><Search size={14} /></span>
          <span className="agent-option-text"><span>찾아보기</span><span className="muted">스킬과 MCP를 여러 곳에서 찾아 설치해요</span></span>
        </button>
        <button type="button" className={"agent-setup-row add" + (common === "mcp" ? " active" : "")} onClick={() => {
          setCommon("mcp");
          setAdding(false);
        }}>
          <span className="agent-setup-add-icon"><Plug2 size={14} /></span>
          <span className="agent-option-text"><span>MCP 서버</span><span className="muted">한 번 등록하면 모든 에이전트에 연결돼요</span></span>
          <span className="agent-option-status">{mcpCount ? `${mcpCount}개 사용` : ""}</span>
        </button>
        <button type="button" className={"agent-setup-row add" + (common === "skills" ? " active" : "")} onClick={() => {
          setSkillAddress(undefined);
          setCommon("skills");
          setAdding(false);
        }}>
          <span className="agent-setup-add-icon"><BookOpen size={14} /></span>
          <span className="agent-option-text"><span>스킬</span><span className="muted">에이전트가 꺼내 쓰는 작업 설명서</span></span>
        </button>
        <button type="button" className={"agent-setup-row add" + (common === "library" ? " active" : "")} onClick={() => {
          setCommon("library");
          setAdding(false);
        }}>
          <span className="agent-setup-add-icon"><Library size={14} /></span>
          <span className="agent-option-text"><span>절차</span><span className="muted">스킬·역할·흐름을 만들고 고치고 되돌려요</span></span>
        </button>
        <button type="button" className={"agent-setup-row add" + (common === "memory" ? " active" : "")} onClick={() => {
          setCommon("memory");
          setAdding(false);
        }}>
          <span className="agent-setup-add-icon"><Brain size={14} /></span>
          <span className="agent-option-text"><span>기억</span><span className="muted">프로젝트·사이트·작업 메모를 모든 에이전트가 함께 써요</span></span>
        </button>
      </aside>

      <section className="agent-setup-detail" aria-label="에이전트 정보">
        {common === "market" ? (
          <MarketPanel onOpenSkill={(address) => {
            setSkillAddress(address);
            setCommon("skills");
          }} />
        ) : common === "mcp" ? (
          <McpPanel root={root} />
        ) : common === "skills" ? (
          <SkillsPanel key={skillAddress ?? ""} root={root} initialAddress={skillAddress} />
        ) : common === "memory" ? (
          <MemoryPanel />
        ) : common === "library" ? (
          <ProcedurePanel />
        ) : adding ? (
          <AddCustom
            onAdded={(id) => {
              setAdding(false);
              setSelected(id);
              refresh();
            }}
            onCancel={() => setAdding(false)}
          />
        ) : agent ? (
          <>
            <div className="agent-setup-title">
              <AgentAvatar id={agent.id} size={40} />
              <div>
                <h2>{agent.label}</h2>
                <p className="muted">{agent.via}</p>
              </div>
              <span className="spacer" />
              <span className={`agent-chip ${agent.status}`}>{STATUS_TEXT[agent.status]}</span>
            </div>

            {agent.note && <p className="agent-setup-note">{agent.note}</p>}

            <dl className="agent-setup-facts">
              <dt>실행 방식</dt>
              <dd>{agent.kind === "acp" ? "ACP (Agent Client Protocol)" : agent.kind === "claude" ? "Claude Code CLI (stream-json)" : "Codex CLI (exec --json)"}</dd>
              <dt>실행 명령</dt>
              <dd><code>{agent.command}</code></dd>
              {agent.models && agent.models.length > 0 && (
                <>
                  <dt>모델</dt>
                  <dd>
                    <label className="mode-select">
                      <span className="sr-only">{agent.label} 모델</span>
                      <select value={agent.model} onChange={(e) => setModel(agent.id, e.target.value)}>
                        {agent.models.map((m) => <option key={m} value={m}>{m}</option>)}
                      </select>
                    </label>
                  </dd>
                </>
              )}
            </dl>

            {agent.group === "local" && agent.status === "off" && (
              <p className="muted agent-setup-help">
                {agent.id === "ollama"
                  ? "Ollama를 설치하고 실행한 뒤 모델을 하나 받아 두세요 (예: ollama pull qwen3). 그다음 다시 확인을 누르면 OpenCode가 그 모델로 작업해요."
                  : "LM Studio에서 모델을 불러오고 Developer 탭의 로컬 서버를 켜 주세요. 그다음 다시 확인을 누르세요."}
              </p>
            )}

            <div className="agent-setup-actions">
              <button type="button" className="primary" disabled={agent.status !== "ready"} onClick={() => onStartTask(agent.id)}>
                <Sparkles size={14} aria-hidden="true" /> 이 에이전트로 새 작업
              </button>
              {agent.status === "missing" && agent.install ? (
                <button type="button" className="secondary" onClick={() => setLogin({ id: agent.id, command: agent.install!, key: Date.now() })}>
                  <Download size={13} aria-hidden="true" /> 터미널에서 설치
                </button>
              ) : agent.login && (
                <button type="button" className="secondary" onClick={() => setLogin({ id: agent.id, command: agent.login!, key: Date.now() })}>
                  <LogIn size={13} aria-hidden="true" /> 터미널에서 로그인
                </button>
              )}
              {agent.group === "custom" && (
                <button type="button" className="secondary" onClick={() => removeCustom(agent.id)}>
                  <Trash2 size={13} aria-hidden="true" /> 지우기
                </button>
              )}
            </div>

            {CLI[agent.id] && agent.status !== "missing" && (
              <CliVersion key={agent.id} id={agent.id} label={agent.label} onUpdate={(command) => setLogin({ id: agent.id, command, key: Date.now() })} />
            )}

            {login && login.id === agent.id && (
              <div className="agent-login">
                <div className="agent-login-head">
                  <span className="muted">설치나 로그인을 마치면 이 창을 닫고 다시 확인을 누르세요.</span>
                  <span className="spacer" />
                  <button type="button" className="icon-button" aria-label="로그인 터미널 닫기" onClick={() => setLogin(null)}>
                    <X size={14} />
                  </button>
                </div>
                <div className="agent-login-term">
                  <Terminal key={login.key} cwd={cwd} command={login.command} />
                </div>
              </div>
            )}
          </>
        ) : null}
      </section>
    </div>
  );
}

function AddCustom({ onAdded, onCancel }: { onAdded: (id: string) => void; onCancel: () => void }) {
  const [label, setLabel] = useState("");
  const [command, setCommand] = useState("");
  const [error, setError] = useState<string | null>(null);
  const valid = label.trim() && hasProgram(command);
  // Pado asks in its own dialog, with the exact command, before registering it.
  const save = async () => {
    if (!valid) return;
    setError(null);
    try {
      const before = new Set((await registry.get()).custom.map((c) => c.id));
      const r = await registry.add([{ label: label.trim(), command: command.trim() }], []);
      const added = r?.custom.find((c) => !before.has(c.id));
      if (added) onAdded(added.id);
    } catch (e) {
      setError(String(e));
    }
  };
  return (
    <form
      className="agent-add"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <h2>ACP 에이전트 추가</h2>
      <p className="muted">Agent Client Protocol을 지원하는 에이전트라면 무엇이든 연결할 수 있어요. 열린 폴더에서 이 명령을 실행해 표준 입출력으로 대화해요.</p>
      <label className="field">
        <span>이름</span>
        <input value={label} onChange={(e) => setLabel(e.target.value)} placeholder="예: Qwen Code" autoFocus />
      </label>
      <label className="field">
        <span>실행 명령</span>
        <input value={command} onChange={(e) => setCommand(e.target.value)} placeholder="예: npx -y @qwen-code/qwen-code --acp" spellCheck={false} />
      </label>
      <p className="muted small">예시: <code>npx -y @agentclientprotocol/claude-agent-acp</code>, <code>npx -y @zed-industries/codex-acp</code></p>
      <p className="muted small">추가를 누르면 Pado가 이 명령을 한 번 더 보여 주고 확인을 받아요.</p>
      {error && <p className="small mcp-state error">{error}</p>}
      <div className="agent-setup-actions">
        <button type="submit" className="primary" disabled={!valid}>추가</button>
        <button type="button" className="secondary" onClick={onCancel}>취소</button>
      </div>
    </form>
  );
}

/** MCP servers Pado hands to every agent it starts (ACP, Claude Code, Codex). */
/** Tool names that suggest changing or running things, worth a look before an agent gets them. */
const ACTING_TOOL = /(write|delete|remove|exec|run|shell|command|send|post|create|update|push|merge|deploy|kill|drop)/i;

/**
 * The gate's trial run of a registered server: started once in an empty folder, asked for its
 * tools, stopped. Shows what an agent would be handed.
 */
function ProbeRow({ id, name }: { id: string; name: string }) {
  const [state, setState] = useState<{ busy: boolean; findings?: GateFinding[]; tools?: string[]; error?: string }>({ busy: false });
  const run = async () => {
    setState({ busy: true });
    try {
      const p = await gate.mcpProbe(id);
      const tools = p.tools.map((t) => t.name);
      const acting = tools.filter((t) => ACTING_TOOL.test(t));
      const findings: GateFinding[] = [
        { level: "info", rule: "probe", text: `${p.server || name} ${p.version} · 도구 ${tools.length}개 · ${p.seconds}초 만에 응답` },
        ...(acting.length ? [{ level: "warn" as const, rule: "acting-tools", text: `바꾸거나 실행하는 것처럼 보이는 도구: ${acting.join(", ")}` }] : []),
      ];
      setState({ busy: false, findings, tools });
      void gate.report("mcp", `${name} 시험 실행`, id, null, findings).catch(() => {});
    } catch (e) {
      setState({ busy: false, error: String(e) });
    }
  };
  return (
    <span className="probe-row">
      <button type="button" className="link-button small" disabled={state.busy} onClick={() => void run()}>
        {state.busy ? "빈 폴더에서 띄워 보는 중…" : "도구 보기 (시험 실행)"}
      </button>
      {state.findings && <Findings findings={state.findings} openQuiet />}
      {state.tools && state.tools.length > 0 && <code className="probe-tools">{state.tools.join(", ")}</code>}
      {state.error && <span className="small mcp-state error">{state.error}</span>}
    </span>
  );
}

/**
 * When the verification gate stops the agent's browser actions to ask. Kept by Pado's process;
 * asking less (or no longer blocking danger) is confirmed in a native dialog there.
 */
function GatePolicy() {
  const [policy, setPolicyState] = useState<{ ask_at: GateFinding["level"]; block_at: GateFinding["level"] | null } | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const load = () => gate.policy().then(setPolicyState, (e) => setNote(String(e)));
  useEffect(() => void load(), []);
  const change = async (askAt: GateFinding["level"], blockDanger: boolean) => {
    setNote(null);
    try {
      const ok = await gate.setPolicy(askAt, blockDanger);
      if (!ok) setNote("바꾸지 않았어요.");
    } catch (e) {
      setNote(String(e));
    }
    await load();
  };
  if (!policy) return null;
  const block = policy.block_at === "danger";
  return (
    <div className="mcp-row builtin gate-policy">
      <div className="mcp-text">
        <b>검증 관문 <span className="muted">· 브라우저 동작 확인</span></b>
        <span className="muted small">에이전트가 Pado 브라우저에서 결제·삭제·비밀번호 입력 같은 동작을 하기 전에 멈추고 물어요. 결정은 기록에 남아요.</span>
        <label className="small mcp-option">
          묻는 때
          <select value={policy.ask_at} onChange={(e) => void change(e.target.value as GateFinding["level"], block)}>
            <option value="info">모든 동작 (보기만 하는 것 빼고)</option>
            <option value="warn">주의할 동작부터 (기본)</option>
            <option value="danger">위험한 동작만</option>
          </select>
        </label>
        <label className="small mcp-option">
          <input type="checkbox" checked={block} onChange={(e) => void change(policy.ask_at, e.target.checked)} /> 위험한 동작은 묻지 않고 막기
        </label>
        {note && <span className="small mcp-state error">{note}</span>}
      </div>
    </div>
  );
}

/** Agent CLIs published on npm: their package, and the update the user runs in the terminal. */
const CLI: Record<string, { pkg: string; update: (version: string) => string }> = {
  claude: { pkg: "@anthropic-ai/claude-code", update: () => "claude update" },
  codex: { pkg: "@openai/codex", update: (v) => `npm install -g @openai/codex@${v}` },
  opencode: { pkg: "opencode-ai", update: (v) => `npm install -g opencode-ai@${v}` },
  copilot: { pkg: "opencode-ai", update: (v) => `npm install -g opencode-ai@${v}` },
};

/**
 * The verification gate for an agent CLI: the installed version against the latest release, and
 * the update run where the user sees it (never by itself).
 */
function CliVersion({ id, label, onUpdate }: { id: string; label: string; onUpdate: (command: string) => void }) {
  const cli = CLI[id];
  const [state, setState] = useState<{ checking: boolean; findings?: GateFinding[]; latest?: string; installed?: string | null; error?: string }>({ checking: false });
  const check = async () => {
    setState({ checking: true });
    try {
      const [out, latest] = await Promise.all([tools.cliVersion(id), latestVersion("npx", cli.pkg)]);
      const installed = out?.match(/\d+\.\d+\.\d+[\w.+-]*/)?.[0] ?? null;
      setState({ checking: false, installed, latest, findings: cliFindings(label, cli.pkg, installed, latest) });
    } catch (e) {
      setState({ checking: false, error: String(e) });
    }
  };
  const newer = state.latest && state.installed && state.latest !== state.installed;
  return (
    <div className="cli-version">
      <button type="button" className="link-button small" disabled={state.checking} onClick={() => void check()}>
        {state.checking ? "확인하는 중…" : "버전 확인"}
      </button>
      {state.findings && <Findings findings={state.findings} openQuiet />}
      {state.error && <span className="small mcp-state error">{state.error}</span>}
      {newer && (
        <div className="agent-setup-actions">
          <button type="button" className="secondary" onClick={() => onUpdate(cli.update(state.latest!))}>터미널에서 {state.latest}로 업데이트</button>
          <button type="button" className="link-button small" onClick={() => void tools.openLink(changelogUrl("npx", cli.pkg))}>바뀐 점</button>
        </div>
      )}
    </div>
  );
}

/**
 * GitHub's own MCP server (pinned, checksum-checked): issues, pull requests, code search. Its token
 * is one saved here (Credential Manager) or, failing that, the GitHub CLI's sign-in; either way it
 * is read in Pado's process when an agent starts and never comes back to this page.
 */
function GithubRow() {
  const on = useSetting("pado.github.enabled", false);
  const write = useSetting("pado.github.write", false);
  const [status, setStatus] = useState<{ installed: boolean; saved: boolean; gh: boolean } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const refresh = () => tools.githubStatus().then(setStatus, (e) => setError(String(e)));
  useEffect(() => void refresh(), []);

  const toggle = async (next: boolean) => {
    setError(null);
    if (next && status && !status.installed) {
      setBusy("설치하는 중…");
      try {
        await tools.githubInstall();
      } catch (e) {
        setError(String(e));
        setBusy(null);
        return;
      }
      setBusy(null);
      await refresh();
    }
    await setSetting("pado.github.enabled", next).catch((e) => setError(String(e)));
  };

  const save = async (value: string) => {
    setError(null);
    try {
      await tools.githubSetToken(value);
      setToken("");
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  const source = !status ? "" : status.saved ? "Pado에 저장한 토큰을 써요." : status.gh ? "GitHub CLI(gh)에 로그인된 계정을 써요." : "토큰이 없어요. gh auth login으로 로그인하거나 아래에 토큰을 넣어 주세요.";
  return (
    <div className="mcp-row builtin">
      <label className="mcp-toggle" title={on ? "끄기" : "켜기"}>
        <input type="checkbox" checked={on} disabled={!!busy || !status} onChange={(e) => void toggle(e.target.checked)} />
        <span className="sr-only">GitHub 사용</span>
      </label>
      <div className="mcp-text">
        <b>GitHub <span className="muted">· Pado 기본 제공</span></b>
        <span className="muted small">
          에이전트가 이슈, PR, 리뷰, 코드 검색, Actions 기록을 GitHub에서 직접 읽어요. 기본은 읽기 전용이에요.
        </span>
        <span className="muted small">github-mcp-server 2.0.3 (MIT) · 처음 켤 때 약 10MB를 내려받고 체크섬을 확인해요.</span>
        {busy && <span className="small mcp-state installing">{busy}</span>}
        {status && <span className={"small mcp-state " + (status.saved || status.gh ? "ready" : "error")}>{source}</span>}
        {on && (
          <label className="small mcp-option">
            <input type="checkbox" checked={write} onChange={(e) => void setSetting("pado.github.write", e.target.checked)} /> 쓰기도 허용 (이슈·PR 만들기, 댓글, 병합)
          </label>
        )}
        <form
          className="mcp-token"
          onSubmit={(e) => {
            e.preventDefault();
            if (token.trim()) void save(token);
          }}
        >
          <input
            type="password"
            value={token}
            onChange={(e) => setToken(e.target.value)}
            placeholder={status?.saved ? "저장된 토큰 바꾸기" : "토큰 저장 (선택: fine-grained 개인 액세스 토큰)"}
            autoComplete="off"
            spellCheck={false}
            aria-label="GitHub 토큰"
          />
          <button type="submit" className="secondary" disabled={!token.trim()}>저장</button>
          {status?.saved && <button type="button" className="link-button small" onClick={() => void save("")}>저장한 토큰 지우기</button>}
        </form>
        <span className="muted small">저장한 토큰은 Windows 자격 증명 관리자에 들어가고, 에이전트를 시작할 때만 넘겨요. 새로 시작하는 대화부터 적용돼요.</span>
        {error && <span className="small mcp-state error">{error}</span>}
      </div>
    </div>
  );
}

function McpPanel({ root }: { root: string | null }) {
  const servers = useSyncExternalStore(onMcpChange, listMcp);
  const codemap = useSyncExternalStore(onCodemapChange, codemapState);
  const [codemapOn, setCodemapOn] = useState(codemapEnabled);
  const busy = codemap.state === "installing" || codemap.state === "indexing";
  const browserOn = useSetting("pado.browser.enabled", false);
  const docsOn = useSetting("pado.docs.enabled", false);
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [env, setEnv] = useState("");
  const [secretText, setSecretText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const remote = /^https?:\/\//i.test(command.trim());
  const valid = name.trim() && (remote || hasProgram(command));
  // The gate's report on what is being added, as it is typed.
  const preview = !command.trim()
    ? []
    : remote
      ? mcpFindings({ url: command.trim() })
      : (() => {
          const parts = [...command.trim().matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);
          return mcpFindings({ command: parts[0], args: parts.slice(1) });
        })();
  const [updates, setUpdates] = useState<{ checking: boolean; found: McpUpdate[]; note?: string }>({ checking: false, found: [] });

  const checkUpdates = async () => {
    setUpdates({ checking: true, found: [] });
    const found = await checkMcpUpdates(listMcp());
    setUpdates({ checking: false, found, note: found.length ? `새 버전이 있는 서버 ${found.length}개` : "버전이 고정된 서버는 모두 최신이에요." });
  };

  const updateOne = async (u: McpUpdate) => {
    setError(null);
    try {
      if (await applyMcpUpdate(u)) setUpdates((p) => ({ ...p, found: p.found.filter((x) => x !== u) }));
    } catch (e) {
      setError(String(e));
    }
  };

  const add = async () => {
    if (!valid) return;
    setError(null);
    const pairs = (text: string) =>
      Object.fromEntries(
        text.split(/\r?\n/).map((l) => l.trim()).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")).trim(), l.slice(l.indexOf("=") + 1).trim()]),
      );
    const values = { ...pairs(env), ...pairs(secretText) };
    const secrets = Object.keys(values).filter((k) => values[k] && (k in pairs(secretText) || looksSecret(k)));
    try {
      const added = remote ? await addRemoteMcp(name, command.trim(), values, { secrets }) : await addMcp(name, command, values, { secrets });
      if (!added) return;
      void gate.report("mcp", `${name.trim()} 등록`, command.trim(), null, [...preview, ...(secrets.length ? mcpFindings({ secrets }) : [])]).catch(() => {});
      setName("");
      setCommand("");
      setEnv("");
      setSecretText("");
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="agent-add mcp-panel">
      <h2>MCP 서버</h2>
      <p className="muted">
        여기 등록한 MCP 서버는 Pado가 시작하는 모든 에이전트(Claude Code, Codex, ACP 에이전트)에 함께 연결돼요.
        에이전트 자체 설정에 있던 MCP 서버도 그대로 쓰여요. 새로 시작하는 대화부터 적용돼요.
      </p>

      <div className="mcp-row builtin">
        <label className="mcp-toggle" title={codemapOn ? "끄기" : "켜기"}>
          <input
            type="checkbox"
            checked={codemapOn}
            disabled={busy}
            onChange={(e) => {
              setCodemapOn(e.target.checked);
              void setCodemapEnabled(e.target.checked, root);
            }}
          />
          <span className="sr-only">코드 지도 사용</span>
        </label>
        <div className="mcp-text">
          <b>코드 지도 <span className="muted">· Pado 기본 제공</span></b>
          <span className="muted small">
            폴더를 함수 호출 그래프로 색인해서, 에이전트가 grep 대신 "이 함수를 부르는 곳", "이 변경이 닿는 곳"을 바로 찾게 해요.
            색인은 이 컴퓨터에만 저장되고 밖으로 보내지 않아요.
          </span>
          <span className="muted small">
            {CODEMAP_INFO.name} {CODEMAP_INFO.version} ({CODEMAP_INFO.license}) · 처음 켤 때 약 49MB를 내려받고 체크섬을 확인해요.
          </span>
          {codemap.state !== "off" && (
            <span className={"small mcp-state " + codemap.state}>
              {codemap.state === "installing" ? "설치하는 중…" : codemap.state === "indexing" ? "색인하는 중…" : codemap.state === "error" ? `오류: ${codemap.message}` : `준비됨 · 노드 ${codemap.nodes.toLocaleString()}개, 연결 ${codemap.edges.toLocaleString()}개`}
            </span>
          )}
        </div>
      </div>

      <div className="mcp-row builtin">
        <label className="mcp-toggle" title={browserOn ? "끄기" : "켜기"}>
          <input type="checkbox" checked={browserOn} onChange={(e) => void setSetting("pado.browser.enabled", e.target.checked)} />
          <span className="sr-only">에이전트 브라우저 사용</span>
        </label>
        <div className="mcp-text">
          <b>브라우저 <span className="muted">· Pado 기본 제공</span></b>
          <span className="muted small">
            에이전트가 작업 화면의 Pado 브라우저에서 페이지를 열고, 누르고, 입력하고, 스크린샷과 콘솔 오류를 볼 수 있어요.
            하는 일은 그 브라우저에서 바로 보여요. 작업마다 따로 쓰는 프로필이라 내 브라우저의 로그인이나 쿠키를 쓰지 않고,
            작업을 지우면 기록도 함께 지워져요.
          </span>
          <span className="muted small">Playwright MCP 0.0.83 (Apache-2.0) · 처음 쓸 때 npx로 내려받아요 · 새로 시작하는 대화부터 적용돼요.</span>
        </div>
      </div>

      <GatePolicy />

      <GithubRow />

      <div className="mcp-row builtin">
        <label className="mcp-toggle" title={docsOn ? "끄기" : "켜기"}>
          <input type="checkbox" checked={docsOn} onChange={(e) => void setSetting("pado.docs.enabled", e.target.checked)} />
          <span className="sr-only">문서 찾기 사용</span>
        </label>
        <div className="mcp-text">
          <b>문서 찾기 <span className="muted">· Pado 기본 제공</span></b>
          <span className="muted small">
            에이전트가 쓰는 라이브러리의 최신 문서와 예제를 찾아 봐요. 오래된 API로 코드를 쓰는 실수를 줄여요.
            찾는 라이브러리 이름과 질문이 Context7(Upstash) 서버로 가요. 내 코드는 보내지 않아요.
          </span>
          <span className="muted small">Context7 MCP 4.4.4 (MIT) · 처음 쓸 때 npx로 내려받아요 · 키 없이 무료 한도로 써요.</span>
        </div>
      </div>

      {servers.length > 0 && (
        <div className="skills-installed-head">
          <b>등록한 서버</b>
          <span className="spacer" />
          <button type="button" className="link-button small" disabled={updates.checking} onClick={() => void checkUpdates()}>
            {updates.checking ? "확인하는 중…" : "업데이트 확인"}
          </button>
        </div>
      )}
      {updates.note && <p className="muted small" role="status">{updates.note}</p>}
      {servers.length > 0 && (
        <ul className="mcp-list">
          {servers.map((s) => (
            <li key={s.id} className={"mcp-row" + (s.enabled ? "" : " off")}>
              <label className="mcp-toggle" title={s.enabled ? "끄기" : "켜기"}>
                <input type="checkbox" checked={s.enabled} onChange={(e) => void setMcpEnabled(s.id, e.target.checked)} />
                <span className="sr-only">{s.name} 사용</span>
              </label>
              <div className="mcp-text">
                <b>{s.name}</b>
                <code>{s.url ? `원격 ${s.url}` : [s.command, ...s.args].join(" ")}</code>
                {Object.keys(s.url ? (s.headers ?? {}) : s.env).length > 0 && (
                  <span className="muted small">{s.url ? "헤더" : "환경 변수"} {Object.keys(s.url ? (s.headers ?? {}) : s.env).join(", ")}</span>
                )}
                {!!s.secrets?.length && <span className="muted small">비밀값 {s.secrets.join(", ")} · 자격 증명 관리자에 저장됨</span>}
                {!s.url && <ProbeRow id={s.id} name={s.name} />}
                {updates.found.filter((u) => u.server.id === s.id).map((u) => (
                  <span key={u.to} className="small mcp-update">
                    새 버전 {u.pkg} {u.from} → {u.to}
                    <button type="button" className="link-button small" onClick={() => void tools.openLink(changelogUrl(u.runtime, u.pkg))}>바뀐 점</button>
                    <button type="button" className="secondary" onClick={() => void updateOne(u)}>업데이트</button>
                  </span>
                ))}
              </div>
              <button type="button" className="icon-button" aria-label={`${s.name} 지우기`} title="지우기" onClick={() => void removeMcp(s.id)}>
                <Trash2 size={13} />
              </button>
            </li>
          ))}
        </ul>
      )}

      <form
        className="mcp-add"
        onSubmit={(e) => {
          e.preventDefault();
          add();
        }}
      >
        <label className="field">
          <span>이름</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="예: codebase-memory" />
        </label>
        <label className="field">
          <span>실행 명령 (stdio) 또는 원격 주소 (https://…)</span>
          <input value={command} onChange={(e) => setCommand(e.target.value)} placeholder="예: node C:\tools\server\index.js 또는 https://mcp.example.com/mcp" spellCheck={false} />
        </label>
        {preview.length > 0 && <Findings findings={preview} openQuiet />}
        <label className="field">
          <span>{remote ? "헤더" : "환경 변수"} (선택, 한 줄에 하나씩 {remote ? "이름=값" : "KEY=값"})</span>
          <textarea value={env} onChange={(e) => setEnv(e.target.value)} rows={2} spellCheck={false} />
        </label>
        <label className="field">
          <span>비밀값 (선택, 한 줄에 하나씩 {remote ? "이름=값, 예: Authorization=Bearer …" : "KEY=값, 예: GITHUB_TOKEN=…"})</span>
          <textarea className="mcp-secret" value={secretText} onChange={(e) => setSecretText(e.target.value)} rows={2} spellCheck={false} autoComplete="off" />
        </label>
        <p className="muted small">
          npx로 실행하는 서버는 Windows에서 <code>cmd /c npx -y 패키지</code>처럼 적어 주세요. 원격 주소는 streamable HTTP 서버만 돼요(http는 이 컴퓨터만).
          비밀값은 Windows 자격 증명 관리자에 저장하고, 에이전트를 시작할 때만 넘겨요. 위 칸에 넣은 값 중 키·토큰처럼 보이는 것도 비밀값으로 옮겨요.
          추가를 누르면 Pado가 명령을 한 번 더 보여 주고 확인을 받아요.
        </p>
        {error && <p className="small mcp-state error">{error}</p>}
        <div className="agent-setup-actions">
          <button type="submit" className="primary" disabled={!valid}>추가</button>
        </div>
      </form>
    </div>
  );
}
