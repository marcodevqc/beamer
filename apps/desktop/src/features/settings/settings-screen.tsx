import { useId, useState } from "react";
import { onAndroid } from "../../lib/engine";
import { relayProblem, type Settings } from "../../lib/settings";
import { ModePicker } from "../privacy/mode-picker";

type Props = { settings: Settings; onChange: (s: Settings) => void; onClose: () => void };

export function SettingsScreen({ settings, onChange, onClose }: Props) {
  const id = useId();
  // Typed text is kept here; only a valid address (or none) reaches the saved settings.
  const [relay, setRelay] = useState(settings.relay);
  const relayError = relayProblem(relay);

  const changeRelay = (text: string) => {
    setRelay(text);
    if (!relayProblem(text)) onChange({ ...settings, relay: text.trim() });
  };

  return (
    <main className="split settings">
      <section className="panel" aria-labelledby="settings-title">
        <div className="panel-head">
          <h2 id="settings-title">Settings</h2>
          <button type="button" className="btn btn--primary" onClick={onClose} disabled={!!relayError}>Done</button>
        </div>

        <ModePicker legend="Default sending mode" value={settings.mode} onChange={(mode) => onChange({ ...settings, mode })} />

        <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={settings.directOnly}
            onChange={(e) => onChange({ ...settings, directOnly: e.target.checked })}
          />
          <span>
            Direct connections only
            <span className="helper block">
              File data never goes through a relay. If only a relay path is left, the download pauses until a direct one returns. The relay still introduces the two computers. Private and Anonymous shares can’t be received this way.
            </span>
          </span>
        </label>

        <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={settings.keepSharing}
            onChange={(e) => onChange({ ...settings, keepSharing: e.target.checked })}
          />
          <span>
            Keep sharing by default
            <span className="helper block">Off: each ticket works once. On: shares stay open until you stop them. You can still change it per share.</span>
          </span>
        </label>

        <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={settings.stripMetadata}
            onChange={(e) => onChange({ ...settings, stripMetadata: e.target.checked })}
          />
          <span>
            Remove photo metadata
            <span className="helper block">
              JPEG, PNG and WebP photos are sent without location, camera, dates and comments. The image itself is unchanged, and so is the file on this computer.
            </span>
          </span>
        </label>

        {/* Android: updates come with a new APK. */}
        {!onAndroid && <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={settings.checkUpdates}
            onChange={(e) => onChange({ ...settings, checkUpdates: e.target.checked })}
          />
          <span>
            Check for updates at start
            <span className="helper block">
              Asks GitHub for the latest release, so GitHub sees your IP address. Nothing installs until you choose it, and only a release signed with Beamer’s key.
            </span>
          </span>
        </label>}

        <div className="field field--setting">
          <label htmlFor={`${id}-relay`}>Your own relay</label>
          <input
            id={`${id}-relay`}
            className="text-input"
            type="url"
            inputMode="url"
            value={relay}
            onChange={(e) => changeRelay(e.target.value)}
            placeholder="https://relay.example.com"
            spellCheck={false}
            autoComplete="off"
            aria-invalid={!!relayError}
            aria-describedby={`${id}-relay-help`}
          />
          <p id={`${id}-relay-help`} className="helper" role={relayError ? "alert" : undefined}>
            {relayError ?? "Empty: the public n0 relays. Set: only yours, for sending and receiving. Both computers should use the same one."}
          </p>
        </div>

      </section>
    </main>
  );
}
