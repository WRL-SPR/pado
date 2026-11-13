// The tasks of the open folder. A task is one conversation with one agent; it shows up in the
// sidebar and opens as an editor tab. Tasks are saved per folder, so they come back with it.
import { savedTasks, space, worktree as wt } from "../lib/ipc";
import { AcpSession, type AcpSpec } from "./acp";
import { AgentSession, type AgentKind, type SessionState } from "./session";
import { WorkBoard } from "./board";

/** A task that works in its own copy of the repository instead of the open folder. */
export interface TaskWorktree {
  path: string;
  base: string;
  state: "open" | "applying" | "removed";
  /** How many times its result was brought into the open folder. */
  applied: number;
  /** What the last apply did, or why it failed. */
  result?: { tone: "info" | "error"; text: string };
}

export interface Task {
  id: string;
  title: string;
  session: AgentSession;
  createdAt: number;
  worktree?: TaskWorktree;
  /** Started with "맡기기": it ran without its tab open. */
  delegated?: boolean;
  /** Tasks started together by "비교" share this; one of them gets chosen. */
  compare?: TaskCompare;
}

export interface TaskCompare {
  group: string;
  /** Set on every task of the group once one was chosen: the id of the chosen one. */
  chosen?: string;
}

/** A task as written to disk: enough to rebuild its session and show the conversation again. */
interface SavedTask {
  v: 1;
  id: string;
  title: string;
  createdAt: number;
  worktree?: TaskWorktree;
  delegated?: boolean;
  compare?: TaskCompare;
  agent: { kind: AgentKind; cwd: string; acp?: AcpSpec };
  state: SessionState;
}

function revive(s: SavedTask): Task {
  const { kind, cwd, acp } = s.agent;
  const session = kind === "acp" && acp ? new AcpSession(acp, cwd) : new AgentSession(kind, cwd);
  session.restore(s.state);
  // An apply that was running when the app closed did not finish.
  const worktree = s.worktree && { ...s.worktree, state: s.worktree.state === "applying" ? ("open" as const) : s.worktree.state };
  session.space = spaceOf(s.id, worktree);
  return { id: s.id, title: s.title, createdAt: s.createdAt, worktree, session, delegated: s.delegated, compare: s.compare };
}

/** A task's space: its id, and its copy while it has one. */
const spaceOf = (id: string, w?: { path: string; state?: TaskWorktree["state"] }) => ({
  id,
  copy: w && w.state !== "removed" ? w.path : undefined,
});

export type TaskPhase = "attention" | "running" | "done";

/** Where a task stands, for the sidebar dot and grouping. */
export function phaseOf(state: SessionState): TaskPhase {
  if (state.status === "waiting" || state.changes.some((c) => c.status === "pending")) return "attention";
  if (state.status === "running" || state.status === "starting") return "running";
  return "done";
}

function titleFrom(prompt: string) {
  const line = prompt.trim().split(/\r?\n/)[0].replace(/@\S+/g, "").trim();
  return line.length > 28 ? line.slice(0, 27) + "…" : line || "새 작업";
}

export class TaskStore {
  private tasks: Task[] = [];
  private listeners = new Set<() => void>();
  private unsubs = new Map<string, () => void>();

  /** Worktrees from an earlier run that still hold unapplied changes. */
  leftovers: { path: string; base: string }[] = [];
  leftoverNote: { tone: "info" | "error"; text: string } | null = null;

  private saveTimers = new Map<string, number>();

  /** False until the saved tasks are read back; before that an empty list means "not yet", not "none". */
  loaded = false;

  /** The folder's work board; it lives as long as the tasks do, so it sees turns end with its page closed. */
  readonly board: WorkBoard;

  constructor(readonly root: string) {
    this.board = new WorkBoard(this);
    this.load();
  }

  /** Brings back the folder's saved tasks, then looks for worktrees none of them owns. */
  private async load() {
    const texts = await savedTasks.load(this.root).catch(() => [] as string[]);
    const restored: Task[] = [];
    for (const text of texts) {
      try {
        const saved = JSON.parse(text) as SavedTask;
        if (saved.v === 1 && !this.get(saved.id)) restored.push(revive(saved));
      } catch {
        // A damaged file only loses that one task.
      }
    }
    restored.sort((a, b) => b.createdAt - a.createdAt);
    restored.forEach((t) => this.watch(t));
    this.tasks = [...this.tasks, ...restored];
    this.loaded = true;
    this.emit();
    const owned = this.tasks.flatMap((t) => (t.worktree && t.worktree.state !== "removed" ? [t.worktree.path] : []));
    wt.leftovers(this.root, owned).then((list) => {
      this.leftovers = list;
      if (list.length) this.emit();
    }, () => {});
  }

