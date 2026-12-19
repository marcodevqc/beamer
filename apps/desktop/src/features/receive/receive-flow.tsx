import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Check, Copy, FolderOpen } from "lucide-react";
import {
  MODE_LABEL, acceptOffer, cancelReceive, defaultDestination, existingFiles, fetchOffer, freeSpace, human, leaveReceive, onAndroid, pickPaths, takeText,
  type NetSettings, type Offer, type OnClash, type PathInfo, type Received, type TorRelay,
} from "../../lib/engine";
import { addHistory } from "../../lib/history";

type Live = { bytes: number; total: number; path: PathInfo | null; paused: boolean };
type Phase =
  | { kind: "connecting" }
  | { kind: "offer"; offer: Offer }
  | { kind: "transfer"; offer: Offer; dest: string }
  | { kind: "done"; offer: Offer; dest: string; received: Received; secs: number }
  | { kind: "paused"; offer: Offer; dest: string; onClash: OnClash; bytes: number }
  | { kind: "failed"; message: string; offer?: Offer; dest?: string; onClash?: OnClash };

const SHOWN_FILES = 500;
const baseName = (p: string) => p.split("/").filter(Boolean).pop() ?? p;
/** One file's name, the folder they all sit in, or a count. */
function offerName(offer: Offer) {
  if (offer.files.length === 1) return baseName(offer.files[0].name);
  const top = offer.files[0]?.name.split("/")[0];
  return top && offer.files.every((f) => f.name.startsWith(`${top}/`)) ? top : `${offer.files.length} files`;
}
const record = (offer: Offer, dest: string, outcome: string, ok: boolean) =>
  addHistory({ dir: "received", name: offerName(offer), size: offer.total, at: Date.now(), where: dest, outcome, ok });

/** Ticket → offer → accept → live transfer → done. Leaving with Stop keeps verified data for a resume. */
type Props = { ticket: string; directOnly: boolean; net: NetSettings; onClose: () => void };

