import { useEffect, useId, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import { Check, Copy, Link2 } from "lucide-react";
import { MODE_LABEL, setExpiry, setKeepSharing, startShare, stopShare, type Activity, type Mode, type NetSettings, type ShareInfo, type What } from "../../lib/engine";
import { Circuit } from "../privacy/circuit";
import { addHistory } from "../../lib/history";

const baseName = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

const HOUR = 3600;
const EXPIRY: { secs: number | null; name: string }[] = [
  { secs: null, name: "No limit" },
  { secs: HOUR, name: "1 hour" },
  { secs: 24 * HOUR, name: "1 day" },
  { secs: 7 * 24 * HOUR, name: "1 week" },
];

/** Whole minutes, rounded up so it never reads 0 while still open. */
function timeLeft(ms: number) {
  const min = Math.ceil(ms / 60_000);
  const [d, h, m] = [Math.floor(min / 1440), Math.floor((min % 1440) / 60), min % 60];
  const parts = d ? [[d, "d"], [h, "h"]] : h ? [[h, "h"], [m, "min"]] : [[m, "min"]];
  return parts.filter(([n]) => n).map(([n, u]) => `${n} ${u}`).join(" ");
}

type Props = { what: What; mode: Mode; net: NetSettings; keepByDefault: boolean; stripMetadata: boolean; onClose: () => void };

export function SharingScreen({ what, mode, net, keepByDefault, stripMetadata, onClose }: Props) {
  const [info, setInfo] = useState<ShareInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [activity, setActivity] = useState<Activity>({ connected: false, done: 0, circuit: [] });
  const [keep, setKeep] = useState(keepByDefault);
  // shortcut: "Delivered" assumes one-time; a receiver that finishes after keep-sharing is switched off reads the same.
  const [copied, setCopied] = useState<"ticket" | "link" | "failed" | null>(null);
  const [stopping, setStopping] = useState(false);
  const [expiry, setExpiryChoice] = useState<{ secs: number | null; at: number | null }>({ secs: null, at: null });
  const [now, setNow] = useState(() => Date.now());
  const id = useId();

  // Ticks the time left; only while an expiry is set.
  useEffect(() => {
    if (expiry.at === null) return;
    const t = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(t);
  }, [expiry.at]);

  // One share per mount; leaving the screen stops it.
  useEffect(() => {
    let live = true;
    // What the history entry needs when the share ends; the cleanup would only see the first render's state.
    const ended: { started: boolean; done: number; error: string | null } = { started: false, done: 0, error: null };
    // Initial value only; the switch changes it on the live share afterwards.
    startShare(what, keepByDefault, mode, { relay: net.relay }, stripMetadata, (a) => {
      if (!live) return;
      ended.done = a.done;
      setActivity(a);
    }).then(
      (i) => {
        if (!live) return;
        ended.started = true;
        setInfo(i);
      },
      (e) => {
        if (!live) return;
        ended.error = String(e);
        setError(String(e));
      },
    );
    return () => {
      live = false;
      void stopShare();
      const { started, done, error } = ended;
      if (!started && !error) return; // closed before it began (or React's dev double mount)
      const paths = what.kind === "files" ? what.paths : [];
      addHistory({
        dir: "sent",
        name: what.kind === "text" ? "Text message" : paths.length === 1 ? baseName(paths[0]) : `${paths.length} items`,
        size: what.kind === "text" ? new TextEncoder().encode(what.text).length : null,
        at: Date.now(),
        where: MODE_LABEL[mode].split(",")[0], // "Anonymous", not "Anonymous, through Tor"
        outcome: error ? `Failed: ${error}` : done === 0 ? "Not downloaded" : done === 1 ? "Downloaded" : `Downloaded ${done} times`,
        ok: !error && done > 0,
      });
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- restarting the share on a settings change would void the ticket
  }, [what, mode]);

  const link = info ? `beam://${info.ticket}` : "";
  const finished = activity.done > 0;
  const closed = finished && !keep;
  const expired = expiry.at !== null && now >= expiry.at;
  const paths = what.kind === "files" ? what.paths : [];
  const label = what.kind === "text" ? "a text message" : paths.length === 1 ? baseName(paths[0]) : `${paths.length} items`;

  const status = error
    ? { title: "Couldn’t start sharing", line: error }
    : !info
      ? {
          title: "Preparing",
          line: mode === "anonymous"
            ? "Hashing every byte, and opening an onion service through Tor. This takes a while."
            : "Hashing every byte so the receiver can verify it. Large files take a while.",
        }
      : closed
        ? { title: "Delivered", line: `The receiver has ${what.kind === "text" ? "the message" : "every file"}. This ticket no longer works.` }
        : expired
          ? { title: "Expired", line: "No new receivers. Anyone already downloading can finish." }
        : finished
          ? { title: `${activity.done} ${activity.done === 1 ? "receiver" : "receivers"} finished`, line: "Still sharing: anyone with the ticket can download." }
          : activity.connected
            ? { title: "Receiver connected", line: "They’re reading the offer or downloading." }
            : { title: "Waiting for the receiver", line: "Send them the ticket. File data stays here until they accept." };
  const level = closed || finished ? "full" : activity.connected ? "half" : "empty";

  const copy = async (which: "ticket" | "link", text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(which);
      setTimeout(() => setCopied((c) => (c === which ? null : c)), 1600);
    } catch {
      setCopied("failed");
    }
  };

  const chooseExpiry = (secs: number | null) => {
    const before = expiry;
    const t = Date.now();
    setNow(t);
    setExpiryChoice({ secs, at: secs === null ? null : t + secs * 1000 });
    setExpiry(secs).catch(() => setExpiryChoice(before));
  };

  const toggleKeep = (on: boolean) => {
    setKeep(on);
    setKeepSharing(on).catch(() => setKeep(!on));
  };

  const stop = async () => {
    setStopping(true);
    await stopShare().catch(() => {});
    onClose();
  };

  return (
    <main className="split">
      <section className="panel" aria-labelledby={`${id}-title`}>
        <div className="panel-head">
          <h2 id={`${id}-title`} title={paths.join("\n") || undefined}>Sharing {label}</h2>
          {closed || error ? (
            <button type="button" className="btn btn--primary" onClick={stop}>Send something else</button>
          ) : (
            <button type="button" className="btn" onClick={stop} disabled={stopping} aria-busy={stopping}>
              {stopping ? "Stopping…" : "Stop sharing"}
            </button>
          )}
        </div>

        <div className="status" aria-live="polite" aria-busy={!info && !error}>
          <p className="well-title">{status.title}</p>
          <p className="well-line" role={error ? "alert" : undefined}>{status.line}</p>
        </div>
        <div className="slot" data-level={level} aria-hidden="true">
          <span />
        </div>

        {info && (
          <>
            <dl className="readouts readouts--two">
              <div className="readout">
                <dt>Mode</dt>
                <dd>{MODE_LABEL[info.mode]}</dd>
              </div>
              <div className="readout readout--code">
                <dt>Fingerprint</dt>
                <dd>{info.fingerprint}</dd>
              </div>
            </dl>
            <p className="helper">The receiver sees the same fingerprint. Compare it with them by voice or chat before they accept.</p>
            {activity.circuit.length > 0 && <Circuit relays={activity.circuit} peer="Receiver" />}
            {!closed && !expired && <div className="field">
              <span className="field-label" id={`${id}-ticket`}>Ticket</span>
              <output className="ticket-text" aria-labelledby={`${id}-ticket`}>{info.ticket}</output>
              <div className="flex flex-wrap gap-3">
                <button type="button" className="btn btn--primary" onClick={() => copy("ticket", info.ticket)}>
                  {copied === "ticket" ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
                  {copied === "ticket" ? "Copied" : "Copy ticket"}
                </button>
                <button type="button" className="btn" onClick={() => copy("link", link)}>
                  {copied === "link" ? <Check size={16} aria-hidden="true" /> : <Link2 size={16} aria-hidden="true" />}
                  {copied === "link" ? "Copied" : "Copy beam:// link"}
                </button>
              </div>
              <p className="helper" role="status">
                {copied === "failed" ? "Couldn’t reach the clipboard. Select the ticket above and copy it by hand." : ""}
              </p>
            </div>}

            <label className="switch">
              <input type="checkbox" role="switch" checked={keep} onChange={(e) => toggleKeep(e.target.checked)} />
              <span>
                Keep sharing after the first receiver
                <span className="helper block">Off: the ticket works once. On: until you stop.</span>
              </span>
            </label>

            <fieldset className="modes expiry" aria-describedby={`${id}-expiry`}>
              <legend className="field-label">Let in new receivers for</legend>
              <div className="modes-row">
                {EXPIRY.map((e) => (
                  <label key={e.name} className="mode-option">
                    <input type="radio" name={`${id}-exp`} checked={expiry.secs === e.secs} onChange={() => chooseExpiry(e.secs)} />
                    <span>{e.name}</span>
                  </label>
                ))}
              </div>
              <p id={`${id}-expiry`} className="helper">
                {expiry.at === null ? "Until you stop sharing." : expired ? "Expired." : `${timeLeft(expiry.at - now)} left.`}
              </p>
            </fieldset>

            {info.skipped.length > 0 && (
              <details className="skipped">
                <summary>{info.skipped.length} {info.skipped.length === 1 ? "item" : "items"} left out</summary>
                <ul className="picked">
                  {info.skipped.map((s) => (
                    <li key={s.path} title={s.path}>{s.path}: {s.reason}</li>
                  ))}
                </ul>
              </details>
            )}
          </>
        )}

      </section>

      <section className="panel qr-panel" aria-label="Ticket as a QR code">
        <div className="qr" data-dim={closed || expired || undefined}>
          {info ? (
            <QRCodeSVG value={link} size={240} level="L" marginSize={0} bgColor="transparent" fgColor="currentColor" title="QR code of the beam:// link" />
          ) : (
            <span className="skeleton" aria-label={error ? "No ticket" : "Loading"} />
          )}
        </div>
        <p className="helper">The same beam:// link, for a camera.</p>
      </section>
    </main>
  );
}
