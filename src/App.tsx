import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { Blocks, Files, Settings, GitCompareArrows, LayoutDashboard, Maximize2, Plug, Plus, RefreshCw, Search, Sparkles, X } from "lucide-react";
import { createModelReference, initEditorServices, monaco, setOpenEditorHandler } from "./editor/monaco";
import { tauriFs } from "./editor/tauriFs";
import { AgentLog } from "./agents/AgentLog";
import { AgentSetupView } from "./agents/AgentSetupView";
import { NewTaskView } from "./agents/NewTaskView";
import { SessionBoard } from "./agents/SessionBoard";
import { TaskList } from "./agents/TaskList";
import { AgentAvatar, TaskView } from "./agents/TaskView";
import { TaskStore, phaseOf, type Task } from "./agents/tasks";
import { Editor, getEditor, type CursorPosition } from "./components/Editor";
import { ExtensionsView } from "./components/ExtensionsView";
import { SettingsView } from "./components/SettingsView";
import { loadInstalled } from "./editor/extensions";
import { followColorTheme } from "./editor/appTheme";
import { setting } from "./editor/settings";
import { Onboarding } from "./onboarding/Onboarding";
import { indexFolder, scheduleReindex } from "./agents/codemap";
import { FileIcon } from "./components/FileIcon";
import { FileTree } from "./components/FileTree";
import { PadoMark } from "./components/PadoMark";
import { QuickOpen, forgetFiles } from "./components/QuickOpen";
import { Splitter, usePersistentSize } from "./components/Splitter";
import { StatusBar } from "./components/StatusBar";
import { ChartPanel } from "./components/ChartPanel";
import { Terminal } from "./components/Terminal";
import { TitleBar, type PanelState } from "./components/TitleBar";
import { ensureLanguage, setWorkspace } from "./lsp/manager";
import { baseName, fs, workspace } from "./lib/ipc";
import { getState, setState } from "./lib/state";
import { bringOverCommands } from "./agents/agents";
import "./App.css";
import "./workspace.css";

/** The parts of VSCode's text file model the tabs use. */
interface FileModel {
  readonly textEditorModel: monaco.editor.ITextModel | null;
  isDirty?(): boolean;
  save?(): Promise<boolean>;
  onDidChangeDirty?: (cb: () => void) => { dispose(): void };
}

interface FileTab {
  path: string;
  ref: { object: FileModel; dispose(): void };
  dirty: boolean;
  mtime: number;
}

// The active tab is a file path, a task ("task:<id>"), a task's changes ("review:<id>"), or a page.
const NEW_TAB = "new";
const AGENTS_TAB = "agents";
const SETTINGS_TAB = "settings";
const BOARD_TAB = "board";
const isTaskKey = (key: string | null) => !!key && (key.startsWith("task:") || key.startsWith("review:"));
const isPageTab = (key: string | null) => !!key && (key === NEW_TAB || key === AGENTS_TAB || key === SETTINGS_TAB || key === BOARD_TAB || isTaskKey(key));
const taskKey = (id: string) => `task:${id}`;
const reviewKey = (id: string) => `review:${id}`;
const taskIdOf = (key: string) => key.slice(key.indexOf(":") + 1);
const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** What was open in a folder, so it comes back the next time the folder opens. */
interface SavedTabs {
  files: string[];
  agentTabs: string[];
  active: string | null;
  chat: string | null;
}

const tabsKey = (root: string) => `pado.tabs:${root.toLowerCase()}`;

const loadTabs = (root: string) => getState<SavedTabs | null>(tabsKey(root), null);

function loadPanels(): PanelState {
  try {
    return { sidebar: true, bottom: true, chat: true, ...JSON.parse(localStorage.getItem("pado.panels") ?? "{}") };
  } catch {
    return { sidebar: true, bottom: true, chat: true };
  }
}

// useSyncExternalStore needs the same snapshot back each time, so no fresh [] per call.
const noTasks: Task[] = [];
const emptyStore = { subscribe: () => () => {}, getTasks: () => noTasks };

