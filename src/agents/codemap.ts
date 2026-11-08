// The code map: Codebase Memory MCP (DeusData, MIT) indexes the open folder into a call graph kept
// in Pado's data folder, and every agent gets it as an MCP server, so it can search the graph
// ("who calls this?", "what does this change touch?") instead of grepping. Off until turned on,
// because the program is large; then Pado installs a pinned, checksum-verified release itself.
import { fs, system } from "../lib/ipc";
import { setSetting, setting } from "../editor/settings";

const VERSION = "0.12.1";
const ZIP_URL = `https://github.com/DeusData/codebase-memory-mcp/releases/download/v${VERSION}/codebase-memory-mcp-windows-amd64.zip`;
const ZIP_SHA256 = "4e4e0f16b45233af5c757a1fcbe3c3b16e9056375b1fbe2ce020b6de75dedcc0";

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

let paths: Promise<{ dir: string; exe: string; cache: string }> | null = null;
const getPaths = () =>
  (paths ??= system.serversDir().then((servers) => {
    const dir = `${servers}\\codebase-memory\\v${VERSION}`;
    return { dir, exe: `${dir}\\codebase-memory-mcp.exe`, cache: servers.replace(/\\servers$/, "\\codemap") };
  }));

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

const exists = (p: string) => fs.stat(p).then(() => true, () => false);

/** Downloads the pinned release, refuses it unless its SHA-256 matches, and unpacks it. */
async function install(dir: string) {
  const script = [
    "$ErrorActionPreference = 'Stop'",
    // Started from PowerShell 7, Windows PowerShell inherits its module path and can't load its own
    // Get-FileHash or Expand-Archive; the machine-wide path is Windows PowerShell's own.
    "$env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')",
    `New-Item -ItemType Directory -Force '${dir}' | Out-Null`,
    `$zip = Join-Path '${dir}' 'cbm.zip'`,
    `Invoke-WebRequest '${ZIP_URL}' -OutFile $zip -UseBasicParsing`,
    `if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower() -ne '${ZIP_SHA256}') { Remove-Item $zip; throw 'checksum mismatch' }`,
    `Expand-Archive $zip -DestinationPath '${dir}' -Force`,
    "Remove-Item $zip",
  ].join("; ");
  const r = await system.run("powershell", ["-NoProfile", "-NonInteractive", "-Command", script]);
  if (!r.success) throw new Error(`설치 실패: ${r.output.trim().slice(-600)}`);
}

/** Makes sure the program is there, installing it the first time. */
async function ensure() {
  const p = await getPaths();
  if (!(await exists(p.exe))) {
    set({ state: "installing" });
    await install(p.dir);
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
      const { exe, cache } = await ensure();
      set({ state: "indexing" });
      const r = await system.run(exe, ["cli", "--quiet", "index_repository", JSON.stringify({ repo_path: root })], root, { CBM_CACHE_DIR: cache });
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
