import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type { Mode } from "./settings";

export type { Mode };

export type EngineState = "starting" | "ready" | "offline";

export interface NetworkStatus {
  state: EngineState;
  relay: { region: string; rttMs: number } | null;
  families: ("IPv4" | "IPv6")[];
  portMapping: "UPnP" | "NAT-PMP" | "PCP" | null;
  directOnly: boolean;
  /** true until beamer-core reports real values (T03/T07) */
  sample: boolean;
}

// shortcut: fixed sample until the core exposes endpoint status, replace in T07
const SAMPLE: NetworkStatus = {
  state: "ready",
  relay: { region: "eu-west", rttMs: 24 },
  families: ["IPv4", "IPv6"],
  portMapping: "UPnP",
  directOnly: false,
  sample: true,
};

export async function getNetworkStatus(): Promise<NetworkStatus> {
  await new Promise((r) => setTimeout(r, 600));
  return SAMPLE;
}

/** Native picker in the app; the browser preview has no real file paths. */
export async function pickPaths(kind: "files" | "folder"): Promise<string[]> {
  if (!isTauri()) return [];
  const picked = await open({ multiple: kind === "files", directory: kind === "folder" });
  if (picked === null) return [];
  const list = Array.isArray(picked) ? picked : [picked];
  // Android hands out content:// URIs: copy them in first, under their real names.
  return onAndroid ? invoke<string[]>("local_paths", { paths: list }) : list;
}

export const inApp = isTauri;
/** Android: no folder pickers (they return folder URIs the engine can't walk) and no Anonymous mode (not tested there yet). */
export const onAndroid = /Android/i.test(navigator.userAgent);

/** T29: files the app was opened with ("Open with", "Send with Beamer", the command line), now and on every
 * later launch. Returns the unsubscribe. */
export function onLaunchPaths(add: (paths: string[]) => void): () => void {
  if (!inApp()) return () => {};
  const take = () => invoke<string[]>("take_launch_paths").then((p) => p.length && add(p), () => {});
  const unlisten = listen("open-paths", take);
  void take();
  return () => void unlisten.then((f) => f());
}

export interface Skipped { path: string; reason: string }
export interface ShareInfo { ticket: string; skipped: Skipped[]; mode: Mode; fingerprint: string }
/** connected: a receiver is reading the offer or downloading right now; done: receivers that finished;
 * circuit: Anonymous only, our half of the Tor circuit to the latest receiver. */
export interface Activity { connected: boolean; done: number; circuit: TorRelay[] }
/** Settings that pick the network: own relay ("" = n0). */
export interface NetSettings { relay: string }

/** What a share carries: files and folders, or a text message (≤ MAX_TEXT_BYTES, read with the offer). */
export type What = { kind: "files"; paths: string[]; exclude: string[] } | { kind: "text"; text: string };
export const MAX_TEXT_BYTES = 1 << 20; // same as beamer-core's manifest::MAX_TEXT_BYTES

export const MODE_LABEL: Record<Mode, string> = { fast: "Fast", private: "Private", anonymous: "Anonymous, through Tor" };

/** Hashes the items (slow for huge files) and starts serving; activity streams until stopShare. */
export async function startShare(
  what: What,
  keepSharing: boolean,
  mode: Mode,
  settings: NetSettings,
  stripMetadata: boolean,
  onActivity: (a: Activity) => void,
): Promise<ShareInfo> {
  if (!inApp()) return sampleShare(mode, onActivity);
  const channel = new Channel<Activity>();
  channel.onmessage = onActivity;
  const sent = what.kind === "files" ? { ...what, stripMetadata } : what;
  return invoke<ShareInfo>("start_share", { what: sent, keepSharing, mode, settings, onActivity: channel });
}

export const setKeepSharing = (on: boolean) => (inApp() ? invoke<void>("set_keep_sharing", { on }) : Promise.resolve());
/** T24: no new receivers after `secs`; null never expires. */
export const setExpiry = (secs: number | null) => (inApp() ? invoke<void>("set_expiry", { secs }) : Promise.resolve());
export const stopShare = () => (inApp() ? invoke<void>("stop_share") : Promise.resolve());

export interface OfferFile { name: string; size: number }
export interface Offer {
  mode: Mode;
  fingerprint: string;
  files: OfferFile[];
  emptyDirs: number;
  skipped: Skipped[];
  /** A text share's message: untrusted, render as text only. */
  text: string | null;
  total: number;
  spaceNeeded: number;
}
/** One Tor relay: nickname from the consensus ("" if unlisted), fingerprint as `$` + hex, two-letter country ("" if unknown). */
export interface TorRelay { nickname: string; fingerprint: string; country: string }
/** circuit: Tor only, our half of it, guard first; the other side's half is hidden from us. */
export interface PathInfo { direct: boolean; tor: boolean; ipv6: boolean; remote: string; rttMs: number; circuit: TorRelay[] }
export type TransferEvent =
  | { event: "progress"; data: { bytes: number; total: number } }
  | { event: "path"; data: PathInfo }
  | { event: "paused" };
export interface Received { resumed: number; downloaded: number }

