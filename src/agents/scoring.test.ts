// node --test src/agents/scoring.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { ahead, duration, leaders, lineCount, score, type Score } from "./scoring.ts";

type State = Parameters<typeof score>[0];
type Finding = { level: "ok" | "info" | "warn" | "danger"; rule: string; text: string };

const check = (id: string, findings: Finding[], success?: boolean, reviewed = false): State["items"][number] => ({
  kind: "check", id, status: "done", files: 1, findings,
  test: success === undefined ? { state: "ask", suggestion: null } : { state: "done", command: "npm test", success, seconds: 2, output: "", timedOut: false },
  review: reviewed ? { state: "done", reviewer: "codex" } : undefined,
});
const state = (patch: Partial<State>): State => ({ items: [], status: "idle", changes: [{ path: "a.ts", baseline: "", status: "pending" }], tokens: undefined, ...patch });
const base: Score = { busy: false, tests: "pass", danger: 0, warn: 0, review: null, files: 1, lines: { added: 10, removed: 2 }, seconds: 60, tokens: 1000, cached: 0 };

test("lines are counted like a diff, whatever the line endings", () => {
  assert.deepEqual(lineCount("a\nb\nc\n", "a\r\nB\r\nc\r\nd\r\n"), { added: 2, removed: 1 });
  assert.deepEqual(lineCount(null, "a\nb"), { added: 2, removed: 0 });
  assert.deepEqual(lineCount("a\nb", null), { added: 0, removed: 2 });
  assert.deepEqual(lineCount("x\nx", "x"), { added: 0, removed: 1 });
  assert.deepEqual(lineCount("", ""), { added: 0, removed: 0 });
});

test("a candidate's score comes from its turn checks", () => {
  const secret: Finding = { level: "danger", rule: "secret", text: "비밀값" };
  const s = score(
    state({
      items: [
        { kind: "turn", id: "t-1", files: [], seconds: 40 },
        check("c-1", [secret, { level: "danger", rule: "tests", text: "테스트 실패" }], false),
        { kind: "turn", id: "t-2", files: [], seconds: 25 },
        // The same finding in a later turn is one finding; the last test run is the one that counts.
        check("c-2", [secret, { level: "warn", rule: "ci", text: "CI" }, { level: "danger", rule: "review-codex", text: "Codex: 필수" }, { level: "warn", rule: "review-codex", text: "Codex: 권장" }], true, true),
      ],
      changes: [{ path: "a", baseline: "", status: "pending" }, { path: "b", baseline: "", status: "reverted" }, { path: "c", baseline: null, status: "accepted" }],
      tokens: { input: 700, output: 300, cached: 5000 },
    }),
    null,
  );
  assert.deepEqual(s, { busy: false, tests: "pass", danger: 1, warn: 1, review: { must: 1, should: 1 }, files: 2, lines: null, seconds: 65, tokens: 1000, cached: 5000 });
  assert.equal(score(state({ items: [check("c", [])] }), null).tests, "none");
  assert.equal(score(state({ status: "waiting" }), null).busy, true);
  assert.equal(score(state({}), null).tokens, null);
});

test("a column names a best candidate only when it tells them apart", () => {
  const l = leaders([base, { ...base, tests: "fail", danger: 1, seconds: 30, tokens: null }, { ...base, lines: { added: 3, removed: 0 } }]);
  assert.deepEqual(l.tests, [0, 2]);
  assert.deepEqual(l.danger, [0, 2]);
  assert.deepEqual(l.lines, [2]);
  assert.deepEqual(l.seconds, [1]);
  // Level, or with nothing to compare against: no one is marked.
  assert.deepEqual(l.tokens, []);
  assert.deepEqual(l.review, []);
  // Still working, or having changed nothing, never counts as best.
  assert.deepEqual(leaders([{ ...base, busy: true, seconds: 1 }, base, { ...base, seconds: 90 }]).seconds, [1]);
  assert.deepEqual(leaders([{ ...base, files: 0, seconds: 1 }, base, { ...base, seconds: 90 }]).seconds, [1]);
});

test("one candidate is ahead only on what the checks can tell", () => {
  assert.equal(ahead([base, { ...base, tests: "fail" }]), 0);
  assert.equal(ahead([{ ...base, danger: 1 }, base]), 1);
  assert.equal(ahead([base, { ...base, review: { must: 1, should: 0 } }]), 0);
  // Smaller, faster or cheaper doesn't decide it.
  assert.equal(ahead([base, { ...base, lines: { added: 1, removed: 0 }, seconds: 5, tokens: 10 }]), null);
  assert.equal(ahead([base, { ...base, busy: true, tests: "fail" }]), null);
  // The better of two failures isn't a recommendation; nor is a candidate that changed nothing.
  assert.equal(ahead([{ ...base, tests: "fail" }, { ...base, tests: "fail", danger: 2 }]), null);
  assert.equal(ahead([{ ...base, files: 0 }, { ...base, warn: 3 }]), 1);
  assert.equal(ahead([base]), null);
});

test("time reads in minutes past a minute", () => {
  assert.equal(duration(42), "42초");
  assert.equal(duration(125), "2분 5초");
});
