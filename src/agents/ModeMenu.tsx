import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, ListChecks, ScanEye, Zap, type LucideIcon } from "lucide-react";

/** How carefully the agent works: whether it asks before changing files. */
export type PermissionMode = "quick" | "plan" | "plan-only";

export interface ModeItem<T extends string = string> {
  id: T;
  label: string;
  hint?: string;
  icon?: LucideIcon;
}

export const PERMISSION_MODES: ModeItem<PermissionMode>[] = [
  { id: "quick", label: "빠른 수정", hint: "묻지 않고 바로 고쳐요", icon: Zap },
  { id: "plan", label: "계획 후 구현", hint: "계획을 보여 주고, 바꾸기 전에 물어요", icon: ListChecks },
  { id: "plan-only", label: "계획만", hint: "파일은 바꾸지 않아요", icon: ScanEye },
];

/** The next mode, for Shift+Tab in the composer. */
export const nextMode = (m: PermissionMode) => PERMISSION_MODES[(PERMISSION_MODES.findIndex((x) => x.id === m) + 1) % PERMISSION_MODES.length].id;

/** A ghost chip showing the current mode; opens a small menu of the modes. */
export function ModeMenu<T extends string>({ items, mode, onChange, placement = "up", disabled, cycleHint = true }: {
  items: ModeItem<T>[];
  mode: T;
  onChange: (m: T) => void;
  placement?: "up" | "down";
  disabled?: boolean;
  /** Whether Shift+Tab cycles these modes where the menu is used. */
  cycleHint?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const current = items.find((m) => m.id === mode) ?? items[0];
  const Icon = current?.icon ?? ListChecks;

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  return (
    <div className="mode-menu" ref={box}>
      <button
        type="button"
        className="tool-chip mode-chip"
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        title={[current ? [current.label, current.hint].filter(Boolean).join(": ") : "", cycleHint ? "(Shift+Tab으로 바꾸기)" : ""].filter(Boolean).join(" ")}
        onClick={() => setOpen((o) => !o)}
      >
        <Icon size={14} aria-hidden="true" />
        <span className="tool-chip-label">{current?.label}</span>
        <ChevronDown size={12} aria-hidden="true" className="tool-chip-caret" />
      </button>
      {open && (
        <div className={`mode-pop ${placement}`} role="menu" onKeyDown={(e) => e.key === "Escape" && setOpen(false)}>
          {items.map((m) => {
            const ItemIcon = m.icon ?? ListChecks;
            return (
              <button
                type="button"
                role="menuitemradio"
                aria-checked={m.id === mode}
                key={m.id}
                className={"mode-item" + (m.id === mode ? " on" : "")}
                autoFocus={m.id === mode}
                onClick={() => {
                  onChange(m.id);
                  setOpen(false);
                }}
              >
                <ItemIcon size={15} aria-hidden="true" />
                <span className="mode-item-text">
                  <b>{m.label}</b>
                  {m.hint && <span>{m.hint}</span>}
                </span>
                {m.id === mode && <Check size={14} aria-hidden="true" />}
              </button>
            );
          })}
          {cycleHint && <div className="mode-foot">Shift+Tab으로 바꿀 수 있어요</div>}
        </div>
      )}
    </div>
  );
}
