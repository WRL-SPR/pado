// The session board (docs/multi-session-plan.md, step 1): every session of the open folder on one
// page, with what it is doing and the tokens it used, one box to send work to the chosen ones, and
// session profiles to start new ones the same way each time.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { ArrowUp, ExternalLink, Pencil, Plus, Square, Trash2, X } from "lucide-react";
import { library, profiles as profileApi, worktree, type Procedure, type SessionProfile } from "../lib/ipc";
import { createSession, detectAgents, type AgentInfo } from "./agents";
import { seedRoles } from "./roles";
import { cliOptions, type AgentSession, type SessionOption, type TokenCount } from "./session";
import { rememberedOptions } from "./prefs";
import { phaseOf, type Task, type TaskStore } from "./tasks";
import { PERMISSION_MODES } from "./ModeMenu";
import { AgentAvatar } from "./TaskView";
import { WorkBoardPanel } from "./WorkBoardPanel";

const STATUS: Record<string, string> = { idle: "기다림", starting: "시작하는 중", running: "일하는 중", waiting: "허락 대기", error: "오류" };

/** "1.2만", "3,400": short enough for a card. */
export function count(n: number) {
  return n >= 10000 ? `${(n / 10000).toFixed(n >= 100000 ? 0 : 1)}만` : n.toLocaleString("ko-KR");
}

function tokenText(t?: TokenCount) {
  if (!t) return null;
  return `입력 ${count(t.input)} · 출력 ${count(t.output)}${t.cached ? ` · 캐시 ${count(t.cached)}` : ""}`;
}

/** The messages a line of the box goes to: "@2 할 일" picks session 2; otherwise the chosen cards. */
export function route(text: string, numbers: number[], chosen: number[]): { to: number[]; text: string } {
  const m = text.match(/^\s*((?:@\d+[\s,]*)+)([\s\S]*)$/);
  if (m) {
    const to = [...new Set([...m[1].matchAll(/@(\d+)/g)].map((x) => Number(x[1])))].filter((n) => numbers.includes(n));
    return { to, text: m[2].trim() };
  }
  return { to: chosen.filter((n) => numbers.includes(n)), text: text.trim() };
}

/** What a session is doing right now, in one line. */
function nowLine(s: AgentSession["state"]) {
  const active = s.plan?.find((p) => p.status === "active");
  if (active) return active.text;
  for (let i = s.items.length - 1; i >= 0; i--) {
    const it = s.items[i];
    if (it.kind === "text") return it.text.split(/\r?\n/).find((l) => l.trim()) ?? "";
    if (it.kind === "tool") return [it.title, it.detail].filter(Boolean).join(" · ");
    if (it.kind === "notice") return it.text;
  }
  return "";
}

/**
 * Starts a session the way a profile says, with `text` as its first request. Throws what the user
 * should be told when it can't.
 */
