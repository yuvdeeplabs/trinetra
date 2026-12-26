// Updates the real app, in release mode, on Windows, Linux and macOS, with everything that can go wrong
// on the way. Needs the packages from build.mjs and the same signing key. Works only on the test's own app.
//   node desktop/test/update/e2e.mjs <folder from build.mjs>
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const packages = resolve(process.argv[2]);
const v = JSON.parse(readFileSync(join(packages, "versions.json"), "utf8"));
const [win, mac] = [process.platform === "win32", process.platform === "darwin"];
const [PRODUCT, BIN, ID] = ["TrinetraUpdateTest", "trinetra-update-test", "app.trinetra.updatetest"];
const data = join(win ? process.env.LOCALAPPDATA : mac ? join(homedir(), "Library/Application Support") : (process.env.XDG_DATA_HOME ?? join(homedir(), ".local/share")), ID);
const dir = win ? join(process.env.LOCALAPPDATA, PRODUCT) : join(homedir(), "trinetra-update-test-app");
const exe = win ? join(dir, `${BIN}.exe`) : mac ? join(dir, `${PRODUCT}.app/Contents/MacOS/${BIN}`) : join(dir, `${PRODUCT}.AppImage`);
const control = join(data, "trinetra-update-test-control");
const target = win ? "windows-x86_64" : mac ? `darwin-${process.arch === "arm64" ? "aarch64" : "x86_64"}` : "linux-x86_64";
if (existsSync(dir) || existsSync(data)) throw new Error(`already there: ${dir} or ${data}`);
const temp = mkdtempSync(join(tmpdir(), "trinetra-e2e-"));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (ok, what) => { console.log(`  ${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) { failed++; if (process.env.CI) console.log(`::error::${what}`); } };
const part = (name) => console.log(`\n${name}`);
async function until(what, secs, f) {
  let last;
  for (const end = Date.now() + secs * 1000; Date.now() < end; await sleep(100)) { try { const r = await f(); if (r) return r; } catch (e) { last = e; } }
  throw new Error(`timed out: ${what}${last ? ` (${last.message})` : ""}`);
}
const json = (f) => JSON.parse(readFileSync(f, "utf8"));
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
const hash = (f) => createHash("sha256").update(readFileSync(f)).digest("hex");

// ---- the app
let pid = 0;
const status = () => json(join(control, "status"));
/** Waits for a running copy other than `not`. */
const running = (secs = 60, not = 0) => until("the app running", secs, () => { const s = status(); if (s.pid !== not && alive(s.pid)) { pid = s.pid; return s.update; } });
function start() {
  rmSync(control, { recursive: true, force: true });
  const p = spawn(exe, [], { detached: true, stdio: "ignore" });
  p.on("error", (e) => console.log(`       could not start: ${e.message}`));
  p.unref();
  return running();
}
let id = 0;
function send(action, code = "") {
  const n = ++id;
  writeFileSync(join(control, "command.new"), JSON.stringify({ id: n, do: action, code }));
  renameSync(join(control, "command.new"), join(control, "command"));
  return n;
}
async function ask(action, code, secs = 60) {
  const n = send(action, code);
  const r = await until(`an answer to ${action}`, secs, () => existsSync(join(control, `reply-${n}`)) && json(join(control, `reply-${n}`)));
  if (r.error) throw new Error(`${action}: ${r.error}`);
  return r.ok;
}
/** Calls one of the app's commands from its own page, as the interface does. */
async function call(command, args = {}) {
  const slot = `__e2e${++id}`;
  await until("the page", 40, () => ask("page", `typeof window.__TAURI_INTERNALS__ === "object" && document.body.innerText.length > 0`));
  await ask("page", `(window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)}).then((r) => (window.${slot} = { r: r ?? null }), (e) => (window.${slot} = { e: String(e) })), 1)`);
  const a = await until(command, 30, () => ask("page", `window.${slot} ?? null`));
  if (a.e) throw new Error(`${command}: ${a.e}`);
  return a.r;
}
async function quit() {
  const p = pid;
  send("quit");
  await until("the app closing", 30, () => !alive(p));
  await sleep(500);
}
async function usable(what) {
  const s = await call("summary", { since: 0 }).then(() => true, (e) => e.message);
  check(s === true, `${what}: the app and its interface work${s === true ? "" : ` (${s})`}`);
}

// ---- installing by hand
function install(which) {
  const from = join(packages, which + v.kind);
  if (win) {
    spawnSync(from, ["/S"], { timeout: 120_000 });
  } else {
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir);
    if (mac) execFileSync("tar", ["xzf", from, "-C", dir]);
    else { copyFileSync(from, exe); chmodSync(exe, 0o755); }
  }
  return hash(exe);
}

// ---- the feed: what is announced, and how the package arrives
const PORT = 18765;
let feed = {}, mode = "ok", requests = 0;
const server = createServer((q, r) => {
  requests++;
  if (q.url === "/latest.json") return void r.end(JSON.stringify(feed));
  const body = readFileSync(join(temp, "package"));
  r.writeHead(200, { "Content-Length": body.length });
  if (mode === "ok") return void r.end(body);
  r.write(body.subarray(0, body.length / 2));
  if (mode === "cut") setTimeout(() => r.destroy(), 300);
  // "stall": the rest never comes
}).listen(PORT, "127.0.0.1");
function announce({ file = join(packages, "new" + v.kind), version = v.new, channel = v.channel, signature, damage = false } = {}) {
  const body = Buffer.from(readFileSync(file));
  if (damage) body[body.length >> 1] ^= 1;
  writeFileSync(join(temp, "package"), body);
  feed = { version, channel, platforms: { [target]: { url: `http://127.0.0.1:${PORT}/package`, signature: signature ?? readFileSync(`${file}.sig`, "utf8").trim() } } };
  mode = "ok";
}
/** A file that is genuinely signed for the new version, but isn't a package that can be installed. */
function signed(name, body) {
  const f = join(temp, name);
  writeFileSync(f, body);
  const cli = join(dirname(fileURLToPath(import.meta.url)), "../../node_modules/@tauri-apps/cli/tauri.js");
  execFileSync(process.execPath, [cli, "signer", "sign", "--app-version", v.new, f], { stdio: "pipe" });
  return f;
}
async function ready() {
  const found = await ask("check");
  if (found.phase !== "available") throw new Error(`nothing found: ${JSON.stringify(found)}`);
  const got = await ask("download", "", 180);
  if (got.phase !== "ready") throw new Error(`not downloaded: ${JSON.stringify(got)}`);
}

