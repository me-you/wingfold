// Builds examples/Ledger.wf for Workers (--wasm-load import), runs it in
// workerd through wrangler, and checks that its engine gives exactly the same
// values as the same .wasm loaded in Node (--wasm-load fetch, file: URL).
import { execFileSync } from "node:child_process";
import { rmSync } from "node:fs";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";
import { unstable_startWorker } from "wrangler";
import { run } from "./sequence.js";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const wf = join(root, "target/debug/wingfold");
const src = join(root, "examples/Ledger.wf");
const runtimeFromDist = "../../../packages/runtime/src/index.ts";
for (const [dir, mode] of [["dist", "import"], ["dist-node", "fetch"]]) {
  rmSync(join(here, dir), { recursive: true, force: true });
  execFileSync(wf, ["build", src, "--out", join(here, dir), "--runtime", runtimeFromDist, "--wasm", "--wasm-load", mode], { stdio: "pipe" });
}

// Node: same compiled module, loaded from the .wasm file.
await import(join(here, "dist-node/Ledger.js"));
const { wasm_modules } = await import(join(root, "packages/runtime/src/engine.ts"));
const expected = run([...wasm_modules].at(-1));

const worker = await unstable_startWorker({ config: join(here, "wrangler.toml"), dev: { server: { port: 0 }, inspector: false } });
try {
  const res = await worker.fetch("http://example.com/");
  const text = await res.text();
  assert.equal(res.status, 200, text);
  const { samples } = JSON.parse(text);
  assert.deepEqual(samples, expected);
  console.log(`workerd: Ledger.wasm loaded with import; all ${samples.length} reads match Node (${samples[0].length} values × ${samples.length})`);
} finally {
  await worker.dispose();
}
