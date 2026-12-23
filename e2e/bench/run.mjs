// Usage: node --expose-gc run.mjs <js|static-js|wasm> <chain|cells|rows|list|list20k|sort|sortf|sortstr|sortstr-new>
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const [backend, scenario] = process.argv.slice(2);
const root = resolve(import.meta.dirname, "../..");
const runtimePath = join(root, "packages/runtime/src/index.ts");
const out = mkdtempSync(join(tmpdir(), "wf-bench-"));
const args = ["build", join(import.meta.dirname, "Chain.wf"), join(import.meta.dirname, "Cell.wf"), join(import.meta.dirname, "Stats.wf"), join(import.meta.dirname, "List.wf"), join(import.meta.dirname, "Sort.wf"), join(import.meta.dirname, "SortStr.wf"), "--out", out, "--runtime", runtimePath];
args.push(backend === "js" ? "--dynamic-js" : `--${backend}`);
execFileSync(process.env.WF_BIN ?? join(root, "target/release/wingfold"), args, { stdio: "pipe" });

const dom = new JSDOM("<!doctype html><body></body>");
globalThis.window = dom.window;
globalThis.document = dom.window.document;
const $ = await import(runtimePath);

if (scenario === "sort" || scenario === "sortf") {
  const { default: Sort } = await import(join(out, "Sort.js"));
  const target = document.createElement("div");
  document.body.append(target);
  $.mount(Sort, target);
  target.querySelector("button.load").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  await new Promise((r) => setTimeout(r, 50));
  const step = target.querySelector(scenario === "sortf" ? "button.fstep" : "button.step");
  const click = () => step.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  for (let i = 0; i < 4; i++) click();
  const N = 40;
  const t0 = performance.now();
  for (let i = 0; i < N; i++) click();
  const ms = (performance.now() - t0) / N;
  console.log(JSON.stringify({ backend, scenario, rows: 20000, msPerSort: +ms.toFixed(2), result: target.querySelector("p").textContent }));
} else if (scenario === "sortstr" || scenario === "sortstr-new") {
  // 20,000 rows, about 10,000 distinct names: `<` order and localeCompare order.
  const { default: SortStr } = await import(join(out, "SortStr.js"));
  const target = document.createElement("div");
  document.body.append(target);
  $.mount(SortStr, target);
  target.querySelector("button.load").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  await new Promise((r) => setTimeout(r, 50));
  const fresh = scenario === "sortstr-new";
  const input = target.querySelector("input");
  const step = target.querySelector(fresh ? "button.rename" : "button.step");
  let n = 0;
  const click = () => {
    if (fresh) {
      input.value = "new" + n++;
      input.dispatchEvent(new window.Event("input", { bubbles: true }));
    }
    step.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  };
  for (let i = 0; i < 4; i++) click();
  const N = 40;
  const t0 = performance.now();
  for (let i = 0; i < N; i++) click();
  const ms = (performance.now() - t0) / N;
  console.log(JSON.stringify({ backend, scenario, rows: 20000, msPerSort: +ms.toFixed(2), result: target.querySelector("p").textContent }));
} else if (scenario === "list" || scenario === "list20k") {
  globalThis.LIST_ROWS = scenario === "list20k" ? 20000 : 2000;
  const { default: List } = await import(join(out, "List.js"));
  const target = document.createElement("div");
  document.body.append(target);
  $.mount(List, target);
  target.querySelector("button.load").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  await new Promise((r) => setTimeout(r, 50));
  const step = target.querySelector("button.step");
  const click = () => step.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  for (let i = 0; i < 20; i++) click();
  // Count DOM writes per update to see how much is re-rendered.
  let writes = 0;
  const obs = new window.MutationObserver((recs) => (writes += recs.length));
  obs.observe(target, { subtree: true, childList: true, characterData: true, attributes: true });
  const N = 200;
  const t0 = performance.now();
  for (let i = 0; i < N; i++) click();
  const us = ((performance.now() - t0) * 1000) / N;
  await new Promise((r) => setTimeout(r, 0));
  obs.disconnect();
  const lis = target.querySelectorAll("li");
  console.log(JSON.stringify({ backend, scenario, rows: lis.length, usPerUpdate: Math.round(us), domWritesPerUpdate: +(writes / N).toFixed(1), result: target.querySelector("p").textContent + " / " + lis[3].textContent }));
} else if (scenario === "rows") {
  const { default: Stats } = await import(join(out, "Stats.js"));
  const target = document.createElement("div");
  document.body.append(target);
  const heap = () => {
    globalThis.gc();
    globalThis.gc();
    return process.memoryUsage().heapUsed;
  };
  const buffers = () => process.memoryUsage().arrayBuffers;
  const wasmBytes = () => [...$.wasm_modules].reduce((a, m) => a + (m.x.a.buffer?.byteLength ?? 0), 0);
  $.mount(Stats, target);
  const h0 = heap();
  const b0 = buffers();
  const w0 = wasmBytes();
  target.querySelector("button.load").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  await new Promise((r) => setTimeout(r, 50));
  const heapKB = (heap() - h0) / 1024;
  const buffersKB = (buffers() - b0) / 1024;
  const wasmKB = backend === "wasm" ? (wasmBytes() - w0) / 1024 : 0;
  const step = target.querySelector("button.step");
  const click = () => step.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  for (let i = 0; i < 20; i++) click();
  const N = 300;
  const t0 = performance.now();
  for (let i = 0; i < N; i++) click();
  const us = ((performance.now() - t0) * 1000) / N;
  console.log(JSON.stringify({ backend, scenario, rows: 20000, usPerUpdate: Math.round(us), heapKB: Math.round(heapKB), typedArrayKB: Math.round(buffersKB), wasmMemoryKB: Math.round(wasmKB), result: target.querySelector("p").textContent }));
} else if (scenario === "chain") {
  const { default: Chain } = await import(join(out, "Chain.js"));
  const target = document.createElement("div");
  document.body.append(target);
  $.mount(Chain, target);
  const button = target.querySelector("button");
  const click = () => button.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  for (let i = 0; i < 300; i++) click(); // warm up
  const N = 3000;
  // jsdom's own cost of dispatching a click to a no-op listener.
  const plain = document.createElement("button");
  document.body.append(plain);
  plain.addEventListener("click", () => {});
  let t0 = performance.now();
  for (let i = 0; i < N; i++) plain.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  const dispatchUs = ((performance.now() - t0) * 1000) / N;
  t0 = performance.now();
  for (let i = 0; i < N; i++) click();
  const ms = performance.now() - t0;
  const us = (ms * 1000) / N;
  console.log(JSON.stringify({ backend, scenario, updates: N, usPerUpdate: +us.toFixed(1), jsdomDispatchUs: +dispatchUs.toFixed(1), frameworkUs: +(us - dispatchUs).toFixed(1), result: target.querySelector("p").textContent }));
} else {
  const { default: Cell } = await import(join(out, "Cell.js"));
  const target = document.createElement("div");
  document.body.append(target);
  const N = 5000;
  const heap = () => {
    globalThis.gc();
    globalThis.gc();
    return process.memoryUsage().heapUsed;
  };
  // Baseline: the same DOM built by hand, so only the framework's state is counted.
  const bare = document.createElement("div");
  document.body.append(bare);
  let h0 = heap();
  for (let i = 0; i < N; i++) {
    const s = document.createElement("span");
    s.textContent = "1";
    bare.append(s, document.createComment(""), document.createTextNode(""));
  }
  const domBytes = (heap() - h0) / N;
  h0 = heap();
  const apps = [];
  for (let i = 0; i < N; i++) apps.push($.mount(Cell, target));
  const totalBytes = (heap() - h0) / N;
  const spans = target.querySelectorAll("span");
  const t0 = performance.now();
  for (const s of spans) for (let k = 0; k < 10; k++) s.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
  const ms = performance.now() - t0;
  console.log(JSON.stringify({ backend, scenario, instances: N, bytesPerInstance: Math.round(totalBytes), domBytes: Math.round(domBytes), frameworkBytes: Math.round(totalBytes - domBytes), clicksPerMs: +((N * 10) / ms).toFixed(1), big: target.querySelectorAll("span.big").length }));
  for (const a of apps) a.destroy();
}
