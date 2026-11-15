// The comparison scorecard under the compare bar: one row per candidate with what its checks
// found, how much it changed, and what it cost. The numbers come from pado-board's scoring rules
// (scoring.ts asks for them).
import { useEffect, useState } from "react";
import { fs } from "../lib/ipc";
import { count } from "./SessionBoard";
import { candidate, lineCount, scoreTable, type Column, type Score, type Table } from "./scoring";
import type { Task } from "./tasks";
import { AgentAvatar } from "./TaskView";

const decoder = new TextDecoder();
const TESTS = { pass: "통과", fail: "실패", timeout: "시간 초과", none: "실행 안 함" } as const;

/** What tells whether a candidate's files need counting again: which files, their review state, and whether it is idle. */
const signature = (t: Task) => `${t.session.busy}|${t.worktree?.state}|${t.session.state.changes.map((c) => `${c.path}:${c.status}`).join(",")}`;

/** Lines each candidate added and removed, read from its files once it stops working. */
function useLines(candidates: Task[]) {
  const [lines, setLines] = useState<Record<string, { sig: string; value: Score["lines"] }>>({});
  const sigs = candidates.map(signature).join("\n");
  useEffect(() => {
    let live = true;
    for (const t of candidates) {
      const sig = signature(t);
      // A copy that is gone can't be read; what was counted while it was there stays.
      if (t.session.busy || t.worktree?.state === "removed" || lines[t.id]?.sig === sig) continue;
      const changes = t.session.state.changes.filter((c) => c.status !== "reverted" && c.baseline !== undefined);
      void Promise.all(changes.map((c) => fs.readFile(c.path).then((b) => decoder.decode(b), () => null).then((now) => lineCount(c.baseline ?? null, now))))
        .then((all) => {
          if (live) setLines((old) => ({ ...old, [t.id]: { sig, value: all.reduce((a, b) => ({ added: a.added + b.added, removed: a.removed + b.removed }), { added: 0, removed: 0 }) } }));
        });
    }
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sigs]);
  return (id: string) => lines[id]?.value ?? null;
}

export function Scorecard({ candidates, current, chosen, onOpenTask }: { candidates: Task[]; current: string; chosen?: string; onOpenTask: (id: string) => void }) {
  const linesOf = useLines(candidates);
  // Asked again whenever what a candidate's session holds changes.
  const held = candidates.map((t) => candidate(t.session.state, linesOf(t.id)));
  const asked = JSON.stringify(held);
  const [table, setTable] = useState<{ asked: string; value: Table } | null>(null);
  useEffect(() => {
    let live = true;
    void scoreTable(held).then((value) => live && setTable({ asked, value }), () => undefined);
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [asked]);
  // Nothing is shown from a table that was made for other candidates.
  if (!table || table.value.scores.length !== candidates.length) return null;
  const scores: Score[] = table.value.scores;
  const best = table.value.leaders;
  const lead = table.value.ahead;
  const cell = (col: Column, i: number, text: React.ReactNode, tone = "") => <td className={(best[col].includes(i) ? "best " : "") + tone}>{text}</td>;

  return (
    <details className="scorecard" open>
      <summary>
        점수표
        <span className="muted">
          {scores.some((s) => s.busy)
            ? " · 아직 작업 중인 후보가 있어 숫자가 바뀔 수 있어요"
            : lead === null
              ? " · 검사로는 우열이 갈리지 않아요. 변경 내용을 보고 골라 주세요"
              : scores.filter((s) => s.files).length === 1
                ? ` · 변경을 낸 후보는 ${candidates[lead].session.label}뿐이에요`
                : ` · 검사 기준으로 ${candidates[lead].session.label}이(가) 앞서요`}
        </span>
      </summary>
      <table>
        <thead>
          <tr>
            <th scope="col">후보</th>
            <th scope="col" title="차례가 끝난 뒤 Pado가 실행한 프로젝트 테스트">테스트</th>
            <th scope="col" title="차례 검사에서 나온 위험·주의 신호 (비밀값, 지운 테스트, 새 패키지 등)">위험 신호</th>
            <th scope="col" title="다른 회사 에이전트가 변경을 읽고 남긴 것. 차례 검사 카드에서 요청해요">교차 검토</th>
            <th scope="col" title="원래 파일에 견줘 더하고 뺀 줄">바뀐 양</th>
            <th scope="col">걸린 시간</th>
            <th scope="col" title="입력 + 출력. 캐시에서 읽은 입력은 따로예요">토큰</th>
          </tr>
        </thead>
        <tbody>
          {candidates.map((t, i) => {
            const s = scores[i];
            return (
              <tr key={t.id} className={(t.id === current ? "current" : "") + (chosen === t.id ? " chosen" : "")}>
                <th scope="row">
                  <button type="button" className="link-button" onClick={() => onOpenTask(t.id)} aria-current={t.id === current ? "page" : undefined}>
                    <AgentAvatar id={t.session.agentId} size={16} /> {t.session.label}
                  </button>
                  {lead === i && <span className="scorecard-lead">앞섬</span>}
                  {s.busy && <span className="muted"> 작업 중</span>}
                  {t.session.state.status === "error" && <span className="bad"> 오류</span>}
                </th>
                {cell("tests", i, TESTS[s.tests], s.tests === "pass" ? "ok" : s.tests === "none" ? "muted" : "bad")}
                {cell("danger", i, s.danger || s.warn ? `위험 ${s.danger} · 주의 ${s.warn}` : "없음", s.danger ? "bad" : s.warn ? "warn" : "")}
                {cell("review", i, s.review ? (s.review.must || s.review.should ? `필수 ${s.review.must} · 권장 ${s.review.should}` : "문제 없음") : "안 함", s.review ? (s.review.must ? "bad" : "") : "muted")}
                {cell("lines", i, s.files ? <>파일 {s.files}개{s.lines && <> · <span className="ok">+{s.lines.added}</span> <span className="bad">−{s.lines.removed}</span></>}</> : "변경 없음", s.files ? "" : "muted")}
                {cell("seconds", i, s.seconds ? s.secondsText : "–")}
                {cell("tokens", i, s.tokens === null ? "–" : <>{count(s.tokens)}{s.cached > 0 && <span className="muted"> · 캐시 {count(s.cached)}</span>}</>, s.tokens === null ? "muted" : "")}
              </tr>
            );
          })}
        </tbody>
      </table>
      <p className="muted">굵은 칸은 그 항목에서 가장 나은 후보예요. '앞섬'은 테스트, 위험 신호, 교차 검토만 보고 정하고, 바뀐 양·시간·토큰은 참고로만 보여 줘요.</p>
    </details>
  );
}
