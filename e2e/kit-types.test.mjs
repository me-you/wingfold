// Types of the typed client (app/$api.ts) and of endpoint() / derive() / v:
// kit-types/check.ts must compile, and each `@ts-expect-error` in it must be
// an error. With TypeScript 7 (native) and TypeScript 5.9.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
// app/$api.ts is written by the build.
const build = spawnSync(join(root, "target/debug/wingfold"), ["kit", "build", join(root, "examples/kit-app"), "--out", mkdtempSync(join(tmpdir(), "wingfold-kit-types-"))], { encoding: "utf8" });
assert.equal(build.status, 0, build.stderr);

for (const [label, tsc] of Object.entries({ "TypeScript 7": "node_modules/typescript/bin/tsc", "TypeScript 5.9": "node_modules/ts5/bin/tsc" })) {
  test(`${label}: the typed client's argument and return types, derive() locals, v's input and output types`, () => {
    const r = spawnSync(join(import.meta.dirname, tsc), ["-p", join(import.meta.dirname, "kit-types")], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stdout + r.stderr);
  });
}
