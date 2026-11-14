// Finding skills and MCP servers across sources (see docs/marketplace-plan.md): the official MCP
// Registry, GitHub repositories tagged as agent skills, and Pado's own picks. Skills then go
// through the skills panel's download-and-check flow; MCP servers get an install plan built from
// the registry's data, pinned to an exact version, which the user confirms in Pado's own dialog.
import { getState, setState } from "../lib/state";
import { parseGithub, recommended, tree } from "./skills";

export type MarketSource = "registry" | "github" | "pado" | "market";

/** An MCP server as a plugin's `.mcp.json` (or marketplace entry) describes it. */
export interface McpConfig {
  command: string;
  args?: string[];
  env?: Record<string, string>;
}

export interface MarketItem {
  kind: "skill" | "mcp";
  source: MarketSource;
  /** Unique within its source: the registry name, `owner/repo`, or the skill folder. */
  id: string;
  title: string;
  description?: string;
  /** Where to read more: the repository, usually. */
  url?: string;
  stars?: number;
  license?: string;
  updated?: string;
  version?: string;
  /** For a skill: the GitHub address the skills panel loads. */
  address?: string;
  /** For an MCP server from the registry. */
  server?: RegistryServer;
  /** For an MCP server from a marketplace plugin. */
  mcpConfig?: McpConfig;
  /** The marketplace (`owner/repo`) it is listed in. */
  market?: string;
  /** Why it can't be installed here yet (a remote-only server, a package Pado can't run). */
  unsupported?: string;
}

// ---------------------------------------------------------------------------- MCP Registry

const REGISTRY = "https://registry.modelcontextprotocol.io/v0.1/servers";

interface Argument {
  type: "positional" | "named";
  name?: string;
  value?: string;
  valueHint?: string;
  default?: string;
  isRequired?: boolean;
  description?: string;
}

export interface EnvVar {
  name: string;
  description?: string;
  isRequired?: boolean;
  isSecret?: boolean;
  default?: string;
}

interface Package {
  registryType: string;
  identifier: string;
  version?: string;
  runtimeHint?: string;
  transport?: { type: string };
  runtimeArguments?: Argument[];
  packageArguments?: Argument[];
  environmentVariables?: EnvVar[];
}

export interface RegistryServer {
  name: string;
  title?: string;
  description?: string;
  version: string;
  repository?: { url?: string };
  websiteUrl?: string;
  packages?: Package[];
  remotes?: Remote[];
}

interface Remote {
  type: string;
  /** May hold `{name}` placeholders, described in `variables`. */
  url: string;
  variables?: Record<string, { description?: string; isRequired?: boolean; isSecret?: boolean; default?: string }>;
  /** `value` may hold `{name}` placeholders ("Bearer {api_key}"). */
  headers?: (EnvVar & { value?: string })[];
}

/** A package Pado can start on Windows: npm through npx, PyPI through uvx, over stdio. */
function runnable(s: RegistryServer) {
  return s.packages?.find((p) => (p.transport?.type ?? "stdio") === "stdio" && (p.registryType === "npm" || p.registryType === "pypi"));
}

