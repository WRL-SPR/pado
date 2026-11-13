import assert from "node:assert/strict";
import test from "node:test";
import { graphLayout } from "./chartLayout.ts";
test("graph layout is bounded and deterministic with loops and missing endpoints", () => {
  const ids = Array.from({ length: 80 }, (_, i) => String(i));
  const edges = [
    { from: "0", to: "0" },
    { from: "0", to: "missing" },
    ...ids.slice(1).map((id) => ({ from: "0", to: id })),
  ];
  const first = graphLayout(ids, edges);
  assert.equal(first.length, 60);
  assert.deepEqual(first, graphLayout(ids, edges));
  assert.ok(
    first.every(
      (n) =>
        Number.isFinite(n.x) &&
        Number.isFinite(n.y) &&
        n.x >= 65 &&
        n.x <= 695 &&
        n.y >= 35 &&
        n.y <= 385,
    ),
  );
  assert.deepEqual(graphLayout([], []), []);
});
