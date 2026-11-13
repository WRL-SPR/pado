// Settings, the VS Code way: every option (VS Code's own and Pado's pado.*) is registered in the
// configuration registry with a type, default and description; Pado's choices are registered as
// defaults; only what the user changes is written to settings.json in Pado's data folder, which
// can also be edited by hand.
import * as vscode from "vscode";
import {
  configurationRegistry, ConfigurationScope, getUserConfiguration, onUserConfigurationChange, updateUserConfiguration,
} from "@codingame/monaco-vscode-configuration-service-override";
import { fs, system } from "../lib/ipc";

/** Pado's own settings. Only ones Pado actually reads are listed. */
configurationRegistry.registerConfiguration({
  id: "pado",
  title: "Pado",
  type: "object",
  properties: {
    "pado.task.defaultMode": {
      type: "string",
      enum: ["quick", "plan", "plan-only", "delegate", "compare"],
      enumDescriptions: ["빠른 수정: 묻지 않고 파일을 바로 고쳐요", "계획 후 구현: 바꾸기 전에 물어봐요", "계획만: 아무것도 바꾸지 않아요", "맡기기: 따로 복사본에서 끝까지 해요", "비교: 여러 에이전트에게 같은 일을 맡겨요"],
      default: "plan",
      description: "새 작업을 시작할 때 처음 골라져 있는 작업 방식",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.task.separateCopy": {
      type: "boolean",
      default: false,
      description: "새 작업을 원래 폴더 대신 최근 커밋에서 만든 복사본(git worktree)에서 하기",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.review.showImpact": {
      type: "boolean",
      default: true,
      description: "변경 검토 화면에 영향 범위(바뀐 함수와 그 함수를 부르는 곳) 보여 주기",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.review.inlineInEditor": {
      type: "boolean",
      default: true,
      description: "에이전트가 바꾼 부분을 편집기 안에서 바로 보여 주고 블록마다 수락·되돌리기 하기",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.editor.lineBlame": {
      type: "boolean",
      default: true,
      description: "커서가 있는 줄 끝에 그 줄을 마지막으로 바꾼 사람과 커밋 보여 주기(git blame). 에이전트가 함께 쓴 커밋은 따로 표시해요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.appearance.colorLogos": {
      type: "boolean",
      default: false,
      description: "에이전트와 모델 로고를 각 회사의 색으로 보여 주기. 끄면 모든 로고가 한 가지 색이에요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.setup.done": {
      type: "boolean",
      default: false,
      description: "처음 실행 설정을 마쳤는지. 끄면 다음에 켤 때 처음 설정 화면이 다시 나와요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.browser.enabled": {
      type: "boolean",
      default: false,
      description: "에이전트가 작업의 Pado 브라우저를 조작하게 하기(Playwright MCP). 작업마다 따로 쓰는 프로필이고, 작업을 지우면 기록도 지워져요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.github.enabled": {
      type: "boolean",
      default: false,
      description: "에이전트에 GitHub MCP(github-mcp-server)를 붙이기. 토큰은 Pado에 저장한 것, 없으면 GitHub CLI 로그인을 써요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.github.write": {
      type: "boolean",
      default: false,
      description: "GitHub MCP에 쓰기도 허용하기(이슈·PR 만들기, 댓글, 병합). 끄면 읽기 전용이에요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.memory.enabled": {
      type: "boolean",
      default: false,
      description: "에이전트에 Pado 기억 저장소(MCP)를 붙이기. 프로젝트·사이트·작업 메모를 모든 에이전트가 함께 찾고 저장해요",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.docs.enabled": {
      type: "boolean",
      default: false,
      description: "에이전트에 라이브러리 문서 찾기(Context7 MCP)를 붙이기",
      scope: ConfigurationScope.APPLICATION,
    },
    "pado.codemap.enabled": {
      type: "boolean",
      default: false,
      description: "해도(코드 지도)를 모든 에이전트에 MCP로 제공하기. 에이전트가 항로, 정의, 쓰는 곳을 물어요. 내려받는 것은 없고, 세션마다 작은 프로그램 하나가 더 돌아요",
      scope: ConfigurationScope.APPLICATION,
    },
  },
});

/** Reads a setting; before the editor services start it returns the fallback. */
export function setting<T>(key: string, fallback: T): T {
  try {
    return vscode.workspace.getConfiguration().get<T>(key, fallback);
  } catch {
    return fallback;
  }
}

/** Changes a setting in the user's settings.json. */
export async function setSetting(key: string, value: unknown) {
  await vscode.workspace.getConfiguration().update(key, value, vscode.ConfigurationTarget.Global);
}

/** Listens for changes to settings under `section` (or any). */
export function onSettingChange(cb: () => void, section?: string) {
  const sub = vscode.workspace.onDidChangeConfiguration((e) => {
    if (!section || e.affectsConfiguration(section)) cb();
  });
  return () => sub.dispose();
}

/** Pado's look and editor choices, as defaults the user can still override. */
export function registerPadoDefaults(defaults: Record<string, unknown>) {
  configurationRegistry.registerDefaultConfigurations([{ overrides: defaults }]);
}

let filePath: Promise<string> | null = null;
export const settingsFile = () => (filePath ??= system.serversDir().then((s) => s.replace(/\\servers$/, "\\settings.json")));

const decoder = new TextDecoder();

/** Values that used to live in browser storage, moved into settings.json the first time. */
function migrated(): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  try {
    const theme = localStorage.getItem("pado.colorTheme");
    if (theme) out["workbench.colorTheme"] = theme;
    if (localStorage.getItem("pado.isolate") === "1") out["pado.task.separateCopy"] = true;
    if (localStorage.getItem("pado.codemap") === "1") out["pado.codemap.enabled"] = true;
  } catch {
    // Nothing to bring over.
  }
  return out;
}

/** The user's settings.json text, created (with old values brought over) if missing. */
export async function readUserSettings(): Promise<string> {
  const path = await settingsFile();
  try {
    return decoder.decode(await fs.readFile(path));
  } catch {
    const text = JSON.stringify(migrated(), null, 2);
    await fs.writeFile(path, new TextEncoder().encode(text)).catch(() => {});
    return text;
  }
}

let lastText = "";

/** After the services start: keep settings.json and the live settings in step, both ways. */
export async function syncUserSettings() {
  const path = await settingsFile();
  lastText = await getUserConfiguration();
  let timer: number | undefined;
  onUserConfigurationChange(() => {
    window.clearTimeout(timer);
    timer = window.setTimeout(async () => {
      const text = await getUserConfiguration();
      if (text === lastText) return;
      lastText = text;
      await fs.writeFile(path, new TextEncoder().encode(text)).catch(() => {});
    }, 300);
  });
  // Edits made to the file by hand (in the editor or elsewhere) apply without a restart.
  let mtime = (await fs.stat(path).catch(() => null))?.mtime ?? 0;
  window.setInterval(async () => {
    const s = await fs.stat(path).catch(() => null);
    if (!s || s.mtime === mtime) return;
    mtime = s.mtime;
    const text = decoder.decode(await fs.readFile(path).catch(() => new Uint8Array()));
    if (!text || text === lastText) return;
    try {
      JSON.parse(text.replace(/^\s*\/\/.*$/gm, ""));
    } catch {
      return; // Half-typed JSON; wait for the next save.
    }
    lastText = text;
    await updateUserConfiguration(text);
  }, 2000);
}
