import { useId, useState, type FormEvent, type KeyboardEvent } from "react";
import { inApp } from "../../lib/engine";
import { cleanTicket } from "../../lib/format";

export function ReceivePanel({ onReceive }: { onReceive: (ticket: string) => void }) {
  const [ticket, setTicket] = useState("");
  const id = useId();
  const clean = cleanTicket(ticket);
  // A hint only; the core decides. The browser preview takes any word.
  const odd = inApp() && clean !== "" && !/^blob[a-z0-9]+$/i.test(clean);

  const submit = (e: FormEvent | KeyboardEvent) => {
    e.preventDefault();
    if (clean) onReceive(clean);
  };

  return (
    <section className="panel" aria-labelledby="receive-title">
      <div className="panel-head">
        <h2 id="receive-title">Receive</h2>
        <p className="panel-note">You approve before anything downloads</p>
      </div>

      <form className="field" onSubmit={submit}>
        <label htmlFor={id}>Ticket</label>
        <textarea
          id={id}
          name="ticket"
          className="ticket-input"
          value={ticket}
          onChange={(e) => setTicket(e.target.value)}
          // A ticket is one line, so Enter means go.
          onKeyDown={(e) => e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && submit(e)}
          placeholder="blobabc…  or  beam://…"
          spellCheck={false}
          autoComplete="off"
          aria-describedby={`${id}-help`}
        />
        <p id={`${id}-help`} className="helper" role="status">
          {odd ? "That doesn’t look like a ticket. Tickets start with “blob” or “beam://”." : "Paste the ticket or link the sender gave you."}
        </p>
        <div className="flex justify-end">
          <button type="submit" className="btn btn--primary" disabled={!clean}>
            Receive
          </button>
        </div>
      </form>
    </section>
  );
}
