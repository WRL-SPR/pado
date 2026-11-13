// Test helpers for the work board, loaded into the page before each scenario.
window.__t = {
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  /** Sets a React-controlled field's value the way typing or choosing would. */
  type(el, value) {
    const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, "value").set.call(el, value);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  },
  async openBoard() {
    const tab = [...document.querySelectorAll("button, [role=tab]")].find((e) => e.textContent.trim() === "세션 보드" || e.getAttribute("aria-label") === "세션 보드");
    tab?.click();
    await this.sleep(1200);
    return !!document.querySelector(".work-board");
  },
  row(title) {
    return [...document.querySelectorAll(".work-board .work-item")].find((li) => li.querySelector(".board-title")?.textContent.trim() === title);
  },
  badge(title) {
    return this.row(title)?.querySelector(".work-badge")?.textContent ?? null;
  },
  text(title, n = 900) {
    return this.row(title)?.innerText.replace(/\n+/g, " | ").slice(0, n) ?? null;
  },
  button(title, label) {
    return [...(this.row(title)?.querySelectorAll("button") ?? [])].find((b) => b.textContent.trim() === label || b.textContent.includes(label));
  },
  async addItem({ title, goal = "", files = "", tests = false, manual = "" }) {
    [...document.querySelectorAll(".work-board button")].find((b) => b.textContent.includes("할 일 적기")).click();
    await this.sleep(300);
    const form = document.querySelector(".work-board form.work-form");
    const inputs = [...form.querySelectorAll("input:not([type=checkbox]), textarea")];
    const by = (ph) => inputs.find((i) => (i.placeholder || "").includes(ph));
    this.type(by("로그인 API"), title);
    if (goal) this.type(form.querySelector("textarea"), goal);
    if (files) this.type(by("쉼표로"), files);
    const boxes = [...form.querySelectorAll("input[type=checkbox]")];
    if (boxes[0].checked !== tests) boxes[0].click();
    if (manual) this.type(form.querySelector('input[aria-label="직접 확인할 것"]'), manual);
    await this.sleep(100);
    form.querySelector("button[type=submit]").click();
    await this.sleep(600);
    return document.querySelector(".work-board form.work-form") ? "form still open" : "added";
  },
  async remove(title) {
    const li = this.row(title);
    if (!li) return "no item";
    li.querySelector(`button[aria-label="${title} 지우기"]`).click();
    await this.sleep(200);
    this.button(title, "지우기").click();
    await this.sleep(500);
    return "removed";
  },
  /** Hands an item to session @n; returns what the row says afterwards. */
  async assign(title, n, force = false) {
    const li = this.row(title);
    const sel = li?.querySelector("select");
    const opt = sel && [...sel.options].find((o) => o.textContent.startsWith(`@${n} `));
    if (!opt) return { error: `no option @${n}` };
    this.type(sel, opt.value);
    await this.sleep(200);
    this.button(title, "넘기기").click();
    await this.sleep(3000);
    if (force && this.button(title, "그래도 넘기기")) {
      this.button(title, "그래도 넘기기").click();
      await this.sleep(3000);
    }
    return { badge: this.badge(title), error: this.row(title)?.querySelector(".notice.error")?.innerText ?? null, force: !!this.button(title, "그래도 넘기기") };
  },
  async waitFor(title, seconds = 240) {
    for (let i = 0; i < seconds / 3; i++) {
      const b = this.badge(title);
      if (b && b !== "진행 중") break;
      await this.sleep(3000);
    }
    return this.text(title);
  },
  async approve(title) {
    this.button(title, "확인했어요, 끝내기")?.click();
    await this.sleep(2500);
    return this.badge(title);
  },
  async decide(title) {
    this.button(title, "결정했어요")?.click();
    await this.sleep(700);
    return this.badge(title);
  },
  async flowNumber(label, n) {
    document.querySelector(".work-flow").open = true;
    await this.sleep(200);
    const find = () => [...document.querySelectorAll(".work-flow-rules label")].find((l) => l.textContent.includes(label)).querySelector("input");
    const input = find();
    this.type(input, String(n));
    input.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    await this.sleep(1200);
    return find().value;
  },
  async flowReview(value) {
    document.querySelector(".work-flow").open = true;
    await this.sleep(200);
    const sel = [...document.querySelectorAll(".work-flow-rules label")].find((l) => l.textContent.includes("교차 검토")).querySelector("select");
    this.type(sel, value);
    await this.sleep(1500);
    return [...document.querySelectorAll(".work-flow-rules label")].find((l) => l.textContent.includes("교차 검토")).querySelector("select").value;
  },
  items: () => [...document.querySelectorAll(".work-board .work-item")].map((li) => `${li.querySelector(".work-badge")?.textContent} | ${li.querySelector(".board-title")?.textContent}`),
  plan: () => document.querySelector(".work-board .work-plan")?.innerText ?? null,
  queue: () => document.querySelector(".work-board .work-queue")?.innerText ?? null,
  note: () => document.querySelector(".work-board > .notice")?.innerText ?? null,
  tally() {
    document.querySelectorAll(".work-board .work-log").forEach((d) => (d.open = true));
    return document.querySelector(".work-board .work-log")?.innerText.replace(/\n+/g, " | ") ?? null;
  },
  /** The tool calls a session made after the last board message, as the page lists them. */
  async steps(title, n) {
    this.button(title, `@${n}`)?.click();
    await this.sleep(1500);
    const all = document.body.innerText;
    const at = all.lastIndexOf("[Pado 작업판");
    const out = all.slice(at, at + 6000);
    await this.openBoard();
    return out;
  },
};
return (await __t.openBoard()) ? "ready" : "no board";
