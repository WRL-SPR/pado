// Pado's own color themes, registered as a built-in extension like VS Code's default themes, so
// they are there before the editor services start (no flash of another theme on launch).
import { registerExtension, type RegisterLocalExtensionResult } from "@codingame/monaco-vscode-api/extensions";
import inkUrl from "./pado-ink-color-theme.json?url";
import paperUrl from "./pado-paper-color-theme.json?url";

export const PADO_INK = "Pado Ink";
export const PADO_PAPER = "Pado Paper";

// Once per page: a hot update during development would register the same files again and fail.
const page = globalThis as { padoThemes?: boolean };
if (!page.padoThemes) {
  page.padoThemes = true;
  const { registerFileUrl } = registerExtension(
    {
      name: "pado-themes",
      publisher: "pado",
      version: "1.0.0",
      engines: { vscode: "*" },
      contributes: {
        themes: [
          { id: PADO_INK, label: PADO_INK, uiTheme: "vs-dark", path: "./pado-ink-color-theme.json" },
          { id: PADO_PAPER, label: PADO_PAPER, uiTheme: "vs", path: "./pado-paper-color-theme.json" },
        ],
      },
    },
    undefined,
    { system: true },
    // With no extension host (themes have no code) it still serves files, as VS Code's default themes do.
  ) as RegisterLocalExtensionResult;
  registerFileUrl("pado-ink-color-theme.json", inkUrl, { mimeType: "application/json" });
  registerFileUrl("pado-paper-color-theme.json", paperUrl, { mimeType: "application/json" });
}
