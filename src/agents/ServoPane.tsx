// Servo owns the pixels. This host only positions its native child window; no screenshot stream.
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AgentSession } from "./session";
import { enqueueServo } from "./servoQueue";
import "./servo.css";

export function ServoPane({ session, full, onToggleFull, onClose, onBack }: {
  session: AgentSession;
  full: boolean;
  onToggleFull: () => void;
  onClose: () => void;
  onBack: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const [typed, setTyped] = useState("about:blank");
  const [url, setUrl] = useState("about:blank");
  const [pid, setPid] = useState<number | null>(null);
  const [available, setAvailable] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const space = session.space!.id;

  useEffect(() => {
    let alive = true, frame = 0, pending = false, last = "";
    const place = async () => {
      const element = host.current;
      if (!alive) return;
      if (element && !pending) {
        const r = element.getBoundingClientRect();
        const overlay = [...document.querySelectorAll<HTMLElement>('[role="dialog"],[role="alertdialog"],[role="menu"],[role="listbox"]')].some((e) => {
          if (!e.offsetParent) return false;
          const o = e.getBoundingClientRect();
          return o.width > 0 && o.height > 0 && o.left < r.right && o.right > r.left && o.top < r.bottom && o.bottom > r.top;
        });
        const visible = !!element.offsetParent && r.width > 0 && r.height > 0 && !overlay;
        const key = visible ? `${r.x},${r.y},${r.width},${r.height}` : "hidden";
        if (key !== last) {
          last = key;
          pending = true;
          try {
            if (visible) {
              const child = await enqueueServo(space, () => invoke<number>("servo_show", { space, url, x: r.x, y: r.y, width: r.width, height: r.height }));
              if (alive) setPid(child);
            } else await enqueueServo(space, () => invoke("servo_hide", { space }));
          } catch (e) { if (alive) setError(String(e)); }
          finally { pending = false; }
        }
      }
      if (alive) frame = requestAnimationFrame(place);
    };
    invoke<{ available: boolean }>("servo_info").then(async (info) => {
      if (!alive) return;
      setAvailable(info.available);
      if (!info.available) { setError("Servo 창 내장 실험이 꺼져 있거나 실행 파일이 없어요. 현재 이 경로는 Windows에서 검증 중이에요."); return; }
      await session.openSpace();
      if (alive) frame = requestAnimationFrame(place);
    }).catch((e) => alive && setError(String(e)));
    return () => { alive = false; cancelAnimationFrame(frame); void enqueueServo(space, () => invoke("servo_stop", { space })).catch(() => {}); };
  }, [space, session, url]);

  return <div className={"browser-pane servo-pane" + (full ? " full" : "")}>
    <div className="browser-tabs">
      <b>Servo · 시험</b>
      <span className="spacer" />
      <button type="button" className="link-button" onClick={onBack}>기존 브라우저</button>
      <button type="button" className="link-button" onClick={onToggleFull}>{full ? "나란히 보기" : "크게 보기"}</button>
      <button type="button" className="link-button" onClick={onClose}>닫기</button>
    </div>
    <form className="browser-bar servo-address" onSubmit={(e) => { e.preventDefault(); setError(null); setPid(null); setUrl(typed.trim()); }}>
      <input aria-label="Servo 주소" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder="http://127.0.0.1:3000" spellCheck={false} />
      <button type="submit" className="secondary" disabled={!available}>열기</button>
    </form>
    <p className="servo-note">Windows 창 내장 실험 · 로컬 개발 페이지용 · 에이전트 자동 연결과 로그인 공유는 아직 지원하지 않아요.{pid ? ` · PID ${pid}` : ""}</p>
    {error && <div role="status" className="notice error">{error}</div>}
    <div ref={host} className="browser-host servo-host" />
  </div>;
}
