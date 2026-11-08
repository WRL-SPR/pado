// Bringing settings and extensions over from the editors on this computer: VS Code and the editors
// built on it share one file layout. Extensions come from Open VSX, so ones published only on
// Microsoft's marketplace are listed as missing.
import { fs, system } from "../lib/ipc";
import { install, listInstalled, lookup } from "../editor/extensions";
import { setSetting } from "../editor/settings";

export interface Source {
  id: string;
  label: string;
  /** The installed app's own icon (a data: URL), read from its install folder. */
  icon?: string;
  /** BrandLogo name, for when the app isn't installed; otherwise a letter is shown. */
  logo?: string;
  /** Not on this computer; listed so it's clear what can be imported. */
  absent?: boolean;
  settings?: Record<string, unknown>;
  hasKeybindings: boolean;
  extensions: string[];
  /** Found, but its settings are in another format Pado can't read yet. */
  unsupported?: string;
}

/**
 * VS Code and the editors built on it: settings folder under %APPDATA%, extensions folder under
 * the home folder, and install folder names under %LOCALAPPDATA%\Programs or Program Files.
 */
const VSCODE_FAMILY: { id: string; label: string; logo?: string; user: string; ext: string; app: string[] }[] = [
  { id: "vscode", label: "VS Code", user: "Code", ext: ".vscode", app: ["Microsoft VS Code"] },
  { id: "insiders", label: "VS Code Insiders", user: "Code - Insiders", ext: ".vscode-insiders", app: ["Microsoft VS Code Insiders"] },
  { id: "cursor", label: "Cursor", logo: "cursor", user: "Cursor", ext: ".cursor", app: ["cursor", "Cursor"] },
  { id: "windsurf", label: "Windsurf", logo: "windsurf", user: "Windsurf", ext: ".windsurf", app: ["Windsurf"] },
  { id: "antigravity", label: "Antigravity", logo: "antigravity", user: "Antigravity", ext: ".antigravity", app: ["Antigravity"] },
  { id: "kiro", label: "Kiro", logo: "kiro", user: "Kiro", ext: ".kiro", app: ["Kiro"] },
  { id: "trae", label: "Trae", logo: "trae", user: "Trae", ext: ".trae", app: ["Trae"] },
  { id: "vscodium", label: "VSCodium", logo: "vscodium", user: "VSCodium", ext: ".vscode-oss", app: ["VSCodium"] },
  { id: "positron", label: "Positron", logo: "posit", user: "Positron", ext: ".positron", app: ["Positron"] },
];

/** Other editors: found and named, but not imported yet. */
const OTHERS: { id: string; label: string; logo: string; dir: string; reason: string }[] = [
  { id: "jetbrains", label: "JetBrains IDE", logo: "jetbrains", dir: "JetBrains", reason: "설정 형식(XML)이 달라 아직 가져올 수 없어요" },
  { id: "zed", label: "Zed", logo: "zed", dir: "Zed", reason: "설정 형식이 달라 아직 가져올 수 없어요" },
];
const decoder = new TextDecoder();

/** settings.json allows comments and trailing commas. */
function parseJsonc(text: string): unknown {
  let out = "";
  let inString = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (inString) {
      out += c;
      if (c === "\\") out += text[++i] ?? "";
      else if (c === '"') inString = false;
    } else if (c === '"') {
      inString = true;
      out += c;
    } else if (c === "/" && text[i + 1] === "/") {
      while (i < text.length && text[i] !== "\n") i++;
    } else if (c === "/" && text[i + 1] === "*") {
      i = text.indexOf("*/", i + 2);
      if (i < 0) break;
      i++;
    } else out += c;
  }
  return JSON.parse(out.replace(/,(\s*[}\]])/g, "$1"));
}

const readText = (path: string) => fs.readFile(path).then((b) => decoder.decode(b), () => null);

async function envDirs() {
  const env = (name: string) => system.run("cmd", ["/C", `echo %${name}%`]).then((r) => r.output.trim(), () => "");
  return { appData: await env("APPDATA"), home: await env("USERPROFILE"), local: await env("LOCALAPPDATA"), programs: await env("ProgramFiles") };
}