export function ReceiveFlow({ ticket, directOnly, net, onClose }: Props) {
  const [phase, setPhase] = useState<Phase>({ kind: "connecting" });
  const [live, setLive] = useState<Live>({ bytes: 0, total: 0, path: null, paused: false });
  // Set by Pause, so the aborted download reads as paused rather than failed.
  const pausing = useRef(false);
  const bytesNow = useRef(0);

  useEffect(() => {
    let on = true;
    fetchOffer(ticket, directOnly, { relay: net.relay }).then(
      (offer) => on && setPhase({ kind: "offer", offer }),
      (e) => on && setPhase({ kind: "failed", message: String(e) }),
    );
    return () => {
      on = false;
      // Leaving (decline, cancel, done) drops the offer and its connection.
      leaveReceive().catch(() => {});
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- settings only change from Home, never mid-receive
  }, [ticket, directOnly]);

  // Started from the click, not an effect: a second accept on the same folder must never run.
  const accept = (offer: Offer, dest: string, onClash: OnClash) => {
    pausing.current = false;
    setLive({ bytes: 0, total: offer.total, path: null, paused: false });
    setPhase({ kind: "transfer", offer, dest });
    const started = performance.now();
    acceptOffer(dest, onClash, (e) => {
      if (e.event === "progress") {
        bytesNow.current = e.data.bytes;
        setLive((l) => ({ ...l, ...e.data, paused: false }));
      } else if (e.event === "path") setLive((l) => ({ ...l, path: e.data }));
      else setLive((l) => ({ ...l, paused: true }));
    }).then(
      (received) => {
        record(offer, dest, "Received", true);
        setPhase({ kind: "done", offer, dest, received, secs: (performance.now() - started) / 1000 });
      },
      (e) => {
        if (pausing.current) return setPhase({ kind: "paused", offer, dest, onClash, bytes: bytesNow.current });
        record(offer, dest, `Failed: ${String(e)}`, false);
        setPhase({ kind: "failed", message: String(e), offer, dest, onClash });
      },
    );
  };
  // Stops the download; what's verified stays in the folder's .beamer-partial and the offer stays open.
  const pause = async () => {
    pausing.current = true;
    await cancelReceive().catch(() => {});
  };

  switch (phase.kind) {
    case "connecting":
      return (
        <main className="split">
          <section className="panel" aria-busy="true">
            <Head title="Receiving" action={<button type="button" className="btn" onClick={onClose}>Cancel</button>} />
            <Status title="Connecting to the sender" line="Finding a path and reading the file list. Nothing downloads yet." />
          </section>
        </main>
      );
    case "offer":
      if (phase.offer.text !== null) return <TextScreen offer={phase.offer} text={phase.offer.text} onClose={onClose} />;
      return <OfferScreen offer={phase.offer} onAccept={(dest, onClash) => accept(phase.offer, dest, onClash)} onDecline={onClose} />;
    case "transfer":
      return <TransferScreen offer={phase.offer} dest={phase.dest} live={live} onPause={pause} />;
    case "paused": {
      const { offer, dest, onClash, bytes } = phase;
      const pct = offer.total ? Math.floor((bytes / offer.total) * 100) : 0;
      const leave = () => {
        record(offer, dest, `Paused at ${pct}%`, false);
        onClose();
      };
      return (
        <main className="split">
          <section className="panel">
            <Head title={`Paused: ${baseName(dest)}`} action={<button type="button" className="btn" onClick={leave}>Leave</button>} />
            <Status
              title={`${human(bytes)} of ${human(offer.total)} (${pct}%)`}
              line="Everything verified so far stays on disk. Resume picks up from there while the sender is still sharing."
            />
            <div className="flex flex-wrap gap-3">
              <button type="button" className="btn btn--primary" onClick={() => accept(offer, dest, onClash)}>Resume</button>
            </div>
          </section>
        </main>
      );
    }
    case "done":
      return <DoneScreen {...phase} onClose={onClose} />;
    case "failed": {
      const { offer, dest, onClash = "refuse" } = phase;
      return (
        <main className="split">
          <section className="panel">
            <Head title="Receiving" action={<button type="button" className="btn" onClick={onClose}>Back</button>} />
            <Status title={offer ? "Transfer stopped" : "Couldn’t open this ticket"} line={phase.message} alert />
            {offer && dest && (
              <div className="flex flex-wrap gap-3">
                <button type="button" className="btn btn--primary" onClick={() => accept(offer, dest, onClash)}>Resume</button>
              </div>
            )}
          </section>
        </main>
      );
    }
  }
}

function Head({ title, action }: { title: string; action?: React.ReactNode }) {
  return (
    <div className="panel-head">
      <h2 title={title}>{title}</h2>
      {action}
    </div>
  );
}

function Status({ title, line, alert }: { title: string; line: string; alert?: boolean }) {
  return (
    <div className="status" aria-live="polite">
      <p className="well-title">{title}</p>
      <p className="well-line" role={alert ? "alert" : undefined}>{line}</p>
    </div>
  );
}

/** A text share: the message came with the offer. Done tells the sender it arrived. */
function TextScreen({ offer, text, onClose }: { offer: Offer; text: string; onClose: () => void }) {
  const [copied, setCopied] = useState<boolean | "failed">(false);
  const [closing, setClosing] = useState(false);
  const id = useId();
  const copy = () =>
    navigator.clipboard.writeText(text).then(
      () => setCopied(true),
      () => setCopied("failed"),
    );
  // Best effort: the sender only misses the "Delivered" state if this fails.
  const done = () => {
    setClosing(true);
    takeText().catch(() => {}).finally(onClose);
  };
  return (
    <main className="split">
      <section className="panel" aria-labelledby={`${id}-title`}>
        <div className="panel-head">
          <h2 id={`${id}-title`}>Message</h2>
          <button type="button" className="btn btn--primary" onClick={done} disabled={closing} aria-busy={closing}>
            {closing ? "Closing…" : "Done"}
          </button>
        </div>
        <Status title={`A text message, ${human(text.length)}`} line="Check the fingerprint before you trust it. Nothing was saved." />
        <dl className="readouts readouts--two">
          <Readout label="Mode" value={MODE_LABEL[offer.mode]} />
          <Readout label="Fingerprint" value={offer.fingerprint} code />
        </dl>
        <div className="field">
          <span className="field-label" id={`${id}-text`}>Text</span>
          <div className="message-text" role="region" tabIndex={0} aria-labelledby={`${id}-text`}>{text}</div>
          <div className="flex flex-wrap gap-3">
            <button type="button" className="btn" onClick={copy}>
              {copied === true ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
              {copied === true ? "Copied" : "Copy text"}
            </button>
          </div>
          <p className="helper" role="status">
            {copied === "failed" ? "Couldn’t reach the clipboard. Select the text above and copy it by hand." : ""}
          </p>
        </div>
      </section>
    </main>
  );
}

const CLASH: { value: OnClash; name: string; line: string }[] = [
  { value: "keepBoth", name: "Keep both", line: "Yours stay as they are; the new ones are saved as name (1)." },
  { value: "replace", name: "Replace", line: "Yours are deleted once the new files have fully arrived and checked out." },
];

function OfferScreen({ offer, onAccept, onDecline }: { offer: Offer; onAccept: (dest: string, onClash: OnClash) => void; onDecline: () => void }) {
  const [dest, setDest] = useState<string | null>(null);
  const [space, setSpace] = useState<{ dest: string; free: number; existing: number } | null>(null);
  const [onClash, setOnClash] = useState<OnClash>("keepBoth");
  const [problem, setProblem] = useState<string | null>(null);
  // Bumped on every pick so re-choosing the same folder (after freeing space) checks again.
  const [picks, setPicks] = useState(0);
  const id = useId();

  useEffect(() => {
    defaultDestination().then(setDest, (e) => setProblem(`No default folder: ${String(e)}`));
  }, []);
  useEffect(() => {
    if (!dest) return;
    let on = true;
    Promise.all([freeSpace(dest), existingFiles(dest)]).then(
      ([free, existing]) => on && setSpace({ dest, free, existing }),
      (e) => on && setProblem(`Can’t use this folder: ${String(e)}`),
    );
    return () => {
      on = false;
    };
  }, [dest, picks]);

  const choose = async () => {
    setProblem(null);
    const [picked] = await pickPaths("folder").catch(() => []);
    if (picked) {
      setDest(picked);
      setPicks((n) => n + 1);
    }
  };

  const free = space && space.dest === dest ? space.free : null;
  const existing = space && space.dest === dest ? space.existing : 0;
  const fits = free !== null && free >= offer.spaceNeeded;
  const count = `${offer.files.length} ${offer.files.length === 1 ? "file" : "files"}`;

  return (
    <main className="split">
      <section className="panel" aria-labelledby={`${id}-title`}>
        <div className="panel-head">
          <h2 id={`${id}-title`}>Offer</h2>
          <p className="panel-note">Sizes are verified, names checked</p>
        </div>
        <Status title={`${count}, ${human(offer.total)}`} line="Look it over. Nothing downloads until you accept." />
        <dl className="readouts readouts--two">
          <Readout label="Mode" value={MODE_LABEL[offer.mode]} />
          <Readout label="Fingerprint" value={offer.fingerprint} code />
        </dl>
        <p className="helper">Ask the sender for their fingerprint. If it differs, decline: this ticket isn’t from them.</p>
        <ul className="file-list" aria-label="Files offered">
          {offer.files.slice(0, SHOWN_FILES).map((f) => (
            <li key={f.name}>
              <span className="file-name" title={f.name}>{f.name}</span>
              <span className="file-size">{human(f.size)}</span>
            </li>
          ))}
          {offer.files.length > SHOWN_FILES && <li className="file-more">and {offer.files.length - SHOWN_FILES} more</li>}
        </ul>
        {(offer.emptyDirs > 0 || offer.skipped.length > 0) && (
          <p className="helper">
            {offer.emptyDirs > 0 && `Plus ${offer.emptyDirs} empty ${offer.emptyDirs === 1 ? "folder" : "folders"}. `}
            {offer.skipped.length > 0 && `The sender left out ${offer.skipped.map((s) => `${s.path} (${s.reason})`).join(", ")}.`}
          </p>
        )}
      </section>

      <section className="panel" aria-label="Where to save">
        <div className="field">
          <span className="field-label" id={`${id}-dest`}>Save to</span>
          <output className="ticket-text" aria-labelledby={`${id}-dest`}>{dest ?? "…"}</output>
          {!onAndroid && (
            <div>
              <button type="button" className="btn" onClick={choose}>
                <FolderOpen size={16} aria-hidden="true" /> Choose folder
              </button>
            </div>
          )}
          <p className="helper" role={problem || (free !== null && !fits) ? "alert" : undefined}>
            {problem ??
              (free === null
                ? "Checking free space…"
                : fits
                  ? `${human(free)} free here, needs ${human(offer.spaceNeeded)}.`
                  : `Not enough space: needs ${human(offer.spaceNeeded)}, ${human(free)} free. Choose another folder.`)}
          </p>
        </div>
        {existing > 0 && (
          <fieldset className="modes" aria-describedby={`${id}-clash`}>
            <legend className="field-label">
              {existing === 1 ? "1 file is" : `${existing} files are`} already in this folder
            </legend>
            <div className="modes-row">
              {CLASH.map((c) => (
                <label key={c.value} className="mode-option">
                  <input type="radio" name={`${id}-clash`} value={c.value} checked={onClash === c.value} onChange={() => setOnClash(c.value)} />
                  <span>{c.name}</span>
                </label>
              ))}
            </div>
            <p id={`${id}-clash`} className="helper">{CLASH.find((c) => c.value === onClash)?.line}</p>
          </fieldset>
        )}
        <div className="mt-auto flex flex-wrap gap-3">
          <button type="button" className="btn btn--primary" disabled={!fits || !dest} onClick={() => dest && onAccept(dest, existing > 0 ? onClash : "refuse")}>
            Accept and download
          </button>
          <button type="button" className="btn btn--text" onClick={onDecline}>Decline</button>
        </div>
      </section>
    </main>
  );
}

function TransferScreen({ offer, dest, live, onPause }: { offer: Offer; dest: string; live: Live; onPause: () => Promise<void> }) {
  const [rates, setRates] = useState<number[]>([]);
  const [stopping, setStopping] = useState(false);
  const bytes = useRef(live.bytes);
  useEffect(() => {
    bytes.current = live.bytes;
  }, [live.bytes]);

  // Throughput sampled twice a second for the graph and the rate readout.
  useEffect(() => {
    let prev = { b: bytes.current, t: performance.now() };
    const tick = setInterval(() => {
      const now = { b: bytes.current, t: performance.now() };
      const rate = Math.max(0, (now.b - prev.b) / ((now.t - prev.t) / 1000));
      prev = now;
      setRates((r) => [...r.slice(-119), rate]);
    }, 500);
    return () => clearInterval(tick);
  }, []);

  const recent = rates.slice(-6);
  const rate = recent.length ? recent.reduce((a, b) => a + b, 0) / recent.length : 0;
  const total = live.total || offer.total;
  const pct = total ? (live.bytes / total) * 100 : 100;
  const eta = rate > 0 ? formatSecs((total - live.bytes) / rate) : "…";

  const ends = useMemo(() => offer.files.reduce<number[]>((acc, f) => [...acc, (acc.at(-1) ?? 0) + f.size], []), [offer.files]);
  // Files arrive in offer order, so the byte count says which one is in flight.
  const current = Math.min(ends.findIndex((end) => end > live.bytes) === -1 ? offer.files.length - 1 : ends.findIndex((end) => end > live.bytes), offer.files.length - 1);

  const stop = async () => {
    setStopping(true);
    await onPause();
  };

  const p = live.path;
  return (
    <main className="split">
      <section className="panel" aria-label="Transfer">
        <Head
          title={`Receiving into ${baseName(dest)}`}
          action={
            <button type="button" className="btn" onClick={stop} disabled={stopping} aria-busy={stopping}>
              {stopping ? "Pausing…" : "Pause"}
            </button>
          }
        />
        <div className="meter" role="progressbar" aria-label="Download progress" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.floor(pct)} aria-valuetext={`${pct.toFixed(1)}%, ${human(live.bytes)} of ${human(total)}`}>
          <p className="big-number">{pct.toFixed(1)}<span>%</span></p>
          <p className="well-line">{human(live.bytes)} of {human(total)}</p>
        </div>
        <Graph rates={rates} />
        <dl className="readouts">
          <Readout label="Speed" value={`${human(rate)}/s`} lit />
          <Readout label="Time left" value={eta} />
          <Readout label="File" value={`${current + 1} of ${offer.files.length}`} />
        </dl>
        <p className="helper file-now" title={offer.files[current]?.name}>{offer.files[current]?.name}</p>
      </section>

      <section className="panel" aria-label="Data path">
        <div className="panel-head">
          <h2>Path</h2>
        </div>
        {live.paused && (
          <p className="notice" role="status">Paused: only a relay path is left. Waiting up to 30 s for a direct one.</p>
        )}
        <dl className="readouts readouts--stack">
          <Readout label="Mode" value={MODE_LABEL[offer.mode]} />
          {/* Through Tor the mode already says the route; the circuit below shows it. */}
          {!p?.tor && <Readout label="Route" value={p ? (p.direct ? "Direct" : "Relay") : "…"} lit={!!p?.direct} />}
          {!p?.tor && <Readout label="Network" value={p ? (p.direct ? (p.ipv6 ? "IPv6" : "IPv4") : "Through the relay") : "…"} />}
          <Readout label="Round trip" value={p ? `${p.rttMs} ms` : "…"} />
        </dl>
        {p?.tor ? (
          p.circuit.length > 0 ? <Circuit relays={p.circuit} /> : <p className="helper">Reading the Tor circuit…</p>
        ) : (
          <p className="helper" title={p?.remote}>{p ? `Other end: ${p.remote}` : "Finding the path…"}</p>
        )}
      </section>
    </main>
  );
}

const HOP_ROLE = ["Guard", "Middle", "Rendezvous"];

/** Our half of the Tor circuit, then the sender's half, which Tor hides from us (and ours from them). */
function Circuit({ relays }: { relays: TorRelay[] }) {
  const short = (f: string) => (f.length > 13 ? `${f.slice(0, 7)}…${f.slice(-4)}` : f);
  return (
    <figure className="circuit">
      <figcaption className="field-label">Your Tor circuit to the sender</figcaption>
      <ol>
        <li className="circuit-end"><span className="circuit-role">You</span></li>
        {relays.map((r, i) => (
          <li key={r.fingerprint || i}>
            <span className="circuit-role">{relays.length === 3 ? HOP_ROLE[i] : `Relay ${i + 1}`}</span>
            <span className="circuit-name">{r.nickname || "Unlisted relay"}</span>
            <code className="circuit-fp" title={r.fingerprint}>{short(r.fingerprint)}</code>
          </li>
        ))}
        <li className="circuit-hidden"><span className="circuit-role">Sender’s half</span><span className="circuit-name">3 relays, hidden by Tor</span></li>
        <li className="circuit-end"><span className="circuit-role">Sender</span></li>
      </ol>
    </figure>
  );
}

function Readout({ label, value, lit, code }: { label: string; value: string; lit?: boolean; code?: boolean }) {
  return (
    <div className={code ? "readout readout--code" : "readout"} data-lit={!!lit}>
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  );
}

/** Last 60 s of throughput; the numbers beside it carry the same information for screen readers. */
function Graph({ rates }: { rates: number[] }) {
  const w = 120;
  const h = 40;
  const max = Math.max(1, ...rates);
  const pts = rates.map((r, i) => `${(w - (rates.length - 1 - i)).toFixed(1)},${(h - (r / max) * (h - 2)).toFixed(1)}`);
  return (
    <svg className="graph" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true">
      {pts.length > 1 && (
        <>
          <polygon className="graph-fill" points={`${pts[0].split(",")[0]},${h} ${pts.join(" ")} ${w},${h}`} />
          <polyline className="graph-line" points={pts.join(" ")} vectorEffect="non-scaling-stroke" />
        </>
      )}
    </svg>
  );
}

function DoneScreen({ offer, dest, received, secs, onClose }: { offer: Offer; dest: string; received: Received; secs: number; onClose: () => void }) {
  const rate = received.downloaded / Math.max(secs, 0.001);
  return (
    <main className="split">
      <section className="panel">
        <Head title="Received" action={<button type="button" className="btn btn--primary" onClick={onClose}>Done</button>} />
        <Status
          title={`${offer.files.length} ${offer.files.length === 1 ? "file" : "files"}, ${human(offer.total)}`}
          line={`Downloaded ${human(received.downloaded)} in ${formatSecs(secs)} (${human(rate)}/s)${received.resumed > 0 ? `, ${human(received.resumed)} resumed from disk` : ""}. Every byte verified.`}
        />
        <div className="slot" data-level="full" aria-hidden="true"><span /></div>
        <div className="field">
          <span className="field-label">Saved in</span>
          <output className="ticket-text">{dest}</output>
        </div>
      </section>
    </main>
  );
}

function formatSecs(s: number): string {
  if (!isFinite(s)) return "…";
  if (s < 60) return `${Math.round(s)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
  return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min`;
}
