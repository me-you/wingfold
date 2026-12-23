// `$derived.heavy` in a worker, in Chrome (skipped when there is no Chrome; set CHROME_BIN).
// Drives Chrome over the DevTools protocol (no extra dependency): the page mounts
// e2e/heavy-fixtures/Heavy.wf, built against the runtime bundled with bun.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromeSkip, launch, bundleRuntime } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const skip = chromeSkip();

let server, port, browser, out;
const open = (path) => browser.open(`http://127.0.0.1:${port}${path}`);

before(async () => {
  if (skip) return;
  out = mkdtempSync(join(tmpdir(), "wingfold-heavy-"));
  execFileSync(join(root, "target/debug/wingfold"), ["build", join(root, "e2e/heavy-fixtures/Heavy.wf"), join(root, "e2e/heavy-fixtures/HeavyRows.wf"), join(root, "e2e/heavy-fixtures/HeavyImport.wf"), join(root, "e2e/heavy-fixtures/math.ts"), "--out", out, "--runtime", "/rt/index.js"], { stdio: "pipe" });
  bundleRuntime(root, join(out, "rt"), execFileSync);
  // The same with worker files (as Kit builds it), under files/: the workers come from 'self'.
  mkdirSync(join(out, "files"));
  execFileSync(join(root, "target/debug/wingfold"), ["build", join(root, "e2e/heavy-fixtures/HeavyImport.wf"), join(root, "e2e/heavy-fixtures/math.ts"), "--out", join(out, "files"), "--runtime", "/rt/index.js", "--worker-files"], { stdio: "pipe" });
  // The page: mounts the component and keeps a 1 ms timer running to see how long the main thread is busy.
  writeFileSync(
    join(out, "index.html"),
    `<!doctype html><body><div id="app"></div><script type="module">
import * as $ from "/rt/index.js"; import * as $engine from "/rt/engine.js"; import * as $heavy from "/rt/heavy.js"; Object.assign(window, { $engine, $heavy });
import Heavy from "/Heavy.js";
$.mount(Heavy, document.getElementById("app"));
window.$ = $;
window.gap = 0;
let last = performance.now();
(function tick() { const t = performance.now(); window.gap = Math.max(window.gap, t - last); last = t; setTimeout(tick, 1); })();
window.text = (sel) => document.querySelector(sel).textContent;
window.until = async (sel, want, ms = 10000) => {
  const end = performance.now() + ms;
  while (text(sel) !== want) { if (performance.now() > end) throw new Error(sel + " is " + text(sel) + ", not " + want); await new Promise((r) => setTimeout(r, 2)); }
};
window.ready = true;
</script>`,
  );
  server = createServer((req, res) => {
    const url = new URL(req.url, "http://x");
    const file = url.pathname === "/" || url.pathname === "/csp" || url.pathname === "/self" ? "index.html" : url.pathname.slice(1);
    const path = join(out, file);
    if (!existsSync(path)) return res.writeHead(404).end();
    const headers = { "Content-Type": file.endsWith(".js") ? "text/javascript" : "text/html" };
    // A policy that allows no workers: every heavy value runs on the main thread.
    if (url.pathname === "/csp") headers["Content-Security-Policy"] = "worker-src 'none'";
    // Workers from this origin only (no blobs): what worker files are for.
    if (url.pathname === "/self") headers["Content-Security-Policy"] = "worker-src 'self'";
    res.writeHead(200, headers).end(readFileSync(path));
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  port = server.address().port;
  browser = await launch(out);
});

after(() => {
  browser?.close();
  server?.close();
});

const fib = (k) => {
  let a = 0, b = 1;
  for (let i = 0; i < k; i++) [a, b] = [b, a + b];
  return a;
};

test("the worker computes; the main thread stays free", { skip }, async () => {
  const evaluate = await open("/");
  await evaluate(`until("p.slow", "${fib(20)}")`);
  await evaluate(`until("p.odd", "21")`); // copied a function: computed on the main thread instead
  // Pick k so that fib(k) takes about 400 ms on this machine (timed here first): in the
  // worker, the 1 ms timer keeps ticking meanwhile.
  const k = await evaluate(`(() => {
    const f = (k) => (k < 2 ? k : f(k - 1) + f(k - 2));
    let t = performance.now(); f(27); t = Math.max(performance.now() - t, 0.5);
    return Math.min(45, Math.max(30, 27 + Math.ceil(Math.log(400 / t) / Math.log(1.618))));
  })()`);
  const { gap, took } = await evaluate(`(async () => {
    const t = performance.now();
    window.gap = 0;
    for (let i = 20; i < ${k}; i++) document.querySelector("button.inc").click();
    await until("p.slow", "${fib(k)}", 30000);
    return { gap: window.gap, took: performance.now() - t };
  })()`);
  assert.ok(took > 100, `fib(${k}) took only ${took} ms: too fast to tell`);
  assert.ok(gap < took / 4, `main thread busy for ${gap} ms of ${took} ms (fib(${k}))`);
  assert.equal(await evaluate(`text("p.odd")`), String(k + 1));
});

test("a policy without workers: the same values, on the main thread", { skip }, async () => {
  const evaluate = await open("/csp");
  await evaluate(`until("p.slow", "${fib(20)}")`);
  await evaluate(`document.querySelector("button.inc").click()`);
  await evaluate(`until("p.slow", "${fib(21)}")`);
  assert.equal(await evaluate(`text("p.odd")`), "22");
});

test("an engine array goes to the worker as its records: same values, less work here", { skip }, async () => {
  const evaluate = await open("/");
  const r = await evaluate(`(async () => {
    const C = await import("/HeavyRows.js");
    const el = document.createElement("div");
    document.body.append(el);
    $.mount(C.default, el);
    el.querySelector("button.load").click();
    await until("p.summary", "20000:59997:6667:row 19999");
    el.querySelector("button.bump").click();
    await until("p.summary", "20000:59998:6667:row 19999");
    // What the main thread pays to send 20000 rows: objects (decoded, then cloned) vs records.
    const inst = [...$engine.wasm_modules].flatMap((m) => [...m.insts]).find((i) => i.m.arrays[0]);
    const slot = inst.slots[0];
    const time = (f) => { f(); const t = performance.now(); for (let k = 0; k < 10; k++) f(); return (performance.now() - t) / 10; };
    const objects = time(() => { slot.stale = true; structuredClone($.untrack(() => $.get(slot))); });
    const records = time(() => structuredClone($.untrack(() => $heavy.heavy_arg(slot))));
    return { objects, records };
  })()`);
  console.log(`# 20000 rows to the worker, main-thread ms: objects ${r.objects.toFixed(2)}, records ${r.records.toFixed(2)}`);
  assert.ok(r.records < r.objects, JSON.stringify(r));
});

test("a function imported from a .ts file of the app runs in the worker too", { skip }, async () => {
  const evaluate = await open("/");
  const r = await evaluate(`(async () => {
    const C = await import("/HeavyImport.js");
    const el = document.createElement("div");
    document.body.append(el);
    $.mount(C.default, el);
    const slow = () => el.querySelector("p.slow").textContent;
    const wait = async (want) => { const end = performance.now() + 30000; while (slow() !== want) { if (performance.now() > end) throw new Error(slow()); await new Promise((r) => setTimeout(r, 2)); } };
    await wait("${fib(20) + 1}");
    const f = (k) => (k < 2 ? k : f(k - 1) + f(k - 2));
    let t = performance.now(); f(27); t = Math.max(performance.now() - t, 0.5);
    const k = Math.min(45, Math.max(30, 27 + Math.ceil(Math.log(400 / t) / Math.log(1.618))));
    window.gap = 0;
    const t0 = performance.now();
    for (let i = 20; i < k; i++) el.querySelector("button.inc").click();
    return { k, done: await (async () => { const fibk = ((n) => { let a = 0, b = 1; for (let i = 0; i < n; i++) [a, b] = [b, a + b]; return a; })(k); await wait(String(fibk + 1)); return true; })(), gap: window.gap, took: performance.now() - t0 };
  })()`);
  assert.ok(r.done);
  assert.ok(r.gap < r.took / 4, `main thread busy for ${r.gap} ms of ${r.took} ms (fib(${r.k}))`);
});

test("worker files: a policy allowing workers from 'self' only still runs $derived.heavy in a worker", { skip }, async () => {
  const evaluate = await open("/self");
  const r = await evaluate(`(async () => {
    const C = await import("/files/HeavyImport.js");
    const el = document.createElement("div");
    document.body.append(el);
    $.mount(C.default, el);
    const slow = () => el.querySelector("p.slow").textContent;
    const wait = async (want) => { const end = performance.now() + 30000; while (slow() !== want) { if (performance.now() > end) throw new Error(slow()); await new Promise((r) => setTimeout(r, 2)); } };
    await wait("${fib(20) + 1}");
    const f = (k) => (k < 2 ? k : f(k - 1) + f(k - 2));
    let t = performance.now(); f(27); t = Math.max(performance.now() - t, 0.5);
    const k = Math.min(45, Math.max(30, 27 + Math.ceil(Math.log(400 / t) / Math.log(1.618))));
    const fibk = ((n) => { let a = 0, b = 1; for (let i = 0; i < n; i++) [a, b] = [b, a + b]; return a; })(k);
    window.gap = 0;
    const t0 = performance.now();
    for (let i = 20; i < k; i++) el.querySelector("button.inc").click();
    await wait(String(fibk + 1));
    const files = performance.getEntriesByType("resource").some((e) => e.name.endsWith("/files/HeavyImport.heavy.js"));
    return { k, gap: window.gap, took: performance.now() - t0, files };
  })()`);
  assert.ok(r.files, "the worker file was not loaded");
  assert.ok(r.gap < r.took / 4, `main thread busy for ${r.gap} ms of ${r.took} ms (fib(${r.k}))`);
});
