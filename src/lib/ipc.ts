import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Board, Flow } from "../agents/boardLogic";

export interface DirEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

export interface Stat {
  is_dir: boolean;
  size: number;
  mtime: number;
  ctime: number;
}

export const fs = {
  readDir: (path: string) => invoke<DirEntry[]>("read_dir", { path }),
  stat: (path: string) => invoke<Stat>("stat", { path }),
  readFile: async (path: string) => new Uint8Array(await invoke<ArrayBuffer>("read_file", { path })),
  writeFile: (path: string, content: Uint8Array) =>
    invoke<void>("write_file", content, { headers: { path: encodeURIComponent(path) } }),
  removeFile: (path: string) => invoke<void>("remove_file", { path }),
  /** Like `isInside`, but follows symbolic links on disk. */
  inside: (root: string, path: string) => invoke<boolean>("path_inside", { root, path }),
};

export const pty = {
  /** With `space`, the shell opens in that task's folder and closes with the task. */
  spawn: (id: string, opts: { cwd?: string; command?: string; cols: number; rows: number; space?: string }) =>
    invoke<void>("pty_spawn", { id, ...opts }),
  write: (id: string, data: string) => invoke<void>("pty_write", { id, data }),
  resize: (id: string, cols: number, rows: number) =>
    invoke<void>("pty_resize", { id, cols, rows }),
  kill: (id: string) => invoke<void>("pty_kill", { id }),
  onData: (id: string, cb: (data: string) => void): Promise<UnlistenFn> =>
    listen<{ id: string; data: string }>("pty-data", (e) => {
      if (e.payload.id === id) cb(e.payload.data);
    }),
  onExit: (id: string, cb: () => void): Promise<UnlistenFn> =>
    listen<{ id: string }>("pty-exit", (e) => {
      if (e.payload.id === id) cb();
    }),
};

/** Language servers by id ("typescript", "python", ...); how each runs is decided in src-tauri/src/lsp.rs. */
export const lsp = {
  installed: (server: string) => invoke<boolean>("lsp_installed", { server }),
  install: (server: string) => invoke<{ success: boolean; output: string }>("lsp_install", { server }),
  start: (id: string, server: string, cwd: string) => invoke<void>("lsp_start", { id, server, cwd }),
  send: (id: string, message: string) => invoke<void>("lsp_send", { id, message }),
  stop: (id: string) => invoke<void>("lsp_stop", { id }),
  onMessage: (cb: (id: string, message: string) => void): Promise<UnlistenFn> =>
    listen<{ id: string; message: string }>("lsp-message", (e) => cb(e.payload.id, e.payload.message)),
  onExit: (cb: (id: string, stderr: string) => void): Promise<UnlistenFn> =>
    listen<{ id: string; stderr: string }>("lsp-exit", (e) => cb(e.payload.id, e.payload.stderr)),
};

/** Installed VS Code extensions' folder; see src-tauri/src/extensions.rs. */
export const extensions = {
  dir: () => invoke<string>("extensions_dir"),
  remove: (name: string) => invoke<void>("extension_remove", { name }),
};

/** User-level skill folders and removing Pado-installed skills; see src-tauri/src/skills.rs. */
export const skillDirs = {
  roots: () => invoke<string[]>("skill_roots"),
  remove: (name: string) => invoke<void>("skill_remove", { name }),
  /** What a GitHub address means; throws when it isn't one. Shared with the native app (pado-core). */
  parse: (address: string) => invoke<{ repo: string; reference: string | null; path: string }>("skill_parse", { address }),
  /** The skills (folders with a SKILL.md) among a commit's files, given as [path, size]. */
  find: (repo: string, commit: string, files: [string, number][], under: string) =>
    invoke<{ repo: string; commit: string; dir: string; name: string }[]>("skill_find", { repo, commit, files, under }),
  /** The files to fetch for one skill ([path in the repository, path in the skill]); throws when it is too big or a name is unsafe. */
  plan: (found: { repo: string; commit: string; dir: string; name: string }, files: [string, number][]) => invoke<[string, string][]>("skill_plan", { found, files }),
  /** Pado's suggested skills. */
  picks: () => invoke<{ repo: string; dir: string; name: string; title: string; why: string }[]>("skill_picks"),
  /** The skill check, shared with the native app (pado-core). A binary's text is left empty. */
  inspect: (files: [string, string][], license?: string) =>
    invoke<{ level: "ok" | "info" | "warn" | "danger"; text: string }[]>("skill_inspect", { files, license: license ?? null }),
};

