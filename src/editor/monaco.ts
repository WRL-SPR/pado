// Editor engine: VSCode's own services (TextMate grammars, themes, Korean UI strings, text
// file models) running on top of Monaco via monaco-vscode-api. Language intelligence comes
// from real language servers; see ../lsp.
import "@codingame/monaco-vscode-language-pack-ko";
import "@codingame/monaco-vscode-typescript-basics-default-extension";
import "@codingame/monaco-vscode-javascript-default-extension";
import "@codingame/monaco-vscode-python-default-extension";
import "@codingame/monaco-vscode-csharp-default-extension";
import "@codingame/monaco-vscode-cpp-default-extension";
import "@codingame/monaco-vscode-json-default-extension";
import "@codingame/monaco-vscode-html-default-extension";
import "@codingame/monaco-vscode-css-default-extension";
import "@codingame/monaco-vscode-markdown-basics-default-extension";
import "@codingame/monaco-vscode-rust-default-extension";
import "@codingame/monaco-vscode-yaml-default-extension";
import "@codingame/monaco-vscode-xml-default-extension";
import "@codingame/monaco-vscode-powershell-default-extension";
import "@codingame/monaco-vscode-shellscript-default-extension";
import "@codingame/monaco-vscode-sql-default-extension";
import "@codingame/monaco-vscode-ini-default-extension";
import { PADO_INK, PADO_PAPER } from "../themes";
import * as monaco from "monaco-editor";
import { createModelReference } from "@codingame/monaco-vscode-api/monaco";
import { registerFileSystemOverlay } from "@codingame/monaco-vscode-files-service-override";
import type { OpenEditor } from "@codingame/monaco-vscode-editor-service-override";
import { MonacoVscodeApiWrapper } from "monaco-languageclient/vscodeApiWrapper";
import { Worker as WorkerSpec, useWorkerFactory } from "monaco-languageclient/workerFactory";
import editorWorkerUrl from "@codingame/monaco-vscode-editor-api/esm/vs/editor/editor.worker.js?worker&url";
import extensionHostWorkerUrl from "@codingame/monaco-vscode-api/workers/extensionHost.worker?worker&url";
import textMateWorkerUrl from "@codingame/monaco-vscode-textmate-service-override/worker?worker&url";
import { tauriFs } from "./tauriFs";
import { readUserSettings, registerPadoDefaults, syncUserSettings } from "./settings";

// The library's default loaders use `new URL("<package>", import.meta.url)`, which Vite can't
// resolve, so the workers silently never start (no diff computation, among others).
const workerUrls: Record<string, string> = {
  editorWorkerService: editorWorkerUrl,
  extensionHostWorkerMain: extensionHostWorkerUrl,
  TextMateWorker: textMateWorkerUrl,
};
const configureWorkers = () =>
  useWorkerFactory({
    workerLoaders: Object.fromEntries(
      Object.entries(workerUrls).map(([label, url]) => [label, () => new WorkerSpec(new URL(url, location.href), { type: "module" })]),
    ),
  });

let openEditorHandler: OpenEditor = async () => undefined;

/** Called when VSCode services want to show a file, e.g. "Go to Definition" into another file. */
export function setOpenEditorHandler(handler: OpenEditor) {
  openEditorHandler = handler;
}

// Pado's defaults (registered as defaults, so settings.json only holds what the user changes).
// Pado Ink (src/themes) colors the editor and, through appTheme.ts, the whole app.
const padoDefaults = {
  "workbench.colorTheme": PADO_INK,
  "workbench.preferredDarkColorTheme": PADO_INK,
  "workbench.preferredLightColorTheme": PADO_PAPER,
  "editor.fontFamily": "'JetBrains Mono Variable', 'D2Coding', Consolas, 'Pretendard Variable', monospace",
  "editor.fontSize": 14,
  "editor.lineHeight": 22,
  "editor.cursorBlinking": "smooth",
  "editor.cursorSmoothCaretAnimation": "on",
  "editor.padding.top": 10,
  "editor.minimap.enabled": false,
  "editor.bracketPairColorization.enabled": true,
  "editor.guides.bracketPairs": "active",
  "editor.semanticHighlighting.enabled": true,
  "editor.inlayHints.enabled": "on",
  "editor.smoothScrolling": true,
  "editor.lightbulb.enabled": "on",
  "files.eol": "auto",
};

let ready: Promise<void> | null = null;

export function initEditorServices(): Promise<void> {
  ready ??= (async () => {
    registerFileSystemOverlay(1, tauriFs);
    registerPadoDefaults(padoDefaults);
    const userSettings = await readUserSettings();
    const wrapper = new MonacoVscodeApiWrapper({
      $type: "extended",
      viewsConfig: {
        $type: "EditorService",
        openEditorFunc: (ref, options, sideBySide) => openEditorHandler(ref, options, sideBySide),
      },
      userConfiguration: { json: userSettings },
      monacoWorkerFactory: configureWorkers,
      // Runs installed web extensions (from Open VSX) in a worker; see ./extensions.
      advanced: { enableExtHostWorker: true },
    });
    await wrapper.start();
    await syncUserSettings();
  })();
  return ready;
}

export { monaco, createModelReference };

