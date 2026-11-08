// The verification gate's questions for one task: a risky browser action the agent is waiting on.
// The agent's tool call is held in Pado's relay until one of these is answered (src-tauri/src/gate.rs).
import { useEffect, useState } from "react";
import { OctagonAlert, ShieldAlert } from "lucide-react";
import { gate, type GateReport } from "../lib/ipc";

export function GateCards({ space }: { space: string }) {
  const [asks, setAsks] = useState<GateReport[]>([]);
  useEffect(() => {
    let alive = true;
    gate.pending(space).then((list) => alive && setAsks(list), () => {});
    const offAsk = gate.onAsk((r) => r.space === space && setAsks((a) => (a.some((x) => x.id === r.id) ? a : [...a, r])));
    const offDone = gate.onDone((id) => setAsks((a) => a.filter((x) => x.id !== id)));
    return () => {
      alive = false;
      offAsk.then((f) => f());
      offDone.then((f) => f());
    };
  }, [space]);

  if (!asks.length) return null;
  const answer = (r: GateReport, allow: boolean, remember = false) => {
    setAsks((a) => a.filter((x) => x.id !== r.id));
    gate.answer(r.id, allow, remember).catch(() => {});
  };
  return (
    <div className="gate-cards">
      {asks.map((r) => {
        const danger = r.findings.some((f) => f.level === "danger");
        return (
          <div key={r.id} className={"gate-card" + (danger ? " is-danger" : "")} role="alertdialog" aria-label="에이전트 동작 확인">
            <div className="gate-head">
              {danger ? <OctagonAlert size={15} aria-hidden="true" /> : <ShieldAlert size={15} aria-hidden="true" />}
              <span>{r.subject.startsWith("흐름: ") ? "저장한 흐름이 브라우저에서 이 동작을 하려고 해요" : "에이전트가 브라우저에서 이 동작을 하려고 해요"}</span>
            </div>
            <div className="gate-subject">
              <b>{r.subject}</b>
              {r.place && <code>{r.place}</code>}
            </div>
            <ul className="gate-findings">
              {r.findings.map((f, i) => (
                <li key={i} className={`lv-${f.level}`}>{f.text}</li>
              ))}
            </ul>
            <div className="permission-actions">
              <button type="button" className="primary" onClick={() => answer(r, true)}>허락</button>
              <button type="button" className="secondary" onClick={() => answer(r, true, true)}>이 작업에서 이 사이트는 다시 묻지 않기</button>
              <button type="button" className="secondary" onClick={() => answer(r, false)}>거부</button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
