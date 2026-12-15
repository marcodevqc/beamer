import { useId, useState, type FormEvent } from "react";

export function ReceivePanel({ onReceive }: { onReceive: (ticket: string) => void }) {
  const [ticket, setTicket] = useState("");
  const id = useId();
  const clean = ticket.trim().replace(/^beam:\/\//, "");

  const submit = (e: FormEvent) => {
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
          placeholder="blobabc…  or  beam://…"
          spellCheck={false}
          autoComplete="off"
          aria-describedby={`${id}-help`}
        />
        <p id={`${id}-help`} className="helper">
          Paste the ticket or link the sender gave you.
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
