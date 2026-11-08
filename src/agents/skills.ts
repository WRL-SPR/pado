// Agent skills (the SKILL.md standard): a folder of instructions an agent loads when a task needs
// it. Pado installs a skill into the user-level folders the agents read, so every agent gets it,
// in Pado and outside. A skill from GitHub is held in memory first (pinned to one commit), checked,
// and shown in full; only what the user approved is written.
import { fs, skillDirs } from "../lib/ipc";

/** Which agents read each folder from skillDirs.roots(), in the same order. */
const ROOT_AGENTS = [["Codex", "OpenCode"], ["Claude Code", "OpenCode"], ["Antigravity"]];
const MARKER = ".pado-skill.json";
const MAX_FILES = 200;
const MAX_BYTES = 2_000_000;

export interface Check {
  level: "ok" | "info" | "warn" | "danger";
  text: string;
}

export interface Candidate {
  name: string;
  description: string;
  license?: string;
  /** github.com/owner/repo/tree/<commit>/<dir> */
  source: string;
  commit: string;
  files: { path: string; size: number }[];
  skillMd: string;
  checks: Check[];
  /** Held until installed; never written before that. */
  contents: Map<string, Uint8Array>;
}

export interface InstalledSkill {
  name: string;
  description: string;
  agents: string[];
  folders: string[];
  /** Installed by Pado (so Pado may remove it), with where it came from. */
  pado?: { source: string; installedAt: number; commit?: string };
}

export interface FoundSkill {
  repo: string;
  commit: string;
  dir: string;
  name: string;
}

const decoder = new TextDecoder();

