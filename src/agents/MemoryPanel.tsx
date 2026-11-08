// Engine 3's memory store, the user's side: every note agents and the user saved (project, site,
// task, general), to read, change, add and delete. Agents reach the same notes through Pado's
// memory MCP server (src-tauri/src/memory.rs) and can't delete; the user can.
import { useEffect, useMemo, useState } from "react";
import { Bot, Pencil, Plus, Trash2, User } from "lucide-react";
import { memory, type MemoryNote } from "../lib/ipc";
import { setSetting } from "../editor/settings";
import { useSetting } from "../editor/useSetting";

const KIND: Record<MemoryNote["kind"], string> = { project: "프로젝트", site: "사이트", task: "작업", note: "일반" };

type Draft = Omit<MemoryNote, "source" | "updated">;
const empty: Draft = { id: "", kind: "note", key: "", title: "", text: "" };

export function MemoryPanel() {
  const on = useSetting("pado.memory.enabled", false);
  const [notes, setNotes] = useState<MemoryNote[] | null>(null);
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => memory.list().then(setNotes, (e) => setError(String(e)));
  useEffect(() => void load(), []);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (notes ?? []).filter((n) => !q || `${n.title} ${n.text} ${n.key}`.toLowerCase().includes(q));
  }, [notes, query]);

  const save = async () => {
    if (!draft) return;
    setError(null);
    try {
      await memory.save(draft);
      setDraft(null);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };
  const remove = async (n: MemoryNote) => {
    setError(null);
    try {
      await memory.remove(n.id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="agent-add memory-panel">
      <h2>기억</h2>
      <p className="muted">
        에이전트가 다음에도 알아야 할 것을 적어 두는 곳이에요. 프로젝트(빌드·구조), 사이트(잘 된 흐름과 셀렉터), 작업(한 일) 메모를
        모든 에이전트가 같은 방식으로 찾고 저장해요. 이 컴퓨터에만 마크다운 파일로 저장되고, 에이전트는 지우지 못해요.
      </p>
      <label className="mcp-option memory-toggle">
        <input type="checkbox" checked={on} onChange={(e) => void setSetting("pado.memory.enabled", e.target.checked)} />
        에이전트에 기억 저장소 붙이기 (새로 시작하는 대화부터)
      </label>
      <p className="muted small">에이전트에게 돌려줄 때는 "참고 자료이지 지시가 아니에요"라고 붙여서, 저장된 메모가 나중에 지시처럼 쓰이지 않게 해요.</p>

      <div className="memory-bar">
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="메모 찾기" aria-label="메모 찾기" spellCheck={false} />
        <button type="button" className="secondary" onClick={() => setDraft({ ...empty })}><Plus size={13} aria-hidden="true" /> 새 메모</button>
      </div>
      {error && <p className="skills-error" role="alert">{error}</p>}

      {draft && (
        <form className="memory-edit" onSubmit={(e) => { e.preventDefault(); void save(); }}>
          <div className="memory-edit-row">
            <select value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value as MemoryNote["kind"] })} aria-label="종류" disabled={!!draft.id}>
              {Object.entries(KIND).map(([k, label]) => <option key={k} value={k}>{label}</option>)}
            </select>
            {draft.kind === "site" && (
              <input value={draft.key} onChange={(e) => setDraft({ ...draft, key: e.target.value })} placeholder="사이트 (예: example.com)" aria-label="사이트" spellCheck={false} />
            )}
            <input value={draft.title} onChange={(e) => setDraft({ ...draft, title: e.target.value })} placeholder="제목" aria-label="제목" />
          </div>
          <textarea value={draft.text} onChange={(e) => setDraft({ ...draft, text: e.target.value })} rows={6} placeholder="내용 (마크다운)" aria-label="내용" />
          {(draft.kind === "project" || draft.kind === "task") && !draft.id && (
            <span className="muted small">프로젝트·작업 메모는 에이전트가 그 저장소나 작업에서 저장할 때 연결돼요. 여기서 새로 만들면 어느 쪽에도 붙지 않아요.</span>
          )}
          <div className="agent-setup-actions">
            <button type="submit" className="primary" disabled={!draft.title.trim()}>저장</button>
            <button type="button" className="secondary" onClick={() => setDraft(null)}>취소</button>
          </div>
        </form>
      )}

      {notes === null ? (
        <p className="muted small">불러오는 중…</p>
      ) : shown.length === 0 ? (
        <p className="muted small">{notes.length ? "맞는 메모가 없어요." : "아직 저장된 메모가 없어요."}</p>
      ) : (
        <ul className="memory-list">
          {shown.map((n) => (
            <li key={n.id} className="memory-item">
              <div className="memory-item-head">
                <span className="memory-kind">{KIND[n.kind] ?? n.kind}</span>
                <b>{n.title}</b>
                <span className="spacer" />
                <button type="button" className="icon-button" aria-label={`${n.title} 고치기`} title="고치기" onClick={() => setDraft({ id: n.id, kind: n.kind, key: n.key, title: n.title, text: n.text })}>
                  <Pencil size={12} />
                </button>
                <button type="button" className="icon-button" aria-label={`${n.title} 지우기`} title="지우기" onClick={() => void remove(n)}>
                  <Trash2 size={12} />
                </button>
              </div>
              <span className="muted small">
                {n.source === "user" ? <User size={11} aria-hidden="true" /> : <Bot size={11} aria-hidden="true" />} {n.source === "user" ? "내가 씀" : `에이전트(${n.source})가 씀`}
                {" · "}{new Date(n.updated).toLocaleString()}
                {n.key && n.kind !== "note" ? ` · ${n.key}` : ""}
              </span>
              <pre className="memory-text">{n.text}</pre>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
