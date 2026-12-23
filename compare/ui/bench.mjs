// js-framework-benchmark's operations, timed in headless Chrome for every app in dist/.
//
// Each sample: a fresh page, warm-up rounds, then one timed click. The time runs from
// the click until the framework has updated the DOM and the browser has laid it out
// (the click's microtasks drained, then a forced layout); paint is not included,
// so frame timing does not add 0–16 ms of noise. The DOM is checked after every
// operation, so an implementation that skips work fails instead of looking fast.
// (Until 2026-12-09 the wait was a 0 ms timer, which let a rendering step into the
// time of frameworks that update during the click: results/ui-timer-wait.json.)
//
// The apps take turns, one sample each per round and in alternating order, so a
// machine that slows down for a while slows down all of them.
//
//   node bench.mjs [iterations=10] [app…]   → results/ui.json
import { createServer } from "node:http";
import { readFileSync, readdirSync, statSync, writeFileSync, mkdirSync } from "node:fs";
import { extname, join } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";
import puppeteer from "puppeteer-core";
import { chrome, machine } from "../host.mjs";

const here = import.meta.dirname;
const ITER = Number(process.argv[2] ?? 10);
const only = process.argv.slice(3);
// TIMER_WAIT=1: the old wait (a 0 ms timer), results to results/ui-timer-wait.json.
const TIMER_WAIT = process.env.TIMER_WAIT === "1";
const apps = readdirSync(join(here, "dist")).filter((a) => !only.length || only.includes(a));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm" };

function serve(dir) {
  return new Promise((ok) => {
    const s = createServer((req, res) => {
      let p = decodeURIComponent(new URL(req.url, "http://x").pathname);
      if (p === "/") p = "/" + readdirSync(dir).find((f) => f.endsWith(".html"));
      try {
        const body = readFileSync(join(dir, p));
        res.writeHead(200, { "content-type": TYPES[extname(p)] ?? "application/octet-stream" });
        res.end(body);
      } catch {
        res.writeHead(404).end();
      }
    }).listen(0, "127.0.0.1", () => ok(s));
  });
}

const rows = (page) => page.$$eval("tbody tr", (t) => t.length);
const label = (page, i) => page.$eval(`tbody tr:nth-child(${i}) td:nth-child(2) a`, (a) => a.textContent);
const id = (page, i) => page.$eval(`tbody tr:nth-child(${i}) td:nth-child(1)`, (a) => a.textContent);

// In the page: click, let the framework finish (its microtasks), force layout.
// Not a 0 ms timer: between the click's task and the timer the browser may run a
// rendering step (style, layout, pre-paint, paint), and it does so only for
// frameworks that update during the click (Wingfold, plain JS) — a framework that
// updates in a microtask had its work after it. Every framework here updates by
// the end of the click's microtasks; the DOM checks after each operation make
// sure of it (a framework that left work for later would fail them).
async function timed(page, selector) {
  return page.evaluate(async (sel, timer) => {
    const el = document.querySelector(sel);
    const t0 = performance.now();
    el.click();
    if (timer) await new Promise((r) => setTimeout(r, 0));
    else for (let i = 0; i < 10; i++) await Promise.resolve();
    document.body.offsetHeight;
    return performance.now() - t0;
  }, selector, TIMER_WAIT);
}
const click = (page, sel) => timed(page, sel);

const ops = {
  create1k: {
    name: "create 1,000 rows",
    warm: async (p) => { for (let i = 0; i < 5; i++) { await click(p, "#run"); await click(p, "#clear"); } },
    run: (p) => timed(p, "#run"),
    check: async (p) => (await rows(p)) === 1000,
  },
  replace1k: {
    name: "replace 1,000 rows",
    warm: async (p) => { for (let i = 0; i < 5; i++) await click(p, "#run"); },
    run: (p) => timed(p, "#run"),
    check: async (p) => (await rows(p)) === 1000,
  },
  update10th: {
    name: "update every 10th row (1,000 rows)",
    warm: async (p) => { await click(p, "#run"); for (let i = 0; i < 5; i++) await click(p, "#update"); },
    run: (p) => timed(p, "#update"),
    check: async (p) => (await label(p, 1)).endsWith(" !!! !!! !!! !!! !!! !!!") && !(await label(p, 2)).includes("!!!"),
  },
  select: {
    name: "select a row",
    warm: async (p) => { await click(p, "#run"); for (let i = 1; i <= 5; i++) await click(p, `tbody tr:nth-child(${i}) td:nth-child(2) a`); },
    run: (p) => timed(p, "tbody tr:nth-child(2) td:nth-child(2) a"),
    check: async (p) => (await p.$$eval("tbody tr.danger", (t) => t.map((r) => [...r.parentNode.children].indexOf(r)))).join() === "1",
  },
  swap: {
    name: "swap 2 rows",
    warm: async (p) => { await click(p, "#run"); for (let i = 0; i < 5; i++) await click(p, "#swaprows"); },
    run: async (p) => {
      p.__before = [await id(p, 2), await id(p, 999)];
      return timed(p, "#swaprows");
    },
    check: async (p) => (await id(p, 2)) === p.__before[1] && (await id(p, 999)) === p.__before[0],
  },
  remove: {
    name: "remove a row",
    warm: async (p) => { await click(p, "#run"); for (let i = 0; i < 5; i++) await click(p, `tbody tr:nth-child(${5 - i}) td:nth-child(3) a`); },
    run: async (p) => {
      p.__before = [await rows(p), await id(p, 4), await id(p, 5)];
      return timed(p, "tbody tr:nth-child(4) td:nth-child(3) a");
    },
    check: async (p) => (await rows(p)) === p.__before[0] - 1 && (await id(p, 4)) === p.__before[2],
  },
  create10k: {
    name: "create 10,000 rows",
    warm: async (p) => { for (let i = 0; i < 3; i++) { await click(p, "#run"); await click(p, "#clear"); } },
    run: (p) => timed(p, "#runlots"),
    check: async (p) => (await rows(p)) === 10000,
  },
  append1k: {
    name: "append 1,000 rows (to 1,000)",
    warm: async (p) => { for (let i = 0; i < 5; i++) { await click(p, "#run"); await click(p, "#clear"); } await click(p, "#run"); },
    run: (p) => timed(p, "#add"),
    check: async (p) => (await rows(p)) === 2000,
  },
  clear1k: {
    name: "clear 1,000 rows",
    warm: async (p) => { for (let i = 0; i < 5; i++) { await click(p, "#run"); await click(p, "#clear"); } await click(p, "#run"); },
    run: (p) => timed(p, "#clear"),
    check: async (p) => (await rows(p)) === 0,
  },
};

