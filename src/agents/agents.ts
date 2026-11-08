// The agents Pado knows about and whether each can run on this machine. Claude Code and Codex run
// through their own CLIs; everything else speaks ACP: Antigravity CLI, OpenCode (its free default
// model, the user's Copilot plan, or local models from Ollama / LM Studio), and any command the
// user adds. Gemini CLI is left out: Google moved its subscriptions to Antigravity.
import { fs, system } from "../lib/ipc";
import { AcpSession, type AcpSpec } from "./acp";
import { AgentSession, type AgentKind } from "./session";

export interface AgentInfo {
  id: string;
  label: string;
  /** Account or runtime it uses, shown under the name. */
  via: string;
  group: "cloud" | "local" | "custom";
  kind: AgentKind;
  /** How an ACP agent is started. */
  acp?: AcpSpec;
  status: "ready" | "missing" | "login" | "off" | "checking";
  note?: string;
  /** What Pado runs, shown in the connection sheet. */
  command: string;
  /** Command to run in a terminal to sign in, when the agent needs one. */
  login?: string;
  /** Official install command to run in a terminal, when it isn't installed. */
  install?: string;
  /** Models found on a local server (Ollama, LM Studio). */
  models?: string[];
  model?: string;
  /** Size and parameter count of each local model, where the server says. */
  modelNotes?: Record<string, string>;
}

export interface CustomAgent {
  id: string;
  label: string;
  command: string;
}

interface AgentSettings {
  custom: CustomAgent[];
  /** Chosen model per local server. */
  models: Record<string, string>;
}

const SETTINGS_KEY = "pado.agents";

export function loadSettings(): AgentSettings {
  try {
    const s = JSON.parse(localStorage.getItem(SETTINGS_KEY) ?? "{}");
    return { custom: Array.isArray(s.custom) ? s.custom : [], models: s.models ?? {} };
  } catch {
    return { custom: [], models: {} };
  }
}

export function saveSettings(s: AgentSettings) {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
  } catch {
    // Settings just won't persist.
  }
}

/** Splits a command line into program and arguments, honoring double quotes. */
export function splitCommand(line: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line))) out.push(m[1] ?? m[2]);
  return out;
}

function acpSpec(id: string, label: string, line: string, env?: Record<string, string>): AcpSpec {
  const [program, ...args] = splitCommand(line);
  return { id, label, program: program ?? "", args, env };
}

async function onPath(cmd: string) {
  const r = await system.run("where", [cmd]).catch(() => null);
  return !!r?.success;
}

/**
 * Whether OpenCode holds a GitHub Copilot sign-in. Asks OpenCode itself, which lists providers by
 * name only; the token file is never read here.
 */
async function copilotSignedIn(opencodeInstalled: boolean) {
  const [program, args] = opencodeInstalled ? ["opencode", ["auth", "list"]] : ["cmd", ["/C", "npx", "-y", "opencode-ai", "auth", "list"]];
  const r = await system.run(program as string, args as string[]).catch(() => null);
  return !!r?.output && /github copilot/i.test(r.output);
}

/**
 * OpenCode (1.19) keeps a Copilot sign-in but leaves the provider out until the config names its
 * models, so the agent offers none. Names them from OpenCode's own model catalog (no credentials).
 */
async function copilotEnv(): Promise<Record<string, string>> {
  // GPT-4.1 works on every plan through OpenCode; Free and Student plans get little else, and some
  // newer models refuse OpenCode as the caller.
  const ids = new Set([COPILOT_BASE]);
  const r = await system.run("cmd", ["/C", "echo %USERPROFILE%"]).catch(() => null);
  const home = (r?.output ?? "").trim();
  try {
    const catalog = JSON.parse(new TextDecoder().decode(await fs.readFile(`${home}\\.cache\\opencode\\models.json`)));
    for (const id of Object.keys(catalog["github-copilot"]?.models ?? {})) ids.add(id);
  } catch {
    // No catalog yet; the base model alone.
  }
  const models = Object.fromEntries([...ids].map((id) => [id, {}]));
  return { OPENCODE_CONFIG_CONTENT: JSON.stringify({ provider: { "github-copilot": { models } } }) };
}

const COPILOT_BASE = "gpt-4.1";

/**
 * The official installers, run in Pado's terminal (PowerShell). npm packages need Node.js first,
 * which winget installs; Claude Code and Antigravity have their own installers.
 */
const NODE_INSTALL = "winget install -e --id OpenJS.NodeJS.LTS";
const INSTALL = {
  claude: "irm https://claude.ai/install.ps1 | iex",
  codex: "npm install -g @openai/codex",
  antigravity: "irm https://antigravity.google/cli/install.ps1 | iex",
  opencode: "npm install -g opencode-ai",
};

