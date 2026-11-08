import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, Download, FolderOpen, GitBranch, LogIn, RefreshCw, X } from "lucide-react";
import { BODY, HEAD } from "../components/PadoMark";
import { Terminal } from "../components/Terminal";
import { AgentAvatar } from "../agents/TaskView";
import { BrandLogo } from "../components/BrandLogo";
import { STATUS_TEXT } from "../agents/NewTaskView";
import { detectAgents, type AgentInfo } from "../agents/agents";
import { setSetting, setting } from "../editor/settings";
import { PADO_INK, PADO_PAPER } from "../themes";
import ink from "../themes/pado-ink-color-theme.json";
import paper from "../themes/pado-paper-color-theme.json";
import { findSources, importExtension, importSettings, type ExtensionResult, type Source } from "./importers";
import { system } from "../lib/ipc";
import "./onboarding.css";

const STEPS = ["theme", "keys", "import", "agents", "start"] as const;
type Step = (typeof STEPS)[number];
const TITLES: Record<Step, string> = { theme: "테마", keys: "단축키", import: "가져오기", agents: "AI 에이전트", start: "시작" };

/**
 * The first-run setup: a short animated welcome, then one choice per screen. Everything chosen
 * here is an ordinary setting, so it can be changed later in Settings; Esc skips the rest.
 */
export function Onboarding({ onOpenFolder, onDone }: { onOpenFolder: (dir: string) => Promise<void>; onDone: () => void }) {
  const [step, setStep] = useState<"intro" | Step>("intro");
  const [leaving, setLeaving] = useState(false);
  const index = step === "intro" ? -1 : STEPS.indexOf(step);

  const finish = useCallback(async () => {
    await setSetting("pado.setup.done", true).catch(() => {});
    setLeaving(true);
    window.setTimeout(onDone, reducedMotion() ? 0 : 650);
  }, [onDone]);

  const next = useCallback(() => {
    if (step === "intro") setStep("theme");
    else if (index < STEPS.length - 1) setStep(STEPS[index + 1]);
    else void finish();
  }, [step, index, finish]);
  const back = () => index > 0 && setStep(STEPS[index - 1]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The welcome animation handles its own keys (any key skips it).
      if (step === "intro") return;
      const target = e.target as HTMLElement;
      if (e.key === "Escape") {
        e.preventDefault();
        void finish();
      } else if (e.key === "Enter" && !e.isComposing && !/^(INPUT|TEXTAREA|BUTTON)$/.test(target.tagName) && !target.closest(".term-host")) {
        e.preventDefault();
        next();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [step, next, finish]);

  return (
    <div className={"onboarding" + (leaving ? " leaving" : "")} role="dialog" aria-modal="true" aria-label="Pado 처음 설정">
      {step === "intro" ? (
        <Intro onDone={next} />
      ) : (
        <>
          <ol className="ob-steps" aria-label="단계">
            {STEPS.map((s, i) => (
              <li key={s} className={i < index ? "done" : i === index ? "current" : ""} aria-current={i === index ? "step" : undefined}>
                <span className="ob-step-bar" />
                <span className="ob-step-name">{TITLES[s]}</span>
              </li>
            ))}
          </ol>
          <div className="ob-body" key={step}>
            {step === "theme" && <ThemeStep />}
            {step === "keys" && <KeysStep />}
            {step === "import" && <ImportStep />}
            {step === "agents" && <AgentsStep />}
            {step === "start" && <StartStep onOpenFolder={async (dir) => { await onOpenFolder(dir); await finish(); }} />}
          </div>
          <footer className="ob-foot">
            <button type="button" className="ob-skip" onClick={() => void finish()}>건너뛰기 <kbd>Esc</kbd></button>
            <span className="spacer" />
            {index > 0 && <button type="button" className="secondary" onClick={back}>이전</button>}
            <button type="button" className="primary" onClick={next}>
              {index === STEPS.length - 1 ? "Pado 시작하기" : "다음"} <kbd className="ob-kbd">Enter</kbd>
            </button>
          </footer>
        </>
      )}
      <div className="ob-sweep" aria-hidden="true" />
    </div>
  );
}

const reducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The mark draws itself in two strokes, the seal stamps in and blinks once like a cursor. */
function Intro({ onDone }: { onDone: () => void }) {
  useEffect(() => {
    const timer = window.setTimeout(onDone, reducedMotion() ? 300 : 2100);
    const skip = () => onDone();
    window.addEventListener("pointerdown", skip);
    window.addEventListener("keydown", skip);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("pointerdown", skip);
      window.removeEventListener("keydown", skip);
    };
  }, [onDone]);
  return (
    <div className="ob-intro">
      <svg className="ob-mark" viewBox="0 0 64 64" width="132" height="132" role="img" aria-label="Pado">
        <path className="ob-stroke head" d={HEAD} pathLength={1} />
        <path className="ob-stroke body" d={BODY} pathLength={1} />
        <rect className="ob-seal" x="52.5" y="50" width="6" height="8.5" rx="1.2" />
      </svg>
      <h1 className="ob-wordmark">Pado</h1>
      <p className="ob-tagline">말로 만들고, 코드로 다듬는 에디터</p>
    </div>
  );
}

