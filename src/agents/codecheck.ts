// The verification gate's look at an agent's turn (engine 2, docs/verification-gate-plan.md): what
// in the changed files deserves a second look. The rules are pado-board's (`check::risk_signals`),
// shared with the native app and the work board; this file asks for them. The tests and the blast
// radius come on top (session.ts, impact.ts).
import { invoke } from "@tauri-apps/api/core";
import type { GateFinding } from "../lib/ipc";

export interface ChangedFile {
  path: string;
  /** null: the file is new. */
  before: string | null;
  /** null: the file was deleted. */
  after: string | null;
}

/** What in a turn's changes deserves a second look. */
export const riskSignals = (files: ChangedFile[]) => invoke<GateFinding[]>("turn_risk_signals", { files });

/**
 * The files' changes as one diff to read (the changed blocks with a few lines around them). `bare`
 * leaves out the lines naming the file; nothing changed is then "".
 */
export const diffText = (files: ChangedFile[], bare = false) => invoke<string>("diff_text", { files, bare });

/** What a cross reviewer's answer says, as findings: `[필수]`, `[권장]`, `[참고]`; none of these is "found nothing". */
export const reviewFindings = (reviewer: "claude" | "codex", answer: string) => invoke<GateFinding[]>("review_findings", { reviewer, answer });
