import { useEffect, useState } from "react";
import { onStatusChange, retry, type ServerStatus } from "../lsp/manager";
import { SERVERS } from "../lsp/servers";
import type { CursorPosition } from "./Editor";
import { codemapState, onCodemapChange } from "../agents/codemap";
import { useSyncExternalStore } from "react";

const LABEL: Record<ServerStatus["state"], string> = {
  installing: "설치 중",
  starting: "시작 중",
  ready: "연결됨",
  missing: "설치 필요",
  error: "오류",
};

export function StatusBar({ folder, languageId, cursor, agents, onChart }: {
  folder: string | null;
  languageId: string | null;
  cursor: CursorPosition | null;
  agents: string[];
  onChart?: () => void;
}) {
  const [statuses, setStatuses] = useState<Record<string, ServerStatus>>({});
  const codemap = useSyncExternalStore(onCodemapChange, codemapState);

  useEffect(() => {
    const off = onStatusChange(setStatuses);
    return () => void off();
  }, []);

  return (
    <footer className="statusbar">
      {folder && <span>{folder}</span>}
      {SERVERS.filter((s) => statuses[s.id]).map((s) => {
        const st = statuses[s.id];
        const detail = st.state === "missing" ? st.hint : st.state === "error" ? st.message : "";
        const canRetry = st.state === "error" || st.state === "missing";
        return (
          <button
            type="button"
            key={s.id}
            className={`status-server ${st.state}`}
            title={(detail || `${s.name} 언어 서버`) + (canRetry ? " · 눌러서 다시 시도" : "")}
            onClick={() => canRetry && retry(s.id)}
            disabled={!canRetry}
          >
            <span className="status-dot" aria-hidden="true" />
            {s.name} {LABEL[st.state]}
          </button>
        );
      })}
      {codemap.state !== "off" && (
        <button type="button" onClick={onChart} disabled={!onChart} aria-label="해도 열기"
          className={`status-server ${codemap.state === "ready" ? "ready" : codemap.state === "error" ? "error" : "starting"}`}
          title={codemap.state === "error" ? codemap.message : `해도: 에이전트가 길을 찾는 코드 지도예요${codemap.state === "ready" ? ` (선언 ${codemap.symbols.toLocaleString()}개)` : ""}`}
        >
          <span className="status-dot" aria-hidden="true" />
          해도 {codemap.state === "ready" ? `파일 ${codemap.files.toLocaleString()}개` : codemap.state === "indexing" ? "읽는 중" : "오류"}
        </button>
      )}
      <div className="spacer" />
      {cursor && <span>줄 {cursor.line}, 열 {cursor.column}</span>}
      {languageId && <span>{languageId}</span>}
      {agents.length > 0 && (
        <span className="status-agent">
          <span className="status-dot on" aria-hidden="true" />
          {agents.join(" · ")} 실행 중
        </span>
      )}
    </footer>
  );
}