async function localModels(url: string, pick: (json: any) => string[]) {
  try {
    const res = await fetch(url, { signal: AbortSignal.timeout(1500) });
    return res.ok ? pick(await res.json()) : null;
  } catch {
    return null;
  }
}

/** OpenCode reads extra config from this variable; it points OpenCode at a local OpenAI-style server. */
function localModelEnv(provider: string, name: string, baseURL: string, model: string) {
  return {
    OPENCODE_CONFIG_CONTENT: JSON.stringify({
      provider: { [provider]: { npm: "@ai-sdk/openai-compatible", name, options: { baseURL }, models: { [model]: { name: model } } } },
      model: `${provider}/${model}`,
    }),
  };
}

/** Checks what is installed or running, and builds how to start each agent. */
export async function detectAgents(): Promise<AgentInfo[]> {
  const settings = loadSettings();
  const ollamaNotes: Record<string, string> = {};
  const [claude, codex, opencode, npx, ollama, lms, agy] = await Promise.all([
    onPath("claude"),
    onPath("codex"),
    onPath("opencode"),
    onPath("npx"),
    localModels("http://localhost:11434/api/tags", (j) =>
      (j.models ?? []).map((m: any) => {
        const gb = m.size ? `${(m.size / 1e9).toFixed(1)}GB` : "";
        ollamaNotes[m.name] = [m.details?.parameter_size, gb].filter(Boolean).join(" · ");
        return m.name;
      }),
    ),
    localModels("http://localhost:1234/v1/models", (j) => (j.data ?? []).map((m: any) => m.id)),
    onPath("agy"),
  ]);
  const copilot = opencode || npx ? await copilotSignedIn(opencode) : false;
  const copilotModels = copilot ? await copilotEnv() : undefined;
  // Installed tools run directly; otherwise npx fetches them on first use.
  const opencodeCmd = opencode ? "opencode acp" : "npx -y opencode-ai acp";
  const viaNpx = (installed: boolean) => (installed ? undefined : npx ? "처음 실행 때 내려받아요" : undefined);
  const needNode = !npx ? "Node.js가 필요해요" : undefined;
  // An npm package needs Node.js first; once that is in, its own install.
  const viaNpm = (cmd: string) => (npx ? cmd : NODE_INSTALL);

  const local = (id: string, label: string, provider: string, url: string, models: string[] | null): AgentInfo => {
    const model = models?.includes(settings.models[id]) ? settings.models[id] : models?.[0];
    const base: AgentInfo = {
      id,
      label,
      via: `내 컴퓨터 · ${url.replace(/^https?:\/\//, "").replace(/\/v1$/, "")} · OpenCode로 실행`,
      group: "local",
      kind: "acp",
      command: opencodeCmd,
      status: "off",
      models: models ?? [],
      modelNotes: id === "ollama" ? ollamaNotes : undefined,
    };
    if (!models) return { ...base, note: `${label}가 실행 중이 아니에요` };
    if (!models.length) return { ...base, note: "받아 둔 모델이 없어요" };
    return {
      ...base,
      status: npx || opencode ? "ready" : "missing",
      model,
      note: `${model}${models.length > 1 ? ` 외 ${models.length - 1}개` : ""}`,
      acp: acpSpec(id, label, opencodeCmd, localModelEnv(provider, label, url, model!)),
    };
  };

  const agents: AgentInfo[] = [
    {
      id: "claude",
      label: "Claude Code",
      via: "Claude 구독",
      group: "cloud",
      kind: "claude",
      command: "claude -p --output-format stream-json",
      status: claude ? "ready" : "missing",
      note: claude ? undefined : "설치하면 바로 쓸 수 있어요",
      login: "claude",
      install: INSTALL.claude,
    },
    {
      id: "codex",
      label: "Codex",
      via: "ChatGPT 구독",
      group: "cloud",
      kind: "codex",
      command: "codex exec --json",
      status: codex ? "ready" : "missing",
      note: codex ? undefined : needNode ?? "설치하면 바로 쓸 수 있어요",
      login: "codex login",
      install: viaNpm(INSTALL.codex),
    },
    {
      // Google's subscription agent (Gemini CLI's successor); its ACP server is `agy acp`.
      id: "antigravity",
      label: "Antigravity",
      via: "Google 계정 (AI Pro/Ultra·무료) · ACP",
      group: "cloud",
      kind: "acp",
      command: "agy acp",
      status: agy ? "ready" : "missing",
      note: agy
        ? "처음엔 agy로 Google 로그인이 필요해요"
        : "설치하면 Google 계정으로 쓸 수 있어요",
      login: "agy acp --login",
      install: INSTALL.antigravity,
      acp: acpSpec("antigravity", "Antigravity", "agy acp"),
    },
    {
      // OpenCode with the user's Copilot plan; GitHub officially supports this for Pro, Pro+, Business, Enterprise.
      id: "copilot",
      label: "GitHub Copilot",
      via: "Copilot 구독 (Pro 이상) · OpenCode로 실행",
      group: "cloud",
      kind: "acp",
      command: opencodeCmd,
      status: !(opencode || npx) ? "missing" : copilot ? "ready" : "login",
      note: needNode ?? (copilot ? viaNpx(opencode) : "GitHub로 로그인해야 해요 (Copilot Pro·Pro+·Business·Enterprise)"),
      login: opencode ? "opencode auth login -p github-copilot" : "npx -y opencode-ai auth login -p github-copilot",
      install: viaNpm(INSTALL.opencode),
      acp: { ...acpSpec("copilot", "GitHub Copilot", opencodeCmd, copilotModels), modelPrefix: "github-copilot/",
        defaultModel: `github-copilot/${COPILOT_BASE}` },
    },
    {
      id: "opencode",
      label: "OpenCode",
      via: "무료 기본 모델 또는 내 API 키 · ACP",
      group: "cloud",
      kind: "acp",
      command: opencodeCmd,
      status: opencode || npx ? "ready" : "missing",
      note: needNode ?? viaNpx(opencode),
      login: opencode ? "opencode auth login" : "npx -y opencode-ai auth login",
      install: viaNpm(INSTALL.opencode),
      acp: acpSpec("opencode", "OpenCode", opencodeCmd),
    },
    local("ollama", "Ollama", "ollama", "http://localhost:11434/v1", ollama),
    local("lmstudio", "LM Studio", "lmstudio", "http://localhost:1234/v1", lms),
    ...settings.custom.map<AgentInfo>((c) => ({
      id: c.id,
      label: c.label,
      via: "직접 추가한 ACP 에이전트",
      group: "custom",
      kind: "acp",
      command: c.command,
      status: "ready",
      acp: acpSpec(c.id, c.label, c.command),
    })),
  ];
  return agents;
}

