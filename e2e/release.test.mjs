// Ready to publish: every crate holds what it embeds (scripts/sync-crate-assets.mjs),
// one version everywhere (scripts/version.mjs), and the changelog script works.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { crates, publishAll, retryAfter } from "../scripts/publish-crates.mjs";
import { releaseRun } from "../scripts/release-run.mjs";

const root = resolve(import.meta.dirname, "..");
const node = (...args) => spawnSync(process.execPath, args, { cwd: root, encoding: "utf8" });

test("the crates' assets are up to date and no crate embeds a file outside itself", () => {
  const r = node("scripts/sync-crate-assets.mjs", "--check");
  assert.equal(r.status, 0, r.stderr);
  // Only crate folders (macOS leaves .DS_Store files next to them).
  for (const c of readdirSync(join(root, "crates")).filter((c) => existsSync(join(root, "crates", c, "src")))) {
    for (const f of readdirSync(join(root, "crates", c, "src"), { recursive: true }).filter((f) => f.endsWith(".rs"))) {
      const src = readFileSync(join(root, "crates", c, "src", f), "utf8");
      assert.doesNotMatch(src, /include_(str|bytes)!\("(\.\.\/){3}/, `crates/${c}/src/${f}`);
    }
  }
});

test("the runtime's copy of ByteMod's applier matches the pinned package", () => {
  const r = node("scripts/vendor-bytemod.mjs", "--check");
  assert.equal(r.status, 0, r.stderr);
});

test("one version in Cargo.toml, the npm packages and the DevTools manifest", () => {
  const r = node("scripts/version.mjs", "--check");
  assert.equal(r.status, 0, r.stderr);
  const version = r.stdout.trim().split(" ").pop();
  assert.equal(node("scripts/version.mjs", "--check", "--tag", `v${version}`).status, 0);
  const other = node("scripts/version.mjs", "--check", "--tag", "v99.0.0");
  assert.equal(other.status, 1, "a tag that is not the version stops the release");
  assert.match(other.stderr, /the tag is v99\.0\.0/);
  assert.equal(node("scripts/version.mjs", "--check", "--tag").status, 1, "no tag");
});

test("the changelog: [Unreleased] gets its version, and a version's section is the release's notes", () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-changelog-"));
  const file = join(dir, "CHANGELOG.md");
  const run = (...args) => node("scripts/changelog.mjs", "--file", file, ...args);
  const old = "## [0.1.0] - 2026-01-02\n\n- First.\n";
  try {
    writeFileSync(file, `# Changelog\n\nAbout.\n\n## [Unreleased]\n\n### Fixed\n\n- A long item\n  on two lines.\n- Another\n  - nested\n\n${old}`);
    assert.equal(run("--version", "0.2.0").status, 1, "no such section yet: the release stops");
    assert.equal(run("--version", "0.2.0", "--write").status, 0);
    const text = readFileSync(file, "utf8");
    assert.match(text, /^# Changelog\n\nAbout\.\n\n## \[0\.2\.0\] - \d{4}-\d{2}-\d{2}\n\n### Fixed\n/);
    assert.ok(text.endsWith(`  - nested\n\n${old}`), "the rest stays");
    assert.match(run("--version", "0.2.0").stdout, /^## \[0\.2\.0\] - [\d-]+\n\n### Fixed\n\n- A long item on two lines\.\n- Another\n  - nested\n$/);
    assert.equal(run("--version", "0.1.0").stdout, old);
    assert.match(run("--version", "0.2.0", "--write").stderr, /already has a section/);
    assert.match(run("--version", "0.3.0", "--write").stderr, /nothing under/);
    assert.equal(readFileSync(file, "utf8"), text);
    assert.equal(run().status, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  // The version of this repository has its section.
  const { version } = JSON.parse(readFileSync(join(root, "packages/kit/package.json"), "utf8"));
  assert.equal(node("scripts/changelog.mjs", "--version", version).status, 0, version);
});

test("the crates in the order of their dependencies, without the ones that are not published", () => {
  const names = crates().map((c) => c.name);
  assert.ok(names.includes("wingfold_cli") && names.includes("wingfold_server"));
  for (const no of ["wingfold_compiler", "kit-app-rs", "bench-rs"]) assert.ok(!names.includes(no), no);
  for (const [a, b] of [["wingfold_syntax", "wingfold_ir"], ["wingfold_ir", "wingfold_wasm"], ["wingfold_wasm", "wingfold_js"], ["wingfold_js", "wingfold_kit"], ["wingfold_kit", "wingfold_build"], ["wingfold_kit", "wingfold_cli"]]) {
    assert.ok(names.indexOf(a) < names.indexOf(b), `${a} before ${b}`);
  }
});

test("publishing the crates: waits at crates.io's limit, goes on where it stopped, stops at another error", async () => {
  const limit = "error: failed to publish\nthe remote server responded with an error (status 429 Too Many Requests): You have published too many new crates in a short period of time. Please try again after Wed, 23 Dec 2026 06:10:00 GMT or email help@crates.io to have your limit increased.";
  assert.equal(retryAfter(limit, Date.parse("2026-12-23T06:00:00Z")), 605_000);
  assert.equal(retryAfter("error: failed to verify package tarball"), null);
  // A crates.io with room for 2, then for one more after each wait; "a" is there from an earlier run.
  const there = new Set(["a"]);
  const waits = [];
  let room = 2;
  const registry = {
    published: async (c) => there.has(c.name),
    publish: async (c) => (room-- > 0 ? (there.add(c.name), { ok: true, output: "" }) : { ok: false, output: limit }),
    sleep: async (ms) => void (waits.push(ms), (room = 1)),
    log() {},
  };
  await publishAll(["a", "b", "c", "d", "e"].map((name) => ({ name, version: "0.1.0" })), registry);
  assert.deepEqual([...there], ["a", "b", "c", "d", "e"]);
  assert.equal(waits.length, 2);
  await assert.rejects(publishAll([{ name: "f", version: "0.1.0" }], { ...registry, publish: async () => ({ ok: false, output: "error: invalid token" }) }), /f 0\.1\.0 was not published\nerror: invalid token/);
});

test("a tag publishes the files of a run by hand only if it succeeded on the same commit and they are still there", async () => {
  const ok = { id: 1, head_sha: "abc", event: "workflow_dispatch", conclusion: "success" };
  const files = { 1: [{ name: "release", expired: false }], 2: [{ name: "release", expired: true }], 3: [] };
  const find = (...runs) => releaseRun("abc", async (path) => (path.includes("/artifacts") ? { artifacts: files[path.match(/runs\/(\d+)/)[1]] } : { workflow_runs: runs }));
  assert.equal(await find(ok), 1);
  assert.equal(await find(), null);
  // The newest first: one whose files are gone, or that made none, gives way to an older one.
  assert.equal(await find({ ...ok, id: 2 }, { ...ok, id: 3 }, ok), 1);
  assert.equal(await find({ ...ok, id: 2 }), null);
  for (const other of [{ head_sha: "abd" }, { event: "push" }, { conclusion: "failure" }]) assert.equal(await find({ ...ok, ...other }), null, JSON.stringify(other));
});
