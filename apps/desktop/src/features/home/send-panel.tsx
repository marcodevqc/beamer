import { useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ArrowUpFromLine, FolderOpen, Files } from "lucide-react";
import { inApp, pickPaths } from "../../lib/engine";
import type { Mode } from "../../lib/settings";
import { ModePicker, TorSpeedNotice } from "../privacy/mode-picker";

type BedState = "idle" | "dragging" | "selected";

const baseName = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

export function SendPanel({ defaultMode, onShare }: { defaultMode: Mode; onShare: (paths: string[], mode: Mode) => void }) {
  const [paths, setPaths] = useState<string[]>([]);
  const [mode, setMode] = useState<Mode>(defaultMode);
  const [dragging, setDragging] = useState(false);
  const state: BedState = dragging ? "dragging" : paths.length ? "selected" : "idle";

  // Native drag and drop carries real file paths; HTML5 drops in the webview do not.
  useEffect(() => {
    if (!inApp()) return;
    const unlisten = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "enter") setDragging(true);
      else if (payload.type === "leave") setDragging(false);
      else if (payload.type === "drop") {
        setDragging(false);
        if (payload.paths.length) setPaths(payload.paths);
      }
    });
    return () => void unlisten.then((f) => f());
  }, []);

  const [pickError, setPickError] = useState<string | null>(null);
  const choose = async (kind: "files" | "folder") => {
    setPickError(null);
    try {
      const picked = await pickPaths(kind);
      if (picked.length) setPaths(picked);
    } catch (e) {
      setPickError(`The file picker failed: ${String(e)}`);
    }
  };

  return (
    <section className="panel" aria-labelledby="send-title">
      <div className="panel-head">
        <h2 id="send-title">Send</h2>
        <p className="panel-note">Read in place, never copied</p>
      </div>

      <div className="well" data-state={state}>
        {state === "selected" ? (
          <>
            <p className="well-title">
              {paths.length === 1 ? baseName(paths[0]) : `${paths.length} items ready`}
            </p>
            {paths.length > 1 && (
              <ul className="picked" aria-label="Selected items">
                {paths.slice(0, 4).map((p) => (
                  <li key={p} title={p}>{baseName(p)}</li>
                ))}
                {paths.length > 4 && <li>and {paths.length - 4} more</li>}
              </ul>
            )}
            <ModePicker legend="How to send" value={mode} onChange={setMode} />
            {mode === "anonymous" && <TorSpeedNotice />}
            <div className="flex flex-wrap justify-center gap-3">
              <button type="button" className="btn btn--primary" onClick={() => onShare(paths, mode)}>
                Start sharing
              </button>
              <button type="button" className="btn btn--text" onClick={() => setPaths([])}>
                Clear
              </button>
            </div>
          </>
        ) : (
          <>
            <span className="well-mark" aria-hidden="true"><ArrowUpFromLine size={24} strokeWidth={1.5} /></span>
            <p className="well-title">{dragging ? "Let go to add them" : "Drop files or a folder"}</p>
            <p className="well-line">Any size. Encrypted end to end, straight to the other computer.</p>
            <div className="flex flex-wrap justify-center gap-3">
              <button type="button" className="btn" onClick={() => choose("files")}>
                <Files size={16} aria-hidden="true" /> Choose files
              </button>
              <button type="button" className="btn" onClick={() => choose("folder")}>
                <FolderOpen size={16} aria-hidden="true" /> Choose folder
              </button>
            </div>
            {pickError ? (
              <p className="helper" role="alert">{pickError}</p>
            ) : (
              !inApp() && <p className="helper">File pickers work in the desktop app, not this preview.</p>
            )}
          </>
        )}
      </div>

      <div className="slot" data-level={state === "selected" ? "full" : state === "dragging" ? "half" : "empty"} aria-hidden="true">
        <span />
      </div>
    </section>
  );
}
