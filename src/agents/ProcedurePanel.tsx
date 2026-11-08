// Engine 4, the procedure library (docs/procedure-library-plan.md): skills, roles and flows in one
// SKILL.md format, written and changed here, checked on every save, with every earlier version kept
// to compare and bring back, and exported into the agents' skill folders when switched on.
import { useEffect, useMemo, useState } from "react";
import { History, Plus, Trash2 } from "lucide-react";
import { gate, library, type GateFinding, type Procedure } from "../lib/ipc";
import { checkProcedure } from "./skills";
import { lineDiff } from "./updates";
import { seedRoles } from "./roles";
import { Findings } from "./Findings";

type Kind = Procedure["kind"];
const KIND: Record<Kind, string> = { skill: "스킬", role: "역할", flow: "흐름" };

const TEMPLATE: Record<Kind, (name: string) => string> = {
  skill: (n) => `---\nname: ${n}\ndescription: 언제 이 스킬을 쓰는지 한 문장으로\n---\n\n# ${n}\n\n여기에 순서와 규칙을 적어요.\n`,
  role: (n) => `---\nname: ${n}\ndescription: 역할 이름: 이 역할이 하는 일\npado-kind: role\n---\n\n# ${n}\n\n이 작업에서 당신은 …예요.\n\n- 할 것\n- 하지 않을 것\n`,
  flow: (n) =>
    `---\nname: ${n}\ndescription: 이 흐름이 하는 일과 언제 쓰는지\npado-kind: flow\n---\n\n# ${n}\n\n입력값: url\n\nflow.js를 Pado 브라우저에서 실행해요. 위험한 단계는 검증 관문이 물어요.\n`,
};
const FLOW_TEMPLATE = `// Playwright: page is the task's browser tab, input holds the values named in SKILL.md.\nexport default async function run(page, input) {\n  await page.goto(input.url);\n}\n`;

const asFindings = (files: Record<string, string>): GateFinding[] => checkProcedure(files).map((c) => ({ ...c, rule: "procedure-check" }));

