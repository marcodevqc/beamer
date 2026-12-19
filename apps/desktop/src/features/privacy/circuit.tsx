import type { TorRelay } from "../../lib/engine";

const HOP_ROLE = ["Guard", "Middle", "Rendezvous"];
const short = (f: string) => (f.length > 13 ? `${f.slice(0, 7)}…${f.slice(-4)}` : f);

/** Our half of the Tor circuit, then the other side's half, which Tor hides from us (and ours from them). */
export function Circuit({ relays, peer }: { relays: TorRelay[]; peer: "Sender" | "Receiver" }) {
  return (
    <figure className="circuit">
      <figcaption className="field-label">Your Tor circuit to the {peer.toLowerCase()}</figcaption>
      <ol>
        <li className="circuit-end"><span className="circuit-role">You</span></li>
        {relays.map((r, i) => (
          <li key={r.fingerprint || i}>
            <span className="circuit-role">{relays.length === 3 ? HOP_ROLE[i] : `Relay ${i + 1}`}</span>
            <span className="circuit-name">{r.nickname || "Unlisted relay"}</span>
            <code className="circuit-fp" title={r.fingerprint}>{short(r.fingerprint)}</code>
          </li>
        ))}
        <li className="circuit-hidden"><span className="circuit-role">{peer}’s half</span><span className="circuit-name">3 relays, hidden by Tor</span></li>
        <li className="circuit-end"><span className="circuit-role">{peer}</span></li>
      </ol>
    </figure>
  );
}
