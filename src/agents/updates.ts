// Updates for what Pado installed. Nothing changes by itself: a check says what is newer and how
// it differs, and updating goes through the same check (skills) or confirmation (MCP servers) as
// installing did. See docs/marketplace-plan.md.
import type { McpServer } from "../lib/ipc";
import { latestVersion, packageOf } from "./market";
import { addMcp, removeMcp } from "./mcp";
import { getJson, tree, type FoundSkill, type InstalledSkill } from "./skills";

const API = "https://api.github.com";

export interface SkillUpdate {
  name: string;
  /** The newer version, ready for the skills panel's check. */
  found: FoundSkill;
  from: string;
  to: string;
  /** What changed inside the skill's folder, with the patch GitHub gives (absent for big or binary files). */
  files: { path: string; status: string; patch?: string }[];
}

/** github.com/owner/repo/tree/<commit>/<dir>, as installed skills record their source. */
function sourceOf(s: InstalledSkill) {
  const m = /^github\.com\/([\w.-]+\/[\w.-]+)\/tree\/[0-9a-f]+(?:\/(.*))?$/.exec(s.pado?.source ?? "");
  return m ? { repo: m[1], dir: m[2] ?? "" } : null;
}

/** Whether a Pado-installed skill has changed upstream since; null when it hasn't (or can't tell). */
export async function checkSkillUpdate(s: InstalledSkill): Promise<SkillUpdate | null> {
  const src = sourceOf(s);
  const from = s.pado?.commit;
  if (!src || !from) return null;
  // Fresh each time (not the session's cached tree): the point is to see what is new.
  const branch = (await getJson(`${API}/repos/${src.repo}`)).default_branch;
  const to = (await getJson(`${API}/repos/${src.repo}/commits/${encodeURIComponent(branch)}`)).sha as string;
  if (to === from) return null;
  // The skill folder's trees at both commits, not GitHub's compare: that one stops at 300 files
  // and leaves out patches on big ranges, so a busy repository would hide the skill's changes.
  const prefix = src.dir ? `${src.dir}/` : "";
  const blobs = async (commit: string) =>
    new Map((await tree(src.repo, commit)).items.filter((i) => i.type === "blob" && i.path.startsWith(prefix)).map((i) => [i.path.slice(prefix.length), i.sha]));
  const [old, now] = await Promise.all([blobs(from), blobs(to)]);
  const paths = [...new Set([...old.keys(), ...now.keys()])].filter((p) => old.get(p) !== now.get(p)).sort();
  // The repository moved on, but not this skill.
  if (!paths.length) return null;
  const files = [];
  for (const path of paths) {
    const status = !old.has(path) ? "added" : !now.has(path) ? "removed" : "modified";
    const [a, b] = await Promise.all([
      old.has(path) ? text(src.repo, from, prefix + path) : "",
      now.has(path) ? text(src.repo, to, prefix + path) : "",
    ]);
    files.push({ path, status, patch: a === null || b === null ? undefined : lineDiff(a, b) });
  }
  return { name: s.name, found: { repo: src.repo, commit: to, dir: src.dir, name: s.name }, from, to, files };
}

/** A file's text at a commit; null for binary or big files, which get no patch. */
async function text(repo: string, commit: string, path: string): Promise<string | null> {
  const res = await fetch(`https://raw.githubusercontent.com/${repo}/${commit}/${path.split("/").map(encodeURIComponent).join("/")}`);
  if (!res.ok) throw new Error(`${path} 내려받기 실패 (${res.status})`);
  const buf = new Uint8Array(await res.arrayBuffer());
  if (buf.length > 200_000 || buf.includes(0)) return null;
  return new TextDecoder().decode(buf);
}

/** A unified-style diff by longest common subsequence of lines, with 3 lines of context. */
export function lineDiff(a: string, b: string): string {
  const x = a.split(/\r?\n/), y = b.split(/\r?\n/);
  if (x.length * y.length > 4_000_000) return `@@ 너무 길어서 줄 단위 차이는 생략했어요 (${x.length}줄 → ${y.length}줄)`;
  const n = x.length, m = y.length;
  const lcs = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) lcs[i][j] = x[i] === y[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  const ops: { t: " " | "-" | "+"; s: string; ln: number }[] = [];
  let i = 0, j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && x[i] === y[j]) ops.push({ t: " ", s: x[i++], ln: j++ + 1 });
    else if (i < n && (j >= m || lcs[i + 1][j] >= lcs[i][j + 1])) ops.push({ t: "-", s: x[i++], ln: j + 1 });
    else ops.push({ t: "+", s: y[j], ln: ++j });
  }
  const keep = ops.map(() => false);
  ops.forEach((o, k) => { if (o.t !== " ") for (let d = -3; d <= 3; d++) if (ops[k + d]) keep[k + d] = true; });
  const out: string[] = [];
  ops.forEach((o, k) => {
    if (!keep[k]) return;
    if (k === 0 || !keep[k - 1]) out.push(`@@ ${o.ln}번째 줄 근처`);
    out.push(o.t + o.s);
  });
  return out.join("\n");
}

export interface McpUpdate {
  server: McpServer;
  runtime: "npx" | "uvx";
  pkg: string;
  from: string;
  to: string;
}

/** Registered servers pinned to an npm or PyPI version older than the current release. */
export async function checkMcpUpdates(list: McpServer[]): Promise<McpUpdate[]> {
  const out: McpUpdate[] = [];
  for (const s of list) {
    const pkg = packageOf({ command: s.command, args: s.args });
    if (!pkg?.version) continue;
    const to = await latestVersion(pkg.runtime, pkg.name).catch(() => null);
    if (to && to !== pkg.version) out.push({ server: s, runtime: pkg.runtime, pkg: pkg.name, from: pkg.version, to });
  }
  return out;
}

const quote = (v: string) => (/\s/.test(v) ? `"${v}"` : v);

/**
 * Registers the newer version (Pado's dialog shows the new command first) and then removes the
 * old entry. False when the user declined in the dialog; the old one then stays.
 */
export async function applyMcpUpdate(u: McpUpdate): Promise<boolean> {
  const sep = u.runtime === "npx" ? "@" : "==";
  const args = u.server.args.map((a) => (a === `${u.pkg}${sep}${u.from}` ? `${u.pkg}${sep}${u.to}` : a));
  const line = [u.server.command, ...args].map(quote).join(" ");
  // Secrets stay in Credential Manager; the new entry takes copies of the old one's.
  const secrets = u.server.secrets ?? [];
  if (!(await addMcp(u.server.name, line, { ...u.server.env, ...Object.fromEntries(secrets.map((k) => [k, ""])) }, { secrets, secrets_from: u.server.id }))) return false;
  await removeMcp(u.server.id);
  return true;
}
