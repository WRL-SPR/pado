// Pado's flow runner (docs/code-mode-plan.md). Written next to a pinned playwright-core and started
// by Pado under Node's permission model: `node --permission ... runner.mjs <flow.js> <space>
// <page url>`, with the task browser's address (its token in it) in PADO_CDP_ENDPOINT; stdin carries
// the gate token on the first line, then the flow's input as JSON.
// It attaches to the task's Pado browser and runs the flow with no AI. One JSON line per step on
// stdout, then a "done" line.
//
// The flow never touches Playwright. It runs in a vm context of its own and gets a small `page`
// built inside that context; each call crosses to this side as a JSON string through one bridge
// function the flow cannot reach, and only plain values come back. So no host object (and no host
// Function constructor) is ever in the flow's hands. Every action that changes something is put to
// Pado's verification gate first, named by the element's real role and accessible name as the page
// reports them, not by the selector the flow wrote.
import { createRequire } from "node:module";
import net from "node:net";
import vm from "node:vm";
import fs from "node:fs";
import { pathToFileURL } from "node:url";

const MAX_STEPS = 200;
const LIMIT_MS = 120_000; // of running time; waiting for the user's answer doesn't count

export class Refused extends Error {}

// Locator-building methods the flow may use (the first eight also on `page`), and the locator
// methods with the gate tool each counts as (null: only reads the page, no gate).
export const BUILD = ["getByRole", "getByText", "getByLabel", "getByPlaceholder", "getByTestId", "getByTitle", "getByAltText", "locator", "first", "last", "nth", "filter"];
export const ACTIONS = {
  click: "browser_click", dblclick: "browser_click", check: "browser_click", uncheck: "browser_click", setChecked: "browser_click",
  fill: "browser_type", pressSequentially: "browser_type", clear: "browser_type",
  press: "browser_press_key", selectOption: "browser_select_option", hover: "browser_hover", dragTo: "browser_drag",
  textContent: null, innerText: null, inputValue: null, getAttribute: null, isVisible: null, isChecked: null, isEnabled: null, count: null, waitFor: null,
};

/** Runs first inside the flow's context: builds `page`, `console` and `setTimeout` on top of the
 *  bridge, then removes the bridge from the global object. */
const PRELUDE = `(() => {
  "use strict";
  const bridge = globalThis.__padoBridge;
  delete globalThis.__padoBridge;
  const BUILD = ${JSON.stringify(BUILD)};
  const ACTIONS = ${JSON.stringify(Object.keys(ACTIONS))};
  const call = (op, args) => new Promise((resolve, reject) => {
    bridge(JSON.stringify({ op, args }), (s) => resolve(JSON.parse(s)), (m) => reject(new Error(m)));
  });
  const plain = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
  let url = "";
  const track = async (op, args) => { const r = await call(op, args); url = r.url; return r.value; };
  const CHAINS = new WeakMap();
  function locator(chain) {
    const l = Object.create(null);
    for (const m of BUILD) l[m] = (...a) => locator([...chain, [m, plain(a)]]);
    for (const m of ACTIONS) {
      l[m] = (...a) => m === "dragTo"
        ? track("act", { chain, method: m, args: [], to: CHAINS.get(a[0]) ?? null })
        : track("act", { chain, method: m, args: plain(a.filter((x) => typeof x !== "function")) });
    }
    Object.freeze(l);
    CHAINS.set(l, chain);
    return l;
  }
  const page = Object.create(null);
  for (const m of BUILD.slice(0, 8)) page[m] = (...a) => locator([[m, plain(a)]]);
  page.goto = (to) => track("goto", { to: String(to) });
  page.url = () => url;
  page.title = () => track("title", {});
  page.waitForTimeout = (ms) => track("wait", { ms: Number(ms) || 0 });
  page.waitForLoadState = (state) => track("loadState", { state: state == null ? "load" : String(state) });
  page.waitForURL = (u) => track("waitForURL", { url: String(u) });
  page.evaluate = (fn, arg) => track("evaluate", { fn: typeof fn === "function" ? fn.toString() : String(fn), arg: plain(arg) });
  page.once = (event, handler) => {
    if (event !== "dialog") throw new Error('흐름에서는 page.once("dialog", ...)만 쓸 수 있어요.');
    let accept = false;
    handler(Object.freeze({ accept: () => { accept = true; }, dismiss: () => { accept = false; } }));
    return track("dialog", { accept });
  };
  const keyboard = Object.create(null);
  keyboard.press = (key) => track("key", { kind: "press", text: String(key) });
  keyboard.type = (text) => track("key", { kind: "type", text: String(text) });
  keyboard.insertText = keyboard.type;
  page.keyboard = Object.freeze(keyboard);
  const say = (...a) => { call("log", { text: a.map(String).join(" ") }).catch(() => {}); };
  globalThis.console = Object.freeze({ log: say, error: say, warn: say, info: say });
  globalThis.setTimeout = (fn, ms) => { call("wait", { ms: Number(ms) || 0 }).then(() => fn(), () => {}); };
  Object.freeze(page);
  // Starts the flow; the outcome goes back as a message, so this side never awaits (and so never
  // hands its own resolvers to) a promise the flow could have tampered with.
  Object.defineProperty(globalThis, "__padoStart", {
    value: (input) => {
      let p;
      try {
        p = Promise.resolve(globalThis.__padoRun(page, Object.freeze(input)));
      } catch (e) {
        p = Promise.reject(e);
      }
      p.then(
        (v) => call("finish", { value: v == null ? null : String(v) }),
        (e) => call("fail", { message: String((e && e.message) || e) }),
      ).catch(() => {});
    },
  });
})();`;

