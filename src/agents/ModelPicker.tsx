import { forwardRef, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Columns2, Search, Settings2 } from "lucide-react";
import { AgentAvatar } from "./TaskView";
import { BrandLogo, makerLogo } from "../components/BrandLogo";
import { chosenLabel, recentModels, type PickGroup } from "./models";

export interface ModelPickerHandle {
  open(): void;
}

type Row = { group: PickGroup; value: string; label: string; note?: string; recent?: boolean };

/**
 * One chip (agent · model · thinking) opening a searchable list of every agent's models. With a
 * single group it picks within a running conversation; with many it also picks the agent.
 */
export const ModelPicker = forwardRef<ModelPickerHandle, {
  groups: PickGroup[];
  agentId: string;
  onPick: (group: PickGroup, value: string) => void;
  onThinking: (group: PickGroup, value: string) => void;
  onManage?: () => void;
  disabled?: boolean;
  /** Where the list opens: below the chip (new task) or above it (composer at the bottom). */
  placement?: "down" | "up";
  /** Extra line in the chip's tooltip, such as subscription usage. */
  usage?: string;
  /** Comparing: the same request goes to several agents; picking a row adds or removes its agent. */
  compare?: { on: boolean; picks: string[]; onToggle: () => void; onPick: (agentId: string) => void };
}>(function ModelPicker({ groups, agentId, onPick, onThinking, onManage, disabled, placement = "down", usage, compare }, ref) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const box = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const current = groups.find((g) => g.agentId === agentId) ?? groups[0];

  useImperativeHandle(ref, () => ({ open: () => !disabled && setOpen(true) }), [disabled]);

  // Close when clicking anywhere else.
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => {
    if (open) {
      setQuery("");
      setActive(0);
    }
  }, [open]);

  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const match = (g: PickGroup, m: { label: string; value: string; note?: string }) =>
      !q || [g.label, g.badge, m.label, m.value, m.note ?? ""].some((s) => s.toLowerCase().includes(q));
    const out: Row[] = [];
    if (!q && groups.length > 1)
      for (const r of recentModels()) {
        const g = groups.find((x) => x.agentId === r.agentId && x.ready);
        const m = g?.models.find((x) => x.value === r.value);
        if (g && m) out.push({ group: g, value: m.value, label: m.label, note: m.note, recent: true });
      }
    for (const g of groups) for (const m of g.models) if (match(g, m)) out.push({ group: g, ...m });
    return out;
  }, [groups, query]);

  const pickable = rows.filter((r) => r.group.ready);

  useEffect(() => {
    list.current?.querySelector(".mp-row.active")?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const comparing = !!compare?.on;
  const pick = (r: Row) => {
    if (!r.group.ready) return;
    onPick(r.group, r.value);
    if (comparing) compare!.onPick(r.group.agentId);
    else setOpen(false);
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      setOpen(false);
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((i) => Math.min(i + 1, pickable.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((i) => Math.max(i - 1, 0));
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
      e.preventDefault();
      const r = pickable[active];
      if (r) pick(r);
    }
  };

  // Rows grouped for display: recent first, then each agent with its header.
  const sections: { key: string; group?: PickGroup; title: string; rows: Row[] }[] = [];
  const recents = rows.filter((r) => r.recent);
  if (recents.length) sections.push({ key: "recent", title: "최근", rows: recents });
  for (const g of groups) {
    const rs = rows.filter((r) => !r.recent && r.group === g);
    if (rs.length || (!query && (g.hint || !g.ready))) sections.push({ key: g.agentId, group: g, title: g.label, rows: rs });
  }

  const thinkingGroup = current?.thinking && current.ready ? current : null;

  return (
    <div className="mp" ref={box}>
      <button
        type="button"
        className="mp-chip"
        disabled={disabled}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={[comparing ? "비교할 에이전트 고르기 (Ctrl+/)" : "모델 고르기 (Ctrl+/)", usage].filter(Boolean).join("\n")}
        onClick={() => setOpen((o) => !o)}
      >
        {comparing ? (
          <>
            <span className="mp-chip-stack">
              {compare!.picks.slice(0, 3).map((id) => <AgentAvatar key={id} id={id} size={18} />)}
            </span>
            <span className="mp-chip-agent">비교</span>
            <span className="mp-chip-model">{compare!.picks.length}개</span>
          </>
        ) : (
          <>
            {current && <AgentAvatar id={current.agentId} size={18} />}
            <span className="mp-chip-agent">{current?.label}</span>
            {current && <span className="mp-chip-model">{chosenLabel(current)}</span>}
          </>
        )}
        <ChevronDown size={13} aria-hidden="true" className="mp-chip-caret" />
      </button>
      {open && (
        <div className={`mp-pop ${placement}`} role="dialog" aria-label="모델 고르기" onKeyDown={onKey}>
          <label className="mp-search">
            <Search size={13} aria-hidden="true" />
            <span className="sr-only">모델 검색</span>
            <input
              autoFocus
              value={query}
              placeholder={groups.length > 1 ? "에이전트나 모델 검색" : "모델 검색"}
              onChange={(e) => {
                setQuery(e.target.value);
                setActive(0);
              }}
            />
          </label>
          <div className="mp-list" ref={list} role="listbox">
            {sections.map((s) => (
              <div key={s.key} className={"mp-section" + (s.group && !s.group.ready ? " off" : "")}>
                <div className="mp-head">
                  {s.group && <AgentAvatar id={s.group.agentId} size={16} />}
                  <span>{s.title}</span>
                  {s.group?.badge && <span className="mp-badge">{s.group.badge}</span>}
                  {s.group && !s.group.ready && <span className="mp-reason">{s.group.reason}</span>}
                </div>
                {s.group && !s.group.ready && onManage && (
                  <button type="button" className="mp-fix" onClick={() => { setOpen(false); onManage(); }}>
                    <Settings2 size={12} aria-hidden="true" /> 에이전트 연결에서 해결하기
                  </button>
                )}
                {s.group?.ready && s.group.hint && !s.rows.some((r) => r.value) && <p className="mp-hint">{s.group.hint}</p>}
                {s.rows.map((r) => {
                  const index = pickable.indexOf(r);
                  const selected = comparing
                    ? compare!.picks.includes(r.group.agentId) && r.value === r.group.current
                    : r.group.agentId === current?.agentId && r.value === r.group.current;
                  return (
                    <button
                      type="button"
                      role="option"
                      aria-selected={selected}
                      key={`${s.key}:${r.group.agentId}:${r.value}`}
                      className={"mp-row" + (index === active ? " active" : "") + (selected ? " selected" : "")}
                      disabled={!r.group.ready}
                      onMouseEnter={() => index >= 0 && setActive(index)}
                      onClick={() => pick(r)}
                    >
                      <span className="mp-maker">
                        <BrandLogo name={r.value ? makerLogo(`${r.value} ${r.label}`) : undefined} size={14} />
                      </span>
                      <span className="mp-label">{r.value ? r.label : "기본 모델"}</span>
                      {r.note && <span className="mp-note">{r.note}</span>}
                      {s.key === "recent" && <span className="mp-note">{r.group.label}</span>}
                      {selected && <Check size={13} aria-hidden="true" className="mp-check" />}
                    </button>
                  );
                })}
              </div>
            ))}
            {!sections.length && <p className="mp-hint">찾은 모델이 없어요.</p>}
          </div>
          {thinkingGroup && (
            <div className="mp-thinking" role="radiogroup" aria-label="생각 깊이">
              <span>생각 깊이</span>
              {thinkingGroup.thinking!.choices.map((c) => (
                <button
                  type="button"
                  role="radio"
                  key={c.value}
                  aria-checked={c.value === thinkingGroup.thinking!.current}
                  className={c.value === thinkingGroup.thinking!.current ? "on" : ""}
                  onClick={() => onThinking(thinkingGroup, c.value)}
                >
                  {c.value ? c.label : "기본"}
                </button>
              ))}
            </div>
          )}
          {compare && (
            <button type="button" className={"mp-compare" + (comparing ? " on" : "")} aria-pressed={comparing} onClick={compare.onToggle}>
              <Columns2 size={13} aria-hidden="true" />
              <span>
                <b>비교</b> 같은 일을 여러 에이전트에게 맡기고 결과를 골라요
                {comparing && <em> · {compare.picks.length}개 고름 (2~3개)</em>}
              </span>
              {comparing && <Check size={13} aria-hidden="true" />}
            </button>
          )}
          <div className="mp-foot muted">↑↓ 이동 · Enter 고르기 · Esc 닫기</div>
        </div>
      )}
    </div>
  );
});
