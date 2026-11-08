// A scripted ACP agent for testing Pado without an AI: it does exactly what the message says, one
// command per line, and reports each result. Add it under 에이전트 연결 → ACP 에이전트 추가 with
// `node <path to this file>`.
//
//   read <path>            ask Pado to read a file (fs/read_text_file)
//   fswrite <path> <text>  ask Pado to write a file (fs/write_text_file)
//   edit <file> <text>     write a file itself, relative to the task folder (as real agents do)
//   append <file> <text>   add a line to a file itself
import { appendFileSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { createInterface } from "node:readline";

let nextId = 1000;
let cwd = process.cwd();
let mode = "default";
const waiting = new Map();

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
