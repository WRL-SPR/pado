// Agents that speak ACP (Agent Client Protocol: JSON-RPC 2.0, one message per line on stdio).
// Antigravity, OpenCode (local models), the Claude/Codex adapters and any custom command work the
// same way. Pado is the client: it reads and writes files for the agent, which is how every edit
// gets a baseline for review, and it answers the agent's permission requests.
import { agentProc, baseName, fs, isInside } from "../lib/ipc";
import { optionPrefs, rememberOffered, rememberOption } from "./prefs";
import { AgentSession, addUsage, type ModeInfo, type SessionOption, type SessionState, type ToolStatus } from "./session";

export interface AcpSpec {
  /** The agent's id, which is also how it is started (see src-tauri/src/agent.rs) and its avatar. */
  id: string;
  label: string;
  /** The model a local server (Ollama, LM Studio) runs. */
  localModel?: string;
  /** Until a model is chosen, the first offered model whose id starts with this (e.g. "github-copilot/"). */
  modelPrefix?: string;
  /** Tried before the first such model, when offered. */
  defaultModel?: string;
}

type Pending = { resolve: (v: any) => void; reject: (e: Error) => void };
type PermissionOption = { optionId: string; name: string; kind: string };

const decoder = new TextDecoder();
const encoder = new TextEncoder();
const OUTPUT_LIMIT = 6000;
const clip = (s: string) => (s.length > OUTPUT_LIMIT ? "…\n" + s.slice(-OUTPUT_LIMIT) : s);

const KIND_TITLE: Record<string, string> = {
  read: "파일 읽기",
  edit: "파일 수정",
  delete: "파일 삭제",
  move: "파일 이동",
  search: "내용 검색",
  execute: "명령 실행",
  think: "생각",
  fetch: "웹 페이지 읽기",
  switch_mode: "방식 바꾸기",
  other: "도구 사용",
};

function toolStatus(s: string | undefined): ToolStatus | undefined {
  if (s === "pending" || s === "in_progress") return "running";
  if (s === "completed") return "done";
  if (s === "failed") return "error";
  return undefined;
}

/** Text the tool call carries for its output: content blocks joined, diffs summarized. */
function contentText(content: any[] | undefined) {
  if (!Array.isArray(content)) return undefined;
  const parts = content.map((c) => {
    if (c?.type === "content" && c.content?.type === "text") return c.content.text as string;
    if (c?.type === "diff") return `${c.path}\n${c.newText ?? ""}`;
    return "";
  });
  const text = parts.filter(Boolean).join("\n");
  return text ? clip(text) : undefined;
}

/** The file a tool call is about: its location, or the path in its input. */
function pathOf(u: any): string | undefined {
  const loc = u.locations?.[0]?.path;
  if (loc) return loc;
  const input = u.rawInput ?? {};
  for (const key of ["file_path", "path", "filePath", "notebook_path", "absolute_path"]) {
    if (typeof input[key] === "string" && input[key]) return input[key];
  }
  for (const c of u.content ?? []) if (c?.type === "diff" && c.path) return c.path;
  return undefined;
}

type Pair = { before: string; after: string; all?: boolean };

/** The text replacements a tool call makes, from its input (Claude, OpenCode) or its diff hunks. */
function editPairs(u: any): Pair[] {
  const input = u.rawInput ?? {};
  const one = (o: any): Pair | null => {
    const before = o?.old_string ?? o?.oldString;
    const after = o?.new_string ?? o?.newString;
    return typeof before === "string" && typeof after === "string" ? { before, after, all: !!(o.replace_all ?? o.replaceAll) } : null;
  };
  const fromInput = [one(input), ...(Array.isArray(input.edits) ? input.edits.map(one) : [])].filter(Boolean) as Pair[];
  if (fromInput.length) return fromInput;
  return (u.content ?? [])
    .filter((c: any) => c?.type === "diff" && typeof c.oldText === "string" && typeof c.newText === "string")
    .map((c: any) => ({ before: c.oldText, after: c.newText }));
}

/** Undoes the replacements on the edited text, last first; undefined when one can't be found. */
function undoEdits(text: string, pairs: Pair[]): string | undefined {
  if (!pairs.length) return undefined;
  let s = text;
  for (const p of [...pairs].reverse()) {
    if (!p.after) return undefined;
    if (p.all) {
      if (!s.includes(p.after)) return undefined;
      s = s.split(p.after).join(p.before);
      continue;
    }
    const i = s.indexOf(p.after);
    if (i < 0) return undefined;
    s = s.slice(0, i) + p.before + s.slice(i + p.after.length);
  }
  return s;
}

