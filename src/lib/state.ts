// What the app remembers between runs (the last folder, open tabs, chosen models), kept by Pado in
// its data folder (src-tauri/src/appstate.rs). Browser storage is only for throwaway layout: a
// release build doesn't share it with a development build, and it goes with the webview's cache.
// Loaded once before the app draws, so reads are synchronous.
import { invoke } from "@tauri-apps/api/core";

let cache: Record<string, unknown> = {};

/** Keys that lived in browser storage before; brought over once. */
const LASTING = /^pado\.(lastFolder$|lastAgent$|recentModels$|tabs:|acp\.)/;

export async function loadState() {
  cache = await invoke<Record<string, unknown>>("state_load").catch(() => ({}));
  try {
    for (const key of Object.keys(localStorage)) {
      if (!LASTING.test(key)) continue;
      const raw = localStorage.getItem(key);
      if (!(key in cache) && raw !== null) {
        let value: unknown = raw;
        try {
          value = JSON.parse(raw);
        } catch {
          // Stored as plain text (a path, an id).
        }
        setState(key, value);
      }
      localStorage.removeItem(key);
    }
  } catch {
    // No browser storage to bring over.
  }
}

export function getState<T>(key: string, fallback: T): T {
  return (cache[key] as T | undefined) ?? fallback;
}

/** Sets a value; null or undefined removes it. */
export function setState(key: string, value: unknown) {
  if (value === undefined || value === null) delete cache[key];
  else cache[key] = value;
  invoke("state_set", { key, value: value ?? null }).catch((e) => console.warn("[state]", key, e));
}
