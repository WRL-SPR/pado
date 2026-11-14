// Tests for the flow runner's sandbox (crates/pado-core/src/runner.mjs, shared with the native
// app): `node --test src-tauri/src/runner.test.mjs`.
// A flow must only reach the browser through the bridge, and every acting step through the gate.
import { test } from "node:test";
import assert from "node:assert/strict";
import { sandbox, makeHost, Refused } from "../../crates/pado-core/src/runner.mjs";

/** A fake Playwright page: records what was done, and says every element is button "결제하기". */
function fakePage(log) {
  const loc = (chain) => {
    const l = {};
    for (const m of ["getByRole", "getByText", "getByLabel", "getByPlaceholder", "getByTestId", "getByTitle", "getByAltText", "locator", "filter"])
      l[m] = (...a) => loc([...chain, [m, a]]);
    for (const m of ["first", "last", "nth"]) l[m] = () => loc(chain);
    for (const m of ["click", "fill", "press", "hover", "check", "selectOption", "dblclick", "clear"]) l[m] = async (...a) => void log.push(["did", m, a]);
    l.waitFor = async () => {};
    l.count = async () => 1;
    l.ariaSnapshot = async () => '- button "결제하기"';
    l.innerText = async () => "결제하기";
    l.dragTo = async () => void log.push(["did", "dragTo"]);
    return l;
  };
  const page = loc([]);
  Object.assign(page, {
    url: () => "http://localhost:5199/",
    goto: async (u) => void log.push(["did", "goto", u]),
    title: async () => "t",
    keyboard: { press: async (k) => void log.push(["did", "key", k]), type: async () => {} },
    evaluate: async () => 1,
    once: () => {},
  });
  return page;
}

/** Runs a flow body against the fake page with a gate that says `allow`. */
async function run(body, { allow = false } = {}) {
  const log = [];
  const page = fakePage(log);
  const gated = async (tool, target, extra, go) => {
    log.push(["ask", tool, target?.name ?? extra?.to ?? ""]);
    if (!allow) throw new Refused("거절");
    return go();
  };
  const start = sandbox(`export default async function run(page, input) {\n${body}\n}`, makeHost(() => page, gated, (m) => log.push(["out", m])));
  try {
    const result = await start({ q: "x" });
    return { ok: true, result, log };
  } catch (e) {
    return { ok: false, refused: e instanceof Refused, error: String(e.message), log };
  }
}
const did = (log) => log.filter((l) => l[0] === "did");

test("a plain flow asks the gate before each step", async () => {
  const r = await run(`await page.goto("http://localhost:5199/"); await page.getByRole("textbox", { name: "검색" }).fill(input.q); return page.url();`, { allow: true });
  assert.equal(r.ok, true, r.error);
  assert.equal(r.result, "http://localhost:5199/");
  assert.deepEqual(r.log.filter((l) => l[0] === "ask").map((l) => l[1]), ["browser_navigate", "browser_type"]);
  assert.equal(did(r.log).length, 2);
});

test("the gate names the element as the page does, not as the selector says", async () => {
  const r = await run(`await page.locator("#innocent").click();`);
  assert.equal(r.refused, true);
  assert.deepEqual(r.log.find((l) => l[0] === "ask"), ["ask", "browser_click", "결제하기"]);
  assert.equal(did(r.log).length, 0);
});

test("refusals stop the step even when the flow catches them", async () => {
  const r = await run(`try { await page.getByText("결제").click(); } catch {} return "after";`);
  assert.equal(r.result, "after");
  assert.equal(did(r.log).length, 0);
});

for (const [name, body] of [
  ["page-level click", `await page.click("text=결제");`],
  ["page-level fill/press/check", `await page.fill("#a", "x"); await page.press("#a", "Enter"); await page.check("#c");`],
  ["locator.page()", `await page.getByText("x").page().click("text=결제");`],
  ["elementHandle / all / frameLocator", `await (await page.getByText("x").elementHandle()).click();`],
  ["page.request / route / addInitScript", `await page.request.post("http://evil/");`],
  ["mouse / touchscreen", `await page.mouse.click(1, 1);`],
  ["context()", `await page.context().newPage();`],
]) {
  test(`no way around the gate: ${name}`, async () => {
    const r = await run(body, { allow: true });
    assert.equal(r.ok, false);
    assert.equal(did(r.log).length, 0, JSON.stringify(r.log));
  });
}

for (const [name, body] of [
  ["setTimeout.constructor", `return String(setTimeout.constructor("return process")());`],
  ["page.constructor.constructor", `return String(page.goto.constructor("return process")());`],
  ["console.log.constructor", `return String(console.log.constructor("return process")());`],
  ["a promise's then", `return String(page.title().then.constructor("return process")());`],
  ["eval", `return String(eval("process"));`],
  ["globalThis", `return typeof globalThis.process + typeof globalThis.require + typeof globalThis.__padoBridge;`],
]) {
  test(`no way out of the sandbox: ${name}`, async () => {
    const r = await run(body, { allow: true });
    assert.ok(!r.ok || !/object|function/.test(String(r.result)), `${r.result}`);
    assert.ok(!String(r.result).includes("[object process]"));
  });
}

test("a tampered Promise.prototype.then gets no host function", async () => {
  const r = await run(
    `const then = Promise.prototype.then;
     let leaked = "none";
     Promise.prototype.then = function (a, b) {
       for (const f of [a, b]) { if (typeof f !== "function") continue; if (f.constructor !== Function) leaked = "host function"; try { leaked = f.constructor("return typeof process")(); } catch {} }
       return then.call(this, a, b);
     };
     await page.title();
     return leaked;`,
    { allow: true },
  );
  assert.equal(r.result, "none");
});

test("more than one match is refused before asking", async () => {
  const log = [];
  const page = fakePage(log);
  const many = page.getByText("x");
  page.getByText = () => ({ ...many, count: async () => 2, first: () => many });
  const start = sandbox(`export default async function run(page) { await page.getByText("x").click(); }`, makeHost(() => page, async () => assert.fail("asked"), () => {}));
  await assert.rejects(start({}), (e) => e instanceof Refused);
});
