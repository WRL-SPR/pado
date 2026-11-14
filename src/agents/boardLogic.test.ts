// node --test src/agents/boardLogic.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { DEFAULT_FLOW, brief, clashes, emptyItem, isReady, judge, explored, flagsOf, heldOutside, heldUntested, kept, ownChanges, nextFor, outside, overlaps, parseReply, queueFull, relative, report, reviewQueue, signalsOf, stages, startTally, tally, REVIEW_KEEP, tag, wouldCycle, type Board, type BoardItem, type Flow, type Tests } from "./boardLogic.ts";

const BOUNCE_LIMIT = DEFAULT_FLOW.bounce_limit;
const RESULT_LIMIT = DEFAULT_FLOW.result_limit;
const flow = (patch: Partial<Flow>): Flow => ({ ...DEFAULT_FLOW, ...patch });

const item = (id: string, patch: Partial<BoardItem> = {}): BoardItem => ({ ...emptyItem(id), title: `일 ${id}`, ...patch });
const board = (...items: BoardItem[]): Board => ({ v: 1, commit: false, items, reviews: [], holds: [], starts: [] });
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
  const text = brief(b.items[2], b, { progress: ["2026-11-13 09:05Z 끝남: API"], commits: ["abc1234 init"], testCommand: "npm test", code: "## 코드\n- src/api.ts:3 function users()" });
  assert.ok(text.startsWith(`${tag("c")} 화면`));
  // The code Pado read beforehand comes with the item, before how to answer.
  assert.ok(text.indexOf("- src/api.ts:3 function users()") > 0 && text.indexOf("- src/api.ts:3 function users()") < text.indexOf("## 끝낼 때"));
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

test("the review queue is longest wait first, and full at the flow's limit", () => {
  const b = board(
    item("a", { status: "review", waiting: 300 }),
    item("b", { status: "review", waiting: 100 }),
    item("c", { status: "doing" }),
    // One kept before waiting was recorded: when it last changed stands in.
    item("d", { status: "review", updated: 200 }),
  );
  assert.deepEqual(reviewQueue(b).map((i) => i.id), ["b", "d", "a"]);
  assert.equal(queueFull(b, DEFAULT_FLOW), true);
  assert.equal(queueFull(b, flow({ review_limit: 4 })), false);
  assert.equal(queueFull(b, flow({ review_limit: 0 })), false);
  assert.equal(queueFull(board(), DEFAULT_FLOW), false);
});

test("signals kept for the reviewer are danger first, without what is said elsewhere", () => {
  const got = signalsOf([
    { level: "warn", rule: "big", text: "한 파일에서  400줄이\n바뀜" },
    { level: "info", rule: "impact", text: "3곳에서 불러요" },
    { level: "danger", rule: "tests", text: "테스트 실패" },
    { level: "danger", rule: "review-codex", text: "검토자가 꼭 보라고 한 것" },
    { level: "warn", rule: "review-codex", text: "이름이 헷갈려요" },
    { level: "danger", rule: "secret", text: "키로 보이는 값" },
  ]);
  assert.deepEqual(got, ["위험: 키로 보이는 값", "주의: 한 파일에서 400줄이 바뀜", "주의: 이름이 헷갈려요"]);
  assert.equal(signalsOf(Array.from({ length: 30 }, () => ({ level: "warn", rule: "x", text: "가".repeat(500) }))).every((t) => t.length <= 200), true);
  assert.equal(signalsOf(Array.from({ length: 30 }, () => ({ level: "warn", rule: "x", text: "가" }))).length, 10);
});

test("files outside what an item was given are found", () => {
  assert.deepEqual(outside({ files: ["src/auth", "docs/login.md"], changed: ["src/auth/a.ts", "SRC\\Auth\\b.ts", "docs/login.md", "src/authz.ts", "package.json"] }), ["src/authz.ts", "package.json"]);
  // No range was named, so nothing inside the folder is outside it; a path out of the folder always is.
  assert.deepEqual(outside({ files: [], changed: ["a.ts", "C:/other/b.ts", "/etc/hosts"] }), ["C:/other/b.ts", "/etc/hosts"]);
});