/** The mode comes from the ticket; the settings only say which relay and tor port to use. */
export async function fetchOffer(ticket: string, directOnly: boolean, settings: NetSettings): Promise<Offer> {
  // Preview: the ticket "text" shows a text offer.
  if (!inApp()) return ticket.trim() === "text" ? { ...(await sampleOffer()), files: [], emptyDirs: 0, skipped: [], total: 0, spaceNeeded: 0, text: "Wi-Fi: Lisbon-Flat-5G\nPassword: correct horse battery staple\n\nhttps://example.com/a-very-long-link-that-should-wrap-without-pushing-the-panel-wider-than-the-window/page?ref=beamer" } : sampleOffer();
  return invoke<Offer>("fetch_offer", { ticket, directOnly, settings });
}

export async function freeSpace(dest: string): Promise<number> {
  return inApp() ? invoke<number>("free_space", { dest }) : 400e9;
}

export async function defaultDestination(): Promise<string> {
  return inApp() ? invoke<string>("default_destination") : "/home/you/Downloads";
}

/** What to do with offered files already in the destination; "refuse" is only right when there are none. */
export type OnClash = "refuse" | "replace" | "keepBoth";

/** Offered files already in `dest`. */
export async function existingFiles(dest: string): Promise<number> {
  return inApp() ? invoke<number>("existing_files", { dest }) : 2;
}

export async function acceptOffer(dest: string, onClash: OnClash, onEvent: (e: TransferEvent) => void): Promise<Received> {
  if (!inApp()) return sampleTransfer(onEvent);
  const channel = new Channel<TransferEvent>();
  channel.onmessage = onEvent;
  return invoke<Received>("accept_offer", { dest, onClash, onEvent: channel });
}

/** Tells the sender the text arrived (a one-time share then closes). */
export const takeText = () => (inApp() ? invoke<void>("take_text") : Promise.resolve());

export const cancelReceive = () => (inApp() ? invoke<void>("cancel_receive") : Promise.resolve());
/** Leaving the receive screens: also drops the offer, so the sender stops showing us as connected. */
export const leaveReceive = () => (inApp() ? invoke<void>("leave_receive") : Promise.resolve());

/** Decimal units, like the CLI. */
export function human(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let u = 0;
  while (v >= 1000 && u < units.length - 1) {
    v /= 1000;
    u++;
  }
  return u === 0 ? `${bytes} B` : `${v.toFixed(v < 10 ? 2 : v < 100 ? 1 : 0)} ${units[u]}`;
}

// shortcut: browser preview only (enter any ticket), a 12 GB offer filled at ~110 MB/s
async function sampleOffer(): Promise<Offer> {
  await new Promise((r) => setTimeout(r, 700));
  const files = [
    { name: "holiday/2026-08-14_family-holiday-lisbon-sintra-cascais_full-res-4k-raw-export_FINAL-v3.mkv", size: 9.2e9 },
    { name: "holiday/day-2-sintra.mkv", size: 2.4e9 },
    { name: "holiday/photos/IMG_0412.heic", size: 3.1e6 },
    { name: "holiday/photos/IMG_0413.heic", size: 2.9e6 },
    { name: "holiday/notes.txt", size: 4200 },
  ];
  const total = files.reduce((a, f) => a + f.size, 0);
  return {
    mode: "private",
    fingerprint: "6IZQ-IB23-F65C-UWTP",
    files,
    emptyDirs: 1,
    skipped: [{ path: "holiday/latest", reason: "symlink" }],
    text: null,
    total,
    spaceNeeded: total + total / 128 + 16e6,
  };
}

async function sampleTransfer(onEvent: (e: TransferEvent) => void): Promise<Received> {
  const offer = await sampleOffer();
  onEvent({ event: "path", data: { direct: false, tor: false, ipv6: false, remote: "relay", rttMs: 41, circuit: [] } });
  let bytes = 0;
  return new Promise((resolve) => {
    const t = setInterval(() => {
      bytes = Math.min(offer.total, bytes + 11e6 * (0.8 + Math.random() * 0.4));
      onEvent({ event: "progress", data: { bytes, total: offer.total } });
      if (bytes >= offer.total) {
        clearInterval(t);
        resolve({ resumed: 0, downloaded: offer.total });
      }
    }, 100);
  });
}

// shortcut: browser preview only (open /#sample-sharing), plays waiting -> connected -> finished
async function sampleShare(mode: Mode, onActivity: (a: Activity) => void): Promise<ShareInfo> {
  await new Promise((r) => setTimeout(r, 900));
  onActivity({ connected: false, done: 0, circuit: [] });
  setTimeout(() => onActivity({ connected: true, done: 0, circuit: [] }), 4000);
  setTimeout(() => onActivity({ connected: false, done: 1, circuit: [] }), 9000);
  return {
    ticket: "blobadh4enwdhuvpw6gl576aclunmhmwyo2heqkt47b2m6yncvv4kpyoqajdnb2hi4dthixs65ltmuys2mjoojswyylzfzxdaltjojxwqltmnfxgwlrpcuaaubiaakvmqayablkvsankzabqblaraaa2vsadacwbeaabvleagafmcmaadkwiamakyfaaagvmqayavqkqaankzabqbla",
    skipped: [{ path: "holiday/latest", reason: "symlink" }],
    mode,
    fingerprint: "6IZQ-IB23-F65C-UWTP",
  };
}
