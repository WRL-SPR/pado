// The open folder's work board (docs/multi-session-plan.md, step 2). The user writes what there is
// to do and hands items to sessions; a session gets one item with a starting bundle, and when its
// turn ends Pado reads the closing line, runs the checks and decides whether the item is done. The
// rules themselves are in boardLogic.ts; this file ties them to the sessions and to disk.
import { boardApi, gate } from "../lib/ipc";
import { DEFAULT_FLOW, brief, clashes, emptyItem, isReady, judge, nextFor, parseReply, relative, tag, wouldCycle, type Board, type BoardItem, type Flow, type Tests } from "./boardLogic";
import type { Item, TurnEnd } from "./session";
import type { Task, TaskStore } from "./tasks";

export interface BoardState {
  board: Board;
  /** The rules items go through; changed only through Pado (setFlow), never with the board. */
  flow: Flow;
  /** The end of the progress log, oldest first. */
  progress: string[];
  loaded: boolean;
  /** The last thing that happened, for the page to show (an item finished, something failed). */
  note: { tone: "info" | "error"; text: string } | null;
}

/** The fields the user fills in for an item. */
export type ItemDraft = Pick<BoardItem, "title" | "goal" | "output" | "tests" | "manual" | "after" | "profile" | "files" | "decision">;

export class WorkBoard {
  private state: BoardState = { board: { v: 1, commit: false, items: [] }, flow: DEFAULT_FLOW, progress: [], loaded: false, note: null };
  private listeners = new Set<() => void>();
  /** Sessions being listened to, by task id. */
  private hooks = new Map<string, () => void>();
  /** Saves run one after another, so an older board never lands on a newer one. */
  private saving: Promise<unknown> = Promise.resolve();

  constructor(private tasks: TaskStore) {
    boardApi.load(tasks.root).then(
      ({ board, progress, flow }) => {
        // Changes made before the file was read (unlikely, but the page can open first) stay on top.
        this.set({ board: { ...board, items: [...board.items, ...this.state.board.items.filter((i) => !board.items.some((b) => b.id === i.id))] }, flow: { ...DEFAULT_FLOW, ...flow }, progress, loaded: true });
        this.rehook();
      },
      (e) => this.set({ loaded: true, note: { tone: "error", text: `작업판을 읽지 못했어요: ${e}` } }),
    );
    // Sessions come back from disk after the board may have; hook them as they appear.
    tasks.subscribe(() => this.rehook());
  }

  subscribe = (cb: () => void) => {
    this.listeners.add(cb);
    return () => void this.listeners.delete(cb);
  };

  getState = () => this.state;

  private set(patch: Partial<BoardState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((l) => l());
  }

  private get root() {
    return this.tasks.root;
  }

  /** The open folder the board belongs to. */
  get folder() {
    return this.tasks.root;
  }

  item(id: string) {
    return this.state.board.items.find((i) => i.id === id);
  }

  /** The item a session is working on, if it has one. */
  jobOf(taskId: string) {
    return this.state.board.items.find((i) => i.session === taskId && (i.status === "doing" || i.status === "review"));
  }

  private save(board: Board) {
    this.set({ board });
    this.saving = this.saving.then(() => boardApi.save(this.root, board)).catch((e) => this.set({ note: { tone: "error", text: `작업판을 저장하지 못했어요: ${e}` } }));
    return this.saving;
  }

  private patch(id: string, patch: Partial<BoardItem>) {
    return this.save({ ...this.state.board, items: this.state.board.items.map((i) => (i.id === id ? { ...i, ...patch, updated: Date.now() } : i)) });
  }

  /** Every change to the board leaves a line in the log. */
  private log(line: string) {
    boardApi.progress(this.root, line).then((progress) => this.set({ progress }), () => {});
  }

  private say(tone: "info" | "error", text: string) {
    this.set({ note: { tone, text } });
  }

