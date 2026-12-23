// Profiles one operation of one app in Chrome: self time by function (bottom-up).
//   node prof.mjs <app> <setup-button…> -- <timed-button>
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
const browser = await puppeteer.launch({ executablePath: chrome(), headless: true, args: ["--no-sandbox", "--js-flags=--expose-gc"] });
const page = await browser.newPage();
await page.goto(`http://127.0.0.1:${srv.address().port}/`);
await page.waitForSelector("#run");
const click = (sel) => page.evaluate(async (s) => { document.querySelector(s).click(); await new Promise((r) => setTimeout(r, 0)); document.body.offsetHeight; }, sel);
// Warm up.
for (let i = 0; i < 5; i++) { for (const s of setup) await click(s); await click(op); await click("#clear"); }
const cdp = await page.createCDPSession();
await cdp.send("Profiler.enable");
await cdp.send("Profiler.setSamplingInterval", { interval: 50 });
const self = new Map();
let total = 0;
for (let i = 0; i < 5; i++) {
  for (const s of setup) await click(s);
  await cdp.send("Profiler.start");
  await click(op);
  const { profile } = await cdp.send("Profiler.stop");
  const byId = new Map(profile.nodes.map((n) => [n.id, n]));
  const dt = profile.timeDeltas;
  profile.samples.forEach((id, k) => {
    const n = byId.get(id);
    const f = n.callFrame;
    const name = `${f.functionName || "(anon)"} ${f.url.split("/").pop()}:${f.lineNumber + 1}`;
    self.set(name, (self.get(name) ?? 0) + (dt[k] ?? 0));
    total += dt[k] ?? 0;
  });
  await click("#clear");
}
const top = [...self].sort((a, b) => b[1] - a[1]).slice(0, 25);
console.log(`${app} ${op}: total ${(total / 5000).toFixed(1)} ms per run`);
for (const [n, t] of top) console.log(((t / total) * 100).toFixed(1).padStart(5) + "%  " + n);
await browser.close();
srv.close();
