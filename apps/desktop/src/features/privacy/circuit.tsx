import type { TorRelay } from "../../lib/engine";

const HOP_ROLE = ["Guard", "Middle", "Rendezvous"];
const short = (f: string) => (f.length > 13 ? `${f.slice(0, 7)}…${f.slice(-4)}` : f);

// SVG flags, not emoji: WebView2 on Windows has no flag emoji. no-inline keeps them as files, loaded only when shown.
const FLAGS = import.meta.glob<string>("/node_modules/flag-icons/flags/4x3/*.svg", { eager: true, query: "?no-inline", import: "default" });
const flag = (cc: string) => FLAGS[`/node_modules/flag-icons/flags/4x3/${cc.toLowerCase()}.svg`];
const names = new Intl.DisplayNames(undefined, { type: "region" });
const countryName = (cc: string) => {
  try {
    return names.of(cc.toUpperCase()) ?? cc;
  } catch {
    return cc;
  }
};

/** Our half of the Tor circuit, then the other side's half, which Tor hides from us (and ours from them). */
export function Circuit({ relays, peer }: { relays: TorRelay[]; peer: "Sender" | "Receiver" }) {
  return (
    <figure className="circuit">
      <figcaption className="field-label">Your Tor circuit to the {peer.toLowerCase()}</figcaption>
      <ol>
        <li className="circuit-end"><span className="circuit-role">You</span></li>
        {relays.map((r, i) => (
          <li key={i}>
            <span className="circuit-role">{relays.length === 3 ? HOP_ROLE[i] : `Relay ${i + 1}`}</span>
            <span className="circuit-relay">
              <span className="circuit-name">
                {r.country && flag(r.country) && <img className="circuit-flag" src={flag(r.country)} alt="" width="16" height="12" />}
                {r.country ? countryName(r.country) : "Unknown country"}
              </span>
              <span className="circuit-meta">
                <span title={r.nickname}>{r.nickname || "Unlisted relay"}</span> <code className="circuit-fp" title={r.fingerprint}>{short(r.fingerprint)}</code>
              </span>
            </span>
          </li>
        ))}
        <li className="circuit-hidden"><span className="circuit-role">{peer}’s half</span><span className="circuit-name">3 relays, hidden by Tor</span></li>
        <li className="circuit-end"><span className="circuit-role">{peer}</span></li>
      </ol>
    </figure>
  );
}
