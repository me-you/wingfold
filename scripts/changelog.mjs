// The changes since the last version tag (git log), as a section of CHANGELOG.md:
// the first line of each commit, newest first, with its short hash.
//
//   node scripts/changelog.mjs --version 0.1.0            print the section
//   node scripts/changelog.mjs --version 0.1.0 --write    add it to the top of CHANGELOG.md
//   node scripts/changelog.mjs --since <ref>              from another starting point
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const args = process.argv.slice(2);
const opt = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const git = (...a) => execFileSync("git", a, { cwd: root, encoding: "utf8" }).trim();

const version = opt("--version") ?? "Unreleased";
let since = opt("--since");
if (!since) {
  try {
    // The latest v* tag that is not this version itself.
    since = git("describe", "--tags", "--abbrev=0", "--match", "v*", ...(version !== "Unreleased" && git("tag", "--list", `v${version}`) ? [`v${version}^`] : []));
  } catch {
    since = undefined; // no tag yet: the whole history
  }
}
const range = since ? [`${since}..HEAD`] : [];
const lines = git("log", "--no-merges", "--format=%h %s", ...range).split("\n").filter(Boolean);
const date = new Date().toISOString().slice(0, 10);
const section = `## [${version}] - ${date}\n\n${lines.map((l) => {
  const [hash, ...rest] = l.split(" ");
  return `- ${rest.join(" ")} (${hash})`;
}).join("\n") || "- No changes."}\n`;

if (args.includes("--write")) {
  const file = join(root, "CHANGELOG.md");
  const head =
    "# Changelog\n\nAll notable changes to this project are documented in this file.\nThe format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this\nproject follows [Semantic Versioning](https://semver.org/).\n\n";
  const old = existsSync(file) ? readFileSync(file, "utf8").replace(head, "") : "";
  writeFileSync(file, head + section + (old ? "\n" + old : ""));
  console.log(`added ${version} to CHANGELOG.md (${lines.length} entries)`);
} else {
  process.stdout.write(section);
}
