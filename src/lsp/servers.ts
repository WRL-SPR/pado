// Which language server handles which language, and what it needs from the editor. Where each one
// lives, how it starts and how it is installed are decided in src-tauri/src/lsp.rs, by id; servers
// Pado can install by itself go under the app's own data folder, not system-wide.
import * as vscode from "vscode";
import { fs } from "../lib/ipc";

export interface ServerDef {
  id: string;
  name: string;
  /** VSCode language ids this server handles. */
  languages: string[];
  /** Whether Pado installs it by itself; otherwise the user does (shown as `manualInstall`). */
  installable?: boolean;
  manualInstall?: string;
  /** Whether the project uses this tool; servers without it run for every project. */
  appliesTo?(workspace: string): Promise<boolean>;
  /** Answers the server's workspace/configuration requests (the settings VS Code would send). */
  settings?(section: string | undefined, workspace: string): unknown;
  /** Server-to-client requests of its own, answered as its VS Code extension would. */
  requests?: Record<string, (params: unknown) => unknown>;
}

const exists = (p: string) => fs.stat(p).then(() => true, () => false);
const join = (...parts: string[]) => parts.join("\\");

/** Whether package.json lists `name` in any of its dependency groups. */
async function hasDependency(workspace: string, name: string) {
  try {
    const pkg = JSON.parse(new TextDecoder().decode(await fs.readFile(join(workspace, "package.json"))));
    return ["dependencies", "devDependencies", "peerDependencies"].some((k) => pkg[k]?.[name]);
  } catch {
    return false;
  }
}

async function anyExists(workspace: string, names: string[]) {
  for (const n of names) if (await exists(join(workspace, n))) return true;
  return false;
}

const ESLINT_CONFIGS = [
  "eslint.config.js", "eslint.config.mjs", "eslint.config.cjs", "eslint.config.ts", "eslint.config.mts", "eslint.config.cts",
  ".eslintrc", ".eslintrc.js", ".eslintrc.cjs", ".eslintrc.json", ".eslintrc.yml", ".eslintrc.yaml",
];

/** The settings the VS Code ESLint extension sends by default. */
const eslintSettings = (workspace: string) => ({
  validate: "on",
  packageManager: "npm",
  useESLintClass: false,
  experimental: {},
  codeActionOnSave: { enable: false, mode: "all" },
  format: false,
  quiet: false,
  onIgnoredFiles: "off",
  options: {},
  rulesCustomizations: [],
  run: "onType",
  problems: { shortenToSingleLine: false },
  nodePath: null,
  workingDirectory: { mode: "location" },
  codeAction: { disableRuleComment: { enable: true, location: "separateLine" }, showDocumentation: { enable: true } },
  workspaceFolder: { uri: vscode.Uri.file(workspace).toString(), name: workspace.split(/[\\/]/).pop() },
});

/** The settings the VS Code Tailwind CSS IntelliSense extension sends by default. */
const tailwindSettings = {
  emmetCompletions: false,
  includeLanguages: {},
  classAttributes: ["class", "className", "ngClass", "class:list"],
  classFunctions: [],
  suggestions: true,
  hovers: true,
  codeActions: true,
  validate: true,
  showPixelEquivalents: true,
  rootFontSize: 16,
  colorDecorators: true,
  files: { exclude: ["**/.git/**", "**/node_modules/**", "**/.hg/**", "**/.svn/**"] },
  experimental: { classRegex: [], configFile: null },
  lint: {
    cssConflict: "warning", invalidApply: "error", invalidScreen: "error", invalidVariant: "error", invalidConfigPath: "error",
    invalidTailwindDirective: "error", invalidSourceDirective: "error", recommendedVariantOrder: "warning",
    usedBlocklistedClass: "warning", suggestCanonicalClasses: "warning",
  },
};

export const SERVERS: ServerDef[] = [
  {
    id: "typescript",
    name: "TypeScript/JavaScript",
    languages: ["typescript", "typescriptreact", "javascript", "javascriptreact"],
    installable: true,
  },
  {
    // Runs the project's own ESLint (from its node_modules) with the project's config.
    id: "eslint",
    name: "ESLint",
    languages: ["javascript", "javascriptreact", "typescript", "typescriptreact"],
    installable: true,
    appliesTo: async (ws) => (await anyExists(ws, ESLINT_CONFIGS)) || hasDependency(ws, "eslint"),
    settings: (_section, ws) => eslintSettings(ws),
    requests: {
      // 4 = approved: the user opened this project, so its ESLint may run.
      "eslint/confirmESLintExecution": () => 4,
      "eslint/openDoc": () => ({}),
      "eslint/probeFailed": () => ({}),
      "eslint/noLibrary": () => ({}),
    },
  },
  {
    id: "tailwind",
    name: "Tailwind CSS",
    languages: ["html", "css", "javascriptreact", "typescriptreact"],
    installable: true,
    appliesTo: async (ws) =>
      (await hasDependency(ws, "tailwindcss")) || anyExists(ws, ["tailwind.config.js", "tailwind.config.ts", "tailwind.config.cjs", "tailwind.config.mjs"]),
    settings: (section) => (section === "tailwindCSS" ? tailwindSettings : section === "editor" ? { tabSize: 2 } : {}),
  },
  {
    id: "python",
    name: "Python",
    languages: ["python"],
    installable: true,
  },
  {
    id: "csharp",
    name: "C#",
    languages: ["csharp"],
    // A .NET tool; installing it needs the .NET SDK.
    installable: true,
    manualInstall: ".NET SDK가 필요합니다: winget install Microsoft.DotNet.SDK.10",
  },
  {
    id: "cpp",
    name: "C/C++",
    languages: ["c", "cpp"],
    manualInstall: "LLVM(clangd)이 필요합니다: winget install LLVM.LLVM",
  },
];

/** Every server for a language: one for the language itself, plus tools like ESLint or Tailwind. */
export function serversForLanguage(languageId: string) {
  return SERVERS.filter((s) => s.languages.includes(languageId));
}