export const system = {
  serversDir: () => invoke<string>("servers_dir"),
};

type Output = { success: boolean; output: string };

/**
 * The programs Pado runs for its own features, one command each; see src-tauri/src/tools.rs.
 * There is no way to run an arbitrary program from the page.
 */
export interface ChartView {
  files?: { path: string; lines: number; names: string[]; takes: string[]; users: number }[];
  route?: { path: string; takes: string[]; why: string[] }[];
  total?: number;
  symbols?: number;
  bytes?: number;
  nodes?: ChartNode[];
  edges?: { from: string; to: string; line: number; strategy: string }[];
  unresolved?: number;
  limited?: boolean;
}
export interface ChartNode { id: string; path: string; label: string; line: number; kind: string; signature?: string; degree: number }
export interface ChartQuery { goal: string; path: string; mode: "calls" | "structure" | "route"; direction: "incoming" | "outgoing" | "both"; depth: number }

export const tools = {
  /** Opens an https page in the user's own browser. */
  openLink: (url: string) => invoke<void>("open_link", { url }),
  envDirs: () => invoke<{ home: string; app_data: string; local_app_data: string; program_files: string }>("env_dirs"),
  exists: (name: string) => invoke<boolean>("tool_exists", { name }),
  opencodeAuthList: (installed: boolean) => invoke<Output>("opencode_auth_list", { installed }),
  gitClone: (url: string, parent: string) => invoke<string>("git_clone", { url, parent }),
  /** How much the chart (해도) of a folder holds: Pado's own index, nothing to install. */
  chartStats: (root: string) => invoke<{ files: number; symbols: number }>("chart_stats", { root }),
  chartView: (root: string, query: ChartQuery) => invoke<ChartView>("chart_view", { root, ...query }),
  /** An agent CLI's `--version` output (first line), by agent id; null when not installed. */
  cliVersion: (id: string) => invoke<string | null>("cli_version", { id }),
  /** GitHub's MCP server: installed, and where its token would come from (a saved one, else the GitHub CLI's). */
  githubStatus: () => invoke<{ installed: boolean; saved: boolean; gh: boolean }>("github_status"),
  githubInstall: () => invoke<void>("github_install"),
  /** Saves a token in Credential Manager; "" forgets it. */
  githubSetToken: (token: string) => invoke<void>("github_set_token", { token }),
};

/** Folders the page may write in: picked in the folder dialog, then opened; see src-tauri/src/fs.rs. */
export const workspace = {
  /** Shows the folder dialog; null when cancelled. */
  pick: (title: string) => invoke<string | null>("pick_folder", { title }),
  open: (path: string) => invoke<void>("workspace_open", { path }),
};

/** What a run may choose; the rest of the command line is decided in src-tauri/src/agent.rs. */
export interface StartOptions {
  mode?: string;
  /** The conversation to continue. */
  resume?: string;
  model?: string;
  effort?: string;
  /** Hand the agent the code map's MCP server. */
  codemap?: boolean;
  /** Let the agent drive the task's browser (Playwright MCP). */
  browser?: boolean;
  /** Hand the agent GitHub's MCP server; read-only unless github_write. */
  github?: boolean;
  github_write?: boolean;
  /** Hand the agent the library docs lookup (Context7). */
  docs?: boolean;
  /** Hand the agent Pado's memory store. */
  memory?: boolean;
  /** The session profile whose environment variables the agent gets (read by Pado, not sent from here). */
  profile?: string;
}

