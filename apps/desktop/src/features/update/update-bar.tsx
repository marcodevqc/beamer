import { useEffect, useState } from "react";
import { inApp } from "../../lib/engine";

interface Found {
  version: string;
  /** Downloads, checks the signature, installs and restarts. */
  install: (onProgress: (pct: number | null) => void) => Promise<void>;
}

async function findUpdate(): Promise<Found | null> {
  // Preview: /#sample-update shows the bar.
  if (!inApp()) return location.hash === "#sample-update" ? { version: "0.2.0", install: () => new Promise(() => {}) } : null;
  const [{ check }, { relaunch }] = await Promise.all([import("@tauri-apps/plugin-updater"), import("@tauri-apps/plugin-process")]);
  const update = await check();
  if (!update) return null;
  return {
    version: update.version,
    install: async (onProgress) => {
      let total = 0;
      let got = 0;
      await update.downloadAndInstall((e) => {
        if (e.event === "Started") total = e.data.contentLength ?? 0;
        if (e.event === "Progress") got += e.data.chunkLength;
        onProgress(total ? Math.min(100, Math.round((got / total) * 100)) : null);
      });
      await relaunch();
    },
  };
}

/** T30: offers a new version once per start; nothing installs without a click. Always renders its grid row. */
export function UpdateBar({ enabled, idle }: { enabled: boolean; idle: boolean }) {
  const [found, setFound] = useState<Found | null>(null);
  const [later, setLater] = useState(false);
  const [progress, setProgress] = useState<number | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!enabled) return;
    let live = true;
    // A failed check (offline, GitHub down) just means no offer this time.
    findUpdate().then((f) => live && setFound(f), () => {});
    return () => {
      live = false;
    };
  }, [enabled]);

  const install = () => {
    if (!found) return;
    setError(null);
    setProgress(null);
    found.install(setProgress).catch((e) => {
      setProgress(undefined);
      setError(String(e));
    });
  };

  // Only offered on Home: installing restarts the app, which would end a transfer.
  const show = found && !later && (idle || progress !== undefined);
  return (
    <div className="update-slot">
      {show && (
        <div className="update-bar" role="status">
          <p>
            <strong>Beamer {found.version}</strong> is available.
            <span className="helper">
              {error ? `Couldn’t install: ${error}` : progress === undefined ? " Checked against the release signing key before it installs." : ` Downloading${progress === null ? "…" : ` ${progress}%`}. Beamer restarts when it’s done.`}
            </span>
          </p>
          {progress === undefined && (
            <div className="flex flex-wrap gap-3">
              <button type="button" className="btn btn--primary" onClick={install}>Install and restart</button>
              <button type="button" className="btn" onClick={() => setLater(true)}>Later</button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
