import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { ArrowUp, GitBranch, LoaderCircle, Send } from "lucide-react";
import { library, worktree, type Procedure } from "../lib/ipc";
import { rolePreamble, seedRoles } from "./roles";
import type { AgentSession } from "./session";
import { getState, setState } from "../lib/state";
import { createSession, detectAgents, type AgentInfo, type TaskModeId } from "./agents";
import { phaseOf, type TaskStore } from "./tasks";
import { ModeMenu, PERMISSION_MODES, nextMode, type PermissionMode } from "./ModeMenu";
import { ModelPicker, type ModelPickerHandle } from "./ModelPicker";
import { catalog, chooseModel, chooseThinking } from "./models";
import { setSetting, setting } from "../editor/settings";
import { useSetting } from "../editor/useSetting";

/** Where the work runs: here with a tab, handed off in the background, or several agents at once. */
type RunStyle = "here" | "delegate" | "compare";

export const STATUS_TEXT: Record<AgentInfo["status"], string> = {
  ready: "사용 가능",
  missing: "설치 필요",
  login: "로그인 필요",
  off: "꺼짐",
  checking: "확인 중…",
};

export const GROUP_LABEL: Record<AgentInfo["group"], string> = {
  cloud: "구독·계정 에이전트",
  local: "내 컴퓨터 (로컬 AI)",
  custom: "직접 추가한 에이전트",
};

