// Prepares a checkout for a rehearsal of release.yml with a throwaway key (CI only: it changes tracked
// files). Prints the tag that the release would have.
//   node desktop/test/update/rehearse.mjs <stable|preview> <key.pub>
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

if (!process.env.CI) throw new Error("only for CI");
const [channel, key] = process.argv.slice(2);
const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const edit = (file, change) => writeFileSync(join(root, file), change(readFileSync(join(root, file), "utf8")));
edit("desktop/src-tauri/tauri.release.conf.json", (t) => t.replace(/"pubkey": ".*"/, () => `"pubkey": "${readFileSync(key, "utf8").trim()}"`));
const current = JSON.parse(readFileSync(join(root, "desktop/src-tauri/tauri.conf.json"), "utf8")).version;
// a stable release has no suffix
const version = channel === "stable" ? current.split("-")[0] : current;
for (const f of ["desktop/src-tauri/tauri.conf.json", "desktop/package.json"]) edit(f, (t) => t.replace(`"version": "${current}"`, `"version": "${version}"`));
for (const f of ["Cargo.toml", "desktop/src-tauri/Cargo.toml"]) edit(f, (t) => t.replace(/^version = ".*"/m, `version = "${version}"`));
console.log(`v${version}`);
