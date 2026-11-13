// The comparison scorecard: what Pado already knows about each candidate of a "비교" (its turn
// checks, tests, cross review, time and tokens), put side by side so picking one isn't a guess.
// Only counting, no judging by a model. Nothing from the app is imported at run time, so it can be
// tested alone: `node --test src/agents/scoring.test.ts`.
import type { SessionState } from "./session";

export type TestOutcome = "pass" | "fail" | "timeout" | "none";

export interface Score {
  /** Still working: its numbers aren't final. */
  busy: boolean;
  /** How the project's tests went the last time they ran after one of its turns. */
  tests: TestOutcome;
  /** Danger and warning findings of its turn checks, each counted once. */
  danger: number;
  warn: number;
  /** What another vendor's agent found in its diff; null when no cross review ran. */
  review: { must: number; should: number } | null;
  /** Files it changed and didn't put back. */
  files: number;
  /** Lines added and removed against the originals; null while unknown. */
  lines: { added: number; removed: number } | null;
  seconds: number;
  /** Input and output tokens it reported (cached input apart); null when the agent doesn't say. */
  tokens: number | null;
  cached: number;
}

/** Lines `after` has that `before` hadn't, and the other way round, counted like a diff's + and - but ignoring moves. */
export function lineCount(before: string | null, after: string | null): { added: number; removed: number } {
  const lines = (t: string | null) => (t === null || t === "" ? [] : t.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n"));
  const left = new Map<string, number>();
  for (const l of lines(before)) left.set(l, (left.get(l) ?? 0) + 1);
  let added = 0;
  for (const l of lines(after)) {
    const n = left.get(l) ?? 0;
    if (n) left.set(l, n - 1);
    else added++;
  }
  let removed = 0;
  left.forEach((n) => (removed += n));
  return { added, removed };
}

export function score(s: Pick<SessionState, "items" | "status" | "changes" | "tokens">, lines: Score["lines"]): Score {
  const checks = s.items.flatMap((i) => (i.kind === "check" ? [i] : []));
  const ran = [...checks].reverse().find((c) => c.test?.state === "done")?.test;
  const tests: TestOutcome = ran?.state !== "done" ? "none" : ran.timedOut ? "timeout" : ran.success ? "pass" : "fail";
  const seen = new Map<string, string>();
  for (const c of checks) for (const f of c.findings) if (f.rule !== "tests" && (f.level === "danger" || f.level === "warn")) seen.set(`${f.rule}\n${f.text}`, f.rule.startsWith("review-") ? `review-${f.level}` : f.level);
  const count = (k: string) => [...seen.values()].filter((v) => v === k).length;
  const reviewed = checks.some((c) => c.review?.state === "done");
  return {
    busy: s.status === "running" || s.status === "starting" || s.status === "waiting",
    tests,
    danger: count("danger"),
    warn: count("warn"),
    review: reviewed ? { must: count("review-danger"), should: count("review-warn") } : null,
    files: s.changes.filter((c) => c.status !== "reverted").length,
    lines,
    seconds: s.items.reduce((n, i) => n + (i.kind === "turn" ? i.seconds ?? 0 : 0), 0),
    tokens: s.tokens ? s.tokens.input + s.tokens.output : null,
    cached: s.tokens?.cached ?? 0,
  };
}

export type Column = "tests" | "danger" | "review" | "lines" | "seconds" | "tokens";

const TEST_RANK: Record<TestOutcome, number> = { pass: 0, none: 1, timeout: 2, fail: 2 };

/** A candidate's standing in a column, lower is better; null when it has nothing to compare there. */
function rank(s: Score, col: Column): number | null {
  switch (col) {
    case "tests":
      return TEST_RANK[s.tests];
    case "danger":
      return s.danger * 1000 + s.warn;
    case "review":
      return s.review && s.review.must * 1000 + s.review.should;
    case "lines":
      return s.lines && s.lines.added + s.lines.removed;
    case "seconds":
      return s.seconds || null;
    case "tokens":
      return s.tokens;
  }
}

/**
 * Per column, the candidates that stand best there. Empty when the column says nothing: every
 * candidate is level, or fewer than two have a value. A candidate still working, or one that
 * changed nothing, is never best.
 */
export function leaders(scores: Score[]): Record<Column, number[]> {
  const cols: Column[] = ["tests", "danger", "review", "lines", "seconds", "tokens"];
  const out = {} as Record<Column, number[]>;
  for (const col of cols) {
    const ranks = scores.map((s) => (s.busy || !s.files ? null : rank(s, col)));
    const known = ranks.filter((r): r is number => r !== null);
    const best = Math.min(...known);
    out[col] = known.length < 2 || known.every((r) => r === best) ? [] : ranks.flatMap((r, i) => (r === best ? [i] : []));
  }
  return out;
}

/**
 * The one candidate ahead on what the checks can tell (tests, then danger signals, then what the
 * cross review insists on), or null when two are level or anyone is still working. Size, time and
 * tokens don't decide it: a smaller or cheaper change isn't a better one.
 */
export function ahead(scores: Score[]): number | null {
  if (scores.length < 2 || scores.some((s) => s.busy)) return null;
  const key = (s: Score) => [s.files ? 0 : 1, TEST_RANK[s.tests], s.danger, s.review?.must ?? 0, s.warn];
  const cmp = (a: number[], b: number[]) => a.map((x, i) => x - b[i]).find((d) => d !== 0) ?? 0;
  const order = scores.map((s, i) => ({ i, k: key(s) })).sort((a, b) => cmp(a.k, b.k));
  return cmp(order[0].k, order[1].k) < 0 && scores[order[0].i].tests !== "fail" && scores[order[0].i].tests !== "timeout" ? order[0].i : null;
}

/** "1분 5초", "42초". */
export function duration(seconds: number) {
  return seconds >= 60 ? `${Math.floor(seconds / 60)}분 ${seconds % 60}초` : `${seconds}초`;
}