  clearNote() {
    if (this.state.note) this.set({ note: null });
  }

  /** Why these fields can't be saved, or null. */
  private problem(id: string, d: ItemDraft): string | null {
    if (!d.title.trim()) return "제목을 적어 주세요.";
    if (wouldCycle(this.state.board, id, d.after)) return "선후 관계가 돌고 돌아요. '먼저 끝나야 하는 일'을 확인해 주세요.";
    return null;
  }

  add(d: ItemDraft): string | null {
    const id = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
    const bad = this.problem(id, d);
    if (bad) return bad;
    void this.save({ ...this.state.board, items: [...this.state.board.items, { ...emptyItem(id), ...clean(d), updated: Date.now() }] });
    this.log(`적음: ${d.title.trim()}`);
    return null;
  }

  edit(id: string, d: ItemDraft): string | null {
    const bad = this.problem(id, d);
    if (bad) return bad;
    void this.patch(id, clean(d));
    this.log(`고침: ${d.title.trim()}`);
    return null;
  }

  remove(id: string) {
    const it = this.item(id);
    if (!it) return;
    this.unhook(it.session, id);
    // Items that waited for it stop waiting, rather than wait forever.
    void this.save({ ...this.state.board, items: this.state.board.items.filter((i) => i.id !== id).map((i) => (i.after.includes(id) ? { ...i, after: i.after.filter((a) => a !== id) } : i)) });
    this.log(`지움: ${it.title}`);
  }

  /** Changes the flow's rules. Pado asks in its own dialog before one that checks less; declined, nothing changes. */
  async setFlow(patch: Partial<Flow>) {
    try {
      const flow = await boardApi.setFlow(this.root, { ...this.state.flow, ...patch });
      if (!flow) return;
      this.set({ flow });
      this.log(`흐름 바꿈: ${Object.entries(patch).map(([k, v]) => `${k}=${v === "" ? "없음" : v}`).join(", ")}`);
    } catch (e) {
      this.say("error", `흐름을 바꾸지 못했어요: ${e}`);
    }
  }

  setCommit(commit: boolean) {
    void this.save({ ...this.state.board, commit });
    this.log(commit ? "설정: 끝난 일마다 커밋해요" : "설정: 커밋하지 않아요");
  }

  /** The user made the decision an item was waiting for. */
  decide(id: string) {
    const it = this.item(id);
    if (!it) return;
    void this.patch(id, { decision: false });
    this.log(`결정함: ${it.title}`);
  }

  /** What stands in the way of giving `id` to a session right now, or null. Overlap can be overridden. */
  blocker(id: string, taskId?: string): { text: string; canForce: boolean } | null {
    const it = this.item(id);
    if (!it) return { text: "없는 일이에요.", canForce: false };
    if (it.decision) return { text: "먼저 정해야 할 것이 있어요. '결정했어요'를 누른 뒤 넘겨 주세요.", canForce: false };
    if (!isReady(it, this.state.board)) return { text: "먼저 끝나야 하는 일이 남아 있어요.", canForce: false };
    const busyWith = taskId && this.jobOf(taskId);
    if (busyWith) return { text: `그 세션은 이미 '${busyWith.title}'을(를) 맡고 있어요. 한 세션에는 한 번에 하나만 넘겨요.`, canForce: false };
    const clash = clashes(it, this.state.board);
    if (clash.length) return { text: `진행 중인 '${clash[0].item.title}'와(과) 건드릴 파일이 겹쳐요: ${clash[0].paths.join(", ")}. 같이 돌리면 서로 덮어쓸 수 있어요.`, canForce: true };
    return null;
  }

  /** The message a session gets for an item: its starting bundle and the item itself. */
  private async briefFor(it: BoardItem, cwd: string) {
    const [commits, info] = await Promise.all([boardApi.commits(cwd).catch(() => []), gate.testInfo(cwd).catch(() => null)]);
    return brief(it, this.state.board, { progress: this.state.progress, commits, testCommand: info?.command ?? null }, this.state.flow);
  }

