import { useEffect, useMemo, useState } from "react";
import { BookOpen, ChevronDown, ChevronRight, ExternalLink, Plug2, RefreshCw, Search, Star, X } from "lucide-react";
import { tools } from "../lib/ipc";
import { addMcp, addRemoteMcp, listMcp } from "./mcp";
import { gate } from "../lib/ipc";
import { mcpFindings } from "./incoming";
import { Findings } from "./Findings";

/** A command line into its parts, honoring double quotes (as Pado's registry splits it). */
const splitLine = (line: string) => [...line.matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);
import {
  addMarketSource, commandLine, envValues, marketSources, planFor, remoteValues, removeMarketSource, searchMarket,
  type InstallPlan, type MarketItem, type PlanInput, type RemotePlan, type SearchResult,
} from "./market";

const SOURCE: Record<MarketItem["source"], string> = { registry: "공식 MCP 레지스트리", github: "GitHub", pado: "Pado 추천", market: "마켓플레이스" };

/** The marketplaces searched along with the other sources: listed, added by address, removed. */
function Sources({ onChange }: { onChange: () => void }) {
  const [open, setOpen] = useState(false);
  const [list, setList] = useState(marketSources);
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const add = async () => {
    setBusy(true);
    setError(null);
    try {
      await addMarketSource(address);
      setList(marketSources());
      setAddress("");
      onChange();
    } catch (e) {
      setError(String((e as Error)?.message ?? e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="market-sources">
      <button type="button" className="link-button small" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />} 마켓플레이스 출처 {list.length}곳
      </button>
      {open && (
        <>
          <p className="muted small">
            Claude Code 플러그인 형식(<code>.claude-plugin/marketplace.json</code>)의 GitHub 저장소예요. 여기 스킬과 MCP도 함께 찾아요.
          </p>
          <ul className="market-source-list">
            {list.map((r) => (
              <li key={r}>
                <code>{r}</code>
                <button type="button" className="icon-button" aria-label={`${r} 출처 빼기`} title="출처에서 빼기" onClick={() => {
                  removeMarketSource(r);
                  setList(marketSources());
                  onChange();
                }}>
                  <X size={12} />
                </button>
              </li>
            ))}
          </ul>
          <form className="market-search" onSubmit={(e) => { e.preventDefault(); if (address.trim()) void add(); }}>
            <label className="market-input">
              <input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="예: github.com/owner/marketplace-repo" spellCheck={false} aria-label="추가할 마켓플레이스 주소" />
            </label>
            <button type="submit" className="secondary" disabled={busy || !address.trim()}>{busy ? <RefreshCw size={13} className="spin" /> : "추가"}</button>
          </form>
          {error && <p className="skills-error small" role="alert">{error}</p>}
        </>
      )}
    </section>
  );
}
const SUGGESTED = ["github", "database", "docs", "test", "design", "security"];

/**
 * Finding skills and MCP servers in one place. A skill opens in the skills panel (downloaded and
 * checked before anything is saved); an MCP server opens an install form filled from the registry.
 */
export function MarketPanel({ onOpenSkill }: { onOpenSkill: (address: string) => void }) {
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<"all" | "skill" | "mcp">("all");
  const [onlyInstallable, setOnlyInstallable] = useState(true);
  const [result, setResult] = useState<SearchResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState<MarketItem | null>(null);

  const run = async (q = query) => {
    setBusy(true);
    setOpen(null);
    try {
      setResult(await searchMarket(q, kind));
    } finally {
      setBusy(false);
    }
  };

  // Pado's picks show before anything is typed.
  useEffect(() => {
    void run("");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kind]);

  const items = useMemo(
    () => (result?.items ?? []).filter((i) => !(onlyInstallable && i.unsupported)),
    [result, onlyInstallable],
  );
  const hidden = (result?.items.length ?? 0) - items.length;

  return (
    <div className="agent-add market-panel">
      <h2>찾아보기</h2>
      <p className="muted">
        스킬과 MCP 서버를 여러 곳에서 한 번에 찾아요: 공식 MCP 레지스트리, GitHub(agent-skills 주제), Pado 추천.
        설치 전에 내용과 정확한 명령을 보여 드리고, 버전을 고정해서 설치해요.
      </p>
      <form
        className="market-search"
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        <label className="market-input">
          <Search size={14} aria-hidden="true" />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="예: github, postgres, 문서, 테스트" aria-label="찾을 것" autoFocus />
        </label>
        <div className="segmented" role="tablist" aria-label="종류">
          {(["all", "skill", "mcp"] as const).map((k) => (
            <button key={k} type="button" role="tab" aria-selected={kind === k} className={kind === k ? "active" : ""} onClick={() => setKind(k)}>
              {k === "all" ? "전체" : k === "skill" ? "스킬" : "MCP"}
            </button>
          ))}
        </div>
        <button type="submit" className="primary" disabled={busy}>{busy ? <RefreshCw size={13} className="spin" /> : "찾기"}</button>
      </form>
      <div className="market-hints">
        {SUGGESTED.map((s) => (
          <button key={s} type="button" className="link-button small" onClick={() => { setQuery(s); void run(s); }}>{s}</button>
        ))}
        <span className="spacer" />
        <label className="small muted">
          <input type="checkbox" checked={onlyInstallable} onChange={(e) => setOnlyInstallable(e.target.checked)} /> 바로 설치할 수 있는 것만
        </label>
      </div>

      <Sources onChange={() => void run()} />

      {result?.errors.map((e) => (
        <p key={e.source} className="skills-error small" role="alert">{SOURCE[e.source]}: {e.message}</p>
      ))}

      {open ? (
        open.kind === "mcp" ? <McpInstall item={open} onClose={() => setOpen(null)} /> : null
      ) : (
        <ul className="market-list">
          {items.map((i) => (
            <li key={`${i.source}:${i.id}`} className="market-card">
              <span className="market-icon">{i.kind === "mcp" ? <Plug2 size={15} /> : <BookOpen size={15} />}</span>
              <div className="market-text">
                <b>{i.title}</b>
                {i.description && <span className="muted small market-desc">{i.description}</span>}
                <span className="market-meta small muted">
                  <span className={`market-badge ${i.source}`}>{i.market ? `${SOURCE[i.source]} · ${i.market}` : SOURCE[i.source]}</span>
                  <span>{i.kind === "mcp" ? "MCP" : "스킬"}</span>
                  {i.version && <span>v{i.version}</span>}
                  {i.stars !== undefined && <span><Star size={10} aria-hidden="true" /> {i.stars.toLocaleString()}</span>}
                  {i.license && <span>{i.license}</span>}
                  {i.updated && <span>{new Date(i.updated).toLocaleDateString("ko-KR")} 업데이트</span>}
                </span>
                {i.unsupported && <span className="small market-unsupported">{i.unsupported}</span>}
              </div>
              <div className="market-actions">
                {i.url?.startsWith("https://") && (
                  <button type="button" className="icon-button" title="내 브라우저에서 저장소 열기" aria-label={`${i.title} 저장소 열기`} onClick={() => void tools.openLink(i.url!)}>
                    <ExternalLink size={13} />
                  </button>
                )}
                <button
                  type="button"
                  className="secondary"
                  disabled={!!i.unsupported}
                  onClick={() => (i.kind === "skill" ? onOpenSkill(i.address!) : setOpen(i))}
                >
                  {i.kind === "skill" ? "검사하고 설치" : "설치 준비"}
                </button>
              </div>
            </li>
          ))}
          {result && !items.length && (
            <li className="muted small">{query.trim() ? "찾은 것이 없어요." : "찾을 것을 입력해 주세요."}{hidden > 0 && ` (바로 설치할 수 없는 ${hidden}개는 숨겼어요)`}</li>
          )}
        </ul>
      )}
    </div>
  );
}

/** A text or password field for one plan input. */
function PlanField({ i, value, onChange }: { i: PlanInput; value: string; onChange: (v: string) => void }) {
  return (
    <label className="field">
      <span>
        {i.label} {i.required ? <b className="market-required">필수</b> : <span className="muted">선택</span>}
        {i.secret && <span className="muted"> · 비밀값</span>}
      </span>
      <input type={i.secret ? "password" : "text"} value={value} onChange={(e) => onChange(e.target.value)} spellCheck={false} autoComplete="off" />
      {i.description && <span className="muted small">{i.description}</span>}
    </label>
  );
}

/** A remote (streamable HTTP) server: nothing runs on this computer; the address and headers it needs. */
function RemoteInstall({ item, plan, onClose }: { item: MarketItem; plan: RemotePlan; onClose: () => void }) {
  const [values, setValues] = useState<Record<string, string>>({});
  const [name, setName] = useState(item.title);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const already = listMcp().some((s) => s.name === name.trim());
  let address = plan.url;
  try {
    address = remoteValues(plan, values).url;
  } catch {
    // Not filled in yet; show the template.
  }

  const findings = [
    ...mcpFindings({ url: address, secrets: plan.headers.filter((h) => h.secret).map((h) => h.name) }),
    { level: "info" as const, rule: "server-version", text: "서버 쪽 버전은 제공자가 바꿀 수 있어요. Pado가 고정할 수 없어요." },
  ];

  const install = async () => {
    setError(null);
    try {
      const r = remoteValues(plan, values);
      if (await addRemoteMcp(name.trim() || item.title, r.url, r.headers, { secrets: r.secrets })) {
        setDone(true);
        void gate.report("mcp", `${name.trim() || item.title} 등록 (원격)`, r.url, null, findings).catch(() => {});
      }
    } catch (e) {
      setError(String((e as Error)?.message ?? e));
    }
  };

  return (
    <div className="market-install">
      <h3>{item.title} <span className="muted">· 원격 서버{item.version ? ` v${item.version}` : ""}</span></h3>
      {item.description && <p className="muted">{item.description}</p>}
      <Findings findings={findings} openQuiet />
      <label className="field">
        <span>이름</span>
        <input value={name} onChange={(e) => setName(e.target.value)} spellCheck={false} />
        {already && <span className="small market-unsupported">같은 이름의 서버가 이미 있어요. 다른 이름이면 함께 쓸 수 있어요.</span>}
      </label>
      {plan.inputs.map((i) => (
        <PlanField key={i.key} i={i} value={values[i.key] ?? i.value} onChange={(v) => setValues({ ...values, [i.key]: v })} />
      ))}
      <label className="field">
        <span>연결할 주소</span>
        <code className="market-command">{address}</code>
      </label>
      {error && <p className="skills-error" role="alert">{error}</p>}
      {done && <p className="skills-done" role="status">등록했어요. 새로 시작하는 대화부터 모든 에이전트에 연결돼요.</p>}
      <div className="agent-setup-actions">
        {!done && <button type="button" className="primary" onClick={() => void install()}>등록</button>}
        <button type="button" className="secondary" onClick={onClose}>{done ? "목록으로" : "취소"}</button>
      </div>
      <p className="muted small">등록을 누르면 Pado가 주소를 한 번 더 보여 주고 확인을 받아요.</p>
    </div>
  );
}

/** An MCP server's install form, filled from the registry: pinned version, the inputs it needs. */
function McpInstall({ item, onClose }: { item: MarketItem; onClose: () => void }) {
  const [plan, setPlan] = useState<InstallPlan | RemotePlan | Error | null>(null);
  useEffect(() => {
    let alive = true;
    planFor(item).then((p) => alive && setPlan(p), (e) => alive && setPlan(e instanceof Error ? e : new Error(String(e))));
    return () => {
      alive = false;
    };
  }, [item]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [name, setName] = useState(item.title);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [runtimeMissing, setRuntimeMissing] = useState(false);

  useEffect(() => {
    if (!plan || plan instanceof Error || "url" in plan) return;
    tools.exists(plan.runtime).then((ok) => setRuntimeMissing(!ok), () => {});
  }, [plan]);

  if (!plan) return <p className="muted small"><RefreshCw size={12} className="spin" aria-hidden="true" /> 설치 정보를 확인하는 중…</p>;
  if (plan instanceof Error)
    return (
      <div className="market-install">
        <p className="skills-error">{plan.message}</p>
        <button type="button" className="secondary" onClick={onClose}>목록으로</button>
      </div>
    );
  if ("url" in plan) return <RemoteInstall item={item} plan={plan} onClose={onClose} />;

  let preview = "";
  try {
    preview = commandLine(plan, values);
  } catch {
    preview = commandLine({ ...plan, args: plan.args.map((a) => (a.input ? { flag: a.flag, fixed: `<${plan.inputs.find((x) => x.key === a.input)?.label}>` } : a)) }, {});
  }
  const already = listMcp().some((s) => s.name === name.trim());
  const parts = splitLine(preview);
  const findings = [
    ...mcpFindings({ command: parts[0], args: parts.slice(1), secrets: plan.env.filter((e) => e.secret).map((e) => e.key) }),
    { level: "info" as const, rule: "first-run", text: `${plan.runtime === "npx" ? "npm" : "PyPI"} 패키지 ${plan.package}를 ${plan.runtime}로 처음 실행할 때 내려받아요.` },
    ...(runtimeMissing
      ? [{ level: "warn" as const, rule: "runtime", text: plan.runtime === "npx" ? "Node.js(npx)가 없어요. 에이전트 연결에서 Node.js를 먼저 설치해 주세요." : "uv(uvx)가 없어요. winget install astral-sh.uv 로 설치해 주세요." }]
      : []),
  ];

  const install = async () => {
    setError(null);
    try {
      const line = commandLine(plan, values);
      const env = envValues(plan, values);
      const secrets = plan.env.filter((e) => e.secret && env[e.key]).map((e) => e.key);
      if (await addMcp(name.trim() || item.title, line, env, { secrets })) {
        setDone(true);
        void gate.report("mcp", `${name.trim() || item.title} 등록`, line, null, findings).catch(() => {});
      }
    } catch (e) {
      setError(String((e as Error)?.message ?? e));
    }
  };

  const field = (i: { key: string; label: string; description?: string; required: boolean; secret: boolean; value: string }, key: string) => (
    <label key={key} className="field">
      <span>
        {i.label} {i.required ? <b className="market-required">필수</b> : <span className="muted">선택</span>}
        {i.secret && <span className="muted"> · 비밀값</span>}
      </span>
      <input
        type={i.secret ? "password" : "text"}
        value={values[key] ?? i.value}
        onChange={(e) => setValues({ ...values, [key]: e.target.value })}
        spellCheck={false}
        autoComplete="off"
      />
      {i.description && <span className="muted small">{i.description}</span>}
    </label>
  );

  return (
    <div className="market-install">
      <h3>{item.title} <span className="muted">· {plan.package} v{plan.version}</span></h3>
      {item.description && <p className="muted">{item.description}</p>}
      <Findings findings={findings} openQuiet />
      <label className="field">
        <span>이름</span>
        <input value={name} onChange={(e) => setName(e.target.value)} spellCheck={false} />
        {already && <span className="small market-unsupported">같은 이름의 서버가 이미 있어요. 다른 이름이면 함께 쓸 수 있어요.</span>}
      </label>
      {plan.inputs.map((i) => field(i, i.key))}
      {plan.env.map((e) => field(e, `env:${e.key}`))}
      <label className="field">
        <span>실행할 명령</span>
        <code className="market-command">{preview}</code>
      </label>
      {error && <p className="skills-error" role="alert">{error}</p>}
      {done ? (
        <p className="skills-done" role="status">등록했어요. 새로 시작하는 대화부터 모든 에이전트에 연결돼요. MCP 서버 화면에서 끄거나 지울 수 있어요.</p>
      ) : null}
      <div className="agent-setup-actions">
        {!done && <button type="button" className="primary" onClick={() => void install()}>등록</button>}
        <button type="button" className="secondary" onClick={onClose}>{done ? "목록으로" : "취소"}</button>
      </div>
      <p className="muted small">등록을 누르면 Pado가 이 명령을 한 번 더 보여 주고 확인을 받아요.</p>
    </div>
  );
}
