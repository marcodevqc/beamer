import { useId, useState } from "react";
import { FolderOpen } from "lucide-react";
import { onAndroid, pickPaths } from "../../lib/engine";
import { relayProblem, type Settings } from "../../lib/settings";
import { useEscape } from "../../lib/use-escape";
import { ModePicker } from "../privacy/mode-picker";
import { AppearanceSettings } from "./appearance-settings";

type Props = { settings: Settings; onChange: (s: Settings) => void; onClose: () => void };

export function SettingsScreen({ settings, onChange, onClose }: Props) {
  const id = useId();
  // Typed text is kept here; only a valid address (or none) reaches the saved settings.
  const [relay, setRelay] = useState(settings.relay);
  const [pickError, setPickError] = useState<string | null>(null);
  const relayError = relayProblem(relay);
  const change = (some: Partial<Settings>) => onChange({ ...settings, ...some });
  useEscape(relayError ? null : onClose);

  const changeRelay = (text: string) => {
    setRelay(text);
    if (!relayProblem(text)) change({ relay: text.trim() });
  };
  const chooseFolder = async () => {
    setPickError(null);
    try {
      const [dir] = await pickPaths("folder");
      if (dir) change({ downloadDir: dir });
    } catch (e) {
      setPickError(`The folder picker failed: ${String(e)}`);
    }
  };

  return (
    <main className="split settings" tabIndex={-1}>
      <section className="panel" aria-labelledby="settings-title">
        <div className="panel-head panel-head--sticky">
          <h2 id="settings-title">Settings</h2>
          <button type="button" className="btn btn--primary" onClick={onClose} disabled={!!relayError} title={relayError ? "Fix or clear the relay address first" : undefined}>Done</button>
        </div>

        <section className="settings-group" aria-labelledby={`${id}-look`}>
          <h3 id={`${id}-look`}>Appearance</h3>
          <AppearanceSettings value={settings} onChange={change} />
        </section>

        <section className="settings-group" aria-labelledby={`${id}-send`}>
          <h3 id={`${id}-send`}>Sending</h3>
          <ModePicker legend="Default sending mode" value={settings.mode} onChange={(mode) => change({ mode })} />
          <Switch label="Keep sharing by default" on={settings.keepSharing} onChange={(keepSharing) => change({ keepSharing })}>
            Off: each ticket works once. On: shares stay open until you stop them. You can still change it per share.
          </Switch>
          <Switch label="Remove photo metadata" on={settings.stripMetadata} onChange={(stripMetadata) => change({ stripMetadata })}>
            JPEG, PNG and WebP photos are sent without location, camera, dates and comments. The image itself is unchanged, and so is the file on this computer.
          </Switch>
          <div className="field">
            <label htmlFor={`${id}-exclude`}>Always leave out</label>
            <input
              id={`${id}-exclude`}
              className="text-input"
              value={settings.exclude}
              onChange={(e) => change({ exclude: e.target.value })}
              placeholder=".git, node_modules, *.tmp"
              spellCheck={false}
              autoComplete="off"
              aria-describedby={`${id}-exclude-help`}
            />
            <p id={`${id}-exclude-help`} className="helper">Names to skip inside folders, comma-separated. Each share starts with this list and you can change it there.</p>
          </div>
        </section>

        <section className="settings-group" aria-labelledby={`${id}-receive`}>
          <h3 id={`${id}-receive`}>Receiving</h3>
          {/* Android: no folder picker, and one shared Download folder. */}
          {!onAndroid && (
            <div className="field">
              <span className="field-label" id={`${id}-dir`}>Save to</span>
              <output className="ticket-text" aria-labelledby={`${id}-dir`}>{settings.downloadDir || "The system’s Downloads folder"}</output>
              <div className="flex flex-wrap gap-3">
                <button type="button" className="btn" onClick={chooseFolder}><FolderOpen size={16} aria-hidden="true" /> Choose folder</button>
                {settings.downloadDir && <button type="button" className="btn btn--text" onClick={() => change({ downloadDir: "" })}>Use Downloads</button>}
              </div>
              {pickError && <p className="helper" role="alert">{pickError}</p>}
            </div>
          )}
          <Switch label="Direct connections only" on={settings.directOnly} onChange={(directOnly) => change({ directOnly })}>
            File data never goes through a relay. If only a relay path is left, the download pauses until a direct one returns. The relay still introduces the two computers. Private and Anonymous shares can’t be received this way.
          </Switch>
        </section>

        <section className="settings-group" aria-labelledby={`${id}-net`}>
          <h3 id={`${id}-net`}>Network{!onAndroid && " and updates"}</h3>
          <div className="field">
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
          {/* Android: updates come with a new APK. */}
          {!onAndroid && (
            <Switch label="Check for updates at start" on={settings.checkUpdates} onChange={(checkUpdates) => change({ checkUpdates })}>
              Asks GitHub for the latest release, so GitHub sees your IP address. Nothing installs until you choose it, and only a release signed with Beamer’s key.
            </Switch>
          )}
        </section>
      </section>
    </main>
  );
}

function Switch({ label, on, onChange, children }: { label: string; on: boolean; onChange: (on: boolean) => void; children: string }) {
  const id = useId();
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={on} onChange={(e) => onChange(e.target.checked)} aria-labelledby={`${id}-l`} aria-describedby={`${id}-h`} />
      <span>
        <span id={`${id}-l`}>{label}</span>
        <span id={`${id}-h`} className="helper block">{children}</span>
      </span>
    </label>
  );
}