export function ProcedurePanel() {
  const [list, setList] = useState<Procedure[] | null>(null);
  const [tab, setTab] = useState<Kind | "all">("all");
  const [open, setOpen] = useState<{ name: string; isNew: boolean; kind: Kind } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => library.list().then(setList, (e) => setError(String(e)));
  useEffect(() => {
    void seedRoles().catch(() => {}).then(load);
  }, []);
  const shown = (list ?? []).filter((p) => tab === "all" || p.kind === tab);

  return (
    <div className="agent-add procedure-panel">
      <h2>절차</h2>
      <p className="muted">
        스킬, 역할, 흐름을 SKILL.md 형식 하나로 모아 두는 곳이에요. 고칠 때마다 검사하고 이전 버전을 남겨서 비교하고 되돌릴 수 있어요.
        "에이전트에 내보내기"를 켜면 Claude Code, Codex, OpenCode, Antigravity가 읽는 스킬 폴더에 복사돼요. 역할은 새 작업에서 골라 써요.
      </p>
      <div className="procedure-tabs" role="tablist">
        {(["all", "skill", "role", "flow"] as const).map((k) => (
          <button key={k} type="button" role="tab" aria-selected={tab === k} className={tab === k ? "active" : ""} onClick={() => setTab(k)}>
            {k === "all" ? "전체" : KIND[k]}
          </button>
        ))}
        <span className="spacer" />
        <NewButton onCreate={(name, kind) => setOpen({ name, isNew: true, kind })} taken={(n) => (list ?? []).some((p) => p.name === n)} />
      </div>
      {error && <p className="skills-error" role="alert">{error}</p>}
      {open && (
        <Editor
          key={open.name + open.isNew}
          name={open.name}
          kind={open.kind}
          isNew={open.isNew}
          info={(list ?? []).find((p) => p.name === open.name)}
          onClose={() => setOpen(null)}
          onChanged={load}
        />
      )}
      {list === null ? (
        <p className="muted small">불러오는 중…</p>
      ) : shown.length === 0 ? (
        <p className="muted small">아직 없어요.</p>
      ) : (
        <ul className="procedure-list">
          {shown.map((p) => (
            <li key={p.name}>
              <button type="button" className={"procedure-row" + (open?.name === p.name ? " active" : "")} onClick={() => setOpen({ name: p.name, isNew: false, kind: p.kind })}>
                <span className="memory-kind">{KIND[p.kind]}</span>
                <b>{p.name}</b>
                <span className="muted small procedure-desc">{p.description}</span>
                <span className="spacer" />
                <span className="muted small">v{p.versions + 1}</span>
                {p.exported && <span className="small procedure-exported">내보냄</span>}
                {p.changed_outside && <span className="small procedure-changed" title="에이전트 폴더에서 고쳐졌어요">밖에서 고침</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function NewButton({ onCreate, taken }: { onCreate: (name: string, kind: Kind) => void; taken: (name: string) => boolean }) {
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [kind, setKind] = useState<Kind>("skill");
  const ok = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/.test(name) && !taken(name);
  if (!adding) return <button type="button" className="secondary" onClick={() => setAdding(true)}><Plus size={13} aria-hidden="true" /> 새로 만들기</button>;
  return (
    <form className="procedure-new" onSubmit={(e) => { e.preventDefault(); if (ok) { onCreate(name, kind); setAdding(false); setName(""); } }}>
      <select value={kind} onChange={(e) => setKind(e.target.value as Kind)} aria-label="종류">
        {Object.entries(KIND).map(([k, l]) => <option key={k} value={k}>{l}</option>)}
      </select>
      <input value={name} onChange={(e) => setName(e.target.value)} placeholder="이름 (영문, 예: pr-review)" aria-label="이름" spellCheck={false} autoFocus />
      <button type="submit" className="secondary" disabled={!ok}>만들기</button>
      <button type="button" className="link-button small" onClick={() => setAdding(false)}>취소</button>
    </form>
  );
}

function Editor({ name, kind, isNew, info, onClose, onChanged }: { name: string; kind: Kind; isNew: boolean; info?: Procedure; onClose: () => void; onChanged: () => void }) {
  const [md, setMd] = useState<string | null>(isNew ? TEMPLATE[kind](name) : null);
  const [js, setJs] = useState<string | null>(isNew && kind === "flow" ? FLOW_TEMPLATE : null);
  const [saved, setSaved] = useState<{ md: string; js: string | null } | null>(null);
  const [versions, setVersions] = useState<number[]>([]);
  const [compare, setCompare] = useState<{ n: number; diff: string } | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [confirmRisk, setConfirmRisk] = useState(false);

  useEffect(() => {
    if (isNew) return;
    library.read(name).then((c) => {
      setMd(c.skill_md);
      setJs(c.flow_js);
      setSaved({ md: c.skill_md, js: c.flow_js });
    }, (e) => setNote(String(e)));
    library.versions(name).then(setVersions, () => {});
  }, [name, isNew]);

  const findings = useMemo(() => (md === null ? [] : asFindings({ "SKILL.md": md, ...(js !== null ? { "flow.js": js } : {}) })), [md, js]);
  const danger = findings.some((f) => f.level === "danger");
  const dirty = isNew || (saved !== null && (md !== saved.md || js !== saved.js));

  const save = async () => {
    if (md === null) return;
    if (danger && !confirmRisk) {
      setConfirmRisk(true);
      return;
    }
    setNote(null);
    try {
      const n = await library.save(name, md, js ?? undefined);
      void gate.report("procedure", `${name} 저장 (v${n + 1})`, name, null, findings).catch(() => {});
      setSaved({ md, js });
      setConfirmRisk(false);
      setVersions(await library.versions(name));
      setNote(`저장했어요 (v${n + 1}).`);
      onChanged();
    } catch (e) {
      setNote(String(e));
    }
  };

  const show = async (n: number) => {
    if (md === null) return;
    const old = await library.read(name, n);
    setCompare({ n, diff: lineDiff(old.skill_md, md) || "(SKILL.md 차이 없음)" });
  };
  const rollback = async (n: number) => {
    setNote(null);
    try {
      const v = await library.rollback(name, n);
      const c = await library.read(name);
      setMd(c.skill_md);
      setJs(c.flow_js);
      setSaved({ md: c.skill_md, js: c.flow_js });
      setVersions(await library.versions(name));
      setCompare(null);
      setNote(`v${n}을 되살려 새 버전(v${v + 1})으로 저장했어요.`);
      onChanged();
    } catch (e) {
      setNote(String(e));
    }
  };
  const exportTo = async (on: boolean, force = false) => {
    setNote(null);
    try {
      await library.exportTo(name, on, force);
      setNote(on ? "에이전트 스킬 폴더에 내보냈어요." : "에이전트 스킬 폴더에서 뺐어요.");
      onChanged();
    } catch (e) {
      setNote(String(e).includes("changed") ? "changed" : String(e));
    }
  };
  const remove = async () => {
    try {
      await library.remove(name);
      onChanged();
      onClose();
    } catch (e) {
      setNote(String(e));
    }
  };

  if (md === null) return <p className="muted small">불러오는 중…</p>;
  return (
    <div className="procedure-editor">
      <div className="procedure-editor-head">
        <span className="memory-kind">{KIND[kind]}</span>
        <b>{name}</b>
        {isNew && <span className="muted small">새로 만드는 중</span>}
        <span className="spacer" />
        <button type="button" className="link-button small" onClick={onClose}>닫기</button>
      </div>
      <label className="field">
        <span>SKILL.md</span>
        <textarea value={md} onChange={(e) => { setMd(e.target.value); setConfirmRisk(false); }} rows={14} spellCheck={false} />
      </label>
      {js !== null && (
        <label className="field">
          <span>flow.js</span>
          <textarea value={js} onChange={(e) => { setJs(e.target.value); setConfirmRisk(false); }} rows={8} spellCheck={false} />
        </label>
      )}
      <Findings findings={findings} />
      {note && note !== "changed" && <p className="muted small" role="status">{note}</p>}
      {note === "changed" && (
        <p className="small procedure-changed" role="alert">
          에이전트 스킬 폴더의 복사본이 Pado 밖에서 고쳐졌어요. 덮어쓰면 그 변경은 사라져요.{" "}
          <button type="button" className="link-button small" onClick={() => void exportTo(true, true)}>그래도 덮어쓰기</button>
        </p>
      )}
      <div className="agent-setup-actions">
        <button type="button" className="primary" disabled={!dirty} onClick={() => void save()}>
          {confirmRisk ? "위험 신호가 있지만 저장" : "저장"}
        </button>
        {!isNew && info && (
          <button type="button" className="secondary" onClick={() => void exportTo(!info.exported)}>
            {info.exported ? "에이전트에서 빼기" : "에이전트에 내보내기"}
          </button>
        )}
        {!isNew && (
          <button type="button" className="link-button small" onClick={() => void remove()}><Trash2 size={12} aria-hidden="true" /> 지우기</button>
        )}
      </div>
      {versions.length > 0 && (
        <div className="procedure-history">
          <b className="small"><History size={12} aria-hidden="true" /> 이전 버전</b>
          <ul>
            {[...versions].reverse().map((n) => (
              <li key={n}>
                <span className="small">v{n}</span>
                <button type="button" className="link-button small" onClick={() => void show(n)}>지금과 비교</button>
                <button type="button" className="link-button small" onClick={() => void rollback(n)}>이 버전으로 되돌리기</button>
              </li>
            ))}
          </ul>
          {compare && (
            <pre className="skills-patch">
              {compare.diff.split("\n").map((line, i) => (
                <span key={i} className={line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : line.startsWith("@@") ? "hunk" : ""}>{line + "\n"}</span>
              ))}
            </pre>
          )}
        </div>
      )}
    </div>
  );
}
