// Checks and update feed for official releases. No network. Used by .github/workflows/release.yml.
//   check <stable|preview> <tag>            before building: versions, configuration, and that the
//                                           signing secret is the pair of the public key in the app
//   feed <stable|preview> <tag> <notes.txt|-> <out.json> <target>=<package>...
//                                           verifies every package's .sig, then writes latest.json
//   newer <new.json> <current.json>         exit 1 unless the new feed is the same channel and newer
import { createHash, createPublicKey, verify } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const tauri = join(root, "desktop/src-tauri");
const json = (p) => JSON.parse(readFileSync(p, "utf8"));
const fail = (why) => { console.error(`release: ${why}`); process.exit(1); };

/** Minisign: algorithm (2 bytes), key id (8), then the key (32) or signature (64). */
const lines = (b64) => Buffer.from(b64, "base64").toString().split("\n").map((l) => l.trim());
function publicKey(b64) {
  const raw = Buffer.from(lines(b64)[1] ?? "", "base64");
  if (raw.length !== 42 || raw.toString("latin1", 0, 2) !== "Ed") fail("the public key (plugins.updater.pubkey) is not a minisign key");
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), raw.subarray(10)]);
  return { id: raw.subarray(2, 10), key: createPublicKey({ key: der, format: "der", type: "spki" }) };
}
function verifyPackage(file, sigB64, pub, version) {
  const [, sigLine = "", trusted = "", globalLine = ""] = lines(sigB64);
  const raw = Buffer.from(sigLine, "base64");
  if (raw.length !== 74) fail(`${file}: unreadable signature`);
  if (!raw.subarray(2, 10).equals(pub.id)) fail(`${file}: signed with another key than the one built into the app`);
  const sig = raw.subarray(10);
  const data = readFileSync(file);
  const message = raw.toString("latin1", 0, 2) === "ED" ? createHash("blake2b512").update(data).digest() : data;
  const comment = trusted.replace(/^trusted comment: /, "");
  if (!verify(null, message, pub.key, sig)) fail(`${file}: the signature doesn't match the file`);
  if (!verify(null, Buffer.concat([sig, Buffer.from(comment)]), pub.key, Buffer.from(globalLine, "base64"))) fail(`${file}: the signature's comment was changed`);
  // the app refuses a package that isn't signed for the announced version
  if (!comment.split("\t").includes(`version:${version}`)) fail(`${file}: not signed for version ${version}`);
}

function config(channel) {
  if (!["stable", "preview"].includes(channel)) fail(`unknown channel "${channel}"`);
  const common = json(join(tauri, "tauri.release.conf.json")).plugins.updater;
  const own = json(join(tauri, `tauri.release.${channel}.conf.json`));
  const u = { ...common, ...own.plugins.updater };
  const url = u.endpoints?.[0] ?? "";
  if (!own.build?.features?.includes("updater")) fail(`the ${channel} configuration doesn't enable the updater feature`);
  if (own.build.features.includes("update-test") || !own.build.features.includes("ai")) fail(`the ${channel} configuration must enable ai and updater, and nothing for tests`);
  if (u.channel !== channel || !url.endsWith(`/updates-${channel}/latest.json`)) fail(`the ${channel} configuration names another channel`);
  if (!url.startsWith("https://") || u.requireSignedVersion !== true) fail("the feed must use HTTPS and signed versions");
  if (!u.pubkey?.trim()) fail("no public signing key: set plugins.updater.pubkey in tauri.release.conf.json (docs/AUTO-UPDATE.md)");
  return { ...u, pub: publicKey(u.pubkey) };
}

