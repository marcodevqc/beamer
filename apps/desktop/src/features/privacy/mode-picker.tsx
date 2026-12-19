import { useId } from "react";
import { onAndroid } from "../../lib/engine";
import type { Mode } from "../../lib/settings";

/** What each mode shows to whom (spec R15, R19). */
const MODES: { mode: Mode; name: string; line: string }[] = [
  { mode: "fast", name: "Fast", line: "Direct when possible, relay as fallback. Anyone with the ticket sees your IP." },
  { mode: "private", name: "Private", line: "Always through the relay. Your IP stays out of the ticket; the relay sees both ends." },
  { mode: "anonymous", name: "Anonymous", line: "Through Tor on both computers. Nobody learns either IP. Tor is built in." },
];

/** Radio group: arrow keys move between modes, the line under it explains the chosen one. */
export function ModePicker({ value, onChange, legend }: { value: Mode; onChange: (m: Mode) => void; legend: string }) {
  const id = useId();
  const chosen = MODES.find((m) => m.mode === value) ?? MODES[0];
  return (
    <fieldset className="modes" aria-describedby={`${id}-line`}>
      <legend className="field-label">{legend}</legend>
      <div className="modes-row">
        {MODES.filter((m) => !(onAndroid && m.mode === "anonymous")).map((m) => (
          <label key={m.mode} className="mode-option">
            <input type="radio" name={id} value={m.mode} checked={value === m.mode} onChange={() => onChange(m.mode)} />
            <span>{m.name}</span>
          </label>
        ))}
      </div>
      <p id={`${id}-line`} className="helper">{chosen.line}</p>
    </fieldset>
  );
}

/** Before an Anonymous share: Tor is slow, say so up front (T19). */
export function TorSpeedNotice() {
  return (
    <p className="notice" role="note">
      Tor is slow: 0.27 MB/s in our test across the Tor network, so 1 GB takes about an hour. The first share after starting Beamer also waits for Tor to connect.
    </p>
  );
}
