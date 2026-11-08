// Finding skills and MCP servers across sources (see docs/marketplace-plan.md): the official MCP
// Registry, GitHub repositories tagged as agent skills, and Pado's own picks. Skills then go
// through the skills panel's download-and-check flow; MCP servers get an install plan built from
// the registry's data, pinned to an exact version, which the user confirms in Pado's own dialog.
import { RECOMMENDED } from "./skills";

export type MarketSource = "registry" | "github" | "pado";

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
  remotes?: { type: string; url: string }[];
}

/** A package Pado can start on Windows: npm through npx, PyPI through uvx, over stdio. */
function runnable(s: RegistryServer) {
  return s.packages?.find((p) => (p.transport?.type ?? "stdio") === "stdio" && (p.registryType === "npm" || p.registryType === "pypi"));
}

async function searchRegistry(query: string): Promise<MarketItem[]> {
  const url = `${REGISTRY}?search=${encodeURIComponent(query)}&version=latest&limit=40`;
  const res = await fetch(url);
  if (!res.ok) throw new Error(`MCP 레지스트리 응답 오류 (${res.status})`);
  const data = await res.json();
  return (data.servers ?? []).map(({ server: s }: { server: RegistryServer }): MarketItem => {
    const pkg = runnable(s);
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
          ? "원격(HTTP) 서버예요. 원격 MCP는 다음 단계에서 지원해요."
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

function padoPicks(query: string): MarketItem[] {
  const q = query.trim().toLowerCase();
  return RECOMMENDED.filter((r) => !q || `${r.title} ${r.why} ${r.found.name}`.toLowerCase().includes(q)).map((r) => ({
    kind: "skill",
    source: "pado",
    id: r.found.name,
    title: r.title,
    description: r.why,
    url: `https://github.com/${r.found.repo}`,
    address: `github.com/${r.found.repo}/tree/HEAD/${r.found.dir}`,
  }));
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
  if (kind !== "mcp") jobs.push(["pado", Promise.resolve(padoPicks(query))]);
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

/** Builds a pinned install plan from a registry entry; throws when it can't be installed safely. */
export function planFor(item: MarketItem): InstallPlan {
  const s = item.server!;
  const pkg = runnable(s);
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
