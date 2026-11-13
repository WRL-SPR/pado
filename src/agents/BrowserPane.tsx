// The task's Pado browser: tabs, an address bar, and the page itself, which is a native view
// Pado places over `host` (see src-tauri/src/browser.rs). Because that view is drawn above the
// page, this keeps it on the spot every frame, and steps it aside while it is not on screen or a
// Pado menu or dialog would be covered by it.
import { useEffect, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Code2, Download, Globe, KeyRound, Lock, Maximize2, Minimize2, Plus, RotateCw, Square, TriangleAlert, X } from "lucide-react";
import { browser, login, type BrowserTabs } from "../lib/ipc";
import type { AgentSession } from "./session";
import { AgentAvatar } from "./TaskView";
import { ServoPane } from "./ServoPane";
import { invoke } from "@tauri-apps/api/core";

const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';

/** Whether a Pado menu or dialog is open over this part of the screen. */
function covered(r: DOMRect, host: HTMLElement) {
  for (const el of document.querySelectorAll<HTMLElement>(OVERLAYS)) {
    if (host.contains(el) || !el.offsetParent) continue;
    const o = el.getBoundingClientRect();
    if (o.width && o.height && o.left < r.right && o.right > r.left && o.top < r.bottom && o.bottom > r.top) return true;
  }
  return false;
}

/** What the address bar shows about a page's connection. */
function security(url: string) {
  try {
    const u = new URL(url);
    if (u.protocol === "https:") return "secure";
    if (u.protocol === "http:" && /^(localhost|127\.0\.0\.1|\[::1\])$/.test(u.hostname)) return "local";
    if (u.protocol === "http:") return "insecure";
  } catch {
    // Not a URL yet.
  }
  return "none";
}

/** A site's login, lent from Pado's personal browser to this task (src-tauri/src/login.rs). */
function LendLogin({ space, url, onError }: { space: string; url: string; onError: (e: unknown) => void }) {
  const [open, setOpen] = useState(false);
  const [lent, setLent] = useState<string[]>([]);
  const [done, setDone] = useState<string | null>(null);
  const site = /^https?:\/\//.test(url) && security(url) !== "local" ? new URL(url).hostname : "";
  const refresh = () => void login.lent(space).then(setLent, onError);
  const lend = () =>
    login.lend(space, url).then((r) => {
      setDone(`${r.site} 로그인을 빌려줬어요. 페이지를 새로 고치면 로그인된 상태로 보여요.`);
      refresh();
    }, onError);

  return (
    <>
      <button
        type="button"
        className={"icon-button" + (lent.length ? " lend-on" : "")}
        aria-label="로그인 빌려주기"
        title="개인 브라우저의 로그인을 이 작업에 빌려주기"
        onClick={() => (open ? setOpen(false) : (setDone(null), refresh(), setOpen(true)))}
      >
        <KeyRound size={14} />
      </button>
      {open && (
        <div className="flow-save lend-login small" role="dialog" aria-label="로그인 빌려주기">
          <b>로그인 빌려주기</b>
          <span className="muted">
            Pado 개인 브라우저에서 로그인한 사이트를 이 작업에만 빌려줘요. 에이전트가 그 사이트에서 내 계정으로 움직일 수 있어요. 제출·결제·삭제는 매번 물어요.
          </span>
          {site ? (
            <div className="agent-setup-actions">
              <button type="button" className="secondary" onClick={() => void login.open(url).catch(onError)}>개인 브라우저에서 로그인</button>
              <button type="button" className="primary" onClick={() => void lend()}>{site} 빌려주기</button>
            </div>
          ) : (
            <span className="muted">사이트를 연 다음 빌려줄 수 있어요.</span>
          )}
          {done && <span>{done}</span>}
          {lent.length > 0 && (
            <ul className="lend-list">
              {lent.map((s) => (
                <li key={s}>
                  {s}
                  <button type="button" className="link-button" onClick={() => void login.takeBack(space, s).then(refresh, onError)}>돌려받기</button>
                </li>
              ))}
            </ul>
          )}
          <div className="agent-setup-actions">
            <button type="button" className="secondary" onClick={() => setOpen(false)}>닫기</button>
          </div>
        </div>
      )}
    </>
  );
}