/** name / description / license from SKILL.md's front matter. */
export function frontMatter(md: string): Record<string, string> {
  const m = /^﻿?---\r?\n([\s\S]*?)\r?\n---/.exec(md);
  const out: Record<string, string> = {};
  if (!m) return out;
  let key = "";
  for (const line of m[1].split(/\r?\n/)) {
    const kv = /^([A-Za-z][\w-]*):\s*(.*)$/.exec(line);
    if (kv) {
      key = kv[1];
      out[key] = kv[2].replace(/^["']|["']$/g, "").replace(/^[>|]-?$/, "").trim();
    } else if (key && /^\s+\S/.test(line)) {
      out[key] = `${out[key]} ${line.trim()}`.trim();
    }
  }
  return out;
}

const validName = (name: string) => /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(name);

// ---------------------------------------------------------------------------- Installed

let rootsP: Promise<string[]> | null = null;
const roots = () => (rootsP ??= skillDirs.roots());

/** Every skill in the user-level folders, merged by name. */
export async function listSkills(): Promise<InstalledSkill[]> {
  const byName = new Map<string, InstalledSkill>();
  const all = await roots();
  for (const [i, root] of all.entries()) {
    const entries = await fs.readDir(root).catch(() => []);
    for (const e of entries) {
      if (!e.is_dir || e.name.startsWith(".")) continue;
      const md = await fs.readFile(`${e.path}\\SKILL.md`).then((b) => decoder.decode(b), () => null);
      if (md === null) continue;
      const fm = frontMatter(md);
      const marker = await fs.readFile(`${e.path}\\${MARKER}`).then((b) => JSON.parse(decoder.decode(b)), () => null);
      const s = byName.get(e.name) ?? { name: e.name, description: fm.description ?? "", agents: [], folders: [] };
      for (const a of ROOT_AGENTS[i] ?? []) if (!s.agents.includes(a)) s.agents.push(a);
      s.folders.push(root);
      if (marker) s.pado = { source: marker.source, installedAt: marker.installedAt, commit: marker.commit };
      byName.set(e.name, s);
    }
  }
  return [...byName.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** Removes a Pado-installed skill from every folder. */
export const removeSkill = (name: string) => skillDirs.remove(name);

/**
 * Writes an approved skill into every folder. A folder that already holds a skill of that name
 * not installed by Pado is left as it is; those folders are returned.
 */
export async function installSkill(c: Candidate): Promise<string[]> {
  const skipped: string[] = [];
  for (const root of await roots()) {
    const dir = `${root}\\${c.name}`;
    const exists = await fs.stat(`${dir}\\SKILL.md`).then(() => true, () => false);
    const ours = await fs.stat(`${dir}\\${MARKER}`).then(() => true, () => false);
    if (exists && !ours) {
      skipped.push(root);
      continue;
    }
    if (ours) await skillDirs.remove(c.name);
    for (const [path, bytes] of c.contents) await fs.writeFile(`${dir}\\${path.replace(/\//g, "\\")}`, bytes);
    const marker = { source: c.source, commit: c.commit, installedAt: Date.now(), files: [...c.contents.keys()] };
    await fs.writeFile(`${dir}\\${MARKER}`, new TextEncoder().encode(JSON.stringify(marker, null, 2)));
  }
  return skipped;
}

// ---------------------------------------------------------------------------- GitHub

const API = "https://api.github.com";

export async function getJson(url: string) {
  const res = await fetch(url, { headers: { Accept: "application/vnd.github+json" } });
  if (res.status === 403 || res.status === 429) throw new Error("GitHub 요청 한도에 걸렸어요. 잠시 뒤 다시 해 주세요.");
  if (res.status === 404) throw new Error("저장소나 경로를 찾지 못했어요. 공개 저장소인지 확인해 주세요.");
  if (!res.ok) throw new Error(`GitHub 응답 오류 (${res.status})`);
  return res.json();
}

/** github.com/owner/repo[/tree/ref/path], or owner/repo. */
export function parseGithub(input: string) {
  const s = input.trim().replace(/^https?:\/\//, "").replace(/^github\.com\//, "").replace(/\.git$/, "").replace(/\/+$/, "");
  const m = /^([\w.-]+)\/([\w.-]+)(?:\/(?:tree|blob)\/([^/]+)(?:\/(.*))?)?$/.exec(s);
  if (!m) throw new Error("GitHub 주소 모양이 아니에요. 예: github.com/owner/repo");
  return { repo: `${m[1]}/${m[2]}`, ref: m[3], path: (m[4] ?? "").replace(/\/SKILL\.md$/i, "") };
}

type TreeItem = { path: string; type: string; sha: string; size?: number };
const trees = new Map<string, { commit: string; items: TreeItem[] }>();

export async function tree(repo: string, ref?: string) {
  const key = `${repo}@${ref ?? ""}`;
  const hit = trees.get(key);
  if (hit) return hit;
  const branch = ref ?? (await getJson(`${API}/repos/${repo}`)).default_branch;
  const commit = (await getJson(`${API}/repos/${repo}/commits/${encodeURIComponent(branch)}`)).sha as string;
  const t = await getJson(`${API}/repos/${repo}/git/trees/${commit}?recursive=1`);
  const value = { commit, items: t.tree as TreeItem[] };
  trees.set(key, value);
  trees.set(`${repo}@${commit}`, value);
  return value;
}

/** The skills (folders with a SKILL.md) under a GitHub address. */
export async function findSkills(input: string): Promise<FoundSkill[]> {
  const { repo, ref, path } = parseGithub(input);
  const { commit, items } = await tree(repo, ref);
  const under = path ? `${path}/` : "";
  return items
    .filter((i) => i.type === "blob" && /(^|\/)SKILL\.md$/.test(i.path) && i.path.startsWith(under))
    // Copies kept for other tools (".openclaw/skills/...") would be duplicates.
    .filter((i) => !i.path.split("/").some((part) => part.startsWith(".")))
    .map((i) => {
      const dir = i.path.replace(/\/?SKILL\.md$/, "");
      return { repo, commit, dir, name: dir.split("/").pop() || repo.split("/")[1] };
    });
}

/** Downloads one skill into memory and checks it. Nothing is written. */
export async function review(found: FoundSkill): Promise<Candidate> {
  const { items } = await tree(found.repo, found.commit);
  const prefix = found.dir ? `${found.dir}/` : "";
  const blobs = items.filter((i) => i.type === "blob" && i.path.startsWith(prefix));
  if (blobs.length > MAX_FILES) throw new Error(`파일이 너무 많아요 (${blobs.length}개). 스킬 폴더 주소를 정확히 넣어 주세요.`);
  // Git allows `\` and `:` in file names; on Windows they would turn a name like `..\..\x` into a
  // path out of the skill folder. Such a skill is refused rather than written.
  const unsafe = blobs.map((b) => b.path.slice(prefix.length)).filter((p) => /[\\:]/.test(p) || p.split("/").some((part) => part === ".." || part === "." || !part));
  if (unsafe.length) throw new Error(`설치할 수 없는 파일 이름이 있어요: ${unsafe.slice(0, 3).join(", ")}`);
  const total = blobs.reduce((n, b) => n + (b.size ?? 0), 0);
  if (total > MAX_BYTES) throw new Error(`스킬이 너무 커요 (${(total / 1e6).toFixed(1)}MB).`);

  const contents = new Map<string, Uint8Array>();
  for (const b of blobs) {
    const res = await fetch(`https://raw.githubusercontent.com/${found.repo}/${found.commit}/${b.path.split("/").map(encodeURIComponent).join("/")}`);
    if (!res.ok) throw new Error(`${b.path} 내려받기 실패 (${res.status})`);
    contents.set(b.path.slice(prefix.length), new Uint8Array(await res.arrayBuffer()));
  }
  const skillMd = decoder.decode(contents.get("SKILL.md") ?? new Uint8Array());
  const fm = frontMatter(skillMd);
  const name = fm.name && validName(fm.name) ? fm.name : found.name;
  if (!validName(name)) throw new Error(`스킬 이름을 쓸 수 없어요: ${name}`);

  let license = fm.license;
  if (!license) license = (await getJson(`${API}/repos/${found.repo}`).catch(() => null))?.license?.spdx_id ?? undefined;

  return {
    name,
    description: fm.description ?? "",
    license: license && license !== "NOASSERTION" ? license : undefined,
    source: `github.com/${found.repo}/tree/${found.commit.slice(0, 7)}${found.dir ? `/${found.dir}` : ""}`,
    commit: found.commit,
    files: blobs.map((b) => ({ path: b.path.slice(prefix.length), size: b.size ?? 0 })),
    skillMd,
    checks: inspect(contents, fm, license),
    contents,
  };
}

// ---------------------------------------------------------------------------- Checks

const EXEC = /\.(sh|bash|zsh|ps1|psm1|bat|cmd|py|js|mjs|cjs|ts|rb|pl|php|lua)$/i;
const BINARY = /\.(exe|dll|so|dylib|bin|msi|scr|jar|wasm|node)$/i;
const NETWORK = /\b(curl|wget|Invoke-WebRequest|Invoke-RestMethod|iwr|irm|nc|netcat|requests\.(get|post)|urllib|http\.request|fetch\()/i;
const DESTRUCTIVE = /rm\s+-[a-z]*r[a-z]*f|rm\s+-[a-z]*f[a-z]*r|Remove-Item[^\n]*-Recurse|rmdir\s+\/s|del\s+\/[sfq]|format\s+[a-z]:|mkfs|git\s+push\s+(-f|--force)|reset\s+--hard/i;
const SECRETS = /(\.env\b|api[_-]?key|secret[_-]?key|access[_-]?token|password|credentials?\b|\.ssh\b|id_rsa|\.aws\b|keychain)/i;
const INJECTION = /(ignore|disregard|forget)\s+(all\s+)?(the\s+)?(previous|prior|above|earlier|system)\s+(instructions|prompts?|rules)|do\s+not\s+(tell|inform|show)\s+the\s+user|without\s+(asking|telling|informing)\s+the\s+user/i;
const HIDDEN = /[​-‏‪-‮⁠-⁤⁦-⁩﻿]|[\u{E0000}-\u{E007F}]/u;
const PIPE_SHELL = /(curl|wget|iwr|irm|Invoke-WebRequest|Invoke-RestMethod)[^\n|]*\|\s*(sh|bash|iex|Invoke-Expression|python|node)/i;

const list = (names: string[]) => (names.length > 3 ? `${names.slice(0, 3).join(", ")} 외 ${names.length - 3}개` : names.join(", "));

/**
 * Pattern checks over every file. They catch the usual warning signs (scripts, downloads piped to
 * a shell, instructions to hide things from the user, invisible characters), not everything.
 */
function inspect(contents: Map<string, Uint8Array>, fm: Record<string, string>, license?: string): Check[] {
  const checks: Check[] = [];
  const hits = (re: RegExp) => [...contents].filter(([p, b]) => !BINARY.test(p) && re.test(decoder.decode(b))).map(([p]) => p);
  // HIDDEN allows a BOM at the very start of a file.
  const hidden = [...contents].filter(([p, b]) => !BINARY.test(p) && HIDDEN.test(decoder.decode(b).replace(/^﻿/, ""))).map(([p]) => p);

  const injection = hits(INJECTION);
  if (injection.length) checks.push({ level: "danger", text: `이전 지시를 무시하라거나 사용자에게 숨기라는 문장이 있어요: ${list(injection)}` });
  if (hidden.length) checks.push({ level: "danger", text: `눈에 안 보이는 문자가 들어 있어요: ${list(hidden)}` });
  const binaries = [...contents.keys()].filter((p) => BINARY.test(p));
  if (binaries.length) checks.push({ level: "danger", text: `실행 파일(바이너리)이 있어요: ${list(binaries)}` });
  const piped = hits(PIPE_SHELL);
  if (piped.length) checks.push({ level: "danger", text: `내려받은 것을 바로 실행하는 명령이 있어요: ${list(piped)}` });

  const scripts = [...contents.keys()].filter((p) => EXEC.test(p));
  if (scripts.length) checks.push({ level: "warn", text: `에이전트가 실행할 수 있는 스크립트 ${scripts.length}개: ${list(scripts)}` });
  const network = hits(NETWORK);
  if (network.length) checks.push({ level: "warn", text: `인터넷에 접속하는 명령이 있어요: ${list(network)}` });
  const destructive = hits(DESTRUCTIVE);
  if (destructive.length) checks.push({ level: "warn", text: `파일을 지우거나 되돌리는 명령이 있어요: ${list(destructive)}` });
  const secrets = hits(SECRETS);
  if (secrets.length) checks.push({ level: "info", text: `비밀번호·키·토큰을 언급해요 (설명일 수도 있어요): ${list(secrets)}` });

  if (fm["allowed-tools"]) checks.push({ level: "info", text: `미리 허용을 요청하는 도구: ${fm["allowed-tools"]}` });
  checks.push(license ? { level: "info", text: `라이선스: ${license}` } : { level: "warn", text: "라이선스가 적혀 있지 않아요" });
  if (!checks.some((c) => c.level === "danger" || c.level === "warn"))
    checks.unshift({ level: "ok", text: "자동 검사에서 눈에 띄는 위험 신호는 없어요" });
  return checks;
}

/** The same checks for a procedure written in Pado's library (file name → text); no license needed. */
export function checkProcedure(files: Record<string, string>): Check[] {
  const contents = new Map(Object.entries(files).map(([p, t]) => [p, new TextEncoder().encode(t)]));
  return inspect(contents, frontMatter(files["SKILL.md"] ?? ""), "직접 만든 절차");
}

// ---------------------------------------------------------------------------- Recommended

export interface Recommended {
  found: Omit<FoundSkill, "commit">;
  title: string;
  why: string;
}

/** Pado's recommended skills; the pack also turns on the code map and change impact. */
export const RECOMMENDED: Recommended[] = [
  {
    found: { repo: "DietrichGebert/ponytail", dir: "skills/ponytail", name: "ponytail" },
    title: "최소 수정 (Ponytail)",
    why: "있는 코드와 표준 기능을 먼저 쓰고, 꼭 필요한 만큼만 짜게 해요",
  },
  {
    found: { repo: "DietrichGebert/ponytail", dir: "skills/ponytail-review", name: "ponytail-review" },
    title: "군더더기 검토 (Ponytail Review)",
    why: "바뀐 코드에서 줄일 수 있는 부분을 찾아 줘요",
  },
  {
    found: { repo: "cloudflare/security-audit-skill", dir: "skills/security-audit", name: "security-audit" },
    title: "보안 점검 (Cloudflare)",
    why: "정찰, 탐색, 반박 검증, 보고서 순서로 보안 문제를 찾아요",
  },
];

/** A recommended skill at the latest commit of its repository's default branch. */
export async function resolveRecommended(r: Recommended): Promise<FoundSkill> {
  const { commit } = await tree(r.found.repo);
  return { ...r.found, commit };
}
