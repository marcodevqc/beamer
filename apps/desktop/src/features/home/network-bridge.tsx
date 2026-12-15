import type { NetworkStatus } from "../../lib/engine";

type Props = { status: NetworkStatus | null; error: string | null; onRetry: () => void };

export function NetworkBridge({ status, error, onRetry }: Props) {
  if (error) {
    return (
      <section className="bridge" aria-label="This computer's network">
        <p className="bridge-foot" role="alert">
          Couldn’t read the network state: {error}.{" "}
          <button type="button" className="btn btn--text" onClick={onRetry}>Try again</button>
        </p>
      </section>
    );
  }

  const rows: { label: string; value: string | null; lit: boolean }[] = status
    ? [
        { label: "Relay", value: status.relay ? `${status.relay.region}, ${status.relay.rttMs} ms` : "Not reached", lit: !!status.relay },
        { label: "Direct addresses", value: status.families.length ? status.families.join(" and ") : "None found", lit: status.families.length > 0 },
        { label: "Router port", value: status.portMapping ? `Opened by ${status.portMapping}` : "Not mapped", lit: !!status.portMapping },
        { label: "Data path", value: status.directOnly ? "Direct only" : "Direct preferred", lit: true },
      ]
    : ["Relay", "Direct addresses", "Router port", "Data path"].map((label) => ({ label, value: null, lit: false }));

  return (
    <section className="bridge" aria-label="This computer's network" aria-busy={!status}>
      <dl className="contents">
        {rows.map((r) => (
          <div key={r.label} className="readout" data-lit={r.lit}>
            <dt>{r.label}</dt>
            <dd>{r.value ?? <span className="skeleton" aria-label="Loading" />}</dd>
          </div>
        ))}
      </dl>
      {status?.sample && <p className="bridge-foot">Sample values. Live readings arrive once the transfer engine is connected.</p>}
    </section>
  );
}
