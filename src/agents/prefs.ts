// What was chosen for each agent (model, thinking level, ...) and what it offered last time, so
// the next conversation starts the same way and the choices can be shown before it connects.
import type { SessionOption } from "./session";

/** Settings chosen for an agent (by id), used again for its next conversations. */
const prefsKey = (agentId: string) => `pado.acp.${agentId}.options`;
/** The settings an agent offered last time, so they can be picked before its next conversation starts. */
const offeredKey = (agentId: string) => `pado.acp.${agentId}.offered`;

export function readJson<T>(key: string, fallback: T): T {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null") ?? fallback;
  } catch {
    return fallback;
  }
}

export function writeJson(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // The choice is just not remembered.
  }
}

export const optionPrefs = (agentId: string) => readJson<Record<string, string>>(prefsKey(agentId), {});

/** What an agent offered last time, with the values chosen since; empty until it has run once. */
export function rememberedOptions(agentId: string): SessionOption[] {
  const prefs = optionPrefs(agentId);
  return readJson<SessionOption[]>(offeredKey(agentId), []).map((o) =>
    o.choices.some((c) => c.value === prefs[o.id]) ? { ...o, value: prefs[o.id] } : o,
  );
}

export function rememberOffered(agentId: string, options: SessionOption[]) {
  writeJson(offeredKey(agentId), options.map((o) => ({ ...o, value: "" })));
}

export function rememberOption(agentId: string, id: string, value: string) {
  writeJson(prefsKey(agentId), { ...optionPrefs(agentId), [id]: value });
}