class RpcError extends Error {
  constructor(readonly code: number, message: string) {
    super(message);
  }
}

export { rememberOption, rememberedOptions } from "./prefs";

/** An ACP config option list, minus the mode (Pado shows modes on their own). */
function toOptions(raw: unknown): SessionOption[] | null {
  if (!Array.isArray(raw)) return null;
  return raw
    .filter((o: any) => o?.type === "select" && o.id !== "mode" && o.category !== "mode" && Array.isArray(o.options))
    .map((o: any) => ({
      id: String(o.id),
      label: String(o.name ?? o.id),
      category: o.category,
      value: String(o.currentValue ?? ""),
      choices: o.options.map((c: any) => ({ value: String(c.value), label: String(c.name ?? c.value) })),
    }));
}

/** Finds the agent's mode closest to one of Pado's task modes. */
function pickMode(modes: ModeInfo[], wanted: string) {
  const prefs: Record<string, string[]> = {
    "pado:quick": ["acceptEdits", "accept-edits", "accept_edits", "auto_edit", "autoEdit", "auto-edit", "auto", "build"],
    "pado:plan": ["default", "ask", "build"],
    "pado:plan-only": ["plan", "read-only", "readonly", "ask"],
  };
  const list = prefs[wanted];
  if (!list) return modes.some((m) => m.id === wanted) ? wanted : undefined;
  for (const id of list) {
    const hit = modes.find((m) => m.id.toLowerCase() === id.toLowerCase());
    if (hit) return hit.id;
  }
  return undefined;
}

export class AcpSession extends AgentSession {
  private rpcSeq = 0;
  private pending = new Map<number, Pending>();
  private acpSession: string | null = null;
  private canLoad = false;
  /** Permission item id → the JSON-RPC request id and the agent's options. */
  private asks = new Map<string, { rpcId: number | string; options: PermissionOption[]; toolId?: string }>();
  private streaming: { id: string; kind: "text" } | null = null;
  /** Updates may omit the tool kind; remember it from the first message. */
  private toolKinds = new Map<string, string>();
  /** File (lower-case path) → the tool call whose completion settles its original. */
  private owners = new Map<string, string>();
  private edits = new Map<string, { path: string; pairs: Pair[]; early?: Promise<string | null | undefined> }>();
  private wantedMode: string;
  private replaying = false;

  constructor(readonly spec: AcpSpec, cwd: string, mode?: string) {
    super("acp", cwd, mode);
    this.wantedMode = mode ?? "";
  }

  /** The task asked for a plan only, or the agent is in a read-only mode of its own. An agent
   *  without such a mode keeps the task's wish, so its writes are refused here instead. */
  private planOnly() {
    return this.wantedMode === "pado:plan-only" || ["plan", "read-only", "readonly"].includes((this.state.mode ?? "").toLowerCase());
  }

  /** A restored task asks for the agent's own mode it was last in. */
  override restore(saved: SessionState) {
    super.restore(saved);
    if (saved.mode) this.wantedMode = saved.mode;
  }

  override get agentId() {
    return this.spec.id;
  }

  override get label(): string {
    return this.spec.label;
  }

  private write(msg: object) {
    if (this.proc) return agentProc.send(this.proc, JSON.stringify({ jsonrpc: "2.0", ...msg }));
  }