  /**
   * Hands an item to a session: one that exists (it gets the item after its current turn, if it is
   * in one), or a new one that `start` makes from the message. Returns what went wrong, or null.
   */
  async assign(id: string, to: { task: Task } | { cwd: string; start: (text: string, title: string) => Promise<Task> }, force = false): Promise<string | null> {
    const it = this.item(id);
    const stop = this.blocker(id, "task" in to ? to.task.id : undefined);
    if (!it || (stop && !(force && stop.canForce))) return stop?.text ?? "없는 일이에요.";
    try {
      let task: Task;
      if ("task" in to) {
        task = to.task;
        const text = await this.briefFor(it, task.session.cwd);
        task.session.sendOrQueue(text);
      } else {
        task = await to.start(await this.briefFor(it, to.cwd), it.title);
      }
      await this.patch(id, { status: "doing", session: task.id, reason: "", checked: "", result: "", changed: [], commit: "", bounces: 0, stopped: "", ran: [] });
      this.hook(task);
      this.log(`넘김: ${it.title} → ${task.title}`);
      return null;
    } catch (e) {
      return `넘기지 못했어요: ${e}`;
    }
  }

  private hook(task: Task) {
    if (this.hooks.has(task.id)) return;
    const offTurn = task.session.onTurnEnd((turn) => this.turnEnded(task, turn));
    const offState = task.session.subscribe(() => this.sessionFailed(task));
    this.hooks.set(task.id, () => (offTurn(), offState()));
    this.sessionFailed(task);
  }

  /**
   * A session that couldn't start its turn (its agent is missing, its profile was deleted) never
   * ends one, so its item would stay "진행 중" for good. It is blocked instead, with the reason.
   */
  private sessionFailed(task: Task) {
    const s = task.session.state;
    const it = s.status === "error" ? this.state.board.items.find((i) => i.session === task.id && i.status === "doing") : undefined;
    if (!it) return;
    const why = [...s.items].reverse().find((i): i is Extract<Item, { kind: "notice" }> => i.kind === "notice" && i.tone === "error")?.text ?? "알 수 없는 오류";
    const reason = `세션이 일을 시작하지 못했어요. ${why}`.slice(0, 600);
    void this.patch(it.id, { status: "blocked", reason, stopped: "work" }).then(() => this.unhook(task.id));
    this.log(`막힘: ${it.title} — ${reason}`);
    this.say("error", `'${it.title}'이(가) 막혔어요: ${reason}`);
  }

  /** Stops listening to a session once it has nothing else on the board. */
  private unhook(taskId: string, except?: string) {
    if (!taskId || this.state.board.items.some((i) => i.id !== except && i.session === taskId && i.status === "doing")) return;
    this.hooks.get(taskId)?.();
    this.hooks.delete(taskId);
  }

  private rehook() {
    for (const it of this.state.board.items) {
      const task = it.status === "doing" && it.session ? this.tasks.get(it.session) : undefined;
      if (task) this.hook(task);
    }
  }

