// Pado's flow runner (docs/code-mode-plan.md). Written next to a pinned playwright-core and started
// by Pado: `node runner.mjs <cdp url> <flow.js> <space> <page url>`, the flow's input as JSON on
// stdin. It attaches to the task's Pado browser and runs the flow with no AI, but every action that
// changes something is first put to Pado's verification gate (same rules and policy as the agent's
// browser), which may stop and ask the user. One JSON line per step on stdout, then a "done" line.
import { createRequire } from "node:module";
import net from "node:net";
import vm from "node:vm";
import fs from "node:fs";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const [cdp, flowPath, space, pageUrl] = process.argv.slice(2);
const { PADO_GATE_PORT: gatePort, PADO_GATE_TOKEN: token } = process.env;
const out = (m) => process.stdout.write(JSON.stringify(m) + "\n");
const MAX_STEPS = 200;
const LIMIT_MS = 120_000; // of running time; waiting for the user's answer doesn't count

class Refused extends Error {}

const began = Date.now();
let waited = 0; // ms spent waiting for answers
let asking = 0; // when the open question was put, or 0

/** Asks Pado's gate about one step; anything wrong on the way counts as "no". */
async function ask(step) {
  asking = Date.now();
  try {
    return await askGate(step);
  } finally {
    waited += Date.now() - asking;
    asking = 0;
  }
}

