// A verification gate report's findings, the same way everywhere: danger and warnings first, the
// rest folded away.
import { useState } from "react";
import { ChevronDown, ChevronRight, CircleCheck } from "lucide-react";
import type { GateFinding } from "../lib/ipc";

const ORDER = { danger: 0, warn: 1, info: 2, ok: 3 } as const;

export function Findings({ findings, openQuiet = false }: { findings: GateFinding[]; openQuiet?: boolean }) {
  const [open, setOpen] = useState(openQuiet);
  const sorted = [...findings].sort((a, b) => ORDER[a.level] - ORDER[b.level]);
  const loud = sorted.filter((f) => f.level === "danger" || f.level === "warn");
  const quiet = sorted.filter((f) => f.level === "info" || f.level === "ok");
  const row = (f: GateFinding, i: number) => (
    <li key={i} className={`lv-${f.level}`}>{f.level === "ok" && <CircleCheck size={12} aria-hidden="true" />} {f.text}</li>
  );
  return (
    <div className="findings">
      {loud.length > 0 && <ul className="gate-findings">{loud.map(row)}</ul>}
      {quiet.length > 0 && (
        <>
          <button type="button" className="link-button small" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />} {loud.length ? `참고 ${quiet.length}개` : `점검 결과 ${quiet.length}개 (문제 없음)`}
          </button>
          {open && <ul className="gate-findings">{quiet.map(row)}</ul>}
        </>
      )}
    </div>
  );
}

/** Whether a report needs the user before going ahead (the gate's default policy: warnings and up). */
export const needsLook = (findings: GateFinding[]) => findings.some((f) => f.level === "warn" || f.level === "danger");
