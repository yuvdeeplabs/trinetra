// Upgrade test on real data (Windows): installs an older build, uses it, lets it update itself through
// its own interface commands, then checks that history, accounting, resource history and preferences
// are still there. Run it on builds with their own name and identifier, never on the installed app:
// see "Upgrade test" in docs/AUTO-UPDATE.md.
//   node desktop/test/upgrade.mjs <old-setup.exe> <feed folder with latest.json> <product> <identifier> <exe name> [seconds of use]
import { spawn, spawnSync } from "node:child_process";
import { createSocket } from "node:dgram";
import { createServer } from "node:http";
import { existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";

const [setup, feed, product, identifier, exeName, seconds = "75"] = process.argv.slice(2);
if (!exeName || product === "Trinetra" || identifier === "app.trinetra.desktop") throw new Error("needs a build with its own name and identifier");
const local = process.env.LOCALAPPDATA;
const [dir, data] = [join(local, product), join(local, identifier)];
const exe = join(dir, exeName);
const CDP = 9344;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (ok, what) => { console.log(`  ${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) failed++; };
const until = async (what, secs, f) => {
  for (const end = Date.now() + secs * 1000; Date.now() < end; await sleep(300)) { const v = await Promise.resolve().then(f).catch(() => null); if (v) return v; }
  throw new Error(`timed out: ${what}`);
};
const installed = () => /DisplayVersion\s+REG_SZ\s+(\S+)/.exec(spawnSync("reg", ["query", `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${product}`]).stdout.toString())?.[1];
const pids = () => [...spawnSync("tasklist", ["/FI", `IMAGENAME eq ${exeName}`, "/FO", "CSV", "/NH"]).stdout.toString().matchAll(/^"[^"]+","(\d+)"/gm)].map((m) => m[1]);
const launch = () => spawn(exe, [], { detached: true, stdio: "ignore", env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${CDP} --remote-allow-origins=*` } }).unref();
/** Runs an expression in the app's main page. */
async function page(expression) {
  const targets = await (await fetch(`http://127.0.0.1:${CDP}/json`)).json();
  const ws = new WebSocket(targets.find((t) => t.type === "page" && !t.url.includes("#/")).webSocketDebuggerUrl);
  try {
    return await new Promise((resolve, reject) => {
      setTimeout(() => reject(new Error("page timed out")), 30_000).unref();
      ws.onerror = () => reject(new Error("no page"));
      ws.onclose = () => reject(new Error("page closed"));
      ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
      ws.onmessage = (m) => { const r = JSON.parse(m.data).result; if (r?.exceptionDetails) reject(new Error(JSON.stringify(r.exceptionDetails.exception?.value ?? r.exceptionDetails.text))); else resolve(r?.result?.value); };
    });
  } finally { ws.onclose = null; ws.close(); }
}
const call = (cmd, args = {}) => page(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);
/** Every row of every table, and SQLite's own integrity check. */
function read(name) {
  const db = new DatabaseSync(join(data, name), { readOnly: true, timeout: 3000 });
  try {
    const tables = db.prepare("select name from sqlite_master where type='table' and name not like 'sqlite_%' order by 1").all().map((t) => t.name);
    return { sound: db.prepare("pragma integrity_check").get().integrity_check === "ok", schema: db.prepare("pragma user_version").get().user_version,
      rows: Object.fromEntries(tables.map((t) => { const s = db.prepare(`select * from "${t}"`); s.setReadBigInts(true); return [t, s.all().map((r) => JSON.stringify(r, (_, v) => (typeof v === "bigint" ? `${v}` : v)))]; })) };
  } finally { db.close(); }
}
/** Records full packets, but only those this test sends: numbered datagrams to a documentation address (RFC 5737). */
const PORT = 18766;
async function record() {
  await call("lab_set_capture_filter", { filter: `udp port ${PORT}` });
  await call("lab_set_mode", { mode: "full", consent: true, limits: null });
}
async function send(tag, n) {
  const s = createSocket("udp4");
  for (let i = 0; i < n; i++) { await new Promise((r) => s.send(`trinetra-test ${tag} ${i};`, PORT, "192.0.2.1", r)); if (i % 20 === 19) await sleep(5); }
  s.close();
  await sleep(300); // the capture driver hands packets over in batches
}
/** Which of the numbered datagrams are in the capture files, and whether each file ends after a whole packet. */
function recordedPackets(tag) {
  const found = new Set(); let whole = true;
  const folder = join(data, "captures");
  for (const f of existsSync(folder) ? readdirSync(folder).filter((x) => x.endsWith(".pcap")) : []) {
    const b = readFileSync(join(folder, f)); let at = 24;
    while (at + 16 <= b.length) at += 16 + b.readUInt32LE(at + 8);
    whole &&= at === b.length;
    for (const m of b.toString("latin1").matchAll(new RegExp(`trinetra-test ${tag} (\\d+);`, "g"))) found.add(m[1]);
  }
  return { n: found.size, whole };
}
/** What Windows sends every window at sign-out and shutdown (WM_ENDSESSION), to this test's process only. */
const endSession = (pid) => spawnSync("powershell", ["-NoProfile", "-Command", `
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class W {
 delegate bool P(IntPtr h, IntPtr l); [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll")] static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint t, out IntPtr r);
 public static void End(uint pid) { EnumWindows((h, l) => { uint p; IntPtr r; GetWindowThreadProcessId(h, out p); if (p == pid) SendMessageTimeout(h, 0x16, (IntPtr)1, IntPtr.Zero, 2, 8000, out r); return true; }, IntPtr.Zero); } }'
[W]::End(${Number(pid)})`], { timeout: 60_000 });
const DBS = ["history.sqlite", "accounting.sqlite", "ai.sqlite"];

