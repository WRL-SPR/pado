import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import {
  ArrowLeft, ArrowRight, ArrowUp, Check, RotateCw, ChevronDown, ChevronRight, ChevronUp, CircleExclamationPoint, FilePen, FileText, GitBranch, Globe, Hammer, ListChecks,
  LoaderCircle, Search, ShieldQuestionMark, Square, SquareTerminal, Undo2, X,
} from "lucide-react";
import { monaco } from "../editor/monaco";
import { baseName, browser as browserIpc, fs } from "../lib/ipc";
import { AGENT_COLORS } from "./agents";
import { splice } from "./hunks";
import { impactOf, type ChangedSymbol } from "./impact";
import { useSetting } from "../editor/useSetting";
import { BrandLogo, agentLogo } from "../components/BrandLogo";
import { ModeMenu } from "./ModeMenu";
import { ModelPicker, type ModelPickerHandle } from "./ModelPicker";
import { groupFrom } from "./models";
import { Markdown } from "./Markdown";
import { Terminal } from "../components/Terminal";
import { type AgentSession, type Change, type Item, type SessionState } from "./session";
import type { Task, TaskStore } from "./tasks";

type ToolItem = Extract<Item, { kind: "tool" }>;

function ToolIcon({ title, size = 14 }: { title: string; size?: number }) {
  if (title.includes("명령")) return <SquareTerminal size={size} />;
  if (title.includes("수정") || title.includes("쓰기")) return <FilePen size={size} />;
  if (title.includes("웹")) return <Globe size={size} />;
  if (title.includes("찾기") || title.includes("검색")) return <Search size={size} />;
  if (title.includes("읽기")) return <FileText size={size} />;
  if (title.includes("할 일")) return <ListChecks size={size} />;
  return <Hammer size={size} />;
}

function StatusMark({ status }: { status: string }) {
  if (status === "running") return <LoaderCircle size={13} className="spin" aria-label="진행 중" />;
  if (status === "waiting") return <ShieldQuestionMark size={13} className="warn" aria-label="허락 대기" />;
  if (status === "done") return <Check size={13} className="ok" aria-label="완료" />;
  if (status === "denied") return <X size={13} className="muted" aria-label="거부됨" />;
  return <CircleExclamationPoint size={13} className="err" aria-label="실패" />;
}

/**
 * An agent's mark: its logo when it has one, otherwise its first letter. One rule for all of them:
 * single color unless "pado.appearance.colorLogos" is on.
 */
export function AgentAvatar({ id, size = 18 }: { id: string; size?: number }) {
  const color = useSetting("pado.appearance.colorLogos", false);
  const logo = agentLogo(id);
  // Single color follows the theme; brand colors are fixed pairs.
  const [bg, fg] = color && AGENT_COLORS[id] ? AGENT_COLORS[id] : ["var(--line)", "var(--fg-2)"];
  return (
    <span
      className="agent-avatar"
      style={{ width: size, height: size, background: logo ? "var(--line)" : bg, color: logo ? "var(--fg)" : fg, fontSize: size * 0.45 }}
      aria-hidden="true"
    >
      {logo ? <BrandLogo name={logo} size={Math.round(size * 0.68)} /> : id.charAt(0).toUpperCase()}
    </span>
  );
}

function ToolCard({ item, onOpenFile }: { item: ToolItem; onOpenFile: (p: string) => void }) {
  return (
    <details className={`tool-card ${item.status}`}>
      <summary>
        <ChevronRight size={12} className="chev" aria-hidden="true" />
        <ToolIcon title={item.title} />
        <span className="tool-title">{item.title}</span>
        {item.detail && <span className="tool-detail" title={item.detail}>{item.detail}</span>}
        <StatusMark status={item.status} />
      </summary>
      <div className="tool-body">
        {item.file && (
          <button type="button" className="link-button" onClick={() => onOpenFile(item.file!)}>{item.file} 열기</button>
        )}
        {item.output ? <pre>{item.output}</pre> : !item.file && <p className="muted">출력 없음</p>}
      </div>
    </details>
  );
}

/** Consecutive tool calls collapse into one line, like "작업 9개 · 읽기 5 · 수정 2". */
function ToolGroup({ tools, live, onOpenFile }: { tools: ToolItem[]; live: boolean; onOpenFile: (p: string) => void }) {
  const counts = new Map<string, number>();
  for (const t of tools) {
    const k = t.title.includes("명령") ? "명령" : t.title.includes("수정") || t.title.includes("쓰기") ? "수정"
      : t.title.includes("읽기") ? "읽기" : t.title.includes("찾기") || t.title.includes("검색") ? "검색" : "기타";
    counts.set(k, (counts.get(k) ?? 0) + 1);
  }
  const running = tools.find((t) => t.status === "running" || t.status === "waiting");
  const failed = tools.some((t) => t.status === "error");
  const status = running ? running.status : failed ? "error" : "done";
  if (tools.length === 1) return <ToolCard item={tools[0]} onOpenFile={onOpenFile} />;
  return (
    <details className={`tool-group ${status}`} open={live && !!running}>
      <summary>
        <ChevronRight size={12} className="chev" aria-hidden="true" />
        <span className="tool-title">작업 {tools.length}개</span>
        <span className="tool-detail">
          {running ? `${running.title}${running.detail ? ` · ${running.detail}` : ""}` : [...counts].map(([k, n]) => `${k} ${n}`).join(" · ")}
        </span>
        <StatusMark status={status} />
      </summary>
      <div className="tool-group-body">
        {tools.map((t) => <ToolCard key={t.id} item={t} onOpenFile={onOpenFile} />)}
      </div>
    </details>
  );
}

