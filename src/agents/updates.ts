// Updates for what Pado installed. Nothing changes by itself: a check says what is newer and how
// it differs, and updating goes through the same check (skills) or confirmation (MCP servers) as
// installing did. See docs/marketplace-plan.md.
import type { McpServer } from "../lib/ipc";
import { diffText } from "./codecheck";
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
    files.push({ path, status, patch: a === null || b === null ? undefined : await diffText([{ path, before: a, after: b }], true) });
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
