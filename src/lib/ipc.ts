import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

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
  spawn: (id: string, opts: { cwd?: string; command?: string; cols: number; rows: number }) =>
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

export const lsp = {
  start: (id: string, command: string, args: string[], cwd?: string) =>
    invoke<void>("lsp_start", { id, command, args, cwd }),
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
};

export const system = {
  serversDir: () => invoke<string>("servers_dir"),
};

type Output = { success: boolean; output: string };

/**
 * The programs Pado runs for its own features, one command each; see src-tauri/src/tools.rs.
 * There is no way to run an arbitrary program from the page.
 */
export const tools = {
  envDirs: () => invoke<{ home: string; app_data: string; local_app_data: string; program_files: string }>("env_dirs"),
  exists: (name: string) => invoke<boolean>("tool_exists", { name }),
  opencodeAuthList: (installed: boolean) => invoke<Output>("opencode_auth_list", { installed }),
  gitClone: (url: string, parent: string) => invoke<string>("git_clone", { url, parent }),
  npmInstallServers: (dir: string, packages: string[]) => invoke<Output>("npm_install_servers", { dir, packages }),
  installCsharpLs: () => invoke<Output>("install_csharp_ls"),
  codemapInfo: () => invoke<{ exe: string; cache: string; installed: boolean }>("codemap_paths_info"),
  codemapInstall: () => invoke<void>("codemap_install"),
  codemapIndex: (root: string) => invoke<Output>("codemap_index", { root }),
};

/** Folders the page may write in: picked in the folder dialog, then opened; see src-tauri/src/fs.rs. */
export const workspace = {
  /** Shows the folder dialog; null when cancelled. */
  pick: (title: string) => invoke<string | null>("pick_folder", { title }),
  open: (path: string) => invoke<void>("workspace_open", { path }),
};

/** Headless agents speaking JSON lines (Claude Code, Codex, or any ACP command); see src-tauri/src/agent.rs. */
export const agentProc = {
  start: (id: string, kind: "claude" | "codex" | "acp", args: string[], cwd: string, program?: string, env?: Record<string, string>) =>
    invoke<void>("agent_start", { id, kind, args, cwd, program, env }),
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

/** Snapshots of a folder in a private git repository, to see what an agent turn changed; see src-tauri/src/checkpoint.rs. */
export const checkpoint = {
  take: (root: string) => invoke<string>("checkpoint_take", { root }),
  diff: (root: string, from: string) =>
    invoke<{ path: string; status: "A" | "M" | "D" }[]>("checkpoint_diff", { root, from }),
  read: (root: string, tree: string, path: string) => invoke<string | null>("checkpoint_read", { root, tree, path }),
  /** Puts the folder back to a snapshot; returns the snapshot taken just before, to undo it. */
  restore: (root: string, tree: string) => invoke<{ undo: string; files: string[] }>("checkpoint_restore", { root, tree }),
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