  /** Saves a task shortly after it changes; a streaming reply changes it many times a second. */
  private scheduleSave(id: string) {
    if (this.saveTimers.has(id)) return;
    this.saveTimers.set(id, window.setTimeout(() => this.save(id), 800));
  }

  private save(id: string) {
    window.clearTimeout(this.saveTimers.get(id));
    this.saveTimers.delete(id);
    const t = this.get(id);
    if (!t) return;
    const s = t.session;
    const saved: SavedTask = {
      v: 1,
      id: t.id,
      title: t.title,
      createdAt: t.createdAt,
      worktree: t.worktree,
      delegated: t.delegated,
      compare: t.compare,
      agent: { kind: s.kind, cwd: s.cwd, acp: s instanceof AcpSession ? s.spec : undefined },
      state: s.saveState(),
    };
    savedTasks.save(this.root, id, JSON.stringify(saved)).catch(() => {});
  }

  /** Writes every pending save now (the folder is closing or the app is quitting). */
  flush() {
    [...this.saveTimers.keys()].forEach((id) => this.save(id));
  }

  /** Re-emits when a task's phase changes (sidebar dot and group) and saves it on every change. */
  private watch(task: Task) {
    const { session } = task;
    let last = phaseOf(session.state);
    this.unsubs.set(
      task.id,
      session.subscribe(() => {
        this.scheduleSave(task.id);
        const now = phaseOf(session.state);
        if (now !== last) {
          last = now;
          this.emit();
        }
      }),
    );
  }

  /** Brings in, or throws away, what earlier runs' worktrees still hold. */
  async settleLeftovers(keep: boolean) {
    let files = 0;
    const conflicts: string[] = [];
    const failed: string[] = [];
    for (const w of this.leftovers) {
      try {
        if (keep) {
          const r = await wt.apply(this.root, w.path, w.base);
          files += r.files.length;
          conflicts.push(...r.conflicts);
        }
        await wt.remove(this.root, w.path);
      } catch (e) {
        failed.push(String(e));
      }
    }
    this.leftovers = [];
    this.leftoverNote = failed.length
      ? { tone: "error", text: `일부를 처리하지 못했어요: ${failed.join(" / ")}` }
      : conflicts.length
        ? { tone: "error", text: `${files}개 파일을 가져왔어요. 충돌 표시가 생긴 파일을 확인해 주세요: ${conflicts.join(", ")}` }
        : { tone: "info", text: keep ? `${files}개 파일을 가져왔어요. 커밋은 하지 않았어요.` : "지난 작업 공간을 지웠어요." };
    this.emit();
  }

  subscribe = (cb: () => void) => {
    this.listeners.add(cb);
    return () => void this.listeners.delete(cb);
  };

  getTasks = () => this.tasks;

  private emit() {
    this.tasks = [...this.tasks];
    this.listeners.forEach((l) => l());
  }

  /** Adds a task for a session made for this folder and sends it the first request. */
  create(
    session: AgentSession,
    prompt: string,
    worktree?: { path: string; base: string },
    extra?: { delegated?: boolean; compare?: TaskCompare; title?: string },
  ): Task {
    const { title, ...rest } = extra ?? {};
    const task: Task = {
      id: crypto.randomUUID(),
      title: title ? titleFrom(title) : titleFrom(prompt),
      session,
      createdAt: Date.now(),
      worktree: worktree && { ...worktree, state: "open", applied: 0 },
      ...rest,
    };
    session.space = spaceOf(task.id, worktree);
    this.watch(task);
    this.tasks = [task, ...this.tasks];
    this.emit();
    session.send(prompt);
    return task;
  }

  get(id: string) {
    return this.tasks.find((t) => t.id === id);
  }

  private patchWorktree(id: string, patch: Partial<TaskWorktree>) {
    this.tasks = this.tasks.map((t) => (t.id === id && t.worktree ? { ...t, worktree: { ...t.worktree, ...patch } } : t));
    this.listeners.forEach((l) => l());
    this.scheduleSave(id);
  }

