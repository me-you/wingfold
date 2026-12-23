// The same Hacker News style app on Next.js, Nuxt, SvelteKit and Wingfold Kit (all on Node.js):
//
//   build      cold production build time
//   server     requests/s and latency for / (30 stories) and /item/1 (story + 40 comments),
//              server on CPU 0, oha (64 connections) on CPU 1 (Linux; elsewhere where the system puts them); memory (RSS) after the load
//   browser    headless Chrome with the CPU slowed 4× (as Lighthouse does for phones):
//              JS downloaded for /, first paint, when the upvote button first works
//              (hydrated), and moving to /item/1 by clicking its link
//
//   node run.mjs [rounds=3] [framework…]   → results/fullstack.json
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { brotliCompressSync } from "node:zlib";
import puppeteer from "../ui/node_modules/puppeteer-core/lib/puppeteer/puppeteer-core.js";
import { chrome, machine, oha as findOha, onCpu, rss } from "../host.mjs";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const rounds = Number(process.argv[2] ?? 3);
const only = process.argv.slice(3);
const oha = findOha();
const wf = join(root, "target/release/wingfold");

const apps = [
  {
    name: "Next.js",
    dir: "next",
    clean: [".next"],
    build: ["npm", ["run", "build"]],
    start: (port) => [process.execPath, ["node_modules/next/dist/bin/next", "start", "-p", String(port)]],
  },
  {
    name: "Nuxt",
    dir: "nuxt",
    clean: [".nuxt", ".output"],
    build: ["npm", ["run", "build"]],
    start: () => [process.execPath, [".output/server/index.mjs"]],
  },
  {
    name: "SvelteKit",
    dir: "sveltekit",
    clean: ["build", ".svelte-kit"],
    build: ["npm", ["run", "build"]],
    start: () => [process.execPath, ["build/index.js"]],
  },
  {
    name: "Wingfold Kit",
    dir: "wf",
    clean: ["../wf-dist"],
    build: [wf, ["kit", "build", ".", "--out", "../wf-dist", "--title", "HN"]],
    start: () => [process.execPath, ["../wf-dist/server/node.js"]],
  },
].filter((a) => !only.length || only.includes(a.dir));

const median = (xs) => { const s = [...xs].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };

function build(app) {
  const cwd = join(here, app.dir);
  for (const c of app.clean) rmSync(join(cwd, c), { recursive: true, force: true });
  const t0 = performance.now();
  execFileSync(app.build[0], app.build[1], { cwd, stdio: "pipe", env: { ...process.env, NEXT_TELEMETRY_DISABLED: "1", NUXT_TELEMETRY_DISABLED: "1" } });
  return (performance.now() - t0) / 1000;
}

