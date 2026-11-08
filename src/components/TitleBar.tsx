import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, FolderOpen, Minus, PanelBottom, PanelLeft, PanelRight, Search, Square, X } from "lucide-react";
import { PadoMark } from "./PadoMark";

const inTauri = "__TAURI_INTERNALS__" in window;

export interface PanelState {
  sidebar: boolean;
  bottom: boolean;
  /** The right-side chat with the agents. */
  chat: boolean;
}

/** Replaces the OS title bar (the window has no decorations), so it also hosts the window controls. */
export function TitleBar({ projectName, onOpenFolder, onSearch, panels, onTogglePanel }: {
  projectName: string | null;
  onOpenFolder: () => void;
  onSearch: (() => void) | null;
  panels: PanelState;
  onTogglePanel: (p: keyof PanelState) => void;
}) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!inTauri) return;
    const win = getCurrentWindow();
    win.isMaximized().then(setMaximized);
    const off = win.onResized(() => win.isMaximized().then(setMaximized));
    return () => void off.then((f) => f());
  }, []);

  const win = () => getCurrentWindow();

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <PadoMark size={20} />
        <span className="wordmark" data-tauri-drag-region>Pado</span>
      </div>
      <button type="button" className="project-button" onClick={onOpenFolder} title="폴더 열기">
        <FolderOpen size={14} aria-hidden="true" />
        <span>{projectName ?? "폴더 열기"}</span>
      </button>

      <div className="titlebar-center" data-tauri-drag-region>
        <button type="button" className="search-button" onClick={onSearch ?? undefined} disabled={!onSearch}>
          <Search size={14} aria-hidden="true" />
          <span>{onSearch ? "파일 찾기" : "폴더를 열면 파일을 찾을 수 있어요"}</span>
          <kbd>Ctrl P</kbd>
        </button>
      </div>

      <div className="titlebar-actions">
        <button type="button" className="icon-button" aria-label="탐색기 보기/숨기기" aria-pressed={panels.sidebar} onClick={() => onTogglePanel("sidebar")}>
          <PanelLeft size={16} />
        </button>
        <button type="button" className="icon-button" aria-label="터미널 보기/숨기기" aria-pressed={panels.bottom} onClick={() => onTogglePanel("bottom")}>
          <PanelBottom size={16} />
        </button>
        <button type="button" className="icon-button" aria-label="대화 패널 보기/숨기기" title="대화 패널 (Ctrl+L)" aria-pressed={panels.chat} onClick={() => onTogglePanel("chat")}>
          <PanelRight size={16} />
        </button>
      </div>

      {inTauri && (
        <div className="window-controls">
          <button type="button" aria-label="최소화" onClick={() => win().minimize()}>
            <Minus size={15} />
          </button>
          <button type="button" aria-label={maximized ? "이전 크기로" : "최대화"} onClick={() => win().toggleMaximize()}>
            {maximized ? <Copy size={12} /> : <Square size={12} />}
          </button>
          <button type="button" className="close" aria-label="닫기" onClick={() => win().close()}>
            <X size={16} />
          </button>
        </div>
      )}
    </header>
  );
}