/** A remote server every agent can reach: streamable HTTP (not the older SSE). */
const remoteOf = (s: RegistryServer) => s.remotes?.find((r) => r.type === "streamable-http" && /^https:\/\//.test(r.url));

async function searchRegistry(query: string): Promise<MarketItem[]> {
  const url = `${REGISTRY}?search=${encodeURIComponent(query)}&version=latest&limit=40`;
  const res = await fetch(url);
  if (!res.ok) throw new Error(`MCP 레지스트리 응답 오류 (${res.status})`);
  const data = await res.json();
  return (data.servers ?? []).map(({ server: s }: { server: RegistryServer }): MarketItem => {
    const pkg = runnable(s) ?? remoteOf(s);
    const remoteOnly = !s.packages?.length && s.remotes?.length;
    return {
      kind: "mcp",
      source: "registry",
      id: s.name,
      // The last part alone is often just "mcp"; the full name says whose it is.
      title: s.title?.trim() || s.name,
      description: s.description,
      url: s.repository?.url || s.websiteUrl,
      version: s.version,
      server: s,
      unsupported: pkg
        ? undefined
        : remoteOnly
          ? "SSE 방식 원격 서버예요. 원격 서버는 streamable HTTP만 지원해요."
          : `Pado가 아직 실행할 수 없는 패키지예요 (${s.packages?.map((p) => p.registryType).join(", ") || "패키지 없음"}).`,
    };
  });
}

// ---------------------------------------------------------------------------- GitHub

async function searchGithubSkills(query: string): Promise<MarketItem[]> {
  const q = `${query} topic:agent-skills`;
  const res = await fetch(`https://api.github.com/search/repositories?q=${encodeURIComponent(q)}&sort=stars&per_page=20`, {
    headers: { Accept: "application/vnd.github+json" },
  });
  if (res.status === 403 || res.status === 429) throw new Error("GitHub 검색 한도(분당 10번)에 걸렸어요. 잠시 뒤 다시 찾아 주세요.");
  if (!res.ok) throw new Error(`GitHub 응답 오류 (${res.status})`);
  const data = await res.json();
  return (data.items ?? []).map((r: any): MarketItem => ({
    kind: "skill",
    source: "github",
    id: r.full_name,
    title: r.full_name,
    description: r.description ?? undefined,
    url: r.html_url,
    stars: r.stargazers_count,
    license: r.license?.spdx_id && r.license.spdx_id !== "NOASSERTION" ? r.license.spdx_id : undefined,
    updated: r.pushed_at,
    address: `github.com/${r.full_name}`,
  }));
}

// ---------------------------------------------------------------------------- Pado's picks

async function padoPicks(query: string): Promise<MarketItem[]> {
  const q = query.trim().toLowerCase();
  return (await recommended()).filter((r) => !q || `${r.title} ${r.why} ${r.found.name}`.toLowerCase().includes(q)).map((r) => ({
    kind: "skill",
    source: "pado",
    id: r.found.name,
    title: r.title,
    description: r.why,
    url: `https://github.com/${r.found.repo}`,
    address: `github.com/${r.found.repo}/tree/HEAD/${r.found.dir}`,
  }));
}

// ---------------------------------------------------------------------------- Marketplaces

/** Marketplaces: GitHub repositories with a `.claude-plugin/marketplace.json` (the Claude Code
 *  plugin format). The user's list, kept between runs; Anthropic's skills and Pado's own pack
 *  (skill-packs/pado-skills, published as WRL-SPR/pado-skills) to start. */
const SOURCES_KEY = "pado.marketSources";
const PADO_PACK = "WRL-SPR/pado-skills";
export const marketSources = () => {
  // A list saved before Pado's pack existed gets it once; removing it afterwards sticks.
  if (!getState<boolean>("pado.marketSources.padoPack", false)) {
    const saved = getState<string[] | null>(SOURCES_KEY, null);
    if (saved && !saved.includes(PADO_PACK)) setState(SOURCES_KEY, [...saved, PADO_PACK]);
    setState("pado.marketSources.padoPack", true);
  }
  return getState<string[]>(SOURCES_KEY, ["anthropics/skills", PADO_PACK]);
};

/** Adds a marketplace by its GitHub address; checks that it has a marketplace.json first. */
export async function addMarketSource(address: string) {
  const { repo } = await parseGithub(address);
  if (marketSources().some((r) => r.toLowerCase() === repo.toLowerCase())) return repo;
  const items = await loadMarketplace(repo);
  if (!items.length) throw new Error("이 저장소의 marketplace.json에서 스킬이나 MCP를 찾지 못했어요.");
  setState(SOURCES_KEY, [...marketSources(), repo]);
  cache.clear();
  return repo;
}

export function removeMarketSource(repo: string) {
  setState(SOURCES_KEY, marketSources().filter((r) => r !== repo));
  cache.clear();
}

const join = (...parts: string[]) => parts.map((p) => p.replace(/^\.\/?/, "").replace(/\/+$/, "")).filter(Boolean).join("/");
const loaded = new Map<string, Promise<MarketItem[]>>();

/** Everything one marketplace lists, pinned to its current commit. */
export function loadMarketplace(repo: string): Promise<MarketItem[]> {
  let p = loaded.get(repo);
  if (!p) {
    p = readMarketplace(repo);
    p.catch(() => loaded.delete(repo));
    loaded.set(repo, p);
  }
  return p;
}

async function readMarketplace(repo: string): Promise<MarketItem[]> {
  const { commit, items: files } = await tree(repo);
  const raw = (path: string) =>
    fetch(`https://raw.githubusercontent.com/${repo}/${commit}/${path.split("/").map(encodeURIComponent).join("/")}`).then((r) => {
      if (!r.ok) throw new Error(`${path}을 읽지 못했어요 (${r.status})`);
      return r.json();
    });
  const has = (path: string) => files.some((f) => f.path === path && f.type === "blob");
  if (!has(".claude-plugin/marketplace.json")) throw new Error(`${repo}에 .claude-plugin/marketplace.json이 없어요.`);
  const manifest = await raw(".claude-plugin/marketplace.json");
  const out: MarketItem[] = [];
  for (const plugin of Array.isArray(manifest.plugins) ? manifest.plugins : []) {
    const name = String(plugin.name ?? "");
    const description = typeof plugin.description === "string" ? plugin.description : undefined;
    // A plugin kept in another repository: its skills are found when it is opened.
    if (plugin.source && typeof plugin.source === "object") {
      const other = plugin.source.source === "github" ? String(plugin.source.repo ?? "") : "";
      if (/^[\w.-]+\/[\w.-]+$/.test(other))
        out.push({ kind: "skill", source: "market", market: repo, id: `${repo}:${name}`, title: name, description, url: `https://github.com/${other}`, address: `github.com/${other}` });
      continue;
    }
    const base = join(typeof plugin.source === "string" ? plugin.source : "");
    const dirs: string[] = Array.isArray(plugin.skills)
      ? plugin.skills.map((s: unknown) => join(base, String(s)))
      : files.filter((f) => f.type === "blob" && new RegExp(`^${base ? `${base}/` : ""}skills/[^/]+/SKILL\\.md$`).test(f.path)).map((f) => f.path.replace(/\/SKILL\.md$/, ""));
    for (const dir of dirs.filter((d) => has(`${d}/SKILL.md`))) {
      out.push({
        kind: "skill",
        source: "market",
        market: repo,
        id: `${repo}:${dir}`,
        title: dir.split("/").pop()!,
        description: description && `${name} · ${description}`,
        url: `https://github.com/${repo}/tree/${commit}/${dir}`,
        address: `github.com/${repo}/tree/${commit}/${dir}`,
      });
    }
    // MCP servers: inline in the entry, or in the plugin's .mcp.json.
    let servers = plugin.mcpServers && typeof plugin.mcpServers === "object" ? plugin.mcpServers : null;
    if (!servers && has(join(base, ".mcp.json"))) servers = (await raw(join(base, ".mcp.json")).catch(() => ({}))).mcpServers ?? null;
    for (const [key, cfg] of Object.entries((servers ?? {}) as Record<string, McpConfig>)) {
      if (!cfg || typeof cfg.command !== "string") continue;
      const config = { command: cfg.command, args: (cfg.args ?? []).map(String), env: cfg.env ?? {} };
      out.push({
        kind: "mcp",
        source: "market",
        market: repo,
        id: `${repo}:${name}:${key}`,
        title: key,
        description: description && `${name} · ${description}`,
        url: `https://github.com/${repo}`,
        mcpConfig: config,
        unsupported: packageOf(config) ? undefined : "플러그인 폴더의 파일을 실행하는 서버라 지금은 설치할 수 없어요 (npx·uvx 패키지만 돼요).",
      });
    }
  }
  return out;
}

async function searchMarketplaces(query: string, kind: "all" | "skill" | "mcp"): Promise<MarketItem[]> {
  const q = query.trim().toLowerCase();
  const all = (await Promise.all(marketSources().map((r) => loadMarketplace(r)))).flat();
  return all.filter((i) => (kind === "all" || i.kind === kind) && (!q || `${i.title} ${i.description ?? ""}`.toLowerCase().includes(q)));
}

// ---------------------------------------------------------------------------- Package versions

/** The npm or PyPI package an MCP command line runs, and its pinned version if any. */
export function packageOf(cfg: McpConfig): { runtime: "npx" | "uvx"; name: string; version?: string; rest: string[] } | null {
  let args = [...(cfg.args ?? [])];
  let cmd = cfg.command.toLowerCase().replace(/\.(cmd|exe)$/, "");
  if (cmd === "cmd" && args[0]?.toLowerCase() === "/c") {
    cmd = (args[1] ?? "").toLowerCase().replace(/\.(cmd|exe)$/, "");
    args = args.slice(2);
  }
  if (cmd === "npx") {
    const i = args.findIndex((a) => !a.startsWith("-"));
    if (i < 0) return null;
    const m = /^(@?[^@\s]+)(?:@(.+))?$/.exec(args[i]);
    return m ? { runtime: "npx", name: m[1], version: m[2], rest: args.slice(i + 1) } : null;
  }
  if (cmd === "uvx") {
    const i = args.findIndex((a) => !a.startsWith("-"));
    if (i < 0) return null;
    const m = /^([\w.-]+)(?:==(.+))?$/.exec(args[i]);
    return m ? { runtime: "uvx", name: m[1], version: m[2], rest: args.slice(i + 1) } : null;
  }
  return null;
}

/** The newest released version of an npm or PyPI package. */
export async function latestVersion(runtime: "npx" | "uvx", name: string): Promise<string> {
  if (runtime === "npx") {
    const res = await fetch(`https://registry.npmjs.org/${name.replace("/", "%2F")}/latest`);
    if (!res.ok) throw new Error(`npm에서 ${name}을 찾지 못했어요 (${res.status})`);
    return String((await res.json()).version);
  }
  const res = await fetch(`https://pypi.org/pypi/${encodeURIComponent(name)}/json`);
  if (!res.ok) throw new Error(`PyPI에서 ${name}을 찾지 못했어요 (${res.status})`);
  return String((await res.json()).info.version);
}

// ---------------------------------------------------------------------------- Search

export interface SearchResult {
  items: MarketItem[];
  /** Sources that failed, with why; the others still show. */
  errors: { source: MarketSource; message: string }[];
}

const cache = new Map<string, { at: number; result: SearchResult }>();

/** Searches every source at once; a source that fails doesn't hide the others. */
export async function searchMarket(query: string, kind: "all" | "skill" | "mcp"): Promise<SearchResult> {
  const key = `${kind}:${query.trim().toLowerCase()}`;
  const hit = cache.get(key);
  // GitHub allows ten searches a minute without signing in, so the same search isn't repeated soon.
  if (hit && Date.now() - hit.at < 5 * 60_000) return hit.result;
  const jobs: [MarketSource, Promise<MarketItem[]>][] = [];
  if (kind !== "mcp") jobs.push(["pado", padoPicks(query)]);
  jobs.push(["market", searchMarketplaces(query, kind)]);
  if (kind !== "skill" && query.trim()) jobs.push(["registry", searchRegistry(query.trim())]);
  if (kind !== "mcp" && query.trim()) jobs.push(["github", searchGithubSkills(query.trim())]);
  const settled = await Promise.allSettled(jobs.map(([, p]) => p));
  const result: SearchResult = { items: [], errors: [] };
  settled.forEach((s, i) => {
    if (s.status === "fulfilled") result.items.push(...s.value);
    else result.errors.push({ source: jobs[i][0], message: String((s.reason as Error)?.message ?? s.reason) });
  });
  if (!result.errors.length) cache.set(key, { at: Date.now(), result });
  return result;
}

// ---------------------------------------------------------------------------- Installing an MCP server

/** An argument the user must fill in, or an environment variable to set. */
export interface PlanInput {
  key: string;
  label: string;
  description?: string;
  required: boolean;
  secret: boolean;
  value: string;
}

export interface InstallPlan {
  name: string;
  /** What Pado shows and registers, before user inputs are filled in. */
  runtime: "npx" | "uvx";
  package: string;
  version: string;
  args: { fixed?: string; input?: string; flag?: string }[];
  inputs: PlanInput[];
  env: PlanInput[];
}

// Characters cmd.exe treats specially (npx runs as `cmd /c npx ...`), and spaces only inside
// quotes. Values from the registry or the user are refused rather than escaped.
const SAFE = /^[^&|<>^%"\r\n]*$/;
const IDENT = /^@?[\w.-]+(\/[\w.-]+)?$/;
const VERSION = /^\d+(\.\d+)*([-+][\w.-]+)?$/;

/** Builds a pinned install plan from a registry entry or a marketplace plugin's server; throws
 *  when it can't be installed safely. A marketplace server without a version is pinned to the
 *  package's current release. */
export async function planFor(item: MarketItem): Promise<InstallPlan | RemotePlan> {
  if (item.mcpConfig) return planFromConfig(item.title, item.mcpConfig);
  const s = item.server!;
  const pkg = runnable(s);
  if (!pkg && remoteOf(s)) return remotePlan(item.title, remoteOf(s)!);
  if (!pkg) throw new Error(item.unsupported ?? "설치할 수 있는 패키지가 없어요.");
  const version = pkg.version ?? s.version;
  if (!IDENT.test(pkg.identifier)) throw new Error(`패키지 이름이 이상해요: ${pkg.identifier}`);
  if (!version || !VERSION.test(version)) throw new Error(`정확한 버전이 없어요 (${version || "없음"}). 버전을 고정할 수 없어 설치하지 않아요.`);
  const inputs: PlanInput[] = [];
  const args: InstallPlan["args"] = [];
  const all = [...(pkg.runtimeArguments ?? []).filter((a) => !(a.type === "positional" && a.value === "-y")), ...(pkg.packageArguments ?? [])];
  all.forEach((a, i) => {
    const flag = a.type === "named" ? a.name : undefined;
    const fixed = a.value ?? (a.isRequired ? undefined : a.default);
    if (fixed !== undefined) return args.push({ flag, fixed });
    if (!a.isRequired) return;
    const key = `arg${i}`;
    inputs.push({ key, label: a.name ?? a.valueHint ?? `값 ${i + 1}`, description: a.description, required: true, secret: false, value: a.default ?? "" });
    args.push({ flag, input: key });
  });
  const env = (pkg.environmentVariables ?? []).map((e) => ({
    key: e.name,
    label: e.name,
    description: e.description,
    required: !!e.isRequired,
    secret: !!e.isSecret,
    value: e.default ?? "",
  }));
  return { name: item.title, runtime: pkg.registryType === "npm" ? "npx" : "uvx", package: pkg.identifier, version, args, inputs, env };
}

async function planFromConfig(name: string, cfg: McpConfig): Promise<InstallPlan> {
  const pkg = packageOf(cfg);
  if (!pkg) throw new Error("플러그인 폴더의 파일을 실행하는 서버라 지금은 설치할 수 없어요 (npx·uvx 패키지만 돼요).");
  if (!IDENT.test(pkg.name)) throw new Error(`패키지 이름이 이상해요: ${pkg.name}`);
  const version = pkg.version && VERSION.test(pkg.version) ? pkg.version : await latestVersion(pkg.runtime, pkg.name);
  if (!VERSION.test(version)) throw new Error(`정확한 버전을 알 수 없어요 (${version}).`);
  // `${VAR}` placeholders mean "the user's value goes here".
  const env = Object.entries(cfg.env ?? {}).map(([key, v]) => ({
    key,
    label: key,
    required: true,
    secret: /key|token|secret|password/i.test(key),
    value: /\$\{[^}]*\}/.test(String(v)) ? "" : String(v),
  }));
  return { name, runtime: pkg.runtime, package: pkg.name, version, args: pkg.rest.map((fixed) => ({ fixed })), inputs: [], env };
}

/** A remote (streamable HTTP) server: its address and headers, with the values the user fills in. */
export interface RemotePlan {
  name: string;
  url: string;
  /** For `{name}` placeholders in the address (key `url:name`) and in headers (key `h:Header:name`, or `h:Header` for the whole value). */
  inputs: PlanInput[];
  headers: { name: string; template: string; secret: boolean }[];
}

const PLACEHOLDER = /\{([\w.-]+)\}/g;
const placeholders = (s: string) => [...s.matchAll(PLACEHOLDER)].map((m) => m[1]);
const looksSecret = (name: string) => /key|token|secret|password|auth/i.test(name);

function remotePlan(name: string, r: Remote): RemotePlan {
  const inputs: PlanInput[] = [];
  for (const v of new Set(placeholders(r.url))) {
    const d = r.variables?.[v];
    inputs.push({ key: `url:${v}`, label: v, description: d?.description, required: d?.isRequired ?? true, secret: !!d?.isSecret, value: d?.default ?? "" });
  }
  const headers = (r.headers ?? []).map((h) => {
    const secret = !!h.isSecret || looksSecret(h.name);
    const template = h.value ?? `{}`;
    const names = h.value ? placeholders(h.value) : [""];
    for (const v of new Set(names)) {
      inputs.push({
        key: v ? `h:${h.name}:${v}` : `h:${h.name}`,
        label: v ? `${h.name} · ${v}` : h.name,
        description: h.description,
        required: !!h.isRequired,
        secret,
        value: v ? "" : (h.default ?? ""),
      });
    }
    return { name: h.name, template, secret };
  });
  return { name, url: r.url, inputs, headers };
}

/** The address and headers with the user's values put in; throws when a required one is empty. */
export function remoteValues(plan: RemotePlan, values: Record<string, string>) {
  const get = (i: PlanInput) => (values[i.key] ?? i.value).trim();
  for (const i of plan.inputs) if (i.required && !get(i)) throw new Error(`${i.label} 값을 넣어 주세요.`);
  const byKey = new Map(plan.inputs.map((i) => [i.key, get(i)]));
  const url = plan.url.replace(PLACEHOLDER, (_, v) => encodeURIComponent(byKey.get(`url:${v}`) ?? ""));
  const headers: Record<string, string> = {};
  const secrets: string[] = [];
  for (const h of plan.headers) {
    const whole = byKey.get(`h:${h.name}`);
    const filled = h.template === "{}" ? (whole ?? "") : h.template.replace(PLACEHOLDER, (_, v) => byKey.get(`h:${h.name}:${v}`) ?? "");
    // An optional header left empty ("Bearer " with no token) is left out.
    const vars = h.template === "{}" ? [whole] : placeholders(h.template).map((v) => byKey.get(`h:${h.name}:${v}`));
    if (vars.length && vars.every((v) => !v)) continue;
    if (/[\r\n]/.test(filled)) throw new Error(`${h.name} 값에 줄바꿈은 쓸 수 없어요.`);
    headers[h.name] = filled;
    if (h.secret) secrets.push(h.name);
  }
  return { url, headers, secrets };
}

const quote = (v: string) => (/\s/.test(v) ? `"${v}"` : v);

/** The command line to register, with the user's inputs filled in; throws on unsafe values. */
export function commandLine(plan: InstallPlan, values: Record<string, string>): string {
  const parts =
    plan.runtime === "npx"
      ? ["cmd", "/c", "npx", "-y", `${plan.package}@${plan.version}`]
      : ["uvx", `${plan.package}==${plan.version}`];
  for (const a of plan.args) {
    const v = a.input !== undefined ? (values[a.input] ?? "").trim() : (a.fixed ?? "");
    if (a.input !== undefined && !v) throw new Error("필요한 값을 모두 채워 주세요.");
    if (!SAFE.test(v) || (a.flag && !SAFE.test(a.flag))) throw new Error(`쓸 수 없는 글자가 있는 값이에요: ${v}`);
    if (a.flag) parts.push(a.flag);
    if (v) parts.push(quote(v));
  }
  return parts.join(" ");
}

/** Environment variables to register: filled ones only; throws when a required one is empty. */
export function envValues(plan: InstallPlan, values: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const e of plan.env) {
    const v = (values[`env:${e.key}`] ?? e.value).trim();
    if (!v && e.required) throw new Error(`${e.key} 값을 넣어 주세요.`);
    if (v) out[e.key] = v;
  }
  return out;
}
