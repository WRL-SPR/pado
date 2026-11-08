import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { pty } from "../lib/ipc";
import { onTerminalTheme, terminalTheme } from "../editor/appTheme";

/** A terminal bound to its own pty. `command` runs inside the shell (e.g. `claude`). */
export function Terminal({ cwd, command }: { cwd?: string; command?: string }) {
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const id = crypto.randomUUID();
    // The vermilion block cursor is the same seal as in the Pado mark.
    const term = new XTerm({
      fontFamily: "'JetBrains Mono Variable', 'D2Coding', Consolas, monospace",
      fontSize: 13,
      lineHeight: 1.25,
      cursorBlink: true,
      cursorStyle: "block",
      theme: terminalTheme() ?? {
        background: "#161616",
        foreground: "#D4D4D4",
        cursor: "#E04A2F",
        cursorAccent: "#161616",
        selectionBackground: "#3A3A3A",
      },
      allowProposedApi: true,
    });
    // Terminals follow the color theme; the seal cursor stays.
    const offTheme = onTerminalTheme((t) => (term.options.theme = t));
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host.current!);
    fit.fit();

    const unlisten = [
      pty.onData(id, (d) => term.write(d)),
      pty.onExit(id, () => term.write("\r\n\x1b[90m[세션이 종료되었습니다]\x1b[0m\r\n")),
    ];
    pty.spawn(id, { cwd, command, cols: term.cols, rows: term.rows }).catch((e) =>
      term.write(`\x1b[31m터미널 시작 실패: ${e}\x1b[0m\r\n`),
    );
    const input = term.onData((d) => pty.write(id, d).catch(() => {}));

    const ro = new ResizeObserver(() => {
      if (!host.current?.offsetParent) return;
      fit.fit();
      pty.resize(id, term.cols, term.rows).catch(() => {});
    });
    ro.observe(host.current!);

    return () => {
      ro.disconnect();
      offTheme();
      input.dispose();
      unlisten.forEach((p) => p.then((f) => f()));
      pty.kill(id);
      term.dispose();
    };
  }, [cwd, command]);

  return <div ref={host} className="term-host" />;
}