/** Compiles the flow's `export default async function run(page, input)` in a fresh context; returns
 *  `start(input)`, which runs it and settles with what it returned (as a string or null).
 *  `host(op, args)` does the work on this side; what it returns is sent back as JSON. */
export function sandbox(flowText, work) {
  let settle;
  const done = new Promise((resolve, reject) => (settle = { resolve, reject }));
  const host = (op, args) => {
    if (op === "finish") return void settle.resolve(args?.value == null ? null : String(args.value));
    if (op === "fail") {
      const message = String(args?.message ?? "");
      const e = message.startsWith("[refused] ") ? new Refused(message.slice(10)) : new Error(message);
      return void settle.reject(e);
    }
    return work(op, args);
  };
  const code = flowText.replace(/export\s+default\s+async\s+function\s*[\w$]*\s*\(/, "async function __padoRun(");
  if (code === flowText) throw new Error("flow.js에 export default async function run(page, input)이 없어요.");
  // No eval or new Function inside, on top of there being nothing of ours to call them on.
  const context = vm.createContext(Object.create(null), { codeGeneration: { strings: false, wasm: false } });
  // The one host function the context ever sees, and only while the prelude runs.
  context.__padoBridge = (request, resolve, reject) => {
    let op, args;
    try {
      ({ op, args } = JSON.parse(String(request)));
    } catch {
      return void reject("잘못된 요청이에요");
    }
    Promise.resolve()
      .then(() => host(String(op), args))
      .then(
        (v) => resolve(JSON.stringify(v ?? null)),
        (e) => reject(`${e instanceof Refused ? "[refused] " : ""}${String(e?.message ?? e).split("\n")[0]}`),
      );
  };
  new vm.Script(PRELUDE, { filename: "pado-prelude.js" }).runInContext(context);
  new vm.Script(code, { filename: "flow.js" }).runInContext(context, { timeout: 2000 });
  return (input) => {
    const literal = JSON.stringify(JSON.stringify(input ?? {}));
    new vm.Script(`__padoStart(JSON.parse(${literal}))`, { filename: "pado-start.js" }).runInContext(context, { timeout: 2000 });
    return done;
  };
}

/** What the page says an element is: its role and accessible name from the accessibility tree,
 *  or its text when it has no name. Refuses unless exactly one element matches. */
export async function describe(loc) {
  await loc.first().waitFor({ state: "attached", timeout: 10_000 });
  const n = await loc.count();
  if (n !== 1) throw new Refused(n === 0 ? "그런 요소가 없어요" : `요소가 ${n}개예요. 하나만 고르도록 좁혀 주세요.`);
  const snap = await loc.ariaSnapshot({ timeout: 5000 }).catch(() => "");
  const m = /^- ([\w-]+)(?: "((?:[^"\\]|\\.)*)")?/.exec(snap.split("\n")[0] ?? "");
  let name = m?.[2]?.replace(/\\(.)/g, "$1") ?? "";
  if (!name) name = ((await loc.innerText({ timeout: 2000 }).catch(() => "")) || "").trim().slice(0, 80);
  return { role: m?.[1] ?? "", name };
}

/** The work behind each bridge request, on `page` (Playwright). `gated(tool, target, extra, run)`
 *  asks the gate and then runs. */
