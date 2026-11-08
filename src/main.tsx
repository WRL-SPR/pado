import React from "react";
import ReactDOM from "react-dom/client";
import "pretendard/dist/web/variable/pretendardvariable-dynamic-subset.css";
import "@fontsource-variable/jetbrains-mono";
import "@fontsource/plus-jakarta-sans/700.css";
import App from "./App";
import { invoke } from "@tauri-apps/api/core";
import { loadState } from "./lib/state";

// In development the webview console is out of reach of the terminal; copy warnings and errors there.
if (import.meta.env.DEV && "__TAURI_INTERNALS__" in window) {
  for (const level of ["warn", "error"] as const) {
    const original = console[level].bind(console);
    console[level] = (...args: unknown[]) => {
      original(...args);
      const show = (a: unknown) => {
        if (a instanceof Error) return `${a.message}\n${a.stack}`;
        if (typeof a === "string") return a;
        try {
          return JSON.stringify(a);
        } catch {
          return String(a);
        }
      };
      const text = args.map(show).join(" ");
      invoke("dev_log", { level, message: text.slice(0, 4000) }).catch(() => {});
    };
  }
}

// What the content security policy blocks (it only applies to built apps, not `tauri dev`), so
// tauri.conf.json's policy can be tuned. dev_log prints only in debug builds.
if ("__TAURI_INTERNALS__" in window) {
  document.addEventListener("securitypolicyviolation", (e) => {
    const message = `[csp] ${e.effectiveDirective} blocked ${e.blockedURI || "(inline)"} in ${e.sourceFile || "?"}:${e.lineNumber}`;
    invoke("dev_log", { level: "warn", message }).catch(() => {});
  });
}

// What the app remembers (last folder, tabs, chosen models) is read before the first draw.
loadState().finally(() =>
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  ),
);
