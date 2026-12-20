import { useCallback, useEffect, useRef, useState } from "react";
import { History, Settings as SettingsIcon } from "lucide-react";
import { getNetworkStatus, inApp, onAndroid, type NetworkStatus, type What } from "./lib/engine";
import { applyAppearance } from "./lib/appearance";
import { loadSettings, saveSettings, type Mode, type Settings } from "./lib/settings";
import { SendPanel } from "./features/home/send-panel";
import { ReceivePanel } from "./features/home/receive-panel";
import { NetworkBridge } from "./features/home/network-bridge";
import { SharingScreen } from "./features/sharing/sharing-screen";
import { ReceiveFlow } from "./features/receive/receive-flow";
import { SettingsScreen } from "./features/settings/settings-screen";
import { HistoryScreen } from "./features/history/history-screen";
import { UpdateBar } from "./features/update/update-bar";

// Browser preview can't pick real files; /#sample-sharing shows the Sharing screen with sample data.
const previewShare: Share | null =
  !inApp() && location.hash === "#sample-sharing"
    ? { what: { kind: "files", paths: ["/home/you/Videos/2026-08-14_family-holiday-lisbon-sintra-cascais_full-res-4k-raw-export_FINAL-v3.mkv"], exclude: [] }, mode: "private" }
    : null;

type Share = { what: What; mode: Mode };

const STATE_LABEL = { starting: "Starting", ready: "Ready to connect", offline: "Offline" } as const;

export default function App() {
  const [status, setStatus] = useState<NetworkStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sharing, setSharing] = useState<Share | null>(previewShare);
  const [receiving, setReceiving] = useState<string | null>(null);
  const [settings, setSettings] = useState<Settings>(loadSettings);
  const [showSettings, setShowSettings] = useState(false);
  const [showHistory, setShowHistory] = useState(false);

  const fetchStatus = useCallback(() => getNetworkStatus().then(setStatus, (e) => setError(String(e))), []);
  useEffect(() => {
    fetchStatus();
  }, [fetchStatus]);
  const load = () => {
    setError(null);
    setStatus(null);
    fetchStatus();
  };

  const changeSettings = (s: Settings) => {
    setSettings(s);
    applyAppearance(s);
    saveSettings(s);
  };

  // Settings only from Home: changing them mid-transfer would mean nothing to the running one.
  const home = !sharing && !receiving;

  // A new screen takes the keyboard focus, or it would be lost with the button that opened it.
  const screen = sharing ? "sharing" : receiving ? "receiving" : showHistory ? "history" : showSettings ? "settings" : "home";
  const shown = useRef(screen);
  useEffect(() => {
    if (shown.current === screen) return;
    shown.current = screen;
    document.querySelector<HTMLElement>("main")?.focus();
  }, [screen]);

  return (
    <div className="shell">
      <header className="topbar">
        <span className="wordmark">Beamer</span>
        <div className="topbar-end">
          {/* shortcut: the network status is a fixed sample (engine.ts SAMPLE), so the app hides it rather than
              show made-up numbers; show it again once the core reports real values. */}
          {!inApp() && <p className="engine-state" aria-live="polite">
            {status ? STATE_LABEL[status.state] : error ? "Network unknown" : "Starting"}
          </p>}
          {home && !showSettings && !showHistory && (
            <button type="button" className="btn btn--icon" onClick={() => setShowHistory(true)} aria-label="History" title="History">
              <History size={18} aria-hidden="true" />
            </button>
          )}
          {home && !showSettings && !showHistory && (
            <button type="button" className="btn btn--icon" onClick={() => setShowSettings(true)} aria-label="Settings" title="Settings">
              <SettingsIcon size={18} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>
      <UpdateBar enabled={settings.checkUpdates && !onAndroid} idle={home && !showSettings && !showHistory} />

      {sharing ? (
        <SharingScreen {...sharing} net={settings} keepByDefault={settings.keepSharing} stripMetadata={settings.stripMetadata} onClose={() => setSharing(null)} />
      ) : receiving ? (
        <ReceiveFlow ticket={receiving} directOnly={settings.directOnly} net={settings} downloadDir={settings.downloadDir} onClose={() => setReceiving(null)} />
      ) : showHistory ? (
        <HistoryScreen onClose={() => setShowHistory(false)} />
      ) : showSettings ? (
        <SettingsScreen settings={settings} onChange={changeSettings} onClose={() => setShowSettings(false)} />
      ) : (
        <main className="home" tabIndex={-1}>
          <SendPanel defaultMode={settings.mode} defaultExclude={settings.exclude} onShare={(what, mode) => setSharing({ what, mode })} />
          <ReceivePanel onReceive={setReceiving} />
        </main>
      )}

      {!inApp() && <NetworkBridge status={status && { ...status, directOnly: settings.directOnly }} error={error} onRetry={load} />}
    </div>
  );
}
