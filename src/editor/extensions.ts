// VS Code extensions from Open VSX. A VSIX is downloaded, checked against its published SHA-256,
// unpacked into the app's data folder and registered with the web worker extension host. Web
// extensions run fully; Node-only ones still bring their declarative parts (grammars, snippets,
// themes, settings) but not their code. The Microsoft Marketplace may only serve Microsoft
// products, so it is not used.
import { unzipSync } from "fflate";
import { ExtensionHostKind, registerExtension, type IExtensionManifest } from "@codingame/monaco-vscode-api/extensions";
import { getService, IWorkbenchThemeService } from "@codingame/monaco-vscode-api/services";
import { setSetting, setting } from "./settings";
import { extensions as extIpc, fs, type DirEntry, type GateFinding } from "../lib/ipc";
import { extensionFindings } from "../agents/incoming";

const decoder = new TextDecoder();
const OPEN_VSX = "https://open-vsx.org/api";
/** Written beside each unpacked extension: what Open VSX said about it. */
const META_FILE = ".pado.json";

export interface Listing {
  id: string;
  namespace: string;
  name: string;
  displayName: string;
  description: string;
  version: string;
  icon?: string;
  downloads: number;
  download: string;
  sha256?: string;
  /** Open VSX has checked the publisher. */
  verified?: boolean;
  license?: string;
  deprecated?: boolean;
}

export interface Installed {
  id: string;
  displayName: string;
  description: string;
  version: string;
  icon?: string;
  /** Has a browser entry point, so its code runs here. */
  runs: boolean;
  /** Has code that only runs under Node.js; only its declarative parts work here. */
  nodeOnly: boolean;
  themes: { id: string; label: string }[];
}

type Raw = Record<string, any>;

function toListing(e: Raw): Listing {
  return {
    id: `${e.namespace}.${e.name}`,
    namespace: e.namespace,
    name: e.name,
    displayName: e.displayName || e.name,
    description: e.description ?? "",
    version: e.version,
    icon: e.files?.icon,
    downloads: e.downloadCount ?? 0,
    download: e.files?.download,
    sha256: e.files?.sha256,
    verified: e.verified,
    license: e.license,
    deprecated: e.deprecated,
  };
}

/** Open VSX search; with no query, the most downloaded. */
export async function search(query: string): Promise<Listing[]> {
  const params = new URLSearchParams({ size: "30", ...(query.trim() ? { query: query.trim() } : { sortBy: "downloadCount", sortOrder: "desc" }) });
  const res = await fetch(`${OPEN_VSX}/-/search?${params}`);
  if (!res.ok) throw new Error(`Open VSX 검색 실패 (${res.status})`);
  const json = await res.json();
  return (json.extensions ?? []).map(toListing).filter((l: Listing) => l.download);
}

/** One extension by id ("publisher.name"), or null when Open VSX doesn't have it. */
export async function lookup(id: string): Promise<Listing | null> {
  const dot = id.indexOf(".");
  if (dot < 1) return null;
  const res = await fetch(`${OPEN_VSX}/${encodeURIComponent(id.slice(0, dot))}/${encodeURIComponent(id.slice(dot + 1))}`).catch(() => null);
  if (!res?.ok) return null;
  const e = await res.json();
  return e.files?.download ? toListing(e) : null;
}

