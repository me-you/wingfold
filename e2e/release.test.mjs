// Ready to publish: every crate holds what it embeds (scripts/sync-crate-assets.mjs),
// one version everywhere (scripts/version.mjs), and the changelog script works.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { crates, publishAll, retryAfter } from "../scripts/publish-crates.mjs";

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

// It needs two commits before HEAD (a new repository or a shallow clone has fewer).
const commits = (() => {
  try {
    return Number(execFileSync("git", ["rev-list", "--count", "HEAD"], { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }));
  } catch {
    return 0;
  }
})();

test("the changelog: one line per commit with its hash", { skip: commits < 3 && "fewer than 3 commits" }, () => {
  const r = node("scripts/changelog.mjs", "--version", "9.9.9", "--since", "HEAD~2");
  assert.equal(r.status, 0, r.stderr);
  const lines = r.stdout.trim().split("\n");
  assert.match(lines[0], /^## \[9\.9\.9\] - \d{4}-\d{2}-\d{2}$/);
  // (CI checks a pull request out as a merge commit, which the changelog leaves out.)
  const subject = execFileSync("git", ["log", "-1", "--no-merges", "--format=%s"], { cwd: root, encoding: "utf8" }).trim();
  const hash = execFileSync("git", ["log", "-1", "--no-merges", "--format=%h"], { cwd: root, encoding: "utf8" }).trim();
  assert.equal(lines[2], `- ${subject} (${hash})`);
  // (Two on a branch; of a merge commit, every commit it brought in.)
  const count = Number(execFileSync("git", ["rev-list", "--count", "--no-merges", "HEAD~2..HEAD"], { cwd: root, encoding: "utf8" }));
  assert.equal(lines.length, 2 + count);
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
