export interface Settings {
  /** R6: never send file data through a relay. */
  directOnly: boolean;
  /** R9: starting value of the Sharing screen's keep-sharing switch. */
  keepSharing: boolean;
  /** R15: the Send panel's starting mode. */
  mode: Mode;
  /** R18: own relay (https), replacing n0's; "" = n0. */
  relay: string;
  /** R15 Anonymous: tor daemon control port. */
  torPort: number;
  /** T27: photos are sent without their metadata. */
  stripMetadata: boolean;
  /** T30: ask GitHub for a newer signed release at start. */
  checkUpdates: boolean;
}

export type Mode = "fast" | "private" | "anonymous";

import { onAndroid } from "./engine";

const KEY = "beamer.settings";
const DEFAULTS: Settings = { directOnly: false, keepSharing: false, mode: "fast", relay: "", torPort: 9051, stripMetadata: false, checkUpdates: true };

/** Same rule as the core's parse_relay; the core checks again. Returns the problem, or null. */
export function relayProblem(text: string): string | null {
  const t = text.trim();
  if (!t) return null;
  try {
    const url = new URL(t);
    if (url.protocol !== "https:") return "The relay address must start with https://";
    return url.hostname ? null : "The relay address has no host";
  } catch {
    return "That isn’t a web address. Example: https://relay.example.com";
  }
}

export const isPort = (n: number) => Number.isInteger(n) && n >= 1 && n <= 65535;

export function loadSettings(): Settings {
  try {
    const s: Settings = { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
    // Stored values may be stale or hand-edited: fall back field by field.
    if (!["fast", "private", "anonymous"].includes(s.mode) || (onAndroid && s.mode === "anonymous")) s.mode = DEFAULTS.mode;
    if (typeof s.relay !== "string" || relayProblem(s.relay)) s.relay = DEFAULTS.relay;
    if (!isPort(s.torPort)) s.torPort = DEFAULTS.torPort;
    return s;
  } catch {
    return DEFAULTS;
  }
}

export function saveSettings(s: Settings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    // shortcut: storage blocked means settings last only this session
  }
}
