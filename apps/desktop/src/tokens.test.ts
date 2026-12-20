import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { ACCENTS, THEMES, parseSettings } from "./lib/settings.ts";
import { cleanTicket, formatSecs, human, timeLeft } from "./lib/format.ts";

const css = readFileSync(new URL("./tokens.css", import.meta.url), "utf8");
const vars = (selector: string) => {
  const at = css.indexOf(`${selector} {`);
  assert.ok(at >= 0, `no rule for ${selector}`);
  return Object.fromEntries([...css.slice(at, css.indexOf("}", at)).matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2]]));
};
/** WCAG luminance of an oklch colour, clipped to sRGB like WebKit does. */
function luminance(L: number, c: number, h: number) {
  const [a, b] = [c * Math.cos((h * Math.PI) / 180), c * Math.sin((h * Math.PI) / 180)];
  const [l, m, s] = [L + 0.3963377774 * a + 0.2158037573 * b, L - 0.1055613458 * a - 0.0638541728 * b, L - 0.0894841775 * a - 1.291485548 * b].map((x) => x ** 3);
  const rgb = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
  const [r, g, bl] = rgb.map((x) => Math.min(1, Math.max(0, x)));
  return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
}
const lum = (v: string) => {
  const m = v.match(/oklch\(([\d.]+)% ([\d.]+) ([\d.]+)\)/);
  assert.ok(m, v);
  return luminance(+m[1] / 100, +m[2], +m[3]);
};
const ratio = (a: number, b: number) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);

test("every theme and accent keeps readable contrast", () => {
  const bad: string[] = [];
  for (const theme of THEMES.filter((t) => t !== "auto")) {
    const t = vars(`[data-theme="${theme}"]`);
    const need = (what: string, a: number, b: number, min: number) => ratio(a, b) < min && bad.push(`${theme}: ${what} ${ratio(a, b).toFixed(2)} < ${min}`);
    for (const bg of ["--color-paper", "--color-paper-2", "--color-paper-3"]) {
      for (const fg of ["--color-ink", "--color-ink-2", "--color-muted", "--color-error"]) need(`${fg} on ${bg}`, lum(t[fg]), lum(t[bg]), 4.5);
      need(`field border on ${bg}`, lum(t["--color-muted-2"]), lum(t[bg]), 3);
    }
    for (const accent of ACCENTS) {
      const a = vars(`[data-accent="${accent}"]`);
      const at = (l: string) => luminance(parseFloat(t[l]) / 100, +a["--accent-c"], +a["--accent-h"]);
      need(`${accent} as text`, at("--accent-l"), lum(t["--color-paper"]), 4.5);
      need(`button text on ${accent}`, lum(t["--color-accent-ink"]), at("--accent-l"), 4.5);
      need(`button text on ${accent}, hovered`, lum(t["--color-accent-ink"]), at("--focus-l"), 4.5);
    }
  }
  assert.deepEqual(bad, []);
});

test("sizes and times round without nonsense", () => {
  assert.deepEqual([0, 999, 1000, 999_499, 999_999, 9_999_999, 31.5e6, 5e15].map(human), ["0 B", "999 B", "1.00 KB", "999 KB", "1.00 MB", "10.0 MB", "31.5 MB", "5000 TB"]);
  assert.deepEqual([0.2, 59.6, 119.7, 3599.7, 90_000, Infinity].map(formatSecs), ["under 1 s", "1 min 0 s", "2 min 0 s", "1 h 0 min", "1 d 1 h", "…"]);
  assert.equal(timeLeft(1), "1 min");
});

test("pasted tickets lose line breaks, quotes and the link prefix", () => {
  assert.equal(cleanTicket(' "BEAM://blobab\n  cdef" '), "blobabcdef");
});

test("stored settings: bad fields fall back one by one", () => {
  const s = parseSettings(JSON.stringify({ theme: "paper", accent: "plaid", relay: "http://x", keepSharing: "yes", downloadDir: "/srv", junk: 1 }));
  assert.deepEqual([s.theme, s.accent, s.relay, s.keepSharing, s.downloadDir, "junk" in s], ["paper", "ember", "", false, "/srv", false]);
  for (const broken of [null, "nope", "null", "[]", "3"]) assert.equal(parseSettings(broken).theme, "night");
});
