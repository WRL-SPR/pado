// node --test src/agents/boardLogic.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { DEFAULT_FLOW, brief, clashes, emptyItem, isReady, judge, nextFor, overlaps, parseReply, relative, stages, tag, wouldCycle, type Board, type BoardItem, type Flow, type Tests } from "./boardLogic.ts";

const BOUNCE_LIMIT = DEFAULT_FLOW.bounce_limit;
const RESULT_LIMIT = DEFAULT_FLOW.result_limit;
const flow = (patch: Partial<Flow>): Flow => ({ ...DEFAULT_FLOW, ...patch });

const item = (id: string, patch: Partial<BoardItem> = {}): BoardItem => ({ ...emptyItem(id), title: `일 ${id}`, ...patch });
const board = (...items: BoardItem[]): Board => ({ v: 1, commit: false, items });
const pass: Tests = { state: "pass", command: "npm test", seconds: 3 };

test("an item is ready only when everything before it is done and nothing waits on the user", () => {
  const b = board(item("a", { status: "done" }), item("b", { status: "doing" }), item("c", { after: ["a"] }), item("d", { after: ["a", "b"] }), item("e", { decision: true }));
  assert.equal(isReady(b.items[2], b), true);
  assert.equal(isReady(b.items[3], b), false);
  assert.equal(isReady(b.items[4], b), false);
  assert.equal(isReady(b.items[0], b), false);
  // Waiting for an item that was deleted never becomes ready by accident.
  assert.equal(isReady(item("x", { after: ["gone"] }), b), false);
});

test("order that loops is caught before it is saved", () => {
  const b = board(item("a"), item("b", { after: ["a"] }), item("c", { after: ["b"] }));
  assert.equal(wouldCycle(b, "a", ["c"]), true);
  assert.equal(wouldCycle(b, "a", ["a"]), true);
  assert.equal(wouldCycle(b, "c", ["a"]), false);
  assert.equal(wouldCycle(b, "new", ["c"]), false);
});

test("files overlap when one is, holds, or sits inside the other", () => {
  assert.deepEqual(overlaps(["src/a.ts"], ["SRC\\a.ts"]), ["src/a.ts"]);
  assert.deepEqual(overlaps(["src/"], ["src/agents/x.ts"]), ["src/"]);
  assert.deepEqual(overlaps(["src/agents/x.ts"], ["./src"]), ["src/agents/x.ts"]);
  assert.deepEqual(overlaps(["src/a.ts"], ["src/a.tsx", "src-tauri"]), []);
  assert.deepEqual(overlaps([], ["src"]), []);
  const b = board(item("a", { status: "doing", files: ["src"] }), item("b", { status: "done", files: ["src"] }), item("c", { files: ["src/x.ts"] }));
  assert.deepEqual(clashes(b.items[2], b).map((c) => c.item.id), ["a"]);
});

test("the closing line is read from the end of the answer", () => {
  assert.deepEqual(parseReply("했어요.\n\n결과: 로그인 함수 2개를 바꿨어요"), { kind: "done", result: "로그인 함수 2개를 바꿨어요" });
  assert.deepEqual(parseReply("- **결과**: a\n  b"), { kind: "done", result: "a b" });
  assert.deepEqual(parseReply("결과: 처음\n다시 해 보니\n막힘: 권한이 없어요"), { kind: "blocked", reason: "권한이 없어요" });
  assert.equal(parseReply("테스트 결과는 좋아요. 계속할까요?"), null);
  assert.equal(parseReply("결과:"), null);
});

test("the agent cannot declare itself done", () => {
  const it = item("a");
  assert.deepEqual(judge(it, null, pass, []), { kind: "keep" });
  assert.equal(judge(it, { kind: "done", result: "ok" }, pass, []).kind, "done");
  // Tests asked for but failing: back to the worker with the failure, then to the user.
  const failed = judge(it, { kind: "done", result: "ok" }, { state: "fail", command: "npm test", output: "1 failed" }, []);
  assert.equal(failed.kind, "bounce");
  assert.match(failed.kind === "bounce" ? failed.text : "", /1 failed/);
  assert.equal(judge({ ...it, bounces: BOUNCE_LIMIT }, { kind: "done", result: "ok" }, { state: "fail", command: "npm test", output: "" }, []).kind, "blocked");
  // No confirmed command: Pado can't check, so a person does.
  assert.equal(judge(it, { kind: "done", result: "ok" }, { state: "none" }, []).kind, "review");
  assert.equal(judge({ ...it, tests: false }, { kind: "done", result: "ok" }, { state: "none" }, []).kind, "done");
  assert.equal(judge(it, { kind: "done", result: "ok" }, pass, ["비밀값"]).kind, "review");
  assert.equal(judge({ ...it, manual: "로그인 화면" }, { kind: "done", result: "ok" }, pass, []).kind, "review");
  assert.equal(judge(it, { kind: "blocked", reason: "x" }, pass, []).kind, "blocked");
});

test("a long result goes back to be shortened", () => {
  const long = "가".repeat(RESULT_LIMIT + 1);
  assert.equal(judge(item("a"), { kind: "done", result: long }, pass, []).kind, "bounce");
  assert.equal(judge(item("a"), { kind: "done", result: "가".repeat(RESULT_LIMIT) }, pass, []).kind, "done");
  assert.equal(judge(item("a", { bounces: BOUNCE_LIMIT }), { kind: "done", result: long }, pass, []).kind, "blocked");
});