export interface ProfileEnv {
  name: string;
  /** Empty for a secret that is already stored; a value typed in replaces it. */
  value: string;
  secret: boolean;
}

export interface SessionProfile {
  /** Empty for a new profile. */
  id: string;
  name: string;
  agent: string;
  mode: "quick" | "plan" | "plan-only";
  place: "folder" | "copy";
  role: string;
  options: Record<string, string>;
  env: ProfileEnv[];
}

/** Session profiles; see src-tauri/src/profiles.rs. Changed variables are confirmed in a native dialog. */
export const profiles = {
  prepare: (id: string) => invoke<{ profile: SessionProfile; mode: string; role: string }>("profiles_prepare", { id }),
  rolePreamble: (name: string, md: string) => invoke<string>("profiles_role_preamble", { name, md }),
  list: () => invoke<SessionProfile[]>("profiles_get"),
  /** Null when the user declined the variables. */
  save: (profile: SessionProfile) => invoke<SessionProfile[] | null>("profiles_save", { profile }),
  remove: (id: string) => invoke<SessionProfile[]>("profiles_remove", { id }),
};

/** Headless agents speaking JSON lines (Claude Code, Codex, or ACP), started by agent id; see src-tauri/src/agent.rs. */
export const agentProc = {
  /** With `space`, the agent runs in that task's folder and is stopped with the task. */
  start: (id: string, agent: string, cwd: string, options: StartOptions = {}, space?: string) =>
    invoke<void>("agent_start", { id, agent, cwd, options, space }),
  send: (id: string, line: string) => invoke<void>("agent_send", { id, line }),
  closeInput: (id: string) => invoke<void>("agent_close_input", { id }),
  kill: (id: string) => invoke<void>("agent_kill", { id }),
  onLine: (cb: (id: string, line: string) => void): Promise<UnlistenFn> =>
    listen<{ id: string; line: string }>("agent-line", (e) => cb(e.payload.id, e.payload.line)),
  onExit: (cb: (id: string, code: number | null, stderr: string) => void): Promise<UnlistenFn> =>
    listen<{ id: string; code: number | null; stderr: string }>("agent-exit", (e) =>
      cb(e.payload.id, e.payload.code, e.payload.stderr),
    ),
};

export interface CustomAgent {
  id: string;
  label: string;
  command: string;
}

export interface McpServer {
  id: string;
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  /** A remote (streamable HTTP) server's address; command and args are then empty. */
  url?: string;
  headers?: Record<string, string>;
  /** Names of env variables (headers, if remote) whose values are in Windows Credential Manager; the values never come here. */
  secrets?: string[];
  enabled: boolean;
}

export interface NewMcp {
  name: string;
  command?: string;
  url?: string;
  env?: Record<string, string>;
  headers?: Record<string, string>;
  /** Which of env (or headers) to keep in Credential Manager. */
  secrets?: string[];
  /** A registered server whose stored secrets carry over for secrets given without a value. */
  secrets_from?: string;
}

export interface Registered {
  custom: CustomAgent[];
  mcp: McpServer[];
}

/**
 * The user's own ACP agents and MCP servers, kept where the page can't write. Adding shows a
 * native dialog with the exact commands; null when the user declines. See src-tauri/src/registry.rs.
 */
export const registry = {
  get: () => invoke<Registered>("registry_get"),
  add: (agents: { label: string; command: string }[], mcp: NewMcp[]) =>
    invoke<Registered | null>("registry_add", { agents, mcp }),
  remove: (id: string) => invoke<Registered>("registry_remove", { id }),
  setMcpEnabled: (id: string, enabled: boolean) => invoke<Registered>("mcp_set_enabled", { id, enabled }),
};

