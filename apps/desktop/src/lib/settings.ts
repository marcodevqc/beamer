export const THEMES = ["auto", "night", "graphite", "tide", "moss", "paper", "frost", "contrast"] as const;
export const ACCENTS = ["ember", "amber", "fern", "sky", "violet", "rose", "mono"] as const;
export const TEXT_SIZES = ["small", "normal", "large", "larger"] as const;
export const DENSITIES = ["roomy", "compact"] as const;
export const CORNERS = ["square", "round"] as const;
export const MOTIONS = ["system", "off"] as const;

/** How the window looks; nothing here changes a transfer. */
export interface Appearance {
  theme: (typeof THEMES)[number];
  accent: (typeof ACCENTS)[number];
  textSize: (typeof TEXT_SIZES)[number];
  density: (typeof DENSITIES)[number];
  corners: (typeof CORNERS)[number];
  motion: (typeof MOTIONS)[number];
}

export interface Settings extends Appearance {
  /** R6: never send file data through a relay. */
  directOnly: boolean;
  /** R9: starting value of the Sharing screen's keep-sharing switch. */
  keepSharing: boolean;
  /** R15: the Send panel's starting mode. */
  mode: Mode;
  /** R18: own relay (https), replacing n0's; "" = n0. */
  relay: string;
  /** T27: photos are sent without their metadata. */
  stripMetadata: boolean;
  /** T30: ask GitHub for a newer signed release at start. */
  checkUpdates: boolean;
  /** Where offers are saved unless another folder is picked; "" = the system's Downloads. */
  downloadDir: string;
  /** The Send panel's starting "leave out" list, comma-separated. */
  exclude: string;
}

export type Mode = "fast" | "private" | "anonymous";

const KEY = "beamer.settings";
export const DEFAULT_APPEARANCE: Appearance = { theme: "night", accent: "ember", textSize: "normal", density: "roomy", corners: "square", motion: "system" };
const DEFAULTS: Settings = {
  ...DEFAULT_APPEARANCE,
  directOnly: false, keepSharing: false, mode: "fast", relay: "", stripMetadata: false, checkUpdates: true, downloadDir: "", exclude: "",
};
const CHOICES: Partial<Record<keyof Settings, readonly string[]>> = {
  theme: THEMES, accent: ACCENTS, textSize: TEXT_SIZES, density: DENSITIES, corners: CORNERS, motion: MOTIONS, mode: ["fast", "private", "anonymous"],
};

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

/** Stored values may be stale or hand-edited: keeps each field that is valid, defaults the rest. */
export function parseSettings(json: string | null): Settings {
  let stored: unknown;
  try {
    stored = JSON.parse(json ?? "{}");
  } catch {
    return DEFAULTS;
  }
  if (typeof stored !== "object" || stored === null) return DEFAULTS;
  const valid = Object.entries(stored).filter(([k, v]) => {
    const key = k as keyof Settings;
    if (!Object.hasOwn(DEFAULTS, k) || typeof v !== typeof DEFAULTS[key]) return false;
    return CHOICES[key]?.includes(v as string) ?? (key !== "relay" || !relayProblem(v as string));
  });
  return { ...DEFAULTS, ...Object.fromEntries(valid) };
}

export function loadSettings(): Settings {
  try {
    return parseSettings(localStorage.getItem(KEY));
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