if (existsSync(dir) || existsSync(data)) throw new Error(`already there: ${dir} or ${data}`);
const others = () => spawnSync("tasklist", ["/FI", "IMAGENAME eq trinetra.exe", "/FO", "CSV", "/NH"]).stdout.toString().match(/","(\d+)"/)?.[1];
const other = others();
const server = createServer((q, r) => { const f = join(feed, basename(decodeURIComponent(q.url))); existsSync(f) ? r.end(readFileSync(f)) : r.writeHead(404).end(); }).listen(18765, "127.0.0.1");
try {
  spawnSync(setup, ["/S"], { timeout: 60_000 });
  const old = installed();
  console.log(`installed ${old}`);
  launch();
  await until("first start", 40, () => call("summary", { since: 0 }));
  await page(`localStorage.setItem("trinetra.onboarded","1"); localStorage.setItem("trinetra.networksMode","list")`);
  await call("set_history_retention", { hours: 72 });
  await call("update_set_auto", { enabled: true });
  console.log(`using it for ${seconds} s`);
  await sleep(Number(seconds) * 1000);
  const found = await call("update_check");
  check(found.phase === "available", `finds ${found.version ?? found.error}`);
  const got = await call("update_download");
  check(got.phase === "ready", `downloads and verifies${got.error ? `: ${got.error}` : ""}`);
  await record();
  await send("update", 200);
  const before = Object.fromEntries(DBS.map((d) => [d, read(d)]));
  const files = Object.fromEntries(["update.json", "glance.json", "ai.json"].filter((f) => existsSync(join(data, f))).map((f) => [f, readFileSync(join(data, f), "utf8")]));
  const oldPid = pids()[0];
  const t = Date.now();
  await call("update_install").catch(() => {});
  await until("the new version", 60, () => installed() === got.version && pids().length && !pids().includes(oldPid));
  console.log(`updated and reopened in ${((Date.now() - t) / 1000).toFixed(1)} s`);
  await sleep(5000);
  const log = readFileSync(join(data, "lifecycle.log"), "utf8");
  check(/exit: clean \(installing an update\)/.test(log) && !/UNCLEAN|panic/.test(log), "the old version saved and exited cleanly");
  console.log(log.trim().replace(/^/gm, "       "));
  const kept = recordedPackets("update");
  check(kept.n === 200 && kept.whole, `packet recording finalized before the update: ${kept.n} of 200 packets, whole: ${kept.whole}`);
  for (const d of DBS) {
    const [b, a] = [before[d], read(d)];
    check(a.sound, `${d}: sound, schema ${b.schema} -> ${a.schema}`);
    for (const [table, rows] of Object.entries(b.rows)) {
      const now = new Set(a.rows[table] ?? []);
      const gone = rows.filter((r) => !now.has(r)).length;
      // rows of the current interval and counters are still being updated
      check((a.rows[table]?.length ?? 0) >= rows.length, `${d} ${table}: ${rows.length} rows before, ${a.rows[table]?.length ?? 0} after, ${gone} updated`);
    }
  }
  for (const [f, text] of Object.entries(files)) check(JSON.stringify(JSON.parse(readFileSync(join(data, f), "utf8"))) === JSON.stringify(JSON.parse(text)), `${f} unchanged`);
  // the new version runs without the test's debugging port: reopen it with one to read the interface's storage
  for (const p of pids()) spawnSync("taskkill", ["/F", "/T", "/PID", p]);
  await sleep(1500);
  launch();
  const s = await until("reopening", 40, () => call("update_status"));
  check(s.current === got.version && s.autoCheck === true, `runs ${s.current}, daily check still agreed to`);
  check((await page(`localStorage.getItem("trinetra.onboarded")+localStorage.getItem("trinetra.networksMode")`)) === "1list", "interface preferences kept");
  const h = await call("history");
  check((h.retentionHours ?? h.retention_hours) === 72, "history period kept");
  await record();
  await send("signout", 200);
  endSession(pids()[0]);
  await until("the end of the session", 20, () => !pids().length);
  const end = recordedPackets("signout");
  check(end.n === 200 && end.whole, `packet recording finalized at sign-out: ${end.n} of 200 packets, whole: ${end.whole}`);
  check(/exit: clean \(ended by the system/.test(readFileSync(join(data, "lifecycle.log"), "utf8").trim().split("\n").at(-1)), "sign-out is a clean exit");
} catch (e) { check(false, e.message); }
finally {
  server.close();
  for (const p of pids()) spawnSync("taskkill", ["/F", "/T", "/PID", p]);
  await sleep(1500);
  if (existsSync(join(dir, "uninstall.exe"))) { spawnSync(join(dir, "uninstall.exe"), ["/S"], { timeout: 30_000 }); await sleep(3000); }
  rmSync(data, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
  check(!existsSync(dir) && !installed(), "uninstalled");
  check(others() === other, "the installed Trinetra was left alone");
}
console.log(failed ? `${failed} FAILED` : "all ok");
process.exit(failed ? 1 : 0);
