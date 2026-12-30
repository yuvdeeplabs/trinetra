// How Trinetra learns about AI use: usage records, the local gateway, and file activity.
// Each is off until it is switched on here.
import { useEffect, useState, type ReactNode } from "react";
import { useLivePoll } from "../../glance/live";
import { fileConfigure, fileStatus, gatewayApply, gatewayPreview, gatewayRestore, gatewaySet, gatewayStatus, gatewayTest, tokStatus, type ConfigChange, type FileStatus, type GatewayClient, type GatewayStatus } from "../api";
import { SourcePicker } from "../tokens/Consent";
import { count } from "../tokens/format";
import { Failed, Sources } from "../tokens/Tokens";
import "../tokens/tokens.css";
import "./settings.css";

export default function AiIntegration() {
  return (
    <div className="v2 tk st">
      <div className="v2-row v2-head"><h1 tabIndex={-1}>AI integration</h1></div>
      <Records />
      <Gateway />
      <FileActivity />
    </div>
  );
}

const State = ({ s, children }: { s: "ok" | "warn" | "off"; children: ReactNode }) => <span data-state={s}>{children}</span>;

/** Runs one action at a time and keeps its error for display. */
function useAction() {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const run = async (name: string, f: () => Promise<void>) => {
    if (busy) return;
    setBusy(name);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(String(e));
    }
    setBusy(null);
  };
  return { busy, error, run };
}

function Records() {
  const live = useLivePoll(tokStatus, [], 10_000);
  const [edit, setEdit] = useState(false);
  const st = live.value;
  return (
    <section>
      <div className="tk-head">
        <h2>Usage records</h2>
        {st && <State s={st.consent ? "ok" : "off"}>{st.consent ? (st.scanning ? `Reading ${count(st.scanned)} of ${count(st.toScan)} files` : "On") : "Off"}</State>}
      </div>
      <p className="v2-note">Some AI programs write a record or a log of every call to a folder of your account. Trinetra reads the token counts from it. No setting of those programs changes. When you stop reading a source, what was already read stays.</p>
      {live.error && <Failed what="The state can't be read." error={live.error} retry={live.refresh} />}
      {st && (!st.consent || edit) && <SourcePicker first={!st.consent} status={st} onDone={() => (setEdit(false), live.refresh())} />}
      {st?.consent && !edit && <Sources st={st} />}
      {st?.consent && <button className="v2-btn tk-self" onClick={() => setEdit(!edit)}>{edit ? "Cancel" : "Change what is read"}</button>}
    </section>
  );
}