/** The natural-language way in: describe the work, pick an agent and how careful it should be. */
export function NewTaskView({ store, onOpenTask, onManageAgents, compact = false }: {
  store: TaskStore;
  onOpenTask: (id: string) => void;
  onManageAgents: () => void;
  /** The right-side chat panel: just the box, without the page's heading and lists. */
  compact?: boolean;
}) {
  const tasks = useSyncExternalStore(store.subscribe, store.getTasks);
  const [agents, setAgents] = useState<AgentInfo[] | null>(null);
  const [agentId, setAgentId] = useState(() => getState("pado.lastAgent", "claude"));
  // The default may name a run style (older settings); split it into the two choices.
  const initial = setting<TaskModeId>("pado.task.defaultMode", "plan");
  const [mode, setMode] = useState<PermissionMode>(initial === "delegate" || initial === "compare" ? "quick" : initial);
  const [run, setRun] = useState<RunStyle>(initial === "delegate" || initial === "compare" ? initial : "here");
  const [draft, setDraft] = useState("");
  // A separate copy (git worktree) needs a repository with a commit to start from.
  const [canIsolate, setCanIsolate] = useState(false);
  const isolate = useSetting("pado.task.separateCopy", false);
  const [preparing, setPreparing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // The agents "비교" sends the same request to.
  const [picks, setPicks] = useState<string[]>([]);
  // Choices are kept per agent and applied when its conversation starts; bumped to re-read them.
  const [version, setVersion] = useState(0);
  const groups = useMemo(() => (agents ? catalog(agents) : []), [agents, version]);
  const picker = useRef<ModelPickerHandle>(null);
  const input = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    detectAgents().then((list) => {
      setAgents(list);
      // The remembered agent may have been removed or stopped; fall back to one that can run.
      setAgentId((id) => (list.some((a) => a.id === id && a.status === "ready") ? id : list.find((a) => a.status === "ready")?.id ?? id));
    });
    input.current?.focus();
  }, []);

  useEffect(() => {
    worktree.supported(store.root).then(setCanIsolate, () => setCanIsolate(false));
  }, [store.root]);

  // Roles from the procedure library; the default ones are put there the first time.
  const [roles, setRoles] = useState<Procedure[]>([]);
  const [roleName, setRoleName] = useState("");
  useEffect(() => {
    seedRoles()
      .catch(() => {})
      .then(() => library.list())
      .then((all) => setRoles(all.filter((p) => p.kind === "role")), () => {});
  }, []);
  /** A new task's session with the chosen role, which goes in front of its first message. */
  const withRole = async (session: AgentSession) => {
    if (roleName) {
      const { skill_md } = await library.read(roleName);
      session.setRole({ name: roleName, preamble: await rolePreamble(roleName, skill_md) });
    }
    return session;
  };

  const agent = agents?.find((a) => a.id === agentId);
  const ready = agents?.filter((a) => a.status === "ready") ?? [];
  const comparing = run === "compare";
  const delegating = run === "delegate";
  // What the session is started with: delegated and compared work runs unattended.
  const taskMode: TaskModeId = run === "here" ? mode : run;
  const chosen = ready.filter((a) => picks.includes(a.id));
  const canSend = !!draft.trim() && !preparing && (comparing ? chosen.length >= 2 : agent?.status === "ready");
  const isolated = run !== "here" || (isolate && canIsolate);

  // Start a comparison with the current agent plus the next one that can run.
  useEffect(() => {
    if (!comparing || picks.length || !agents) return;
    const first = ready.find((a) => a.id === agentId) ?? ready[0];
    setPicks([first, ...ready.filter((a) => a !== first)].slice(0, 2).filter(Boolean).map((a) => a.id));
  }, [comparing, agents]);

  const togglePick = (id: string) =>
    setPicks((p) => (p.includes(id) ? p.filter((x) => x !== id) : p.length >= 3 ? p : [...p, id]));

  const toggleIsolate = () => {
    void setSetting("pado.task.separateCopy", !isolate);
    input.current?.focus();
  };

  /** Makes the separate copy a task works in. */
  const makeCopy = async () => {
    const copy = await worktree.create(store.root, `t-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`);
    return { copy, cwd: copy.cwd.replace(/\//g, "\\") };
  };

  const submit = async () => {
    if (!canSend) return;
    setError(null);
    setNotice(null);

    if (comparing) {
      const group = crypto.randomUUID();
      const started: string[] = [];
      setPreparing(true);
      try {
        for (const a of chosen) {
          const { copy, cwd } = await makeCopy();
          started.push(store.create(await withRole(createSession(a, cwd, taskMode)), draft, { path: copy.path, base: copy.base }, { compare: { group } }).id);
        }
      } catch (e) {
        setError(`작업 공간을 만들지 못했어요: ${e}`);
      } finally {
        setPreparing(false);
      }
      if (!started.length) return;
      setDraft("");
      onOpenTask(started[0]);
      return;
    }

    if (!agent) return;
    setState("pado.lastAgent", agent.id);
    let copy: { path: string; base: string } | undefined;
    let cwd = store.root;
    if (isolated) {
      setPreparing(true);
      try {
        ({ copy, cwd } = await makeCopy());
      } catch (e) {
        setError(`작업 공간을 만들지 못했어요: ${e}`);
        return;
      } finally {
        setPreparing(false);
      }
    }
    const delegated = delegating;
    const session = await withRole(createSession(agent, cwd, taskMode)).catch((e) => {
      setError(`역할을 불러오지 못했어요: ${e}`);
      return null;
    });
    if (!session) return;
    const task = store.create(session, draft, copy && { path: copy.path, base: copy.base }, delegated ? { delegated } : undefined);
    setDraft("");
    if (delegated) {
      setNotice(`${agent.label}에게 맡겼어요. 진행 상황은 사이드바에서 볼 수 있고, 끝나면 '확인 필요'에 올라와요.`);
      input.current?.focus();
    } else onOpenTask(task.id);
  };

  const waiting = tasks.filter((t) => phaseOf(t.session.state) === "attention");

  return (
    <div className={"new-task" + (compact ? " compact" : "")}>
      <div className="new-task-inner">
        {compact ? (
          <p className="muted">무엇을 할까요? 말로 설명하면 에이전트가 시작해요.</p>
        ) : (
          <>
            <h1>무엇을 만들까요?</h1>
            <p className="muted">말로 설명하면 에이전트가 작업 탭을 열고 시작해요. 코드는 언제든 옆에서 직접 고칠 수 있어요.</p>
          </>
        )}

        <div className="new-task-box">
          <label htmlFor="new-task-input" className="sr-only">작업 설명</label>
          <textarea
            id="new-task-input"
            ref={input}
            rows={3}
            value={draft}
            placeholder="예: 로그인하고 1시간 지나면 튕기는 버그 고쳐줘"
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "/" && e.ctrlKey) {
                e.preventDefault();
                picker.current?.open();
              } else if (e.key === "Tab" && e.shiftKey) {
                e.preventDefault();
                setMode(nextMode(mode));
              } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                submit();
              }
            }}
          />
          <div className="new-task-bar">
            {!comparing && <ModeMenu items={PERMISSION_MODES} mode={mode} onChange={(m) => { setMode(m); input.current?.focus(); }} placement={compact ? "up" : "down"} />}
            {roles.length > 0 && (
              <label className="role-select" title="이 작업에서 에이전트가 일하는 방식 (절차 라이브러리의 역할)">
                <span className="sr-only">역할</span>
                <select value={roleName} onChange={(e) => { setRoleName(e.target.value); input.current?.focus(); }}>
                  <option value="">역할 없음</option>
                  {roles.map((r) => <option key={r.name} value={r.name}>{r.description.split(":")[0] || r.name}</option>)}
                </select>
              </label>
            )}
            {groups.length > 0 && (
              <ModelPicker
                ref={picker}
                groups={groups}
                agentId={agentId}
                onManage={onManageAgents}
                placement={compact ? "up" : "down"}
                compare={ready.length >= 2 ? {
                  on: comparing,
                  picks,
                  onToggle: () => setRun(comparing ? "here" : "compare"),
                  onPick: togglePick,
                } : undefined}
                onPick={(group, value) => {
                  chooseModel(group, value);
                  if (!comparing) setAgentId(group.agentId);
                  // A local model is part of how its agent starts; look again so the next run uses it.
                  if (group.modelOption === "local") detectAgents().then(setAgents);
                  else setVersion((v) => v + 1);
                  if (!comparing) input.current?.focus();
                }}
                onThinking={(group, value) => {
                  chooseThinking(group, value);
                  setVersion((v) => v + 1);
                }}
              />
            )}
            <span className="spacer" />
            {canIsolate && !comparing && (
              <button
                type="button"
                className={"tool-icon" + (delegating ? " on" : "")}
                aria-pressed={delegating}
                aria-label="맡기기"
                title={delegating ? "맡기기 켜짐: 따로 만든 복사본에서 끝까지 하고, 끝나면 '확인 필요'에 올라와요" : "맡기기: 탭을 열지 않고 따로 복사본에서 끝까지 하게 해요"}
                onClick={() => {
                  setRun(delegating ? "here" : "delegate");
                  input.current?.focus();
                }}
              >
                <Send size={14} />
              </button>
            )}
            {canIsolate && (
              <button
                type="button"
                className={"tool-icon" + (isolated ? " on" : "")}
                aria-pressed={isolated}
                aria-label="따로 작업"
                disabled={run !== "here"}
                title={run !== "here" ? "맡기기와 비교는 늘 따로 복사본에서 해요" : isolate ? "따로 작업 켜짐: 최근 커밋에서 복사본을 만들어 작업하고, 끝나면 가져와요" : "따로 작업: 최근 커밋에서 복사본을 만들어 그 안에서 작업해요"}
                onClick={toggleIsolate}
              >
                <GitBranch size={14} />
              </button>
            )}
            <button type="button" className="send" aria-label="시작" title="시작 (Enter)" disabled={!canSend} onClick={submit}>
              {preparing ? <LoaderCircle size={16} className="spin" /> : <ArrowUp size={16} />}
            </button>
          </div>
        </div>
        {comparing && ready.length >= 2 && chosen.length < 2 && <p className="muted small">비교할 에이전트를 모델 선택기에서 2개 이상 골라 주세요.</p>}
        {error && <p className="notice error">{error}</p>}
        {notice && <p className="notice info" role="status">{notice}</p>}

        {!compact && store.leftovers.length > 0 && (
          <div className="leftover" role="group" aria-label="지난 작업 공간">
            <GitBranch size={14} aria-hidden="true" />
            <span>지난번 따로 작업한 공간 {store.leftovers.length}개에 가져오지 않은 변경이 남아 있어요.</span>
            <span className="spacer" />
            <button type="button" className="secondary" onClick={() => store.settleLeftovers(false)}>지우기</button>
            <button type="button" className="primary small" onClick={() => store.settleLeftovers(true)}>원래 폴더로 가져오기</button>
          </div>
        )}
        {store.leftoverNote && <p className={`notice ${store.leftoverNote.tone}`}>{store.leftoverNote.text}</p>}

        {!compact && waiting.length > 0 && (
          <div className="resume">
            <span className="resume-title">확인을 기다리는 작업</span>
            <div className="resume-grid">
              {waiting.map((t) => (
                <button type="button" key={t.id} className="resume-card" onClick={() => onOpenTask(t.id)}>
                  <span className="resume-name"><span className="task-dot attention" />{t.title}</span>
                  <span className="muted">{t.session.state.status === "waiting" ? "허락을 기다려요" : "바뀐 파일을 검토해 주세요"}</span>
                </button>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