test("the report puts what to look at first and decides nothing", () => {
  const kinds = (patch: Partial<BoardItem>, f: Flow = DEFAULT_FLOW) => report(item("a", { status: "review", ...patch }), f, false).look.map((l) => l.kind).join(" ");
  // Clean work: every check the flow has ran, and it stayed in its range.
  const clean = report(item("a", { status: "review", stopped: "manual", manual: "화면", reason: "직접 확인해 주세요: 화면", files: ["src"], changed: ["src/a.ts"], ran: ["tests", "danger"], checked: "테스트 통과 (npm test, 3초)" }), DEFAULT_FLOW, false);
  assert.deepEqual(clean.look, [{ kind: "why", text: "직접 확인해 주세요: 화면" }]);
  assert.deepEqual(clean.rest, ["테스트 통과 (npm test, 3초)", "돈 검사: 테스트, 위험 신호", "바뀐 파일 1개 (모두 범위 안)"]);
  // Everything at once, in the order a person should read it.
  const bad = report(item("a", { status: "review", stopped: "danger", reason: "검사에서 위험 신호가 나왔어요", signals: ["위험: 키로 보이는 값"], files: ["src"], changed: ["src/a.ts", "package.json"], ran: ["tests", "danger"], bounces: 2 }), flow({ cross_review: "codex" }), false);
  assert.deepEqual(bad.look.map((l) => l.kind), ["why", "signal", "outside", "unchecked", "bounced"]);
  assert.equal(bad.look[2].text, "건드리기로 한 범위 밖의 파일 1개: package.json");
  assert.equal(bad.look[3].text, "돌지 않은 검사: 교차 검토");
  // Waiting at the tests because there is no command: the reason says so, the list doesn't repeat it.
  assert.equal(kinds({ stopped: "tests", reason: "확인한 테스트 명령이 없어요", changed: ["a.ts"], ran: ["danger"] }), "why");
  // Closed with nothing changed and nothing run.
  assert.equal(kinds({ status: "done", tests: false }), "unchecked untouched");
  assert.equal(kinds({ status: "done", tests: false }, flow({ danger_review: false })), "untouched");
});

test("a look is kept with what the report flagged, and only the newest are kept", () => {
  const it = item("a", { status: "review", reason: "직접 확인해 주세요", signals: ["위험: 키", "주의: 큼"], files: ["src"], changed: ["src/a.ts", "x.ts"], ran: ["tests", "danger"] });
  assert.deepEqual(flagsOf(it, DEFAULT_FLOW, false), ["signal", "outside"]);
  assert.deepEqual(flagsOf(item("b", { status: "review", reason: "직접 확인해 주세요", changed: ["a.ts"], ran: ["tests", "danger"] }), DEFAULT_FLOW, false), []);
  let list: number[] = [];
  for (let n = 0; n < REVIEW_KEEP + 5; n++) list = kept(list, n);
  assert.equal(list.length, REVIEW_KEEP);
  assert.deepEqual([list[0], list[list.length - 1]], [5, REVIEW_KEEP + 4]);
});

test("the tally counts the looks since a time, flagged apart from clean", () => {
  const r = (at: number, waited: number, flags: string[], sent_back: boolean, bounces = 0) => ({ at, waited, bounces, flags: flags as never[], sent_back });
  const b = {
    reviews: [r(50, 9999, ["signal"], true), r(100, 600, ["signal"], true, 2), r(200, 60, [], false), r(300, 7200, ["outside", "bounced"], false, 1), r(400, 120, [], true)],
    holds: [10, 150, 250],
  };
  assert.deepEqual(tally(b, 100), {
    reviews: 4, waitMedian: 120, waitLongest: 7200, sentBack: 2, flagged: 2, flaggedSentBack: 1, clean: 2, cleanSentBack: 1, bounces: 3, holds: 2,
  });
  assert.deepEqual(tally({ reviews: [], holds: [] }, 0), { reviews: 0, waitMedian: 0, waitLongest: 0, sentBack: 0, flagged: 0, flaggedSentBack: 0, clean: 0, cleanSentBack: 0, bounces: 0, holds: 0 });
});

test("what a worker did before its first edit is counted from its tool calls", () => {
  const steps = [
    { title: "파일 읽기", file: "src/ui/panel.ts" },
    { title: "내용 검색" },
    { title: "파일 읽기", file: "src/store.ts" },
    { title: "파일 읽기", file: "SRC\\store.ts" },
    { title: "명령 실행" },
    { title: "파일 찾기" },
    { title: "생각" },
    { title: "파일 수정", file: "src/ui/panel.ts" },
    { title: "파일 읽기", file: "src/other.ts" },
    { title: "명령 실행" },
  ];
  // Its own file once, one file outside read twice, and nothing after the edit.
  assert.deepEqual(explored(steps, ["src/ui"]), { reads: 1, own: 1, searches: 2, commands: 1 });
  // No range was given: every read is a look around.
  assert.deepEqual(explored(steps, []), { reads: 2, own: 0, searches: 2, commands: 1 });
  // It changed nothing: counted to the end.
  assert.deepEqual(explored([{ title: "명령 실행" }, { title: "파일 읽기", file: "a.ts" }], ["a.ts"]), { reads: 0, own: 1, searches: 0, commands: 1 });
});

