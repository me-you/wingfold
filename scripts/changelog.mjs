// CHANGELOG.md, written by hand: each pull request adds what users notice under
// "## [Unreleased]". This gives that section its version, and prints a version's
// section as the notes of its GitHub release (release.yml).
//
//   node scripts/changelog.mjs --version 0.1.0            print the section of 0.1.0
//   node scripts/changelog.mjs --version 0.1.0 --write    make [Unreleased] the section of 0.1.0
//   … --file <path>                                       another file (e2e/release.test.mjs)
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const args = process.argv.slice(2);
const opt = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const fail = (why) => {
  console.error(why);
  process.exit(1);
};

const version = opt("--version");
if (!/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(version ?? "")) fail("usage: node scripts/changelog.mjs --version <version> [--write]");
const file = opt("--file") ?? join(resolve(import.meta.dirname, ".."), "CHANGELOG.md");
const text = readFileSync(file, "utf8");

/** The section `## [name]`: where it is, its heading and what is under it. */
function section(name) {
  const start = `\n${text}`.indexOf(`\n## [${name}]`);
  if (start < 0) return null;
  const next = text.indexOf("\n## [", start + 1);
  const all = text.slice(start, next < 0 ? undefined : next + 1);
  const [heading] = all.split("\n", 1);
  return { start, heading, body: all.slice(heading.length).trim() };
}

const own = section(version);
if (args.includes("--write")) {
  if (own) fail(`CHANGELOG.md already has a section for ${version}`);
  const un = section("Unreleased");
  if (!un?.body) fail(`nothing under "## [Unreleased]" in CHANGELOG.md: write what changed for users first`);
  // (Sweden writes dates as YYYY-MM-DD: today's here, not in UTC.)
  const heading = `## [${version}] - ${new Date().toLocaleDateString("sv-SE")}`;
  writeFileSync(file, text.slice(0, un.start) + heading + text.slice(un.start + un.heading.length));
  console.log(`CHANGELOG.md: [Unreleased] is now ${heading.slice(3)}`);
} else {
  if (!own?.body) fail(`CHANGELOG.md has no section for ${version}: node scripts/changelog.mjs --version ${version} --write`);
  // One line per item: GitHub shows the line breaks of a release's notes.
  console.log(`${own.heading}\n\n${own.body.replace(/(\S)\n[ \t]*(?=[^\s\-*#])/g, "$1 ")}`);
}