export async function startSession(store: TaskStore, p: SessionProfile, agents: AgentInfo[], text: string, title?: string): Promise<Task> {
  const prepared = await profileApi.prepare(p.id);
  p = prepared.profile;
  const agent = agents.find((a) => a.id === p.agent);
  if (!agent || agent.status !== "ready") throw `${agent?.label ?? p.agent}을(를) 지금 쓸 수 없어요. 에이전트 연결 화면에서 확인해 주세요.`;
  // The role first: a copy made before a failure here would be left behind.
  const role = p.role ? { name: p.role, preamble: prepared.role } : undefined;
  let cwd = store.root;
  let copy: { path: string; base: string } | undefined;
  if (p.place === "copy") {
    const c = await worktree.create(store.root, `t-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`);
    copy = { path: c.path, base: c.base };
    cwd = c.cwd.replace(/\//g, "\\");
  }
  const session = createSession(agent, cwd, p.mode);
  if (agent.kind !== "acp") session.setMode(prepared.mode);
  session.useProfile({ id: p.id, name: p.name }, p.options);
  if (role) session.setRole(role);
  return store.create(session, text, copy, { title });
}

function Card({ n, task, job, chosen, onChoose, onOpen }: { n: number; task: Task; job?: string; chosen: boolean; onChoose: () => void; onOpen: () => void }) {
  const s = useSyncExternalStore(task.session.subscribe, task.session.getState);
  const phase = phaseOf(s);
  const tokens = tokenText(s.tokens);
  return (
    <div className={"board-card" + (chosen ? " chosen" : "")} role="group" aria-label={`세션 ${n}: ${task.title}`}>
      <div className="board-card-head">
        <label className="board-pick" title="고르면 위 입력창의 명령이 이 세션에 가요">
          <input type="checkbox" checked={chosen} onChange={onChoose} />
          <span className="board-num">@{n}</span>
        </label>
        <AgentAvatar id={task.session.agentId} size={16} />
        <span className="board-title" title={task.title}>{task.title}</span>
        <span className="spacer" />
        {task.session.busy && (
          <button type="button" className="icon-button" aria-label="멈추기" title="멈추기" onClick={() => task.session.stop()}>
            <Square size={12} />
          </button>
        )}
        <button type="button" className="icon-button" aria-label="열기" title="작업 탭 열기" onClick={onOpen}>
          <ExternalLink size={13} />
        </button>
      </div>
      <div className="board-meta small">
        <span className={`task-dot ${phase}`} aria-hidden="true" />
        <span>{STATUS[s.status] ?? s.status}</span>
        {s.profile && <span className="muted">· {s.profile.name}</span>}
        {s.model && <span className="muted">· {s.model}</span>}
        {task.worktree && task.worktree.state !== "removed" && <span className="muted">· 따로 작업</span>}
      </div>
      {job && <p className="board-job small" title="작업판에서 맡은 일">맡은 일: {job}</p>}
      <p className="board-now small">{nowLine(s) || <span className="muted">아직 없음</span>}</p>
      <div className="board-foot small muted">
        <span>{tokens ?? (s.context ? `문맥 ${Math.round((s.context.used / s.context.size) * 100)}%` : "토큰 정보 없음")}</span>
        {!!s.queued?.length && (
          <span className="board-queued">
            대기 {s.queued.length}
            <button type="button" className="link-button small" onClick={() => task.session.clearQueue()}>비우기</button>
          </span>
        )}
      </div>
    </div>
  );
}

const EMPTY: SessionProfile = { id: "", name: "", agent: "", mode: "plan", place: "folder", role: "", options: {}, env: [] };

/** The choices an agent offers for a conversation, known before it starts. */
function optionsOf(agent?: AgentInfo): SessionOption[] {
  if (!agent) return [];
  if (agent.kind === "acp") return rememberedOptions(agent.id);
  return cliOptions(agent.kind);
}

function ProfileForm({ initial, agents, roles, canCopy, onSaved, onCancel }: {
  initial: SessionProfile;
  agents: AgentInfo[];
  roles: Procedure[];
  canCopy: boolean;
  onSaved: (list: SessionProfile[]) => void;
  onCancel: () => void;
}) {
  const [p, setP] = useState<SessionProfile>(() => ({ ...initial, agent: initial.agent || agents.find((a) => a.status === "ready")?.id || agents[0]?.id || "" }));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const agent = agents.find((a) => a.id === p.agent);
  const options = optionsOf(agent);
  const patch = (x: Partial<SessionProfile>) => setP((old) => ({ ...old, ...x }));
  const setEnv = (i: number, x: Partial<SessionProfile["env"][number]>) => patch({ env: p.env.map((v, j) => (j === i ? { ...v, ...x } : v)) });

  const save = async () => {
    setError(null);
    setSaving(true);
    try {
      const list = await profileApi.save({ ...p, env: p.env.filter((v) => v.name.trim()).map((v) => ({ ...v, name: v.name.trim() })) });
      if (list) onSaved(list);
      else setError("환경 변수를 확인 창에서 취소해서 저장하지 않았어요.");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form className="board-profile-form" onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <label>
        <span>이름</span>
        <input value={p.name} maxLength={60} placeholder="예: Codex 작업자" onChange={(e) => patch({ name: e.target.value })} required />
      </label>
      <label>
        <span>에이전트</span>
        <select value={p.agent} onChange={(e) => patch({ agent: e.target.value, options: {} })}>
          {agents.map((a) => <option key={a.id} value={a.id}>{a.label}{a.status === "ready" ? "" : " (지금은 쓸 수 없음)"}</option>)}
        </select>
      </label>
      {options.map((o) => (
        <label key={o.id}>
          <span>{o.label}</span>
          <select value={p.options[o.id] ?? ""} onChange={(e) => patch({ options: { ...p.options, [o.id]: e.target.value } })}>
            <option value="">에이전트에서 고른 값 그대로</option>
            {o.choices.filter((c) => c.value).map((c) => <option key={c.value} value={c.value}>{c.label}</option>)}
          </select>
        </label>
      ))}
      {agent?.kind === "acp" && !options.length && <p className="muted small">이 에이전트의 모델은 한 번 실행한 뒤에 고를 수 있어요.</p>}
      <label>
        <span>작업 방식</span>
        <select value={p.mode} onChange={(e) => patch({ mode: e.target.value as SessionProfile["mode"] })}>
          {PERMISSION_MODES.map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
        </select>
      </label>
      <label>
        <span>작업 위치</span>
        <select value={p.place} onChange={(e) => patch({ place: e.target.value as SessionProfile["place"] })}>
          <option value="folder">열린 폴더</option>
          <option value="copy" disabled={!canCopy}>세션마다 따로 복사본(git worktree){canCopy ? "" : " — 커밋이 있는 git 저장소에서만"}</option>
        </select>
      </label>
      {roles.length > 0 && (
        <label>
          <span>역할</span>
          <select value={p.role} onChange={(e) => patch({ role: e.target.value })}>
            <option value="">역할 없음</option>
            {roles.map((r) => <option key={r.name} value={r.name}>{r.description.split(":")[0] || r.name}</option>)}
          </select>
        </label>
      )}
      <fieldset className="board-env">
        <legend>환경 변수</legend>
        <p className="muted small">에이전트와 에이전트가 실행하는 프로그램이 받아요. 바꾸면 저장할 때 확인 창이 떠요. 비밀값은 Windows 자격 증명 관리자에 저장하고 다시 보여 주지 않아요.</p>
        {p.env.map((v, i) => (
          <div key={i} className="board-env-row">
            <input aria-label="이름" placeholder="이름 (예: RUST_LOG)" value={v.name} onChange={(e) => setEnv(i, { name: e.target.value })} />
            <input
              aria-label="값"
              type={v.secret ? "password" : "text"}
              placeholder={v.secret && initial.env.some((o) => o.secret && o.name === v.name) ? "저장된 값 그대로 (바꾸려면 입력)" : "값"}
              value={v.value}
              onChange={(e) => setEnv(i, { value: e.target.value })}
            />
            <label className="small"><input type="checkbox" checked={v.secret} onChange={(e) => setEnv(i, { secret: e.target.checked, value: "" })} /> 비밀값</label>
            <button type="button" className="icon-button" aria-label="이 변수 빼기" onClick={() => patch({ env: p.env.filter((_, j) => j !== i) })}><X size={12} /></button>
          </div>
        ))}
        <button type="button" className="link-button small" onClick={() => patch({ env: [...p.env, { name: "", value: "", secret: false }] })}>+ 변수 추가</button>
      </fieldset>
      {error && <p className="notice error small">{error}</p>}
      <div className="agent-setup-actions">
        <button type="button" className="secondary" onClick={onCancel}>취소</button>
        <button type="submit" className="primary" disabled={saving || !p.name.trim() || !p.agent}>저장</button>
      </div>
    </form>
  );
}

export function SessionBoard({ store, onOpenTask }: { store: TaskStore; onOpenTask: (id: string) => void }) {
  const tasks = useSyncExternalStore(store.subscribe, store.getTasks);
  // Oldest first, so a new session never renumbers the ones already there.
  const ordered = useMemo(() => [...tasks].sort((a, b) => a.createdAt - b.createdAt), [tasks]);
  const numbers = ordered.map((_, i) => i + 1);
  const [chosen, setChosen] = useState<string[]>([]);
  const [draft, setDraft] = useState("");
  const [note, setNote] = useState<{ tone: "info" | "error"; text: string } | null>(null);
  const [list, setList] = useState<SessionProfile[]>([]);
  const [startWith, setStartWith] = useState("");
  const [editing, setEditing] = useState<SessionProfile | null>(null);
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const [roles, setRoles] = useState<Procedure[]>([]);
  const [canCopy, setCanCopy] = useState(false);
  const [starting, setStarting] = useState(false);
  // The cards show the item each session has from the work board.
  useSyncExternalStore(store.board.subscribe, store.board.getState);
  // Re-render when any session changes, for the totals.
  const [, bump] = useState(0);
  useEffect(() => {
    const offs = tasks.map((t) => t.session.subscribe(() => bump((x) => x + 1)));
    return () => offs.forEach((off) => off());
  }, [tasks]);

  // The chosen profile may have been deleted (here or on disk); fall back to the first one.
  useEffect(() => {
    if (!list.some((p) => p.id === startWith)) setStartWith(list[0]?.id ?? "");
  }, [list, startWith]);

  useEffect(() => {
    profileApi.list().then(setList, () => {});
    detectAgents().then(setAgents, () => {});
    seedRoles().catch(() => {}).then(() => library.list()).then((all) => setRoles(all.filter((p) => p.kind === "role")), () => {});
    worktree.supported(store.root).then(setCanCopy, () => setCanCopy(false));
  }, [store.root]);

  const total = ordered.reduce<TokenCount>(
    (t, x) => {
      const s = x.session.state.tokens;
      return s ? { input: t.input + s.input, output: t.output + s.output, cached: t.cached + s.cached } : t;
    },
    { input: 0, output: 0, cached: 0 },
  );
  const running = ordered.filter((t) => t.session.busy).length;
  const chosenNumbers = ordered.flatMap((t, i) => (chosen.includes(t.id) ? [i + 1] : []));

  const send = () => {
    const r = route(draft, numbers, chosenNumbers);
    if (!r.text) return;
    if (!r.to.length) {
      setNote({ tone: "error", text: "보낼 세션을 고르거나 @번호로 적어 주세요. 새로 시작하려면 아래 '새 세션'을 쓰세요." });
      return;
    }
    const queued: number[] = [];
    for (const n of r.to) {
      const t = ordered[n - 1];
      if (t.session.busy) queued.push(n);
      t.session.sendOrQueue(r.text);
    }
    setDraft("");
    setNote({
      tone: "info",
      text: `${r.to.map((n) => `@${n}`).join(", ")}에 보냈어요.${queued.length ? ` ${queued.map((n) => `@${n}`).join(", ")}는 지금 차례와 그 검사가 끝나면 받아요.` : ""}`,
    });
  };

  /** A new session the way the chosen profile says, given the box's text as its first request. */
  const start = async () => {
    const p = list.find((x) => x.id === startWith);
    const text = draft.trim();
    if (!text) return;
    if (!p) {
      setNote({ tone: "error", text: "시작할 프로필을 골라 주세요." });
      return;
    }
    setStarting(true);
    setNote(null);
    try {
      const task = await startSession(store, p, agents, text);
      setDraft("");
      setChosen((c) => [...c, task.id]);
      setNote({ tone: "info", text: `'${p.name}' 프로필로 새 세션을 시작했어요.` });
    } catch (e) {
      setNote({ tone: "error", text: `시작하지 못했어요: ${e}` });
    } finally {
      setStarting(false);
    }
  };

  // Asked on the spot, in two clicks: the webview's confirm() shows no dialog here.
  const [removing, setRemoving] = useState<string | null>(null);
  const remove = async (p: SessionProfile) => {
    setRemoving(null);
    setList(await profileApi.remove(p.id).catch((e) => (setNote({ tone: "error", text: String(e) }), list)));
  };

  return (
    <div className="session-board">
      <div className="board-head">
        <h1>세션 보드</h1>
        <span className="muted small">
          세션 {ordered.length}개 · 일하는 중 {running}개 · 토큰 입력 {count(total.input)} · 출력 {count(total.output)}
          {total.cached ? ` · 캐시 ${count(total.cached)}` : ""}
        </span>
      </div>

      <div className="new-task-box board-box">
        <label htmlFor="board-input" className="sr-only">세션에 보낼 명령</label>
        <textarea
          id="board-input"
          rows={2}
          value={draft}
          placeholder="고른 세션에 보낼 명령. @2 처럼 번호로 고를 수도 있어요. 일하는 중인 세션은 지금 차례와 그 검사가 끝나면 받아요."
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send();
            }
          }}
        />
        <div className="new-task-bar">
          <span className="muted small">{chosenNumbers.length ? `보낼 곳: ${chosenNumbers.map((n) => `@${n}`).join(", ")}` : "보낼 세션을 골라 주세요"}</span>
          {chosen.length > 0 && <button type="button" className="link-button small" onClick={() => setChosen([])}>고른 것 풀기</button>}
          <span className="spacer" />
          {list.length > 0 && (
            <>
              <label className="role-select" title="이 프로필로 새 세션을 만들고 입력한 글을 첫 요청으로 보내요">
                <span className="sr-only">새 세션 프로필</span>
                <select value={startWith} onChange={(e) => setStartWith(e.target.value)}>
                  {list.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                </select>
              </label>
              <button type="button" className="secondary small" disabled={!draft.trim() || starting} onClick={() => void start()}>
                <Plus size={13} aria-hidden="true" /> 새 세션
              </button>
            </>
          )}
          <button type="button" className="send" aria-label="보내기" title="고른 세션에 보내기 (Enter)" disabled={!draft.trim()} onClick={send}>
            <ArrowUp size={16} />
          </button>
        </div>
      </div>
      {note && <p className={`notice ${note.tone} small`} role="status">{note.text}</p>}

      {ordered.length ? (
        <div className="board-grid">
          {ordered.map((t, i) => (
            <Card
              key={t.id}
              n={i + 1}
              task={t}
              job={store.board.jobOf(t.id)?.title}
              chosen={chosen.includes(t.id)}
              onChoose={() => setChosen((c) => (c.includes(t.id) ? c.filter((x) => x !== t.id) : [...c, t.id]))}
              onOpen={() => onOpenTask(t.id)}
            />
          ))}
        </div>
      ) : (
        <p className="muted">아직 세션이 없어요. 프로필을 만들고 '새 세션'으로 시작하거나, 새 작업에서 시작하세요.</p>
      )}

      <WorkBoardPanel board={store.board} tasks={ordered} profiles={list} onOpenTask={onOpenTask} startWith={(p, text, title) => startSession(store, p, agents, text, title)} />

      <section className="board-profiles" aria-label="세션 프로필">
        <div className="board-head">
          <h2>세션 프로필</h2>
          <span className="muted small">에이전트·모델·작업 방식·작업 위치·역할·환경 변수를 묶어 두고 새 세션을 같은 방식으로 시작해요.</span>
          <span className="spacer" />
          {!editing && <button type="button" className="secondary small" disabled={!agents.length} onClick={() => setEditing(EMPTY)}><Plus size={13} aria-hidden="true" /> 프로필 만들기</button>}
        </div>
        {editing && (
          <ProfileForm
            key={editing.id || "new"}
            initial={editing}
            agents={agents}
            roles={roles}
            canCopy={canCopy}
            onCancel={() => setEditing(null)}
            onSaved={(l) => {
              setList(l);
              setEditing(null);
            }}
          />
        )}
        {list.length > 0 && (
          <ul className="board-profile-list">
            {list.map((p) => {
              const agent = agents.find((a) => a.id === p.agent);
              const mode = PERMISSION_MODES.find((m) => m.id === p.mode)?.label;
              const opts = optionsOf(agent).flatMap((o) => (p.options[o.id] ? [o.choices.find((c) => c.value === p.options[o.id])?.label ?? p.options[o.id]] : []));
              return (
                <li key={p.id}>
                  <AgentAvatar id={p.agent} size={16} />
                  <b>{p.name}</b>
                  <span className="muted small">
                    {[agent?.label ?? p.agent, ...opts, mode, p.place === "copy" ? "따로 복사본" : "열린 폴더", p.role && `역할 ${p.role}`, p.env.length && `환경 변수 ${p.env.length}개`].filter(Boolean).join(" · ")}
                  </span>
                  <span className="spacer" />
                  <button type="button" className="icon-button" aria-label={`${p.name} 고치기`} onClick={() => setEditing(p)}><Pencil size={12} /></button>
                  {removing === p.id ? (
                    <span className="small">
                      비밀값도 함께 지울까요?{" "}
                      <button type="button" className="link-button small" onClick={() => void remove(p)}>지우기</button>{" "}
                      <button type="button" className="link-button small" onClick={() => setRemoving(null)}>취소</button>
                    </span>
                  ) : (
                    <button type="button" className="icon-button" aria-label={`${p.name} 지우기`} onClick={() => setRemoving(p.id)}><Trash2 size={12} /></button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
