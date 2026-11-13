// The work board on the session board page (docs/multi-session-plan.md, step 2): the user writes
// what there is to do, hands ready items to sessions, and confirms what Pado couldn't check itself.
import { useEffect, useState, useSyncExternalStore } from "react";
import { ExternalLink, Pencil, Plus, Split, Trash2 } from "lucide-react";
import { boardApi, type PlanProblem, type SessionProfile } from "../lib/ipc";
import type { ItemDraft, WorkBoard } from "./board";
import { STAGE_LABEL, isReady, queueFull, report, reviewQueue, stageKeys, stages, startTally, tally, type BoardItem, type BoardStatus, type Flow } from "./boardLogic";
import type { Task } from "./tasks";

const LABEL: Record<BoardStatus | "ready" | "waiting", string> = {
  todo: "대기", waiting: "대기", ready: "바로 가능", doing: "진행 중", review: "확인 필요", done: "끝남", blocked: "막힘",
};
/** Where the user is needed first, then what is running, then what could start. */
const ORDER = ["review", "blocked", "doing", "ready", "waiting", "done"];

const EMPTY: ItemDraft = { title: "", goal: "", output: "", tests: true, manual: "", after: [], profile: "", files: [], decision: false };

function ItemForm({ initial, others, profiles, onSave, onCancel }: {
  initial: ItemDraft;
  others: BoardItem[];
  profiles: SessionProfile[];
  onSave: (d: ItemDraft) => string | null;
  onCancel: () => void;
}) {
  const [d, setD] = useState(initial);
  const [files, setFiles] = useState(initial.files.join(", "));
  const [error, setError] = useState<string | null>(null);
  const patch = (x: Partial<ItemDraft>) => setD((old) => ({ ...old, ...x }));
  return (
    <form
      className="board-profile-form work-form"
      onSubmit={(e) => {
        e.preventDefault();
        setError(onSave({ ...d, files: files.split(/[,\n]/) }));
      }}
    >
      <label>
        <span>제목</span>
        <input value={d.title} maxLength={120} placeholder="예: 로그인 API에 재시도 넣기" onChange={(e) => patch({ title: e.target.value })} required />
      </label>
      <label>
        <span>목표</span>
        <textarea rows={3} maxLength={2000} value={d.goal} placeholder="무엇을 왜 하는지 짧게. 긴 자료는 파일이나 기억 메모를 가리켜요." onChange={(e) => patch({ goal: e.target.value })} />
      </label>
      <label>
        <span>결과 형식</span>
        <input value={d.output} maxLength={300} placeholder="예: 바뀐 함수 목록과 테스트 결과" onChange={(e) => patch({ output: e.target.value })} />
      </label>
      <label>
        <span>건드릴 파일</span>
        <input value={files} placeholder="쉼표로 나눠요. 예: src/auth, docs/login.md" onChange={(e) => setFiles(e.target.value)} />
      </label>
      {others.length > 0 && (
        <label>
          <span>먼저 끝나야 하는 일</span>
          <select multiple size={Math.min(4, others.length)} value={d.after} onChange={(e) => patch({ after: [...e.target.selectedOptions].map((o) => o.value) })}>
            {others.map((o) => <option key={o.id} value={o.id}>{o.title}</option>)}
          </select>
        </label>
      )}
      {profiles.length > 0 && (
        <label>
          <span>필요한 프로필</span>
          <select value={d.profile} onChange={(e) => patch({ profile: e.target.value })}>
            <option value="">아무 세션이나</option>
            {profiles.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
        </label>
      )}
      <fieldset className="board-env">
        <legend>완료 조건</legend>
        <p className="muted small">에이전트가 끝났다고 해도 아래를 통과해야 끝나요.</p>
        <label className="small"><input type="checkbox" checked={d.tests} onChange={(e) => patch({ tests: e.target.checked })} /> 프로젝트 테스트 통과 (확인한 테스트 명령을 Pado가 실행해요)</label>
        <input aria-label="직접 확인할 것" value={d.manual} maxLength={300} placeholder="직접 확인할 화면이나 동작 (적으면 내가 확인한 뒤에 끝나요)" onChange={(e) => patch({ manual: e.target.value })} />
        <label className="small"><input type="checkbox" checked={d.decision} onChange={(e) => patch({ decision: e.target.checked })} /> 시작하기 전에 내가 정할 것이 있어요</label>
      </fieldset>
      {error && <p className="notice error small">{error}</p>}
      <div className="agent-setup-actions">
        <button type="button" className="secondary" onClick={onCancel}>취소</button>
        <button type="submit" className="primary" disabled={!d.title.trim()}>저장</button>
      </div>
    </form>
  );
}

/** How long an item has waited since `since`, in words: "방금 올라옴", "12분째 기다림", "3시간 5분째 기다림". */
function waited(since: number, now: number): string {
  const min = Math.max(0, Math.floor((now - since) / 60000));
  if (min < 1) return "방금 올라옴";
  if (min < 60) return `${min}분째 기다림`;
  if (min < 1440) return `${Math.floor(min / 60)}시간${min % 60 ? ` ${min % 60}분` : ""}째 기다림`;
  return `${Math.floor(min / 1440)}일째 기다림`;
}

/**
 * The one-page report of an item's work: where to look first, then what was checked, folded away.
 * It only orders what Pado already found; approving is still the user's.
 */
function ReportCard({ item, flow, commit }: { item: BoardItem; flow: Flow; commit: boolean }) {
  const r = report(item, flow, commit);
  return (
    <div className="work-report small">
      {r.look.length ? (
        <>
          <p className="work-report-head">먼저 볼 곳</p>
          <ul className="work-look">
            {r.look.map((l, i) => <li key={i} className={l.kind}>{l.text}</li>)}
          </ul>
        </>
      ) : (
        <p className="muted">따로 볼 곳이 없어요.</p>
      )}
      {r.rest.length > 0 && (
        <details className="muted">
          <summary>검사한 것 {r.rest.length}줄</summary>
          <ul>{r.rest.map((t, i) => <li key={i}>{t}</li>)}</ul>
        </details>
      )}
    </div>
  );
}

/** A length of time in words: "40초", "12분", "3시간 5분". */
function span(seconds: number): string {
  if (seconds < 60) return `${seconds}초`;
  const min = Math.floor(seconds / 60);
  return min < 60 ? `${min}분` : `${Math.floor(min / 60)}시간${min % 60 ? ` ${min % 60}분` : ""}`;
}

const WEEK = 7 * 24 * 3600 * 1000;

/** The week's numbers: whether looking takes less time, and whether the report points at real trouble. */
function ReviewTally({ board, now }: { board: Parameters<typeof tally>[0] & { starts?: Parameters<typeof startTally>[0] }; now: number }) {
  const t = tally(board, now - WEEK);
  const st = startTally(board.starts ?? [], now - WEEK);
  const looked = (s: typeof st.with) => `일 ${s.n}개, 첫 수정 전에 평균 ${s.steps}걸음 (범위 밖 읽기 ${s.reads}, 찾기 ${s.searches}, 명령 ${s.commands})`;
  if (!t.reviews && !t.holds && !st.with.n && !st.without.n) return null;
  return (
    <details className="work-log">
      <summary className="small">검토 기록 (최근 7일: 확인 {t.reviews}번)</summary>
      <ul className="small muted">
        {t.reviews > 0 && <li>기다린 시간: 가운데값 {span(t.waitMedian)}, 가장 길게 {span(t.waitLongest)}</li>}
        {t.reviews > 0 && <li>내가 돌려보낸 것 {t.sentBack}번 · 그 전에 Pado가 돌려보낸 것 {t.bounces}번</li>}
        {t.flagged > 0 && <li>보고서가 볼 곳을 짚은 {t.flagged}번 가운데 {t.flaggedSentBack}번을 돌려보냈어요</li>}
        {t.clean > 0 && <li>볼 곳이 없다던 {t.clean}번 가운데 {t.cleanSentBack}번을 돌려보냈어요</li>}
        <li>검토 줄 한도에 닿아 새 일이 멈춘 것 {t.holds}번</li>
        {st.with.n > 0 && <li>코드 묶음을 받은 {looked(st.with)}</li>}
        {st.without.n > 0 && <li>코드 묶음 없이 넘긴 {looked(st.without)}</li>}
      </ul>
    </details>
  );
}

/**
 * A goal for a session to split into items. The session only plans; what comes back goes on the
 * board waiting for the user, and the plan check under the header says what is wrong with it.
 */
function GoalForm({ board, sessions, onClose }: { board: WorkBoard; sessions: { n: number; task: Task }[]; onClose: () => void }) {
  const [goal, setGoal] = useState("");
  const [to, setTo] = useState(sessions[0]?.task.id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const task = sessions.find((s) => s.task.id === to)?.task;
  return (
    <form
      className="board-profile-form work-form"
      onSubmit={async (e) => {
        e.preventDefault();
        if (!task) return;
        setBusy(true);
        const failed = await board.planGoal(task, goal);
        setBusy(false);
        if (failed) setError(failed);
        else onClose();
      }}
    >
      <label>
        <span>목표</span>
        <textarea autoFocus rows={3} maxLength={4000} value={goal} placeholder="예: 로그인 API에 재시도를 넣고 설정 화면에서 횟수를 바꿀 수 있게" onChange={(e) => setGoal(e.target.value)} />
      </label>
      {sessions.length ? (
        <label>
          <span>계획을 세울 세션</span>
          <select value={to} onChange={(e) => setTo(e.target.value)}>
            {sessions.map((s) => <option key={s.task.id} value={s.task.id}>@{s.n} {s.task.title}{s.task.session.busy ? " (지금 차례 뒤에)" : ""}</option>)}
          </select>
        </label>
      ) : (
        <p className="small muted">계획을 세울 세션이 없어요. 세션을 하나 시작해 주세요.</p>
      )}
      <p className="small muted">세션은 계획만 세워요. Pado가 해도(코드 지도)를 같이 보내고, 온 계획은 '결정했어요'를 누르기 전에는 시작되지 않아요. 한 번만 쓰니 생각을 잘하는 모델의 세션을 골라 주세요.</p>
      {error && <p className="notice error small">{error}</p>}
      <div className="agent-setup-actions">
        <button type="button" className="secondary" onClick={onClose}>취소</button>
        <button type="submit" className="primary" disabled={busy || !goal.trim() || !task}>계획 요청</button>
      </div>
    </form>
  );
}

const STAGE_WORD = { done: "통과", now: "지금", fail: "여기서 멈춤", todo: "아직", skip: "하지 않음" } as const;

/** Where an item stands in the flow: one chip per step, in order. */
function StepLine({ item, flow, commit }: { item: BoardItem; flow: Flow; commit: boolean }) {
  return (
    <ol className="work-steps" aria-label="진행 단계">
      {stages(item, flow, commit).map((s) => (
        <li key={s.key} className={s.state} title={`${s.label}: ${STAGE_WORD[s.state]}`}>
          {s.label}
          <span className="sr-only"> ({STAGE_WORD[s.state]})</span>
        </li>
      ))}
    </ol>
  );
}

/**
 * The flow every item goes through, drawn as its steps, with the rules that can be changed. A
 * change that checks less is confirmed in Pado's own dialog (src-tauri/src/board.rs).
 */
function FlowPanel({ board, flow, commit }: { board: WorkBoard; flow: Flow; commit: boolean }) {
  // Every step an item can have; the ones a rule turns off are drawn struck through.
  const all = stageKeys({ tests: true, manual: "x" }, { ...flow, cross_review: "codex", danger_review: true }, true);
  const on = new Set(stageKeys({ tests: true, manual: "x" }, flow, commit));
  const hint: Partial<Record<(typeof all)[number], string>> = {
    result: `${flow.result_limit}자 이하`,
    tests: `실패하면 ${flow.bounce_limit}번까지 돌려보냄`,
    review: flow.cross_review === "codex" ? "Codex" : flow.cross_review === "claude" ? "Claude Code" : "꺼짐",
    danger: flow.danger_review ? "나오면 사용자 확인" : "꺼짐",
    manual: "적은 일만",
    commit: commit ? "바뀐 파일만" : "꺼짐",
    done: flow.auto_next ? "다음 일 자동으로 넘김" : undefined,
  };
  const num = (key: "bounce_limit" | "result_limit" | "review_limit", min: number, max: number) => (
    <input
      type="number"
      min={min}
      max={max}
      defaultValue={flow[key]}
      key={flow[key]}
      onBlur={(e) => {
        const typed = e.target.value.trim() === "" ? NaN : Math.round(Number(e.target.value));
        const n = Number.isFinite(typed) ? Math.min(max, Math.max(min, typed)) : flow[key];
        if (n !== flow[key]) void board.setFlow({ [key]: n });
        else e.target.value = String(n);
      }}
    />
  );
  return (
    <details className="work-flow">
      <summary className="small">흐름: 일 하나가 끝나기까지 거치는 단계와 규칙</summary>
      <ol className="work-steps flow" aria-label="흐름의 단계">
        {all.map((k) => (
          <li key={k} className={on.has(k) ? "done" : "off"}>
            {STAGE_LABEL[k]}
            {hint[k] && <span className="muted"> · {hint[k]}</span>}
          </li>
        ))}
      </ol>
      <div className="work-flow-rules small">
        <label>돌려보내는 횟수 {num("bounce_limit", 0, 5)}<span className="muted">테스트 실패나 긴 결과를 작업자에게 되돌리는 횟수. 넘으면 '막힘'으로 사용자를 기다려요.</span></label>
        <label>결과 길이 {num("result_limit", 100, 1000)}<span className="muted">작업자가 남기는 결과의 글자 수 한도.</span></label>
        <label>
          교차 검토
          <select value={flow.cross_review} onChange={(e) => void board.setFlow({ cross_review: e.target.value as Flow["cross_review"] })}>
            <option value="">하지 않음</option>
            <option value="codex">Codex가 검토</option>
            <option value="claude">Claude Code가 검토</option>
          </select>
          <span className="muted">테스트를 통과한 변경을 다른 회사 에이전트가 읽어요. 같은 회사 세션의 일은 건너뛰고, 토큰을 더 써요.</span>
        </label>
        <label>검토 줄 한도 {num("review_limit", 0, 20)}<span className="muted">내 확인을 기다리는 일이 이만큼 쌓이면 새 일을 넘기지 않아요. 0이면 한도가 없어요.</span></label>
        <label><input type="checkbox" checked={flow.danger_review} onChange={(e) => void board.setFlow({ danger_review: e.target.checked })} /> 위험 신호가 나오면 내가 확인한 뒤에 끝내기</label>
        <label><input type="checkbox" checked={flow.no_tests_review} onChange={(e) => void board.setFlow({ no_tests_review: e.target.checked })} /> 테스트 명령이 없으면 내가 확인한 뒤에 끝내기</label>
        <label><input type="checkbox" checked={flow.auto_next} onChange={(e) => void board.setFlow({ auto_next: e.target.checked })} /> 일이 끝나면 그 세션에 다음 '바로 가능'한 일을 자동으로 넘기기</label>
        <p className="muted">검사를 줄이거나 자동으로 넘기게 바꾸면 Pado가 확인 창을 띄워요. 에이전트는 이 규칙을 바꿀 수 없어요.</p>
      </div>
    </details>
  );
}

const noStore = () => () => {};

function Row({ item, board, sessions, profiles, onOpenTask, onEdit, startWith, now }: {
  item: BoardItem;
  /** The time the board was last drawn, for how long an item has waited. */
  now: number;
  board: WorkBoard;
  /** Every session with its board number. */
  sessions: { n: number; task: Task }[];
  profiles: SessionProfile[];
  onOpenTask: (id: string) => void;
  onEdit: () => void;
  startWith: (profile: SessionProfile, text: string, title: string) => Promise<Task>;
}) {
  const state = board.getState().board;
  const ready = isReady(item, state);
  const kind = item.status === "todo" ? (ready ? "ready" : "waiting") : item.status;
  const mine = sessions.find((s) => s.task.id === item.session);
  // A worker that stopped to ask for leave, or whose turn ended without saying it was done, looks
  // like one at work; with several running, nobody sees it wait.
  const pace = useSyncExternalStore(mine?.task.session.subscribe ?? noStore, () => mine?.task.session.state.status);
  const asking = pace === "waiting";
  const stalled = pace === "idle";
  // Sessions that fit the item's profile and have nothing from the board yet; then profiles to start one from.
  const free = sessions.filter((s) => !board.jobOf(s.task.id) && (!item.profile || s.task.session.state.profile?.id === item.profile));
  const startable = profiles.filter((p) => !item.profile || p.id === item.profile);
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [force, setForce] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [why, setWhy] = useState<string | null>(null);
  const chosen = target || (free[0] ? `t:${free[0].task.id}` : startable[0] ? `p:${startable[0].id}` : "");

  const assign = async (forced: boolean) => {
    const [type, id] = [chosen.slice(0, 1), chosen.slice(2)];
    const task = sessions.find((s) => s.task.id === id)?.task;
    const profile = profiles.find((p) => p.id === id);
    setError(null);
    const stop = board.blocker(item.id, type === "t" ? id : undefined);
    if (stop && !(forced && stop.canForce)) {
      if (stop.queue) board.noteHold();
      setError(stop.text);
      setForce(stop.canForce);
      return;
    }
    setBusy(true);
    // Not over an item in progress whose declarations this one builds on, unless the user says so.
    const risky = forced ? null : await board.planStop(item.id);
    if (risky) {
      setBusy(false);
      setError(risky.text);
      setForce(true);
      return;
    }
    const failed = type === "t" && task
      ? await board.assign(item.id, { task }, forced)
      : profile
        ? await board.assign(item.id, { cwd: board.folder, start: (text, title) => startWith(profile, text, title) }, forced)
        : "넘길 세션이나 프로필을 골라 주세요.";
    setBusy(false);
    setError(failed);
    setForce(false);
  };

  const after = item.after.flatMap((id) => state.items.find((i) => i.id === id)?.title ?? []);
  return (
    <li className={`work-item ${kind}`}>
      <div className="work-item-head">
        <span className={`work-badge ${kind}`}>{LABEL[kind]}</span>
        <b className="board-title" title={item.title}>{item.title}</b>
        {item.status === "review" && <span className="small muted work-waited">{waited(item.waiting || item.updated, now)}</span>}
        <span className="spacer" />
        {mine && (
          <button type="button" className="link-button small" title="맡은 세션의 작업 탭 열기" onClick={() => onOpenTask(mine.task.id)}>
            @{mine.n} <ExternalLink size={11} aria-hidden="true" />
          </button>
        )}
        {item.status !== "doing" && <button type="button" className="icon-button" aria-label={`${item.title} 고치기`} onClick={onEdit}><Pencil size={12} /></button>}
        {removing ? (
          <span className="small">
            지울까요?{" "}
            <button type="button" className="link-button small" onClick={() => board.remove(item.id)}>지우기</button>{" "}
            <button type="button" className="link-button small" onClick={() => setRemoving(false)}>취소</button>
          </span>
        ) : (
          <button type="button" className="icon-button" aria-label={`${item.title} 지우기`} onClick={() => setRemoving(true)}><Trash2 size={12} /></button>
        )}
      </div>
      {item.status !== "todo" && <StepLine item={item} flow={board.getState().flow} commit={state.commit} />}
      {item.status === "doing" && asking && mine && (
        <p className="notice info small" role="status">
          맡은 세션이 내 허락을 기다리고 있어요. 허락하거나 거부해야 일이 이어져요.{" "}
          <button type="button" className="link-button small" onClick={() => onOpenTask(mine.task.id)}>@{mine.n} 열기</button>
        </p>
      )}
      {item.status === "doing" && stalled && mine && (
        <p className="notice info small" role="status">
          맡은 세션이 멈춰 있어요. 끝맺는 줄(결과나 막힘) 없이 차례가 끝났어요. 물어본 것이 있거나 하다 만 것일 수 있어요.{" "}
          <button type="button" className="link-button small" onClick={() => onOpenTask(mine.task.id)}>@{mine.n} 열기</button>
        </p>
      )}
      {item.goal && <p className="work-goal small">{item.goal}</p>}
      <p className="small muted work-meta">
        {[
          after.length && `먼저: ${after.join(", ")}`,
          item.files.length && `범위: ${item.files.join(", ")}`,
          item.profile && `프로필: ${profiles.find((p) => p.id === item.profile)?.name ?? "(지워진 프로필)"}`,
          item.tests && "테스트 통과",
          item.manual && `직접 확인: ${item.manual}`,
          item.checked,
          item.changed.length && `바뀐 파일 ${item.changed.length}개`,
          item.commit && `커밋 ${item.commit}`,
        ].filter(Boolean).join(" · ")}
      </p>
      {item.result && <p className="small work-result"><span className="muted">결과</span> {item.result}</p>}
      {item.status === "review" ? (
        <ReportCard item={item} flow={board.getState().flow} commit={state.commit} />
      ) : (
        item.reason && <p className={`notice small ${item.status === "blocked" ? "error" : "info"}`}>{item.reason}</p>
      )}

      {item.status === "todo" && item.decision && (
        <div className="work-actions">
          <span className="small">시작하기 전에 정할 것이 있어요.</span>
          <button type="button" className="secondary small" onClick={() => board.decide(item.id)}>결정했어요</button>
        </div>
      )}
      {kind === "ready" && (
        <div className="work-actions">
          {free.length + startable.length ? (
            <>
              <label className="role-select">
                <span className="sr-only">넘길 곳</span>
                <select value={chosen} onChange={(e) => { setTarget(e.target.value); setError(null); setForce(false); }}>
                  {free.map((s) => <option key={s.task.id} value={`t:${s.task.id}`}>@{s.n} {s.task.title}{s.task.session.busy ? " (지금 차례 뒤에)" : ""}</option>)}
                  {startable.map((p) => <option key={p.id} value={`p:${p.id}`}>새 세션: {p.name}</option>)}
                </select>
              </label>
              <button type="button" className="secondary small" disabled={busy} onClick={() => void assign(false)}>넘기기</button>
              {force && <button type="button" className="link-button small" disabled={busy} onClick={() => void assign(true)}>그래도 넘기기</button>}
            </>
          ) : (
            <span className="small muted">{item.profile ? "이 프로필의 쉬는 세션이 없어요." : "넘길 세션이 없어요. 세션을 시작하거나 프로필을 만들어 주세요."}</span>
          )}
        </div>
      )}
      {item.status === "review" && (
        <div className="work-actions">
          <button type="button" className="primary small" onClick={() => void board.approve(item.id)}>확인했어요, 끝내기</button>
          {why === null ? (
            <button type="button" className="secondary small" onClick={() => setWhy("")}>돌려보내기</button>
          ) : (
            <form className="work-back" onSubmit={(e) => { e.preventDefault(); void board.sendBack(item.id, why); setWhy(null); }}>
              <input autoFocus aria-label="고칠 점" placeholder="무엇을 고쳐야 하는지" value={why} onChange={(e) => setWhy(e.target.value)} />
              <button type="submit" className="secondary small" disabled={!why.trim()}>보내기</button>
              <button type="button" className="link-button small" onClick={() => setWhy(null)}>취소</button>
            </form>
          )}
        </div>
      )}
      {item.status !== "todo" && (
        <div className="work-actions">
          <button type="button" className="link-button small" title="맡은 세션에서 떼어 다시 넘길 수 있게 해요. 세션은 멈추지 않아요." onClick={() => board.reopen(item.id)}>
            {item.status === "done" ? "다시 열기" : "세션에서 떼어 다시 열기"}
          </button>
        </div>
      )}
      {error && <p className="notice error small">{error}</p>}
    </li>
  );
}

export function WorkBoardPanel({ board, tasks, profiles, onOpenTask, startWith }: {
  board: WorkBoard;
  /** The folder's sessions, oldest first (their board numbers). */
  tasks: Task[];
  profiles: SessionProfile[];
  onOpenTask: (id: string) => void;
  startWith: (profile: SessionProfile, text: string, title: string) => Promise<Task>;
}) {
  const s = useSyncExternalStore(board.subscribe, board.getState);
  // null: no form; "": a new item; otherwise the id being edited.
  const [editing, setEditing] = useState<string | null>(null);
  const [planning, setPlanning] = useState(false);
  const sessions = tasks.map((task, i) => ({ n: i + 1, task }));
  const items = s.board.items;
  const rank = (i: BoardItem) => ORDER.indexOf(i.status === "todo" ? (isReady(i, s.board) ? "ready" : "waiting") : i.status);
  // Within a group the oldest comes first; for what waits for the user that is the longest wait.
  const since = (i: BoardItem) => (i.status === "review" && i.waiting) || i.updated;
  const sorted = [...items].sort((a, b) => rank(a) - rank(b) || since(a) - since(b));
  // What the code index says about running the open items side by side; asked again when their
  // ranges or order change, not on every keystroke elsewhere.
  const planKey = JSON.stringify(items.filter((i) => i.status !== "done" && i.status !== "blocked").map((i) => [i.id, i.status, i.files, i.after]));
  const [problems, setProblems] = useState<PlanProblem[]>([]);
  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      boardApi.plan(board.folder, board.getState().board).then((p) => live && setProblems(p), () => live && setProblems([]));
    }, 400);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [planKey, board]);
  const queue = reviewQueue(s.board);
  const full = queueFull(s.board, s.flow);
  // Waiting times move on while nothing else on the board changes.
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!queue.length) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 30000);
    return () => clearInterval(timer);
  }, [queue.length]);
  const count = (st: BoardStatus) => items.filter((i) => i.status === st).length;
  const current = editing ? items.find((i) => i.id === editing) : undefined;

  return (
    <section className="board-profiles work-board" aria-label="작업판">
      <div className="board-head">
        <h2>작업판</h2>
        <span className="muted small">
          {items.length
            ? `할 일 ${items.length}개 · 끝남 ${count("done")} · 진행 중 ${count("doing")} · 확인 필요 ${count("review")} · 막힘 ${count("blocked")}`
            : "할 일을 적고 세션에 하나씩 넘겨요. 세션끼리 대화하지 않고, 결과 한 줄만 여기 남아요."}
        </span>
        <span className="spacer" />
        <label className="small" title="일 하나가 끝나면 그 일에서 바뀐 파일만 그 세션의 폴더에 커밋해요">
          <input type="checkbox" checked={s.board.commit} onChange={(e) => board.setCommit(e.target.checked)} /> 끝난 일마다 커밋
        </label>
        {editing === null && !planning && <button type="button" className="secondary small" disabled={!s.loaded} title="목표 하나를 세션에게 맡겨 할 일로 쪼개요" onClick={() => setPlanning(true)}><Split size={13} aria-hidden="true" /> 목표 쪼개기</button>}
        {editing === null && <button type="button" className="secondary small" disabled={!s.loaded} onClick={() => setEditing("")}><Plus size={13} aria-hidden="true" /> 할 일 적기</button>}
      </div>
      {s.note && (
        <p className={`notice ${s.note.tone} small`} role="status">
          {s.note.text} <button type="button" className="link-button small" onClick={() => board.clearNote()}>닫기</button>
        </p>
      )}
      {queue.length > 0 && (
        <p className={`work-queue small ${full ? "full" : ""}`} role="status">
          <b>검토 줄</b> 내 확인을 기다리는 일 {queue.length}개
          {s.flow.review_limit > 0 && ` / 한도 ${s.flow.review_limit}개`} · 가장 오래된 것 '{queue[0].title}' ({waited(queue[0].waiting || queue[0].updated, now)})
          {full && " · 한도에 닿아서 새 일을 넘기지 않아요. 아래에서 오래 기다린 것부터 확인해 주세요."}
        </p>
      )}
      {problems.length > 0 && (
        <details className="work-plan small" open={problems.some((p) => p.kind === "overlap" || p.kind === "order")}>
          <summary>계획 검사: 같이 돌리기 전에 볼 것 {problems.length}개</summary>
          <ul className="work-look">
            {problems.map((p, i) => (
              <li key={i} className={p.kind}>
                {p.text}
                {p.contract && (
                  <>
                    {" "}
                    <button type="button" className="link-button small" title={p.contract.goal} onClick={() => board.addContract(p)}>선언을 먼저 정하는 일 만들기</button>
                  </>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
      <FlowPanel board={board} flow={s.flow} commit={s.board.commit} />
      {planning && <GoalForm board={board} sessions={sessions} onClose={() => setPlanning(false)} />}
      {editing !== null && (
        <ItemForm
          key={editing || "new"}
          initial={current ?? EMPTY}
          others={items.filter((i) => i.id !== editing)}
          profiles={profiles}
          onCancel={() => setEditing(null)}
          onSave={(d) => {
            const bad = editing ? board.edit(editing, d) : board.add(d);
            if (!bad) setEditing(null);
            return bad;
          }}
        />
      )}
      {sorted.length > 0 && (
        <ul className="work-list">
          {sorted.map((i) => (
            <Row key={i.id} item={i} board={board} sessions={sessions} profiles={profiles} onOpenTask={onOpenTask} onEdit={() => setEditing(i.id)} startWith={startWith} now={now} />
          ))}
        </ul>
      )}
      <ReviewTally board={s.board} now={now} />
      {s.progress.length > 0 && (
        <details className="work-log">
          <summary className="small">진행 기록 (최근 {s.progress.length}줄)</summary>
          <ol className="small muted">{s.progress.map((l, i) => <li key={i}>{l}</li>)}</ol>
        </details>
      )}
    </section>
  );
}