  /** A session's turn ended and was checked: read its closing line and decide about its item. */
  private async turnEnded(task: Task, turn: TurnEnd) {
    const it = this.state.board.items.find((i) => i.session === task.id && i.status === "doing");
    if (!it || turn.stopped) return;
    const items = task.session.state.items;
    // The item was handed over while an earlier turn ran; that turn's answer isn't about it.
    const lastUser = items.map((i) => i.kind).lastIndexOf("user");
    if (!items.some((i) => i.kind === "user" && i.text.includes(tag(it.id)))) return;
    const answer = items.slice(lastUser + 1).filter((i): i is Extract<Item, { kind: "text" }> => i.kind === "text").map((i) => i.text).join("\n");
    const reply = parseReply(answer);
    const changed = [...new Set([...it.changed, ...turn.files.map((f) => relative(task.session.cwd, f))])].slice(0, 500);
    if (!reply) {
      if (changed.length !== it.changed.length) await this.patch(it.id, { changed });
      return;
    }
    const check = items.find((i): i is Extract<Item, { kind: "check" }> => i.kind === "check" && i.id === turn.check);
    const tests = reply.kind === "done" && it.tests ? await this.testsOf(task, check) : ({ state: "none" } as Tests);
    const flow = this.state.flow;
    // What really ran this turn: the tests when they passed, the check's signals when files changed.
    const ran: BoardItem["ran"] = [...(tests.state === "pass" ? (["tests"] as const) : []), ...(check ? (["danger"] as const) : [])];
    const danger = (check?.findings ?? []).filter((f) => f.level === "danger" && f.rule !== "tests" && !f.rule.startsWith("review-")).map((f) => f.text);
    let v = judge(it, reply, tests, danger, flow);
    // The cross review costs another agent's tokens, so it runs only on work that got past the tests.
    const reviewer = flow.cross_review;
    if (reviewer && check && (v.kind === "done" || (v.kind === "review" && v.at !== "tests")) && task.session.reviewers(check.id).includes(reviewer)) {
      await task.session.crossReview(check.id, reviewer);
      const after = task.session.state.items.find((i): i is Extract<Item, { kind: "check" }> => i.kind === "check" && i.id === check.id);
      const insisted = after?.review?.state === "error"
        ? [`검토를 하지 못했어요 (${after.review.message ?? "알 수 없는 오류"})`]
        : (after?.findings ?? []).filter((f) => f.rule === `review-${reviewer}` && f.level === "danger").map((f) => f.text);
      v = judge(it, reply, tests, danger, flow, insisted);
      if (after?.review?.state === "done") ran.push("review");
    }
    switch (v.kind) {
      case "keep":
        return;
      case "blocked":
        await this.patch(it.id, { status: "blocked", reason: v.reason, changed, stopped: v.at });
        this.log(`막힘: ${it.title} — ${v.reason}`);
        this.say("error", `'${it.title}'이(가) 막혔어요: ${v.reason}`);
        this.unhook(task.id);
        return;
      case "bounce":
        await this.patch(it.id, { bounces: it.bounces + 1, checked: v.checked, changed, stopped: v.at });
        this.log(`돌려보냄(${it.bounces + 1}/${flow.bounce_limit}): ${it.title} — ${v.checked}`);
        task.session.sendOrQueue(v.text);
        return;
      case "review":
        await this.patch(it.id, { status: "review", result: v.result, reason: v.reason, checked: v.checked, changed, stopped: v.at, ran });
        this.log(`확인 필요: ${it.title} — ${v.reason}`);
        this.say("info", `'${it.title}'을(를) 확인해 주세요. ${v.reason}`);
        return;
      case "done":
        await this.close({ ...it, changed, ran }, task, v.result, v.checked);
        await this.handNext(task);
    }
  }

  /** The turn's test result from its check; a turn that changed no files has none, so the tests run now. */
  private async testsOf(task: Task, check?: Extract<Item, { kind: "check" }>): Promise<Tests> {
    const t = check?.test;
    if (t?.state === "done") {
      return t.timedOut ? { state: "timeout", command: t.command } : t.success ? { state: "pass", command: t.command, seconds: t.seconds } : { state: "fail", command: t.command, output: t.output };
    }
    if (t?.state === "error") return { state: "error", message: t.message };
    if (t) return { state: "none" };
    const info = await gate.testInfo(task.session.cwd).catch(() => null);
    if (!info?.command) return { state: "none" };
    try {
      const r = await gate.runTests(task.session.cwd);
      return r.timed_out ? { state: "timeout", command: r.command } : r.success ? { state: "pass", command: r.command, seconds: r.seconds } : { state: "fail", command: r.command, output: r.output };
    } catch (e) {
      return { state: "error", message: String(e) };
    }
  }

