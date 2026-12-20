/** Decimal units, like the CLI. */
export function human(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let u = 0;
  // 999.5 and up would round to "1000 KB": move on to the next unit instead.
  while (v >= (u === 0 ? 1000 : 999.5) && u < units.length - 1) {
    v /= 1000;
    u++;
  }
  return u === 0 ? `${Math.round(bytes)} B` : `${v.toFixed(v < 9.995 ? 2 : v < 99.95 ? 1 : 0)} ${units[u]}`;
}

/** A duration in words; rounds first, so it never reads "1 min 60 s". */
export function formatSecs(s: number): string {
  if (!isFinite(s)) return "…";
  if (s < 1) return "under 1 s";
  const r = Math.round(s);
  if (r < 60) return `${r} s`;
  if (r < 3600) return `${Math.floor(r / 60)} min ${r % 60} s`;
  const min = Math.round(r / 60);
  return min < 1440 ? `${Math.floor(min / 60)} h ${min % 60} min` : `${Math.floor(min / 1440)} d ${Math.floor((min % 1440) / 60)} h`;
}

/** Whole minutes, rounded up so it never reads 0 while still open. */
export function timeLeft(ms: number): string {
  const min = Math.ceil(ms / 60_000);
  const [d, h, m] = [Math.floor(min / 1440), Math.floor((min % 1440) / 60), min % 60];
  const parts = d ? [[d, "d"], [h, "h"]] : h ? [[h, "h"], [m, "min"]] : [[m, "min"]];
  return parts.filter(([n]) => n).map(([n, u]) => `${n} ${u}`).join(" ");
}

export const baseName = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

export const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

/** What people paste: a ticket or beam:// link, often line-wrapped by a chat app or wrapped in quotes. */
export const cleanTicket = (text: string) =>
  text.replace(/[\s"'`<>]+/g, "").replace(/^beam:\/\//i, "");
