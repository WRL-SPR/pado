// The color theme colors the whole app, as in VS Code: its workbench colors are copied into the
// CSS variables the shell, panels, task views and settings are drawn with (App.css :root), and
// into the terminals. Everything else in the CSS is mixed from those variables.
import { getService, IWorkbenchThemeService } from "@codingame/monaco-vscode-api/services";

type Rgba = { r: number; g: number; b: number; a: number };
type ThemeLike = { type: string; getColor(id: string, useDefault?: boolean): { rgba: Rgba } | undefined };

export interface TerminalColors {
  background: string;
  foreground: string;
  cursor: string;
  cursorAccent: string;
  selectionBackground: string;
  [ansi: string]: string;
}

/** The seal: Pado's cursor color in every theme. */
const SEAL = "#e04a2f";

const hex = ({ r, g, b }: Rgba) => `#${[r, g, b].map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;

/** A theme color made solid over `under`, since the app's surfaces are drawn opaque. */
function solid(c: Rgba, under: Rgba): Rgba {
  const a = c.a;
  return { r: c.r * a + under.r * (1 - a), g: c.g * a + under.g * (1 - a), b: c.b * a + under.b * (1 - a), a: 1 };
}

const mix = (a: Rgba, b: Rgba, t: number): Rgba => ({ r: a.r * t + b.r * (1 - t), g: a.g * t + b.g * (1 - t), b: a.b * t + b.b * (1 - t), a: 1 });

const luminance = ({ r, g, b }: Rgba) => {
  const f = (v: number) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
};
const contrast = (a: Rgba, b: Rgba) => {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
};

/**
 * A dimmer text color: `share` of the foreground over the background, made stronger where needed
 * so it keeps at least `min` contrast (light and low-contrast themes would otherwise wash out).
 */
function dim(fg: Rgba, bg: Rgba, share: number, min: number) {
  let t = share;
  while (t < 1 && contrast(mix(fg, bg, t), bg) < min) t = Math.min(1, t + 0.02);
  return mix(fg, bg, t);
}

/** The CSS variables for a theme. Missing colors fall back to mixes of the ones it has. */
export function variablesFor(theme: ThemeLike): { vars: Record<string, string>; light: boolean; terminal: TerminalColors } {
  const light = theme.type === "light" || theme.type === "hcLight";
  const raw = (...ids: string[]) => {
    for (const id of ids) {
      // Only what the theme itself sets; the rest is mixed from those colors below.
      const c = theme.getColor(id, false);
      if (c) return c.rgba;
    }
    return undefined;
  };
  const panel = solid(raw("editor.background") ?? (light ? { r: 255, g: 255, b: 255, a: 1 } : { r: 22, g: 22, b: 22, a: 1 }), { r: 0, g: 0, b: 0, a: 1 });
  const fg = solid(raw("foreground", "editor.foreground") ?? (light ? { r: 26, g: 26, b: 26, a: 1 } : { r: 237, g: 237, b: 237, a: 1 }), panel);
  const pick = (fallback: Rgba, ...ids: string[]) => {
    const c = raw(...ids);
    return c ? solid(c, panel) : fallback;
  };
  // The window sits behind the panels: a little darker than the editor on dark themes, a little deeper on light ones.
  const black = { r: 0, g: 0, b: 0, a: 1 };
  const window = pick(mix(black, panel, light ? 0.04 : 0.45), "titleBar.activeBackground", "sideBar.background", "activityBar.background");
  const raised = pick(mix(fg, panel, 0.05), "editorWidget.background", "dropdown.background", "quickInput.background");
  const vars = {
    "--window": hex(window),
    "--panel": hex(panel),
    "--raised": hex(raised),
    "--hover": hex(pick(mix(fg, panel, 0.07), "list.hoverBackground")),
    "--line": hex(pick(mix(fg, panel, 0.09), "editorGroup.border", "panel.border", "sideBar.border")),
    "--line-strong": hex(pick(mix(fg, panel, 0.16), "editorWidget.border", "widget.border", "input.border", "dropdown.border")),
    "--fg": hex(fg),
    "--fg-2": hex(dim(fg, panel, 0.72, 6)),
    "--fg-3": hex(dim(fg, panel, 0.52, 4.5)),
    "--fg-4": hex(dim(fg, panel, 0.34, 3)),
    "--placeholder": hex(dim(fg, panel, 0.4, 3)),
    "--ok": hex(pick(light ? { r: 46, g: 125, b: 50, a: 1 } : { r: 143, g: 191, b: 127, a: 1 }, "terminal.ansiGreen", "gitDecoration.addedResourceForeground")),
    "--warn": hex(pick(light ? { r: 161, g: 110, b: 0, a: 1 } : { r: 216, g: 185, b: 74, a: 1 }, "editorWarning.foreground", "terminal.ansiYellow")),
    "--err": hex(pick(light ? { r: 196, g: 43, b: 28, a: 1 } : { r: 224, g: 112, b: 90, a: 1 }, "editorError.foreground", "terminal.ansiRed")),
    // Primary buttons, the active tab and the mark: ivory on dark themes, ink on light ones.
    "--accent": light ? "#1a1a1a" : "#f4f0e6",
    "--accent-fg": light ? hex(panel) : "#1a1a1a",
    "--shadow": light ? "rgba(0, 0, 0, 0.14)" : "rgba(0, 0, 0, 0.5)",
    "--backdrop": light ? "rgba(0, 0, 0, 0.18)" : "rgba(0, 0, 0, 0.35)",
  };

  const termBg = pick(panel, "terminal.background", "panel.background");
  const terminal: TerminalColors = {
    background: hex(termBg),
    foreground: hex(pick(fg, "terminal.foreground")),
    cursor: SEAL,
    cursorAccent: hex(termBg),
    selectionBackground: hex(pick(mix(fg, termBg, 0.2), "terminal.selectionBackground", "editor.selectionBackground")),
  };
  for (const name of ["Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White"]) {
    for (const bright of [false, true]) {
      const c = raw(`terminal.ansi${bright ? "Bright" : ""}${name}`);
      if (c) terminal[(bright ? "bright" : "") + (bright ? name : name.toLowerCase())] = hex(solid(c, termBg));
    }
  }
  return { vars, light, terminal };
}

let current: TerminalColors | null = null;
const listeners = new Set<(t: TerminalColors) => void>();

/** The terminal colors of the current theme, and a way to follow changes. */
export const terminalTheme = () => current;
export function onTerminalTheme(cb: (t: TerminalColors) => void) {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

function apply(theme: ThemeLike) {
  const { vars, light, terminal } = variablesFor(theme);
  const root = document.documentElement;
  for (const [k, v] of Object.entries(vars)) root.style.setProperty(k, v);
  root.dataset.theme = light ? "light" : "dark";
  root.style.colorScheme = light ? "light" : "dark";
  current = terminal;
  for (const cb of listeners) cb(terminal);
}

/** Follows the color theme from now on; called once the editor services are up. */
export async function followColorTheme() {
  const service = await getService(IWorkbenchThemeService);
  apply(service.getColorTheme() as unknown as ThemeLike);
  service.onDidColorThemeChange((t) => apply(t as unknown as ThemeLike));
}
