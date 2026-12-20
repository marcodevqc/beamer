import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauri } from "@tauri-apps/api/core";
import type { Appearance } from "./settings";

const light = matchMedia("(prefers-color-scheme: light)");
const LIGHT_THEMES: string[] = ["paper", "frost"];
let current: Appearance | null = null;

/** Puts the choices on <html>; tokens.css does the rest. */
export function applyAppearance(a: Appearance) {
  const was = current;
  current = a;
  const root = document.documentElement.dataset;
  root.theme = a.theme === "auto" ? (light.matches ? "paper" : "night") : a.theme;
  root.accent = a.accent;
  root.size = a.textSize;
  root.density = a.density;
  root.corners = a.corners;
  root.motion = a.motion;
  // The title bar follows; "auto" hands it back to the system.
  if (isTauri() && was?.theme !== a.theme) {
    getCurrentWindow().setTheme(a.theme === "auto" ? null : LIGHT_THEMES.includes(a.theme) ? "light" : "dark").catch(() => {});
  }
}

light.addEventListener("change", () => current && applyAppearance(current));
