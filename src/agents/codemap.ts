// 해도, the chart: Pado's own index of the open folder (crates/pado-index), which every agent gets
// as an MCP server while this is on, so it can ask for a route, a definition or the places a name
// is used instead of grepping. Nothing is installed or downloaded and nothing is kept on disk;
// the server is Pado itself started with --mcp-chart (src-tauri/src/plan.rs).
import { tools } from "../lib/ipc";
import { setSetting, setting } from "../editor/settings";

export type CodemapState =
  | { state: "off" }
  | { state: "indexing" }
  | { state: "ready"; files: number; symbols: number }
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

let running: Promise<void> | null = null;
let again: string | null = null;

/**
 * Reads how much the chart of a folder holds, for the status bar. The agents' servers read the
 * folder themselves; this only tells the user the chart is there. Calls during a run are folded
 * into one more run after it.
 */
export function indexFolder(root: string): Promise<void> {
  if (!codemapEnabled()) return Promise.resolve();
  if (running) {
    again = root;
    return running;
  }
  running = (async () => {
    try {
      if (state.state !== "ready") set({ state: "indexing" });
      const r = await tools.chartStats(root);
      set({ state: "ready", files: r.files, symbols: r.symbols });
    } catch (e) {
      const message = String((e as Error)?.message ?? e);
      console.warn("[chart]", message);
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

/** Counts again a little after agents stop changing files. */
export function scheduleReindex(root: string) {
  if (!codemapEnabled() || state.state === "off") return;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void indexFolder(root), 4000);
}

/** Turns the chart on (for `root`, when a folder is open) or off. */
export async function setCodemapEnabled(on: boolean, root: string | null) {
  await setSetting("pado.codemap.enabled", on);
  if (!on) {
    set({ state: "off" });
    return;
  }
  if (root) await indexFolder(root);
  else set({ state: "ready", files: 0, symbols: 0 });
}
