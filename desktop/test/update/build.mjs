// Builds the two versions that update-e2e.mjs needs, in release mode, under a name of their own:
//   new: this source;  old: the same, but storing history in the format of v0.5.0-rc.3
// so the update between them crosses a real database schema change.
//   node desktop/test/update/build.mjs <stable|preview> <out folder>
// Signs with TAURI_SIGNING_PRIVATE_KEY; the public key is read from <out folder>/key.pub.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [channel, outArg] = process.argv.slice(2);
if (!["stable", "preview"].includes(channel) || !outArg || !process.env.TAURI_SIGNING_PRIVATE_KEY) throw new Error("usage: build.mjs <stable|preview> <out folder>, with a test signing key in the environment");
const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const root = join(desktop, "..");
const out = resolve(outArg);
mkdirSync(out, { recursive: true });
const versions = channel === "stable" ? { old: "90.0.0", new: "90.0.1" } : { old: "90.0.0-rc.1", new: "90.0.0-rc.2" };
const [bundle, folder, kind] = { win32: ["nsis", "nsis", "-setup.exe"], linux: ["appimage", "appimage", ".AppImage"], darwin: ["app", "macos", ".app.tar.gz"] }[process.platform];
const history = join(root, "src/backend/history.rs");
const current = readFileSync(history, "utf8");

function build(which) {
  const from = join(root, "target/release/bundle", folder);
  rmSync(from, { recursive: true, force: true });
  const overlay = join(out, "overlay.json");
  writeFileSync(overlay, JSON.stringify({ version: versions[which], plugins: { updater: { pubkey: readFileSync(join(out, "key.pub"), "utf8").trim() } } }));
  const configs = ["src-tauri/tauri.release.conf.json", `src-tauri/tauri.release.${channel}.conf.json`, "test/update/test.conf.json", overlay];
  execFileSync(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", "build", "--ci", "--bundles", bundle, ...configs.flatMap((c) => ["--config", c])], { cwd: desktop, stdio: "inherit" });
  for (const suffix of [kind, `${kind}.sig`]) {
    const file = readdirSync(from).find((f) => f.endsWith(suffix));
    if (!file) throw new Error(`no ${suffix} in ${from}`);
    copyFileSync(join(from, file), join(out, `${which}${suffix}`));
  }
}

build("new");
try {
  // rc.3's history store as it was, with the two methods that the app has since come to expect
  const rc3 = execFileSync("git", ["show", "v0.5.0-rc.3:src/backend/history.rs"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 24 });
  const at = "pub fn delete_all(&mut self) {";
  if (rc3.split(at).length !== 2 || rc3.includes("daily_rolled (")) throw new Error("v0.5.0-rc.3's history.rs is not what this test expects");
  writeFileSync(history, "#![allow(dead_code)]\n" + rc3.replace(at, `pub fn error(&self) -> Option<&str> {
        None
    }
    pub fn delete_all(&mut self) -> Result<(), String> {
        self.delete_all_rc3();
        Ok(())
    }
    fn delete_all_rc3(&mut self) {`));
  build("old");
} finally {
  writeFileSync(history, current);
}
writeFileSync(join(out, "versions.json"), JSON.stringify({ channel, kind, ...versions }));
