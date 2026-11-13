// Experimental adapter for Servo's W3C WebDriver endpoint. No CDP or Playwright dependency.
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

export function localEndpoint(input) {
  const url = new URL(input);
  if (url.protocol !== "http:" || !["127.0.0.1", "[::1]"].includes(url.hostname) ||
      url.username || url.password || url.pathname !== "/" || url.search || url.hash) {
    throw new Error("A loopback HTTP WebDriver endpoint is required");
  }
  return url.origin;
}

export class DriverError extends Error {
  constructor(code, message) { super(message); this.code = code; }
}

export class ServoBrowser {
  static async connect({ endpoint, authorize = async () => false, timeoutMs = 10_000 }) {
    if (!Number.isFinite(timeoutMs) || timeoutMs < 1 || timeoutMs > 120_000) throw new Error("Invalid timeout");
    const browser = new ServoBrowser(localEndpoint(endpoint), authorize, timeoutMs);
    const session = await browser.request("POST", "/session", {
      capabilities: { alwaysMatch: { browserName: "servo", pageLoadStrategy: "eager" } },
    });
    if (typeof session?.sessionId !== "string" || !/^[a-zA-Z0-9-]+$/.test(session.sessionId)) {
      throw new Error("Invalid WebDriver session");
    }
    browser.session = session.sessionId;
    try {
      if (session.capabilities?.browserName?.toLowerCase() !== "servo") throw new Error("Endpoint is not Servo");
      await browser.command("POST", "/timeouts", { implicit: 0, pageLoad: timeoutMs, script: timeoutMs });
      return browser;
    } catch (error) {
      await browser.close().catch(() => {});
      throw error;
    }
  }

  constructor(endpoint, authorize, timeoutMs) {
    this.endpoint = endpoint;
    this.authorize = authorize;
    this.timeoutMs = timeoutMs;
    this.session = null;
    this.tail = Promise.resolve();
  }

  async request(method, path, body, timeoutMs = this.timeoutMs) {
    const response = await fetch(this.endpoint + path, {
      method, headers: { "Content-Type": "application/json" },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      signal: AbortSignal.timeout(Math.max(1, timeoutMs)), redirect: "error",
    });
    const reply = await response.json();
    if (!response.ok || reply.value?.error) {
      throw new DriverError(reply.value?.error ?? "protocol error", reply.value?.message ?? `HTTP ${response.status}`);
    }
    return reply.value;
  }

  command(method, path, body, timeoutMs) {
    if (!this.session) throw new Error("Browser session is closed");
    return this.request(method, `/session/${this.session}${path}`, body, timeoutMs);
  }

  // One owner of a page at a time, including a whole fill/clear or wait sequence.
  run(work) {
    const result = this.tail.then(work);
    this.tail = result.catch(() => {});
    return result;
  }

  async permit(action, target) {
    if (await this.authorize({ action, target }) !== true) throw new Error(`Action denied: ${action}`);
  }

  navigate(address) {
    const url = new URL(address);
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) throw new Error("Only HTTP(S) page URLs are supported");
    return this.run(async () => {
      await this.permit("navigate", url.href);
      await this.command("POST", "/url", { url: url.href });
      return this;
    });
  }

  locator(css) {
    if (typeof css !== "string" || !css || css.length > 2000) throw new Error("Invalid selector");
    return {
      click: () => this.run(async () => {
        await this.permit("click", css);
        const id = await this.element(css);
        // Never retry an action after dispatch: a timeout may mean it already happened.
        await this.command("POST", `/element/${encodeURIComponent(id)}/click`, {});
      }),
      fill: (text) => this.run(async () => {
        if (typeof text !== "string" || text.length > 100_000) throw new Error("Invalid input text");
        await this.permit("fill", css); // Text, potentially a password, stays out of the policy event.
        const id = encodeURIComponent(await this.element(css));
        await this.command("POST", `/element/${id}/clear`, {});
        await this.command("POST", `/element/${id}/value`, { text });
      }),
    };
  }

  async element(css) {
    const end = Date.now() + this.timeoutMs;
    while (Date.now() < end) {
      try {
        const elements = await this.command("POST", "/elements", { using: "css selector", value: css }, end - Date.now());
        if (elements.length > 1) throw new Error(`Selector is ambiguous: ${css}`);
        if (elements.length === 1) {
          const id = elements[0][ELEMENT];
          if (typeof id !== "string") throw new Error("Invalid element response");
          const [visible, enabled] = await Promise.all([
            this.command("POST", "/execute/sync", {
              // Servo 0.8 has no /displayed endpoint. Inspect layout through its JS API.
              script: `const e=arguments[0],s=getComputedStyle(e),r=e.getBoundingClientRect();
                return !e.closest('[hidden],[aria-hidden="true"],[inert]') && s.display!=='none' && s.visibility!=='hidden' && r.width>0 && r.height>0;`,
              args: [elements[0]],
            }, Math.max(1, end - Date.now())),
            this.command("GET", `/element/${encodeURIComponent(id)}/enabled`, undefined, Math.max(1, end - Date.now())),
          ]);
          if (visible && enabled) return id;
        }
      } catch (error) {
        if (!(error instanceof DriverError) || !["stale element reference", "no such element"].includes(error.code)) throw error;
      }
      await sleep(Math.min(50, Math.max(0, end - Date.now())));
    }
    throw new Error(`Element did not become ready: ${css}`);
  }

  snapshot({ limit = 6000 } = {}) {
    if (!Number.isInteger(limit) || limit < 1 || limit > 16_000) throw new Error("Invalid snapshot limit");
    return this.run(() => this.command("POST", "/execute/sync", {
      // A bounded text view, not an accessibility tree. No input values or page HTML returned.
      script: `const limit=arguments[0]; const items=[]; let size=0; let truncated=false;
        const nodes=document.querySelectorAll('h1,h2,h3,p,a,button,label,input,select,textarea,[role]');
        for(let i=0;i<nodes.length;i++) {
          const e=nodes[i]; if(e.closest('[hidden],[aria-hidden="true"]')) continue;
          const style=getComputedStyle(e); if(style.display==='none'||style.visibility==='hidden'||!e.getClientRects().length) continue;
          const role=e.getAttribute('role')||e.tagName.toLowerCase();
          const label=(e.getAttribute('aria-label')||(['INPUT','TEXTAREA','SELECT'].includes(e.tagName)?e.getAttribute('placeholder'):e.textContent)||'').trim().replace(/\\s+/g,' ').slice(0,240);
          const line=role+(label?' '+label:'');
          if(size+line.length+1>limit) {truncated=true;break;}
          size+=line.length+1; items.push(line);
        }
        return {url:location.href,title:document.title.slice(0,240),text:items.join('\\n'),truncated};`,
      args: [limit],
    }));
  }

  close() {
    return this.run(async () => {
      if (!this.session) return;
      try { await this.command("DELETE", ""); }
      finally { this.session = null; }
    });
  }
}