  private call<T = any>(method: string, params: object): Promise<T> {
    const id = ++this.rpcSeq;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.write({ id, method, params })?.catch((e) => {
        this.pending.delete(id);
        reject(new Error(String(e)));
      });
    });
  }

  private reply(id: number | string, result: unknown) {
    this.write({ id, result });
  }

  private replyError(id: number | string, message: string) {
    this.write({ id, error: { code: -32603, message } });
  }

  private notice(text: string, tone: "info" | "error" = "info") {
    this.push({ kind: "notice", id: this.nextId("n"), tone, text });
  }

  /** Starts the agent process and opens (or reopens) the conversation. */
  private async connect() {
    await this.spawn({ model: this.spec.localModel });
    const init = await this.call("initialize", {
      protocolVersion: 1,
      clientCapabilities: { fs: { readTextFile: true, writeTextFile: true }, terminal: false },
      clientInfo: { name: "pado", title: "Pado", version: "0.1.0" },
    });
    this.canLoad = !!init?.agentCapabilities?.loadSession;
    if (init?.agentInfo?.version) this.set({ model: `${init.agentInfo.name ?? this.spec.label} ${init.agentInfo.version}` });

    let session: any;
    const previous = this.state.sessionId;
    try {
      if (previous && this.canLoad) {
        this.replaying = true;
        try {
          // The MCP servers are filled in by Pado's own process (src-tauri/src/agent.rs).
          session = await this.call("session/load", { sessionId: previous, cwd: this.cwd, mcpServers: [] });
        } finally {
          this.replaying = false;
        }
        session = { ...session, sessionId: previous };
      } else {
        session = await this.call("session/new", { cwd: this.cwd, mcpServers: [] });
        if (previous) this.notice("이 에이전트는 이전 대화를 이어받지 못해서 새 대화로 시작했어요.");
      }
    } catch (e) {
      if (e instanceof RpcError && e.code === -32000) {
        const how = (init?.authMethods ?? []).map((m: any) => m.name).filter(Boolean).join(", ");
        throw new Error(
          `${this.spec.label}에 로그인이 필요해요. 에이전트 연결 화면에서 로그인한 뒤 다시 보내 주세요.` +
            (how ? ` (방법: ${how})` : "") + ` — ${e.message}`,
        );
      }
      throw e;
    }
    this.acpSession = session.sessionId;
    this.set({ sessionId: session.sessionId });
    this.applyModes(session.modes);
    if (session.models?.currentModelId) this.set({ model: session.models.currentModelId });
    // Put back the settings chosen before, before the first message goes out.
    await this.applyOptions(session.configOptions, true);
  }

  /** Shows the agent's settings; on a fresh connection, puts back the ones chosen before. */
  private async applyOptions(raw: unknown, restoreChoices = false) {
    const options = toOptions(raw);
    if (!options) return;
    if (options.length) rememberOffered(this.spec.id, options);
    this.set({ options });
    this.showModel(options);
    if (!restoreChoices) return;
    // A session profile's choices come over the ones remembered for the agent.
    const prefs = { ...optionPrefs(this.spec.id), ...this.state.presets };
    for (const o of options)
      if (prefs[o.id] && prefs[o.id] !== o.value && o.choices.some((c) => c.value === prefs[o.id])) await this.changeOption(o.id, prefs[o.id]);
    // An agent that is one provider inside a bigger tool (Copilot inside OpenCode) starts on its own models.
    const model = options.find((o) => o.category === "model" || o.id === "model");
    const prefix = this.spec.modelPrefix;
    if (prefix && model && !prefs[model.id] && !model.value.startsWith(prefix)) {
      const first =
        model.choices.find((c) => c.value === this.spec.defaultModel) ?? model.choices.find((c) => c.value.startsWith(prefix));
      if (first) await this.changeOption(model.id, first.value);
    }
  }

  /** The task header names the model (and thinking level) the agent says it uses. */
  private showModel(options: SessionOption[]) {
    const name = (cat: string) => {
      const o = options.find((x) => x.category === cat || x.id === cat);
      return o?.choices.find((c) => c.value === o.value)?.label;
    };
    const model = name("model");
    if (model) this.set({ model: [model, name("thought_level")].filter(Boolean).join(" · ") });
  }

  override setOption(id: string, value: string) {
    if (this.busy) return;
    rememberOption(this.spec.id, id, value);
    void this.changeOption(id, value);
  }

  private async changeOption(id: string, value: string) {
    const local = () => {
      const options = (this.state.options ?? []).map((o) => (o.id === id ? { ...o, value } : o));
      this.set({ options });
      this.showModel(options);
    };
    // Before the conversation starts the choice waits, and is applied when it connects.
    if (!this.acpSession) return local();
    this.call("session/set_config_option", { sessionId: this.acpSession, configId: id, value })
      .then((res) => (res?.configOptions ? this.applyOptions(res.configOptions) : local()))
      .catch((e) => this.notice(`설정을 바꾸지 못했어요: ${e.message ?? e}`, "error"));
  }

  private applyModes(modes: any) {
    if (!modes?.availableModes?.length) {
      this.set({ modes: [], mode: "" });
      return;
    }
    const list: ModeInfo[] = modes.availableModes.map((m: any) => ({ id: m.id, label: m.name ?? m.id, hint: m.description ?? "" }));
    this.set({ modes: list, mode: modes.currentModeId });
    const want = pickMode(list, this.wantedMode);
    // Pado refuses writes made through it, but an agent editing files with its own tools can only
    // be held back by a read-only mode of its own.
    if (this.wantedMode === "pado:plan-only" && !want)
      this.notice("이 에이전트에는 읽기 전용 모드가 없어요. Pado를 거치는 쓰기는 막지만, 에이전트가 직접 파일을 고치는 건 막지 못해요.", "error");
    if (want && want !== modes.currentModeId) {
      this.call("session/set_mode", { sessionId: this.acpSession, modeId: want })
        .then(() => this.set({ mode: want }))
        .catch(() => {});
    }
  }

  override async send(text: string) {
    if (!text.trim() || this.busy) return;
    this.streaming = null;
    text = await this.beginTurn(text);
    try {
      if (!this.proc || !this.acpSession) await this.connect();
      this.set({ status: "running" });
      const res = await this.call("session/prompt", { sessionId: this.acpSession, prompt: [{ type: "text", text }] });
      this.set({ tokens: addUsage(this.state.tokens, res?.usage) });
      if (res?.stopReason === "cancelled") this.notice("멈췄어요.");
      else if (res?.stopReason === "refusal") this.notice("에이전트가 이 요청을 거절했어요.", "error");
      else if (res?.stopReason === "max_tokens" || res?.stopReason === "max_turn_requests") this.notice("한도에 닿아 중간에 멈췄어요. 이어서 말하면 계속해요.");
      this.endTurn();
    } catch (e) {
      if (!this.busy && this.state.status !== "starting") return;
      const msg = e instanceof Error ? e.message : `시작하지 못했어요: ${e}`;
      this.notice(
        /ECONNREFUSED|Unable to connect/i.test(msg)
          ? `모델 서버에 연결하지 못했어요. 로컬 AI라면 Ollama나 LM Studio가 켜져 있는지 확인해 주세요. (${msg})`
          : msg,
        "error",
      );
      this.endTurn();
      this.set({ status: "error" });
    }
  }

  override respond(itemId: string, allow: boolean, allowEdits = false) {
    const ask = this.asks.get(itemId);
    if (!ask) return;
    this.asks.delete(itemId);
    const pick = (kinds: string[]) => kinds.map((k) => ask.options.find((o) => o.kind === k)).find(Boolean);
    const option = allow
      ? pick(allowEdits ? ["allow_always", "allow_once"] : ["allow_once", "allow_always"])
      : pick(["reject_once", "reject_always"]);
    this.reply(ask.rpcId, { outcome: option ? { outcome: "selected", optionId: option.optionId } : { outcome: "cancelled" } });
    this.patchItem(itemId, { state: allow ? "allowed" : "denied" });
    if (ask.toolId) this.patchItem(ask.toolId, { status: allow ? "running" : "denied" });
    if (![...this.asks.values()].length) this.set({ status: "running" });
  }

  override stop() {
    if (!this.proc) return;
    const proc = this.proc;
    this.stopping = true;
    // Unanswered permission requests must be answered "cancelled" once the turn is cancelled.
    for (const [itemId, ask] of this.asks) {
      this.reply(ask.rpcId, { outcome: { outcome: "cancelled" } });
      this.patchItem(itemId, { state: "denied" });
    }
    this.asks.clear();
    if (this.acpSession) this.write({ method: "session/cancel", params: { sessionId: this.acpSession } });
    this.stopTimer = window.setTimeout(() => {
      if (this.proc === proc && this.busy) agentProc.kill(proc);
    }, 5000);
  }

  override setMode(mode: string) {
    if (this.busy || mode === this.state.mode) return;
    this.wantedMode = mode;
    if (!this.acpSession) return this.set({ mode });
    this.call("session/set_mode", { sessionId: this.acpSession, modeId: mode })
      .then(() => this.set({ mode }))
      .catch((e) => this.notice(`방식을 바꾸지 못했어요: ${e.message ?? e}`, "error"));
  }

  override reset() {
    this.failPending("대화를 새로 시작했어요.");
    this.asks.clear();
    this.owners.clear();
    this.edits.clear();
    this.acpSession = null;
    super.reset();
  }

  private failPending(why: string) {
    this.pending.forEach((p) => p.reject(new Error(why)));
    this.pending.clear();
  }

  override handleExit(proc: string, code: number | null, stderr: string) {
    if (proc === this.proc) {
      this.acpSession = null;
      this.asks.clear();
      const why = stderr.trim().split(/\r?\n/).slice(-3).join("\n");
      this.failPending(this.stopping ? "멈췄어요." : why || `에이전트가 종료됐어요 (코드 ${code}).`);
    }
    super.handleExit(proc, code, stderr);
  }

  override handleLine(proc: string, line: string) {
    if (proc !== this.proc) return;
    super.handleLine(proc, line);
  }

  protected override onMessage(msg: any) {
    if (msg?.jsonrpc !== "2.0") return;
    if (msg.method && msg.id !== undefined) return void this.onRequest(msg.id, msg.method, msg.params ?? {});
    if (msg.method) return void (msg.method === "session/update" && this.onUpdate(msg.params?.update));
    const p = this.pending.get(msg.id);
    if (!p) return;
    this.pending.delete(msg.id);
    if (msg.error) p.reject(new RpcError(msg.error.code, msg.error.message ?? "오류"));
    else p.resolve(msg.result);
  }

  private async onRequest(id: number | string, method: string, params: any) {
    try {
      // The agent reads and writes only inside the folder it works in (a task's worktree, say),
      // symbolic links included.
      const path = String(params.path ?? "");
      if (method.startsWith("fs/") && !(isInside(this.cwd, path) && (await fs.inside(this.cwd, path))))
        throw new Error(`작업 폴더 밖의 파일은 다룰 수 없어요: ${params.path}`);
      if (method === "fs/write_text_file" && this.planOnly())
        throw new Error("계획만 세우는 방식이라 파일을 바꿀 수 없어요.");
      switch (method) {
        case "fs/read_text_file": {
          let text = decoder.decode(await fs.readFile(params.path));
          if (params.line || params.limit) {
            const lines = text.split("\n");
            const from = Math.max(0, (params.line ?? 1) - 1);
            text = lines.slice(from, params.limit ? from + params.limit : undefined).join("\n");
          }
          return this.reply(id, { content: text });
        }
        case "fs/write_text_file": {
          // Pado does the write, so the original is known exactly.
          const before = await fs
            .readFile(params.path)
            .then((b) => decoder.decode(b))
            .catch((e) => (String(e).includes("ENOENT") ? null : undefined));
          this.trackChange(params.path, false, before);
          this.setBaseline(params.path, before);
          await fs.writeFile(params.path, encoder.encode(params.content ?? ""));
          return this.reply(id, null);
        }
        case "session/request_permission":
          return this.onPermission(id, params);
        default:
          this.write({ id, error: { code: -32601, message: `지원하지 않는 요청: ${method}` } });
      }
    } catch (e) {
      this.replyError(id, String(e));
    }
  }

  private onPermission(rpcId: number | string, params: any) {
    const call = params.toolCall ?? {};
    const toolId: string | undefined = call.toolCallId;
    const known = toolId ? this.state.items.find((i) => i.id === toolId) : undefined;
    const title = (call.kind && KIND_TITLE[call.kind]) || (known?.kind === "tool" ? known.title : "도구 사용");
    const detail = call.title ?? (known?.kind === "tool" ? known.detail : undefined);
    const options: PermissionOption[] = params.options ?? [];
    const itemId = this.nextId("p");
    this.asks.set(itemId, { rpcId, options, toolId: known ? toolId : undefined });
    this.streaming = null;
    this.push({
      kind: "permission",
      id: itemId,
      title,
      detail,
      state: "pending",
      canAllowEdits: options.some((o) => o.kind === "allow_always"),
    });
    if (known) this.patchItem(toolId!, { status: "waiting" });
    this.set({ status: "waiting" });
  }

  private onUpdate(u: any) {
    if (!u) return;
    // session/load replays the whole conversation, which is already on screen.
    if (this.replaying && !["current_mode_update", "config_option_update", "usage_update", "available_commands_update"].includes(u.sessionUpdate)) return;
    switch (u.sessionUpdate) {
      case "agent_message_chunk": {
        const text = u.content?.type === "text" ? (u.content.text as string) : "";
        if (!text) return;
        const last = this.streaming && this.state.items.find((i) => i.id === this.streaming!.id);
        if (last?.kind === "text") this.patchItem(last.id, { text: last.text + text });
        else {
          const id = this.nextId("a");
          this.push({ kind: "text", id, text });
          this.streaming = { id, kind: "text" };
        }
        return;
      }
      case "tool_call": {
        this.streaming = null;
        if (u.kind) this.toolKinds.set(u.toolCallId, u.kind);
        const raw = pathOf(u);
        const path = raw && this.absolute(raw);
        const item = {
          kind: "tool" as const,
          id: u.toolCallId,
          title: KIND_TITLE[u.kind] ?? "도구 사용",
          detail: u.title || (path && baseName(path)),
          file: path,
          status: toolStatus(u.status) ?? "running",
          output: contentText(u.content),
        };
        if (this.state.items.some((i) => i.id === u.toolCallId)) this.patchItem(u.toolCallId, item);
        else this.push(item);
        this.watchEdit(u, path);
        return;
      }
      case "tool_call_update": {
        if (u.kind) this.toolKinds.set(u.toolCallId, u.kind);
        const patch: Record<string, unknown> = {};
        const status = toolStatus(u.status);
        const current = this.state.items.find((i) => i.id === u.toolCallId);
        if (status && !(current?.kind === "tool" && current.status === "denied")) patch.status = status;
        if (u.title) patch.detail = u.title;
        if (u.kind && KIND_TITLE[u.kind]) patch.title = KIND_TITLE[u.kind];
        const out = contentText(u.content);
        if (out) patch.output = out;
        const raw = pathOf(u);
        const path = raw && this.absolute(raw);
        if (path) patch.file = path;
        if (current) this.patchItem(u.toolCallId, patch);
        this.watchEdit(u, path);
        return;
      }
      case "usage_update": {
        const model = u._meta?.["_claude/model"];
        if (typeof model === "string" && model !== this.state.model) this.set({ model });
        if (Number.isFinite(u.used) && Number.isFinite(u.size) && u.size > 0) this.set({ context: { used: u.used, size: u.size } });
        return;
      }
      case "plan":
        this.set({
          plan: (u.entries ?? []).map((e: any) => ({
            text: e.content ?? "",
            status: e.status === "completed" ? "done" : e.status === "in_progress" ? "active" : "todo",
          })),
        });
        return;
      case "current_mode_update":
        this.set({ mode: u.currentModeId });
        return;
      case "config_option_update":
        this.applyOptions(u.configOptions);
        return;
    }
  }

  /**
   * Agents usually edit files themselves rather than through fs/write_text_file, and some
   * (OpenCode) write before reporting the tool as running, so a read along the way may already
   * see the new text. The first tool to touch a file therefore settles its original when it
   * completes: read the result and undo the tool's own edits (old/new string pairs or diff
   * hunks). Without pairs, an early read that differs from the result is the original.
   */
  private watchEdit(u: any, path: string | undefined) {
    const id: string = u.toolCallId;
    // The final "completed" update often leaves the path out (Claude's adapter does).
    path ??= this.edits.get(id)?.path;
    const kind = u.kind ?? this.toolKinds.get(id);
    if (!path || !["edit", "delete", "move"].includes(kind)) return;
    const key = this.absolute(path).toLowerCase();
    const isNew = !this.state.changes.some((c) => c.path.toLowerCase() === key);
    this.trackChange(path, false);
    if (isNew) this.owners.set(key, id);
    if (this.owners.get(key) !== id) return;

    let edit = this.edits.get(id);
    if (!edit) this.edits.set(id, (edit = { path, pairs: [] }));
    edit.path = path;
    const pairs = editPairs(u);
    if (pairs.length) edit.pairs = pairs;
    const done = u.status === "completed" || u.status === "failed";
    edit.early ??= done ? Promise.resolve(undefined) : this.readBaseline(path);
    if (done) this.settle(id);
  }

  private readBaseline(path: string): Promise<string | null | undefined> {
    return fs
      .readFile(path)
      .then((b) => decoder.decode(b))
      .catch((e) => (String(e).includes("ENOENT") ? null : undefined));
  }

  private async settle(id: string) {
    const edit = this.edits.get(id);
    if (!edit) return;
    this.edits.delete(id);
    const [early, after] = await Promise.all([edit.early, this.readBaseline(edit.path)]);
    let baseline: string | null | undefined = after == null ? undefined : undoEdits(after, edit.pairs);
    if (baseline === undefined) {
      if (early === null) baseline = null;
      else if (early !== undefined && early !== after) baseline = early;
    }
    this.setBaseline(edit.path, baseline);
  }
}
