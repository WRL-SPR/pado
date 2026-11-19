// Measures inline-completion models on real edits, on this machine, with no user data: every case
// comes from a repository's own history. For a commit that changed a file in several places, the
// earlier changes are "what the user just did" and the next one is what the model must predict.
//
//   node scripts/completion-eval.mjs cases <repo>... [--max 200 (per repo)] [--out cases.json]
//   node scripts/completion-eval.mjs run <cases.json> --server http://127.0.0.1:8080 --mode edit|fim|zeta
//        [--api llama|openai] [--model <name>]   (openai: /v1/completions, as vLLM, SGLang, Ollama serve)
//        [--context bare|diffs|files|index] [--limit 100] [--out result.json]
//        [--repo <repo, or the folder the repos are in>] [--index <pado-index program>] [--budget 3000]
//        [--kind known]   (only the cases whose answer could be known, see below)
//        [--task typed|next] [--lines 1]   (--lines 1: fim stops at the end of the line, as a one-line suggestion does)
//
// "edit" sends the next-edit format the Sweep models were trained on (recent diffs, the code before
// and now, and asks for the code after). "fim" sends prefix and suffix to llama.cpp's /infill, for
// plain fill-in-the-middle models; it only uses the cases where the next change adds lines.
// "zeta" sends the format Zeta 2.1's model card publishes (zed-industries/zeta-2.1, Apache-2.0):
// suffix, prefix, middle, with the related files and the edit history under <filename>, and the
// lines around the cursor between <|marker_1|> and <|marker_2|> to be written again. Written here
// from the card, the same way Pado's own provider (crates/pado-native/src/ai/next_edit.rs) is.
//
//   node scripts/completion-eval.mjs selftest   (the zeta format and both server shapes, on a stand-in server)
// --context says how much the model is given besides the code around the cursor:
//   bare   nothing else
//   diffs  the earlier changes of the same commit (the "recent edits")
//   files  those, and the declarations of the other files the commit touched, as they were before it
//   index  those, and what Pado's own index (crates/pado-index) picks for the cursor, from the
//          project as it was before the commit
// Nothing a model is shown comes from the commit itself, or the answer would be in the question.
//
// Not every case can be answered. Each is marked with what its first line is:
//   comment  a comment
//   new      code using a name that was nowhere in the project before the commit, nor near the cursor
//   known    code made only of names that already existed
// "known" is the score to steer by; the other two mostly measure luck.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
const flag = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : args[i + 1];
};

/** Lines of code shown around the place being edited. */
const WINDOW = 12;
const SOURCE = /\.(rs|ts|tsx|js|mjs|py|go|java|cs|cpp|c|h|rb|kt|swift)$/;

const git = (repo, ...a) => execFileSync("git", ["-C", repo, ...a], { encoding: "utf8", maxBuffer: 64 << 20 });
const show = (repo, rev, path) => {
  try {
    return git(repo, "show", `${rev}:${path}`).replace(/\r\n/g, "\n");
  } catch {
    return null;
  }
};

/** The hunks of `git diff -U0`: where each starts in the old file, the lines it removes and adds. */
export function parseHunks(diff) {
  const hunks = [];
  for (const line of diff.replace(/\r\n/g, "\n").split("\n")) {
    const m = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    if (m) hunks.push({ start: Number(m[1]), count: m[2] === undefined ? 1 : Number(m[2]), removed: [], added: [] });
    else if (hunks.length && line.startsWith("-") && !line.startsWith("---")) hunks.at(-1).removed.push(line.slice(1));
    else if (hunks.length && line.startsWith("+") && !line.startsWith("+++")) hunks.at(-1).added.push(line.slice(1));
  }
  return hunks;
}

/**
 * The file after the first `n` hunks, with where hunk `n` (the next one) now begins. Hunks are in
 * file order, so earlier ones only shift the later ones down or up.
 */
export function applyHunks(lines, hunks, n) {
  const out = [...lines];
  let shift = 0;
  for (const h of hunks.slice(0, n)) {
    // A hunk that only adds says "after line start"; one that removes says "from line start".
    const at = (h.count ? h.start - 1 : h.start) + shift;
    out.splice(at, h.count, ...h.added);
    shift += h.added.length - h.count;
  }
  const next = hunks[n];
  return { lines: out, at: next ? (next.count ? next.start - 1 : next.start) + shift : -1 };
}

