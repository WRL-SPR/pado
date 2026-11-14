// "흐름으로 저장": a task's browser actions, as the verification gate saw them, saved to the procedure
// library as a draft flow (flow.ts) that the user then checks and changes in 절차.
import { useState } from "react";
import { Workflow } from "lucide-react";
import { gate, library } from "../lib/ipc";
import { draftFlow, type Step } from "./flow";

export function FlowSave({ space }: { space: string }) {
  const [open, setOpen] = useState<{ steps: Step[] } | null>(null);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [note, setNote] = useState<string | null>(null);

  const start = async () => {
    setNote(null);
    const steps = (await gate.steps(space).catch(() => [])) as Step[];
    if (!steps.length) {
      setNote("이 작업에서 에이전트가 브라우저로 한 동작이 아직 없어요.");
      return;
    }
    setOpen({ steps });
  };
  const ok = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(name) && description.trim().length > 0;
  const save = async () => {
    if (!open || !ok) return;
    try {
      const existing = await library.list();
      if (existing.some((p) => p.name === name)) {
        setNote("같은 이름의 절차가 이미 있어요.");
        return;
      }
      const d = await draftFlow(name, description.trim(), open.steps);
      await library.save(name, d.skillMd, d.flowJs);
      setOpen(null);
      setNote(`"${name}" 흐름을 절차에 저장했어요 (${open.steps.length}단계, 입력값 ${d.inputs.length + 1}개). 에이전트 연결 → 절차에서 확인하고 고쳐 주세요.`);
    } catch (e) {
      setNote(String(e));
    }
  };

  return (
    <>
      <button type="button" className="icon-button" aria-label="흐름으로 저장" title="이 작업의 브라우저 동작을 흐름으로 저장" onClick={() => void start()}>
        <Workflow size={14} />
      </button>
      {(open || note) && (
        <div className="flow-save" role="dialog" aria-label="흐름으로 저장">
          {open && (
            <form onSubmit={(e) => { e.preventDefault(); void save(); }}>
              <b className="small">흐름으로 저장 · {open.steps.length}단계</b>
              <input value={name} onChange={(e) => setName(e.target.value)} placeholder="이름 (영문, 예: checkout-flow)" aria-label="이름" spellCheck={false} autoFocus />
              <input value={description} onChange={(e) => setDescription(e.target.value)} placeholder="무엇을 하는 흐름인지, 언제 쓰는지" aria-label="설명" />
              <span className="muted small">비밀번호·카드 칸에 입력한 값은 녹화하지 않았어요. 실행할 때 입력값으로 받아요.</span>
              <div className="agent-setup-actions">
                <button type="submit" className="primary" disabled={!ok}>저장</button>
                <button type="button" className="secondary" onClick={() => setOpen(null)}>취소</button>
              </div>
            </form>
          )}
          {note && (
            <p className="small" role="status">
              {note} <button type="button" className="link-button small" onClick={() => setNote(null)}>닫기</button>
            </p>
          )}
        </div>
      )}
    </>
  );
}
