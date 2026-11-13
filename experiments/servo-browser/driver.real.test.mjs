// Opt-in test against an isolated Servo WebDriver process. Never starts one.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import test from "node:test";
import { ServoBrowser } from "./driver.mjs";

const endpoint = process.env.PADO_SERVO_WEBDRIVER;
test("real Servo renders a fixture and performs input and click", { skip: !endpoint, timeout: 30_000 }, async (t) => {
  const server = createServer((req, res) => {
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
    res.end(`<!doctype html><html lang="ko"><meta charset="utf-8"><title>Pado Servo fixture</title>
      <h1>브라우저 시험</h1><label for="search">검색</label><input id="search">
      <button id="submit">검색하기</button><p id="result">준비</p>
      <script>document.getElementById('submit').onclick=()=>{
        document.getElementById('result').textContent='결과: '+document.getElementById('search').value;
      };</script></html>`);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve) => { server.close(resolve); server.closeAllConnections(); }));
  const fixture = `http://127.0.0.1:${server.address().port}/`;
  const browser = await ServoBrowser.connect({ endpoint, authorize: async ({ action, target }) =>
    action === "navigate" ? target === fixture : ["#search", "#submit"].includes(target) });
  t.after(() => browser.close());
  await browser.navigate(fixture);
  assert.equal((await browser.snapshot()).title, "Pado Servo fixture");
  await browser.locator("#search").fill("파도");
  await browser.locator("#submit").click();
  const result = await browser.snapshot();
  assert(result.text.includes("결과: 파도"), result.text);
  assert.equal(result.truncated, false);
});
