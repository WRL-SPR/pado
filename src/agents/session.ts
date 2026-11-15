// One conversation with an agent CLI, turned from its JSON event stream into items the panel
// draws. Claude Code stays running between turns (stream-json on stdin and stdout) and asks the
// app before using tools; Codex runs one `codex exec` per turn and resumes its thread id.
import { agentProc, baseName, checkpoint, fs, gate, space as taskSpace, type GateFinding, type StartOptions } from "../lib/ipc";
import { riskSignals, type ChangedFile } from "./codecheck";
import { lineDiff } from "./updates";
import { codemapEnabled } from "./codemap";
import { setting } from "../editor/settings";
import { optionPrefs, rememberOption } from "./prefs";

export type AgentKind = "claude" | "codex" | "acp";
export type ToolStatus = "running" | "waiting" | "done" | "error" | "denied";

export type Item =
  /** `checkpoint` is the folder snapshot taken just before this message, to go back to. */
  | { kind: "user"; id: string; text: string; checkpoint?: string }
  | { kind: "text"; id: string; text: string }
  | {
      kind: "tool";
      id: string;
      title: string;
      detail?: string;
      file?: string;
      status: ToolStatus;
      output?: string;
    }
  | {
      kind: "permission";
      id: string;
      title: string;
      detail?: string;
      state: "pending" | "allowed" | "denied";
      canAllowEdits: boolean;
    }
  /** `undo` is set on the note a restore leaves: the snapshot that takes the restore back. */
  | { kind: "notice"; id: string; text: string; tone: "info" | "error"; undo?: string }
  | { kind: "turn"; id: string; files: string[]; seconds?: number }
  /** The verification gate's look at what the turn changed (codecheck.ts): signals, blast radius, tests. */
  | { kind: "check"; id: string; status: "checking" | "done"; files: number; findings: GateFinding[]; test?: TestState; review?: ReviewState };

/** Another vendor's agent reading the turn's diff (the gate's cross review). */
export type ReviewState = { state: "running" | "done" | "error"; reviewer: "claude" | "codex"; message?: string };

export type TestState =
  | { state: "ask"; suggestion: string | null }
  | { state: "off" }
  | { state: "running"; command: string }
  | { state: "done"; command: string; success: boolean; seconds: number; output: string; timedOut: boolean }
  | { state: "error"; message: string };

export type Status = "idle" | "starting" | "running" | "waiting" | "error";

/** A turn that just ended: the files it changed and the id of its check item, when it changed any. */
export interface TurnEnd {
  /** The user stopped it. */
  stopped: boolean;
  files: string[];
  check?: string;
}

export interface Usage {
  fiveHour?: number;
  sevenDay?: number;
}

export interface PlanStep {
  text: string;
  status: "done" | "active" | "todo";
}

/**
 * A file the agent touched. `baseline` is its content before the first edit: null when the
 * agent created it, undefined when it could not be captured (then it cannot be reverted).
 */
export interface Change {
  path: string;
  baseline: string | null | undefined;
  status: "pending" | "accepted" | "reverted";
}

/** Equal apart from line endings, which agents and editors change without meaning to. */
function sameText(a: string | null | undefined, b: string) {
  return typeof a === "string" && a.replace(/\r\n/g, "\n") === b.replace(/\r\n/g, "\n");
}

export interface SessionState {
  items: Item[];
  status: Status;
  mode: string;
  sessionId?: string;
  model?: string;
  usage?: Usage;
  plan?: PlanStep[];
  changes: Change[];
  /** Modes the agent reports itself (ACP agents); otherwise MODES[kind] applies. */
  modes?: ModeInfo[];
  /** Other settings the agent offers for the conversation, such as model and thinking level (ACP). */
  options?: SessionOption[];
  /** Raw event lines, newest last, for the "에이전트 기록" panel. */
  log: string[];
  /** The task's role from the procedure library (roles.ts): its name, and the text sent before the first message. */
  role?: { name: string; preamble: string };
  /** The session profile it was started from (profiles.rs): its variables go to the agent process. */
  profile?: { id: string; name: string };
  /** The profile's model and thinking choices, by option id, over the ones remembered for the agent. */
  presets?: Record<string, string>;
  /** Tokens the agent reported for this conversation, added up turn by turn. */
  tokens?: TokenCount;
  /** How full the agent says its context window is (ACP agents that report it). */
  context?: { used: number; size: number };
  /** Messages sent while a turn was running, sent one by one as turns end. */
  queued?: string[];
}

export interface TokenCount {
  /** Input not read from the cache. */
  input: number;
  output: number;
  /** Input read from the provider's prompt cache. */
  cached: number;
}

/** Adds one turn's usage, whichever names the agent uses for it. */
export function addUsage(total: TokenCount | undefined, u: any): TokenCount | undefined {
  if (!u || typeof u !== "object") return total;
  const n = (...keys: string[]) => keys.reduce((s, k) => s + (Number.isFinite(u[k]) ? Number(u[k]) : 0), 0);
  const cached = n("cache_read_input_tokens", "cached_input_tokens", "cachedReadTokens");
  // Codex (OpenAI) counts cached input inside input_tokens; Claude counts it apart.
  const inside = n("cached_input_tokens");
  const turn = {
    input: Math.max(0, n("input_tokens", "inputTokens", "cache_creation_input_tokens", "cachedWriteTokens") - inside),
    output: n("output_tokens", "outputTokens", "thoughtTokens"),
    cached,
  };
  if (!turn.input && !turn.output && !turn.cached) return total;
  const t = total ?? { input: 0, output: 0, cached: 0 };
  return { input: t.input + turn.input, output: t.output + turn.output, cached: t.cached + turn.cached };
}

