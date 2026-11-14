import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, ChevronDown, ChevronRight, Info, OctagonAlert, RefreshCw, Trash2 } from "lucide-react";
import {
  findSkills, installSkill, listSkills, recommended, removeSkill, resolveRecommended, review,
  type Candidate, type Check, type FoundSkill, type InstalledSkill, type Recommended,
} from "./skills";
import { setCodemapEnabled } from "./codemap";
import { checkSkillUpdate, type SkillUpdate } from "./updates";
import { gate } from "../lib/ipc";
import { setSetting } from "../editor/settings";

type Stage =
  | { kind: "idle" }
  | { kind: "loading"; text: string }
  | { kind: "choose"; found: FoundSkill[]; picked: Set<string> }
  | { kind: "review"; items: Candidate[]; pack: boolean }
  | { kind: "error"; text: string };

const ICON = { ok: CheckCircle2, info: Info, warn: AlertTriangle, danger: OctagonAlert };

/** Skills every agent loads when a task needs them: what is installed, Pado's picks, and adding from GitHub. */
export function SkillsPanel({ root, initialAddress }: { root: string | null; initialAddress?: string }) {
  const [installed, setInstalled] = useState<InstalledSkill[] | null>(null);
  const [stage, setStage] = useState<Stage>({ kind: "idle" });
  const [address, setAddress] = useState(initialAddress ?? "");
  const [done, setDone] = useState("");

  // Pado's suggestions come from the backend (one list, shared with the native app).
  const [picks, setPicks] = useState<Recommended[]>([]);
  useEffect(() => {
    void recommended().then(setPicks, () => {});
  }, []);

  const refresh = useCallback(async () => setInstalled(await listSkills()), []);
  useEffect(() => {
    refresh();
  }, [refresh]);

  // Opened from the marketplace with a repository: fetch and check it right away.
  useEffect(() => {
    if (initialAddress) {
      setAddress(initialAddress);
      void loadAddress(initialAddress);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialAddress]);

  const fail = (e: unknown) => setStage({ kind: "error", text: e instanceof Error ? e.message : String(e) });

  const reviewAll = async (found: FoundSkill[], pack: boolean) => {
    const items: Candidate[] = [];
    for (const f of found) {
      setStage({ kind: "loading", text: `${f.name} 받아서 검사하는 중… (${items.length + 1}/${found.length})` });
      items.push(await review(f));
    }
    setStage({ kind: "review", items, pack });
  };

  const loadAddress = async (from = address) => {
    setDone("");
    try {
      setStage({ kind: "loading", text: "저장소에서 스킬을 찾는 중…" });
      const found = await findSkills(from);
      if (!found.length) return setStage({ kind: "error", text: "이 주소에서 SKILL.md가 있는 폴더를 찾지 못했어요." });
      if (found.length === 1) return await reviewAll(found, false);
      setStage({ kind: "choose", found, picked: new Set() });
    } catch (e) {
      fail(e);
    }
  };

  const loadPack = async () => {
    setDone("");
    try {
      setStage({ kind: "loading", text: "추천 스킬의 최신 버전을 확인하는 중…" });
      const found: FoundSkill[] = [];
      for (const r of await recommended()) found.push(await resolveRecommended(r));
      await reviewAll(found, true);
    } catch (e) {
      fail(e);
    }
  };

  const install = async (items: Candidate[], pack: boolean) => {
    try {
      const skipped: string[] = [];
      for (const c of items) {
        setStage({ kind: "loading", text: `${c.name} 설치하는 중…` });
        for (const folder of await installSkill(c)) skipped.push(`${c.name} (${folder})`);
        // Into the verification gate's log, with the same check the user just saw.
        void gate.report("skill", `${c.name} 설치`, c.source, null, c.checks.map((k) => ({ ...k, rule: "skill-check" }))).catch(() => {});
      }
      if (pack) {
        await setSetting("pado.review.showImpact", true);
        await setCodemapEnabled(true, root);
      }
      setStage({ kind: "idle" });
      setDone(
        `${items.length}개 설치했어요.${pack ? " 해도와 영향 범위도 켰어요." : ""}` +
          (skipped.length ? ` 같은 이름의 다른 스킬이 있어서 건너뛴 곳: ${skipped.join(", ")}` : "") +
          " 새로 시작하는 대화부터 쓰여요.",
      );
      refresh();
    } catch (e) {
      fail(e);
    }
  };

  const [updates, setUpdates] = useState<{ checking: boolean; found: Record<string, SkillUpdate>; note?: string }>({ checking: false, found: {} });

  /** Compares each Pado-installed skill with its repository's current commit. */
  const checkUpdates = async () => {
    setUpdates({ checking: true, found: {} });
    const found: Record<string, SkillUpdate> = {};
    const failed: string[] = [];
    for (const s of (installed ?? []).filter((x) => x.pado)) {
      try {
        const u = await checkSkillUpdate(s);
        if (u) found[s.name] = u;
      } catch (e) {
        failed.push(`${s.name} (${e instanceof Error ? e.message : e})`);
      }
    }
    const n = Object.keys(found).length;
    setUpdates({
      checking: false,
      found,
      note: (n ? `업데이트가 있는 스킬 ${n}개` : "모두 최신이에요.") + (failed.length ? ` 확인하지 못한 것: ${failed.join(", ")}` : ""),
    });
  };

  const busy = stage.kind === "loading";
  const installedNames = new Set((installed ?? []).map((s) => s.name));

  return (
    <div className="agent-add skills-panel">
      <h2>스킬</h2>
      <p className="muted">
        스킬은 에이전트가 필요할 때 꺼내 읽는 작업 설명서(SKILL.md)예요. 여기서 설치하면 내 컴퓨터의 공용 스킬 폴더에 들어가서,
        Claude Code, Codex, OpenCode, Antigravity가 Pado 밖에서도 함께 써요.
      </p>

      <section className="skills-pack">
        <div className="skills-pack-head">
          <b>Pado 추천 세트</b>
          <span className="spacer" />
          <button type="button" className="primary" disabled={busy} onClick={loadPack}>검토하고 설치</button>
        </div>
        <ul>
          <li><b>해도</b> <span className="muted">· 코드 지도예요. 에이전트가 grep 대신 항로와 정의, 쓰는 곳을 물어요 (MCP, Pado가 직접 만든 것)</span></li>
          <li><b>영향 범위</b> <span className="muted">· 변경 검토에서 바뀐 함수를 부르는 곳을 보여 줘요 (Pado 기본 제공)</span></li>
          {picks.map((r) => (
            <li key={r.found.name}>
              <b>{r.title}</b> <span className="muted">· {r.why}</span>
              {installedNames.has(r.found.name) && <span className="skills-tag">설치됨</span>}
            </li>
          ))}
        </ul>
        <p className="muted small">설치 전에 내용을 모두 받아 검사하고 보여 드려요. 확인하기 전에는 아무것도 저장하지 않아요.</p>
      </section>

      <form
        className="skills-add"
        onSubmit={(e) => {
          e.preventDefault();
          if (address.trim()) void loadAddress();
        }}
      >
        <label className="field">
          <span>GitHub에서 추가</span>
          <input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="예: github.com/owner/repo 또는 스킬 폴더 주소" spellCheck={false} />
        </label>
        <button type="submit" className="secondary" disabled={busy || !address.trim()}>불러오기</button>
      </form>

      {stage.kind === "loading" && <p className="muted small"><RefreshCw size={12} className="spin" aria-hidden="true" /> {stage.text}</p>}
      {stage.kind === "error" && <p className="skills-error" role="alert">{stage.text}</p>}
      {done && <p className="skills-done" role="status">{done}</p>}

      {stage.kind === "choose" && (
        <div className="skills-choose">
          <p>이 저장소에 스킬이 {stage.found.length}개 있어요. 설치할 것을 고르세요.</p>
          <ul>
            {stage.found.map((f) => (
              <li key={f.dir}>
                <label>
                  <input
                    type="checkbox"
                    checked={stage.picked.has(f.dir)}
                    onChange={(e) => {
                      const picked = new Set(stage.picked);
                      if (e.target.checked) picked.add(f.dir);
                      else picked.delete(f.dir);
                      setStage({ ...stage, picked });
                    }}
                  />
                  <b>{f.name}</b> <code className="muted">{f.dir || "/"}</code>
                </label>
              </li>
            ))}
          </ul>
          <div className="agent-setup-actions">
            <button
              type="button"
              className="primary"
              disabled={!stage.picked.size}
              onClick={() => reviewAll(stage.found.filter((f) => stage.picked.has(f.dir)), false).catch(fail)}
            >
              검사하기
            </button>
            <button type="button" className="secondary" onClick={() => setStage({ kind: "idle" })}>취소</button>
          </div>
        </div>
      )}

      {stage.kind === "review" && (
        <div className="skills-review">
          <p>설치하기 전에 확인해 주세요. 자동 검사는 흔한 위험 신호만 찾아요. 스킬 내용도 직접 읽어 보세요.</p>
          {stage.items.map((c) => <ReviewCard key={c.source} c={c} />)}
          <div className="agent-setup-actions">
            <button
              type="button"
              className="primary"
              onClick={() => install(stage.items, stage.pack)}
            >
              {stage.items.some((c) => c.checks.some((k) => k.level === "danger")) ? "위험 신호가 있지만 설치" : stage.pack ? "추천 세트 설치" : "설치"}
            </button>
            <button type="button" className="secondary" onClick={() => setStage({ kind: "idle" })}>취소</button>
          </div>
        </div>
      )}

      <div className="skills-installed-head">
        <b>설치된 스킬</b>
        <span className="spacer" />
        {updates.checking ? (
          <span className="muted small"><RefreshCw size={12} className="spin" aria-hidden="true" /> 업데이트 확인 중…</span>
        ) : (
          <button type="button" className="link-button small" disabled={busy || !installed?.some((s) => s.pado)} onClick={() => void checkUpdates()}>
            업데이트 확인
          </button>
        )}
        <button type="button" className="icon-button" aria-label="다시 읽기" title="다시 읽기" onClick={refresh}>
          <RefreshCw size={13} />
        </button>
      </div>
      {updates.note && <p className="muted small" role="status">{updates.note}</p>}
      {!installed && <p className="muted small">읽는 중…</p>}
      {installed && !installed.length && <p className="muted small">아직 설치된 스킬이 없어요.</p>}
      {installed && installed.length > 0 && (
        <ul className="mcp-list">
          {installed.map((s) => (
            <li key={s.name} className="mcp-row">
              <div className="mcp-text">
                <b>
                  {s.name} <span className="muted">· {s.pado ? "Pado가 설치함" : "직접 또는 다른 도구가 설치함"}</span>
                </b>
                {s.description && <span className="muted small skills-desc">{s.description}</span>}
                <span className="skills-agents">
                  {s.agents.map((a) => <span key={a} className="skills-tag">{a}</span>)}
                </span>
                {s.pado && <span className="muted small">출처 {s.pado.source}</span>}
                {updates.found[s.name] && (
                  <UpdateNote
                    update={updates.found[s.name]}
                    busy={busy}
                    onUpdate={() => reviewAll([updates.found[s.name].found], false).catch(fail)}
                  />
                )}
              </div>
              {s.pado && (
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`${s.name} 지우기`}
                  title="지우기"
                  onClick={async () => {
                    await removeSkill(s.name).catch(fail);
                    refresh();
                  }}
                >
                  <Trash2 size={13} />
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** A newer version of an installed skill: what changed in its folder, and updating through the check. */
function UpdateNote({ update, busy, onUpdate }: { update: SkillUpdate; busy: boolean; onUpdate: () => void }) {
  const [open, setOpen] = useState(false);
  const kind: Record<string, string> = { added: "추가", removed: "삭제", modified: "수정", renamed: "이름 바뀜" };
  return (
    <div className="skills-update">
      <span className="small">
        업데이트 있음 · {update.from.slice(0, 7)} → {update.to.slice(0, 7)} · 파일 {update.files.length}개 바뀜
      </span>
      <span className="skills-update-actions">
        <button type="button" className="link-button small" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />} 차이 보기
        </button>
        <button type="button" className="secondary" disabled={busy} onClick={onUpdate}>검사하고 업데이트</button>
      </span>
      {open && (
        <div className="skills-diff">
          {update.files.map((f) => (
            <details key={f.path} open={update.files.length <= 3}>
              <summary><code>{f.path}</code> <span className="muted small">{kind[f.status] ?? f.status}</span></summary>
              {f.patch ? (
                <pre className="skills-patch">
                  {f.patch.split("\n").map((line, i) => (
                    <span key={i} className={line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : line.startsWith("@@") ? "hunk" : ""}>{line + "\n"}</span>
                  ))}
                </pre>
              ) : (
                <p className="muted small">차이를 보여 줄 수 없는 파일이에요 (크거나 바이너리).</p>
              )}
            </details>
          ))}
        </div>
      )}
    </div>
  );
}

function ReviewCard({ c }: { c: Candidate }) {
  const [open, setOpen] = useState(false);
  const size = c.files.reduce((n, f) => n + f.size, 0);
  return (
    <article className="skills-card">
      <header>
        <b>{c.name}</b>
        <span className="muted small">파일 {c.files.length}개 · {size < 1024 ? `${size}B` : `${(size / 1024).toFixed(1)}KB`}</span>
      </header>
      {c.description && <p className="small">{c.description}</p>}
      <code className="muted small skills-source">{c.source}</code>
      <ul className="skills-checks">
        {c.checks.map((k: Check, i) => {
          const Icon = ICON[k.level];
          return (
            <li key={i} className={k.level}>
              <Icon size={13} aria-hidden="true" /> <span>{k.text}</span>
            </li>
          );
        })}
      </ul>
      <button type="button" className="link-button small" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />} SKILL.md 내용과 파일 목록 보기
      </button>
      {open && (
        <>
          <ul className="skills-files muted small">
            {c.files.map((f) => <li key={f.path}><code>{f.path}</code> {f.size}B</li>)}
          </ul>
          <pre className="skills-md">{c.skillMd}</pre>
        </>
      )}
    </article>
  );
}
