import { useEffect, useState, useSyncExternalStore } from "react";
import { Plus, X } from "lucide-react";
import { phaseOf, type Task, type TaskPhase, type TaskStore } from "./tasks";

const GROUPS: { phase: TaskPhase; label: string }[] = [
  { phase: "attention", label: "확인 필요" },
  { phase: "running", label: "진행 중" },
  { phase: "done", label: "끝남" },
];


function describe(task: Task) {
  const s = task.session.state;
  if (s.status === "waiting") return "허락을 기다려요";
  if (s.status === "running" || s.status === "starting") return "작업 중";
  const pending = s.changes.filter((c) => c.status === "pending").length;
  if (pending) return `바뀐 파일 ${pending}개 검토`;
  if (s.status === "error") return "오류";
  return "끝남";
}

/** Sidebar list of the folder's tasks, grouped by what they need from you. */
export function TaskList({ store, activeTask, onOpen, onNew }: {
  store: TaskStore;
  activeTask: string | null;
  onOpen: (id: string) => void;
  onNew: () => void;
}) {
  const tasks = useSyncExternalStore(store.subscribe, store.getTasks);
  // Status text changes more often than the phase; refresh it every second.
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, []);
  // A task whose separate copy still holds work you have not brought in asks before it goes.
  const [confirm, setConfirm] = useState<{ id: string; files: string[] } | null>(null);

  const askRemove = async (t: Task) => {
    const files = await store.unappliedFiles(t.id);
    if (files.length) setConfirm({ id: t.id, files });
    else store.remove(t.id);
  };

  return (
    <div className="task-list">
      <button type="button" className="primary new-task-button" onClick={onNew}>
        <Plus size={14} aria-hidden="true" /> 새 작업
      </button>
      {tasks.length === 0 && <p className="muted task-list-empty">아직 작업이 없어요. 말로 일을 맡겨 보세요.</p>}
      {GROUPS.map(({ phase, label }) => {
        const items = tasks.filter((t) => phaseOf(t.session.state) === phase);
        if (!items.length) return null;
        return (
          <div key={phase}>
            <div className="task-group-label">{label} {items.length}</div>
            {items.map((t) => (
              <div key={t.id}>
                <div className={"task-row" + (t.id === activeTask ? " active" : "")}>
                  <button type="button" className="task-row-main" onClick={() => onOpen(t.id)}>
                    <span className={`task-dot ${phase}`} aria-hidden="true" />
                    <span className="task-row-text">
                      <span className="task-row-title">{t.title}</span>
                      <span className="task-row-meta">{t.delegated ? "맡김 · " : t.compare ? "비교 · " : ""}{t.session.label} · {describe(t)}</span>
                    </span>
                  </button>
                  <button type="button" className="icon-button task-row-close" aria-label={`${t.title} 작업 지우기`} title="작업 지우기" onClick={() => askRemove(t)}>
                    <X size={13} />
                  </button>
                </div>
                {confirm?.id === t.id && (
                  <div className="task-confirm" role="alertdialog" aria-label="작업 지우기 확인">
                    <p>
                      따로 작업한 공간에 아직 가져오지 않은 변경이 있어요 ({confirm.files.length}개 파일). 지우면 사라져요.
                    </p>
                    <p className="muted task-confirm-files" title={confirm.files.join("\n")}>{confirm.files.slice(0, 3).join(", ")}{confirm.files.length > 3 ? " …" : ""}</p>
                    <div className="task-confirm-actions">
                      <button type="button" className="secondary" onClick={() => setConfirm(null)}>취소</button>
                      <button type="button" className="secondary" onClick={() => { setConfirm(null); onOpen(t.id); }}>열어서 가져오기</button>
                      <button type="button" className="danger" autoFocus onClick={() => { setConfirm(null); store.remove(t.id); }}>지우기</button>
                    </div>
                  </div>
                )}
              </div>
            ))}
          </div>
        );
      })}
    </div>
  );
}
