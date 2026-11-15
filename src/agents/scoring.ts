// The comparison scorecard: what Pado already knows about each candidate of a "비교" (its turn
// checks, tests, cross review, time and tokens), put side by side so picking one isn't a guess.
// Only counting, no judging by a model. The rules are pado-board's (`scoring`), shared with the
// native app: this file says what a session holds and asks for the scores.
import { invoke } from "@tauri-apps/api/core";
import type { SessionState } from "./session";

export type TestOutcome = "pass" | "fail" | "timeout" | "none";
export type Lines = { added: number; removed: number };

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
  lines: Lines | null;
  seconds: number;
  /** "1분 5초", "42초". */
  secondsText: string;
  /** Input and output tokens it reported (cached input apart); null when the agent doesn't say. */
  tokens: number | null;
  cached: number;
}

export type Column = "tests" | "danger" | "review" | "lines" | "seconds" | "tokens";

export interface Table {
  scores: Score[];
  /** Per column, the candidates that stand best there; empty when the column says nothing. */
  leaders: Record<Column, number[]>;
  /** The one candidate ahead on what the checks can tell, or null. */
  ahead: number | null;
}

/** What a candidate's session holds that the scorecard counts. */
export function candidate(s: Pick<SessionState, "items" | "status" | "changes" | "tokens">, lines: Lines | null) {
  return {
    busy: s.status === "running" || s.status === "starting" || s.status === "waiting",
    checks: s.items.flatMap((i) =>
      i.kind === "check"
        ? [{
            findings: i.findings.map((f) => ({ level: f.level, rule: f.rule, text: f.text })),
            tests: i.test?.state === "done" ? { success: i.test.success, timedOut: i.test.timedOut } : null,
            reviewed: i.review?.state === "done",
          }]
        : [],
    ),
    files: s.changes.filter((c) => c.status !== "reverted").length,
    lines,
    seconds: s.items.reduce((n, i) => n + (i.kind === "turn" ? i.seconds ?? 0 : 0), 0),
    tokens: s.tokens ? s.tokens.input + s.tokens.output : null,
    cached: s.tokens?.cached ?? 0,
  };
}

/** The candidates' scores, the best of each column and who is ahead. */
export const scoreTable = (candidates: ReturnType<typeof candidate>[]) => invoke<Table>("score_table", { candidates });

/** Lines `after` has that `before` hadn't, and the other way round. null is a file that isn't there. */
export const lineCount = (before: string | null, after: string | null) => invoke<Lines>("score_lines", { before, after });