export function makeHost(getPage, gated, out) {
  /** A Playwright locator from the plain chain the flow built. */
  const build = (chain) => {
    if (!Array.isArray(chain) || !chain.length) throw new Error("위치 지정이 비어 있어요");
    let l = getPage();
    for (const [m, a] of chain) {
      if (!BUILD.includes(m) || (l === getPage() && BUILD.indexOf(m) >= 8)) throw new Error(`쓸 수 없는 위치 지정이에요: ${m}`);
      const args = (Array.isArray(a) ? a : []).filter((x) => typeof x === "string" || typeof x === "number" || (x && typeof x === "object"));
      if (m === "filter") l = l.filter({ hasText: str(args[0]?.hasText), hasNotText: str(args[0]?.hasNotText) });
      else if (m === "nth") l = l.nth(Number(args[0]) || 0);
      else if (m === "first" || m === "last") l = l[m]();
      else if (m === "getByRole") l = l.getByRole(String(args[0]), clean(args[1], ["name", "exact", "checked", "pressed", "selected", "expanded", "level", "disabled", "includeHidden"]));
      else l = l[m](String(args[0]), clean(args[1], ["exact"]));
    }
    return l;
  };
  const str = (v) => (typeof v === "string" ? v : undefined);
  const clean = (o, keys) => {
    if (!o || typeof o !== "object") return undefined;
    const r = {};
    for (const k of keys) if (typeof o[k] === "string" || typeof o[k] === "number" || typeof o[k] === "boolean") r[k] = o[k];
    return r;
  };
  const plainArgs = (method, args) => {
    const a = Array.isArray(args) ? args : [];
    if (method === "selectOption") return [[].concat(a[0] ?? []).map(String)];
    if (method === "waitFor") return [{ state: ["attached", "detached", "visible", "hidden"].includes(a[0]?.state) ? a[0].state : "visible" }];
    if (method === "setChecked") return [!!a[0]];
    if (method === "getAttribute" || method === "fill" || method === "press" || method === "pressSequentially") return [String(a[0] ?? "")];
    return [];
  };

  return async (op, a) => {
    const page = getPage();
    const value = await (async () => {
      switch (op) {
        case "log":
          out({ type: "log", text: String(a?.text).slice(0, 2000) });
          return null;
        case "wait":
          await new Promise((r) => setTimeout(r, Math.min(Math.max(0, Number(a?.ms) || 0), 30_000)));
          return null;
        case "title":
          return await page.title();
        case "loadState":
          await page.waitForLoadState(["load", "domcontentloaded", "networkidle"].includes(a?.state) ? a.state : "load");
          return null;
        case "waitForURL":
          await page.waitForURL(String(a?.url));
          return null;
        case "goto":
          await gated("browser_navigate", {}, { to: String(a?.to) }, () => page.goto(String(a?.to)));
          return null;
        case "key":
          if (a?.kind === "press") await gated("browser_press_key", {}, { key: String(a.text) }, () => page.keyboard.press(String(a.text)));
          else await gated("browser_type", {}, {}, () => page.keyboard.type(String(a?.text)));
          return null;
        case "evaluate":
          return await gated("browser_evaluate", {}, {}, async () => JSON.parse(JSON.stringify((await page.evaluate(`(${String(a?.fn)})(${JSON.stringify(a?.arg ?? null)})`)) ?? null)));
        case "dialog":
          return await gated("browser_handle_dialog", {}, { accept: !!a?.accept }, () => {
            page.once("dialog", (d) => void (a.accept ? d.accept() : d.dismiss()).catch(() => {}));
            return null;
          });
        case "act": {
          if (!Object.hasOwn(ACTIONS, a?.method)) throw new Error(`쓸 수 없는 동작이에요: ${a?.method}`);
          const loc = build(a.chain);
          const tool = ACTIONS[a.method];
          const args = plainArgs(a.method, a.args);
          if (!tool) {
            const v = await loc[a.method](...args);
            return v === undefined ? null : JSON.parse(JSON.stringify(v));
          }
          const target = await describe(loc);
          if (a.method === "dragTo") {
            const dest = build(a.to);
            const to = await describe(dest);
            await gated(tool, target, { from: target, to }, () => loc.dragTo(dest));
            return null;
          }
          const extra = a.method === "press" ? { key: args[0] } : a.method === "selectOption" ? { values: args[0] } : {};
          await gated(tool, target, extra, () => loc[a.method](...args));
          return null;
        }
        default:
          throw new Error(`알 수 없는 요청이에요: ${op}`);
      }
    })();
    return { url: page.url(), value };
  };
}

