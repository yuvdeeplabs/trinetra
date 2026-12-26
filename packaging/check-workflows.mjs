// Fails if a workflow other than the two release workflows could publish anything, or if those two
// could start by themselves. Run by updater-ci.yml; needs no network.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = join(dirname(fileURLToPath(import.meta.url)), "../.github/workflows");
const RELEASE = { "release.yml": ["workflow_dispatch"], "release-feed.yml": ["release", "workflow_dispatch"] };
const problems = [];
for (const file of readdirSync(dir).filter((f) => /\.ya?ml$/.test(f))) {
  const text = readFileSync(join(dir, file), "utf8").replace(/\r/g, "").replace(/^\s*#.*$/gm, "");
  const problem = (what) => problems.push(`${file}: ${what}`);
  const triggers = [...(/^on:\n((?: .*\n|\n)+)/m.exec(text)?.[1] ?? "").matchAll(/^ {2}(\w+):/gm)].map((m) => m[1]);
  if (!triggers.length) problem("triggers not readable");
  if (/pull_request_target|workflow_run/.test(text)) problem("runs other people's changes with this repository's rights");
  if (RELEASE[file]) {
    if (triggers.some((t) => !RELEASE[file].includes(t))) problem(`starts on ${triggers}`);
    continue;
  }
  // everything not listed at the top level is then denied to every job
  if (!/^permissions:\n {2}contents: read\n(?! )/m.test(text)) problem("the top level must grant exactly contents: read");
  if (/^[ \t]+permissions:/m.test(text)) problem("a job changes its permissions");
  if (/:\s*write\b|write-all/.test(text)) problem("has a write permission");
  if (/secrets\s*[.[]|github\.token|GITHUB_TOKEN|GH_TOKEN/.test(text)) problem("uses a secret or the repository token");
  if (/^[ \t]+environment:/m.test(text)) problem("uses a protected environment");
  if (/gh (release|api)|action-gh-release|create-release|tauri-action|git push/.test(text)) problem("has a publishing command");
}
if (problems.length) { for (const p of problems) console.log(`::error::${p}`); process.exit(1); }
console.log("only release.yml and release-feed.yml can publish, and neither starts on a push");
