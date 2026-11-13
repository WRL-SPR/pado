// Drives the Pado development build through its WebView's debugging port (127.0.0.1 only).
//   node cdp.mjs eval "<expression>"        the value of an expression in the page (awaited)
//   node cdp.mjs file <script.js>           runs the file as the body of an async function
//   node cdp.mjs shot <out.png>             a picture of the window's page
import { readFileSync, writeFileSync } from "node:fs";

const PORT = 9333;
const [mode, arg] = process.argv.slice(2);

const targets = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
const page = targets.find((t) => t.type === "page" && /localhost:1420|tauri/.test(t.url)) ?? targets.find((t) => t.type === "page");
if (!page) {
  console.error("no page", targets.map((t) => `${t.type} ${t.url}`));
  process.exit(2);
}
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)));
let next = 1;
const waiting = new Map();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && waiting.has(msg.id)) {
    waiting.get(msg.id)(msg);
    waiting.delete(msg.id);
  }
};
const send = (method, params = {}) =>
  new Promise((ok) => {
    const id = next++;
    waiting.set(id, ok);
    ws.send(JSON.stringify({ id, method, params }));
  });

async function evaluate(expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
  if (r.result?.exceptionDetails) {
    const d = r.result.exceptionDetails;
    return { error: d.exception?.description ?? d.text };
  }
  return r.result?.result?.value;
}

if (mode === "eval") console.log(JSON.stringify(await evaluate(arg), null, 2));
else if (mode === "file") console.log(JSON.stringify(await evaluate(`(async () => {\n${readFileSync(arg, "utf8")}\n})()`), null, 2));
else if (mode === "shot") {
  const r = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(arg, Buffer.from(r.result.data, "base64"));
  console.log("saved", arg);
} else console.error("usage: cdp.mjs eval <expr> | file <script.js> | shot <out.png>");
ws.close();