  /** Copies what the task changed in its worktree into the open folder, uncommitted. */
  async applyWorktree(id: string) {
    const w = this.get(id)?.worktree;
    if (!w || w.state !== "open") return;
    this.patchWorktree(id, { state: "applying", result: undefined });
    try {
      const { files, conflicts, base } = await wt.apply(this.root, w.path, w.base);
      const result = !files.length
        ? { tone: "info" as const, text: "가져올 변경이 없어요." }
        : conflicts.length
          ? { tone: "error" as const, text: `${files.length}개 파일을 가져왔어요. 폴더에서도 바뀐 ${conflicts.length}개 파일에 충돌 표시가 생겼으니 확인해 주세요: ${conflicts.join(", ")}` }
          : { tone: "info" as const, text: `${files.length}개 파일을 원래 폴더에 가져왔어요. 커밋은 하지 않았어요.` };
      this.patchWorktree(id, { state: "open", base, result, applied: w.applied + (files.length ? 1 : 0) });
    } catch (e) {
      this.patchWorktree(id, { state: "open", result: { tone: "error", text: `가져오지 못했어요: ${e}` } });
    }
  }

  /** The tasks started together with this one by "비교", in the order they were started. */
  candidates(id: string): Task[] {
    const group = this.get(id)?.compare?.group;
    if (!group) return [];
    return this.tasks.filter((t) => t.compare?.group === group).sort((a, b) => a.createdAt - b.createdAt);
  }

  /**
   * Picks one result of a comparison: its changes come into the folder, and the other
   * candidates stop and lose their copies. Their conversations stay readable.
   */
  async choose(id: string) {
    const others = this.candidates(id).filter((t) => t.id !== id);
    await this.applyWorktree(id);
    const chosen = this.get(id);
    if (chosen?.worktree?.result?.tone === "error") return;
    const group = chosen!.compare!.group;
    this.tasks = this.tasks.map((t) => (t.compare?.group === group ? { ...t, compare: { group, chosen: id } } : t));
    this.emit();
    this.candidates(id).forEach((t) => this.scheduleSave(t.id));
    // The chosen result is now in the folder, so nothing in it is left to review here.
    chosen!.session.acceptAll();
    for (const t of others) {
      if (t.session.busy) t.session.stop();
      await this.removeWorktree(t.id, true);
    }
  }

  /** Deletes the task's worktree; the conversation stays readable. */
  async removeWorktree(id: string, evenIfBusy = false) {
    const task = this.get(id);
    const w = task?.worktree;
    if (!task || !w || w.state === "removed" || (task.session.busy && !evenIfBusy)) return;
    try {
      // The agent keeps running between turns with its working folder inside the copy, which
      // Windows will not delete while it is in use. Closing the space also ends the task's
      // terminals (and what they started) before the copy goes.
      await task.session.shutdown();
      await task.session.openSpace().catch(() => {});
      await space.close(id, this.root, true);
      task.session.space = spaceOf(id);
      this.patchWorktree(id, { state: "removed" });
      // Nothing is left to review, so the task should stop asking for attention.
      task.session.acceptAll();
    } catch (e) {
      this.patchWorktree(id, { result: { tone: "error", text: `작업 공간을 지우지 못했어요: ${e}` } });
    }
  }

  /** Files deleting this task would lose: changes in its worktree not yet brought into the folder. */
  async unappliedFiles(id: string): Promise<string[]> {
    const w = this.get(id)?.worktree;
    if (!w || w.state === "removed") return [];
    // If the copy cannot be read, say there is something rather than lose it silently.
    return wt.unapplied(w.path).catch(() => ["(확인하지 못함)"]);
  }

  /** Deletes the task for good, with its saved file and its worktree. */
  async remove(id: string) {
    const task = this.get(id);
    if (!task) return;
    this.unsubs.get(id)?.();
    this.unsubs.delete(id);
    window.clearTimeout(this.saveTimers.get(id));
    this.saveTimers.delete(id);
    this.tasks = this.tasks.filter((t) => t.id !== id);
    this.emit();
    await task.session.shutdown();
    task.session.dispose();
    savedTasks.delete(this.root, id).catch(() => {});
    // Its agents, terminals and copy go together. The space is opened first in case nothing ran
    // in it during this run, so Pado still knows which copy to delete.
    await task.session.openSpace().catch(() => {});
    space.close(id, this.root, true).catch(() => {});
  }

  /**
   * Stops the agents and the tasks' terminals when the folder closes. Conversations and copies
   * stay as they are (and saved), so the store still works if React reuses it, as StrictMode does
   * right after mounting; a space opens again when something next starts in it.
   */
  disposeAll() {
    this.flush();
    this.tasks.forEach((t) => void t.session.shutdown().finally(() => space.close(t.id, this.root, false).catch(() => {})));
  }
}