async function main() {
  const require = createRequire(import.meta.url);
  const { chromium } = require("playwright-core");
  const [flowPath, space, pageUrl] = process.argv.slice(2);
  const cdp = process.env.PADO_CDP_ENDPOINT ?? "";
  const out = (m) => process.stdout.write(JSON.stringify(m) + "\n");
  let stdin = "";
  for await (const chunk of process.stdin) stdin += chunk;
  const nl = stdin.indexOf("\n");
  const token = nl < 0 ? stdin.trim() : stdin.slice(0, nl).trim();
  const input = JSON.parse((nl < 0 ? "" : stdin.slice(nl + 1)) || "{}");
  const gatePort = Number(process.env.PADO_GATE_PORT);

  let page;
  let count = 0;
  let current = 0;
  const began = Date.now();
  let waited = 0; // ms spent waiting for answers
  let asking = 0; // when the open question was put, or 0

  const askGate = (step) =>
    new Promise((resolve) => {
      const s = net.connect(gatePort, "127.0.0.1", () =>
        s.write(JSON.stringify({ token, space, subject: "", place: "", host: "", findings: [], classify: true, step }) + "\n"),
      );
      let buf = "";
      s.on("data", (d) => {
        buf += d;
        if (!buf.includes("\n")) return;
        try {
          resolve(JSON.parse(buf).allow === true);
        } catch {
          resolve(false);
        }
        s.end();
      });
      s.on("error", () => resolve(false));
    });
  const ask = async (step) => {
    asking = Date.now();
    try {
      return await askGate(step);
    } finally {
      waited += Date.now() - asking;
      asking = 0;
    }
  };

  const label = (t) => (t?.role && t?.name ? `${t.role} "${t.name}"` : t?.name ? `"${t.name}"` : "");
  /** Runs one action after the gate allows it, reporting it either way. */
  const gated = async (tool, target, extra, run) => {
    if (++count > MAX_STEPS) throw new Error(`단계가 너무 많아요 (${MAX_STEPS}개까지)`);
    current = count;
    const what = tool === "browser_navigate" ? `${extra.to} 열기` : `${tool.replace("browser_", "")} ${label(target)}`.trim();
    if (!(await ask({ tool, url: page.url(), target, ...extra }))) {
      out({ type: "step", n: count, what, status: "refused" });
      throw new Refused(`사용자가 허락하지 않았어요: ${what}`);
    }
    const started = Date.now();
    try {
      const r = await run();
      out({ type: "step", n: count, what, status: "ok", ms: Date.now() - started });
      return r;
    } catch (e) {
      out({ type: "step", n: count, what, status: "failed", error: String(e?.message ?? e).split("\n")[0] });
      throw e;
    }
  };

  const timer = setInterval(() => {
    const now = Date.now();
    if (now - began - waited - (asking ? now - asking : 0) <= LIMIT_MS) return;
    out({ type: "done", ok: false, refused: false, steps: count, failedStep: current, error: "실행 시간이 2분을 넘어서 멈췄어요.", snapshot: "" });
    process.exit(0);
  }, 1000);
  let browser;
  try {
    const start = sandbox(fs.readFileSync(flowPath, "utf8"), makeHost(() => page, gated, out));
    browser = await chromium.connectOverCDP(cdp);
    const pages = browser.contexts().flatMap((c) => c.pages());
    // The tab in front in Pado (by its address), else the last one.
    page = pages.find((p) => pageUrl && p.url() === pageUrl) ?? pages[pages.length - 1];
    if (!page) throw new Error("작업 브라우저에 열린 탭이 없어요.");
    const result = await start(input);
    out({ type: "done", ok: true, steps: count, result: result == null ? null : String(result).slice(0, 2000) });
  } catch (e) {
    const snapshot = page ? await page.locator("body").ariaSnapshot({ timeout: 3000 }).catch(() => "") : "";
    const message = String(e?.message ?? e);
    out({
      type: "done",
      ok: false,
      refused: e instanceof Refused,
      steps: count,
      failedStep: current,
      error: message.split("\n").slice(0, 3).join("\n"),
      snapshot: snapshot.slice(0, 2000),
    });
  } finally {
    clearInterval(timer);
    await browser?.close().catch(() => {});
  }
}

// Exits even if a connection or timer is still open; the "done" line is the whole answer.
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main().finally(() => process.exit(0));