/** Snapshots of a folder in a private git repository, to see what an agent turn changed; see src-tauri/src/checkpoint.rs. */
export const checkpoint = {
  take: (root: string) => invoke<string>("checkpoint_take", { root }),
  diff: (root: string, from: string) =>
    invoke<{ path: string; status: "A" | "M" | "D" }[]>("checkpoint_diff", { root, from }),
  read: (root: string, tree: string, path: string) => invoke<string | null>("checkpoint_read", { root, tree, path }),
  /** Puts the folder back to a snapshot; returns the snapshot taken just before, to undo it. */
  restore: (root: string, tree: string) => invoke<{ undo: string; files: string[] }>("checkpoint_restore", { root, tree }),
};

/**
 * A task's space: its folder (or its own copy) with the agents and terminals started in it, which
 * stop together when it closes. See src-tauri/src/space.rs.
 */
export const space = {
  /** Harmless to call again; it only refreshes where the task works. */
  open: (id: string, cwd: string, copy?: string) => invoke<void>("space_open", { id, cwd, copy }),
  /** Stops the task's processes; with `removeCopy`, deletes its copy too. */
  close: (id: string, root: string, removeCopy: boolean) => invoke<void>("space_close", { id, root, removeCopy }),
};

/**
 * Pado's own browser, one per task space, drawn by Pado over a part of its window (CSS pixels).
 * The task's agents can drive the same browser. See src-tauri/src/browser.rs.
 */
export interface BrowserTab {
  id: string;
  url: string;
  title: string;
  loading: boolean;
}

export interface BrowserTabs {
  tabs: BrowserTab[];
  active: string | null;
  /** The tab the agent last worked in, as far as Pado can tell. */
  agent?: string | null;
}

export const browser = {
  show: (space: string, x: number, y: number, width: number, height: number) => invoke<void>("browser_show", { space, x, y, width, height }),
  hide: (space: string) => invoke<void>("browser_hide", { space }),
  tabs: (space: string) => invoke<BrowserTabs | null>("browser_tabs", { space }),
  newTab: (space: string, url?: string) => invoke<void>("browser_new_tab", { space, url }),
  selectTab: (space: string, tab: string) => invoke<void>("browser_select_tab", { space, tab }),
  closeTab: (space: string, tab: string) => invoke<void>("browser_close_tab", { space, tab }),
  navigate: (space: string, url: string) => invoke<void>("browser_navigate", { space, url }),
  go: (space: string, action: "back" | "forward" | "reload" | "stop" | "devtools") => invoke<void>("browser_go", { space, action }),
  /** Shows a finished download in Explorer (files in the Downloads folder only). */
  reveal: (path: string) => invoke<void>("browser_reveal", { path }),
  onTabs: (cb: (space: string, tabs: BrowserTabs) => void): Promise<UnlistenFn> =>
    listen<BrowserTabs & { space: string }>("browser-tabs", (e) => cb(e.payload.space, e.payload)),
  /** Keys pressed inside a page (Ctrl+L, Ctrl+T, Ctrl+W, F12), which Pado handles. */
  onCommand: (cb: (space: string, command: string) => void): Promise<UnlistenFn> =>
    listen<{ space: string; command: string }>("browser-command", (e) => cb(e.payload.space, e.payload.command)),
  onDownload: (cb: (space: string, path: string, success: boolean) => void): Promise<UnlistenFn> =>
    listen<{ space: string; path: string; success: boolean }>("browser-download", (e) => cb(e.payload.space, e.payload.path, e.payload.success)),
};

/** Lending the personal browser's login on a site to a task (src-tauri/src/login.rs). */
export const login = {
  /** Opens Pado's personal browser at the site of `url`, to sign in there. */
  open: (url: string) => invoke<void>("login_open", { url }),
  lend: (space: string, url: string) => invoke<{ site: string; cookies: number }>("login_lend", { space, url }),
  takeBack: (space: string, site: string) => invoke<void>("login_take_back", { space, site }),
  lent: (space: string) => invoke<string[]>("login_lent", { space }),
};