/** One of an agent's own session settings (ACP "config options"): a choice among named values. */
export interface SessionOption {
  id: string;
  label: string;
  category?: string;
  value: string;
  choices: { value: string; label: string }[];
}

/**
 * Choices the CLIs take on their command line, shown like an ACP agent's options: Claude Code a
 * model alias (--model), Codex a reasoning effort (model_reasoning_effort). "" keeps the CLI's own default.
 */
const CLI_OPTIONS: Record<"claude" | "codex", SessionOption[]> = {
  claude: [{
    id: "model", label: "모델", category: "model", value: "",
    choices: [
      { value: "", label: "기본 (Claude Code 설정)" },
      { value: "opus", label: "Opus" },
      { value: "sonnet", label: "Sonnet" },
      { value: "haiku", label: "Haiku" },
    ],
  }],
  codex: [{
    id: "effort", label: "생각 깊이", category: "thought_level", value: "",
    choices: [
      { value: "", label: "기본" },
      { value: "low", label: "Low" },
      { value: "medium", label: "Medium" },
      { value: "high", label: "High" },
    ],
  }],
};

export function cliOptions(kind: "claude" | "codex"): SessionOption[] {
  const prefs = optionPrefs(kind);
  return CLI_OPTIONS[kind].map((o) => (o.choices.some((c) => c.value === prefs[o.id]) ? { ...o, value: prefs[o.id] } : o));
}

export interface ModeInfo {
  id: string;
  label: string;
  hint: string;
}

export const MODES: Record<"claude" | "codex", { id: string; label: string; hint: string }[]> = {
  claude: [
    { id: "default", label: "묻고 진행", hint: "파일 수정과 명령 실행 전에 물어봐요" },
    { id: "acceptEdits", label: "수정은 자동", hint: "파일 수정은 바로 하고, 명령은 물어봐요" },
    { id: "plan", label: "계획만", hint: "아무것도 바꾸지 않고 계획만 세워요" },
  ],
  codex: [
    { id: "workspace-write", label: "폴더 안 쓰기", hint: "열린 폴더 안에서만 파일을 바꿀 수 있어요" },
    { id: "read-only", label: "읽기 전용", hint: "파일을 읽기만 하고 바꾸지 않아요" },
  ],
};

const OUTPUT_LIMIT = 6000;
const LOG_LIMIT = 500;
const decoder = new TextDecoder();
const encoder = new TextEncoder();
const EDIT_TOOLS = new Set(["Write", "Edit", "MultiEdit", "NotebookEdit"]);

/** Korean title and one-line detail for a Claude Code tool call. */
function describeClaudeTool(name: string, input: Record<string, unknown>) {
  const s = (k: string) => (typeof input[k] === "string" ? (input[k] as string) : undefined);
  const file = s("file_path") ?? s("notebook_path");
  switch (name) {
    case "Read":
      return { title: "파일 읽기", detail: file && baseName(file), file };
    case "Write":
      return { title: "파일 쓰기", detail: file && baseName(file), file };
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return { title: "파일 수정", detail: file && baseName(file), file };
    case "Bash":
    case "PowerShell":
      return { title: "명령 실행", detail: s("command") };
    case "Glob":
      return { title: "파일 찾기", detail: s("pattern") };
    case "Grep":
      return { title: "내용 검색", detail: s("pattern") };
    case "WebFetch":
      return { title: "웹 페이지 읽기", detail: s("url") };
    case "WebSearch":
      return { title: "웹 검색", detail: s("query") };
    case "Task":
    case "Agent":
      return { title: "하위 에이전트", detail: s("description") };
    case "TodoWrite":
      return { title: "할 일 정리" };
    default:
      return { title: name };
  }
}

function toolResultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content))
    return content.map((c) => (c && typeof c === "object" && "text" in c ? String(c.text) : "")).join("\n");
  return "";
}

const clip = (s: string) => (s.length > OUTPUT_LIMIT ? "…\n" + s.slice(-OUTPUT_LIMIT) : s);

/** Codex wraps commands as `pwsh.exe -Command '…'`; show only the command itself. */
function unwrapCommand(cmd: string) {
  const m = cmd.match(/-Command\s+'([\s\S]*)'\s*$/);
  return m ? m[1].replace(/''/g, "'") : cmd;
}

// One listener for all sessions, routed by process id.
const byProc = new Map<string, AgentSession>();
let routing: Promise<unknown> | null = null;
function ensureRouting() {
  routing ??= Promise.all([
    agentProc.onLine((id, line) => byProc.get(id)?.handleLine(id, line)),
    agentProc.onExit((id, code, stderr) => byProc.get(id)?.handleExit(id, code, stderr)),
  ]);
}

export class AgentSession {
  state: SessionState;
  private listeners = new Set<() => void>();
  protected proc: string | null = null;
  protected seq = 0;
  protected turnFiles = new Set<string>();
  protected turnStart = 0;
  private permissionInput = new Map<string, { input: unknown; suggestions: unknown[]; toolId?: string }>();
  protected stopTimer: number | null = null;
  protected stopping = false;
  /** Snapshot of the folder from the start of the running turn. */
  private snapshot: string | null = null;
  /** Codex numbers its items from item_0 in every run (one run per turn); this keeps turns apart. */
  private codexRun = "";