export function BrowserPane(props: Omit<Parameters<typeof ChromiumBrowserPane>[0], "onServo">) {
  const [servo, setServo] = useState(false);
  const [experiment, setExperiment] = useState(false);
  useEffect(() => { let alive = true; void invoke<{ available: boolean }>("servo_info").then((info) => { if (alive) setExperiment(info.available); }).catch(() => {}); return () => { alive = false; }; }, []);
  return servo ? <ServoPane {...props} onBack={() => setServo(false)} />
    : <ChromiumBrowserPane {...props} onServo={experiment ? () => setServo(true) : undefined} />;
}

function ChromiumBrowserPane({ session, busy, full, onToggleFull, onClose, onServo }: {
  session: AgentSession;
  busy: boolean;
  /** Shown across the whole task view (the conversation is hidden). */
  full: boolean;
  onToggleFull: () => void;
  onClose: () => void;
  onServo?: () => void;
}) {
  const space = session.space!.id;
  const host = useRef<HTMLDivElement>(null);
  const address = useRef<HTMLInputElement>(null);
  const [state, setState] = useState<BrowserTabs>({ tabs: [], active: null });
  const [typed, setTyped] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [download, setDownload] = useState<{ path: string; success: boolean } | null>(null);

  const activeTab = useRef<string | null>(null);
  activeTab.current = state.active;
  const tab = state.tabs.find((t) => t.id === state.active);
  const url = tab?.url && tab.url !== "about:blank" ? tab.url : "";
  const fail = (e: unknown) => setError(String(e));

  useEffect(() => {
    let alive = true;
    let last = "";
    let frame = 0;
    const place = () => {
      const el = host.current;
      if (el) {
        const r = el.getBoundingClientRect();
        const visible = el.offsetParent && r.width > 0 && r.height > 0 && !covered(r, el);
        const key = visible ? `${r.left},${r.top},${r.width},${r.height}` : "hidden";
        if (key !== last) {
          last = key;
          (visible ? browser.show(space, r.left, r.top, r.width, r.height) : browser.hide(space)).catch(fail);
        }
      }
      if (alive) frame = requestAnimationFrame(place);
    };
    session.openSpace().then(() => {
      if (!alive) return;
      frame = requestAnimationFrame(place);
      browser.tabs(space).then((t) => alive && t && setState(t), () => {});
    }, fail);
    const offs = [
      browser.onTabs((s, t) => s === space && setState(t)),
      browser.onDownload((s, path, success) => s === space && setDownload({ path, success })),
      browser.onCommand((s, command) => {
        if (s !== space) return;
        if (command === "focus-address") {
          address.current?.focus();
          address.current?.select();
        } else if (command === "new-tab") void browser.newTab(space).catch(fail);
        else if (command === "close-tab" && activeTab.current) void browser.closeTab(space, activeTab.current).catch(fail);
        else if (command === "devtools") void browser.go(space, "devtools").catch(fail);
      }),
    ];
    return () => {
      alive = false;
      cancelAnimationFrame(frame);
      offs.forEach((p) => p.then((f) => f()));
      void browser.hide(space).catch(() => {});
    };
  }, [space, session]);

  const go = (target: string) => {
    setError(null);
    setTyped(null);
    browser.navigate(space, target).catch(fail);
  };

  const sec = security(url);

  return (
    <div className={"browser-pane" + (full ? " full" : "")}>
      <div className="browser-tabs" role="tablist" aria-label="브라우저 탭">
        {onServo && <button type="button" className="link-button" onClick={onServo} title="로컬 개발 페이지를 Servo 렌더러로 여는 실험">Servo 시험</button>}
        {state.tabs.map((t) => (
          <div key={t.id} className={"browser-tab" + (t.id === state.active ? " active" : "")} role="tab" aria-selected={t.id === state.active}>
            <button type="button" className="browser-tab-title" title={t.url} onClick={() => void browser.selectTab(space, t.id).catch(fail)}>
              {t.loading ? (
                <RotateCw size={11} className="spin" aria-hidden="true" />
              ) : t.id === state.agent ? (
                <span title="에이전트가 쓰는 탭"><AgentAvatar id={session.agentId} size={13} /></span>
              ) : (
                <Globe size={11} aria-hidden="true" />
              )}
              <span>{t.title || (t.url === "about:blank" ? "새 탭" : t.url.replace(/^https?:\/\//, ""))}</span>
            </button>
            <button type="button" className="browser-tab-close" aria-label="탭 닫기" title="탭 닫기 (Ctrl+W)" onClick={() => void browser.closeTab(space, t.id).catch(fail)}>
              <X size={11} />
            </button>
          </div>
        ))}
        <button type="button" className="icon-button" aria-label="새 탭" title="새 탭 (Ctrl+T)" onClick={() => void browser.newTab(space).catch(fail)}>
          <Plus size={13} />
        </button>
        <span className="spacer" />
        <button type="button" className="icon-button" aria-label={full ? "나란히 보기" : "크게 보기"} title={full ? "대화와 나란히 보기" : "크게 보기"} onClick={onToggleFull}>
          {full ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
        </button>
        <button type="button" className="icon-button" aria-label="브라우저 닫기" title="닫기 (작업을 지울 때까지 탭은 남아 있어요)" onClick={onClose}><X size={14} /></button>
      </div>
      <div className="browser-bar">
        <AgentAvatar id={session.agentId} size={18} />
        <button type="button" className="icon-button" aria-label="뒤로" title="뒤로 (Alt+←)" onClick={() => void browser.go(space, "back").catch(fail)}><ArrowLeft size={14} /></button>
        <button type="button" className="icon-button" aria-label="앞으로" title="앞으로 (Alt+→)" onClick={() => void browser.go(space, "forward").catch(fail)}><ArrowRight size={14} /></button>
        {tab?.loading ? (
          <button type="button" className="icon-button" aria-label="그만 읽기" title="그만 읽기" onClick={() => void browser.go(space, "stop").catch(fail)}><X size={14} /></button>
        ) : (
          <button type="button" className="icon-button" aria-label="새로 고침" title="새로 고침 (F5)" onClick={() => void browser.go(space, "reload").catch(fail)}><RotateCw size={13} /></button>
        )}
        <form
          className={`browser-address ${sec}`}
          onSubmit={(e) => {
            e.preventDefault();
            if (typed?.trim()) go(typed);
          }}
        >
          <span className="browser-security" title={sec === "secure" ? "안전한 연결 (https)" : sec === "insecure" ? "안전하지 않은 연결 (http)" : sec === "local" ? "내 컴퓨터의 서버" : ""}>
            {sec === "secure" ? <Lock size={11} /> : sec === "insecure" ? <TriangleAlert size={11} /> : null}
          </span>
          <input
            ref={address}
            value={typed ?? url}
            onChange={(e) => setTyped(e.target.value)}
            onFocus={(e) => e.target.select()}
            onBlur={() => setTyped(null)}
            onKeyDown={(e) => e.key === "Escape" && (e.currentTarget.blur(), setTyped(null))}
            placeholder="주소 입력 (예: localhost:5173)"
            spellCheck={false}
            aria-label="주소"
          />
        </form>
        <LendLogin space={space} url={url} onError={fail} />
        <button type="button" className="icon-button" aria-label="개발자 도구" title="개발자 도구 (F12)" onClick={() => void browser.go(space, "devtools").catch(fail)}><Code2 size={14} /></button>
        {busy && (
          <button type="button" className="secondary browser-stop" title="에이전트 멈추기" onClick={() => session.stop()}>
            <Square size={11} aria-hidden="true" /> 멈추기
          </button>
        )}
      </div>
      <div className={"browser-progress" + (tab?.loading ? " on" : "")} aria-hidden="true" />
      {error && (
        <div className="notice error browser-note">
          {error}
          <button type="button" className="icon-button" aria-label="닫기" onClick={() => setError(null)}><X size={12} /></button>
        </div>
      )}
      {download && (
        <div className={"notice browser-note" + (download.success ? "" : " error")}>
          <Download size={12} aria-hidden="true" /> {download.success ? `내려받았어요: ${download.path.split(/[\\/]/).pop()}` : "내려받지 못했어요"}
          {download.success && <button type="button" className="link-button" onClick={() => void browser.reveal(download.path).catch(fail)}>폴더에서 보기</button>}
          <button type="button" className="icon-button" aria-label="닫기" onClick={() => setDownload(null)}><X size={12} /></button>
        </div>
      )}
      <div className="browser-host" ref={host}>
        {!url && <p className="muted">이 작업 전용 브라우저예요. 개발 서버 주소를 넣거나, 에이전트가 열면 여기 보여요.</p>}
      </div>
    </div>
  );
}