/** A skill, role or flow in Pado's procedure library (engine 4, src-tauri/src/library.rs). */
export interface Procedure {
  name: string;
  kind: "skill" | "role" | "flow";
  description: string;
  /** Earlier versions kept. */
  versions: number;
  /** Copied into the agents' skill folders. */
  exported: boolean;
  /** An exported copy was edited outside Pado since. */
  changed_outside: boolean;
  files: string[];
}

export const library = {
  list: () => invoke<Procedure[]>("library_list"),
  read: (name: string, version?: number) => invoke<{ skill_md: string; flow_js: string | null }>("library_read", { name, version }),
  versions: (name: string) => invoke<number[]>("library_versions", { name }),
  save: (name: string, skillMd: string, flowJs?: string) => invoke<number>("library_save", { name, skillMd, flowJs }),
  rollback: (name: string, version: number) => invoke<number>("library_rollback", { name, version }),
  /** Rejects with "changed" when a copy was edited in an agent's folder; force overwrites it. */
  exportTo: (name: string, on: boolean, force = false) => invoke<void>("library_export", { name, on, force }),
  remove: (name: string) => invoke<void>("library_delete", { name }),
  /** Writes the chosen procedures as a marketplace pack in Documents\Pado\packs\<pack>; returns the folder. */
  pack: (names: string[], pack: string, description: string) => invoke<string>("library_pack", { names, pack, description }),
  revealPack: (pack: string) => invoke<void>("library_reveal_pack", { pack }),
};

/** One step of a flow run (code mode, src-tauri/src/runner.mjs), or a console line from the flow. */
export type FlowStep =
  | { type: "step"; n: number; what: string; status: "ok" | "failed" | "refused"; ms?: number; error?: string }
  | { type: "log"; text: string };

export interface FlowDone {
  ok: boolean;
  steps: number;
  result?: string | null;
  refused?: boolean;
  failedStep?: number;
  error?: string;
  snapshot?: string;
}

export const flows = {
  /** Runs a saved flow in the task's browser (or, unwatched, a light one); every step goes through the gate. */
  run: (space: string, name: string, input: Record<string, string>, run: string, unwatched = false) =>
    invoke<FlowDone>("flow_run", { space, name, input, run, unwatched }),
  onStep: (cb: (space: string, run: string, step: FlowStep) => void): Promise<UnlistenFn> =>
    listen<{ space: string; run: string; step: FlowStep }>("flow-step", (e) => cb(e.payload.space, e.payload.run, e.payload.step)),
};

/** A note in Pado's memory store (engine 3, src-tauri/src/memory.rs). */
export interface MemoryNote {
  id: string;
  kind: "project" | "site" | "task" | "note";
  /** What it belongs to: a repository, a site's host, a task; empty for a general note. */
  key: string;
  title: string;
  /** "user", or the agent that saved it. */
  source: string;
  updated: number;
  text: string;
}

export const memory = {
  list: () => invoke<MemoryNote[]>("memory_list"),
  /** Saves as the user; a new note when id is "". */
  save: (note: Omit<MemoryNote, "source" | "updated">) => invoke<MemoryNote>("memory_save", { note: { ...note, source: "user", updated: 0 } }),
  remove: (id: string) => invoke<void>("memory_delete", { id }),
};

/** One finding of a check, in the form every check shares (engine 2, src-tauri/src/gate.rs). */
export interface GateFinding {
  level: "ok" | "info" | "warn" | "danger";
  rule: string;
  text: string;
}

export interface GateReport {
  id: string;
  at: number;
  kind: string;
  subject: string;
  place: string;
  space: string | null;
  findings: GateFinding[];
  verdict: "go" | "ask" | "block";
  decision: string | null;
}