function PlanCard({ plan }: { plan: NonNullable<SessionState["plan"]> }) {
  const done = plan.filter((s) => s.status === "done").length;
  return (
    <section className="plan-card" aria-label="계획">
      <div className="plan-head"><span className="plan-tag">계획</span><span className="muted">{done} / {plan.length}</span></div>
      <ol>
        {plan.map((s, i) => (
          <li key={i} className={s.status}>
            <span className="plan-dot" aria-hidden="true">{s.status === "done" ? <Check size={10} /> : null}</span>
            {s.text}
          </li>
        ))}
      </ol>
    </section>
  );
}

function ChangesCard({ changes, selected, onSelect, onAcceptAll, onRevertAll }: {
  changes: Change[];
  selected: string | null;
  onSelect: (p: string) => void;
  onAcceptAll: () => void;
  onRevertAll: () => void;
}) {
  const pending = changes.filter((c) => c.status === "pending").length;
  const [confirm, setConfirm] = useState(false);
  return (
    <section className="changes-card" aria-label="바뀐 파일">
      <div className="changes-head">
        <b>바뀐 파일 {changes.length}개</b>
        <span className="spacer" />
        {pending > 0 && (
          <button type="button" className="link-button" onBlur={() => setConfirm(false)} onClick={() => {
            if (!confirm) return setConfirm(true);
            setConfirm(false);
            onRevertAll();
          }}>
            {confirm ? `${pending}개 모두 되돌릴까요?` : "모두 되돌리기"}
          </button>
        )}
        {pending > 0 && <button type="button" className="link-button" onClick={onAcceptAll}>모두 수락</button>}
      </div>
      {changes.map((c) => (
        <button type="button" key={c.path} className={"change-row" + (c.path === selected ? " selected" : "")} onClick={() => onSelect(c.path)} title={c.path}>
          <span className="change-name">{baseName(c.path)}</span>
          <span className={`change-state ${c.status}`}>
            {c.status === "accepted" ? "수락함" : c.status === "reverted" ? "되돌림" : c.baseline === null ? "새 파일" : "검토 대기"}
          </span>
        </button>
      ))}
    </section>
  );
}

let diffSeq = 0;
const decoder = new TextDecoder();

