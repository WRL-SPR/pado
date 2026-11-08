// Smoke test for the language servers Pado launches (same paths as src/lsp/servers.ts).
// For each sample project: start the server, open the file with a deliberate type error,
// and check that it reports the error, resolves "go to definition", and answers hover.
// Usage: node scripts/check-servers.mjs <samples-dir>
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const samples = process.argv[2];
const dir = join(process.env.LOCALAPPDATA, "dev.pado.app", "servers");

const CASES = [
  {
    name: "TypeScript",
    command: "node",
    args: [join(dir, "node_modules/typescript/bin/tsc"), "--lsp", "--stdio"],
    root: "ts", file: "main.ts", languageId: "typescript", call: [2, 21],
  },
  {
    name: "Python",
    command: "node",
    args: [join(dir, "node_modules/basedpyright/langserver.index.js"), "--stdio"],
    root: "py", file: "main.py", languageId: "python", call: [2, 12],
  },
  {
    name: "C#",
    command: join(dir, "csharp-ls/csharp-ls.exe"),
    args: [],
    root: "cs", file: "Program.cs", languageId: "csharp", call: [2, 11], timeout: 120000,
  },
  {
    name: "C/C++",
    command: "C:\\Program Files\\LLVM\\bin\\clangd.exe",
    args: ["--background-index"],
    root: "cpp", file: "main.cpp", languageId: "cpp", call: [10, 15],
  },
];

function client(command, args, cwd) {
  const child = spawn(command, args, { cwd, windowsHide: true });
  let buf = Buffer.alloc(0);
  let nextId = 1;
  const pending = new Map();
  const notifications = [];
  const waiters = [];

  const send = (msg) => {
    const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...msg }), "utf8");
    child.stdin.write(`Content-Length: ${body.length}\r\n\r\n`);
    child.stdin.write(body);
  };

  child.stdout.on("data", (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    for (;;) {
      const sep = buf.indexOf("\r\n\r\n");
      if (sep < 0) return;
      const len = Number(/Content-Length:\s*(\d+)/i.exec(buf.subarray(0, sep).toString())?.[1] ?? 0);
      if (buf.length < sep + 4 + len) return;
      const msg = JSON.parse(buf.subarray(sep + 4, sep + 4 + len).toString("utf8"));
      buf = buf.subarray(sep + 4 + len);
      if (msg.id !== undefined && msg.method) {
        // Server-to-client request: answer minimally so the server keeps going.
        const result = msg.method === "workspace/configuration" ? msg.params.items.map(() => null) : null;
        send({ id: msg.id, result });
      } else if (msg.id !== undefined) {
        pending.get(msg.id)?.(msg);
        pending.delete(msg.id);
      } else {
        notifications.push(msg);
        waiters.forEach((w) => w());
      }
    }
  });

  return {
    child,
    notify: (method, params) => send({ method, params }),
    request: (method, params, timeout = 60000) =>
      new Promise((resolve, reject) => {
        const id = nextId++;
        const t = setTimeout(() => reject(new Error(`${method} 시간 초과`)), timeout);
        pending.set(id, (m) => (clearTimeout(t), m.error ? reject(new Error(m.error.message)) : resolve(m.result)));
        send({ id, method, params });
      }),
    waitFor: (pred, timeout) =>
      new Promise((resolve, reject) => {
        const check = () => {
          const hit = notifications.find(pred);
          if (hit) return resolve(hit), true;
        };
        if (check()) return;
        const t = setTimeout(() => reject(new Error("알림 대기 시간 초과")), timeout);
        waiters.push(() => check() && clearTimeout(t));
      }),
  };
}

async function run(c) {
  const root = join(samples, c.root);
  const filePath = join(root, c.file);
  const uri = pathToFileURL(filePath).href;
  const rootUri = pathToFileURL(root).href;
  const lsp = client(c.command, c.args, root);
  const timeout = c.timeout ?? 60000;
  try {
    const init = await lsp.request("initialize", {
      processId: process.pid,
      rootUri,
      workspaceFolders: [{ uri: rootUri, name: c.root }],
      initializationOptions: c.init,
      capabilities: {
        textDocument: {
          publishDiagnostics: {},
          diagnostic: {},
          hover: { contentFormat: ["markdown", "plaintext"] },
          definition: { linkSupport: true },
        },
        workspace: { configuration: true, workspaceFolders: true },
      },
    }, timeout);
    lsp.notify("initialized", {});
    lsp.notify("textDocument/didOpen", {
      textDocument: { uri, languageId: c.languageId, version: 1, text: readFileSync(filePath, "utf8") },
    });

    const sameUri = (u) => decodeURIComponent(u).toLowerCase() === decodeURIComponent(uri).toLowerCase();
    let diagnostics;
    try {
      const n = await lsp.waitFor(
        (m) => m.method === "textDocument/publishDiagnostics" && sameUri(m.params.uri) && m.params.diagnostics.length,
        init.capabilities.diagnosticProvider ? 15000 : timeout,
      );
      diagnostics = n.params.diagnostics;
    } catch {
      // Pull-model servers only answer when asked.
      const r = await lsp.request("textDocument/diagnostic", { textDocument: { uri } }, timeout);
      diagnostics = r.items ?? [];
    }

    const [line, character] = c.call;
    const position = { line, character };
    const def = await lsp.request("textDocument/definition", { textDocument: { uri }, position }, timeout);
    const target = [def].flat()[0];
    const defUri = target?.targetUri ?? target?.uri;
    const hover = await lsp.request("textDocument/hover", { textDocument: { uri }, position }, timeout);
    const hoverText = [hover?.contents].flat().map((h) => h?.value ?? h).join(" ").replace(/\s+/g, " ");

    console.log(`\n[${c.name}] ✅ 서버 시작`);
    console.log(`  오류 ${diagnostics.length}개: ${diagnostics.map((d) => d.message.split("\n")[0]).join(" | ")}`);
    console.log(`  정의 이동: ${defUri ? decodeURIComponent(defUri.split("/").pop()) + `:${(target.targetRange ?? target.range).start.line + 1}` : "❌ 없음"}`);
    console.log(`  호버: ${hoverText ? hoverText.slice(0, 120) : "❌ 없음"}`);
  } catch (e) {
    console.log(`\n[${c.name}] ❌ ${e.message}`);
  } finally {
    lsp.child.kill();
  }
}

for (const c of CASES) await run(c);
process.exit(0);
