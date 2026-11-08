// A scripted ACP agent for testing Pado without an AI: it does exactly what the message says, one
// command per line, and reports each result. Add it under 에이전트 연결 → ACP 에이전트 추가 with
// `node <path to this file>`.
//
//   read <path>            ask Pado to read a file (fs/read_text_file)
//   fswrite <path> <text>  ask Pado to write a file (fs/write_text_file)
//   edit <file> <text>     write a file itself, relative to the task folder (as real agents do)
//   append <file> <text>   add a line to a file itself
//   mcp                    list the MCP servers Pado handed over in session/new
//   browse <url>           start the "browser" MCP server (as real agents do), open the page, report its title
import { spawn } from "node:child_process";
import { appendFileSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { createInterface } from "node:readline";

let nextId = 1000;
let cwd = process.cwd();
let mode = "default";
let mcpServers = [];
const waiting = new Map();

/** A started MCP server (stdio, one JSON message per line), kept running like an agent would. */
let browser = null;

function startMcp(server) {
  const child = spawn(server.command, server.args, {
    cwd,
    env: { ...process.env, ...Object.fromEntries((server.env ?? []).map((e) => [e.name, e.value])) },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const pending = new Map();
  let seq = 0;
  createInterface({ input: child.stdout }).on("line", (line) => {
    try {
      const msg = JSON.parse(line);
      pending.get(msg.id)?.(msg);
      pending.delete(msg.id);
    } catch {
      // Not a message.
    }
  });
  const call = (method, params) =>
    new Promise((resolve) => {
      const id = ++seq;
      pending.set(id, resolve);
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    });
  const notify = (method) => child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method }) + "\n");
  return { child, call, notify };
}

async function browse(url) {
  const server = mcpServers.find((s) => s.name === "browser");
  if (!server) return "browser MCP 서버를 받지 못했어요";
  if (!browser) {
    browser = startMcp(server);
    const init = await browser.call("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "pado-test-agent", version: "1" } });
    if (init.error) return `MCP 시작 실패: ${init.error.message}`;
    browser.notify("notifications/initialized");
  }
  const res = await browser.call("tools/call", { name: "browser_navigate", arguments: { url } });
  if (res.error) return `열지 못했어요: ${res.error.message}`;
  const text = (res.result?.content ?? []).filter((c) => c.type === "text").map((c) => c.text).join("\n");
  const title = text.match(/Page Title: (.*)/)?.[1] ?? "(제목 없음)";
  return `browse ${url}: ${title} (pid ${browser.child.pid})`;
}

const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\n");
const request = (method, params) =>
  new Promise((resolve) => {
    const id = nextId++;
    waiting.set(id, resolve);
    send({ id, method, params });
  });
const say = (sessionId, text) =>
  send({ method: "session/update", params: { sessionId, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: text + "\n" } } } });

async function run(sessionId, line) {
  const [cmd, path, ...rest] = line.trim().split(/\s+/);
  const text = rest.join(" ");
  const abs = (p) => (isAbsolute(p) ? p : join(cwd, p));
  if (cmd === "read" || cmd === "fswrite") {
    const res = await request(cmd === "read" ? "fs/read_text_file" : "fs/write_text_file", { sessionId, path: abs(path), content: text });
    return `${cmd} ${path}: ${res.error ? `거부됨 (${res.error.message})` : "성공"}`;
  }
  if (cmd === "edit" || cmd === "append") {
    (cmd === "edit" ? writeFileSync : appendFileSync)(abs(path), cmd === "edit" ? text + "\n" : text + "\n");
    return `${cmd} ${path}: 직접 썼어요`;
  }
  if (cmd === "mcp") return mcpServers.map((s) => `${s.name}: ${[s.command, ...s.args].join(" ")}`).join("\n") || "MCP 서버 없음";
  if (cmd === "browse") return browse(path);
  return `모르는 명령: ${line}`;
}

createInterface({ input: process.stdin }).on("line", async (raw) => {
  let msg;
  try {
    msg = JSON.parse(raw);
  } catch {
    return;
  }
  if (msg.id !== undefined && !msg.method) {
    waiting.get(msg.id)?.(msg);
    waiting.delete(msg.id);
    return;
  }
  const { id, method, params = {} } = msg;
  if (method === "initialize") return send({ id, result: { protocolVersion: 1, agentCapabilities: { loadSession: false } } });
  if (method === "session/new") {
    cwd = params.cwd ?? cwd;
    mcpServers = params.mcpServers ?? [];
    return send({
      id,
      result: {
        sessionId: "test-1",
        modes: { currentModeId: mode, availableModes: [{ id: "default", name: "기본" }, { id: "plan", name: "계획" }] },
      },
    });
  }
  if (method === "session/set_mode") {
    mode = params.modeId;
    return send({ id, result: {} });
  }
  if (method === "session/prompt") {
    const text = (params.prompt ?? []).filter((p) => p.type === "text").map((p) => p.text).join("\n");
    say(params.sessionId, `작업 폴더: ${cwd} · 모드: ${mode}`);
    for (const line of text.split(/\r?\n/).filter((l) => l.trim())) say(params.sessionId, await run(params.sessionId, line));
    return send({ id, result: { stopReason: "end_turn" } });
  }
  if (method === "session/cancel") return;
  if (id !== undefined) send({ id, error: { code: -32601, message: `지원하지 않음: ${method}` } });
});