// ---- the user's data
const BUCKET = 300, SEEDED = 40;
const t0 = Math.floor(Date.now() / 1000 / BUCKET) * BUCKET - (SEEDED + 3) * BUCKET;
function open(name, readOnly = true) { return new DatabaseSync(join(data, name), { readOnly, timeout: 5000 }); }
function seed() {
  const db = open("history.sqlite", false);
  db.exec("begin");
  db.prepare("insert into apps(id, name, path, windows) values ('e2e-app', 'E2E app', '/e2e/app', 0)").run();
  for (let i = 0; i < SEEDED; i++) {
    const start = t0 + i * BUCKET;
    db.prepare("insert or replace into totals(start, bytes_in, bytes_out) values (?, ?, ?)").run(start, 1000 + i, 100 + i);
    db.prepare("insert into cells(start, kind, a, b, org, bytes_in, bytes_out, observed) values (?, 'as', 'e2e-app', '64500', 'E2E network', ?, ?, 0)").run(start, 1000 + i, 100 + i);
  }
  db.exec("commit");
  db.close();
}
const tables = (db) => db.prepare("select name from sqlite_master where type = 'table' and name not like 'sqlite_%' order by 1").all().map((t) => t.name);
function snapshot() {
  const db = open("history.sqlite");
  const rows = (q) => JSON.stringify(db.prepare(q).all());
  const s = {
    tables: tables(db),
    sound: db.prepare("pragma integrity_check").get().integrity_check,
    detail: rows("select start, kind, a, b, org, bytes_in, bytes_out, observed from cells where a = 'e2e-app' order by start"),
    totals: rows(`select * from totals where start >= ${t0} and start < ${t0 + SEEDED * BUCKET} order by start`),
    daily: rows("select day, kind, a, b, org, bytes_in, bytes_out from daily where a = 'e2e-app' order by day"),
    retention: rows("select value from meta where key = 'retention_hours'"),
    seen: db.prepare("select sum(bytes_in) n from daily where a = 'e2e-app'").get().n,
    detailRows: db.prepare("select count(*) n from cells where a = 'e2e-app'").get().n,
  };
  db.close();
  const others = {};
  for (const f of ["accounting.sqlite", "ai.sqlite"].filter((x) => existsSync(join(data, x)))) {
    const o = open(f);
    others[f] = { sound: o.prepare("pragma integrity_check").get().integrity_check, rows: Object.fromEntries(tables(o).map((t) => [t, o.prepare(`select count(*) n from "${t}"`).get().n])) };
    o.close();
  }
  return { ...s, others };
}
function same(before, what) {
  const now = snapshot();
  const kept = ["detail", "totals", "daily", "retention"].filter((k) => now[k] !== before[k]);
  check(now.sound === "ok" && !kept.length, `${what}: history is sound and unchanged${kept.length ? ` (differs: ${kept})` : ""}`);
  return now;
}
async function preferences(what) {
  check((await ask("page", `localStorage.getItem("trinetra.onboarded") + localStorage.getItem("trinetra.networksMode")`)) === "1list", `${what}: interface preferences kept`);
  check(json(join(data, "update.json")).autoCheck === true, `${what}: consent to the daily check kept`);
}

