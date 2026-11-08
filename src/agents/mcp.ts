// MCP servers registered once in Pado and handed to every agent it starts: ACP agents get them in
// session/new, Claude Code through --mcp-config, Codex through -c mcp_servers.* overrides. The
// agents' own MCP settings stay as they are; these are added on top. The list is kept, and handed
// out, by Pado's own process (src-tauri/src/registry.rs, agent.rs); this is the page's view of it.
import { registry, type McpServer, type Registered } from "../lib/ipc";

export type { McpServer };

const listeners = new Set<() => void>();
let cache: McpServer[] = [];

function take(r: Registered | null) {
  if (!r) return;
  cache = r.mcp;
  listeners.forEach((l) => l());
}

/** Reads the list again (once at startup, and after the agents page registers commands). */
export const refreshMcp = () => registry.get().then(take, () => {});
void refreshMcp();

export const listMcp = () => cache;

export function onMcpChange(cb: () => void) {
  listeners.add(cb);
  return () => void listeners.delete(cb);
}

/**
 * Adds a server from a name and a command line ("node server.js --stdio"). Pado shows the command
 * in its own dialog first; false when the user declines there.
 */
export async function addMcp(name: string, commandLine: string, env: Record<string, string> = {}) {
  const r = await registry.add([], [{ name, command: commandLine, env }]);
  take(r);
  return r !== null;
}

export const setMcpEnabled = (id: string, enabled: boolean) => registry.setMcpEnabled(id, enabled).then(take);

export const removeMcp = (id: string) => registry.remove(id).then(take);