/** Blast radius: the changed functions in this file and who calls them, from the language server. */
function ImpactBar({ path, before, after, onOpenFile }: {
  path: string;
  before: string | null | undefined;
  after: string | null;
  onOpenFile: (p: string) => void;
}) {
  const [result, setResult] = useState<ChangedSymbol[] | null>(null);
  const [open, setOpen] = useState(false);
  const enabled = useSetting("pado.review.showImpact", true);

  useEffect(() => {
    if (!enabled || before === undefined || after === null) return setResult(null);
    let alive = true;
    // The file keeps changing while an agent works; ask once it settles.
    const t = setTimeout(() => {
      impactOf(path, before, after).then((r) => alive && setResult(r), () => alive && setResult([]));
    }, 800);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [path, before, after, enabled]);

  if (!enabled) return null;
  if (before === null) return <div className="impact-bar muted">새 파일이라 다른 코드가 아직 부르지 않아요.</div>;
  if (!result) return before === undefined ? null : <div className="impact-bar muted"><LoaderCircle size={12} className="spin" aria-hidden="true" /> 영향 범위를 찾는 중…</div>;
  if (!result.length) return <div className="impact-bar muted">바뀐 줄이 함수나 클래스 안에 있지 않아요.</div>;

  const callers = result.flatMap((r) => r.callers);
  const files = new Set(callers.filter((c) => c.path.toLowerCase() !== path.toLowerCase()).map((c) => c.path.toLowerCase()));
  return (
    <div className="impact-bar">
      <button type="button" className="impact-summary" aria-expanded={open} onClick={() => setOpen(!open)}>
        <ChevronRight size={12} className={open ? "open" : ""} aria-hidden="true" />
        <b>영향 범위</b>
        <span>바뀐 {result.length === 1 ? `${result[0].kind} ${result[0].name}` : `함수 ${result.length}개`}</span>
        <span className={callers.length ? "impact-count" : "muted"}>
          {callers.length ? `부르는 곳 ${callers.length}곳${files.size ? ` · 다른 파일 ${files.size}개` : ""}` : "부르는 곳 없음"}
        </span>
      </button>
      {open && (
        <ul className="impact-list">
          {result.map((r) => (
            <li key={`${r.name}:${r.line}`}>
              <span className="impact-symbol">{r.kind} <code>{r.name}</code> <span className="muted">{r.line}줄</span></span>
              {r.callers.length === 0 ? (
                <span className="muted small">부르는 곳 없음</span>
              ) : (
                r.callers.map((c, i) => (
                  <button type="button" key={i} className="impact-caller" title={c.path} onClick={() => onOpenFile(c.path)}>
                    {c.name && <code>{c.name}</code>} <span className="muted">{baseName(c.path)}:{c.line}</span>
                  </button>
                ))
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** Right side of a task: the selected file before and after the agent, with accept and revert. */
function DiffPane({ session, change, onOpenFile }: { session: AgentSession; change: Change; onOpenFile: (p: string) => void }) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<monaco.editor.IStandaloneDiffEditor | null>(null);
  const [current, setCurrent] = useState<string | null>(null);
  const [stats, setStats] = useState<{ add: number; del: number; hunks: number } | null>(null);
  const [confirmRevert, setConfirmRevert] = useState(false);
  // The block buttons outlive renders, so they reach the latest change and session through this.
  // Blocks are written back with the line endings the file on disk uses, whatever Monaco picked.
  const eol = current?.includes("\r\n") ? "\r\n" : "\n";
  const live = useRef({ session, change, eol });
  live.current = { session, change, eol };

  useEffect(() => setConfirmRevert(false), [change.path]);

  useEffect(() => {
    const ed = monaco.editor.createDiffEditor(host.current!, {
      automaticLayout: true,
      readOnly: true,
      originalEditable: false,
      renderSideBySide: false,
      renderMarginRevertIcon: false,
      // Every difference must be a block you can act on, or a file could never become clean.
      ignoreTrimWhitespace: false,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
    });
    let widgets: monaco.editor.IContentWidget[] = [];

    /** Undoes one block in the file, or keeps it by folding it into the original. */
    const act = (l: monaco.editor.ILineChange, kind: "revert" | "accept") => {
      const { session, change, eol } = live.current;
      const m = ed.getModel();
      if (!m) return;
      const before = m.original.getLinesContent();
      const after = m.modified.getLinesContent();
      if (kind === "revert") {
        const text = splice(after, l.modifiedStartLineNumber, l.modifiedEndLineNumber, before, l.originalStartLineNumber, l.originalEndLineNumber)
          .join(eol);
        m.modified.setValue(text);
        void session.revertHunk(change.path, text);
      } else {
        const text = splice(before, l.originalStartLineNumber, l.originalEndLineNumber, after, l.modifiedStartLineNumber, l.modifiedEndLineNumber)
          .join(eol);
        m.original.setValue(text);
        session.acceptHunk(change.path, text, after.join(eol));
      }
    };

    const sub = ed.onDidUpdateDiff(() => {
      const modified = ed.getModifiedEditor();
      for (const w of widgets) modified.removeContentWidget(w);
      widgets = [];
      const lines = ed.getLineChanges() ?? [];
      let add = 0, del = 0;
      lines.forEach((l, i) => {
        if (l.modifiedEndLineNumber >= l.modifiedStartLineNumber) add += l.modifiedEndLineNumber - l.modifiedStartLineNumber + 1;
        if (l.originalEndLineNumber >= l.originalStartLineNumber) del += l.originalEndLineNumber - l.originalStartLineNumber + 1;
        // Without the original there are no real blocks to act on.
        if (live.current.change.baseline === undefined) return;
        const line = Math.max(1, l.modifiedStartLineNumber);
        const node = document.createElement("div");
        node.className = "hunk-actions";
        const button = (label: string, title: string, kind: "revert" | "accept") => {
          const b = document.createElement("button");
          b.type = "button";
          b.textContent = label;
          b.title = title;
          b.className = kind;
          b.onmousedown = (e) => e.stopPropagation();
          b.onclick = () => act(l, kind);
          node.appendChild(b);
        };
        button("되돌리기", "이 부분만 에이전트가 바꾸기 전으로 되돌려요", "revert");
        button("수락", "이 부분만 그대로 둬요", "accept");
        const w: monaco.editor.IContentWidget = {
          getId: () => `pado.hunk.${i}`,
          getDomNode: () => node,
          getPosition: () => ({
            position: { lineNumber: line, column: modified.getModel()?.getLineMaxColumn(line) ?? 1 },
            preference: [monaco.editor.ContentWidgetPositionPreference.EXACT],
          }),
        };
        modified.addContentWidget(w);
        widgets.push(w);
      });
      setStats({ add, del, hunks: lines.length });
    });
    editor.current = ed;
    return () => {
      sub.dispose();
      const m = ed.getModel();
      ed.dispose();
      m?.original.dispose();
      m?.modified.dispose();
    };
  }, []);

  // Agents keep editing while you look, so keep re-reading the file.
  useEffect(() => {
    let alive = true;
    const load = () => fs.readFile(change.path).then((b) => decoder.decode(b)).catch(() => "").then((t) => alive && setCurrent(t));
    load();
    const timer = setInterval(load, 1500);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [change.path]);

  useEffect(() => {
    const ed = editor.current;
    if (!ed || current === null) return;
    // Unknown original: show the file as it is rather than everything as added.
    const original = change.baseline === undefined ? current : change.baseline ?? "";
    const old = ed.getModel();
    if (old && old.modified.uri.path.endsWith("/" + baseName(change.path)) && old.modified.uri.query === change.path) {
      if (old.original.getValue() !== original) old.original.setValue(original);
      if (old.modified.getValue() !== current) old.modified.setValue(current);
      return;
    }
    // Unique per page load too: hot reload restarts the counter while the old models still exist.
    const n = `${Date.now().toString(36)}-${++diffSeq}`;
    const name = baseName(change.path);
    const uri = (side: string) => monaco.Uri.from({ scheme: "pado-diff", path: `/${n}/${side}/${name}`, query: change.path });
    ed.setModel({
      original: monaco.editor.createModel(original, undefined, uri("before")),
      modified: monaco.editor.createModel(current, undefined, uri("after")),
    });
    old?.original.dispose();
    old?.modified.dispose();
  }, [change.path, change.baseline, current]);

  const canRevert = change.baseline !== undefined && change.status !== "reverted";
  return (
    <section className="diff-pane" aria-label="변경 검토">
      <div className="diff-head">
        <span className="diff-path" title={change.path}>{baseName(change.path)}</span>
        {stats && <span className="diff-stats"><span className="add">+{stats.add}</span> <span className="del">−{stats.del}</span></span>}
        <span className="spacer" />
        {stats && stats.hunks > 1 && (
          <span className="diff-nav">
            <button type="button" className="icon-button" title="이전 변경" aria-label="이전 변경" onClick={() => editor.current?.goToDiff("previous")}><ChevronUp size={14} /></button>
            <button type="button" className="icon-button" title="다음 변경" aria-label="다음 변경" onClick={() => editor.current?.goToDiff("next")}><ChevronDown size={14} /></button>
          </span>
        )}
        <button type="button" className="secondary" onClick={() => onOpenFile(change.path)}>에디터에서 열기</button>
        <button type="button" className="secondary" disabled={!canRevert} onBlur={() => setConfirmRevert(false)} onClick={() => {
          if (!confirmRevert) return setConfirmRevert(true);
          setConfirmRevert(false);
          void session.revertChange(change.path);
        }} title={change.baseline === undefined ? "원래 내용을 저장하지 못해서 되돌릴 수 없어요" : "에이전트가 바꾸기 전으로 되돌려요"}>
          <Undo2 size={13} /> {confirmRevert ? "파일 전체를 되돌릴까요?" : "파일 되돌리기"}
        </button>
        <button type="button" className="primary small" disabled={change.status !== "pending"} onClick={() => session.acceptChange(change.path)}>
          {change.status === "accepted" ? "수락함" : "파일 수락"}
        </button>
      </div>
      {change.baseline === undefined && <div className="diff-note">원래 내용을 저장하지 못해서, 지금 파일만 보여요.</div>}
      <ImpactBar path={change.path} before={change.baseline} after={current} onOpenFile={onOpenFile} />
      <div ref={host} className="diff-host" />
    </section>
  );
}

function Composer({ session, state }: { session: AgentSession; state: SessionState }) {
  const [draft, setDraft] = useState("");
  const busy = state.status === "running" || state.status === "waiting" || state.status === "starting";
  const modes = session.modes;
  const picker = useRef<ModelPickerHandle>(null);
  // Within a conversation the agent is fixed; only its own models and thinking levels are offered.
  const local = session.agentId === "ollama" || session.agentId === "lmstudio";
  const group = groupFrom({ id: session.agentId, label: session.label, group: local ? "local" : "cloud" }, state.options ?? []);
  const usage = state.usage?.fiveHour !== undefined ? `5시간 사용량 ${Math.round(state.usage.fiveHour * 100)}%` : undefined;
  const submit = () => {
    if (!draft.trim() || busy) return;
    session.send(draft);
    setDraft("");
  };
  return (
    <div className="composer">
      <label htmlFor={`composer-${session.cwd}-${session.kind}`} className="sr-only">에이전트에게 보낼 메시지</label>
      <textarea
        id={`composer-${session.cwd}-${session.kind}`}
        rows={2}
        value={draft}
        placeholder={busy ? "작업이 끝나면 이어서 말할 수 있어요" : "이어서 말하기 (Enter 보내기 · Shift+Enter 줄바꿈)"}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "/" && e.ctrlKey) {
            e.preventDefault();
            picker.current?.open();
          } else if (e.key === "Tab" && e.shiftKey && modes.length > 1 && !busy) {
            e.preventDefault();
            const i = modes.findIndex((m) => m.id === state.mode);
            session.setMode(modes[(i + 1) % modes.length].id);
          } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            submit();
          }
        }}
      />
      <div className="composer-bar">
        <ModelPicker
          ref={picker}
          groups={[group]}
          agentId={group.agentId}
          disabled={busy}
          placement="up"
          usage={usage}
          onPick={(g, value) => g.modelOption && session.setOption(g.modelOption, value)}
          onThinking={(g, value) => g.thinking && session.setOption(g.thinking.option, value)}
        />
        {modes.length > 0 && (
          <ModeMenu items={modes} mode={state.mode ?? modes[0].id} disabled={busy} onChange={(m) => session.setMode(m)} cycleHint={modes.length > 1} />
        )}
        <span className="spacer" />
        {busy ? (
          <button type="button" className="send stop" aria-label="멈추기" title="멈추기" onClick={() => session.stop()}><Square size={13} /></button>
        ) : (
          <button type="button" className="send" aria-label="보내기" title="보내기" onClick={submit} disabled={!draft.trim()}><ArrowUp size={16} /></button>
        )}
      </div>
    </div>
  );
}

/** A task working in its own copy: bring the result into the open folder, or throw the copy away. */
function WorktreeBar({ task, store, busy }: { task: Task; store: TaskStore; busy: boolean }) {
  const w = task.worktree!;
  const [confirming, setConfirming] = useState(false);
  if (w.state === "removed")
    return (
      <div className="worktree-bar">
        <div className="worktree-row"><GitBranch size={13} aria-hidden="true" /><span className="muted">작업 공간을 지웠어요. 대화는 그대로 볼 수 있어요.</span></div>
      </div>
    );
  const applying = w.state === "applying";
  return (
    <div className="worktree-bar">
      <div className="worktree-row">
        <GitBranch size={13} aria-hidden="true" />
        <b>따로 작업 중</b>
        <span className="muted">{w.applied ? `원래 폴더에 ${w.applied}번 가져왔어요` : "원래 폴더는 그대로예요"}</span>
        <div className="worktree-actions">
          {confirming ? (
            <>
              <span className="muted">{w.applied ? "작업 공간을 지울까요?" : "가져오지 않은 변경이 사라져요."}</span>
              <button type="button" className="secondary" onClick={() => store.removeWorktree(task.id)}>지우기</button>
              <button type="button" className="secondary" onClick={() => setConfirming(false)}>취소</button>
            </>
          ) : (
            <>
              <button type="button" className="secondary" disabled={busy || applying} onClick={() => setConfirming(true)}>작업 공간 지우기</button>
              <button type="button" className="primary small" disabled={busy || applying} onClick={() => store.applyWorktree(task.id)}>
                {applying ? "가져오는 중…" : "원래 폴더로 가져오기"}
              </button>
            </>
          )}
        </div>
      </div>
      {w.result && <div className={`worktree-result ${w.result.tone}`} role="status">{w.result.text}</div>}
    </div>
  );
}

/** One request, several agents: where each candidate stands, and the button that picks one. */
function CompareBar({ task, store, onOpenTask }: { task: Task; store: TaskStore; onOpenTask: (id: string) => void }) {
  const candidates = store.candidates(task.id);
  // Each candidate's session changes on its own; listen to all of them.
  const [, tick] = useState(0);
  useEffect(() => {
    const offs = candidates.map((t) => t.session.subscribe(() => tick((n) => n + 1)));
    return () => offs.forEach((off) => off());
  }, [candidates.map((t) => t.id).join()]);
  const [choosing, setChoosing] = useState(false);
  const chosen = task.compare?.chosen;
  const anyBusy = candidates.some((t) => t.session.busy);

  const choose = async () => {
    setChoosing(true);
    try {
      await store.choose(task.id);
    } finally {
      setChoosing(false);
    }
  };

  return (
    <div className="compare-bar" role="group" aria-label="결과 비교">
      <div className="compare-row">
        <b>비교 중</b>
        {candidates.map((t, i) => {
          const st = t.session.state;
          const busy = t.session.busy;
          const files = st.changes.length;
          return (
            <button
              type="button"
              key={t.id}
              className={"compare-candidate" + (t.id === task.id ? " current" : "") + (chosen === t.id ? " chosen" : "")}
              aria-current={t.id === task.id ? "page" : undefined}
              onClick={() => onOpenTask(t.id)}
              title={`후보 ${i + 1}: ${t.session.label}`}
            >
              <AgentAvatar id={t.session.agentId} size={18} />
              <span>{t.session.label}</span>
              <span className="muted">
                {chosen === t.id ? "골랐음" : st.status === "waiting" ? "허락 대기" : busy ? "작업 중" : st.status === "error" ? "오류" : `파일 ${files}개`}
              </span>
              {busy && <LoaderCircle size={12} className="spin" aria-hidden="true" />}
            </button>
          );
        })}
        <span className="spacer" />
        {!chosen && (
          <button
            type="button"
            className="primary small"
            disabled={choosing || task.session.busy || !task.session.state.changes.length}
            title={anyBusy ? "아직 작업 중인 후보가 있어요. 고르면 나머지는 멈추고 지워져요." : "이 결과를 원래 폴더로 가져오고, 다른 후보의 작업 공간은 지워요"}
            onClick={choose}
          >
            {choosing ? "가져오는 중…" : "이 결과로 결정"}
          </button>
        )}
      </div>
      {chosen && (
        <div className="muted compare-note">
          {chosen === task.id ? "이 결과를 골라서 원래 폴더로 가져왔어요." : "다른 후보를 골랐어요. 이 후보의 작업 공간은 지웠어요."}
        </div>
      )}
    </div>
  );
}

type UserItem = Extract<Item, { kind: "user" }>;

/** A request, with the way back to the folder as it was just before it. */
function UserMessage({ item, session, busy }: { item: UserItem; session: AgentSession; busy: boolean }) {
  const [confirm, setConfirm] = useState(false);
  const [working, setWorking] = useState(false);
  return (
    <div className="msg-user-wrap">
      <div className="msg-user">{item.text}</div>
      {item.checkpoint && (
        <button
          type="button"
          className={"rewind-button" + (confirm ? " confirm" : "")}
          disabled={busy || working}
          title="이 메시지를 보내기 직전의 파일 상태로 되돌려요. 대화는 그대로 남아요."
          onBlur={() => setConfirm(false)}
          onClick={async () => {
            if (!confirm) return setConfirm(true);
            setConfirm(false);
            setWorking(true);
            try {
              await session.rewind({ itemId: item.id });
            } finally {
              setWorking(false);
            }
          }}
        >
          <Undo2 size={12} aria-hidden="true" /> {working ? "되돌리는 중…" : confirm ? "이후 바뀐 파일을 모두 되돌릴까요?" : "이 시점으로 되돌리기"}
        </button>
      )}
    </div>
  );
}

/**
 * A task. "full" is the wide tab: conversation with the diff beside it. "panel" is the narrow
 * right-side chat: conversation only, and a changed file opens for review elsewhere. "review" is
 * that elsewhere: the changed files and the diff, without the conversation.
 */
/**
 * The task's Pado browser. The page itself is a native view Pado places over `host`, so this
 * keeps it on the spot (and hides it when the pane is not on screen, e.g. another tab is open).
 */
function BrowserPane({ session, busy, onClose }: { session: AgentSession; busy: boolean; onClose: () => void }) {
  const space = session.space!.id;
  const host = useRef<HTMLDivElement>(null);
  const [url, setUrl] = useState("");
  const [typed, setTyped] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    let last = "";
    // Moves without a size change (a side panel opening) don't reach a ResizeObserver; check often.
    const place = () => {
      const el = host.current;
      if (!alive || !el) return;
      const r = el.getBoundingClientRect();
      const key = el.offsetParent && r.width > 0 && r.height > 0 ? `${r.left},${r.top},${r.width},${r.height}` : "hidden";
      if (key === last) return;
      last = key;
      (key === "hidden" ? browserIpc.hide(space) : browserIpc.show(space, r.left, r.top, r.width, r.height)).catch((e) => setError(String(e)));
    };
    let timer = 0;
    session.openSpace().then(() => {
      if (!alive) return;
      place();
      timer = window.setInterval(place, 250);
      browserIpc.url(space).then((u) => alive && u && setUrl(u), () => {});
    }, (e) => setError(String(e)));
    const off = browserIpc.onUrl((s, u, isLoading) => {
      if (s !== space) return;
      setUrl(u);
      setLoading(isLoading);
    });
    return () => {
      alive = false;
      window.clearInterval(timer);
      off.then((f) => f());
      void browserIpc.hide(space).catch(() => {});
    };
  }, [space, session]);

  const go = (target: string) => {
    setError(null);
    setTyped(null);
    browserIpc.navigate(space, target).catch((e) => setError(String(e)));
  };

  return (
    <div className="browser-pane">
      <div className="browser-bar">
        <AgentAvatar id={session.agentId} size={18} />
        <button type="button" className="icon-button" aria-label="뒤로" title="뒤로" onClick={() => void browserIpc.go(space, "back")}><ArrowLeft size={14} /></button>
        <button type="button" className="icon-button" aria-label="앞으로" title="앞으로" onClick={() => void browserIpc.go(space, "forward")}><ArrowRight size={14} /></button>
        <button type="button" className="icon-button" aria-label="새로 고침" title="새로 고침" onClick={() => void browserIpc.go(space, "reload")}>
          <RotateCw size={13} className={loading ? "spin" : ""} />
        </button>
        <form
          className="browser-address"
          onSubmit={(e) => {
            e.preventDefault();
            if (typed?.trim()) go(typed);
          }}
        >
          <input
            value={typed ?? (url === "about:blank" ? "" : url)}
            onChange={(e) => setTyped(e.target.value)}
            onFocus={(e) => e.target.select()}
            onBlur={() => setTyped(null)}
            placeholder="주소 입력 (예: localhost:5173)"
            spellCheck={false}
            aria-label="주소"
          />
        </form>
        {busy && (
          <button type="button" className="secondary browser-stop" title="에이전트 멈추기" onClick={() => session.stop()}>
            <Square size={11} aria-hidden="true" /> 멈추기
          </button>
        )}
        <button type="button" className="icon-button" aria-label="브라우저 닫기" title="닫기 (작업을 지울 때까지 페이지는 남아 있어요)" onClick={onClose}><X size={14} /></button>
      </div>
      {error && <div className="notice error browser-error">{error}</div>}
      <div className="browser-host" ref={host}>
        {!url || url === "about:blank" ? <p className="muted">이 작업 전용 브라우저예요. 개발 서버 주소를 넣거나, 에이전트가 열면 여기 보여요.</p> : null}
      </div>
    </div>
  );
}

export function TaskView({ task, store, onOpenFile, onOpenTask, layout = "full", onReview, focus }: {
  task: Task;
  store: TaskStore;
  onOpenFile: (path: string) => void;
  onOpenTask: (id: string) => void;
  layout?: "full" | "panel" | "review";
  onReview?: (path: string) => void;
  /** A file to show in the diff; `n` changes on every request so the same file can be asked for again. */
  focus?: { path: string; n: number };
}) {
  const { session } = task;
  const state = useSyncExternalStore(session.subscribe, session.getState);
  const [selected, setSelected] = useState<string | null>(focus?.path ?? null);
  // The task's terminal: started the first time it is shown, then kept running while hidden.
  const [terminal, setTerminal] = useState<"off" | "shown" | "hidden">("off");
  const [browserOpen, setBrowserOpen] = useState(false);

  useEffect(() => {
    if (focus) setSelected(focus.path);
  }, [focus?.path, focus?.n]);
  const list = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const busy = state.status === "running" || state.status === "waiting" || state.status === "starting";

  useEffect(() => {
    if (!selected && state.changes.length) setSelected(state.changes[0].path);
  }, [state.changes, selected]);

  useEffect(() => {
    const el = list.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [state.items, state.plan, state.changes, state.status]);

  // Tool calls in a row become one group; the plan goes right after the first request.
  const blocks = useMemo(() => {
    const out: ReactNode[] = [];
    let group: ToolItem[] = [];
    let planShown = false;
    const flush = (live: boolean) => {
      if (group.length) out.push(<ToolGroup key={group[0].id} tools={group} live={live} onOpenFile={onOpenFile} />);
      group = [];
    };
    for (const item of state.items) {
      if (item.kind === "tool") {
        group.push(item);
        continue;
      }
      flush(false);
      if (item.kind === "user") out.push(<UserMessage key={item.id} item={item} session={session} busy={busy} />);
      else if (item.kind === "text") out.push(<div key={item.id} className="msg-agent"><Markdown text={item.text} /></div>);
      else if (item.kind === "notice")
        out.push(
          <div key={item.id} className={`notice ${item.tone}` + (item.undo ? " with-action" : "")}>
            {item.text}
            {item.undo && (
              <button type="button" className="link-button" disabled={busy} onClick={() => session.rewind({ undo: item.undo! })}>되돌리기 취소</button>
            )}
          </div>,
        );
      else if (item.kind === "turn") out.push(<div key={item.id} className="turn-end"><span className="muted">{item.seconds}초 걸렸어요</span></div>);
      else if (item.kind === "permission")
        out.push(
          <div key={item.id} className={`permission-card ${item.state}`} role="group" aria-label="허락 요청">
            <div className="permission-head">
              <ShieldQuestionMark size={15} aria-hidden="true" />
              <span>{item.state === "pending" ? "이 작업을 해도 될까요?" : item.state === "allowed" ? "허락했어요" : "거부했어요"}</span>
            </div>
            <div className="permission-what"><ToolIcon title={item.title} /><b>{item.title}</b>{item.detail && <code>{item.detail}</code>}</div>
            {item.state === "pending" && (
              <div className="permission-actions">
                <button type="button" className="primary" onClick={() => session.respond(item.id, true)}>허락</button>
                {item.canAllowEdits && <button type="button" className="secondary" onClick={() => session.respond(item.id, true, true)}>이번 작업에선 수정 모두 허락</button>}
                <button type="button" className="secondary" onClick={() => session.respond(item.id, false)}>거부</button>
              </div>
            )}
          </div>,
        );
      if (item.kind === "user" && !planShown && state.plan?.length) {
        out.push(<PlanCard key="plan" plan={state.plan} />);
        planShown = true;
      }
    }
    flush(busy);
    return out;
  }, [state.items, state.plan, busy, session, onOpenFile]);

  const change = state.changes.find((c) => c.path === selected);
  // Once its copy is deleted, the task's files are gone; only the conversation remains.
  const gone = task.worktree?.state === "removed";
  const hasChanges = state.changes.length > 0 && !gone;
  const showBrowser = layout === "full" && browserOpen && !gone && !!session.space;
  const showDiff = layout === "full" && hasChanges && !showBrowser;
  const select = layout === "panel" && onReview
    ? (p: string) => {
        setSelected(p);
        onReview(p);
      }
    : setSelected;

  if (layout === "review")
    return (
      <div className="task-view review">
        <div className="review-list">
          {hasChanges ? (
            <ChangesCard changes={state.changes} selected={selected} onSelect={setSelected} onAcceptAll={() => session.acceptAll()} onRevertAll={() => void session.revertAll()} />
          ) : (
            <p className="muted">{gone ? "작업 공간을 지워서 볼 변경이 없어요." : "검토할 변경이 없어요."}</p>
          )}
        </div>
        {hasChanges && change && <DiffPane session={session} change={change} onOpenFile={onOpenFile} />}
      </div>
    );

  return (
    <div className={"task-view" + (layout === "panel" ? " in-panel" : "")}>
      <div className={"task-pane" + (showDiff || showBrowser ? " with-diff" : "")}>
        <div className="task-head">
          <AgentAvatar id={session.agentId} />
          <span className="task-agent">{session.label}{state.model ? ` · ${state.model}` : ""}</span>
          {state.usage?.fiveHour !== undefined && <span className="muted">5시간 {Math.round(state.usage.fiveHour * 100)}%</span>}
          <span className="spacer" />
          {layout === "full" && !gone && session.space && (
            <button
              type="button"
              className="icon-button"
              aria-pressed={browserOpen}
              title="이 작업의 Pado 브라우저"
              onClick={() => setBrowserOpen((o) => !o)}
            >
              <Globe size={14} aria-hidden="true" />
              <span className="sr-only">작업 브라우저</span>
            </button>
          )}
          {layout === "full" && !gone && session.space && (
            <button
              type="button"
              className="icon-button"
              aria-pressed={terminal === "shown"}
              title={task.worktree ? "이 작업의 복사본에서 여는 터미널" : "이 작업의 터미널"}
              onClick={() => setTerminal((t) => (t === "shown" ? "hidden" : "shown"))}
            >
              <SquareTerminal size={14} aria-hidden="true" />
              <span className="sr-only">작업 터미널</span>
            </button>
          )}
          <span className={`task-badge ${state.status === "waiting" ? "warn" : busy ? "run" : ""}`}>
            {state.status === "waiting" ? "허락 대기" : busy ? "작업 중" : state.status === "error" ? "오류" : "대기"}
          </span>
        </div>
        {task.compare && <CompareBar task={task} store={store} onOpenTask={onOpenTask} />}
        {/* Until a candidate is chosen, its copy is settled by the comparison, not by hand. */}
        {task.worktree && (!task.compare || task.compare.chosen) && <WorktreeBar task={task} store={store} busy={busy} />}
        <div
          className="chat-list"
          ref={list}
          onScroll={(e) => {
            const el = e.currentTarget;
            stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
          }}
        >
          {blocks}
          {busy && state.status !== "waiting" && (
            <div className="working"><LoaderCircle size={14} className="spin" aria-hidden="true" /> {state.status === "starting" ? "시작하는 중…" : "작업 중…"}</div>
          )}
          {hasChanges && (
            <ChangesCard changes={state.changes} selected={layout === "panel" ? null : selected} onSelect={select} onAcceptAll={() => session.acceptAll()} onRevertAll={() => void session.revertAll()} />
          )}
        </div>
        {/* Runs in the task's folder (its own copy, when it has one) and closes with the task. */}
        {terminal !== "off" && !gone && session.space && (
          <div className="task-terminal" hidden={terminal === "hidden"}>
            <div className="task-terminal-head">
              <span className="muted small">터미널 · {task.worktree ? "이 작업의 복사본" : "열린 폴더"}</span>
              <span className="spacer" />
              <button type="button" className="icon-button" aria-label="터미널 숨기기" title="숨기기 (계속 실행돼요)" onClick={() => setTerminal("hidden")}>
                <ChevronDown size={14} />
              </button>
              <button type="button" className="icon-button" aria-label="터미널 닫기" title="닫기 (실행 중인 것도 끝나요)" onClick={() => setTerminal("off")}>
                <X size={14} />
              </button>
            </div>
            <Terminal space={session.space.id} prepare={() => session.openSpace()} />
          </div>
        )}
        {!gone && <Composer session={session} state={state} />}
      </div>
      {showDiff && change && <DiffPane session={session} change={change} onOpenFile={onOpenFile} />}
      {showBrowser && <BrowserPane session={session} busy={busy} onClose={() => setBrowserOpen(false)} />}
    </div>
  );
}
