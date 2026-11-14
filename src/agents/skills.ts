// Agent skills (the SKILL.md standard): a folder of instructions an agent loads when a task needs
// it. Pado installs a skill into the user-level folders the agents read, so every agent gets it,
// in Pado and outside. A skill from GitHub is held in memory first (pinned to one commit), checked,
// and shown in full; only what the user approved is written.
import { fs, skillDirs } from "../lib/ipc";

/** Which agents read each folder from skillDirs.roots(), in the same order. */
const ROOT_AGENTS = [["Codex", "OpenCode"], ["Claude Code", "OpenCode"], ["Antigravity"]];
const MARKER = ".pado-skill.json";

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

/** github.com/owner/repo[/tree/ref/path], or owner/repo. The reading is pado-core's (`skills::parse_github`). */
export async function parseGithub(input: string) {
  const a = await skillDirs.parse(input).catch((e) => {
    throw new Error(String(e));
  });
  return { repo: a.repo, ref: a.reference ?? undefined, path: a.path };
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

const sized = (items: TreeItem[]): [string, number][] => items.filter((i) => i.type === "blob").map((i) => [i.path, i.size ?? 0]);

/** The skills (folders with a SKILL.md) under a GitHub address. Which folders count is pado-core's rule. */
export async function findSkills(input: string): Promise<FoundSkill[]> {
  const { repo, ref, path } = await parseGithub(input);
  const { commit, items } = await tree(repo, ref);
  return skillDirs.find(repo, commit, sized(items), path);
}

/** Downloads one skill into memory and checks it. Nothing is written. */
export async function review(found: FoundSkill): Promise<Candidate> {
  const { items } = await tree(found.repo, found.commit);
  const prefix = found.dir ? `${found.dir}/` : "";
  // Which files, the limits (count and size) and the refusal of names that could leave the
  // skill folder on Windows are pado-core's (`skills::plan`), the same as the native app's.
  const planned = await skillDirs.plan(found, sized(items)).catch((e) => {
    throw new Error(String(e));
  });
  const sizes = new Map(items.map((i) => [i.path, i.size ?? 0]));
  const blobs = planned.map(([path]) => ({ path, size: sizes.get(path) ?? 0 }));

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
    checks: await inspect(contents, license),
    contents,
  };
}

// ---------------------------------------------------------------------------- Checks

const BINARY = /\.(exe|dll|so|dylib|bin|msi|scr|jar|wasm|node)$/i;

/**
 * Pattern checks over every file: the usual warning signs (scripts, downloads piped to a shell,
 * instructions to hide things from the user, invisible characters), not everything. The rules are
 * in pado-core (`skills::inspect`), shared with the native app; a binary's content is not sent.
 */
function inspect(contents: Map<string, Uint8Array>, license?: string): Promise<Check[]> {
  return skillDirs.inspect([...contents].map(([p, b]) => [p, BINARY.test(p) ? "" : decoder.decode(b)]), license);
}

/** The same checks for a procedure written in Pado's library (file name → text); no license needed. */
export function checkProcedure(files: Record<string, string>): Promise<Check[]> {
  return skillDirs.inspect(Object.entries(files), "직접 만든 절차");
}

// ---------------------------------------------------------------------------- Recommended

export interface Recommended {
  found: Omit<FoundSkill, "commit">;
  title: string;
  why: string;
}

let picksP: Promise<Recommended[]> | null = null;
/** Pado's recommended skills (the list is pado-core's, shared with the native app); the pack also turns on the code map and change impact. */
export const recommended = (): Promise<Recommended[]> =>
  (picksP ??= skillDirs.picks().then((list) => list.map((p) => ({ found: { repo: p.repo, dir: p.dir, name: p.name }, title: p.title, why: p.why }))));

/** A recommended skill at the latest commit of its repository's default branch. */
export async function resolveRecommended(r: Recommended): Promise<FoundSkill> {
  const { commit } = await tree(r.found.repo);
  return { ...r.found, commit };
}
