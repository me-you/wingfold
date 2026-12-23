// app/wf.json "runtimes" and --runtime: only the entries (and adapters) of those runtimes.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");

function app(wfJson) {
  const dir = mkdtempSync(join(tmpdir(), "wf-runtimes-"));
  mkdirSync(join(dir, "app/routes"), { recursive: true });
  writeFileSync(join(dir, "app/routes/+page.wf"), "<h1>hi</h1>\n");
  if (wfJson) writeFileSync(join(dir, "app/wf.json"), JSON.stringify(wfJson));
  return dir;
}
const built = (out) => ["node", "bun", "deno", "workers"].filter((r) => existsSync(join(out, "server", `${r}.js`)));
const adapters = (out) => ["node", "bun", "deno", "workers"].filter((r) => existsSync(join(out, "server/_wf/kit", `${r}.js`)));

test("without \"runtimes\": all four", () => {
  const dir = app(null);
  assert.equal(spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist")]).status, 0);
  assert.deepEqual(built(join(dir, "dist")), ["node", "bun", "deno", "workers"]);
});

test("\"runtimes\" in app/wf.json: those entries and adapters only; --runtime wins", () => {
  const dir = app({ runtimes: ["workers", "bun"] });
  const r = spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist")], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(built(join(dir, "dist")), ["bun", "workers"]);
  assert.deepEqual(adapters(join(dir, "dist")), ["bun", "workers"]);
  assert.match(r.stderr, /bun .*bun\.js {2}\/ {2}Workers: /);
  assert.doesNotMatch(r.stderr, /node\.js|deno\.js/);
  assert.equal(spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "d2"), "--runtime", "node"]).status, 0);
  assert.deepEqual(built(join(dir, "d2")), ["node"]);
});

test("a name that is not a runtime stops the build", () => {
  const dir = app({ runtimes: "nodejs" });
  const r = spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist")], { encoding: "utf8" });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /"nodejs" is not one of node, bun, deno and workers/);
});

test("--adapter vercel adds the Node adapter", () => {
  const dir = app({ runtimes: ["workers"] });
  assert.equal(spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist"), "--adapter", "vercel"], { cwd: dir }).status, 0);
  assert.ok(adapters(join(dir, "dist")).includes("node"));
});