function version(channel, tag) {
  const v = json(join(tauri, "tauri.conf.json")).version;
  if (tag !== `v${v}`) fail(`tag ${tag} doesn't match the app's version ${v}`);
  for (const [name, found] of [
    ["Cargo.toml", /^version = "(.+)"/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"))?.[1]],
    ["desktop/src-tauri/Cargo.toml", /^version = "(.+)"/m.exec(readFileSync(join(tauri, "Cargo.toml"), "utf8"))?.[1]],
    ["desktop/package.json", json(join(root, "desktop/package.json")).version],
  ]) if (found !== v) fail(`${name} has version ${found}, not ${v}`);
  if (channel === "stable" && v.includes("-")) fail(`${v} is a pre-release version: use the preview channel`);
  return v;
}

/** Semver order of a and b; enough for x.y.z and x.y.z-rc.n */
function compare(a, b) {
  const parse = (v) => { const [core, pre] = v.split("+")[0].split(/-(.*)/s); return [core.split(".").map(Number), pre ? pre.split(".") : null]; };
  const [[ca, pa], [cb, pb]] = [parse(a), parse(b)];
  for (let i = 0; i < 3; i++) if (ca[i] !== cb[i]) return ca[i] - cb[i];
  if (!pa || !pb) return pa ? -1 : pb ? 1 : 0;
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const [x, y] = [pa[i], pb[i]];
    if (x === undefined || y === undefined) return x === undefined ? -1 : 1;
    if (x === y) continue;
    const [nx, ny] = [/^\d+$/.test(x), /^\d+$/.test(y)];
    return nx && ny ? x - y : nx ? -1 : ny ? 1 : x < y ? -1 : 1;
  }
  return 0;
}

const [command, ...args] = process.argv.slice(2);
if (command === "check") {
  const [channel, tag] = args;
  const { pub } = config(channel);
  const v = version(channel, tag ?? "");
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY) fail("the secret TAURI_SIGNING_PRIVATE_KEY is not set (docs/AUTO-UPDATE.md)");
  // sign something: proves the secret, its password and the public key belong together
  const dir = mkdtempSync(join(tmpdir(), "trinetra-release-"));
  process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
  const probe = join(dir, "probe");
  writeFileSync(probe, "probe");
  try {
    execFileSync(process.execPath, [join(root, "desktop/node_modules/@tauri-apps/cli/tauri.js"), "signer", "sign", "--app-version", v, probe], { stdio: "pipe", timeout: 60_000 });
  } catch { fail("signing failed: check TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PASSWORD"); }
  verifyPackage(probe, readFileSync(`${probe}.sig`, "utf8"), pub, v);
  console.log(`ready: ${tag}, ${channel} channel, signing key matches`);
} else if (command === "feed") {
  const [channel, tag, notesFile, out, ...packages] = args;
  const { endpoints, pub } = config(channel);
  const v = version(channel, tag);
  if (!packages.length) fail("no packages");
  const base = endpoints[0].replace(/\/updates-\w+\/latest\.json$/, `/${tag}`);
  const platforms = {};
  for (const p of packages) {
    const at = p.indexOf("=");
    const [target, file] = [p.slice(0, at), p.slice(at + 1)];
    if (!/^(windows-x86_64|linux-x86_64|darwin-(x86_64|aarch64))$/.test(target)) fail(`unknown target in ${p}`);
    if (!existsSync(file) || !existsSync(`${file}.sig`)) fail(`${file} or its .sig is missing`);
    const signature = readFileSync(`${file}.sig`, "utf8").trim();
    verifyPackage(file, signature, pub, v);
    platforms[target] = { url: `${base}/${encodeURIComponent(basename(file))}`, signature };
  }
  const notes = notesFile === "-" ? undefined : readFileSync(notesFile, "utf8").trim();
  writeFileSync(out, JSON.stringify({ version: v, channel, notes, pub_date: new Date().toISOString(), platforms }, null, 2) + "\n");
  console.log(`${out}: ${v}, ${channel}, ${Object.keys(platforms).join(", ")}`);
} else if (command === "newer") {
  const [a, b] = args.map(json);
  if (a.channel !== b.channel) fail(`channels differ: ${a.channel}, ${b.channel}`);
  if (compare(a.version, b.version) <= 0) fail(`${a.version} is not newer than the published ${b.version}`);
  console.log(`${b.version} -> ${a.version}`);
} else fail("usage: release.mjs check|feed|newer ...");
