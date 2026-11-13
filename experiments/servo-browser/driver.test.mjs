import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import test from "node:test";
import { runInNewContext } from "node:vm";
import { localEndpoint, ServoBrowser } from "./driver.mjs";

const KEY = "element-6066-11e4-a52e-4f735466cecf";

async function fixture(t, handler = () => undefined) {
  const requests = [];
  const server = createServer(async (req, res) => {
    let raw = "";
    for await (const part of req) raw += part;
    const body = raw ? JSON.parse(raw) : undefined;
    requests.push({ method: req.method, path: req.url, body });
    const custom = handler(req.url, body);
    let value = custom?.value;
    if (value === undefined) {
      if (req.url === "/session") value = { sessionId: "test-session", capabilities: { browserName: "servo" } };
      else if (req.url.endsWith("/elements")) value = [{ [KEY]: "element-1" }];
      else if (/\/enabled$/.test(req.url)) value = true;
      else if (req.url.endsWith("/execute/sync") && body.args[0]?.[KEY]) value = true;
      else if (req.url.endsWith("/execute/sync")) value = { title: "Fixture", text: "button 검색", truncated: false };
      else value = null;
    }
    res.writeHead(custom?.status ?? 200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ value }));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve) => { server.close(resolve); server.closeAllConnections(); }));
  return { requests, endpoint: `http://127.0.0.1:${server.address().port}` };
}

test("only explicit loopback endpoints are accepted", () => {
  assert.equal(localEndpoint("http://127.0.0.1:8000/"), "http://127.0.0.1:8000");
  for (const url of ["http://example.com", "http://localhost:1", "http://127.0.0.1/path", "http://user@127.0.0.1", "https://127.0.0.1", "http://127.0.0.1/#x"]) assert.throws(() => localEndpoint(url));
});

test("navigation, input and click use WebDriver and check each action", async (t) => {
  const f = await fixture(t);
  const decisions = [];
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint, authorize: async (event) => { decisions.push(event); return true; } });
  await browser.navigate("http://127.0.0.1:3000");
  await browser.locator("#search").fill("민감한 값");
  await browser.locator("button").click();
  assert.equal((await browser.snapshot()).title, "Fixture");
  await browser.close();
  await browser.close();
  assert.deepEqual(decisions.map((d) => d.action), ["navigate", "fill", "click"]);
  assert(!JSON.stringify(decisions).includes("민감한 값"));
  assert.equal(f.requests.filter((r) => r.method === "DELETE").length, 1);
  assert.deepEqual(f.requests.find((r) => r.path.endsWith("/value")).body, { text: "민감한 값" });
});

test("mutations are denied by default before dispatch", async (t) => {
  const f = await fixture(t);
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint });
  await assert.rejects(browser.locator("button").click(), /denied/);
  await assert.rejects(browser.navigate("https://example.com"), /denied/);
  assert(!f.requests.some((r) => r.path.endsWith("/click") || r.path.endsWith("/url")));
  assert.throws(() => browser.navigate("file:///secret"));
  await browser.close();
});

test("a stale lookup can retry, but a dispatched click is never retried", async (t) => {
  let lookups = 0;
  const f = await fixture(t, (path) => {
    if (path.endsWith("/elements") && lookups++ === 0) return { status: 404, value: { error: "stale element reference", message: "changed" } };
    if (path.endsWith("/click")) return { status: 500, value: { error: "unknown error", message: "dispatch outcome unknown" } };
  });
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint, authorize: async () => true });
  await assert.rejects(browser.locator("button").click(), /outcome unknown/);
  assert.equal(lookups, 2);
  assert.equal(f.requests.filter((r) => r.path.endsWith("/click")).length, 1);
  await browser.close();
});

test("ambiguous selectors fail and unsuccessful actions do not block later reads", async (t) => {
  const f = await fixture(t, (path) => path.endsWith("/elements") ? { value: [{ [KEY]: "a" }, { [KEY]: "b" }] } : undefined);
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint, authorize: async () => true });
  await assert.rejects(browser.locator("button").click(), /ambiguous/);
  assert.equal((await browser.snapshot()).title, "Fixture");
  assert(!f.requests.some((r) => r.path.endsWith("/click")));
  await browser.close();
});

test("a missing element times out without dispatch", async (t) => {
  const f = await fixture(t, (path) => path.endsWith("/elements") ? { value: [] } : undefined);
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint, authorize: async () => true, timeoutMs: 100 });
  await assert.rejects(browser.locator("#missing").click(), /ready/);
  assert(!f.requests.some((r) => r.path.endsWith("/click")));
  await browser.close();
});

test("the snapshot script respects its text budget and does not read input values", async (t) => {
  const node = (tag, text = "", attributes = {}) => ({
    tagName: tag, textContent: text, value: "secret-input", closest: () => null,
    getAttribute: (key) => attributes[key] ?? null, getClientRects: () => [{}],
  });
  const nodes = [node("H1", "제목   하나"), node("INPUT", "", { placeholder: "검색" }), node("P", "나머지 본문")];
  const f = await fixture(t, (path, body) => {
    if (!path.endsWith("/execute/sync")) return;
    return { value: runInNewContext(`(function(){${body.script}}).apply(null,args)`, {
      args: body.args, location: { href: "http://127.0.0.1/" },
      document: { title: "Fixture", querySelectorAll: () => nodes },
      getComputedStyle: () => ({ display: "block", visibility: "visible" }),
    }) };
  });
  const browser = await ServoBrowser.connect({ endpoint: f.endpoint });
  const full = await browser.snapshot();
  assert.equal(full.text, "h1 제목 하나\ninput 검색\np 나머지 본문");
  assert(!JSON.stringify(full).includes("secret-input"));
  const short = await browser.snapshot({ limit: 12 });
  assert(short.text.length <= 12 && short.truncated);
  await browser.close();
});
