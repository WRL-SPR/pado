import { useCallback, useState } from "react";

/** A panel size that survives restarts. */
export function usePersistentSize(key: string, initial: number, min: number, max: number) {
  const [size, setSize] = useState(() => {
    try {
      const v = Number(localStorage.getItem(key));
      return v >= min && v <= max ? v : initial;
    } catch {
      return initial;
    }
  });
  const set = useCallback(
    (v: number) => {
      const clamped = Math.min(max, Math.max(min, v));
      setSize(clamped);
      try {
        localStorage.setItem(key, String(clamped));
      } catch {
        // Size just won't persist.
      }
    },
    [key, min, max],
  );
  return [size, set] as const;
}

/**
 * Drag handle between panels. `direction` is -1 when dragging toward the start shrinks the
 * panel it controls (e.g. a panel on the right or bottom).
 */
export function Splitter({ axis, value, onChange, direction = 1 }: {
  axis: "x" | "y";
  value: number;
  onChange: (v: number) => void;
  direction?: 1 | -1;
}) {
  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    const start = axis === "x" ? e.clientX : e.clientY;
    const startValue = value;
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    document.body.classList.add(axis === "x" ? "resizing-x" : "resizing-y");
    const move = (ev: PointerEvent) => {
      const cur = axis === "x" ? ev.clientX : ev.clientY;
      onChange(startValue + direction * (cur - start));
    };
    // Also when the pointer is lost mid-drag (Alt+Tab, a dialog), or the page stays in resize mode.
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("lostpointercapture", up);
      document.body.classList.remove("resizing-x", "resizing-y");
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("lostpointercapture", up);
  };

  return (
    <div
      className={`splitter splitter-${axis}`}
      role="separator"
      aria-orientation={axis === "x" ? "vertical" : "horizontal"}
      onPointerDown={onPointerDown}
    />
  );
}