// ---------------------------------------------------------------------------- Theme

type ThemeJson = { colors: Record<string, string>; tokenColors: { scope: string[]; settings: { foreground?: string } }[] };

function token(theme: ThemeJson, scope: string) {
  return theme.tokenColors.find((t) => t.scope.includes(scope))?.settings.foreground ?? theme.colors["editor.foreground"];
}

/** A small Pado window drawn with a theme's own colors. */
function Preview({ theme }: { theme: ThemeJson }) {
  const c = theme.colors;
  const t = (s: string) => ({ color: token(theme, s) });
  return (
    <div className="ob-preview" style={{ background: c["titleBar.activeBackground"], borderColor: c["widget.border"] }}>
      <div className="ob-pv-side" style={{ background: c["sideBar.background"], color: c["sideBar.foreground"] }}>
        <i style={{ background: c["list.activeSelectionBackground"] }} />
        <i /><i /><i />
      </div>
      <div className="ob-pv-main">
        <div className="ob-pv-code" style={{ background: c["editor.background"], color: c["editor.foreground"] }}>
          <code><span style={t("keyword")}>def</span> <span style={t("entity.name.function")}>wave</span>(n):</code>
          <code>&nbsp;&nbsp;<span style={t("comment")}># 파도를 셉니다</span></code>
          <code>&nbsp;&nbsp;<span style={t("keyword")}>return</span> <span style={t("string")}>"~"</span> * <span style={t("constant.numeric")}>3</span></code>
        </div>
        <div className="ob-pv-term" style={{ background: c["terminal.background"], color: c["terminal.foreground"] }}>
          <code>$ pado <b className="ob-pv-cursor" /></code>
        </div>
      </div>
    </div>
  );
}

type ThemeChoice = "ink" | "paper" | "system";

