import { useEffect, useId, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ArrowUpFromLine, FolderOpen, Files, MessageSquareText, X } from "lucide-react";
import { MAX_TEXT_BYTES, inApp, onAndroid, onLaunchPaths, pickPaths, type What } from "../../lib/engine";
import { baseName, human, plural } from "../../lib/format";
import type { Mode } from "../../lib/settings";
import { MidName } from "../../components/mid-name";
import { ModePicker, TorSpeedNotice } from "../privacy/mode-picker";

type BedState = "idle" | "dragging" | "selected" | "text";

const SHOWN = 100;

export function SendPanel({ defaultMode, defaultExclude, onShare }: { defaultMode: Mode; defaultExclude: string; onShare: (what: What, mode: Mode) => void }) {
  const [paths, setPaths] = useState<string[]>([]);
  // null: not writing a message.
  const [text, setText] = useState<string | null>(null);
  const [exclude, setExclude] = useState(defaultExclude);
  const excludeId = useId();
  const [mode, setMode] = useState<Mode>(defaultMode);
  const [dragging, setDragging] = useState(false);
  const state: BedState = dragging ? "dragging" : paths.length ? "selected" : text !== null ? "text" : "idle";
  const textId = useId();
  const textBytes = text === null ? 0 : new TextEncoder().encode(text).length;
  const tooLong = textBytes > MAX_TEXT_BYTES;

  // Adds to the selection. A message being written stays, and comes back when the selection is cleared.
  const add = (more: string[]) => setPaths((p) => [...new Set([...p, ...more])]);

  // Native drag and drop carries real file paths; HTML5 drops in the webview do not.
  useEffect(() => {
    if (!inApp()) return;
    const unlisten = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "enter") setDragging(true);
      else if (payload.type === "leave") setDragging(false);
      else if (payload.type === "drop") {
        setDragging(false);
        add(payload.paths);
      }
    });
    return () => void unlisten.then((f) => f());
  }, []);

  // Each "Send with Beamer" launch adds to the selection (Windows starts one per selected file).
  useEffect(
    () =>
      onLaunchPaths(add),
    [],
  );

  const [pickError, setPickError] = useState<string | null>(null);
  const choose = async (kind: "files" | "folder") => {
    setPickError(null);
    try {
      const picked = await pickPaths(kind);
      add(picked);
    } catch (e) {
      setPickError(`The file picker failed: ${String(e)}`);
    }
  };

  return (
    <section className="panel" aria-labelledby="send-title">
      <div className="panel-head">
        <h2 id="send-title">Send</h2>
        <p className="panel-note">{onAndroid ? "Copied once, then sent" : "Read in place, never copied"}</p>
      </div>

      <div className="well" data-state={state}>
        {state === "selected" ? (
          <>
            <div className="well-scroll">
            <p className="well-title" title={paths.length === 1 ? paths[0] : undefined}>
              {paths.length === 1 ? baseName(paths[0]) : `${plural(paths.length, "item")} ready`}
            </p>
            {paths.length > 1 && (
              <ul className="picked picked--scroll" aria-label="Selected items">
                {paths.slice(0, SHOWN).map((p) => (
                  <li key={p} title={p}>
                    <MidName name={baseName(p)} />
                    <button type="button" className="btn btn--icon" aria-label={`Remove ${baseName(p)}`} title="Remove" onClick={() => setPaths((all) => all.filter((x) => x !== p))}>
                      <X size={14} aria-hidden="true" />
                    </button>
                  </li>
                ))}
                {paths.length > SHOWN && <li>and {(paths.length - SHOWN).toLocaleString()} more</li>}
              </ul>
            )}
            <div className="flex flex-wrap justify-center gap-3">
              <button type="button" className="btn" onClick={() => choose("files")}><Files size={16} aria-hidden="true" /> Add files</button>
              {!onAndroid && <button type="button" className="btn" onClick={() => choose("folder")}><FolderOpen size={16} aria-hidden="true" /> Add folder</button>}
            </div>
            {pickError && <p className="helper" role="alert">{pickError}</p>}
            <details className="skipped w-full text-left">
              <summary>Leave some out{exclude.trim() && `: ${exclude.trim()}`}</summary>
              <div className="field mt-2">
              <label className="field-label" htmlFor={excludeId}>Names to leave out</label>
              <input
                id={excludeId}
                className="text-input"
                value={exclude}
                onChange={(e) => setExclude(e.target.value)}
                placeholder=".git, node_modules, *.tmp"
                aria-describedby={`${excludeId}-help`}
                spellCheck={false}
                autoComplete="off"
              />
              <p className="helper" id={`${excludeId}-help`}>Files or folders inside what you picked, comma-separated. *.tmp matches by ending.</p>
              </div>
            </details>
            <ModePicker legend="How to send" value={mode} onChange={setMode} />
            {mode === "anonymous" && <TorSpeedNotice />}
            </div>
            <div className="flex flex-wrap justify-center gap-3">
              <button
                type="button"
                className="btn btn--primary"
                onClick={() => onShare({ kind: "files", paths, exclude: exclude.split(",").map((s) => s.trim()).filter(Boolean) }, mode)}
              >
                Start sharing
              </button>
              <button type="button" className="btn btn--text" onClick={() => setPaths([])}>
                Clear
              </button>
            </div>
          </>
        ) : state === "text" ? (
          <>
            <div className="well-scroll">
            <div className="field w-full">
              <label className="field-label" htmlFor={textId}>Message</label>
              <textarea
                id={textId}
                className="message-input"
                value={text ?? ""}
                onChange={(e) => setText(e.target.value)}
                placeholder="A link, a password, a note…"
                aria-invalid={tooLong || undefined}
                aria-describedby={`${textId}-help`}
                autoFocus
                spellCheck={false}
              />
              <p className="helper" id={`${textId}-help`} role={tooLong ? "alert" : undefined}>
                {tooLong
                  ? `Too long: ${human(textBytes)}, the limit is ${human(MAX_TEXT_BYTES)}. Send it as a file instead.`
                  : "The receiver reads it with the offer. Nothing is saved to their disk."}
              </p>
            </div>
            <ModePicker legend="How to send" value={mode} onChange={setMode} />
            {mode === "anonymous" && <TorSpeedNotice />}
            </div>
            <div className="flex flex-wrap justify-center gap-3">
              <button
                type="button"
                className="btn btn--primary"
                disabled={!text?.trim() || tooLong}
                onClick={() => text && onShare({ kind: "text", text }, mode)}
              >
                Start sharing
              </button>
              <button type="button" className="btn btn--text" onClick={() => setText(null)}>
                Cancel
              </button>
            </div>
          </>
        ) : (
          <>
            <span className="well-mark" aria-hidden="true"><ArrowUpFromLine size={24} strokeWidth={1.5} /></span>
            <p className="well-title">{dragging ? "Let go to add them" : onAndroid ? "Send files" : "Drop files or a folder"}</p>
            <p className="well-line">Any size. Encrypted end to end, straight to the other device.</p>
            <div className="flex flex-wrap justify-center gap-3">
              <button type="button" className="btn" onClick={() => choose("files")}>
                <Files size={16} aria-hidden="true" /> Choose files
              </button>
              {!onAndroid && (
                <button type="button" className="btn" onClick={() => choose("folder")}>
                  <FolderOpen size={16} aria-hidden="true" /> Choose folder
                </button>
              )}
              <button type="button" className="btn" onClick={() => setText("")}>
                <MessageSquareText size={16} aria-hidden="true" /> Send text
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

      <div className="slot" data-level={state === "selected" || (state === "text" && text?.trim()) ? "full" : state === "dragging" ? "half" : "empty"} aria-hidden="true">
        <span />
      </div>
    </section>
  );
}