async function start(app, port) {
  const [cmd, args] = app.start(port);
  const p = spawn(...onCpu(0, cmd, args), {
    cwd: join(here, app.dir),
    env: { ...process.env, PORT: String(port), HOST: "127.0.0.1", HOSTNAME: "127.0.0.1", NODE_ENV: "production", NEXT_TELEMETRY_DISABLED: "1" },
    stdio: ["ignore", "ignore", "inherit"],
  });
  for (let i = 0; i < 200; i++) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/about`)).ok) return p;
    } catch {}
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error(`${app.name} did not start`);
}

async function check(base) {
  const home = await (await fetch(base + "/")).text();
  const item = await fetch(base + "/item/1");
  const itemHtml = await item.text();
  const missing = await fetch(base + "/item/9999");
  const { stories, story } = await import("./shared/stories.ts");
  const ok =
    home.includes(stories[0].title) && home.includes(stories[29].title) && !home.includes(stories[30].title) &&
    item.status === 200 && itemHtml.includes(story(1).comments[39].text) && missing.status === 404;
  if (!ok) throw new Error(`${base}: the pages are not what the app should render`);
  return { homeBytes: Buffer.byteLength(home), homeBr: brotliCompressSync(Buffer.from(home)).length, itemBytes: Buffer.byteLength(itemHtml) };
}

function load(url, secs) {
  const out = execFileSync(...onCpu(1, oha, ["-z", `${secs}s`, "-c", "64", "--no-tui", "--output-format", "json", url]), { encoding: "utf8", maxBuffer: 1 << 26 });
  const r = JSON.parse(out);
  const ok = r.statusCodeDistribution?.["200"] ?? 0;
  const total = Object.values(r.statusCodeDistribution ?? {}).reduce((a, b) => a + b, 0);
  if (ok !== total) throw new Error(`${url}: ${total - ok} responses were not 200`);
  return { rps: r.summary.requestsPerSec, p50: r.latencyPercentiles.p50 * 1000, p99: r.latencyPercentiles.p99 * 1000 };
}

const browser = await puppeteer.launch({ executablePath: chrome(), headless: true, args: ["--no-sandbox", "--disable-extensions"] });

async function inBrowser(base) {
  const page = await browser.newPage();
  const cdp = await page.createCDPSession();
  await cdp.send("Network.enable");
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
  const scripts = new Map();
  page.on("response", async (res) => {
    const t = res.request().resourceType();
    if (t !== "script" && !res.url().endsWith(".wasm")) return;
    try {
      const b = await res.buffer();
      scripts.set(res.url(), { raw: b.length, br: brotliCompressSync(b).length });
    } catch {}
  });
  // From navigation start: click the first upvote button every 5 ms until its count goes up.
  await page.evaluateOnNewDocument(() => {
    const poll = () => {
      const b = document.querySelector("button.vote");
      if (b) {
        if (window.__first === undefined) window.__first = b.textContent;
        else if (b.textContent !== window.__first) return void (window.__interactive = performance.now());
        b.click();
      }
      setTimeout(poll, 5);
    };
    document.addEventListener("DOMContentLoaded", poll);
  });
  await page.goto(base + "/", { waitUntil: "networkidle0" });
  await page.waitForFunction(() => window.__interactive !== undefined, { timeout: 30000 });
  const m = await page.evaluate(() => ({
    fcp: performance.getEntriesByName("first-contentful-paint")[0]?.startTime,
    interactive: window.__interactive,
    load: performance.getEntriesByType("navigation")[0].loadEventEnd,
  }));
  const metrics = await page.metrics();
  // What the page itself loaded (prefetches included), before moving on.
  const js = [...scripts.values()].reduce((s, x) => ({ raw: s.raw + x.raw, br: s.br + x.br, files: s.files + 1 }), { raw: 0, br: 0, files: 0 });
  // In-app navigation: click "40 comments" of the first story, until the 40 comments are there.
  const nav = await page.evaluate(async () => {
    const a = document.querySelector('a[href="/item/1"]');
    const t0 = performance.now();
    a.click();
    while (document.querySelectorAll("ul.comments li").length !== 40) await new Promise((r) => setTimeout(r, 2));
    return performance.now() - t0;
  });
  await page.close();
  return { ...m, scriptMs: metrics.ScriptDuration * 1000, nav, js };
}

const results = { machine, chrome: await browser.version(), rounds, apps: {} };
let port = 7100;
for (const app of apps) {
  const r = (results.apps[app.name] = { build: [], home: [], item: [], rss: [], browser: [] });
  for (let i = 0; i < 2; i++) r.build.push(build(app));
  console.log(app.name, "build", r.build.map((s) => s.toFixed(1) + " s").join(", "));
}
// The apps take turns, in alternating order: a machine that slows down for a while slows down all of them.
for (let round = 0; round < rounds; round++) {
  for (const app of round % 2 ? [...apps].reverse() : apps) {
    const r = results.apps[app.name];
    const p = await start(app, ++port);
    const base = `http://127.0.0.1:${port}`;
    r.html = await check(base);
    for (const [key, path] of [["home", "/"], ["item", "/item/1"]]) {
      load(base + path, 1);
      const m = load(base + path, 5);
      r[key].push(m);
      console.log(app.name, path, Math.round(m.rps), "req/s p99", m.p99.toFixed(1), "ms");
    }
    r.rss.push(rss(p.pid));
    for (let k = 0; k < 4; k++) r.browser.push(await inBrowser(base));
    p.kill();
    await new Promise((ok) => p.once("exit", ok));
  }
}
for (const app of apps) {
  const r = results.apps[app.name];
  const b = r.browser;
  r.summary = {
    buildS: median(r.build),
    homeRps: median(r.home.map((m) => m.rps)),
    homeP99: median(r.home.map((m) => m.p99)),
    itemRps: median(r.item.map((m) => m.rps)),
    itemP99: median(r.item.map((m) => m.p99)),
    rssMB: median(r.rss) / 1048576,
    jsRaw: median(b.map((x) => x.js.raw)),
    jsBr: median(b.map((x) => x.js.br)),
    jsFiles: median(b.map((x) => x.js.files)),
    fcp: median(b.map((x) => x.fcp)),
    interactive: median(b.map((x) => x.interactive)),
    scriptMs: median(b.map((x) => x.scriptMs)),
    nav: median(b.map((x) => x.nav)),
  };
  console.log(app.name, JSON.stringify(r.summary));
}
await browser.close();
mkdirSync(join(here, "results"), { recursive: true });
writeFileSync(join(here, "results/fullstack.json"), JSON.stringify(results, null, 1));