const words = new Map();
/** Whether `id` was a word anywhere in the project at `rev`. */
function existed(repo, rev, id) {
  const key = `${repo} ${rev} ${id}`;
  if (!words.has(key)) {
    try {
      execFileSync("git", ["-C", repo, "grep", "-q", "-w", "-F", "-e", id, rev], { stdio: "ignore" });
      words.set(key, true);
    } catch {
      words.set(key, false);
    }
  }
  return words.get(key);
}

/** What the first line to add is: "comment", "new" or "known" (see the top of this file). */
function kindOf(repo, commit, fim) {
  const want = fim.added.split("\n").find((l) => l.trim())?.trim() ?? "";
  if (/^(\/\/|\/\*|\*|#(?![[!])|"""|''')/.test(want)) return "comment";
  const around = new Set((fim.prefix + fim.suffix).match(/[A-Za-z_][A-Za-z0-9_]{2,}/g) ?? []);
  const ids = [...new Set(want.match(/[A-Za-z_][A-Za-z0-9_]{2,}/g) ?? [])];
  return ids.some((id) => !around.has(id) && !existed(repo, `${commit}^`, id)) ? "new" : "known";
}

function casesOf(repo, max) {
  const cases = [];
  const commits = git(repo, "log", "--no-merges", "--min-parents=1", "--format=%H", "-n", "2000").trim().split("\n");
  for (const commit of commits) {
    if (cases.length >= max) break;
    const files = git(repo, "diff", "--name-only", "--diff-filter=M", `${commit}^`, commit).trim().split("\n").filter((f) => SOURCE.test(f));
    // The other files the commit added or changed: what the user had just been working in.
    const touched = git(repo, "diff", "--name-only", "--diff-filter=AM", `${commit}^`, commit).trim().split("\n").filter((f) => SOURCE.test(f));
    for (const path of files) {
      const before = show(repo, `${commit}^`, path);
      if (before === null || before.length > 60_000) continue;
      const hunks = parseHunks(git(repo, "diff", "-U0", `${commit}^`, commit, "--", path));
      // Small hunks only: a model predicts the next few lines, not a rewrite.
      const lines = before.split("\n");
      // And small recent edits: a person's last few edits, not a refactor. A few cases per file,
      // so one busy commit doesn't decide the score.
      const small = (x) => x.added.length <= 8 && x.count <= 8;
      let taken = 0;
      for (let n = 1; n < hunks.length && cases.length < max && taken < 3; n++) {
        const h = hunks[n];
        if (!small(h) || !h.added.join("").trim() || !hunks.slice(Math.max(0, n - 3), n).every(small)) continue;
        taken++;
        const prev = applyHunks(lines, hunks, n - 1);
        const cur = applyHunks(lines, hunks, n);
        const next = applyHunks(lines, hunks, n + 1);
        const from = Math.max(0, cur.at - WINDOW);
        const to = cur.at + h.count + WINDOW;
        // The last edit made the file `grew` lines longer. Above the window, the same code sat that
        // many lines higher before it; inside the window, the window was that many lines shorter.
        const grew = cur.lines.length - prev.lines.length;
        const above = prev.at + hunks[n - 1].added.length <= from;
        const fim = h.count === 0 ? { prefix: cur.lines.slice(Math.max(0, cur.at - 60), cur.at).join("\n") + "\n", suffix: "\n" + cur.lines.slice(cur.at, cur.at + 30).join("\n"), added: h.added.join("\n"), row: cur.at - from } : null;
        cases.push({
          repo: repo.replace(/[\\/]+$/, "").split(/[\\/]/).pop(),
          commit: commit.slice(0, 10),
          path,
          // Which of the commit's changes to this file is the one to predict.
          n,
          // The same window of the file at three moments: before the last edit, now, and after the next.
          original: prev.lines.slice(above ? from - grew : from, to - grew).join("\n"),
          current: cur.lines.slice(from, to).join("\n"),
          target: next.lines.slice(from, to + h.added.length - h.count).join("\n"),
          recent: hunks.slice(Math.max(0, n - 3), n).map((d) => ({ original: d.removed.join("\n"), updated: d.added.join("\n") })),
          others: touched.filter((f) => f !== path).slice(0, 4),
          // For fill-in-the-middle: only when the next change adds lines without removing any.
          fim,
          kind: fim ? kindOf(repo, commit, fim) : null,
        });
      }
    }
  }
  return cases;
}

const DECLARES = /^\s*(pub(\([a-z]+\))?\s+)?(async\s+)?(fn|struct|enum|trait|mod|const|static|type)\s+\w|^\s*export\s+(default\s+)?(async\s+)?(function|class|const|interface|type|enum)\s+\w|^\s*(async\s+)?function\s+\w|^\s*class\s+\w|^\s*def\s+\w/;

/**
 * A file as a local index would hand it to a small model: only the lines that declare something
 * (functions, types, exports), so the names exist for the model without the bodies costing tokens.
 */
export function outline(text, max = 60) {
  return text.split("\n").filter((l) => DECLARES.test(l)).map((l) => l.trim().replace(/\s*\{\s*$/, "")).slice(0, max).join("\n");
}

/**
 * The whole file at the moment of a case (the commit's earlier changes made, the next one not yet),
 * where the next change goes, and the earlier changes as edits with their lines.
 */
function fileAt(repo, c) {
  const before = show(repo, `${c.commit}^`, c.path);
  if (before === null) return null;
  const lines = before.split("\n");
  const hunks = parseHunks(git(repo, "diff", "-U0", `${c.commit}^`, c.commit, "--", c.path));
  // Cases written before `n` was kept: the change whose window is the case's.
  for (const n of c.n !== undefined ? [c.n] : hunks.map((_, i) => i).slice(1)) {
    const cur = applyHunks(lines, hunks, n);
    const from = Math.max(0, cur.at - WINDOW);
    if (cur.lines.slice(from, cur.at + hunks[n].count + WINDOW).join("\n") !== c.current) continue;
    const edits = [];
    for (let j = Math.max(0, n - 3); j < n; j++) edits.push({ path: c.path, line: applyHunks(lines, hunks, j).at, before: hunks[j].removed.join("\n"), after: hunks[j].added.join("\n") });
    return { lines: cur.lines, at: cur.at, edits };
  }
  return null;
}

/**
 * What pado-index offers for each case's cursor. The project is taken out of git as it was before
 * the case's commit, so the index has never seen the lines being predicted.
 */
function indexContext(repoOf, program, cases, typedOf, budget) {
  const tmp = mkdtempSync(join(tmpdir(), "pado-eval-"));
  const found = new Map();
  try {
    const asked = [];
    const requests = [];
    for (const c of cases) {
      const repo = repoOf(c);
      const f = fileAt(repo, c);
      if (!f) continue;
      const root = join(tmp, `${c.repo}-${c.commit}`);
      try {
        mkdirSync(root);
        git(repo, "archive", "--format=tar", "-o", `${root}.tar`, `${c.commit}^`);
        try {
          // A relative path: Git's tar on Windows takes "C:" for a host name.
          execFileSync("tar", ["-xf", `../${c.repo}-${c.commit}.tar`], { cwd: root, stdio: "ignore" });
        } catch {
          // A link it couldn't make (Windows); the source files are out, which is what the index reads.
        }
        rmSync(`${root}.tar`);
      } catch (e) {
        if (e.code !== "EEXIST") throw e;
      }
      const typed = typedOf(c).split("\n");
      const text = [...f.lines.slice(0, f.at), ...(typedOf(c) ? typed : []), ...f.lines.slice(f.at)].join("\n");
      asked.push(c);
      requests.push(JSON.stringify({ root, path: c.path, text, line: f.at + (typedOf(c) ? typed.length - 1 : 0), budget, edits: f.edits }));
    }
    const file = join(tmp, "requests.jsonl");
    writeFileSync(file, requests.join("\n"));
    const out = execFileSync(program, ["batch", file], { encoding: "utf8", maxBuffer: 256 << 20 }).trim().split("\n");
    asked.forEach((c, i) => found.set(c, JSON.parse(out[i] ?? "[]")));
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
  return found;
}

/** The prompt in the format the Sweep next-edit models were trained on (their run_model.py). */
export function editPrompt(c, context, otherFiles = {}) {
  const parts = [];
  if (context === "files" || context === "index") for (const [path, text] of Object.entries(otherFiles)) parts.push(`<|file_sep|>${path}`, text);
  if (context !== "bare") for (const d of c.recent) parts.push(`<|file_sep|>${c.path}.diff`, "original:", d.original, "updated:", d.updated);
  parts.push(`<|file_sep|>original/${c.path}`, context === "bare" ? c.current : c.original);
  parts.push(`<|file_sep|>current/${c.path}`, c.current, `<|file_sep|>updated/${c.path}`);
  return parts.join("\n");
}

/** Lines above and below the cursor's line that Zeta may write again (as Pado asks). */
const ZETA_AROUND = 3;

/**
 * The prompt in Zeta 2.1's format, for a window `q.current` with the cursor at `q.row`, `q.col`.
 * Gives the prompt and how to put the model's answer back into the window.
 */
export function zetaPrompt(q, context, otherFiles = {}) {
  const lines = q.current.split("\n");
  const row = Math.min(Math.max(0, q.row), lines.length - 1);
  const from = Math.max(0, row - ZETA_AROUND);
  const to = Math.min(lines.length, row + ZETA_AROUND + 1);
  const [before, region, after] = [lines.slice(0, from), lines.slice(from, to), lines.slice(to)];
  const at = row - from;
  region[at] = region[at].slice(0, q.col) + "<|user_cursor|>" + region[at].slice(q.col);
  let out = "<[fim-suffix]>\n<[fim-prefix]>";
  if (context === "files" || context === "index") for (const [path, text] of Object.entries(otherFiles)) out += `<filename>${path}\n${text}\n`;
  if (context !== "bare" && q.recent.length) {
    out += "<filename>edit_history\n";
    for (const d of q.recent) {
      const minus = d.original ? d.original.split("\n").map((l) => "-" + l) : [];
      const plus = d.updated ? d.updated.split("\n").map((l) => "+" + l) : [];
      out += [`--- a/${q.path}`, `+++ b/${q.path}`, ...minus, ...plus].join("\n") + "\n";
    }
  }
  out += `<filename>${q.path}\n${before.map((l) => l + "\n").join("")}<|marker_1|>${region.join("\n")}\n<|marker_2|>${after.join("\n")}<|marker_3|>\n<[fim-middle]>`;
  const put = (answer) => [...before, ...zetaRead(answer).replace(/\n$/, "").split("\n"), ...after].join("\n");
  return { prompt: out, put };
}

/** The region as Zeta wrote it again: between the marks, without the cursor's. */
export function zetaRead(answer) {
  const i = answer.indexOf("<|marker_1|>");
  const body = i < 0 ? answer : answer.slice(i + "<|marker_1|>".length);
  return body.split("<|marker_")[0].replaceAll("<|user_cursor|>", "");
}

/**
 * The start of what the user is about to add, as if they had typed it: any blank lines, the
 * indentation, and the first few characters of the first real line. A completion is asked for at
 * the moment someone has begun to type, not out of nowhere.
 */
export function typedStart(added) {
  const lines = added.split("\n");
  const i = lines.findIndex((l) => l.trim());
  const line = lines[i] ?? "";
  const indent = line.length - line.trimStart().length;
  const body = line.trim();
  const k = Math.max(2, Math.min(8, Math.ceil(body.length / 3)));
  return [...lines.slice(0, i), line.slice(0, indent + k)].join("\n");
}

const norm = (t) => t.replace(/\r\n/g, "\n").split("\n").map((l) => l.trimEnd()).join("\n").trim();

/** How much of what was added the answer has, by line (0 to 1). */
export function overlap(answer, target) {
  const want = norm(target).split("\n").filter((l) => l.trim());
  const have = new Set(norm(answer).split("\n").map((l) => l.trim()));
  return want.length ? want.filter((l) => have.has(l.trim())).length / want.length : 0;
}

/**
 * Sends one request, streaming, and times the first token and the whole answer. llama.cpp's
 * own endpoints stream `content`; an OpenAI-compatible `/v1/completions` streams `choices[0].text`.
 */
export async function ask(server, path, body) {
  const started = performance.now();
  const res = await fetch(server + path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ ...body, stream: true }) });
  if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
  let first = 0, text = "", tokens = 0, buf = "";
  const decoder = new TextDecoder();
  for await (const chunk of res.body) {
    buf += decoder.decode(chunk, { stream: true });
    for (let i; (i = buf.indexOf("\n")) >= 0; buf = buf.slice(i + 1)) {
      const line = buf.slice(0, i).trim();
      if (!line.startsWith("data:") || line.slice(5).trim() === "[DONE]") continue;
      const d = JSON.parse(line.slice(5));
      const piece = d.content ?? d.choices?.[0]?.text;
      if (piece) {
        first ||= performance.now() - started;
        text += piece;
        tokens++;
      }
    }
  }
  return { text, first, total: performance.now() - started, tokens };
}

const median = (a) => [...a].sort((x, y) => x - y)[Math.floor(a.length / 2)] ?? 0;
const p90 = (a) => [...a].sort((x, y) => x - y)[Math.floor(a.length * 0.9)] ?? 0;

async function run(file) {
  const server = flag("server", "http://127.0.0.1:8080");
  const mode = flag("mode", "edit");
  const context = flag("context", "diffs");
  const all = JSON.parse(readFileSync(file, "utf8"));
  // "typed": the user has begun the next change (the usual moment a completion is shown). Both
  // kinds of model get the same cases. "next": nothing typed yet; only edit models can be asked.
  const task = flag("task", "typed");
  const kind = flag("kind");
  const cases = (mode === "fim" || task === "typed" ? all.filter((c) => c.fim) : all).filter((c) => !kind || c.kind === kind).slice(0, Number(flag("limit", 100)));
  const repoPath = flag("repo");
  // Cases from several repositories: --repo is the folder they are all in.
  const repoOf = (c) => (repoPath && existsSync(join(repoPath, c.repo, ".git")) ? join(repoPath, c.repo) : repoPath);
  const typedOf = (c) => (task === "typed" ? typedStart(c.fim.added) : "");
  // Other files as they were before the commit; one the commit created did not exist yet.
  const outlineOf = (c, p) => outline(show(repoOf(c), `${c.commit}^`, p) ?? "");
  if (context === "index" && !(repoPath && flag("index"))) throw new Error("--context index needs --repo and --index <pado-index program>");
  const picked = context === "index" ? indexContext(repoOf, flag("index"), cases, typedOf, Number(flag("budget", 3000))) : new Map();
  const rows = [];
  let shown = 0;
  for (const c of cases) {
    let r, target, answer;
    const typed = typedOf(c);
    const snippets = picked.get(c) ?? [];
    shown += snippets.reduce((n, s) => n + s.text.length, 0);
    if (mode === "fim") {
      // llama.cpp's /infill takes other files' text apart from the prefix and suffix.
      const extra = context === "index" ? snippets.map((s) => ({ filename: s.kind === "recent" ? `${s.path}.diff` : s.path, text: s.text })) : context === "files" && repoPath ? c.others.map((p) => ({ filename: p, text: outlineOf(c, p) })).filter((e) => e.text) : [];
      r = await ask(server, "/infill", { input_prefix: c.fim.prefix + typed, input_suffix: c.fim.suffix, input_extra: extra, n_predict: flag("lines") === "1" ? 48 : 96, temperature: 0, cache_prompt: true, stop: flag("lines") === "1" ? [String.fromCharCode(10)] : ["\n\n\n"] });
      // What a completion adds is judged on the lines it was supposed to add.
      [answer, target] = [typed + r.text, c.fim.added];
    } else if (mode === "zeta") {
      const others = {};
      if (context === "files" && repoPath) for (const p of c.others) if (outlineOf(c, p)) others[p] = outlineOf(c, p);
      for (const s of snippets) if (s.kind !== "recent") others[s.path] = (others[s.path] ? others[s.path] + "\n" : "") + s.text;
      // The cursor where the next change goes; with something typed, at its end.
      const win = c.current.split("\n");
      let q = { path: c.path, current: c.current, recent: c.recent, row: c.fim ? c.fim.row : Math.min(WINDOW, win.length - 1), col: 0 };
      if (task === "typed") {
        const t = typed.split("\n");
        win.splice(c.fim.row, 0, ...t);
        q = { ...q, current: win.join("\n"), row: c.fim.row + t.length - 1, col: t.at(-1).length };
      }
      const z = zetaPrompt(q, context, others);
      const stop = ["<|marker_2|>", "<[fim-suffix]>", "<|endoftext|>"];
      r = flag("api", "llama") === "openai"
        ? await ask(server, "/v1/completions", { model: flag("model", "zed-industries/zeta-2.1"), prompt: z.prompt, max_tokens: 384, temperature: 0, stop })
        : await ask(server, "/completion", { prompt: z.prompt, n_predict: 384, temperature: 0, cache_prompt: true, stop });
      [answer, target] = [z.put(r.text), c.target];
    } else {
      const others = {};
      if (context === "files" && repoPath) for (const p of c.others) if (outlineOf(c, p)) others[p] = outlineOf(c, p);
      // The recent edits go in the model's own diff sections, so only the rest comes from the index.
      for (const s of snippets) if (s.kind !== "recent") others[s.path] = (others[s.path] ? others[s.path] + "\n" : "") + s.text;
      // With something typed, "before the last edit" is the code as it stood before the typing.
      let q = c;
      if (task === "typed") {
        const win = c.current.split("\n");
        win.splice(c.fim.row, 0, ...typed.split("\n"));
        q = { ...c, original: c.current, current: win.join("\n") };
      }
      r = await ask(server, "/completion", { prompt: editPrompt(q, context, others), n_predict: 512, temperature: 0, cache_prompt: true, stop: ["<|file_sep|>", "</s>"] });
      [answer, target] = [r.text, c.target];
    }
    const wanted = (c.fim?.added ?? "").split("\n").find((l) => l.trim())?.trim();
    const exact = norm(answer) === norm(target);
    // An edit model that hands back the code unchanged predicted nothing.
    const unchanged = mode !== "fim" && norm(answer) === norm(c.current);
    // Scored on the lines the change adds, not the window around them.
    const added = mode === "fim" ? c.fim.added : norm(c.target).split("\n").filter((l) => !norm(c.current).split("\n").includes(l)).join("\n");
    // The first line is what a person most often takes with Tab.
    const firstLine = !!wanted && norm(answer).split("\n").some((l) => l.trim() === wanted);
    const start = typed.trim();
    const got = norm(answer).split(String.fromCharCode(10)).find((l) => start && l.trim().startsWith(start))?.trim() ?? "";
    rows.push({ repo: c.repo, kind: c.kind, path: c.path, want: wanted, got, exact, firstLine, unchanged, overlap: overlap(answer, added), first: r.first, total: r.total, tokens: r.tokens });
    process.stderr.write(exact ? "o" : unchanged ? "-" : ".");
  }
  process.stderr.write("\n");
  const n = rows.length || 1;
  const summary = {
    mode, task, context, cases: rows.length,
    ...(context === "index" ? { contextChars: Math.round(shown / n) } : {}),
    firstLine: +(rows.filter((r) => r.firstLine).length / n).toFixed(3),
    // Hits of cases, by what the first line was.
    byKind: Object.fromEntries(["known", "new", "comment"].map((k) => [k, `${rows.filter((r) => r.kind === k && r.firstLine).length}/${rows.filter((r) => r.kind === k).length}`])),
    exact: +(rows.filter((r) => r.exact).length / n).toFixed(3),
    addedLines: +(rows.reduce((s, r) => s + r.overlap, 0) / n).toFixed(3),
    unchanged: +(rows.filter((r) => r.unchanged).length / n).toFixed(3),
    firstTokenMs: { median: Math.round(median(rows.map((r) => r.first))), p90: Math.round(p90(rows.map((r) => r.first))) },
    totalMs: { median: Math.round(median(rows.map((r) => r.total))), p90: Math.round(p90(rows.map((r) => r.total))) },
    tokens: Math.round(rows.reduce((s, r) => s + r.tokens, 0) / n),
  };
  console.log(JSON.stringify(summary));
  if (flag("out")) writeFileSync(flag("out"), JSON.stringify({ summary, rows }, null, 1));
}

/**
 * Checks the zeta format and both server shapes against a stand-in server on this computer: no
 * model is needed, and nothing is measured.
 */
async function selftest() {
  const { createServer } = await import("node:http");
  const assert = (await import("node:assert/strict")).default;
  const q = { path: "src/cart.rs", current: "fn a() {}\n\npub fn checkout(items: &[u32]) -> u32 {\n    let 합 = tot\n    합\n}\n\nfn b() {}", recent: [{ original: "pub fn checkout() {", updated: "pub fn checkout(items: &[u32]) -> u32 {" }], row: 3, col: 16 };
  const z = zetaPrompt(q, "files", { "src/price.rs": "pub fn total(items: &[u32]) -> u32" });
  assert.ok(z.prompt.startsWith("<[fim-suffix]>\n<[fim-prefix]><filename>src/price.rs\npub fn total(items: &[u32]) -> u32\n<filename>edit_history\n--- a/src/cart.rs\n+++ b/src/cart.rs\n-pub fn checkout() {\n+pub fn checkout(items: &[u32]) -> u32 {\n<filename>src/cart.rs\n<|marker_1|>fn a() {}"), z.prompt);
  assert.ok(z.prompt.includes("    let 합 = tot<|user_cursor|>\n    합\n}\n\n<|marker_2|>fn b() {}<|marker_3|>\n<[fim-middle]>"), z.prompt);
  assert.equal(zetaRead("<|marker_1|>a<|user_cursor|>\nb\n<|marker_2|>junk"), "a\nb\n");
  const rewritten = "fn a() {}\n\npub fn checkout(items: &[u32]) -> u32 {\n    let 합 = total(items);\n    합\n}\n";
  // The region ends with the empty line after the function; the model writes that again too.
  assert.equal(z.put("<|marker_1|>" + rewritten + "\n"), rewritten + "\nfn b() {}");
  // Both kinds of server, streaming the region back in two pieces.
  const asked = [];
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      asked.push({ path: req.url, body: JSON.parse(body) });
      res.writeHead(200, { "content-type": "text/event-stream" });
      const pieces = ["<|marker_1|>fn a() {}\n", "<|user_cursor|>x\n"];
      for (const p of pieces) res.write(`data: ${JSON.stringify(req.url === "/v1/completions" ? { choices: [{ text: p }] } : { content: p })}\n\n`);
      res.end(req.url === "/v1/completions" ? "data: [DONE]\n\n" : "");
    });
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const base = `http://127.0.0.1:${server.address().port}`;
  try {
    for (const path of ["/completion", "/v1/completions"]) {
      const r = await ask(base, path, { prompt: z.prompt, stop: ["<|marker_2|>"] });
      assert.equal(zetaRead(r.text), "fn a() {}\nx\n");
      assert.equal(r.tokens, 2);
    }
    assert.equal(asked[1].body.stream, true);
    assert.ok(asked[0].body.prompt.includes("<|user_cursor|>"));
  } finally {
    server.close();
  }
  console.log("selftest ok: zeta format, llama.cpp and OpenAI-compatible streams (nothing measured)");
}

// Only when run as a program; the functions above are also imported by tests and probes.
const main = process.argv[1] && import.meta.url === (await import("node:url")).pathToFileURL(process.argv[1]).href;
if (!main) {
  // imported
} else if (args[0] === "cases") {
  const repos = args.slice(1, args.findIndex((a, i) => i > 0 && a.startsWith("--")) >>> 0);
  const cases = repos.flatMap((repo) => casesOf(repo, Number(flag("max", 200))));
  const out = flag("out", "cases.json");
  writeFileSync(out, JSON.stringify(cases));
  const fim = cases.filter((c) => c.fim);
  const of = (k) => fim.filter((c) => c.kind === k).length;
  console.log(`${cases.length} cases from ${repos.length} repositories, ${fim.length} usable for fim (known ${of("known")}, new ${of("new")}, comment ${of("comment")}) → ${out}`);
} else if (args[0] === "run") {
  await run(args[1]);
} else if (args[0] === "selftest") {
  await selftest();
} else if (args[0]) {
  console.error("usage: completion-eval.mjs cases <repo>... | run <cases.json> --server URL --mode edit|fim|zeta | selftest");
  process.exit(2);
}
