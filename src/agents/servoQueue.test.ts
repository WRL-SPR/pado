import assert from "node:assert/strict";
import test from "node:test";
import { enqueueServo } from "./servoQueue.ts";

test("a delayed start finishes before old cleanup and the next mount starts", async () => {
  const order: string[] = [];
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  const start = enqueueServo("task", async () => { order.push("old start"); await pending; order.push("old ready"); });
  const stop = enqueueServo("task", async () => { order.push("old stop"); });
  const next = enqueueServo("task", async () => { order.push("new start"); });
  await enqueueServo("other-task", async () => { order.push("other task"); });
  release();
  await Promise.all([start, stop, next]);
  assert.deepEqual(order.filter((x) => x !== "other task"), ["old start", "old ready", "old stop", "new start"]);
});

test("one failed lifecycle call does not block cleanup or later starts", async () => {
  await assert.rejects(enqueueServo("failure", async () => { throw new Error("startup"); }));
  assert.equal(await enqueueServo("failure", async () => "cleaned"), "cleaned");
});
