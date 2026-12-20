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
  if (!inApp()) return ticket.trim() === "text" ? { ...(await sampleOffer()), files: [], emptyDirs: 0, skipped: [], total: 0, spaceNeeded: 0, text: "Wi-Fi: Lisbon-Flat-5G\nPassword: correct horse battery staple\n\nhttps://example.com/a-very-long-link-that-should-wrap-without-pushing-the-panel-wider-than-the-window/page?ref=beamer" } : sampleOffer(ticket.trim());
  return invoke<Offer>("fetch_offer", { ticket, directOnly, settings });
}

export async function freeSpace(dest: string): Promise<number> {
  return inApp() ? invoke<number>("free_space", { dest }) : 40e12;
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

// Preview only: what sampleTransfer plays.
let lastSample: Offer;

export async function acceptOffer(dest: string, onClash: OnClash, onEvent: (e: TransferEvent) => void): Promise<Received> {
  if (!inApp()) return sampleTransfer(onEvent);
  const channel = new Channel<TransferEvent>();
  channel.onmessage = onEvent;
  return invoke<Received>("accept_offer", { dest, onClash, onEvent: channel });
}

/** Shows the folder of the last finished download in the file manager. */
export const openReceived = () => (inApp() ? invoke<void>("open_received") : Promise.resolve());

/** Tells the sender the text arrived (a one-time share then closes). */
export const takeText = () => (inApp() ? invoke<void>("take_text") : Promise.resolve());

export const cancelReceive = () => (inApp() ? invoke<void>("cancel_receive") : Promise.resolve());
/** Leaving the receive screens: also drops the offer, so the sender stops showing us as connected. */
export const leaveReceive = () => (inApp() ? invoke<void>("leave_receive") : Promise.resolve());

// shortcut: browser preview only (enter any ticket), a 12 GB offer filled in about 10 s
// Words for hard cases: "worst", "many", "one", "empty", "anonymous", "fail".
async function sampleOffer(kind = ""): Promise<Offer> {
  await new Promise((r) => setTimeout(r, 700));
  if (kind === "fail") throw new Error("Couldn’t get the offer. The sender may have stopped sharing, or this one-time ticket was already used. (connection lost: timed out after 30s while waiting for blob-4f2a9c1e7d3b8a6f5e4d3c2b1a0f9e8d7c6b5a49)");
  const files = SAMPLE_FILES[kind]?.() ?? [
    { name: "holiday/2026-08-14_family-holiday-lisbon-sintra-cascais_full-res-4k-raw-export_FINAL-v3.mkv", size: 9.2e9 },
    { name: "holiday/day-2-sintra.mkv", size: 2.4e9 },
    { name: "holiday/photos/IMG_0412.heic", size: 3.1e6 },
    { name: "holiday/photos/IMG_0413.heic", size: 2.9e6 },
    { name: "holiday/notes.txt", size: 4200 },
  ];
  const total = files.reduce((a, f) => a + f.size, 0);
  return (lastSample = {
    mode: kind === "anonymous" || kind === "worst" ? "anonymous" : "private",
    fingerprint: "6IZQ-IB23-F65C-UWTP",
    files,
    emptyDirs: kind === "worst" ? 1204 : 1,
    skipped: kind === "worst" ? Array.from({ length: 300 }, (_, i) => ({ path: `Projekte/Größenänderung/node_modules/.bin/link-${i}`, reason: "symlink" })) : [{ path: "holiday/latest", reason: "symlink" }],
    text: null,
    total,
    spaceNeeded: total + total / 128 + 16e6,
  });
}

const SAMPLE_FILES: Record<string, () => OfferFile[]> = {
  worst: () => [
    { name: "Projekte/Donaudampfschifffahrtsgesellschaftskapitän/Überprüfungsprotokoll_2026-08-14_endgültige-Fassung_v12 (Kopie 3).pdf", size: 1 },
    { name: "Projekte/a", size: 0 },
    { name: "Projekte/東京オフィス/第三四半期の売上報告書と来年度の予算計画_最終版_修正済み_確認用.xlsx", size: 999_999 },
    { name: "Projekte/تقرير-المبيعات-السنوي-النهائي-للمراجعة-والاعتماد-2026.docx", size: 48_213_777 },
    { name: "Projekte/👩‍👩‍👧‍👦 family 🎉.heic", size: 3_141_592 },
    { name: "Projekte/<b>not bold</b> &amp; **plain**.txt", size: 12 },
    { name: "Projekte/disk-image.raw", size: 18.4e12 },
  ],
  many: () => Array.from({ length: 200_000 }, (_, i) => ({ name: `archive/${i % 97}/frame-${String(i).padStart(7, "0")}.dpx`, size: 50_000 + (i % 13) })),
  one: () => [{ name: "a", size: 1 }],
  empty: () => [],
};

async function sampleTransfer(onEvent: (e: TransferEvent) => void): Promise<Received> {
  const offer = lastSample;
  const tor = offer.mode === "anonymous";
  const circuit = tor ? [["prsv", "it"], ["", ""], ["NotMyMothersRelayWithALongNick", "bq"]].map(([nickname, country]) => ({ nickname, country, fingerprint: "$de3729a1b2c3d4e5f60718293a4b5c6d7e8f8217" })) : [];
  onEvent({ event: "path", data: { direct: false, tor, ipv6: false, remote: "https://use1-1.relay.n0.iroh-canary.iroh.link./", rttMs: 41, circuit } });
  let bytes = 0;
  return new Promise((resolve) => {
    const t = setInterval(() => {
      bytes = Math.min(offer.total, bytes + (offer.total / 100) * (0.8 + Math.random() * 0.4));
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