test("looking around is averaged apart for work that came with a packet and work that didn't", () => {
  const s = (at: number, packet: boolean, reads: number, searches: number, commands: number) => ({ at, packet, reads, own: 1, searches, commands });
  const starts = [s(50, true, 9, 9, 9), s(100, true, 1, 0, 0), s(200, true, 0, 1, 1), s(300, false, 4, 3, 2), s(400, true, 2, 0, 0)];
  assert.deepEqual(startTally(starts, 100), {
    with: { n: 3, reads: 1, searches: 0.3, commands: 0.3, steps: 1.7 },
    without: { n: 1, reads: 4, searches: 3, commands: 2, steps: 9 },
  });
  assert.deepEqual(startTally([], 0).with, { n: 0, reads: 0, searches: 0, commands: 0, steps: 0 });
});

test("files another session changed in the shared folder are not laid at this item's door", () => {
  const b = board(
    item("mine", { status: "doing", session: "s1", files: ["app.py"] }),
    item("theirs", { status: "doing", session: "s2", files: ["sub"] }),
    item("idle", { status: "todo", files: ["docs"] }),
    item("same", { status: "doing", session: "s1", files: ["lib"] }),
  );
  // In its own range, in nobody's range, in an idle item's range, in its own session's other item: its own.
  assert.deepEqual(ownChanges(b.items[0], b, ["app.py", "sub/greet.py", "README.md", "docs/a.md", "lib/x.py", "SUB\\other.py"]), ["app.py", "README.md", "docs/a.md", "lib/x.py"]);
  // Named in both ranges: this item's as much as the other's.
  const both = board(item("mine", { status: "doing", session: "s1", files: ["sub/greet.py"] }), item("theirs", { status: "review", session: "s2", files: ["sub"] }));
  assert.deepEqual(ownChanges(both.items[0], both, ["sub/greet.py", "sub/x.py"]), ["sub/greet.py"]);
  // The other session's item closed first: still its file, if it closed after this one was handed over.
  const closed = (when: number) => board(item("mine", { status: "doing", session: "s1", files: ["app.py"], updated: 100 }), item("theirs", { status: "done", session: "s2", files: ["sub"], updated: when }));
  assert.deepEqual(ownChanges(closed(150).items[0], closed(150), ["app.py", "sub/greet.py"]), ["app.py"]);
  assert.deepEqual(ownChanges(closed(50).items[0], closed(50), ["app.py", "sub/greet.py"]), ["app.py", "sub/greet.py"]);
  // The other's work already waited for its look before this one was handed over: what changes
  // in its range now is this one's doing, whether or not this one has a range.
  const waited = (when: number) => board(item("mine", { status: "doing", session: "s1", updated: 100 }), item("theirs", { status: "review", session: "s2", files: ["sub"], updated: when }));
  assert.deepEqual(ownChanges(waited(50).items[0], waited(50), ["sub/greet.py"]), ["sub/greet.py"]);
  assert.deepEqual(ownChanges(waited(150).items[0], waited(150), ["sub/greet.py"]), []);
  // With no range of its own, what lies in another session's range is still the other's.
  const open = board(item("mine", { status: "doing", session: "s1" }), item("theirs", { status: "doing", session: "s2", files: ["sub"] }));
  assert.deepEqual(ownChanges(open.items[0], open, ["app.py", "sub/greet.py"]), ["app.py"]);
});

test("work that left its range waits for the user instead of closing on its own", () => {
  const done = { kind: "done", result: "했어요", checked: "테스트 없이" } as const;
  assert.deepEqual(heldOutside(done, []), done);
  const held = heldOutside(done, ["README.md"]);
  assert.equal(held.kind, "review");
  assert.ok(held.kind === "review" && held.reason.includes("README.md") && held.at === "danger" && held.result === "했어요");
  // What already waits or was sent back is left as it is.
  const back = { kind: "bounce", text: "x", checked: "y", at: "tests" } as const;
  assert.deepEqual(heldOutside(back, ["README.md"]), back);
  // The brief tells a worker whose item wants tests not to run them itself.
  const b = board(item("a", { tests: true }), item("b", { tests: false }));
  const bundle = { progress: [], commits: [], testCommand: null };
  assert.match(brief(b.items[0], b, bundle), /테스트는 Pado가 돌려요/);
  assert.doesNotMatch(brief(b.items[1], b, bundle), /테스트는 Pado가 돌려요/);
});

test("passing tests do not close work they never touch", () => {
  const done = { kind: "done", result: "했어요", checked: "테스트 통과" } as const;
  assert.deepEqual(heldUntested(done, { tests: true }, []), done);
  const held = heldUntested(done, { tests: true }, ["src/reset.ts"]);
  assert.ok(held.kind === "review" && held.at === "tests" && held.reason.includes("src/reset.ts") && held.reason.includes("통과했지만"));
  // An item that didn't ask for tests isn't held to them.
  assert.deepEqual(heldUntested(done, { tests: false }, ["src/reset.ts"]), done);
});