test("a worker gets its own item and one line per earlier result, not the board", () => {
  const b = board(
    item("a", { status: "done", title: "API", result: "GET /users 추가" }),
    item("b", { status: "todo", title: "비밀 일", goal: "다른 세션의 일" }),
    item("c", { title: "화면", goal: "목록 화면", after: ["a"], files: ["src/ui"], output: "바뀐 파일" }),
  );
  const text = brief(b.items[2], b, { progress: ["2026-11-13 09:05Z 끝남: API"], commits: ["abc1234 init"], testCommand: "npm test" });
  assert.ok(text.startsWith(`${tag("c")} 화면`));
  assert.match(text, /API: GET \/users 추가/);
  assert.match(text, /건드릴 범위: src\/ui/);
  assert.match(text, /npm test/);
  assert.doesNotMatch(text, /비밀 일|다른 세션의 일/);
  assert.doesNotMatch(text, /커밋은 Pado가/);
  assert.match(brief(b.items[2], { ...b, commit: true }, { progress: [], commits: [], testCommand: null }), /커밋은 Pado가/);
});

test("changed files are kept relative to the session's folder", () => {
  assert.equal(relative("C:\\work\\app", "C:\\work\\app\\src\\a.ts"), "src/a.ts");
  assert.equal(relative("C:\\work\\app\\", "c:/work/app/b.ts"), "b.ts");
  assert.equal(relative("C:\\work\\app", "C:\\work\\application\\a.ts"), "C:/work/application/a.ts");
});

test("the flow's rules change what counts as done", () => {
  const it = item("a");
  const ok = { kind: "done", result: "ok" } as const;
  const fail: Tests = { state: "fail", command: "npm test", output: "x" };
  // No sending back at all: the first failure waits for the user.
  assert.equal(judge(it, ok, fail, [], flow({ bounce_limit: 0 })).kind, "blocked");
  assert.equal(judge({ ...it, bounces: 2 }, ok, fail, [], flow({ bounce_limit: 3 })).kind, "bounce");
  assert.equal(judge(it, { kind: "done", result: "가".repeat(400) }, pass, [], flow({ result_limit: 500 })).kind, "done");
  // Rules the user turned off (after Pado's dialog) let the item through, and say so.
  assert.equal(judge(it, ok, { state: "none" }, [], flow({ no_tests_review: false })).kind, "done");
  const through = judge(it, ok, pass, ["비밀값"], flow({ danger_review: false }));
  assert.equal(through.kind, "done");
  assert.match(through.kind === "done" ? through.checked : "", /위험 신호 1개/);
  // What the cross review insists on always reaches the user.
  const reviewed = judge(it, ok, pass, [], flow({ cross_review: "codex" }), ["Codex: 경계값 처리 없음"]);
  assert.deepEqual([reviewed.kind, reviewed.kind === "review" && reviewed.at], ["review", "review"]);
  assert.match(brief(it, board(it), { progress: [], commits: [], testCommand: null }, flow({ result_limit: 500 })), /500자 안으로/);
});

test("the step line shows where an item is and where it was turned back", () => {
  const line = (patch: Partial<BoardItem>, f: Flow = DEFAULT_FLOW, commit = false) => stages(item("a", patch), f, commit).map((s) => `${s.key}:${s.state}`).join(" ");
  assert.equal(line({}), "assign:todo work:todo result:todo tests:todo danger:todo done:todo");
  assert.equal(line({ status: "doing" }), "assign:done work:now result:todo tests:todo danger:todo done:todo");
  // Sent back after failing tests: working again, with the step that failed marked.
  assert.equal(line({ status: "doing", stopped: "tests", bounces: 1 }), "assign:done work:now result:todo tests:fail danger:todo done:todo");
  assert.equal(line({ status: "review", stopped: "manual", manual: "화면" }), "assign:done work:done result:done tests:done danger:done manual:now done:todo");
  assert.equal(line({ status: "blocked", stopped: "work" }), "assign:done work:fail result:todo tests:todo danger:todo done:todo");
  assert.equal(line({ status: "blocked", stopped: "tests" }), "assign:done work:done result:done tests:fail danger:todo done:todo");
  // Steps that don't apply are left out; an item that changed nothing has no commit to show as made.
  assert.equal(line({ status: "done", tests: false, ran: ["review"] }, flow({ danger_review: false, cross_review: "codex" }), true), "assign:done work:done result:done review:done commit:skip done:done");
  assert.equal(line({ status: "done", commit: "abc1234", ran: ["tests", "danger"] }, DEFAULT_FLOW, true), "assign:done work:done result:done tests:done danger:done commit:done done:done");
  // Closed by the user with no test command and nothing for a reviewer to read: those checks didn't pass, they didn't run.
  assert.equal(line({ status: "done", ran: ["danger"] }, flow({ cross_review: "codex" })), "assign:done work:done result:done tests:skip review:skip danger:done done:done");
  // The rule it stopped at was turned off since: it shows at the next step there is.
  assert.equal(line({ status: "review", stopped: "danger", manual: "화면" }, flow({ danger_review: false })), "assign:done work:done result:done tests:done manual:now done:todo");
});

test("the next item for a session fits its profile and clashes with nothing", () => {
  const b = board(
    item("a", { status: "doing", files: ["src"] }),
    item("b", { files: ["src/x.ts"] }),
    item("c", { profile: "reviewer" }),
    item("d", { after: ["a"] }),
    item("e"),
  );
  assert.equal(nextFor(b, undefined)?.id, "e");
  assert.equal(nextFor(b, "reviewer")?.id, "c");
  assert.equal(nextFor(board(item("a", { decision: true })), undefined), undefined);
});