function Gateway() {
  const live = useLivePoll(gatewayStatus, [], 5000);
  const [port, setPort] = useState<string | null>(null);
  const [tests, setTests] = useState<Record<string, { ok: boolean; text: string }>>({});
  const [change, setChange] = useState<ConfigChange | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const { busy, error, run } = useAction();
  const g = live.value;
  const n = Number(port ?? g?.port);
  const portOk = Number.isInteger(n) && n >= 1024 && n <= 65535;
  const set = (enabled: boolean) => run("set", async () => {
    await gatewaySet(enabled, n);
    setPort(null);
    live.refresh();
  });
  const name = (id: string) => g?.clients.find((c) => c.id === id)?.name ?? id;
  const client = (c: GatewayClient) => {
    const connect = c.canConnect && c.installed && !c.connected;
    return (
      <li key={c.id}>
        <div className="st-row">
          <span className="st-name"><strong>{c.name}</strong><State s={c.connected ? (g!.running ? "ok" : "warn") : "off"}>{!c.installed ? "Not installed" : c.connected ? (g!.running ? "Connected" : "Set to use the gateway, which is not running") : "Not connected"}</State></span>
          {connect && change?.client !== c.id && <button className="v2-btn" disabled={!!busy || !g!.running} title={g!.running ? undefined : "Start the gateway first"} onClick={() => run(c.id, async () => (setDone(null), setChange(await gatewayPreview(c.id))))}>Connect…</button>}
          {c.connected && <button className="v2-btn" disabled={!!busy} title="Puts the program's own settings back" onClick={() => run(c.id, async () => { await gatewayRestore(c.id); setDone(`The settings of ${c.name} are restored. Restart it to use them.`); live.refresh(); })}>Restore settings</button>}
        </div>
        {c.configPath && <small className="tk-path">{c.configPath}</small>}
        {c.note && <small>{c.note}</small>}
        {change?.client === c.id && <Preview change={change} busy={!!busy} onCancel={() => setChange(null)} onApply={() => run(c.id, async () => { await gatewayApply(c.id); setChange(null); setDone(`${name(c.id)} now uses the gateway. Restart it to take effect.`); live.refresh(); })} />}
      </li>
    );
  };
  return (
    <section>
      <div className="tk-head">
        <h2>Local gateway</h2>
        {g && <State s={g.running ? "ok" : g.enabled ? "warn" : "off"}>{g.running ? "Running" : g.enabled ? "Not running" : "Off"}</State>}
      </div>
      <p className="v2-note">Optional. A connected program sends its AI requests to Trinetra on this computer, and Trinetra passes them on to the provider. This counts calls from programs that keep no records. While the gateway is off, connected programs can't reach their provider; restore their settings first.</p>
      {live.error && <Failed what="The state can't be read." error={live.error} retry={live.refresh} />}
      {g && (
        <>
          <div className="tk-head">
            <button className={`v2-btn ${g.enabled ? "" : "tk-primary"}`} disabled={!!busy || (!g.enabled && !portOk)} onClick={() => set(!g.enabled)}>{g.enabled ? "Turn off" : "Turn on"}</button>
            <label className="tk-select">Port <input className="v2-input st-port" inputMode="numeric" value={port ?? g.port} aria-invalid={!portOk} onChange={(e) => setPort(e.target.value.trim())} /></label>
            {g.enabled && port != null && n !== g.port && <button className="v2-btn" disabled={!!busy || !portOk} onClick={() => set(true)}>Restart on port {portOk ? n : "…"}</button>}
            {!portOk && <span className="tk-error" role="alert">Enter a port from 1024 to 65535.</span>}
            {g.running && <span className="v2-dim">{g.address ?? "Address not available"} · {count(g.requests)} requests, {count(g.active)} active{g.eventsDropped ? ` · ${count(g.eventsDropped)} not recorded because of load` : ""}</span>}
          </div>
          {g.enabled && port != null && n !== g.port && g.clients.some((c) => c.connected) && <p className="v2-dim">Connected programs still use port {g.port}: restore and connect them again after the change.</p>}
          {!g.enabled && g.clients.some((c) => c.connected) && <p className="v2-warnline">Some programs are still set to use the gateway: {g.clients.filter((c) => c.connected).map((c) => c.name).join(", ")}. Restore their settings or turn the gateway on.</p>}
          {g.error && <p className="tk-error" role="alert">{g.error}</p>}
          {error && <p className="tk-error" role="alert">That did not work. {error}</p>}
          {done && <p role="status">{done}</p>}
          <h3>Programs</h3>
          <ul className="st-list">{[...g.clients].sort((a, b) => Number(b.installed) - Number(a.installed)).map(client)}</ul>
          {g.instructions.length > 0 && <Manual list={g.instructions} />}
          <h3>Providers</h3>
          <ul className="st-list">
            {g.providers.map((p) => {
              const t = tests[p.id];
              const ok = t ? t.ok : p.reachable;
              return (
                <li key={p.id}>
                  <div className="st-row">
                    <span className="st-name"><strong>{p.name}</strong><State s={ok == null ? "off" : ok ? "ok" : "warn"}>{ok == null ? "Not tested" : ok ? "Reachable" : "Not reachable"}</State><span className="v2-dim">{t?.text ?? p.detail}</span></span>
                    <button className="v2-btn" disabled={!!busy} title={`Sends one request to ${p.upstream}`} onClick={() => run(`test ${p.id}`, async () => {
                      const r = await gatewayTest(p.id).then((text) => ({ ok: true, text }), (e) => ({ ok: false, text: String(e) }));
                      setTests((x) => ({ ...x, [p.id]: r }));
                    })}>{busy === `test ${p.id}` ? "Testing…" : "Test"}</button>
                  </div>
                  <small className="tk-path">{p.upstream}</small>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}

function Manual({ list }: { list: GatewayStatus["instructions"] }) {
  const [copied, setCopied] = useState<string | null>(null);
  return (
    <details>
      <summary>Connect another program by hand</summary>
      <p className="v2-dim">Set one of these for that program only. The address contains a key of this computer: treat it like a password.</p>
      <ul className="st-list">
        {list.map((i) => (
          <li key={i.client}>
            <div className="v2-row">
              <strong>{i.client}</strong> <code>{i.setting}</code>
              <span className="v2-grow" />
              <button className="v2-btn" onClick={() => navigator.clipboard.writeText(i.value).then(() => setCopied(i.client), () => setCopied(null))}>
                {copied === i.client ? "Copied" : "Copy the address"}
              </button>
            </div>
            {i.note && <p className="v2-dim">{i.note}</p>}
          </li>
        ))}
      </ul>
    </details>
  );
}
function Preview({ change, busy, onApply, onCancel }: { change: ConfigChange; busy: boolean; onApply: () => void; onCancel: () => void }) {
  return (
    <div className="st-preview">
      <p>This change is made to <span className="tk-path">{change.path}</span>. Secrets are hidden in this view.</p>
      <pre tabIndex={0} aria-label="Changes to the settings file">{change.diff.split("\n").map((l, i) => <span key={i} data-d={/^(\+\+\+|---|@@)/.test(l) ? "at" : l[0] === "+" ? "add" : l[0] === "-" ? "del" : undefined}>{l || " "}{"\n"}</span>)}</pre>
      {change.warnings.length > 0 && <ul className="v2-warnline">{change.warnings.map((w) => <li key={w}>{w}</li>)}</ul>}
      <div className="tk-head"><button className="v2-btn tk-primary" disabled={busy} onClick={onApply}>Apply this change</button><button className="v2-btn" disabled={busy} onClick={onCancel}>Cancel</button></div>
    </div>
  );
}

const lines = (s: string) => [...new Set(s.split(/\r?\n/).map((l) => l.trim()).filter(Boolean))];
function FileActivity() {
  const live = useLivePoll(fileStatus, [], 10_000);
  const [form, setForm] = useState<{ folders: string; excluded: string; days: string } | null>(null);
  const [agree, setAgree] = useState(false);
  const { busy, error, run } = useAction();
  const f = live.value;
  useEffect(() => {
    // fill once: later answers must not overwrite what is being typed
    if (f && !form) setForm({ folders: f.folders.join("\n"), excluded: f.excluded.join("\n"), days: String(f.retentionDays) });
  }, [f, form]);
  const days = Number(form?.days);
  const daysOk = Number.isInteger(days) && days >= 1 && days <= 365;
  const folders = lines(form?.folders ?? ""), excluded = lines(form?.excluded ?? "");
  const dirty = !!f && !!form && (folders.join("\n") !== f.folders.join("\n") || excluded.join("\n") !== f.excluded.join("\n") || days !== f.retentionDays);
  const apply = (enabled: boolean) => run("files", async () => {
    // turning it off must not depend on what the form holds
    const s: FileStatus = await fileConfigure(enabled ? { enabled, folders, excluded, retentionDays: days } : { enabled, folders: f!.folders, excluded: f!.excluded, retentionDays: f!.retentionDays });
    setForm({ folders: s.folders.join("\n"), excluded: s.excluded.join("\n"), days: String(s.retentionDays) });
    setAgree(false);
    live.refresh();
  });
  const watching = f?.enabled && f.watching > 0;
  return (
    <section>
      <div className="tk-head">
        <h2>File activity</h2>
        {f && <State s={!f.enabled ? "off" : watching && !f.error ? "ok" : "warn"}>{!f.enabled ? "Off" : `Recording ${count(f.watching)} of ${count(f.folders.length)} folders`}</State>}
        {f?.enabled && <span className="v2-dim">{count(f.events)} changes stored{f.lost ? `, some missed (${count(f.lost)} ${f.lost === 1 ? "notice" : "notices"})` : ""}</span>}
      </div>
      <p className="v2-note">Records that a file in the folders below was created, changed, renamed or deleted: its name, folder and time. File contents are never read or recorded. The program is matched by time and can be wrong, unless an entry says otherwise.</p>
      {live.error && <Failed what="The state can't be read." error={live.error} retry={live.refresh} />}
      {f?.error && <p className="tk-error" role="alert">{f.error}</p>}
      <p className="v2-note">The list can have gaps, above all when many files change at once, and Windows does not always say so. What changes while recording is off, or Trinetra is closed, is not seen.</p>
      {f?.attribution && <p className="v2-dim">{f.attribution}</p>}
      {f && form && (
        <form className="st-files" onSubmit={(e) => (e.preventDefault(), apply(true))}>
          <label>Folders, one per line<textarea className="v2-input" rows={4} spellCheck={false} value={form.folders} onChange={(e) => setForm({ ...form, folders: e.target.value })} /></label>
          <label>Leave out, one name per line<textarea className="v2-input" rows={4} spellCheck={false} value={form.excluded} onChange={(e) => setForm({ ...form, excluded: e.target.value })} /></label>
          <label className="st-days">Keep for (days)<input className="v2-input" inputMode="numeric" value={form.days} aria-invalid={!daysOk} onChange={(e) => setForm({ ...form, days: e.target.value })} />{!daysOk && <span className="tk-error">Enter 1 to 365.</span>}</label>
          <div className="st-send">
            {!f.enabled && <label className="st-agree"><input type="checkbox" checked={agree} onChange={(e) => setAgree(e.target.checked)} /><span>Record the names of changed files in these folders on this computer</span></label>}
            <div className="tk-head">
              {f.enabled ? (
                <><button className="v2-btn" disabled={!!busy || !dirty || !daysOk || !folders.length}>Save changes</button><button type="button" className="v2-btn" disabled={!!busy} onClick={() => apply(false)}>Stop recording</button></>
              ) : <button className="v2-btn tk-primary" disabled={!!busy || !agree || !daysOk || !folders.length}>Start recording</button>}
              {!folders.length && <span className="v2-dim">Enter at least one folder.</span>}
            </div>
          </div>
        </form>
      )}
      {error && <p className="tk-error" role="alert">That did not work. {error}</p>}
    </section>
  );
}
