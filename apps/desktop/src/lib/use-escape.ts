import { useEffect } from "react";

/** Runs `leave` on Escape; null turns it off. */
export function useEscape(leave: (() => void) | null) {
  useEffect(() => {
    if (!leave) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !e.defaultPrevented && leave();
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [leave]);
}