/** The verification gate: questions held for the user (a risky browser action, for now). */
export const gate = {
  pending: (space: string) => invoke<GateReport[]>("gate_pending", { space }),
  /** remember: in this task, don't ask again about these rules on this site. */
  answer: (id: string, allow: boolean, remember = false) => invoke<void>("gate_answer", { id, allow, remember }),
  onAsk: (cb: (r: GateReport) => void): Promise<UnlistenFn> => listen<GateReport>("gate-ask", (e) => cb(e.payload)),
  onDone: (cb: (id: string) => void): Promise<UnlistenFn> => listen<string>("gate-done", (e) => cb(e.payload)),
  /** Pado gives the verdict by its policy and logs it. */
  report: (kind: string, subject: string, place: string, space: string | null, findings: GateFinding[]) =>
    invoke<GateReport>("gate_report", { kind, subject, place, space, findings }),
  /** The project's test command: confirmed, turned off, or only suggested. */
  testInfo: (cwd: string) => invoke<{ command: string | null; off: boolean; suggestion: string | null }>("gate_test_info", { cwd }),
  /** A command shows a native confirmation first (false when declined); null turns tests off. */
  setTest: (cwd: string, command: string | null) => invoke<boolean>("gate_test_set", { cwd, command }),
  /** When the gate asks: "info" every browser action, "warn" warnings and up (default), "danger" danger only. */
  policy: () => invoke<{ ask_at: GateFinding["level"]; block_at: GateFinding["level"] | null }>("gate_policy_get"),
  /** Asking less shows a native confirmation first; false when declined. */
  setPolicy: (askAt: GateFinding["level"], blockDanger: boolean) => invoke<boolean>("gate_policy_set", { askAt, blockDanger }),
  /** Another vendor's agent reviews a diff read-only in the task folder; its answer as text. */
  crossReview: (cwd: string, reviewer: "claude" | "codex", diff: string) => invoke<string>("gate_cross_review", { cwd, reviewer, diff }),
  /** A task's browser actions as flow steps (engine 4), oldest first. */
  steps: (space: string) => invoke<Record<string, unknown>[]>("gate_steps", { space }),
  clearSteps: (space: string) => invoke<void>("gate_steps_clear", { space }),
  /** Starts a registered MCP server once in an empty folder and lists its tools. */
  mcpProbe: (id: string) =>
    invoke<{ server: string; version: string; seconds: number; tools: { name: string; description: string }[] }>("gate_mcp_probe", { id }),
  runTests: (cwd: string) =>
    invoke<{ command: string; success: boolean; code: number | null; seconds: number; output: string; timed_out: boolean }>("gate_test_run", { cwd }),
};

export interface BlameCommit {
  sha: string;
  author: string;
  /** Seconds since 1970. */
  time: number;
  summary: string;
  agent: string | null;
}

/** Who last changed each line of a file; see src-tauri/src/blame.rs. */
export const blame = {
  /** `lines[i]` indexes `commits` for line i + 1; a `null` commit means not committed yet. */
  get: (path: string, text: string) => invoke<{ commits: (BlameCommit | null)[]; lines: number[] }>("git_blame", { path, text }),
};

/** A separate working copy per task (git worktree); see src-tauri/src/worktree.rs. */
export const worktree = {
  supported: (root: string) => invoke<boolean>("worktree_supported", { root }),
  create: (root: string, name: string) => invoke<{ path: string; cwd: string; base: string }>("worktree_create", { root, name }),
  apply: (root: string, path: string, base: string) =>
    invoke<{ files: string[]; conflicts: string[]; base: string }>("worktree_apply", { root, path, base }),
  remove: (root: string, path: string, cwd?: string) => invoke<void>("worktree_remove", { root, path, cwd }),
  unapplied: (path: string) => invoke<string[]>("worktree_unapplied", { path }),
  leftovers: (root: string, owned: string[]) => invoke<{ path: string; base: string }[]>("worktree_leftovers", { root, owned }),
};

