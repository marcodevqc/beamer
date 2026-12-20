/** T28: past sends and receives, kept on this computer only (localStorage, like the settings). */
export interface HistoryEntry {
  dir: "sent" | "received";
  /** What went: a file or folder name, "3 items", or "Text message". */
  name: string;
  /** Bytes; unknown for sends (the sender never totals the share). */
  size: number | null;
  /** Epoch ms when it ended. */
  at: number;
  /** Received: the destination folder. Sent: the mode it went out in. */
  where: string;
  /** Plain words: "Received", "Downloaded by 2", "Not downloaded", "Paused at 40%", "Failed: …". */
  outcome: string;
  ok: boolean;
}

const KEY = "beamer.history";
const MAX = 200;

export function loadHistory(): HistoryEntry[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    // Stored values may be stale or hand-edited: keep only well-formed entries.
    return Array.isArray(list)
      ? list.filter((e): e is HistoryEntry =>
          !!e && typeof e.name === "string" && typeof e.outcome === "string" && typeof e.where === "string" &&
          (e.size === null || typeof e.size === "number") && !isNaN(new Date(e.at).getTime()))
      : [];
  } catch {
    return [];
  }
}

export function addHistory(entry: HistoryEntry) {
  try {
    localStorage.setItem(KEY, JSON.stringify([entry, ...loadHistory()].slice(0, MAX)));
  } catch {
    // shortcut: storage blocked means no history, same as the settings
  }
}

export function clearHistory() {
  try {
    localStorage.removeItem(KEY);
  } catch {
    // nothing stored to clear
  }
}