function ThemeStep() {
  const [choice, setChoice] = useState<ThemeChoice | null>(() => {
    if (setting("window.autoDetectColorScheme", false)) return "system";
    const current = setting("workbench.colorTheme", PADO_INK);
    return current === PADO_INK ? "ink" : current === PADO_PAPER ? "paper" : null;
  });
  const pick = async (c: ThemeChoice) => {
    setChoice(c);
    await setSetting("window.autoDetectColorScheme", c === "system");
    if (c !== "system") await setSetting("workbench.colorTheme", c === "ink" ? PADO_INK : PADO_PAPER);
  };
  const cards: { id: ThemeChoice; name: string; note: string }[] = [
    { id: "ink", name: "Pado Ink", note: "먹빛 어두운 테마" },
    { id: "paper", name: "Pado Paper", note: "아이보리 밝은 테마" },
    { id: "system", name: "시스템 따라가기", note: "Windows 설정에 맞춰 바뀌어요" },
  ];
  return (
    <section className="ob-step">
      <h2>어떤 색으로 시작할까요?</h2>
      <p className="ob-lead">테마는 에디터만이 아니라 Pado 전체에 적용돼요. 나중에 설정이나 확장 기능에서 다른 테마로 바꿀 수 있어요.</p>
      <div className="ob-cards three" role="radiogroup" aria-label="테마">
        {cards.map((card) => (
          <button
            type="button"
            role="radio"
            aria-checked={choice === card.id}
            key={card.id}
            className={"ob-card" + (choice === card.id ? " on" : "")}
            onClick={() => void pick(card.id)}
          >
            {card.id === "system" ? (
              <div className="ob-split">
                <Preview theme={ink as ThemeJson} />
                <Preview theme={paper as ThemeJson} />
              </div>
            ) : (
              <Preview theme={(card.id === "ink" ? ink : paper) as ThemeJson} />
            )}
            <span className="ob-card-name">{card.name}{choice === card.id && <Check size={14} aria-hidden="true" />}</span>
            <span className="ob-card-note">{card.note}</span>
          </button>
        ))}
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------- Keys

const SHORTCUTS: [string, string][] = [
  ["Ctrl+P", "파일 빨리 열기"],
  ["Ctrl+L", "옆에서 AI와 대화"],
  ["Ctrl+Shift+L", "새 작업 맡기기"],
  ["Ctrl+/", "모델 고르기"],
  ["Ctrl+B", "사이드바 열고 닫기"],
  ["Ctrl+`", "터미널"],
  ["Ctrl+,", "설정"],
];

function KeysStep() {
  return (
    <section className="ob-step">
      <h2>단축키는 VS Code 그대로예요</h2>
      <p className="ob-lead">VS Code나 Cursor를 쓰던 손에 익은 키가 그대로 동작해요. Pado에서 새로 생긴 키만 기억하면 돼요.</p>
      <div className="ob-cards two">
        <div className="ob-card on static">
          <span className="ob-card-name">VS Code 방식 <Check size={14} aria-hidden="true" /></span>
          <ul className="ob-keys">
            {SHORTCUTS.map(([k, what], i) => (
              <li key={k} style={{ animationDelay: `${i * 45}ms` }}><kbd>{k}</kbd><span>{what}</span></li>
            ))}
          </ul>
        </div>
        <div className="ob-card static muted">
          <span className="ob-card-name">JetBrains · Vim</span>
          <span className="ob-card-note">아직 준비 중이에요. 나오면 설정의 단축키에서 고를 수 있어요.</span>
        </div>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------- Import

type Row = { key: string; label: string; detail?: string; checked: boolean; state?: "busy" | ExtensionResult | "done" | "skipped" };

function ImportStep() {
  const [sources, setSources] = useState<Source[] | null>(null);
  const [source, setSource] = useState<string | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [running, setRunning] = useState(false);
  const [summary, setSummary] = useState("");

  useEffect(() => {
    findSources().then((s) => {
      setSources(s);
      const first = s.find((x) => !x.unsupported && !x.absent) ?? s.find((x) => !x.absent);
      if (first) setSource(first.id);
    }, () => setSources([]));
  }, []);

  const current = sources?.find((s) => s.id === source) ?? null;
  useEffect(() => {
    if (!current) return setRows([]);
    const list: Row[] = [];
    if (current.settings) list.push({ key: "settings", label: "설정", detail: `${Object.keys(current.settings).length}개 항목`, checked: true });
    if (current.hasKeybindings) list.push({ key: "keys", label: "단축키 (keybindings.json)", detail: "아직 가져올 수 없어요", checked: false, state: "skipped" });
    for (const id of current.extensions) list.push({ key: `ext:${id}`, label: id, checked: true });
    setRows(list);
    setSummary("");
  }, [current]);

  const run = async () => {
    if (!current) return;
    setRunning(true);
    let installed = 0, missing = 0;
    for (const row of rows) {
      if (!row.checked || row.state === "skipped") continue;
      setRows((rs) => rs.map((r) => (r.key === row.key ? { ...r, state: "busy" } : r)));
      let state: Row["state"] = "done";
      if (row.key === "settings" && current.settings) {
        const n = await importSettings(current.settings);
        setRows((rs) => rs.map((r) => (r.key === "settings" ? { ...r, detail: `${n}개 가져옴 (테마·창 설정 등은 제외)` } : r)));
      } else if (row.key.startsWith("ext:")) {
        state = await importExtension(row.key.slice(4));
        if (state === "installed") installed++;
        if (state === "missing") missing++;
      }
      setRows((rs) => rs.map((r) => (r.key === row.key ? { ...r, state } : r)));
    }
    setRunning(false);
    setSummary(`확장 ${installed}개를 설치했어요.` + (missing ? ` ${missing}개는 Open VSX에 없어서 가져오지 못했어요.` : ""));
  };

  return (
    <section className="ob-step">
      <h2>쓰던 에디터에서 가져올까요?</h2>
      <p className="ob-lead">이 컴퓨터에서 찾은 에디터예요. VS Code 계열(VS Code, Cursor, Windsurf, Antigravity, Kiro, Trae 등)은 설정과 확장 기능을 그대로 가져와요. 확장은 Open VSX에서 받아요.</p>
      {!sources && <p className="ob-muted"><RefreshCw size={13} className="spin" aria-hidden="true" /> 찾는 중…</p>}
      {sources && !sources.some((s) => !s.absent) && <p className="ob-muted">이 컴퓨터에서 가져올 에디터를 찾지 못했어요. 이 단계는 넘어가도 돼요.</p>}
      {sources && sources.length > 0 && (
        <>
          <div className="ob-editors" role="radiogroup" aria-label="가져올 에디터">
            {sources.map((s, i) => (
              <button
                key={s.id}
                type="button"
                role="radio"
                aria-checked={s.id === source}
                className={"ob-editor" + (s.id === source ? " on" : "") + (s.unsupported ? " unsupported" : "") + (s.absent ? " absent" : "")}
                style={{ animationDelay: `${i * 50}ms` }}
                disabled={running || s.absent}
                onClick={() => setSource(s.id)}
              >
                <span className="ob-editor-logo">
                  {s.icon ? <img src={s.icon} alt="" /> : s.logo ? <BrandLogo name={s.logo} size={26} /> : <b>{s.label.charAt(0)}</b>}
                </span>
                <span className="ob-card-name">{s.label}</span>
                <span className="ob-card-note">
                  {s.absent ? "이 컴퓨터에 없음" : s.unsupported ? "아직 못 가져와요" : [s.settings && "설정", s.extensions.length && `확장 ${s.extensions.length}개`].filter(Boolean).join(" · ")}
                </span>
              </button>
            ))}
          </div>
          {current?.unsupported && <p className="ob-muted">{current.label}: {current.unsupported}</p>}
          <ul className="ob-import">
            {rows.map((r, i) => (
              <li key={r.key} style={{ animationDelay: `${Math.min(i, 12) * 35}ms` }} className={r.state ?? ""}>
                <label>
                  <input
                    type="checkbox"
                    checked={r.checked && r.state !== "skipped"}
                    disabled={running || r.state === "skipped" || !!r.state && r.state !== "busy"}
                    onChange={(e) => setRows((rs) => rs.map((x) => (x.key === r.key ? { ...x, checked: e.target.checked } : x)))}
                  />
                  <span className="ob-import-name">{r.label}</span>
                </label>
                <span className="ob-import-state">
                  {r.state === "busy" ? <RefreshCw size={12} className="spin" aria-label="진행 중" /> : r.state ? STATE_TEXT[r.state] : r.detail ?? ""}
                </span>
              </li>
            ))}
          </ul>
          <div className="ob-row">
            <button type="button" className="secondary" disabled={running || !rows.some((r) => r.checked && !r.state)} onClick={() => void run()}>
              <Download size={13} aria-hidden="true" /> 고른 것 가져오기
            </button>
            {summary && <span className="ob-ok">{summary}</span>}
          </div>
        </>
      )}
    </section>
  );
}

const STATE_TEXT: Record<string, string> = {
  done: "✓ 완료",
  installed: "✓ 설치함",
  already: "이미 있음",
  missing: "Open VSX에 없음",
  failed: "실패",
  skipped: "아직 가져올 수 없어요",
};

// ---------------------------------------------------------------------------- Agents

function AgentsStep() {
  const [agents, setAgents] = useState<AgentInfo[] | null>(null);
  const [terminal, setTerminal] = useState<{ id: string; command: string; key: number } | null>(null);
  const check = useCallback(() => {
    setAgents(null);
    detectAgents().then((a) => setAgents(a.filter((x) => x.group === "cloud")), () => setAgents([]));
  }, []);
  useEffect(check, [check]);

  return (
    <section className="ob-step">
      <h2>어떤 AI와 함께할까요?</h2>
      <p className="ob-lead">
        Pado는 각 회사의 공식 CLI로 에이전트를 실행해서, 이미 쓰는 구독을 그대로 써요. 로그인은 그 CLI가 직접 하고, Pado는 비밀번호나 키를 받거나 저장하지 않아요.
      </p>
      <div className="ob-agents">
        {(agents ?? PLACEHOLDER).map((a, i) => (
          <div key={a.id} className={"ob-agent" + (agents ? "" : " loading")} style={{ animationDelay: `${i * 60}ms` }}>
            <AgentAvatar id={a.id} size={30} />
            <div className="ob-agent-text">
              <b>{a.label}</b>
              <span>{agents ? a.note ?? a.via : "확인하는 중…"}</span>
            </div>
            {agents ? (
              <>
                <span className={`agent-chip ${a.status}`}>{STATUS_TEXT[a.status]}</span>
                {a.status === "login" && a.login && (
                  <button type="button" className="secondary small" onClick={() => setTerminal({ id: a.id, command: a.login!, key: Date.now() })}>
                    <LogIn size={12} aria-hidden="true" /> 로그인
                  </button>
                )}
                {a.status === "missing" && a.install && (
                  <button type="button" className="secondary small" onClick={() => setTerminal({ id: a.id, command: a.install!, key: Date.now() })}>
                    <Download size={12} aria-hidden="true" /> 설치
                  </button>
                )}
              </>
            ) : (
              <RefreshCw size={13} className="spin ob-muted" aria-hidden="true" />
            )}
          </div>
        ))}
      </div>
      {terminal && (
        <div className="ob-terminal">
          <div className="ob-terminal-head">
            <span>{terminal.command}</span>
            <span className="spacer" />
            <button type="button" className="icon-button" aria-label="닫고 다시 확인" title="닫고 다시 확인" onClick={() => { setTerminal(null); check(); }}>
              <X size={14} />
            </button>
          </div>
          <div className="ob-terminal-body">
            <Terminal key={terminal.key} command={terminal.command} />
          </div>
        </div>
      )}
      <button type="button" className="ob-link" onClick={check} disabled={!agents}>
        <RefreshCw size={12} aria-hidden="true" /> 다시 확인
      </button>
    </section>
  );
}

const PLACEHOLDER = ["claude", "codex", "antigravity", "copilot"].map(
  (id) => ({ id, label: { claude: "Claude Code", codex: "Codex", antigravity: "Antigravity", copilot: "GitHub Copilot" }[id]!, status: "checking" }) as AgentInfo,
);

// ---------------------------------------------------------------------------- Start

function StartStep({ onOpenFolder }: { onOpenFolder: (dir: string) => Promise<void> }) {
  const [url, setUrl] = useState("");
  const [state, setState] = useState("");
  const busy = useRef(false);

  const openDir = async () => {
    const dir = await open({ directory: true, title: "폴더 열기" }).catch(() => null);
    if (typeof dir === "string") await onOpenFolder(dir);
  };

  const clone = async () => {
    if (busy.current || !url.trim()) return;
    const parent = await open({ directory: true, title: "어디에 받을까요?" }).catch(() => null);
    if (typeof parent !== "string") return;
    busy.current = true;
    setState("받는 중…");
    const name = url.trim().replace(/\.git$/, "").split(/[\\/]/).pop() || "repo";
    const r = await system.run("git", ["clone", url.trim()], parent).catch((e) => ({ success: false, output: String(e) }));
    busy.current = false;
    if (!r.success) return setState(`받지 못했어요: ${r.output.trim().split("\n").pop()}`);
    await onOpenFolder(`${parent}\\${name}`);
  };

  const valid = useMemo(() => /^(https?:\/\/|git@)\S+$/.test(url.trim()), [url]);

  return (
    <section className="ob-step">
      <h2>무엇부터 할까요?</h2>
      <p className="ob-lead">폴더를 열면 Pado가 코드 지도를 만들고, 에이전트에게 바로 일을 맡길 수 있어요.</p>
      <div className="ob-cards two">
        <button type="button" className="ob-card action" onClick={() => void openDir()}>
          <FolderOpen size={22} aria-hidden="true" />
          <span className="ob-card-name">폴더 열기</span>
          <span className="ob-card-note">이 컴퓨터에 있는 프로젝트</span>
        </button>
        <form
          className="ob-card action static"
          onSubmit={(e) => {
            e.preventDefault();
            void clone();
          }}
        >
          <GitBranch size={22} aria-hidden="true" />
          <span className="ob-card-name">Git 저장소 받기</span>
          <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://github.com/…" spellCheck={false} aria-label="저장소 주소" />
          <button type="submit" className="secondary small" disabled={!valid}>받을 위치 고르기</button>
          {state && <span className="ob-card-note">{state}</span>}
        </form>
      </div>
      <p className="ob-muted">아니면 "Pado 시작하기"를 눌러 빈 화면에서 시작해도 돼요.</p>
    </section>
  );
}
