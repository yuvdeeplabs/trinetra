// Reading the usage records of AI programs: which are found, what is read, what is never kept.
// Shown before anything is read, and again in the settings to change the choice.
import { useState } from "react";
import { tokConsent, type TokStatus } from "../api";
import { bytes, count } from "./format";

export function SourcePicker({ status, onDone, first }: { status: TokStatus; onDone: (s: TokStatus) => void; first: boolean }) {
  const found = status.sources.filter((s) => s.detected);
  const missing = status.sources.filter((s) => !s.detected);
  const initial = () => new Set(found.filter((s) => first || s.enabled).map((s) => s.id));
  const [on, setOn] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const changed = first || found.some((s) => s.enabled !== on.has(s.id));
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      onDone(await tokConsent([...on]));
    } catch (e) {
      setError(String(e));
    }
    setBusy(false);
  };
  return (
    <div className="tk-consent">
      {found.length ? (
        <ul>
          {found.map((s) => (
            <li key={s.id}>
              <label>
                <input type="checkbox" checked={on.has(s.id)} disabled={busy} onChange={() => setOn((o) => {
                  const n = new Set(o);
                  if (!n.delete(s.id)) n.add(s.id);
                  return n;
                })} />
                <span>
                  <strong>{s.name}</strong>
                  <small className="tk-path">{s.path ?? "Folder not available"}</small>
                  <small>{count(s.files)} files, {bytes(s.bytes)}. {s.note}</small>
                </span>
              </label>
            </li>
          ))}
        </ul>
      ) : <p>No program with readable usage records was found on this computer.</p>}
      {missing.length > 0 && <p className="v2-dim">Not found: {missing.map((s) => s.name).join(", ")}.</p>}
      <dl className="tk-reads">
        <div><dt>Read and kept</dt><dd>Token counts, model, times, session and agent IDs, project folder, tool names and the paths of files read or edited.</dd></div>
        <div><dt>Never kept</dt><dd>Prompts, answers and what tools read or returned.</dd></div>
        <div><dt>Where</dt><dd>On this computer. Nothing is sent anywhere.</dd></div>
      </dl>
      {error && <p role="alert" className="tk-error">The choice was not saved. {error}</p>}
      {found.length > 0 && <button className="v2-btn tk-primary" disabled={busy || !changed || (first && !on.size)} onClick={submit}>{busy ? "Saving…" : first ? "Read the selected records" : "Save selection"}</button>}
    </div>
  );
}
