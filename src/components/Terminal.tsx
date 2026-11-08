import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { pty } from "../lib/ipc";
import { onTerminalTheme, terminalTheme } from "../editor/appTheme";

/**
 * A terminal bound to its own pty. `command` runs inside the shell (e.g. `claude`). With `space`
 * (a task's), the shell opens in the task's folder and closes with the task; `prepare` opens the
 * space first.
 */
export function Terminal({ cwd, command, space, prepare }: { cwd?: string; command?: string; space?: string; prepare?: () => Promise<void> }) {
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    // A new id per shell: Enter after the shell ends starts a fresh one in the same terminal.
    let id = "";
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

    let alive = false;
    let unlisten: Promise<() => void>[] = [];
    const start = (run?: string) => {
      unlisten.forEach((p) => p.then((f) => f()));
      id = crypto.randomUUID();
      alive = true;
      unlisten = [
        pty.onData(id, (d) => term.write(d)),
        pty.onExit(id, () => {
          alive = false;
          term.write("\r\n\x1b[90m[세션이 종료되었습니다. Enter를 누르면 새로 시작해요]\x1b[0m\r\n");
        }),
      ];
      const shell = id;
      Promise.resolve(prepare?.()).then(() => pty.spawn(shell, { cwd, command: run, cols: term.cols, rows: term.rows, space })).catch((e) => {
        alive = false;
        term.write(`\x1b[31m터미널 시작 실패: ${e}\x1b[0m\r\n`);
      });
    };
    start(command);
    const input = term.onData((d) => {
      if (alive) pty.write(id, d).catch(() => {});
      else if (d.includes("\r")) {
        // The restarted shell runs a plain prompt, not the one-off command (a login, say).
        term.reset();
        start();
      }
    });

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
    // `prepare` is a new function each render; the shell restarts only when where it runs changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cwd, command, space]);

  return <div ref={host} className="term-host" />;
}
