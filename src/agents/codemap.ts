// The code map: Codebase Memory MCP (DeusData, MIT) indexes the open folder into a call graph kept
// in Pado's data folder, and every agent gets it as an MCP server, so it can search the graph
// ("who calls this?", "what does this change touch?") instead of grepping. Off until turned on,
// because the program is large; then Pado installs a pinned, checksum-verified release itself.
import { tools } from "../lib/ipc";
import { setSetting, setting } from "../editor/settings";

// The pinned version, its download and checksum live in src-tauri/src/tools.rs.
const VERSION = "0.12.1";

export type CodemapState =
  | { state: "off" }
  | { state: "installing" }
  | { state: "indexing" }
  | { state: "ready"; nodes: number; edges: number }
  | { state: "error"; message: string };

let state: CodemapState = { state: "off" };
const listeners = new Set<() => void>();

function set(next: CodemapState) {
  state = next;
  listeners.forEach((l) => l());
}

export const codemapState = () => state;

export function onCodemapChange(cb: () => void) {
  listeners.add(cb);
  return () => void listeners.delete(cb);
}

export const codemapEnabled = () => setting("pado.codemap.enabled", false);


/** Set once the program is in place; the MCP list reads it synchronously. */
let installed: { exe: string; cache: string } | null = null;

/** The built-in MCP server entry, while the code map is on and installed. */
export function codemapServer() {
  if (!installed || !codemapEnabled()) return null;
  return {
    id: "pado-codemap",
    name: "codemap",
    command: installed.exe,
    args: [] as string[],
    // The agents' server reads the same index Pado builds.
    env: { CBM_CACHE_DIR: installed.cache },
    enabled: true,
  };
}

/** Makes sure the program is there; the first time, downloads and checks the pinned release. */
async function ensure() {
  const p = await tools.codemapInfo();
  if (!p.installed) {
    set({ state: "installing" });
    await tools.codemapInstall();
  }
  installed = { exe: p.exe, cache: p.cache };
  return installed;
}

let running: Promise<void> | null = null;
let again: string | null = null;

/** Indexes (or refreshes) a folder. Calls during a run are folded into one more run after it. */
export function indexFolder(root: string): Promise<void> {
  if (!codemapEnabled()) return Promise.resolve();
  if (running) {
    again = root;
    return running;
  }
  running = (async () => {
    try {
      await ensure();
      set({ state: "indexing" });
      const r = await tools.codemapIndex(root);
      const line = r.output.split(/\r?\n/).find((l) => l.trim().startsWith("{"));
      const result = line ? JSON.parse(line) : null;
      if (!r.success || result?.status !== "indexed") throw new Error(result?.error ?? r.output.trim().slice(-300));
      set({ state: "ready", nodes: result.nodes ?? 0, edges: result.edges ?? 0 });
    } catch (e) {
      const message = String((e as Error)?.message ?? e);
      console.warn("[codemap]", message);
      set({ state: "error", message });
    } finally {
      running = null;
      const next = again;
      again = null;
      if (next) void indexFolder(next);
    }
  })();
  return running;
}

let timer: number | undefined;

/** Refreshes the map a little after agents stop changing files. */
export function scheduleReindex(root: string) {
  if (!codemapEnabled() || state.state === "off") return;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void indexFolder(root), 4000);
}

/** Turns the code map on (installing and indexing `root`) or off. */
export async function setCodemapEnabled(on: boolean, root: string | null) {
  await setSetting("pado.codemap.enabled", on);
  if (!on) {
    set({ state: "off" });
    return;
  }
  if (root) await indexFolder(root);
  else {
    try {
      await ensure();
      set({ state: "ready", nodes: 0, edges: 0 });
    } catch (e) {
      set({ state: "error", message: String((e as Error)?.message ?? e) });
    }
  }
}

export const CODEMAP_INFO = { name: "Codebase Memory MCP", version: VERSION, license: "MIT", url: "https://github.com/DeusData/codebase-memory-mcp" };