  /** An item passed: one commit if the board asks for it, one line in the log, and it is closed. */
  private async close(it: BoardItem, task: Task | undefined, result: string, checked: string) {
    let commit = "";
    let failed = "";
    if (this.state.board.commit && task && it.changed.length) {
      // Only files inside the session's folder; the rest were named by absolute path.
      const files = it.changed.filter((f) => !/^([a-zA-Z]:|\/)/.test(f));
      if (files.length) {
        commit = await boardApi.commit(task.session.cwd, files, `${it.title} (Pado 작업판)`).catch((e) => ((failed = String(e)), ""));
      }
    }
    await this.patch(it.id, { status: "done", result, checked, reason: failed ? `커밋하지 못했어요: ${failed}` : "", changed: it.changed, commit, stopped: "", ran: it.ran });
    this.log(`끝남: ${it.title} — ${result}${commit ? ` (커밋 ${commit})` : ""}`);
    const freed = this.state.board.items.filter((i) => i.after.includes(it.id) && isReady(i, this.state.board)).map((i) => `'${i.title}'`);
    this.say(failed ? "error" : "info", `'${it.title}'이(가) 끝났어요.${freed.length ? ` 이제 ${freed.join(", ")}을(를) 시작할 수 있어요.` : ""}${failed ? ` 커밋은 하지 못했어요: ${failed}` : ""}`);
    this.unhook(it.session);
  }

  /** The flow's "다음 일 자동": the session that just closed an item takes the next ready one it fits. */
  private async handNext(task: Task) {
    if (!this.state.flow.auto_next || this.jobOf(task.id)) return;
    const next = nextFor(this.state.board, task.session.state.profile?.id);
    if (!next) return;
    const failed = await this.assign(next.id, { task });
    if (failed) this.say("error", `다음 일 '${next.title}'을(를) 넘기지 못했어요. ${failed}`);
  }

  /** The user looked at an item waiting for them and it is fine. */
  async approve(id: string) {
    const it = this.item(id);
    if (it?.status !== "review") return;
    const task = this.tasks.get(it.session);
    await this.close(it, task, it.result, `${it.checked}, 사용자가 확인`);
    if (task) await this.handNext(task);
  }

  /** The user looked and it isn't: back to the worker with what is wrong. */
  async sendBack(id: string, why: string) {
    const it = this.item(id);
    const task = it && this.tasks.get(it.session);
    if (!it || it.status !== "review" || !why.trim()) return;
    if (!task) {
      this.say("error", "이 일을 맡았던 세션이 없어요. '다시 열기'로 다른 세션에 넘겨 주세요.");
      return;
    }
    await this.patch(id, { status: "doing", reason: "", bounces: 0, stopped: it.stopped || "manual" });
    this.hook(task);
    this.log(`사용자가 돌려보냄: ${it.title}`);
    task.session.sendOrQueue(`${tag(it.id)} 사용자가 확인했는데 아직 끝나지 않았어요: ${why.trim()}\n고친 뒤 마지막 줄에 \`결과: \`를 다시 적어 주세요.`);
  }

  /** Takes an item back from its session so it can be handed over again (the session keeps running). */
  reopen(id: string) {
    const it = this.item(id);
    if (!it || it.status === "todo") return;
    const session = it.session;
    void this.patch(id, { status: "todo", session: "", reason: "", checked: "", bounces: 0, stopped: "", ran: [] }).then(() => this.unhook(session));
    this.log(`다시 열음: ${it.title}`);
  }
}

function clean(d: ItemDraft): ItemDraft {
  const list = (a: string[]) => [...new Set(a.map((s) => s.trim()).filter(Boolean))];
  return { title: d.title.trim(), goal: d.goal.trim(), output: d.output.trim(), tests: d.tests, manual: d.manual.trim(), after: list(d.after), profile: d.profile, files: list(d.files), decision: d.decision };
}