const median = (xs) => { const s = [...xs].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
const browser = await puppeteer.launch({
  executablePath: chrome(),
  headless: true,
  args: ["--no-sandbox", "--js-flags=--expose-gc", "--disable-extensions", "--disable-background-timer-throttling", "--window-size=1200,900"],
});
const result = { chrome: await browser.version(), machine, iterations: ITER, apps: {} };

async function fresh(url) {
  const page = await browser.newPage();
  await page.setViewport({ width: 1200, height: 900 });
  await page.goto(url, { waitUntil: "load" });
  await page.waitForFunction(() => window.__readyAt !== undefined && document.querySelector("#run"));
  return page;
}
async function heap(page) {
  await page.evaluate(() => window.gc());
  await page.evaluate(() => window.gc());
  return (await page.metrics()).JSHeapUsedSize;
}

const running = [];
for (const app of apps) {
  const dir = join(here, "dist", app);
  const server = await serve(dir);
  const url = `http://127.0.0.1:${server.address().port}/`;
  const r = (result.apps[app] = { ops: {}, memory: {}, size: {}, startup: [] });

  // What the browser downloads: every .js and .wasm file, raw / gzip / brotli.
  const files = readdirSync(join(dir, "assets")).filter((f) => /\.(js|wasm)$/.test(f));
  for (const k of ["raw", "gzip", "br"]) r.size[k] = 0;
  for (const f of files) {
    const b = readFileSync(join(dir, "assets", f));
    r.size.raw += b.length;
    r.size.gzip += gzipSync(b, { level: 9 }).length;
    r.size.br += brotliCompressSync(b).length;
  }
  r.size.files = files;
  const samples = Object.fromEntries(Object.keys(ops).map((k) => [k, []]));
  running.push({ app, server, url, r, samples, mem: { ready: [], run1k: [], run10k: [], cycle: [] } });
}

for (let i = 0; i < ITER; i++) {
  const turn = i % 2 ? [...running].reverse() : running;
  for (const [key, op] of Object.entries(ops)) {
    for (const { app, url, r, samples } of turn) {
      const page = await fresh(url);
      if (key === "create1k") r.startup.push(await page.evaluate(() => window.__readyAt));
      await op.warm(page);
      const t = await op.run(page);
      if (!(await op.check(page))) throw new Error(`${app} ${key}: the DOM is not what the operation should leave`);
      samples[key].push(t);
      await page.close();
    }
  }
  // Memory (JS heap after GC): ready, with 1,000 rows, with 10,000 rows, after 5× create/clear.
  for (const { url, mem } of i < 5 ? turn : []) {
    const page = await fresh(url);
    mem.ready.push(await heap(page));
    await click(page, "#run");
    mem.run1k.push(await heap(page));
    await click(page, "#runlots");
    mem.run10k.push(await heap(page));
    for (let k = 0; k < 5; k++) { await click(page, "#run"); await click(page, "#clear"); }
    mem.cycle.push(await heap(page));
    await page.close();
  }
  console.log(`round ${i + 1} of ${ITER}`);
}
for (const { server, r, samples, mem } of running) {
  for (const [key, xs] of Object.entries(samples)) r.ops[key] = { median: median(xs), min: Math.min(...xs), max: Math.max(...xs), samples: xs };
  for (const [k, v] of Object.entries(mem)) r.memory[k] = median(v);
  r.startupMedian = median(r.startup);
  server.close();
}
await browser.close();
mkdirSync(join(here, "results"), { recursive: true });
// A run of some apps only updates those apps in the results.
const file = join(here, TIMER_WAIT ? "results/ui-timer-wait.json" : "results/ui.json");
let all = result;
if (only.length) {
  try {
    all = JSON.parse(readFileSync(file, "utf8"));
    Object.assign(all.apps, result.apps);
  } catch {}
}
writeFileSync(file, JSON.stringify(all, null, 1));

// Time compared with plain JS (1.00), as the geometric mean of the operations; lower is faster.
const plain = result.apps.vanilla?.ops;
const mean = (r, skip) => {
  const xs = Object.keys(ops).filter((k) => k !== skip).map((k) => Math.log(r.ops[k].median / plain[k].median));
  return Math.exp(xs.reduce((a, b) => a + b, 0) / xs.length).toFixed(2);
};
console.table(
  Object.fromEntries(
    Object.entries(result.apps).map(([app, r]) => [
      app,
      {
        ...Object.fromEntries(Object.keys(ops).map((k) => [k, +r.ops[k].median.toFixed(1)])),
        ...(plain && { mean: mean(r), "without select": mean(r, "select") }),
        "JS KB (br)": +(r.size.br / 1024).toFixed(1),
        "10k rows MB": +(r.memory.run10k / 1048576).toFixed(1),
      },
    ]),
  ),
);
console.log(`→ ${file}`);
