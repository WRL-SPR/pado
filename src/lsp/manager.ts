// Starts one language client per server per workspace, the first time a file of that
// language is opened. Installs the server first when Pado can do it by itself.
import * as vscode from "vscode";
import { CloseAction, ErrorAction } from "vscode-languageclient/browser";
import { MonacoLanguageClient } from "monaco-languageclient";
import { baseName, lsp, system } from "../lib/ipc";
import { serversForLanguage, SERVERS, type ServerDef } from "./servers";
import { createTransports, onServerExit, releaseTransports } from "./transport";

export type ServerStatus =
  | { state: "installing" }
  | { state: "starting" }
  | { state: "ready" }
  | { state: "missing"; hint: string }
  | { state: "error"; message: string };

type Listener = (statuses: Record<string, ServerStatus>) => void;

const statuses: Record<string, ServerStatus> = {};
const listeners = new Set<Listener>();
const clients = new Map<string, MonacoLanguageClient>();
const pending = new Map<string, Promise<void>>();
let root: string | null = null;
let serversDir: Promise<string> | null = null;

function setStatus(id: string, status: ServerStatus) {
  statuses[id] = status;
  if (import.meta.env.DEV) console.warn("[lsp]", id, JSON.stringify(status));
  listeners.forEach((l) => l({ ...statuses }));
}

export function onStatusChange(listener: Listener) {
  listeners.add(listener);
  listener({ ...statuses });
  return () => listeners.delete(listener);
}

async function start(def: ServerDef, workspace: string) {
  // ESLint and Tailwind only matter in projects that use them.
  if (def.appliesTo && !(await def.appliesTo(workspace).catch(() => false))) return;
  const dir = await (serversDir ??= system.serversDir());
  let launch = await def.resolve(dir);
  if (!launch && def.install) {
    setStatus(def.id, { state: "installing" });
    try {
      await def.install(dir);
    } catch (e) {
      return setStatus(def.id, { state: "error", message: `설치 실패: ${e}` });
    }
    launch = await def.resolve(dir);
  }
  if (!launch) {
    return setStatus(def.id, { state: "missing", hint: def.manualInstall ?? "설치되어 있지 않습니다." });
  }

  // The folder may change while a server installs or starts; a server for the old one is dropped.
  if (root !== workspace) return;
  setStatus(def.id, { state: "starting" });
  const id = `${def.id}:${workspace}`;
  const transports = createTransports(id);
  try {
    await lsp.start(id, launch.command, launch.args, workspace);
  } catch (e) {
    releaseTransports(id);
    return setStatus(def.id, { state: "error", message: String(e) });
  }

  const client = new MonacoLanguageClient({
    id: def.id,
    name: `${def.name} 언어 서버`,
    clientOptions: {
      documentSelector: def.languages.map((language) => ({ scheme: "file", language })),
      workspaceFolder: { index: 0, name: baseName(workspace), uri: vscode.Uri.file(workspace) },
      initializationOptions: launch.initializationOptions,
      middleware: def.settings
        ? {
            workspace: {
              configuration: (params) => params.items.map((item) => def.settings!(item.section, workspace) ?? null),
            },
          }
        : undefined,
      errorHandler: {
        error: () => ({ action: ErrorAction.Continue }),
        closed: () => ({ action: CloseAction.DoNotRestart }),
      },
    },
    messageTransports: transports,
  });
  onServerExit(id, (stderr) => {
    if (clients.get(def.id) !== client) return;
    clients.delete(def.id);
    setStatus(def.id, { state: "error", message: `언어 서버가 종료되었습니다.\n${stderr.slice(-1000)}` });
  });
  clients.set(def.id, client);
  for (const [method, answer] of Object.entries(def.requests ?? {})) client.onRequest(method, answer);
  try {
    await client.start();
    if (root !== workspace) {
      if (clients.get(def.id) === client) clients.delete(def.id);
      await client.dispose().catch(() => {});
      await lsp.stop(id).catch(() => {});
      releaseTransports(id);
      return;
    }
    setStatus(def.id, { state: "ready" });
  } catch (e) {
    clients.delete(def.id);
    setStatus(def.id, { state: "error", message: String(e) });
  }
}

/** Makes sure the servers for this language are running for the current workspace. */
export function ensureLanguage(languageId: string) {
  for (const def of serversForLanguage(languageId)) {
    // Pending starts are per folder, so one still running for the previous folder doesn't block this one.
    const key = `${def.id}:${root}`;
    if (!root || clients.has(def.id) || pending.has(key) || checked.has(def.id)) continue;
    const workspace = root;
    const p = start(def, workspace).finally(() => {
      pending.delete(key);
      // A tool the project doesn't use is not looked for again in this folder.
      if (root === workspace && !clients.has(def.id) && !statuses[def.id]) checked.add(def.id);
    });
    pending.set(key, p);
  }
}

/** Servers found not to apply to the current folder. */
const checked = new Set<string>();

/** Switches workspace: stops every running server; they restart lazily for the new folder. */
export async function setWorkspace(folder: string) {
  root = folder;
  checked.clear();
  const running = [...clients.entries()];
  clients.clear();
  for (const key of Object.keys(statuses)) delete statuses[key];
  listeners.forEach((l) => l({}));
  await Promise.all(
    running.map(async ([defId, client]) => {
      await client.dispose().catch(() => {});
      const id = `${defId}:${client.clientOptions.workspaceFolder?.uri.fsPath}`;
      await lsp.stop(id).catch(() => {});
      releaseTransports(id);
    }),
  );
}

export function retry(defId: string) {
  const def = SERVERS.find((s) => s.id === defId);
  if (def) {
    clients.delete(defId);
    delete statuses[defId];
    ensureLanguage(def.languages[0]);
  }
}