/** Starts a session for the agent with Pado's task mode mapped onto the agent's own modes. */
export function createSession(agent: AgentInfo, cwd: string, mode: TaskModeId): AgentSession {
  if (agent.kind === "acp" && agent.acp) return new AcpSession(agent.acp, cwd, `pado:${permissionOf(mode)}`);
  return new AgentSession(agent.kind, cwd, cliMode(agent.kind, mode));
}

export const AGENT_COLORS: Record<string, [string, string]> = {
  claude: ["#3a2a22", "#e8b49a"],
  codex: ["#222a3a", "#9ab0d9"],
  antigravity: ["#2b2433", "#c8b6e8"],
  copilot: ["#24282f", "#c9d1d9"],
  opencode: ["#2a2a2a", "#e0e0e0"],
  ollama: ["#25321f", "#b3d98f"],
  lmstudio: ["#2e2638", "#c3a9e0"],
};

export const TASK_MODES = [
  { id: "quick", label: "빠른 수정", hint: "묻지 않고 파일을 바로 고쳐요. 바뀐 부분은 작업 탭에서 확인하고 되돌릴 수 있어요." },
  { id: "plan", label: "계획 후 구현", hint: "계획을 먼저 세우고, 파일을 바꾸거나 명령을 실행하기 전에 물어봐요." },
  { id: "plan-only", label: "계획만", hint: "아무것도 바꾸지 않고 계획만 세워요." },
  { id: "delegate", label: "맡기기", hint: "따로 만든 복사본에서 끝까지 작업해요. 탭이 열리지 않으니 그동안 다른 일을 하세요. 끝나면 사이드바 '확인 필요'에 올라와요." },
  { id: "compare", label: "비교", hint: "같은 요청을 여러 에이전트에게 각자의 복사본에서 맡기고, 결과를 비교해 하나를 골라요." },
] as const;

export type TaskModeId = (typeof TASK_MODES)[number]["id"];

/** Delegated and compared work runs unattended in its own copy, so it edits without asking. */
function permissionOf(mode: TaskModeId) {
  return mode === "delegate" || mode === "compare" ? "quick" : mode;
}

/** Modes that only make sense in a separate copy of the repository. */
export function needsCopy(mode: TaskModeId) {
  return mode === "delegate" || mode === "compare";
}

/** Maps a task mode onto Claude Code's permission mode or Codex's sandbox. */
export function cliMode(kind: AgentKind, task: TaskModeId) {
  const mode = permissionOf(task);
  if (kind === "claude") return mode === "quick" ? "acceptEdits" : mode === "plan-only" ? "plan" : "default";
  return mode === "plan-only" ? "read-only" : "workspace-write";
}
