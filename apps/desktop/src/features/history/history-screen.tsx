import { useState } from "react";
import { ArrowDownLeft, ArrowUpRight } from "lucide-react";
import { MidName } from "../../components/mid-name";
import { human, plural } from "../../lib/format";
import { useEscape } from "../../lib/use-escape";
import { clearHistory, loadHistory } from "../../lib/history";

const when = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

/** Past sends and receives on this computer, newest first. */
export function HistoryScreen({ onClose }: { onClose: () => void }) {
  const [entries, setEntries] = useState(loadHistory);
  const [confirming, setConfirming] = useState(false);

  useEscape(confirming ? () => setConfirming(false) : onClose);

  const clear = () => {
    clearHistory();
    setEntries([]);
    setConfirming(false);
  };

  return (
    <main className="split settings" tabIndex={-1}>
      <section className="panel" aria-labelledby="history-title">
        <div className="panel-head">
          <h2 id="history-title">History</h2>
          <button type="button" className="btn btn--primary" onClick={onClose}>Done</button>
        </div>
        <p className="helper">Kept on this computer only, never sent anywhere. The last 200 transfers.</p>

        {entries.length === 0 ? (
          <div className="status">
            <p className="well-title">Nothing yet</p>
            <p className="well-line">Files you send or receive show up here.</p>
          </div>
        ) : (
          <>
            <ul className="file-list history-list" aria-label="Past transfers">
              {entries.map((e, i) => (
                <li key={`${e.at}-${i}`}>
                  <span className="history-dir" title={e.dir === "sent" ? "Sent" : "Received"}>
                    {e.dir === "sent" ? <ArrowUpRight size={16} aria-label="Sent" /> : <ArrowDownLeft size={16} aria-label="Received" />}
                  </span>
                  <span className="history-main">
                    <MidName className="file-name" name={e.name} />
                    <span className="helper block" title={e.where}>
                      <time dateTime={new Date(e.at).toISOString()}>{when.format(e.at)}</time> · {e.dir === "sent" ? `${e.where} mode` : `Into ${e.where}`}
                    </span>
                  </span>
                  <span className="history-end">
                    <span className="file-size">{e.size === null ? "" : human(e.size)}</span>
                    <span className="history-outcome" data-ok={e.ok} title={e.outcome}>{e.outcome}</span>
                  </span>
                </li>
              ))}
            </ul>
            <div className="flex flex-wrap gap-3">
              {confirming ? (
                <>
                  <button type="button" className="btn btn--primary" onClick={clear}>Clear {plural(entries.length, "entry", "entries")}</button>
                  <button type="button" className="btn" onClick={() => setConfirming(false)}>Keep</button>
                </>
              ) : (
                <button type="button" className="btn" onClick={() => setConfirming(true)}>Clear history</button>
              )}
            </div>
            <p className="helper" role="status">{confirming ? "This removes the list only. Received files stay where they are." : ""}</p>
          </>
        )}
      </section>
    </main>
  );
}
