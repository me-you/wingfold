// What WASM costs before it is fast: output size and load time per component.
// Usage: node cost.mjs  (compiles examples/*.wf with --static-js and --wasm)
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";

const root = resolve(import.meta.dirname, "../..");
const wf = process.env.WF_BIN ?? join(root, "target/release/wingfold");
const examples = readdirSync(join(root, "examples")).filter((f) => f.endsWith(".wf"));
const out = {};
for (const engine of ["static-js", "wasm"]) {
  const dir = mkdtempSync(join(tmpdir(), `wf-cost-${engine}-`));
  execFileSync(wf, ["build", ...examples.map((f) => join(root, "examples", f)), join(root, "examples/todos.wf.ts"), "--out", dir, "--runtime", "/rt.js", `--${engine}`], { stdio: "pipe" });
  out[engine] = dir;
}
const size = (b) => ({ raw: b.length, gzip: gzipSync(b, { level: 9 }).length, br: brotliCompressSync(b).length });
const rows = [];
const total = { js: { raw: 0, gzip: 0, br: 0 }, wjs: { raw: 0, gzip: 0, br: 0 }, wasm: { raw: 0, gzip: 0, br: 0 } };
let compileUs = 0, instUs = 0, nWasm = 0;
for (const f of examples) {
  const name = f.replace(/\.wf$/, "");
  const js = size(readFileSync(join(out["static-js"], name + ".js")));
  const wjs = size(readFileSync(join(out.wasm, name + ".js")));
  let wasm = { raw: 0, gzip: 0, br: 0 };
  let c = 0, i = 0;
  try {
    const bytes = readFileSync(join(out.wasm, name + ".wasm"));
    wasm = size(bytes);
    // Fresh compile each time (no code cache): the median of 9.
    const times = [];
    for (let k = 0; k < 9; k++) {
      const t0 = performance.now();
      const m = new WebAssembly.Module(bytes);
      const t1 = performance.now();
      times.push([t1 - t0, m]);
    }
    times.sort((a, b) => a[0] - b[0]);
    c = times[4][0] * 1000;
    const m = times[4][1];
    const imports = {};
    for (const imp of WebAssembly.Module.imports(m)) {
      (imports[imp.module] ??= {})[imp.name] = imp.kind === "function" ? () => 0 : imp.kind === "memory" ? new WebAssembly.Memory({ initial: 1 }) : imp.kind === "global" ? new WebAssembly.Global({ value: "i32", mutable: true }, 0) : new WebAssembly.Table({ initial: 1, element: "anyfunc" });
    }
    const it = [];
    for (let k = 0; k < 9; k++) {
      const t0 = performance.now();
      new WebAssembly.Instance(m, imports);
      it.push(performance.now() - t0);
    }
    it.sort((a, b) => a - b);
    i = it[4] * 1000;
    compileUs += c;
    instUs += i;
    nWasm++;
  } catch {}
  for (const [k, v] of [["js", js], ["wjs", wjs], ["wasm", wasm]]) for (const z of ["raw", "gzip", "br"]) total[k][z] += v[z];
  rows.push({ name, staticJs: js, wasmJs: wjs, wasm, compileUs: Math.round(c), instantiateUs: Math.round(i) });
}
console.log(JSON.stringify({ rows, total, components: examples.length, withWasm: nWasm, compileUsAvg: Math.round(compileUs / nWasm), instantiateUsAvg: Math.round(instUs / nWasm) }, null, 1));
