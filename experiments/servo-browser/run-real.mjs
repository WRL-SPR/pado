// Runs only a disposable test Servo, never an existing user session.
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:net";
import { once } from "node:events";
import { fileURLToPath } from "node:url";
import { mkdtemp, rm, realpath } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const executable = process.env.PADO_SERVO_EXECUTABLE;
if (!executable) throw new Error("Set PADO_SERVO_EXECUTABLE to the verified servoshell executable");
// Servo 0.8's test server binds all interfaces, not just loopback.
if (process.env.PADO_SERVO_ISOLATED_TEST !== "1") throw new Error("Run in an isolated test environment, then set PADO_SERVO_ISOLATED_TEST=1");
const binary = await realpath(executable);
const reservation = createServer();
reservation.listen(0, "127.0.0.1");
await once(reservation, "listening");
const port = reservation.address().port;
await new Promise((resolve) => reservation.close(resolve));
const profile = await mkdtemp(join(tmpdir(), "pado-servo-test-"));
const child = spawn(binary, ["--headless", "--temporary-storage", `--config-dir=${profile}`, `--webdriver=${port}`, "about:blank"], { windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
let diagnostic = "";
child.on("error", (e) => { diagnostic += e.message; });
for (const stream of [child.stdout, child.stderr]) stream.on("data", (data) => { diagnostic = (diagnostic + data).slice(-6000); });
const endpoint = `http://127.0.0.1:${port}`;
let result = 1;
try {
  let ready = false;
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline && child.exitCode === null) {
    try { const reply = await fetch(endpoint + "/status", { signal: AbortSignal.timeout(500) }); if (reply.ok) { ready = true; break; } } catch {}
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  if (!ready) throw new Error(`Servo did not start: ${diagnostic}`);
  const test = spawn(process.execPath, ["--test", fileURLToPath(new URL("driver.real.test.mjs", import.meta.url))], { env: { ...process.env, PADO_SERVO_WEBDRIVER: endpoint }, stdio: "inherit", windowsHide: true });
  [result] = await once(test, "exit");
} finally {
  if (child.exitCode === null) {
    if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, stdio: "ignore" });
    else child.kill("SIGKILL");
    if (child.exitCode === null) await Promise.race([once(child, "exit"), new Promise((resolve) => setTimeout(resolve, 3000))]);
  }
  await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
process.exitCode = result ?? 1;