function askGate(step) {
  return new Promise((resolve) => {
    const s = net.connect(Number(gatePort), "127.0.0.1", () =>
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
}

let page;
let count = 0;
let current = 0;
const label = (t) => (t?.role && t?.name ? `${t.role} "${t.name}"` : t?.name ? `"${t.name}"` : t?.element || "");

/** Runs one action after the gate allows it, reporting it either way. */
async function gated(tool, target, extra, run) {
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
}

// Locator methods that act, and the gate tool each counts as.
const ACT = {
  click: "browser_click", dblclick: "browser_click", check: "browser_click", uncheck: "browser_click", tap: "browser_click",
  fill: "browser_type", type: "browser_type", pressSequentially: "browser_type", clear: "browser_type",
  press: "browser_press_key", selectOption: "browser_select_option", setInputFiles: "browser_file_upload",
  hover: "browser_hover", dragTo: "browser_drag", evaluate: "browser_evaluate", evaluateAll: "browser_evaluate",
};
// Methods that narrow a locator to another one.
const CHAIN = new Set(["first", "last", "nth", "filter", "locator", "getByRole", "getByText", "getByLabel", "getByPlaceholder", "getByTestId", "getByTitle", "getByAltText", "and", "or"]);

/** What a locator call says about its element: role and name when it is a getByRole. */
function targetOf(method, args, base) {
  const [a, b] = args;
  if (method === "getByRole") return { role: String(a), name: b?.name != null ? String(b.name) : "" };
  if (method === "getByLabel" || method === "getByPlaceholder") return { role: "textbox", name: String(a) };
  if (method === "getByText" || method === "getByTitle" || method === "getByAltText") return { name: String(a) };
  if (method === "locator" || method === "getByTestId") return { element: String(a) };
  return base;
}

function wrapLocator(loc, target) {
  return new Proxy(loc, {
    get(o, k) {
      const v = o[k];
      if (typeof k === "string" && ACT[k]) {
        return (...a) => {
          const extra = k === "press" ? { key: String(a[0]) } : k === "selectOption" ? { values: [].concat(a[0]) } : {};
          return gated(ACT[k], target, extra, () => v.apply(o, a));
        };
      }
      if (typeof k === "string" && CHAIN.has(k)) return (...a) => wrapLocator(v.apply(o, a), targetOf(k, a, target));
      return typeof v === "function" ? v.bind(o) : v;
    },
  });
}

function wrapKeyboard(kb) {
  return new Proxy(kb, {
    get(o, k) {
      const v = o[k];
      if (k === "press") return (key, opt) => gated("browser_press_key", {}, { key: String(key) }, () => v.call(o, key, opt));
      if (k === "type" || k === "insertText") return (...a) => gated("browser_type", {}, {}, () => v.apply(o, a));
      return typeof v === "function" ? v.bind(o) : v;
    },
  });
}

function wrapPage(p) {
  return new Proxy(p, {
    get(o, k) {
      const v = o[k];
      if (k === "goto") return (url, opt) => gated("browser_navigate", {}, { to: String(url) }, () => v.call(o, url, opt));
      if (k === "evaluate" || k === "evaluateHandle" || k === "addScriptTag" || k === "exposeFunction")
        return (...a) => gated("browser_evaluate", {}, {}, () => v.apply(o, a));
      if (k === "keyboard") return wrapKeyboard(v);
      if (k === "mouse") return new Proxy(v, { get: (m, mk) => (typeof m[mk] === "function" ? (...a) => gated("browser_click", { element: `마우스 ${String(mk)}` }, {}, () => m[mk](...a)) : m[mk]) });
      if (typeof k === "string" && CHAIN.has(k)) return (...a) => wrapLocator(v.apply(o, a), targetOf(k, a, {}));
      // Raw element handles and frames would get around the gate.
      if (k === "$" || k === "$$" || k === "$eval" || k === "$$eval" || k === "frames" || k === "mainFrame" || k === "context")
        return () => {
          throw new Error(`흐름에서는 page.${String(k)}를 쓸 수 없어요. getByRole·locator를 써 주세요.`);
        };
      return typeof v === "function" ? v.bind(o) : v;
    },
  });
}

/** The flow's `export default async function run(page, input)`, compiled in a context of its own. */
function loadFlow(path) {
  const text = fs.readFileSync(path, "utf8");
  const code = text.replace(/export\s+default\s+async\s+function\s*\w*\s*\(/, "async function __padoRun(");
  if (code === text) throw new Error("flow.js에 export default async function run(page, input)이 없어요.");
  const context = vm.createContext({
    console: { log: (...a) => out({ type: "log", text: a.map(String).join(" ") }), error: (...a) => out({ type: "log", text: a.map(String).join(" ") }) },
    setTimeout,
    URL,
  });
  return new vm.Script(`${code}\n__padoRun;`, { filename: "flow.js" }).runInContext(context);
}

async function readStdin() {
  let s = "";
  for await (const chunk of process.stdin) s += chunk;
  return s;
}

let browser;
const timer = setInterval(() => {
  const now = Date.now();
  if (now - began - waited - (asking ? now - asking : 0) <= LIMIT_MS) return;
  out({ type: "done", ok: false, refused: false, steps: count, failedStep: current, error: "실행 시간이 2분을 넘어서 멈췄어요.", snapshot: "" });
  process.exit(0);
}, 1000);
try {
  const input = JSON.parse((await readStdin()) || "{}");
  const run = loadFlow(flowPath);
  browser = await chromium.connectOverCDP(cdp);
  const pages = browser.contexts().flatMap((c) => c.pages());
  // The tab in front in Pado (by its address), else the last one.
  page = pages.find((p) => pageUrl && p.url() === pageUrl) ?? pages[pages.length - 1];
  if (!page) throw new Error("작업 브라우저에 열린 탭이 없어요.");
  const result = await run(wrapPage(page), Object.freeze({ ...input }));
  out({ type: "done", ok: true, steps: count, result: result === undefined ? null : String(result).slice(0, 2000) });
} catch (e) {
  const snapshot = page ? await page.locator("body").ariaSnapshot({ timeout: 3000 }).catch(() => "") : "";
  out({
    type: "done",
    ok: false,
    refused: e instanceof Refused,
    steps: count,
    failedStep: current,
    error: String(e?.message ?? e).split("\n").slice(0, 3).join("\n"),
    snapshot: snapshot.slice(0, 2000),
  });
} finally {
  clearInterval(timer);
  await browser?.close().catch(() => {});
}
