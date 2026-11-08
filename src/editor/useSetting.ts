import { useEffect, useState } from "react";
import { onSettingChange, setting } from "./settings";

/** A setting's current value, re-rendering when it changes (in the settings page or settings.json). */
export function useSetting<T>(key: string, fallback: T): T {
  const [value, setValue] = useState(() => setting(key, fallback));
  useEffect(() => onSettingChange(() => setValue(setting(key, fallback)), key), [key]);
  return value;
}