async function sha256Hex(bytes: Uint8Array) {
  const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

let rootDir: Promise<string> | null = null;
const root = () => (rootDir ??= extIpc.dir());

/** An extension downloaded, verified and unpacked in memory, with the gate's findings; nothing written yet. */
export interface Prepared {
  item: Listing;
  files: Record<string, Uint8Array>;
  findings: GateFinding[];
}

/** Downloads, verifies and unpacks an extension, then loads it. */
export async function install(item: Listing, onStep?: (text: string) => void): Promise<void> {
  await commit(await prepare(item, onStep), onStep);
}

/**
 * Downloads and verifies an extension and checks what it is (publisher, use, what it can do, and
 * what changed from the installed version), without writing anything.
 */
export async function prepare(listing: Listing, onStep?: (text: string) => void): Promise<Prepared> {
  // The full entry: search results leave out the publisher check and the license.
  const item = (await lookup(listing.id).catch(() => null)) ?? listing;
  onStep?.("내려받는 중…");
  const res = await fetch(item.download);
  if (!res.ok) throw new Error(`내려받기 실패 (${res.status})`);
  const bytes = new Uint8Array(await res.arrayBuffer());
  if (item.sha256) {
    const want = (await (await fetch(item.sha256)).text()).trim().split(/\s+/)[0].toLowerCase();
    if (want && (await sha256Hex(bytes)) !== want) throw new Error("파일 검증(SHA-256)에 실패해서 설치하지 않았어요");
  }
  onStep?.("푸는 중…");
  const files = unzipSync(bytes, { filter: (f) => f.name.startsWith("extension/") && !f.name.endsWith("/") });
  if (!files["extension/package.json"]) throw new Error("확장 패키지에 package.json이 없어요");

  // The id names the folder and entry names become paths under it: nothing may point outside it.
  if (!/^[\w-]+\.[\w.-]+$/.test(item.id) || item.id.includes("..")) throw new Error(`잘못된 확장 이름이에요: ${item.id}`);
  const rels = Object.keys(files).map((name) => name.slice("extension/".length));
  const bad = rels.find((rel) => rel.split(/[\\/]/).some((part) => !part || part === "." || part === ".." || part.includes(":")));
  if (bad !== undefined) throw new Error(`확장 패키지에 잘못된 경로가 있어 설치하지 않았어요: ${bad}`);

  const manifest = JSON.parse(decoder.decode(files["extension/package.json"]));
  const previous = await readJson(`${await root()}/${item.id}/package.json`).catch(() => undefined);
  const findings = extensionFindings(
    { id: item.id, verified: item.verified, license: item.license, downloads: item.downloads, deprecated: item.deprecated, sha256: item.sha256 },
    manifest,
    previous,
  );
  return { item, files, findings };
}

/** Writes a prepared extension into Pado's extensions folder (replacing the installed one) and loads it. */
export async function commit({ item, files }: Prepared, onStep?: (text: string) => void): Promise<void> {
  await uninstall(item.id);
  // Forward slashes work on every platform, Windows included.
  const dir = `${await root()}/${item.id}`;
  for (const [name, data] of Object.entries(files)) {
    await fs.writeFile(`${dir}/${name.slice("extension/".length)}`, data);
  }
  const meta = { displayName: item.displayName, description: item.description, version: item.version, icon: item.icon };
  await fs.writeFile(`${dir}/${META_FILE}`,new TextEncoder().encode(JSON.stringify(meta)));
  onStep?.("불러오는 중…");
  await load(item.id);
}

const readJson =async (path: string) => JSON.parse(decoder.decode(await fs.readFile(path)));

async function walk(dir: string, base = ""): Promise<string[]> {
  const out: string[] = [];
  for (const e of (await fs.readDir(dir)) as DirEntry[]) {
    const rel = base ? `${base}/${e.name}` : e.name;
    if (e.is_dir) out.push(...(await walk(e.path, rel)));
    else if (e.name !== META_FILE) out.push(rel);
  }
  return out;
}

const MIME: Record<string, string> = {
  js: "text/javascript", mjs: "text/javascript", cjs: "text/javascript", json: "application/json", css: "text/css",
  html: "text/html", svg: "image/svg+xml", png: "image/png", jpg: "image/jpeg", gif: "image/gif", wasm: "application/wasm",
  woff: "font/woff", woff2: "font/woff2", ttf: "font/ttf", md: "text/markdown", txt: "text/plain",
};

/** What is registered with the extension host, by extension id (set before loading finishes). */
const loaded = new Map<string, Promise<{ dispose: () => Promise<void> } | null>>();

// Pado's own URL scheme serves the extensions folder (src-tauri/src/extensions.rs) to this page.
// The extension host worker can't use that scheme (WebView2 does not route a Web Worker's requests
// to app schemes) nor this page's blob: URLs, so the code it fetches is handed over as data: URLs.
// Code that loads more files relative to itself (webpack chunks) therefore can't run yet.
const SCHEME_BASE = navigator.userAgent.includes("Windows") ? "http://padoext.localhost" : "padoext://localhost";
const fileUrl = (id: string, rel: string) => `${SCHEME_BASE}/${encodeURIComponent(id)}/${rel.split("/").map(encodeURIComponent).join("/")}`;

/** Registers one unpacked extension with the extension host. Loads each extension once. */
function load(id: string) {
  let entry = loaded.get(id);
  if (!entry) {
    entry = register(id).catch((e) => {
      loaded.delete(id);
      throw e;
    });
    loaded.set(id, entry);
  }
  return entry;
}

async function register(id: string) {
  const dir = `${await root()}/${id}`;
  const manifest = (await readJson(`${dir}/package.json`)) as IExtensionManifest & { browser?: string };
  const ext = registerExtension(manifest, ExtensionHostKind.LocalWebWorker);
  // Published packages often carry their development node_modules; a browser bundle doesn't need them.
  const skipModules = !(manifest.browser ?? "").includes("node_modules");
  for (const rel of await walk(dir)) {
    if (skipModules && rel.startsWith("node_modules/")) continue;
    const ext_ = rel.split(".").pop()?.toLowerCase() ?? "";
    const type = MIME[ext_] ?? "application/octet-stream";
    let url = fileUrl(id, rel);
    if (WORKER_FETCHED.has(ext_)) {
      const data = await fs.readFile(`${dir}/${rel}`);
      url = await dataUrl(data, type);
    }
    // Paths are relative to the extension, without a leading slash, as the built-in extensions register them.
    ext.registerFileUrl(rel, url, { mimeType: type });
  }
  await ext.whenReady().catch(() => {});
  return { dispose: () => ext.dispose() };
}

function dataUrl(data: Uint8Array, type: string) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(new Blob([data as BlobPart], { type }));
  });
}