const ICON = "resources\\app\\resources\\win32\\code_150x150.png";

/** The app's own tile icon. Newer installs keep the app in a versioned subfolder. */
async function appIcon(dirs: string[]): Promise<string | undefined> {
  for (const dir of dirs) {
    const candidates = [dir, ...(await fs.readDir(dir).catch(() => [])).filter((e) => e.is_dir).map((e) => e.path)];
    for (const base of candidates) {
      const bytes = await fs.readFile(`${base}\\${ICON}`).catch(() => null);
      if (bytes) return `data:image/png;base64,${btoa(String.fromCharCode(...bytes))}`;
    }
  }
  return undefined;
}

/** Every editor Pado can import from: the ones on this computer first, the rest dimmed. */
export async function findSources(): Promise<Source[]> {
  const { appData, home, local, programs } = await envDirs();
  if (!appData || !home) return [];
  const found: Source[] = [];
  const absent: Source[] = [];
  for (const e of VSCODE_FAMILY) {
    const user = `${appData}\\${e.user}\\User`;
    const settingsText = await readText(`${user}\\settings.json`);
    let settings: Record<string, unknown> | undefined;
    try {
      settings = settingsText ? (parseJsonc(settingsText) as Record<string, unknown>) : undefined;
    } catch {
      settings = undefined;
    }
    const hasKeybindings = (await readText(`${user}\\keybindings.json`)) !== null;
    let extensions: string[] = [];
    try {
      const list = JSON.parse((await readText(`${home}\\${e.ext}\\extensions\\extensions.json`)) ?? "[]") as { identifier?: { id?: string } }[];
      extensions = [...new Set(list.map((x) => x.identifier?.id?.toLowerCase()).filter((x): x is string => !!x))];
    } catch {
      extensions = [];
    }
    const icon = await appIcon(e.app.flatMap((a) => [`${local}\\Programs\\${a}`, `${programs}\\${a}`]));
    if (settings || hasKeybindings || extensions.length) found.push({ id: e.id, label: e.label, icon, logo: e.logo, settings, hasKeybindings, extensions });
    else absent.push({ id: e.id, label: e.label, icon, logo: e.logo, absent: true, hasKeybindings: false, extensions: [] });
  }
  for (const o of OTHERS) {
    const here = await fs.stat(`${appData}\\${o.dir}`).then((s) => s.is_dir, () => false);
    (here ? found : absent).push({ id: o.id, label: o.label, logo: o.logo, hasKeybindings: false, extensions: [], unsupported: o.reason, absent: !here });
  }
  // VS Code's logo is not in any open icon set; Insiders borrows the installed VS Code's icon.
  const vscodeIcon = [...found, ...absent].find((s) => s.id === "vscode")?.icon;
  for (const s of [...found, ...absent]) if (s.id === "insiders" && !s.icon) s.icon = vscodeIcon;
  return [...found, ...absent];
}
/**
 * Settings that would not work here: the other editor's theme and icon theme (Pado may not have
 * them), its window and update behaviour, and settings of its own AI features.
 */
const SKIP = [/^workbench\.(colorTheme|iconTheme|productIconTheme|preferred\w*ColorTheme)$/, /^window\./, /^update\./, /^telemetry\./, /^(cursor|windsurf|codeium|kiro|trae|antigravity)\./, /^github\.copilot/, /^pado\./];

/** Copies the settings over; returns how many were taken. */
export async function importSettings(settings: Record<string, unknown>) {
  let n = 0;
  for (const [key, value] of Object.entries(settings)) {
    if (SKIP.some((re) => re.test(key))) continue;
    try {
      await setSetting(key, value);
      n++;
    } catch {
      // A setting this version doesn't know about; skipped.
    }
  }
  return n;
}

export type ExtensionResult = "installed" | "already" | "missing" | "failed";

/** Installs one extension from Open VSX by id. */
export async function importExtension(id: string): Promise<ExtensionResult> {
  if ((await listInstalled()).some((e) => e.id.toLowerCase() === id)) return "already";
  const listing = await lookup(id);
  if (!listing) return "missing";
  try {
    await install(listing);
    return "installed";
  } catch {
    return "failed";
  }
}