export default function App() {
  const [servicesReady, setServicesReady] = useState(false);
  const [setupOpen, setSetupOpen] = useState(false);
  const [servicesError, setServicesError] = useState<string | null>(null);
  const [root, setRoot] = useState<string | null>(null);
  const [tabs, setTabs] = useState<FileTab[]>([]);
  const [agentTabs, setAgentTabs] = useState<string[]>([]);
  const [active, setActive] = useState<string | null>(null);
  const [sidebarView, setSidebarView] = useState<"explorer" | "tasks" | "extensions">("explorer");
  const [bottomTab, setBottomTab] = useState<"terminal" | "log">("terminal");
  const [panels, setPanels] = useState<PanelState>(loadPanels);
  const [quickOpen, setQuickOpen] = useState(false);
  const [chartOpen, setChartOpen] = useState(false);
  const [treeKey, setTreeKey] = useState(0);
  const [cursor, setCursor] = useState<CursorPosition | null>(null);
  const [sidebarWidth, setSidebarWidth] = usePersistentSize("pado.sidebar", 260, 180, 520);
  const [bottomHeight, setBottomHeight] = usePersistentSize("pado.bottom", 220, 100, 640);
  const [chatWidth, setChatWidth] = usePersistentSize("pado.chat", 400, 300, 760);
  // The task the right-side chat shows; null shows the box for a new one.
  const [chatTaskId, setChatTaskId] = useState<string | null>(null);
  // The file each review tab should show, set when a changed file is picked in the chat.
  const [reviewFocus, setReviewFocus] = useState<Record<string, { path: string; n: number }>>({});
  const tabsRef = useRef(tabs);
  tabsRef.current = tabs;

  // One task list per folder; opening another folder stops the old agents.
  const store = useMemo(() => (root ? new TaskStore(root) : null), [root]);
  useEffect(() => () => store?.disposeAll(), [store]);
  // Tasks save a moment after each change; write what is still waiting when the window closes.
  useEffect(() => {
    const flush = () => store?.flush();
    window.addEventListener("beforeunload", flush);
    return () => window.removeEventListener("beforeunload", flush);
  }, [store]);
  const tasks = useSyncExternalStore((store ?? emptyStore).subscribe, (store ?? emptyStore).getTasks);
  // Tasks working in the open folder (not in a copy of their own) can show their changes inline.
  const sessions = useMemo(() => tasks.filter((t) => !t.worktree).map((t) => t.session), [tasks]);

  useEffect(() => {
    initEditorServices().then(
      () => {
        setServicesReady(true);
        followColorTheme().catch((e) => console.warn("theme", e));
        // First launch (or setup turned back on in Settings): the setup screens come first.
        setSetupOpen(!setting("pado.setup.done", false));
        // Extensions installed from Open VSX come back with the editor; a broken one is skipped.
        loadInstalled().catch((e) => console.warn("extensions", e));
      },
      (e) => setServicesError(String(e)),
    );
  }, []);

  const togglePanel = useCallback((p: keyof PanelState) => {
    setPanels((s) => {
      const next = { ...s, [p]: !s[p] };
      try {
        localStorage.setItem("pado.panels", JSON.stringify(next));
      } catch {
        // Layout just won't persist.
      }
      return next;
    });
  }, []);

  /** Adds a tab for an already resolved model reference, or reuses the existing tab. */
  const adoptRef = useCallback(async (path: string, ref: FileTab["ref"]) => {
    const existing = tabsRef.current.find((t) => samePath(t.path, path));
    if (existing) {
      ref.dispose();
      return existing;
    }
    const mtime = (await fs.stat(path).catch(() => null))?.mtime ?? 0;
    // Another open of the same file may have finished while this one waited.
    const raced = tabsRef.current.find((t) => samePath(t.path, path));
    if (raced) {
      ref.dispose();
      return raced;
    }
    const tab: FileTab = { path, ref, dirty: !!ref.object.isDirty?.(), mtime };
    ref.object.onDidChangeDirty?.(() => {
      const dirty = !!ref.object.isDirty?.();
      setTabs((ts) => ts.map((t) => (t.path === path ? { ...t, dirty } : t)));
    });
    const languageId = ref.object.textEditorModel?.getLanguageId();
    if (languageId) ensureLanguage(languageId);
    tabsRef.current = [...tabsRef.current, tab];
    setTabs(tabsRef.current);
    return tab;
  }, []);

  const openFile = useCallback(async (path: string) => {
    const existing = tabsRef.current.find((t) => samePath(t.path, path));
    if (existing) return setActive(existing.path);
    try {
      const ref = (await createModelReference(monaco.Uri.file(path))) as unknown as FileTab["ref"];
      const tab = await adoptRef(path, ref);
      setActive(tab.path);
    } catch (e) {
      alert(`파일을 열 수 없습니다: ${e}`);
    }
  }, [adoptRef]);

  const openAgentTab = useCallback((key: string) => {
    setAgentTabs((ts) => (ts.includes(key) ? ts : [...ts, key]));
    setActive(key);
  }, []);
  const openTask = useCallback((id: string) => openAgentTab(taskKey(id)), [openAgentTab]);
  /** Shows a task's changes in the editor area, on the file picked in the chat. */
  const openReview = useCallback((id: string, path: string) => {
    setReviewFocus((f) => ({ ...f, [id]: { path, n: (f[id]?.n ?? 0) + 1 } }));
    openAgentTab(reviewKey(id));
  }, [openAgentTab]);
  /** Opens a task in the chat panel when it is showing, otherwise as a tab. */
  const showTask = useCallback((id: string) => {
    if (panels.chat) setChatTaskId(id);
    else openTask(id);
  }, [panels.chat, openTask]);
  const openNewTask = useCallback(() => root && openAgentTab(NEW_TAB), [root, openAgentTab]);
  const openAgentSetup = useCallback(() => root && openAgentTab(AGENTS_TAB), [root, openAgentTab]);
  const openSettings = useCallback(() => openAgentTab(SETTINGS_TAB), [openAgentTab]);
  const openBoard = useCallback(() => root && openAgentTab(BOARD_TAB), [root, openAgentTab]);

  // "Go to Definition" and similar land here when the target is another file.
  useEffect(() => {
    setOpenEditorHandler(async (modelRef, options) => {
      const model = modelRef.object.textEditorModel;
      const editor = getEditor();
      if (!model || !editor) {
        modelRef.dispose();
        return undefined;
      }
      const tab = await adoptRef(model.uri.fsPath, modelRef as unknown as FileTab["ref"]);
      setActive(tab.path);
      editor.setModel(tab.ref.object.textEditorModel);
      // Text editor options carry the target range; the declared type is the generic one.
      const sel = (options as { selection?: Partial<monaco.IRange> & { startLineNumber: number; startColumn: number } })
        ?.selection;
      if (sel) {
        const range = new monaco.Range(
          sel.startLineNumber,
          sel.startColumn,
          sel.endLineNumber ?? sel.startLineNumber,
          sel.endColumn ?? sel.startColumn,
        );
        editor.setSelection(range);
        editor.revealRangeInCenterIfOutsideViewport(range);
      }
      editor.focus();
      return editor;
    });
  }, [adoptRef]);

  const openFolderAt = useCallback(async (dir: string) => {
    // Pado writes only in folders the user picked in the folder dialog; anything else is refused.
    try {
      await workspace.open(dir);
    } catch (e) {
      console.warn("folder", e);
      return;
    }
    restoring.current = true;
    tabsRef.current.forEach((t) => t.ref.dispose());
    tabsRef.current = [];
    setTabs([]);
    forgetFiles(dir);
    await setWorkspace(dir);
    setRoot(dir);
    const saved = loadTabs(dir);
    // A folder opened before comes back as it was left; a new one starts on "what should we build?".
    setAgentTabs(saved?.agentTabs.length ? saved.agentTabs : [NEW_TAB]);
    setActive(saved?.active ?? NEW_TAB);
    setChatTaskId(saved?.chat ?? null);
    setState("pado.lastFolder", dir);
    // The code map (when turned on) indexes the folder in the background.
    void indexFolder(dir);
    for (const path of saved?.files ?? []) {
      try {
        const ref = (await createModelReference(monaco.Uri.file(path))) as unknown as FileTab["ref"];
        await adoptRef(path, ref);
      } catch {
        // The file is gone; its tab stays closed.
      }
    }
    // The active tab may have been a file that no longer opens.
    if (saved?.active && !isPageTab(saved.active) && !tabsRef.current.some((t) => samePath(t.path, saved.active!)))
      setActive(tabsRef.current[0]?.path ?? NEW_TAB);
    restoring.current = false;
  }, [adoptRef]);

  // Remember what is open in the folder, but not the half-finished state while it is being restored.
  const restoring = useRef(false);
  useEffect(() => {
    if (!root || restoring.current) return;
    const saved: SavedTabs = { files: tabs.map((t) => t.path), agentTabs, active, chat: chatTaskId };
    setState(tabsKey(root), saved);
  }, [root, tabs, agentTabs, active, chatTaskId]);

  const openFolder = async () => {
    const dir = await workspace.pick("폴더 열기").catch(() => null);
    if (dir) await openFolderAt(dir);
  };

  // Start where the last session left off, if that folder is still there.
  const reopened = useRef(false);
  useEffect(() => {
    // StrictMode runs this twice in development; open the folder once.
    if (!servicesReady || reopened.current) return;
    reopened.current = true;
    // Agents and MCP servers an older version kept in browser storage, confirmed once.
    void bringOverCommands();
    const last = getState<string | null>("pado.lastFolder", null);
    if (!last) return;
    fs.stat(last).then((s) => void (s.is_dir && openFolderAt(last)), () => {});
  }, [servicesReady, openFolderAt]);

  const closeTab = async (key: string) => {
    const order = [...agentTabs, ...tabs.map((t) => t.path)];
    const rest = order.filter((k) => k !== key);
    if (agentTabs.includes(key)) {
      setAgentTabs((ts) => ts.filter((k) => k !== key));
    } else {
      const tab = tabs.find((t) => t.path === key);
      // window.confirm() shows nothing in this webview and says yes, so the system dialog asks.
      const discard = () => ask(`${baseName(key)}의 변경 사항을 저장하지 않고 닫을까요?`, { title: "Pado", kind: "warning", okLabel: "저장하지 않고 닫기", cancelLabel: "취소" });
      if (tab?.dirty && !(await discard().catch(() => false))) return;
      tab?.ref.dispose();
      setTabs((ts) => ts.filter((t) => t.path !== key));
    }
    if (active === key) setActive(rest[rest.length - 1] ?? null);
  };

  // A removed task also loses its tabs, and leaves the chat. Restored tabs wait for the saved tasks.
  useEffect(() => {
    if (!store?.loaded) return;
    const ids = new Set(tasks.map((t) => t.id));
    setAgentTabs((ts) => ts.filter((k) => !isTaskKey(k) || ids.has(taskIdOf(k))));
    setActive((a) => (isTaskKey(a) && !ids.has(taskIdOf(a!)) ? NEW_TAB : a));
    setChatTaskId((id) => (id && !ids.has(id) ? null : id));
  }, [tasks, store]);

  // Agents create and delete files; a task's phase changes when its turn ends, so look again then.
  useEffect(() => {
    setTreeKey((k) => k + 1);
    if (root) scheduleReindex(root);
  }, [tasks]);

  const save = useCallback(async () => {
    const tab = tabsRef.current.find((t) => t.path === active);
    if (!tab?.ref.object.save) return;
    await tab.ref.object.save();
    const mtime = (await fs.stat(tab.path).catch(() => null))?.mtime ?? tab.mtime;
    setTabs((ts) => ts.map((t) => (t.path === tab.path ? { ...t, mtime } : t)));
  }, [active]);

  // Agents edit files on disk. Tell VSCode's file models, which reload any tab without unsaved edits.
  useEffect(() => {
    const timer = setInterval(async () => {
      const changed: FileTab[] = [];
      for (const t of tabsRef.current) {
        const s = await fs.stat(t.path).catch(() => null);
        if (s && s.mtime !== t.mtime) changed.push({ ...t, mtime: s.mtime });
      }
      if (!changed.length) return;
      tauriFs.notifyChanged(changed.map((t) => monaco.Uri.file(t.path)));
      setTabs((ts) => ts.map((t) => changed.find((c) => c.path === t.path) ?? t));
    }, 1500);
    return () => clearInterval(timer);
  }, []);

  // App-wide shortcuts. Captured before Monaco so Ctrl+P is ours, not the editor's.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey) return;
      const key = e.key.toLowerCase();
      if (key === "p" && !e.shiftKey && root) setQuickOpen(true);
      else if (key === "b" && !e.shiftKey) togglePanel("sidebar");
      else if (e.code === "Backquote") togglePanel("bottom");
      else if (key === "l" && e.shiftKey) openNewTask();
      else if (e.key === "," && !e.shiftKey) openSettings();
      else if (key === "l") {
        togglePanel("chat");
        // Opening it is for typing; put the cursor in its box.
        if (!panels.chat) setTimeout(() => document.querySelector<HTMLTextAreaElement>(".chat-panel textarea")?.focus(), 50);
      }
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [root, togglePanel, openNewTask, openSettings, panels.chat]);

  const activeFile = tabs.find((t) => t.path === active) ?? null;
  const activeTask = isTaskKey(active) ? tasks.find((t) => t.id === taskIdOf(active!)) ?? null : null;
  const chatTask = tasks.find((t) => t.id === chatTaskId) ?? null;
  const logTask = activeTask ?? chatTask ?? tasks[0] ?? null;
  const folderName = root ? baseName(root) : null;
  const crumbs = activeFile && root ? activeFile.path.slice(root.length).split(/[\\/]/).filter(Boolean) : [];
  const needsAttention = tasks.filter((t) => phaseOf(t.session.state) === "attention").length;
  const runningLabels = tasks.filter((t) => phaseOf(t.session.state) === "running").map((t) => t.title);

  if (!servicesReady) {
    return (
      <div className="app loading">
        <PadoMark size={56} />
        <p>{servicesError ? `에디터를 시작하지 못했습니다: ${servicesError}` : "에디터를 준비하는 중…"}</p>
      </div>
    );
  }

  return (
    <div className="app">
      <TitleBar
        projectName={folderName}
        onOpenFolder={openFolder}
        onSearch={root ? () => setQuickOpen(true) : null}
        panels={panels}
        onTogglePanel={togglePanel}
      />

      <div className="workbench">
        <nav className="rail" aria-label="활동">
          <button
            type="button"
            className={"rail-button" + (panels.sidebar && sidebarView === "explorer" ? " active" : "")}
            aria-label="탐색기"
            title="탐색기 (Ctrl+B)"
            onClick={() => {
              if (panels.sidebar && sidebarView === "explorer") togglePanel("sidebar");
              else {
                setSidebarView("explorer");
                if (!panels.sidebar) togglePanel("sidebar");
              }
            }}
          >
            <Files size={19} />
          </button>
          <button
            type="button"
            className={"rail-button" + (panels.sidebar && sidebarView === "tasks" ? " active" : "")}
            aria-label={needsAttention ? `작업 · 확인 필요 ${needsAttention}개` : "작업"}
            title="작업"
            onClick={() => {
              if (panels.sidebar && sidebarView === "tasks") togglePanel("sidebar");
              else {
                setSidebarView("tasks");
                if (!panels.sidebar) togglePanel("sidebar");
              }
            }}
          >
            <Sparkles size={19} />
            {needsAttention > 0 && <span className="rail-badge" aria-hidden="true" />}
          </button>
          <button
            type="button"
            className="rail-button"
            aria-label="파일 찾기"
            title="파일 찾기 (Ctrl+P)"
            onClick={() => root && setQuickOpen(true)}
            disabled={!root}
          >
            <Search size={19} />
          </button>
          <button
            type="button"
            className={"rail-button" + (panels.sidebar && sidebarView === "extensions" ? " active" : "")}
            aria-label="확장"
            title="확장 (Open VSX)"
            onClick={() => {
              if (panels.sidebar && sidebarView === "extensions") togglePanel("sidebar");
              else {
                setSidebarView("extensions");
                if (!panels.sidebar) togglePanel("sidebar");
              }
            }}
          >
            <Blocks size={19} />
          </button>
          <div className="rail-spacer" />
          <button
            type="button"
            className={"rail-button" + (active === BOARD_TAB ? " active" : "")}
            aria-label="세션 보드"
            title="세션 보드: 모든 세션을 한눈에 보고 명령 보내기"
            onClick={openBoard}
            disabled={!root}
          >
            <LayoutDashboard size={19} />
          </button>
          <button
            type="button"
            className={"rail-button" + (active === SETTINGS_TAB ? " active" : "")}
            aria-label="설정"
            title="설정 (Ctrl+,)"
            onClick={openSettings}
          >
            <Settings size={19} />
          </button>
          <button
            type="button"
            className={"rail-button" + (active === AGENTS_TAB ? " active" : "")}
            aria-label="에이전트 연결"
            title="에이전트 연결"
            onClick={openAgentSetup}
            disabled={!root}
          >
            <Plug size={19} />
          </button>
        </nav>

        {panels.sidebar && (
          <>
            <aside className="panel sidebar" style={{ width: sidebarWidth }} aria-label={sidebarView === "tasks" ? "작업" : sidebarView === "extensions" ? "확장" : "탐색기"}>
              <div className="panel-header">
                <span className="panel-title">{sidebarView === "tasks" ? "작업" : sidebarView === "extensions" ? "확장" : folderName ?? "탐색기"}</span>
                <div className="spacer" />
                {root && sidebarView === "explorer" && (
                  <button type="button" className="icon-button" aria-label="새로고침" title="새로고침" onClick={() => setTreeKey((k) => k + 1)}>
                    <RefreshCw size={13} />
                  </button>
                )}
              </div>
              {sidebarView === "extensions" ? (
                <ExtensionsView />
              ) : !root ? (
                <div className="sidebar-empty">
                  <p>아직 열린 폴더가 없어요.</p>
                  <button type="button" className="primary" onClick={openFolder}>폴더 열기</button>
                </div>
              ) : sidebarView === "tasks" && store ? (
                <TaskList store={store} activeTask={(panels.chat ? chatTask : activeTask)?.id ?? null} onOpen={showTask} onNew={panels.chat ? () => setChatTaskId(null) : openNewTask} />
              ) : (
                <FileTree root={root} onOpen={openFile} activePath={active} refreshKey={treeKey} />
              )}
            </aside>
            <Splitter axis="x" value={sidebarWidth} onChange={setSidebarWidth} />
          </>
        )}

        <div className="center">
          <section className="panel editor-panel" aria-label="에디터">
            {(tabs.length > 0 || agentTabs.length > 0) && (
              <div className="tabs" role="tablist">
                {agentTabs.map((key) => {
                  const task = isTaskKey(key) ? tasks.find((t) => t.id === taskIdOf(key)) : null;
                  if (isTaskKey(key) && !task) return null;
                  const review = key.startsWith("review:");
                  const name = task ? (review ? `변경 검토 · ${task.title}` : task.title) : key === AGENTS_TAB ? "에이전트 연결" : key === SETTINGS_TAB ? "설정" : key === BOARD_TAB ? "세션 보드" : "새 작업";
                  const attention = task && phaseOf(task.session.state) === "attention";
                  return (
                    <div key={key} className={"tab agent-tab" + (key === active ? " active" : "")}>
                      <button type="button" role="tab" aria-selected={key === active} className="tab-label" onClick={() => setActive(key)}>
                        {review ? <GitCompareArrows size={13} aria-hidden="true" /> : task ? <AgentAvatar id={task.session.agentId} size={16} /> : key === AGENTS_TAB ? <Plug size={13} aria-hidden="true" /> : key === SETTINGS_TAB ? <Settings size={13} aria-hidden="true" /> : key === BOARD_TAB ? <LayoutDashboard size={13} aria-hidden="true" /> : <Plus size={13} aria-hidden="true" />}
                        {name}
                        {attention && <span className="attention-dot" aria-label="확인 필요" />}
                      </button>
                      <button type="button" className="tab-close" aria-label={`${name} 탭 닫기`} onClick={() => closeTab(key)}>
                        <X size={13} />
                      </button>
                    </div>
                  );
                })}
                {tabs.map((t) => (
                  <div key={t.path} className={"tab" + (t.path === active ? " active" : "")} title={t.path}>
                    <button type="button" role="tab" aria-selected={t.path === active} className="tab-label" onClick={() => setActive(t.path)}>
                      <FileIcon name={baseName(t.path)} />
                      {baseName(t.path)}
                    </button>
                    <button type="button" className="tab-close" aria-label={`${baseName(t.path)} 닫기`} onClick={() => closeTab(t.path)}>
                      {t.dirty ? <span className="dirty-dot" /> : <X size={13} />}
                    </button>
                  </div>
                ))}
                {root && !agentTabs.includes(NEW_TAB) && (
                  <button type="button" className="icon-button tabs-new" aria-label="새 작업" title="새 작업 (Ctrl+Shift+L)" onClick={openNewTask}>
                    <Plus size={14} />
                  </button>
                )}
              </div>
            )}
            {crumbs.length > 0 && (
              <div className="breadcrumbs">
                {crumbs.map((c, i) => (
                  <span key={i} className={i === crumbs.length - 1 ? "current" : ""}>{c}</span>
                ))}
              </div>
            )}
            {active === SETTINGS_TAB && <SettingsView onOpenFile={openFile} />}
            {active === BOARD_TAB && store && <SessionBoard store={store} onOpenTask={openTask} />}
            {active === NEW_TAB && store && <NewTaskView store={store} onOpenTask={openTask} onManageAgents={openAgentSetup} />}
            {active === AGENTS_TAB && root && (
              <AgentSetupView
                cwd={root}
                root={root}
                onStartTask={(agentId) => {
                  setState("pado.lastAgent", agentId);
                  openNewTask();
                }}
              />
            )}
            {/* Task views stay mounted so scroll position and open cards survive tab switches. */}
            {store && tasks.filter((t) => agentTabs.includes(taskKey(t.id))).map((t) => (
              <div key={t.id} className="agent-tab-body" hidden={active !== taskKey(t.id)}>
                <TaskView task={t} store={store} onOpenFile={openFile} onOpenTask={openTask} />
              </div>
            ))}
            {store && tasks.filter((t) => agentTabs.includes(reviewKey(t.id))).map((t) => (
              <div key={`review-${t.id}`} className="agent-tab-body" hidden={active !== reviewKey(t.id)}>
                <TaskView task={t} store={store} onOpenFile={openFile} onOpenTask={openTask} layout="review" focus={reviewFocus[t.id]} />
              </div>
            ))}
            <div className="file-tab-body" hidden={isPageTab(active)}>
              <Editor model={activeFile?.ref.object.textEditorModel ?? null} onSave={save} onCursor={setCursor} hasFolder={!!root} sessions={sessions} />
            </div>
          </section>

          {/* Hidden rather than removed, so the terminal's shell (a dev server, say) keeps running. */}
          {root && (
            <>
              {panels.bottom && <Splitter axis="y" value={bottomHeight} onChange={setBottomHeight} direction={-1} />}
              <section className="panel bottom-panel" style={{ height: bottomHeight }} hidden={!panels.bottom} aria-label="하단 패널">
                <div className="panel-header">
                  <div role="tablist" className="panel-tabs">
                    <button type="button" role="tab" aria-selected={bottomTab === "terminal"} className={"panel-tab" + (bottomTab === "terminal" ? " active" : "")} onClick={() => setBottomTab("terminal")}>터미널</button>
                    <button type="button" role="tab" aria-selected={bottomTab === "log"} className={"panel-tab" + (bottomTab === "log" ? " active" : "")} onClick={() => setBottomTab("log")}>에이전트 기록</button>
                  </div>
                  <div className="spacer" />
                  <button type="button" className="icon-button" aria-label="하단 패널 숨기기" onClick={() => togglePanel("bottom")}>
                    <X size={14} />
                  </button>
                </div>
                <div className="bottom-body" hidden={bottomTab !== "terminal"}><Terminal key={root} cwd={root} /></div>
                {bottomTab === "log" && <AgentLog task={logTask} />}
              </section>
            </>
          )}
        </div>

        {panels.chat && root && store && (
          <>
            <Splitter axis="x" value={chatWidth} onChange={setChatWidth} direction={-1} />
            <aside className="panel chat-panel" style={{ width: chatWidth }} aria-label="대화">
              <div className="panel-header">
                <label htmlFor="chat-task" className="sr-only">대화할 작업</label>
                <select
                  id="chat-task"
                  className="chat-task-select"
                  value={chatTask?.id ?? ""}
                  onChange={(e) => setChatTaskId(e.target.value || null)}
                >
                  <option value="">새 작업</option>
                  {tasks.map((t) => (
                    <option key={t.id} value={t.id}>
                      {phaseOf(t.session.state) === "attention" ? "● " : ""}{t.title} · {t.session.label}
                    </option>
                  ))}
                </select>
                <div className="spacer" />
                {chatTask && (
                  <button type="button" className="icon-button" aria-label="새 작업" title="새 작업" onClick={() => setChatTaskId(null)}>
                    <Plus size={14} />
                  </button>
                )}
                {chatTask && (
                  <button type="button" className="icon-button" aria-label="탭으로 크게 보기" title="탭으로 크게 보기" onClick={() => openTask(chatTask.id)}>
                    <Maximize2 size={13} />
                  </button>
                )}
                <button type="button" className="icon-button" aria-label="대화 패널 숨기기" title="숨기기 (Ctrl+L)" onClick={() => togglePanel("chat")}>
                  <X size={14} />
                </button>
              </div>
              {chatTask ? (
                <TaskView
                  key={chatTask.id}
                  task={chatTask}
                  store={store}
                  onOpenFile={openFile}
                  onOpenTask={setChatTaskId}
                  layout="panel"
                  onReview={(path) => openReview(chatTask.id, path)}
                />
              ) : (
                <NewTaskView store={store} onOpenTask={setChatTaskId} onManageAgents={openAgentSetup} compact />
              )}
            </aside>
          </>
        )}
      </div>

      <StatusBar
        folder={folderName}
        languageId={activeFile?.ref.object.textEditorModel?.getLanguageId() ?? null}
        cursor={activeFile ? cursor : null}
        agents={runningLabels}
        onChart={root ? () => setChartOpen(v => !v) : undefined}
      />

      {quickOpen && root && <QuickOpen root={root} onOpen={openFile} onClose={() => setQuickOpen(false)} />}
      {chartOpen && root && <ChartPanel root={root} activePath={activeFile?.path.slice(root.length).replace(/^[\\/]+/, "").replace(/\\/g, "/")} onOpen={openFile} onClose={() => setChartOpen(false)} />}
      {setupOpen && <Onboarding onOpenFolder={openFolderAt} onDone={() => setSetupOpen(false)} />}
    </div>
  );
}