  constructor(readonly kind: AgentKind, readonly cwd: string, mode?: string) {
    this.state = {
      items: [], status: "idle", mode: mode ?? (kind === "acp" ? "" : MODES[kind][0].id), changes: [], log: [],
      options: kind === "acp" ? undefined : cliOptions(kind),
    };
    ensureRouting();
  }

  /** Which agent this is, for its avatar and name. */
  get agentId(): string {
    return this.kind;
  }

  get label(): string {
    return this.kind === "claude" ? "Claude Code" : "Codex";
  }

  /** The modes the composer offers. */
  get modes(): ModeInfo[] {
    return this.state.modes ?? (this.kind === "acp" ? [] : MODES[this.kind]);
  }

  protected absolute(path: string) {
    // Agents write Windows paths their own way ("/C:/x/y", "C:/x/y", "file:///C:/x/y"); one file must be one change.
    const p = path.replace(/^file:\/\//i, "").replace(/^\/([a-zA-Z]:)/, "$1").replace(/\//g, "\\");
    return /^([a-zA-Z]:\\|\\)/.test(p) ? p : `${this.cwd.replace(/[\\/]$/, "")}\\${p}`;
  }

  /**
   * Remembers a file the agent is about to change. Tool calls arrive before they run, so reading
   * the file now captures the original; pass `readNow = false` when the edit already happened.
   */
  protected trackChange(rawPath: string, readNow = true, known?: string | null) {
    const path = this.absolute(rawPath);
    this.turnFiles.add(path);
    const existing = this.state.changes.find((c) => c.path.toLowerCase() === path.toLowerCase());
    if (existing) {
      // A file accepted or reverted earlier needs review again once the agent touches it.
      if (existing.status !== "pending")
        this.set({ changes: this.state.changes.map((c) => (c === existing ? { ...c, status: "pending" } : c)) });
      return;
    }
    // ACP agents may hand over the original text themselves (diff content or our own fs write).
    this.set({ changes: [...this.state.changes, { path, baseline: known, status: "pending" }] });
    if (!readNow || known !== undefined) return;
    fs.readFile(path)
      .then((bytes) => decoder.decode(bytes))
      .catch((e) => (String(e).includes("ENOENT") ? null : undefined))
      .then((baseline) =>
        // Someone may have supplied the exact original meanwhile (an ACP write); keep that one.
        this.set({ changes: this.state.changes.map((c) => (c.path === path && c.baseline === undefined ? { ...c, baseline } : c)) }),
      );
  }

  acceptChange(path: string) {
    this.set({ changes: this.state.changes.map((c) => (c.path === path ? { ...c, status: "accepted" } : c)) });
  }

  acceptAll() {
    this.set({ changes: this.state.changes.map((c) => (c.status === "pending" ? { ...c, status: "accepted" } : c)) });
  }

  /** Puts the file back as it was before the agent touched it (deletes it if the agent created it). */
  async revertChange(path: string) {
    const change = this.state.changes.find((c) => c.path === path);
    if (!change || change.baseline === undefined) return;
    if (change.baseline === null) await fs.removeFile(path);
    else await fs.writeFile(path, encoder.encode(change.baseline));
    this.set({ changes: this.state.changes.map((c) => (c.path === path ? { ...c, status: "reverted" } : c)) });
  }

  async revertAll() {
    for (const c of this.state.changes) if (c.status === "pending" && c.baseline !== undefined) await this.revertChange(c.path);
  }

  /** One block undone: the file gets `text`, and once nothing differs from the original it counts as reverted. */
  async revertHunk(path: string, text: string) {
    await fs.writeFile(path, encoder.encode(text));
    this.set({ changes: this.state.changes.map((c) => (c.path === path && sameText(c.baseline, text) ? { ...c, status: "reverted" } : c)) });
  }

  /** The file was edited to `text` outside the diff view (in the editor); back to its original means reverted. */
  noteText(path: string, text: string) {
    this.set({
      changes: this.state.changes.map((c) =>
        c.path === path && c.status === "pending" && sameText(c.baseline ?? "", text) ? { ...c, status: "reverted" } : c,
      ),
    });
  }

  /** One block kept: it moves into the baseline, and once nothing is left to review the file counts as accepted. */
  acceptHunk(path: string, baseline: string, current: string) {
    this.set({
      changes: this.state.changes.map((c) =>
        c.path === path ? { ...c, baseline, status: sameText(baseline, current) ? "accepted" : c.status } : c,
      ),
    });
  }

  subscribe = (cb: () => void) => {
    this.listeners.add(cb);
    return () => void this.listeners.delete(cb);
  };

  getState = () => this.state;

  protected set(patch: Partial<SessionState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((l) => l());
  }

  protected push(item: Item) {
    this.set({ items: [...this.state.items, item] });
  }

  protected patchItem(id: string, patch: Partial<Item>) {
    this.set({ items: this.state.items.map((i) => (i.id === id ? ({ ...i, ...patch } as Item) : i)) });
  }

  protected nextId(prefix: string) {
    return `${prefix}-${++this.seq}`;
  }

  get busy() {
    return this.state.status === "running" || this.state.status === "waiting" || this.state.status === "starting";
  }

  async send(text: string) {
    if (!text.trim() || this.busy) return;
    text = await this.beginTurn(text);
    try {
      if (this.kind === "claude") await this.sendClaude(text);
      else await this.sendCodex(text);
    } catch (e) {
      this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: `시작하지 못했어요: ${e}` });
      this.set({ status: "error" });
    }
  }

  /** The task this session belongs to: its agent runs in the task's space and stops with it. */
  space?: { id: string; copy?: string };

  /** Opens (or refreshes) the task's space, before anything starts in it. */
  openSpace() {
    return this.space ? taskSpace.open(this.space.id, this.cwd, this.space.copy) : Promise.resolve();
  }

  /** Starts this agent; the command line itself is built in src-tauri/src/agent.rs from the agent id. */
  protected async spawn(options: StartOptions = {}) {
    const id = crypto.randomUUID();
    byProc.set(id, this);
    this.proc = id;
    this.set({ status: "starting" });
    await this.openSpace();
    const extras = {
      codemap: codemapEnabled(),
      browser: setting("pado.browser.enabled", false),
      github: setting("pado.github.enabled", false),
      github_write: setting("pado.github.write", false),
      docs: setting("pado.docs.enabled", false),
      memory: setting("pado.memory.enabled", false),
      profile: this.state.profile?.id,
    };
    await agentProc.start(id, this.agentId, this.cwd, { ...options, ...extras }, this.space?.id);
    return id;
  }

  private async sendClaude(text: string) {
    if (!this.proc) {
      await this.spawn({ mode: this.state.mode, resume: this.state.sessionId, model: this.optionValue("model") || undefined });
    }
    this.set({ status: "running" });
    await agentProc.send(this.proc!, JSON.stringify({ type: "user", message: { role: "user", content: text } }));
  }

  private async sendCodex(text: string) {
    this.codexRun = Date.now().toString(36);
    const id = await this.spawn({ mode: this.state.mode, resume: this.state.sessionId, effort: this.optionValue("effort") || undefined });
    this.set({ status: "running" });
    await agentProc.send(id, text);
    await agentProc.closeInput(id);
  }

  /** Answers a pending tool permission request (Claude Code only). */
  respond(itemId: string, allow: boolean, allowEdits = false) {
    const req = this.permissionInput.get(itemId);
    if (!req || !this.proc) return;
    this.permissionInput.delete(itemId);
    const response = allow
      ? { behavior: "allow", updatedInput: req.input, ...(allowEdits ? { updatedPermissions: req.suggestions } : {}) }
      : { behavior: "deny", message: "사용자가 거부했어요." };
    agentProc.send(
      this.proc,
      JSON.stringify({ type: "control_response", response: { subtype: "success", request_id: itemId, response } }),
    );
    this.patchItem(itemId, { state: allow ? "allowed" : "denied" });
    if (req.toolId) this.patchItem(req.toolId, { status: allow ? "running" : "denied" });
    if (allowEdits) this.set({ mode: "acceptEdits" });
    this.set({ status: "running" });
  }

  /** Stops the current turn. Claude gets an interrupt first and is killed if it does not stop. */
  stop() {
    if (!this.proc) return;
    const proc = this.proc;
    this.stopping = true;
    if (this.kind === "claude") {
      agentProc.send(proc, JSON.stringify({ type: "control_request", request_id: crypto.randomUUID(), request: { subtype: "interrupt" } }));
      this.stopTimer = window.setTimeout(() => {
        if (this.proc === proc && this.busy) agentProc.kill(proc);
      }, 4000);
    } else agentProc.kill(proc);
  }

  /** Changes one of the agent's session settings (model, thinking level); only ACP agents have them. */
  setOption(id: string, value: string) {
    if (this.kind === "acp" || this.busy) return;
    rememberOption(this.kind, id, value);
    this.set({ options: (this.state.options ?? []).map((o) => (o.id === id ? { ...o, value } : o)) });
    // Claude Code reads --model at start; the next message restarts it on the same conversation.
    if (this.kind === "claude" && this.proc) {
      const proc = this.proc;
      this.proc = null;
      byProc.delete(proc);
      agentProc.kill(proc);
    }
  }

  /** The value chosen for one of the CLI options, if any. */
  protected optionValue(id: string) {
    return this.state.options?.find((o) => o.id === id)?.value || undefined;
  }

  /** Changes the permission or sandbox mode; Claude restarts on the same session to apply it. */
  setMode(mode: string) {
    if (this.busy || mode === this.state.mode) return;
    if (this.kind === "claude" && this.proc) {
      const proc = this.proc;
      this.proc = null;
      byProc.delete(proc);
      agentProc.kill(proc);
    }
    this.set({ mode });
  }

  /** Starts a fresh conversation. */
  reset() {
    if (this.proc) {
      byProc.delete(this.proc);
      agentProc.kill(this.proc);
      this.proc = null;
    }
    this.permissionInput.clear();
    this.set({ items: [], status: "idle", sessionId: undefined, plan: undefined, changes: [], log: [], tokens: undefined, context: undefined, queued: undefined });
  }

  /** What is worth keeping when the app closes; the raw event log is trimmed. */
  saveState(): SessionState {
    return { ...this.state, log: this.state.log.slice(-100) };
  }

  /**
   * Puts back a conversation saved by an earlier run. Nothing is running any more, so whatever
   * was in flight then is shown as cut off; the agent resumes its session on the next message.
   */
  restore(saved: SessionState) {
    const busy = saved.status === "running" || saved.status === "waiting" || saved.status === "starting";
    const items: Item[] = saved.items.map((i) =>
      i.kind === "tool" && (i.status === "running" || i.status === "waiting") ? { ...i, status: "denied" }
        : i.kind === "permission" && i.state === "pending" ? { ...i, state: "denied" }
          : i,
    );
    // Keep new item ids clear of the restored ones.
    this.seq = Math.max(0, ...items.map((i) => Number(i.id.split("-").pop()) || 0));
    if (busy) items.push({ kind: "notice", id: this.nextId("n"), tone: "info", text: "앱이 닫혀서 작업이 중간에 멈췄어요. 이어서 말하면 다시 시작해요." });
    this.state = { ...saved, items, status: saved.status === "error" ? "error" : "idle", queued: undefined };
    // Tasks saved before the CLIs had options get them now.
    if (this.kind !== "acp" && !saved.options) this.state.options = cliOptions(this.kind);
  }

  /** Ends the agent process but keeps the conversation on screen (its folder is about to go). */
  async shutdown() {
    if (!this.proc) return;
    const proc = this.proc;
    this.proc = null;
    byProc.delete(proc);
    await agentProc.kill(proc);
  }

  /** Stops the CLI. Subscribers stay, since React may remount and reuse this session. */
  dispose() {
    this.reset();
  }

  /**
   * Shows the prompt and snapshots the folder, so the turn's changes can be found afterwards and
   * the folder can be put back to this point. Returns the text to send the agent.
   */
  /** Gives the task a role; it takes effect with the first message (later, the agent already has its own way of working). */
  setRole(role: { name: string; preamble: string } | undefined) {
    this.set({ role });
  }

  /** Starts this session the way a profile says: its variables, and its model and thinking choices. */
  useProfile(profile: { id: string; name: string }, presets: Record<string, string>) {
    const options = this.state.options?.map((o) => (o.choices.some((c) => c.value === presets[o.id]) ? { ...o, value: presets[o.id] } : o));
    this.set({ profile, presets, options });
  }

  /** Sends now, or after the running turn ends (the session board's way to give a busy session work). */
  sendOrQueue(text: string) {
    if (!text.trim()) return;
    if (this.busy) this.set({ queued: [...(this.state.queued ?? []), text] });
    else void this.send(text);
  }

  /** Drops the messages waiting for the turn to end. */
  clearQueue() {
    this.set({ queued: undefined });
  }

  protected async beginTurn(text: string) {
    const first = !this.state.items.some((i) => i.kind === "user");
    const id = this.nextId("u");
    this.push({ kind: "user", id, text });
    this.turnFiles.clear();
    this.turnStart = Date.now();
    this.set({ status: "starting" });
    // Without git (or in a folder git cannot read) only the agent's own tool events count.
    this.snapshot = await checkpoint.take(this.cwd).catch(() => null);
    if (this.snapshot) this.patchItem(id, { checkpoint: this.snapshot });
    const note = this.restoreNote;
    this.restoreNote = null;
    if (first && this.state.role) text = this.state.role.preamble + text;
    return note ? `${note}\n\n${text}` : text;
  }

  /** Told to the agent with the next message, since it still remembers the files as it left them. */
  private restoreNote: string | null = null;

  /**
   * Puts the folder back to how it was just before the user message `itemId` (or, with `undo`,
   * to how it was before an earlier restore). The conversation stays; the agent hears about it.
   */
  async rewind(target: { itemId: string } | { undo: string }) {
    if (this.busy) return;
    let tree: string | undefined;
    let label: string;
    if ("undo" in target) {
      tree = target.undo;
      label = "되돌리기를 취소했어요";
    } else {
      const item = this.state.items.find((i) => i.id === target.itemId);
      if (item?.kind !== "user" || !item.checkpoint) return;
      tree = item.checkpoint;
      const quote = item.text.trim().split(/\r?\n/)[0];
      label = `'${quote.length > 24 ? quote.slice(0, 23) + "…" : quote}' 보내기 전으로 되돌렸어요`;
    }
    try {
      const { undo, files } = await checkpoint.restore(this.cwd, tree);
      this.push({ kind: "notice", id: this.nextId("n"), tone: "info", text: `${label} (파일 ${files.length}개)`, undo });
      this.restoreNote =
        "[참고] 사용자가 프로젝트 파일을 이 대화의 이전 시점으로 되돌렸어요. 그 뒤에 바뀐 내용은 이제 파일에 없으니, 파일을 다시 읽고 판단해 주세요.";
      await this.recheckChanges();
    } catch (e) {
      this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: `되돌리지 못했어요: ${e}` });
    }
  }

  /** After the folder moved under them, a change is back to its original, or under review again. */
  private async recheckChanges() {
    const changes = await Promise.all(
      this.state.changes.map(async (c) => {
        if (c.baseline === undefined) return c;
        const now = await fs.readFile(c.path).then((b) => decoder.decode(b), () => null);
        const same = c.baseline === now || (now !== null && sameText(c.baseline, now));
        // Accepted blocks move into the baseline, so matching it can mean "accepted" as well as "reverted".
        if (same) return c.status === "pending" ? { ...c, status: "reverted" as const } : c;
        return c.status === "reverted" ? { ...c, status: "pending" as const } : c;
      }),
    );
    this.set({ changes });
  }

  protected endTurn() {
    if (this.stopTimer) window.clearTimeout(this.stopTimer);
    this.stopTimer = null;
    // A turn the user stopped keeps its queue for them to look at; any other goes on to the next.
    const stopped = this.stopping;
    this.stopping = false;
    const id = this.nextId("t");
    this.push({
      kind: "turn",
      id,
      files: [...this.turnFiles],
      seconds: Math.round((Date.now() - this.turnStart) / 1000),
    });
    this.set({ status: "idle" });
    // The next queued message waits for this turn's changes and check: they read the turn's files,
    // which the next turn starts over.
    void this.collectChanges(id)
      .then(() => this.checkTurn())
      .catch(() => undefined)
      // The work board judges the turn (and may send it back) before anything queued goes out.
      .then((check) => Promise.all([...this.turnListeners].map((l) => Promise.resolve(l({ stopped, files: [...this.turnFiles], check })).catch(() => {}))))
      .then(() => {
        const [next, ...rest] = this.state.queued ?? [];
        if (next === undefined || stopped || this.busy) return;
        this.set({ queued: rest.length ? rest : undefined });
        void this.send(next);
      });
  }

  private turnListeners = new Set<(turn: TurnEnd) => void | Promise<void>>();

  /** Calls `cb` after each turn, once its changes are collected and checked; queued messages wait for it. */
  onTurnEnd(cb: (turn: TurnEnd) => void | Promise<void>) {
    this.turnListeners.add(cb);
    return () => void this.turnListeners.delete(cb);
  }

  /** Each changed file as it was when the turn began (from the turn's snapshot), by lower-case path. */
  private turnBefore = new Map<string, string | null | undefined>();

  /**
   * The verification gate's check of the turn just ended: risk signals, the blast radius, and the
   * project's tests (once the user has confirmed the command). Never applies or merges anything.
   */
  private async checkTurn(): Promise<string | undefined> {
    const paths = [...this.turnFiles];
    if (!paths.length) return undefined;
    const files: ChangedFile[] = await Promise.all(
      paths.map(async (path) => {
        const after = await fs.readFile(path).then((b) => decoder.decode(b), () => null);
        const known = this.turnBefore.get(path.toLowerCase());
        const baseline = known !== undefined ? known : this.state.changes.find((c) => c.path.toLowerCase() === path.toLowerCase())?.baseline;
        // An unknown original is treated as unchanged rather than as all new.
        return { path, before: baseline === undefined ? after : baseline, after };
      }),
    );
    this.turnBefore.clear();
    const id = this.nextId("c");
    this.checkDiffs.set(
      id,
      files.map((f) => `--- ${f.before === null ? "/dev/null" : f.path}\n+++ ${f.after === null ? "/dev/null" : f.path}\n${lineDiff(f.before ?? "", f.after ?? "")}`).join("\n"),
    );
    // If the look itself fails, the check says so rather than showing a clean result.
    const signals = await riskSignals(files).catch((e): GateFinding[] => [{ level: "warn", rule: "check-failed", text: `바뀐 파일을 살펴보지 못했어요: ${e}` }]);
    this.push({ kind: "check", id, status: "checking", files: files.length, findings: signals });
    const impact = await this.impactFinding(files);
    if (impact) this.patchCheck(id, (c) => ({ findings: [...c.findings, impact] }));
    const info = await gate.testInfo(this.cwd).catch(() => null);
    if (info?.command) await this.runCheckTests(id);
    else this.patchCheck(id, () => ({ test: info?.off ? { state: "off" } : { state: "ask", suggestion: info?.suggestion ?? null } }));
    this.patchCheck(id, () => ({ status: "done" }));
    this.reportCheck(id);
    return id;
  }

  /** Which changed functions other code calls, from the language servers (best effort, a few files). */
  private async impactFinding(files: ChangedFile[]): Promise<GateFinding | null> {
    const { impactOf } = await import("./impact");
    const work = files.filter((f) => f.before !== null && f.after !== null).slice(0, 6);
    const all = await Promise.race([
      Promise.all(work.map((f) => impactOf(f.path, f.before, f.after!).catch(() => []))),
      new Promise<never[]>((r) => setTimeout(() => r([]), 20000)),
    ]);
    const used = all.flat().filter((s) => s.callers.length);
    if (!used.length) return null;
    const callers = used.reduce((n, s) => n + s.callers.length, 0);
    const where = new Set(used.flatMap((s) => s.callers.map((c) => c.path.toLowerCase()))).size;
    const names = used.map((s) => s.name);
    return {
      level: "info",
      rule: "impact",
      text: `바뀐 ${names.length > 3 ? `${names.slice(0, 3).join(", ")} 외 ${names.length - 3}개` : names.join(", ")}를 ${where}개 파일의 ${callers}곳에서 불러요`,
    };
  }

  private patchCheck(id: string, f: (c: Extract<Item, { kind: "check" }>) => Partial<Extract<Item, { kind: "check" }>>) {
    const c = this.state.items.find((i): i is Extract<Item, { kind: "check" }> => i.id === id && i.kind === "check");
    if (c) this.patchItem(id, f(c));
  }

  /** Runs the project's confirmed test command in the task's folder and puts the result in the check. */
  async runCheckTests(id: string) {
    this.patchCheck(id, () => ({ test: { state: "running", command: "" } }));
    try {
      const r = await gate.runTests(this.cwd);
      const tests: GateFinding = r.timed_out
        ? { level: "warn", rule: "tests", text: `테스트가 10분 안에 끝나지 않아 멈췄어요 (${r.command})` }
        : r.success
          ? { level: "ok", rule: "tests", text: `테스트 통과 (${r.command}, ${r.seconds}초)` }
          : { level: "danger", rule: "tests", text: `테스트 실패 (${r.command}, 종료 코드 ${r.code ?? "?"})` };
      this.patchCheck(id, (c) => ({
        findings: [...c.findings.filter((f) => f.rule !== "tests"), tests],
        test: { state: "done", command: r.command, success: r.success, seconds: r.seconds, output: r.output, timedOut: r.timed_out },
      }));
    } catch (e) {
      this.patchCheck(id, () => ({ test: { state: "error", message: String(e) } }));
    }
  }

  /** Sets the project's test command (Pado asks the user to confirm it first) and runs it; null turns tests off. */
  async setCheckTests(id: string, command: string | null) {
    const ok = await gate.setTest(this.cwd, command).catch((e) => {
      this.patchCheck(id, () => ({ test: { state: "error", message: String(e) } }));
      return false;
    });
    if (!ok) return;
    if (command === null) this.patchCheck(id, () => ({ test: { state: "off" } }));
    else {
      await this.runCheckTests(id);
      this.reportCheck(id);
    }
  }

  /** Each check's diff, kept for a cross review while the app runs (not saved with the task). */
  private checkDiffs = new Map<string, string>();

  /** Whether a check can still be reviewed (its diff is in memory) and by whom: another vendor than this agent. */
  reviewers(id: string): ("claude" | "codex")[] {
    if (!this.checkDiffs.has(id)) return [];
    return this.kind === "claude" ? ["codex"] : this.kind === "codex" ? ["claude"] : ["claude", "codex"];
  }

  /** Has another vendor's agent read the turn's diff (read-only) and adds what it found to the check. */
  async crossReview(id: string, reviewer: "claude" | "codex") {
    const diff = this.checkDiffs.get(id);
    if (!diff) return;
    this.patchCheck(id, () => ({ review: { state: "running", reviewer } }));
    try {
      const answer = await gate.crossReview(this.cwd, reviewer, diff);
      const who = reviewer === "codex" ? "Codex" : "Claude Code";
      const LEVEL = { 필수: "danger", 권장: "warn", 참고: "info" } as const;
      const found: GateFinding[] = answer
        .split(/\r?\n/)
        .map((l) => /^\s*[-*]?\s*\[(필수|권장|참고)\]\s*(.+)$/.exec(l))
        .filter((m): m is RegExpExecArray => !!m)
        .map((m) => ({ level: LEVEL[m[1] as keyof typeof LEVEL], rule: `review-${reviewer}`, text: `${who}: ${m[2].trim()}` }));
      const findings = found.length ? found : [{ level: "ok" as const, rule: `review-${reviewer}`, text: `${who} 검토: 문제를 찾지 못했어요` }];
      this.patchCheck(id, (c) => ({ findings: [...c.findings.filter((f) => f.rule !== `review-${reviewer}`), ...findings], review: { state: "done", reviewer } }));
      this.reportCheck(id);
    } catch (e) {
      this.patchCheck(id, () => ({ review: { state: "error", reviewer, message: String(e) } }));
    }
  }

  private reportCheck(id: string) {
    const c = this.state.items.find((i): i is Extract<Item, { kind: "check" }> => i.id === id && i.kind === "check");
    if (c) void gate.report("code", `에이전트 차례: 파일 ${c.files}개`, this.cwd, this.space?.id ?? null, c.findings).catch(() => {});
  }

  /**
   * Adds every file that differs from the turn's snapshot, so edits made through shell commands
   * (Codex works this way) are reviewable too. Originals the tool events captured are kept.
   */
  private async collectChanges(turnId: string) {
    const from = this.snapshot;
    this.snapshot = null;
    if (!from) return;
    const diff = await checkpoint.diff(this.cwd, from).catch(() => []);
    for (const d of diff) {
      const path = this.absolute(d.path.replace(/\//g, "\\"));
      const baseline =
        d.status === "A" ? null : await checkpoint.read(this.cwd, from, d.path).then((t) => t ?? undefined, () => undefined);
      this.turnBefore.set(path.toLowerCase(), baseline);
      this.trackChange(path, false, baseline);
      this.setBaseline(path, baseline);
    }
    if (diff.length) this.patchItem(turnId, { files: [...this.turnFiles] });
  }

  handleLine(proc: string, line: string) {
    if (proc !== this.proc) return;
    const log = this.state.log.length >= LOG_LIMIT ? this.state.log.slice(-LOG_LIMIT + 1) : this.state.log;
    this.state = { ...this.state, log: [...log, line] };
    let ev: any;
    try {
      ev = JSON.parse(line);
    } catch {
      return;
    }
    this.onMessage(ev);
  }

  protected onMessage(ev: any) {
    if (this.kind === "claude") this.onClaude(ev);
    else this.onCodex(ev);
  }

  /** Fills in an original that is still unknown (an ACP write lands before our own read does). */
  protected setBaseline(rawPath: string, baseline: string | null | undefined) {
    const path = this.absolute(rawPath).toLowerCase();
    this.set({
      changes: this.state.changes.map((c) => (c.path.toLowerCase() === path && c.baseline === undefined ? { ...c, baseline } : c)),
    });
  }

  handleExit(proc: string, code: number | null, stderr: string) {
    byProc.delete(proc);
    if (proc !== this.proc) return;
    this.proc = null;
    if (this.busy) {
      if (this.stopping) {
        this.push({ kind: "notice", id: this.nextId("n"), tone: "info", text: "멈췄어요." });
      } else if (code !== 0) {
        const why = stderr.trim().split(/\r?\n/).filter((l) => !l.includes("[mcp-sdk]")).slice(-3).join("\n");
        this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: why || `에이전트가 종료됐어요 (코드 ${code}).` });
      }
      this.endTurn();
    }
  }

  private onClaude(ev: any) {
    switch (ev.type) {
      case "system":
        if (ev.subtype === "init") this.set({ sessionId: ev.session_id, model: ev.model });
        else if (ev.subtype === "permission_denied" && ev.tool_use_id) this.patchItem(ev.tool_use_id, { status: "denied" });
        return;
      case "assistant":
        for (const block of ev.message?.content ?? []) {
          if (block.type === "text" && block.text?.trim()) {
            this.push({ kind: "text", id: this.nextId("a"), text: block.text });
          } else if (block.type === "tool_use" && block.name === "TodoWrite") {
            // The agent's own task list becomes the plan card instead of a tool card.
            const todos: any[] = block.input?.todos ?? [];
            this.set({
              plan: todos.map((t) => ({
                text: t.content ?? "",
                status: t.status === "completed" ? "done" : t.status === "in_progress" ? "active" : "todo",
              })),
            });
          } else if (block.type === "tool_use") {
            const d = describeClaudeTool(block.name, block.input ?? {});
            this.push({ kind: "tool", id: block.id, status: "running", ...d });
            if (EDIT_TOOLS.has(block.name) && d.file) this.trackChange(d.file);
          }
        }
        return;
      case "user":
        for (const block of ev.message?.content ?? []) {
          if (block.type !== "tool_result") continue;
          const current = this.state.items.find((i) => i.id === block.tool_use_id);
          if (current?.kind === "tool" && current.status === "denied") continue;
          this.patchItem(block.tool_use_id, {
            status: block.is_error ? "error" : "done",
            output: clip(toolResultText(block.content)),
          });
        }
        return;
      case "control_request": {
        const req = ev.request;
        if (req?.subtype !== "can_use_tool") return;
        const d = describeClaudeTool(req.tool_name, req.input ?? {});
        const suggestions: unknown[] = req.permission_suggestions ?? [];
        this.permissionInput.set(ev.request_id, { input: req.input, suggestions, toolId: req.tool_use_id });
        this.push({
          kind: "permission",
          id: ev.request_id,
          title: d.title,
          detail: d.detail ?? req.description,
          state: "pending",
          canAllowEdits: suggestions.some((s: any) => s?.type === "setMode" && s?.mode === "acceptEdits"),
        });
        if (req.tool_use_id) this.patchItem(req.tool_use_id, { status: "waiting" });
        this.set({ status: "waiting" });
        return;
      }
      case "rate_limit_event": {
        const w = ev.rate_limit_info?.unifiedWindows;
        if (w) this.set({ usage: { fiveHour: w.five_hour?.utilization, sevenDay: w.seven_day?.utilization } });
        return;
      }
      case "result":
        if (ev.is_error && ev.result) this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: String(ev.result) });
        if (ev.session_id) this.set({ sessionId: ev.session_id });
        this.set({ tokens: addUsage(this.state.tokens, ev.usage) });
        this.endTurn();
        return;
    }
  }

  private onCodex(ev: any) {
    const item = ev.item && { ...ev.item, id: `x${this.codexRun}-${ev.item.id}` };
    switch (ev.type) {
      case "thread.started":
        this.set({ sessionId: ev.thread_id });
        return;
      case "item.started":
      case "item.updated":
      case "item.completed": {
        if (!item) return;
        const done = ev.type === "item.completed";
        if (item.type === "agent_message" && done && item.text?.trim()) {
          this.push({ kind: "text", id: item.id, text: item.text });
        } else if (item.type === "command_execution") {
          const status: ToolStatus = !done ? "running" : item.exit_code === 0 ? "done" : "error";
          const patch = { title: "명령 실행", detail: unwrapCommand(item.command ?? ""), status, output: clip(item.aggregated_output ?? "") };
          if (this.state.items.some((i) => i.id === item.id)) this.patchItem(item.id, patch);
          else this.push({ kind: "tool", id: item.id, ...patch });
        } else if (item.type === "file_change") {
          const paths: string[] = (item.changes ?? []).map((c: any) => c.path).filter(Boolean);
          // Seen first at item.started, the files are still untouched; seen first at completion, they are not.
          paths.forEach((p) => this.trackChange(p, !done));
          const patch = {
            title: "파일 수정",
            detail: paths.map((p) => baseName(p)).join(", "),
            file: paths.length === 1 ? paths[0] : undefined,
            status: (done ? (item.status === "failed" ? "error" : "done") : "running") as ToolStatus,
          };
          if (this.state.items.some((i) => i.id === item.id)) this.patchItem(item.id, patch);
          else this.push({ kind: "tool", id: item.id, ...patch });
        } else if ((item.type === "web_search" || item.type === "mcp_tool_call") && !this.state.items.some((i) => i.id === item.id)) {
          this.push({
            kind: "tool",
            id: item.id,
            title: item.type === "web_search" ? "웹 검색" : "도구 사용",
            detail: item.query ?? item.tool,
            status: done ? "done" : "running",
          });
        } else if ((item.type === "web_search" || item.type === "mcp_tool_call") && done) {
          this.patchItem(item.id, { status: "done" });
        } else if (item.type === "todo_list") {
          const list: any[] = item.items ?? [];
          const firstOpen = list.findIndex((t) => !t.completed);
          this.set({
            plan: list.map((t, i) => ({ text: t.text ?? "", status: t.completed ? "done" : i === firstOpen ? "active" : "todo" })),
          });
        } else if (item.type === "error" && done) {
          this.push({ kind: "notice", id: item.id, tone: "error", text: item.message ?? "오류가 났어요." });
        }
        return;
      }
      case "turn.completed":
        this.set({ tokens: addUsage(this.state.tokens, ev.usage) });
        this.endTurn();
        return;
      case "turn.failed":
        this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: ev.error?.message ?? "작업이 실패했어요." });
        this.endTurn();
        return;
      case "error":
        this.push({ kind: "notice", id: this.nextId("n"), tone: "error", text: ev.message ?? "오류가 났어요." });
        return;
    }
  }
}
