import { useEffect, useState } from "react";
import { Blocks, Download, LoaderCircle, Palette, Search, Trash2 } from "lucide-react";
import {
  commit, DEFAULT_THEME, listInstalled, lookup, prepare, search, setTheme, uninstall, type Installed, type Listing, type Prepared,
} from "../editor/extensions";
import { useSetting } from "../editor/useSetting";
import { gate } from "../lib/ipc";
import { Findings, needsLook } from "../agents/Findings";

function count(n: number) {
  return n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}K` : String(n);
}

function Icon({ src }: { src?: string }) {
  const [failed, setFailed] = useState(false);
  return src && !failed ? (
    <img className="ext-icon" src={src} alt="" onError={() => setFailed(true)} />
  ) : (
    <span className="ext-icon ext-icon-empty"><Blocks size={16} aria-hidden="true" /></span>
  );
}

/** Sidebar view: search Open VSX, install, remove, and pick a theme an extension brought. */
export function ExtensionsView() {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Listing[] | null>(null);
  const [installed, setInstalled] = useState<Installed[]>([]);
  const [working, setWorking] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  // Follows the setting, so a theme picked in Settings or the setup screens shows here too.
  const theme = useSetting("workbench.colorTheme", DEFAULT_THEME);

  const refresh = () => listInstalled().then(setInstalled);
  useEffect(() => void refresh(), []);

  // Search as you type, a moment after the last key.
  useEffect(() => {
    let alive = true;
    const t = setTimeout(() => {
      setResults(null);
      search(query).then(
        (r) => alive && setResults(r),
        (e) => alive && (setError(String(e.message ?? e)), setResults([])),
      );
    }, query ? 400 : 0);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [query]);

  const run = async (id: string, job: (step: (s: string) => void) => Promise<void>) => {
    setError(null);
    setWorking((w) => ({ ...w, [id]: "…" }));
    try {
      await job((s) => setWorking((w) => ({ ...w, [id]: s })));
    } catch (e: any) {
      setError(`${id}: ${e?.message ?? e}`);
    } finally {
      setWorking(({ [id]: _, ...rest }) => rest);
      await refresh();
    }
  };

  const applyTheme = (t: string) => setTheme(t);

  const isInstalled = (id: string) => installed.some((e) => e.id.toLowerCase() === id.toLowerCase());

  // The verification gate: an extension is checked before it is written. With nothing worth a look
  // it installs at once; otherwise its report waits here for the user.
  const [reviews, setReviews] = useState<Record<string, Prepared>>({});
  const log = (p: Prepared, decision: string) =>
    void gate.report("extension", `${p.item.displayName} ${p.item.version} ${decision}`, p.item.id, null, p.findings).catch(() => {});
  const get = (listing: Listing) =>
    run(listing.id, async (step) => {
      const p = await prepare(listing, step);
      if (needsLook(p.findings)) {
        setReviews((r) => ({ ...r, [listing.id]: p }));
        return;
      }
      await commit(p, step);
      log(p, "설치");
    });
  const accept = (p: Prepared) => {
    setReviews(({ [p.item.id]: _, ...rest }) => rest);
    void run(p.item.id, async (step) => {
      await commit(p, step);
      log(p, "설치(검토 후)");
    });
  };
  const decline = (p: Prepared) => {
    setReviews(({ [p.item.id]: _, ...rest }) => rest);
    log(p, "설치 안 함");
  };
  const review = (id: string) => {
    const p = reviews[id];
    if (!p) return null;
    return (
      <div className="ext-review">
        <Findings findings={p.findings} />
        <div className="permission-actions">
          <button type="button" className="secondary" onClick={() => accept(p)}>그래도 설치</button>
          <button type="button" className="link-button small" onClick={() => decline(p)}>취소</button>
        </div>
      </div>
    );
  };

  // Newer releases of installed extensions, found on request.
  const [updates, setUpdates] = useState<{ checking: boolean; found: Record<string, Listing>; note?: string }>({ checking: false, found: {} });
  const checkUpdates = async () => {
    setUpdates({ checking: true, found: {} });
    const found: Record<string, Listing> = {};
    for (const e of installed) {
      const l = await lookup(e.id).catch(() => null);
      if (l && l.version !== e.version) found[e.id] = l;
    }
    const n = Object.keys(found).length;
    setUpdates({ checking: false, found, note: n ? `새 버전이 있는 확장 ${n}개` : "모두 최신이에요." });
  };

  return (
    <div className="ext-view">
      <label className="ext-search">
        <Search size={13} aria-hidden="true" />
        <span className="sr-only">Open VSX에서 확장 찾기</span>
        <input value={query} placeholder="Open VSX에서 확장 찾기" onChange={(e) => setQuery(e.target.value)} />
      </label>
      {error && <p className="notice error ext-error">{error}</p>}

      {installed.length > 0 && (
        <section>
          <div className="task-group-label ext-installed-head">
            설치됨 {installed.length}
            <button type="button" className="link-button small" disabled={updates.checking} onClick={() => void checkUpdates()}>
              {updates.checking ? "확인하는 중…" : "업데이트 확인"}
            </button>
          </div>
          {updates.note && <p className="muted small ext-note" role="status">{updates.note}</p>}
          {installed.map((e) => (
            <div key={e.id} className="ext-row">
              <Icon src={e.icon} />
              <div className="ext-text">
                <span className="ext-name" title={e.id}>{e.displayName} <span className="muted">{e.version}</span></span>
                <span className={"ext-kind" + (e.nodeOnly ? " partial" : "")}>
                  {e.runs ? "실행 중" : e.nodeOnly ? "일부만 동작 (Node.js 확장)" : "테마·문법·스니펫"}
                </span>
                {e.themes.length > 0 && (
                  <label className="ext-theme">
                    <Palette size={12} aria-hidden="true" />
                    <span className="sr-only">색 테마</span>
                    <select value={e.themes.some((t) => t.id === theme || t.label === theme) ? theme : ""} onChange={(ev) => applyTheme(ev.target.value || DEFAULT_THEME)}>
                      <option value="">테마 적용…</option>
                      {e.themes.map((t) => <option key={t.id} value={t.label}>{t.label}</option>)}
                    </select>
                  </label>
                )}
                {updates.found[e.id] && !reviews[e.id] && (
                  <span className="ext-update small">
                    새 버전 {updates.found[e.id].version}
                    <button type="button" className="link-button small" disabled={!!working[e.id]} onClick={() => get(updates.found[e.id])}>검사하고 업데이트</button>
                  </span>
                )}
                {review(e.id)}
              </div>
              <button
                type="button"
                className="icon-button"
                title="제거"
                aria-label={`${e.displayName} 제거`}
                disabled={!!working[e.id]}
                onClick={() => run(e.id, async () => {
                  // A theme that goes away with its extension would leave the setting pointing at nothing.
                  if (e.themes.some((t) => t.id === theme || t.label === theme)) await applyTheme(DEFAULT_THEME);
                  await uninstall(e.id);
                })}
              >
                {working[e.id] ? <LoaderCircle size={13} className="spin" /> : <Trash2 size={13} />}
              </button>
            </div>
          ))}
          {theme !== DEFAULT_THEME && (
            <button type="button" className="link-button ext-reset" onClick={() => applyTheme(DEFAULT_THEME)}>기본 테마로 돌아가기</button>
          )}
        </section>
      )}

      <section>
        <div className="task-group-label">{query ? "검색 결과" : "많이 쓰는 확장"} · Open VSX</div>
        {results === null && <div className="ext-loading"><LoaderCircle size={14} className="spin" aria-hidden="true" /> 불러오는 중…</div>}
        {results?.length === 0 && <p className="muted ext-empty">찾은 확장이 없어요.</p>}
        {results?.map((r) => (
          <div key={r.id} className="ext-row">
            <Icon src={r.icon} />
            <div className="ext-text">
              <span className="ext-name" title={r.id}>{r.displayName}</span>
              <span className="ext-desc">{r.description}</span>
              <span className="muted ext-meta">{r.namespace} · {count(r.downloads)}회</span>
              {!isInstalled(r.id) && review(r.id)}
            </div>
            {isInstalled(r.id) ? (
              <span className="muted ext-done">설치됨</span>
            ) : reviews[r.id] ? null : (
              <button type="button" className="secondary ext-install" disabled={!!working[r.id]} onClick={() => get(r)}>
                {working[r.id] ? <><LoaderCircle size={12} className="spin" /> {working[r.id]}</> : <><Download size={12} /> 설치</>}
              </button>
            )}
          </div>
        ))}
      </section>
    </div>
  );
}