/** The running installer, which the updater plugin names after the app and version. */
const setupPids = () => [...spawnSync("tasklist", ["/FO", "CSV", "/NH"]).stdout.toString().matchAll(/^"(TrinetraUpdateTest-[^"]*)","(\d+)"/gm)].map((m) => m[2]);

try {
  part(`${v.channel} channel, ${target}: ${v.old} (rc.3 history format) to ${v.new}`);
  install("old");
  const first = await start();
  check(first.current === v.old && !first.unavailable, `installed ${first.current}${first.unavailable ? `: ${first.unavailable}` : ""}`);
  check(first.channel === v.channel, `follows the ${first.channel} channel`);
  check(first.autoCheck === null && requests === 0, "never asked, so no daily check and no request");
  const ai = await call("ai_status");
  check(ai.built && !ai.enabled && !ai.running, "AI observability is built in, and off until the user turns it on");
  await call("set_history_retention", { hours: 72 });
  await call("update_set_auto", { enabled: true });
  await ask("page", `(localStorage.setItem("trinetra.onboarded", "1"), localStorage.setItem("trinetra.networksMode", "list"), 1)`);
  await quit();
  seed();
  await start();
  await sleep(1500);
  const before = snapshot();
  check(!before.tables.includes("daily_rolled") && before.detailRows === SEEDED && before.seen > 0, `history in the old format: ${before.detailRows} periods, daily totals ${before.seen} bytes`);

  part("What must be refused");
  announce({ channel: v.channel === "stable" ? "preview" : "stable" });
  let r = await ask("check");
  check(r.phase === "idle" && /another release channel/.test(r.error ?? ""), `the other channel's release: ${r.error}`);
  announce({ version: "1.0.0" });
  r = await ask("check");
  check(r.phase === "upToDate", "an older version");
  announce({ damage: true });
  await ask("check");
  r = await ask("download", "", 180);
  check(r.phase === "available" && /not a genuine/.test(r.error ?? ""), `a changed package: ${r.error}`);

  part("Interrupted and cancelled downloads");
  announce();
  mode = "cut";
  await ask("check");
  r = await ask("download", "", 180);
  check(r.phase === "available" && r.error, `connection lost: ${r.error}`);
  mode = "stall";
  const download = send("download");
  await until("half of the download", 60, () => status().update.received > 0);
  await ask("cancel");
  r = (await until("the end of the download", 45, () => existsSync(join(control, `reply-${download}`)) && json(join(control, `reply-${download}`)))).ok;
  check(r?.phase === "available" && !r.error, "cancelled by the user, without an error");
  await usable("afterwards");

  part("A genuine package that can't be installed");
  announce({ file: signed("broken", "this is not a package") });
  await ready();
  const p0 = pid;
  r = await ask("install");
  check(r.phase === "ready" && /could not be installed/.test(r.error ?? "") && alive(p0), `stays open and says so: ${r.error}`);
  await usable("afterwards");
  same(before, "afterwards");

  part("Interrupted installation");
  const old = hash(exe);
  if (win) {
    // an installer that ends without installing
    announce({ file: signed("fails.exe", readFileSync(join(process.env.SystemRoot, "System32/whoami.exe"))) });
    await ready();
    let p = pid;
    send("install");
    await until("the app closing", 40, () => !alive(p));
    await sleep(3000);
    check(hash(exe) === old, "a failing installer: the old version is still there");
    r = await start();
    check(r.current === v.old, "a failing installer: the old version opens");
    same(before, "a failing installer");
  }
  if (!win) await quit();
  const fresh = win ? null : install("new");
  if (!win) install("old");
  for (const wait of win ? [0, 400, 1200] : [0, 15, 60, 150]) {
    if (!alive(pid)) await start();
    announce();
    await ready();
    const p = pid;
    send("install");
    
    if (win) {
      await until("the installer", 40, () => setupPids().length);
      await sleep(wait);
      for (const k of setupPids()) spawnSync("taskkill", ["/F", "/T", "/PID", k]);
      await until("the app closing", 40, () => !alive(p));
      await sleep(1000);
      for (const s of [status().pid].filter((x) => x !== p && alive(x))) process.kill(s);
    } else {
      await until("the installation", 20, () => !existsSync(join(control, "command")));
      await sleep(wait);
      if (alive(p)) process.kill(p, "SIGKILL");
      await sleep(1500);
      const s = status().pid; // restarted before it was killed
      if (s !== p && alive(s)) process.kill(s, "SIGKILL");
      await sleep(500);
    }
    const name = `killed ${wait} ms into the installation`;
    const now = existsSync(exe) ? hash(exe) : "missing";
    if (!win) check(now === old || now === fresh, `${name}: a complete ${now === fresh ? "new" : "old"} version is in place`);
    let opens = await start().catch(() => null);
    if (!opens && win) {
      console.log(`       ${name}: the program was half written; running the installer by hand`);
      install("new");
      opens = await start().catch(() => null);
    }
    check(opens, `${name}: ${opens?.current ?? "nothing"} opens`);
    same(before, name);
    await usable(name);
    await quit();
    install("old");
    await start();
  }

  part("The update itself");
  const atUpdate = snapshot();
  announce();
  await ready();
  const p = pid;
  const began = Date.now();
  send("install");
  r = await running(120, p);
  check(r.current === v.new, `${r.current} opened by itself after ${((Date.now() - began) / 1000).toFixed(1)} s`);
  await usable("after the update");
  const after = same(before, "after the update");
  check(after.tables.includes("daily_rolled"), "the database moved to the new format");
  const db = open("history.sqlite");
  const counted = db.prepare(`select count(*) n from daily_rolled where start >= ${t0} and start < ${t0 + SEEDED * BUCKET}`).get().n;
  db.close();
  check(counted === SEEDED, `every stored period is marked as counted: ${counted} of ${SEEDED}`);
  for (const [f, o] of Object.entries(after.others)) {
    const lost = Object.entries(atUpdate.others[f]?.rows ?? {}).filter(([t, n]) => (o.rows[t] ?? 0) < n).map(([t]) => t);
    check(o.sound === "ok" && !lost.length, `${f}: sound, no table lost rows${lost.length ? ` (${lost})` : ""} ${JSON.stringify(o.rows)}`);
  }
  await preferences("after the update");
  const h = await call("history");
  check((h.retentionHours ?? h.retention_hours) === 72, "after the update: history period kept");
  r = await ask("check");
  check(r.phase === "upToDate", "is now the newest version");
  await quit();
  await start();
  same(before, "after another restart");
  await preferences("after another restart");
  if (process.env.CI) {
    // in CI only: it opens the app's local telemetry port, which an installed Trinetra may be using
    await call("ai_set_enabled", { enabled: true, cloudAnswers: false });
    await quit();
    await start();
    const on = await call("ai_status");
    check(on.enabled && on.running && !on.cloudAnswers, "AI observability runs once the user turns it on; cloud answers stay off");
    await usable("with AI observability on");
  }
  await quit();
  const log = readFileSync(join(data, "lifecycle.log"), "utf8").trim();
  check(!/panic/.test(log) && /exit: clean/.test(log.split("\n").at(-1)), "no panic in any run, last exit clean");
} catch (e) {
  check(false, e.stack ?? e.message);
  try { console.log(readFileSync(join(control, "status"), "utf8")); } catch { /* never started */ }
} finally {
  if (existsSync(join(data, "lifecycle.log"))) console.log("\n" + readFileSync(join(data, "lifecycle.log"), "utf8"));
  server.close();
  server.closeAllConnections();
  if (pid && alive(pid)) process.kill(pid, "SIGKILL");
  await sleep(1500);
  if (win && existsSync(join(dir, "uninstall.exe"))) { spawnSync(join(dir, "uninstall.exe"), ["/S"], { timeout: 60_000 }); await sleep(3000); }
  for (const f of [dir, data, temp]) rmSync(f, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
console.log(failed ? `\n${failed} FAILED` : "\nall ok");
process.exit(failed ? 1 : 0);
