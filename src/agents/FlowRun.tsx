// "흐름 실행" (code mode): runs a saved flow from the procedure library in the task's browser with no
// AI. Pado's runner puts every step to the verification gate, so risky ones still ask (GateCards).
import { useEffect, useState } from "react";
import { Play } from "lucide-react";
import { flows, library, type FlowDone, type FlowStep, type Procedure } from "../lib/ipc";
import { flowInputs, type Draft } from "./flow";

type Run = { id: string; name: string; steps: FlowStep[]; done?: FlowDone; error?: string };

export function FlowRun({ space, prepare }: { space: string; prepare: () => Promise<unknown> }) {
  const [open, setOpen] = useState(false);
  const [list, setList] = useState<Procedure[]>([]);
  const [name, setName] = useState("");
  const [inputs, setInputs] = useState<Draft["inputs"]>([]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [run, setRun] = useState<Run | null>(null);
  const [unwatched, setUnwatched] = useState(false);

  useEffect(() => {
    const off = flows.onStep((s, id, step) => {
      if (s === space) setRun((r) => (r && r.id === id ? { ...r, steps: [...r.steps, step] } : r));
    });
    return () => void off.then((f) => f());
  }, [space]);

  const pick = async (n: string) => {
    setName(n);
    const { skill_md } = await library.read(n).catch(() => ({ skill_md: "" }));
    const found = await flowInputs(skill_md).catch(() => []);
    setInputs(found);
    setValues(Object.fromEntries(found.map((i) => [i.name, i.example ?? ""])));
  };
  const show = async () => {
    setOpen(true);
    const all = (await library.list().catch(() => [])).filter((p) => p.kind === "flow");
    setList(all);
    if (all.length && !all.some((p) => p.name === name)) void pick(all[0].name);
  };
  const running = !!run && !run.done && !run.error;
  const start = async () => {
    const id = crypto.randomUUID();
    setRun({ id, name, steps: [] });
    try {
      // Opens the task's space (not its browser); unwatched runs take a light browser of their own.
      await prepare();
      const done = await flows.run(space, name, values, id, unwatched);
      setRun((r) => (r?.id === id ? { ...r, done } : r));
    } catch (e) {
      setRun((r) => (r?.id === id ? { ...r, error: String(e) } : r));
    }
  };

  return (
    <>
      <button type="button" className="icon-button" aria-label="흐름 실행" title="저장한 흐름을 이 작업의 브라우저에서 실행" onClick={() => (open ? setOpen(false) : void show())}>
        <Play size={14} />
      </button>
      {open && (
        <div className="flow-save flow-run" role="dialog" aria-label="흐름 실행">
          {!run || !running ? (
            <form onSubmit={(e) => { e.preventDefault(); void start(); }}>
              <b className="small">흐름 실행</b>
              {list.length === 0 ? (
                <span className="muted small">저장한 흐름이 없어요. 에이전트가 브라우저로 한 일을 "흐름으로 저장"해 보세요.</span>
              ) : (
                <>
                  <select value={name} onChange={(e) => void pick(e.target.value)} aria-label="흐름">
                    {list.map((p) => <option key={p.name} value={p.name}>{p.name} — {p.description}</option>)}
                  </select>
                  {inputs.map((i) => (
                    <label key={i.name} className="flow-input small">
                      <span>{i.name}</span>
                      <input
                        type={i.secret ? "password" : "text"}
                        value={values[i.name] ?? ""}
                        onChange={(e) => setValues((v) => ({ ...v, [i.name]: e.target.value }))}
                        spellCheck={false}
                        autoComplete="off"
                      />
                    </label>
                  ))}
                  <label className="flow-check small" title="화면 밖의 가벼운 브라우저에서 실행해요. 이미지·글꼴·미디어는 받지 않고, 로그인은 없어요.">
                    <input type="checkbox" checked={unwatched} onChange={(e) => setUnwatched(e.target.checked)} />
                    <span>보지 않고 실행 (가벼운 모드)</span>
                  </label>
                  <span className="muted small">AI 없이 바로 실행해요. 위험한 단계는 관문이 물어봐요. 2분까지.</span>
                </>
              )}
              <div className="agent-setup-actions">
                <button type="submit" className="primary" disabled={!name}>실행</button>
                <button type="button" className="secondary" onClick={() => setOpen(false)}>닫기</button>
              </div>
            </form>
          ) : null}
          {run && <RunCard run={run} />}
        </div>
      )}
    </>
  );
}

function RunCard({ run }: { run: Run }) {
  const d = run.done;
  const status = run.error ? "실행하지 못했어요" : !d ? "실행 중…" : d.ok ? `끝났어요 · ${d.steps}단계` : d.refused ? "허락하지 않아 멈췄어요" : `${d.failedStep}단계에서 실패했어요`;
  return (
    <div className="flow-run-card small" role="status">
      <b>{run.name}</b> <span className={d && !d.ok ? "lv-warn" : "muted"}>{status}</span>
      <ol>
        {run.steps.map((s, i) =>
          s.type === "log" ? (
            <li key={i} className="muted flow-log">{s.text}</li>
          ) : (
            <li key={i} className={`flow-step-${s.status}`} value={s.n}>
              {s.what} {s.status === "ok" ? <span className="muted">{s.ms}ms</span> : s.status === "refused" ? "· 거절" : `· ${s.error}`}
            </li>
          ),
        )}
      </ol>
      {run.error && <p>{run.error}</p>}
      {d?.ok && d.result && <pre>{d.result}</pre>}
      {d && !d.ok && (
        <>
          <p>{d.error}</p>
          {d.snapshot && (
            <details>
              <summary>실패할 때의 화면 구조</summary>
              <pre>{d.snapshot}</pre>
            </details>
          )}
        </>
      )}
    </div>
  );
}
