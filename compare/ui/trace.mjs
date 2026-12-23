// Browser time by kind (style, layout, script…) for one operation: node trace.mjs <app> <setup…> -- <op>
import { createServer } from "node:http";
import { readFileSync, readdirSync } from "node:fs";
import { extname, join } from "node:path";
import puppeteer from "puppeteer-core";
import { chrome } from "../host.mjs";
const here = import.meta.dirname;
const [app, ...rest] = process.argv.slice(2);
const cut = rest.indexOf("--");
const setup = rest.slice(0, cut), op = rest[cut + 1];
const dir = join(here, "dist", app);
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css" };
const srv = await new Promise((ok) => {
  const s = createServer((req, res) => {
    let p = decodeURIComponent(new URL(req.url, "http://x").pathname);
    if (p === "/") p = "/" + readdirSync(dir).find((f) => f.endsWith(".html"));
    let body;
    try { body = readFileSync(join(dir, p)); } catch { return res.writeHead(404).end(); }
    res.writeHead(200, { "content-type": TYPES[extname(p)] ?? "application/octet-stream" });
    res.end(body);
  }).listen(0, "127.0.0.1", () => ok(s));
});
const browser = await puppeteer.launch({ executablePath: chrome(), headless: true, args: ["--no-sandbox"] });
const page = await browser.newPage();
await page.goto(`http://127.0.0.1:${srv.address().port}/`);
await page.waitForSelector("#run");
const MICRO = process.env.MICRO === "1";
const click = (sel) => page.evaluate(async (s, micro) => { const t = performance.now(); document.querySelector(s).click(); if (micro) { for (let i = 0; i < 10; i++) await Promise.resolve(); } else await new Promise((r) => setTimeout(r, 0)); document.body.offsetHeight; return performance.now() - t; }, sel, MICRO);
for (let i = 0; i < 5; i++) { for (const s of setup) await click(s); await click(op); await click("#clear"); }
const sums = new Map();
let wall = 0;
const N = 5;
for (let i = 0; i < N; i++) {
  for (const s of setup) await click(s);
  await page.tracing.start({ categories: ["devtools.timeline", "disabled-by-default-devtools.timeline", "v8.execute", "blink.user_timing"] });
  wall += await click(op);
  const buf = await page.tracing.stop();
  const ev = JSON.parse(Buffer.from(buf).toString("utf8")).traceEvents.filter((e) => e.ph === "X" && e.dur);
  for (const e of ev) if (["Layout", "UpdateLayoutTree", "RecalculateStyles", "FunctionCall", "EvaluateScript", "RunMicrotasks", "TimerFire", "EventDispatch", "v8.callFunction", "MajorGC", "MinorGC", "V8.GC_SCAVENGER", "ParseHTML", "PrePaint", "Paint", "UpdateLayer", "HitTest", "InvalidateLayout", "ScheduleStyleRecalculation"].includes(e.name)) sums.set(e.name, (sums.get(e.name) ?? 0) + e.dur / 1000);
  await click("#clear");
}
console.log(`${app} ${op}: ${(wall / N).toFixed(1)} ms`);
for (const [k, v] of [...sums].sort((a, b) => b[1] - a[1])) console.log("  " + k.padEnd(22) + (v / N).toFixed(1) + " ms");
await browser.close();
srv.close();