/** The folder's work board and its progress log; see src-tauri/src/board.rs. */
export const boardApi = {
  withoutItems: (board: Board, ids: string[]) => invoke<Board>("board_without_items", { board, ids }),
  load: (root: string) => invoke<{ board: Board; flow: Flow; progress: string[] }>("board_load", { root }),
  /** A flow that checks less shows a native confirmation first; null when declined. */
  setFlow: (root: string, flow: Flow) => invoke<Flow | null>("board_flow_set", { root, flow }),
  save: (root: string, board: Board) => invoke<void>("board_save", { root, board }),
  /** Adds a line to the log; returns its end. */
  progress: (root: string, line: string) => invoke<string[]>("board_progress", { root, line }),
  commits: (cwd: string) => invoke<string[]>("board_commits", { cwd }),
  /** Commits only these files (relative to `cwd`); the new commit's short id. */
  commit: (cwd: string, files: string[], message: string) => invoke<string>("board_commit", { cwd, files, message }),
  /** The code an item's worker is handed before it starts: what its files define and take from outside. */
  packet: (cwd: string, files: string[], goal: string) => invoke<string>("board_packet", { cwd, files, goal }),
  /** What stands in the way of working on the open items side by side, from the code index. */
  plan: (root: string, board: Board) => invoke<PlanProblem[]>("board_plan", { root, board }),
  /** Declarations an item reshaped that code outside its range takes. `before`: each changed file as it was when the item's work began. */
  breaches: (cwd: string, board: Board, id: string, before: [string, string][]) => invoke<{ text: string; conflict: boolean }[]>("board_breaches", { cwd, board, id, before }),
  /** The changed files no test takes from or names; empty when the folder has no tests at all. */
  untested: (cwd: string, files: string[]) => invoke<string[]>("board_untested", { cwd, files }),
  /** What a session is asked to split a goal into items: the goal, the code map and the rules. */
  planBrief: (root: string, id: string, goal: string) => invoke<string>("board_plan_brief", { root, id, goal }),
  /** The plan in a session's answer; rejects with what is wrong with it. `after` holds numbers from 1. */
  planParse: (text: string) => invoke<{ title: string; goal: string; files: string[]; after: number[]; tests: boolean; output: string }[]>("board_plan_parse", { text }),
};

export interface PlanProblem {
  blocks_start: boolean;
  kind: "overlap" | "order" | "norange" | "big" | "unread";
  /** The ids of the items it is about. */
  items: string[];
  text: string;
  /** For an order problem between items not yet begun: the item that settles it when both wait for it. */
  contract: { title: string; goal: string; files: string[] } | null;
}

/** Saved tasks of a folder, one JSON text each; see src-tauri/src/taskstore.rs. */
export const savedTasks = {
  load: (root: string) => invoke<string[]>("tasks_load", { root }),
  save: (root: string, id: string, data: string) => invoke<void>("tasks_save", { root, id, data }),
  delete: (root: string, id: string) => invoke<void>("tasks_delete", { root, id }),
};

export function baseName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

/** Whether the absolute `path` is `root` or inside it, after resolving "." and "..". Compares
 *  case-insensitively, as Windows and macOS file systems do. Symbolic links are not followed. */
export function isInside(root: string, path: string) {
  if (!/^([a-zA-Z]:[\\/]|\/(?!\/))/.test(path)) return false;
  const norm = (p: string) => {
    const out: string[] = [];
    for (const part of p.replace(/\\/g, "/").split("/")) {
      if (part === "..") out.pop();
      else if (part && part !== ".") out.push(part);
    }
    return out.join("/").toLowerCase();
  };
  const r = norm(root);
  const p = norm(path);
  return p === r || p.startsWith(r + "/");
}
