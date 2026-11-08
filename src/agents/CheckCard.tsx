// The verification gate's report on an agent's turn, under the turn in the conversation.
import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, CircleCheck, OctagonAlert, RefreshCw, ShieldAlert, ShieldCheck } from "lucide-react";
import type { AgentSession, Item } from "./session";

type Check = Extract<Item, { kind: "check" }>;
const ORDER = { danger: 0, warn: 1, info: 2, ok: 3 } as const;

export function CheckCard({ item, session }: { item: Check; session: AgentSession }) {
  const [open, setOpen] = useState(false);
  const [command, setCommand] = useState("");
  // The suggestion arrives after the card is first drawn (the check is still running then).
  const suggestion = item.test?.state === "ask" ? item.test.suggestion : null;
  useEffect(() => {
    if (suggestion) setCommand((c) => c || suggestion);
  }, [suggestion]);
  const [showOutput, setShowOutput] = useState(false);
  const findings = [...item.findings].sort((a, b) => ORDER[a.level] - ORDER[b.level]);
  const danger = findings.filter((f) => f.level === "danger").length;
  const warn = findings.filter((f) => f.level === "warn").length;
  const quiet = findings.filter((f) => f.level === "info" || f.level === "ok");
  const loud = findings.filter((f) => f.level === "danger" || f.level === "warn");
  const head =
    item.status === "checking" ? "바뀐 코드를 점검하는 중…"
      : danger ? `점검: 위험 ${danger}개${warn ? `, 주의 ${warn}개` : ""}`
        : warn ? `점검: 주의 ${warn}개`
          : "점검: 눈에 띄는 문제 없음";
  const Icon = item.status === "checking" ? RefreshCw : danger ? OctagonAlert : warn ? ShieldAlert : ShieldCheck;
  const t = item.test;

  return (
    <div className={"check-card" + (danger ? " is-danger" : warn ? " is-warn" : "")} role="group" aria-label="변경 점검">
      <div className="check-head">
        <Icon size={14} className={item.status === "checking" ? "spin" : ""} aria-hidden="true" />
        <span>{head}</span>
        <span className="muted small">파일 {item.files}개</span>
      </div>
      {loud.length > 0 && (
        <ul className="gate-findings">
          {loud.map((f, i) => <li key={i} className={`lv-${f.level}`}>{f.text}</li>)}
        </ul>
      )}
      {quiet.length > 0 && (
        <>
          <button type="button" className="link-button small" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />} 참고 {quiet.length}개
          </button>
          {open && (
            <ul className="gate-findings">
              {quiet.map((f, i) => <li key={i} className={`lv-${f.level}`}>{f.level === "ok" && <CircleCheck size={12} aria-hidden="true" />} {f.text}</li>)}
            </ul>
          )}
        </>
      )}
      {t?.state === "ask" && (
        <form
          className="check-tests"
          onSubmit={(e) => {
            e.preventDefault();
            if (command.trim()) void session.setCheckTests(item.id, command.trim());
          }}
        >
          <span className="small">테스트를 돌려 볼까요? 명령은 프로젝트마다 한 번 확인받고, 그다음 차례부터 저절로 돌려요.</span>
          <div className="check-tests-row">
            <input value={command} onChange={(e) => setCommand(e.target.value)} placeholder="예: npm test" spellCheck={false} aria-label="테스트 명령" />
            <button type="submit" className="secondary" disabled={!command.trim()}>이 명령으로 테스트</button>
            <button type="button" className="link-button small" onClick={() => void session.setCheckTests(item.id, null)}>테스트 안 함</button>
          </div>
        </form>
      )}
      {t?.state === "running" && <span className="muted small"><RefreshCw size={12} className="spin" aria-hidden="true" /> 테스트 실행 중…</span>}
      {t?.state === "error" && <span className="small check-error">테스트를 돌리지 못했어요: {t.message}</span>}
      {t?.state === "done" && t.output && (
        <>
          <button type="button" className="link-button small" aria-expanded={showOutput} onClick={() => setShowOutput(!showOutput)}>
            {showOutput ? <ChevronDown size={12} /> : <ChevronRight size={12} />} 테스트 출력 끝부분
          </button>
          {showOutput && <pre className="check-output">{t.output}</pre>}
        </>
      )}
      {t?.state === "done" && (
        <button type="button" className="link-button small" onClick={() => void session.runCheckTests(item.id)}>테스트 다시 돌리기</button>
      )}
      {item.status === "done" && item.review?.state !== "running" && session.reviewers(item.id).length > 0 && (
        <div className="check-review">
          {session.reviewers(item.id).map((r) => (
            <button key={r} type="button" className="link-button small" onClick={() => void session.crossReview(item.id, r)}>
              {r === "codex" ? "Codex" : "Claude Code"}에게 검토 받기{item.review?.reviewer === r && item.review.state === "done" ? " (다시)" : ""}
            </button>
          ))}
          <span className="muted small">다른 회사 에이전트가 이 변경을 읽기만 하고 의견을 줘요. 토큰을 써요.</span>
        </div>
      )}
      {item.review?.state === "running" && (
        <span className="muted small"><RefreshCw size={12} className="spin" aria-hidden="true" /> {item.review.reviewer === "codex" ? "Codex" : "Claude Code"}가 검토하는 중…</span>
      )}
      {item.review?.state === "error" && <span className="small check-error">검토하지 못했어요: {item.review.message}</span>}
    </div>
  );
}