/** Files the extension host worker loads itself: the extension's code. */
const WORKER_FETCHED = new Set(["js", "mjs", "cjs", "wasm"]);

export async function uninstall(id: string) {
  const entry = await loaded.get(id)?.catch(() => null);
  loaded.delete(id);
  await entry?.dispose().catch(() => {});
  await extIpc.remove(id);
}

export async function listInstalled(): Promise<Installed[]> {
  const dir = await root();
  const out: Installed[] = [];
  for (const e of await fs.readDir(dir).catch(() => [] as DirEntry[])) {
    if (!e.is_dir) continue;
    try {
      const m = await readJson(`${e.path}/package.json`);
      const meta = await readJson(`${e.path}/${META_FILE}`).catch(() => ({}));
      out.push({
        id: e.name,
        displayName: meta.displayName ?? m.displayName ?? m.name,
        description: meta.description ?? m.description ?? "",
        version: m.version,
        icon: meta.icon,
        runs: !!m.browser,
        nodeOnly: !!m.main && !m.browser,
        themes: (m.contributes?.themes ?? []).map((t: Raw) => ({ id: t.id ?? t.label, label: t.label ?? t.id })),
      });
    } catch {
      // A broken folder is skipped; it can be removed and installed again.
    }
  }
  return out;
}

let startup: Promise<void> | null = null;

/** Loads every installed extension, once; called when the editor services are up. */
export function loadInstalled() {
  startup ??= (async () => {
    for (const e of await listInstalled()) await load(e.id).catch((err) => console.warn("extension", e.id, err));
    // A theme from an extension can only apply once that extension is registered. Settings
    // already name it, so writing it again changes nothing; the theme service is asked directly.
    const theme = savedTheme();
    if (theme) await applyTheme(theme).catch((err) => console.warn("theme", theme, err));
  })();
  return startup;
}

async function applyTheme(theme: string) {
  const service = await getService(IWorkbenchThemeService);
  const found = (await service.getColorThemes()).find((t) => t.settingsId === theme || t.label === theme || t.id === theme);
  if (found && service.getColorTheme().id !== found.id) await service.setColorTheme(found.id, undefined);
}

/** Pado Ink, from src/themes. */
export const DEFAULT_THEME = "Pado Ink";

/** The color theme in settings (a theme's id or label), if one was chosen. */
export function savedTheme(): string | null {
  const theme = setting<string>("workbench.colorTheme", DEFAULT_THEME);
  return theme === DEFAULT_THEME ? null : theme;
}

/** Switches the color theme and keeps it in settings.json. */
export async function setTheme(theme: string) {
  await setSetting("workbench.colorTheme", theme);
}
