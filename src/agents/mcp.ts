// MCP servers registered once in Pado and handed to every agent it starts: ACP agents get them in
// session/new, Claude Code through --mcp-config, Codex through -c mcp_servers.* overrides. The
// agents' own MCP settings stay as they are; these are added on top.
import { fs, system } from "../lib/ipc";
import { splitCommand } from "./agents";
import { codemapServer } from "./codemap";

export interface McpServer {
  id: string;
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  enabled: boolean;
}

const KEY = "pado.mcpServers";
const listeners = new Set<() => void>();
let cache: McpServer[] | null = null;

export function listMcp(): McpServer[] {
  if (cache) return cache;
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    cache = Array.isArray(raw) ? raw : [];
  } catch {
    cache = [];
  }
  return cache!;
}

function save(list: McpServer[]) {
  cache = list;
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    // Kept for this run only.
  }
  listeners.forEach((l) => l());
}

export function onMcpChange(cb: () => void) {
  listeners.add(cb);
  return () => void listeners.delete(cb);
}

/** Adds a server from a name and a command line ("node server.js --stdio"). */
export function addMcp(name: string, commandLine: string, env: Record<string, string> = {}) {
  const [command, ...args] = splitCommand(commandLine.trim());
  const server: McpServer = { id: `mcp-${Date.now().toString(36)}`, name: name.trim(), command, args, env, enabled: true };
  save([...listMcp(), server]);
  return server;
}

export function updateMcp(id: string, patch: Partial<McpServer>) {
  save(listMcp().map((s) => (s.id === id ? { ...s, ...patch } : s)));
}

export function removeMcp(id: string) {
  save(listMcp().filter((s) => s.id !== id));
}

/** The user's servers, plus Pado's own code map while it is on. */
const active = (): McpServer[] => {
  const builtin = codemapServer();
  return [...(builtin ? [builtin] : []), ...listMcp().filter((s) => s.enabled && s.command)];
};

/** A name every agent accepts as a key: letters, digits, - and _. */
const keyOf = (s: McpServer) => s.name.replace(/[^A-Za-z0-9_-]+/g, "_").replace(/^_+|_+$/g, "") || s.id;

/** The active servers with keys made unique ("my server" and "my_server" would collide and one replace the other). */
function keyed() {
  const used = new Set<string>();
  return active().map((s) => {
    let key = keyOf(s);
    for (let n = 2; used.has(key); n++) key = `${keyOf(s)}_${n}`;
    used.add(key);
    return { s, key };
  });
}

/** For ACP session/new and session/load. */
export function acpMcpServers() {
  return keyed().map(({ s, key }) => ({
    name: key,
    command: s.command,
    args: s.args,
    env: Object.entries(s.env).map(([name, value]) => ({ name, value })),
  }));
}

/**
 * Claude Code reads extra servers from a file given to --mcp-config. A file rather than inline JSON,
 * because on Windows the CLI is a .cmd shim and JSON on its command line does not survive cmd.exe.
 */
export async function claudeMcpArgs(): Promise<string[]> {
  const servers = keyed();
  if (!servers.length) return [];
  const dir = (await system.serversDir()).replace(/\\servers$/, "\\mcp");
  const path = `${dir}\\claude-mcp.json`;
  const config = { mcpServers: Object.fromEntries(servers.map(({ s, key }) => [key, { command: s.command, args: s.args, env: s.env }])) };
  await fs.writeFile(path, new TextEncoder().encode(JSON.stringify(config, null, 2)));
  return ["--mcp-config", path];
}

/**
 * A TOML string for a Codex -c override. Codex runs through a .cmd shim on Windows, where cmd.exe
 * strips double quotes, so literal (single-quoted) strings are used whenever the value allows it.
 */
const toml = (v: string) => (/['\r\n]/.test(v) ? JSON.stringify(v) : `'${v}'`);

/** Codex takes config overrides as TOML values. */
export function codexMcpArgs(): string[] {
  return keyed().flatMap(({ s, key }) => {
    return [
      "-c", `mcp_servers.${key}.command=${toml(s.command)}`,
      "-c", `mcp_servers.${key}.args=[${s.args.map(toml).join(",")}]`,
      ...Object.entries(s.env).flatMap(([k, v]) => ["-c", `mcp_servers.${key}.env.${k}=${toml(v)}`]),
    ];
  });
}
