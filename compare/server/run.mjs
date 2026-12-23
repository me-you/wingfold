// Requests per second for the same four routes on Express, Hono, Elysia, Wingfold Kit and
// each runtime's own server, on Node.js and Bun. The server runs on CPU 0 and the
// load generator (oha, 64 connections) on CPU 1, so they do not compete.
//
//   node run.mjs [seconds=5] [rounds=3]   → results/server.json
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { machine, oha as findOha, onCpu, rss } from "../host.mjs";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const seconds = Number(process.argv[2] ?? 5);
const rounds = Number(process.argv[3] ?? 3);
const oha = findOha();
const bun = join(root, "e2e/node_modules/.bin/bun");
const node = process.execPath;
execFileSync(join(root, "target/release/wingfold"), ["kit", "build", join(here, "wfapp"), "--out", join(here, "wf-dist")], { stdio: "pipe" });

const contenders = [
  ["Node", "Express", node, "express.mjs"],
  ["Node", "Hono", node, "hono.mjs"],
  ["Node", "Elysia", node, "elysia.mjs"],
  ["Node", "Wingfold Kit", node, "wf-dist/server/node.js"],
  ["Node", "plain node:http", node, "bare.mjs"],
  ["Bun", "Express", bun, "express.mjs"],
  ["Bun", "Hono", bun, "hono.mjs"],
  ["Bun", "Elysia", bun, "elysia.mjs"],
  ["Bun", "Wingfold Kit", bun, "wf-dist/server/bun.js"],
  ["Bun", "plain Bun.serve", bun, "bare.mjs"],
];
const BODY = JSON.stringify({ name: "wf", tags: ["fast", "small"], n: 42, nested: { ok: true } });
const routes = [
  { key: "text", path: "/", expect: "Hello, World!" },
  { key: "json", path: "/json", expect: '{"message":"Hello, World!"}' },
  { key: "param", path: "/user/42", expect: '{"id":"42"}' },
  { key: "post", path: "/echo", method: "POST", body: BODY, expect: BODY },
];

function start(cmd, file, port) {
  const p = spawn(...onCpu(0, cmd, [join(here, file)]), { env: { ...process.env, PORT: String(port), NODE_ENV: "production" }, stdio: ["ignore", "pipe", "inherit"] });
  return new Promise((ok, fail) => {
    p.stdout.once("data", () => setTimeout(() => ok(p), 200));
    p.once("exit", (c) => fail(new Error(`${file} exited ${c}`)));
  });
}

function load(url, route, secs) {
  const args = ["-z", `${secs}s`, "-c", "64", "--no-tui", "--output-format", "json"];
  if (route.method) args.push("-m", route.method, "-d", route.body, "-T", "application/json");
  const out = execFileSync(...onCpu(1, oha, [...args, url]), { encoding: "utf8", maxBuffer: 1 << 26 });
  const r = JSON.parse(out);
  const ok = r.statusCodeDistribution?.["200"] ?? 0;
  const total = Object.values(r.statusCodeDistribution ?? {}).reduce((a, b) => a + b, 0);
  return { rps: r.summary.requestsPerSec, p50: r.latencyPercentiles.p50 * 1000, p99: r.latencyPercentiles.p99 * 1000, ok, total };
}

async function check(port, route) {
  // A fresh connection each time: a kept-alive one may have been closed by the server while idle.
  const headers = { connection: "close", ...(route.method ? { "content-type": "application/json" } : {}) };
  const res = await fetch(`http://127.0.0.1:${port}${route.path}`, route.method ? { method: "POST", body: route.body, headers } : { headers });
  const body = await res.text();
  if (res.status !== 200 || body !== route.expect) throw new Error(`${route.path}: ${res.status} ${body}`);
}

const results = {};
let port = 16100;
for (let round = 0; round < rounds; round++) {
  // Alternate the order between rounds, so no contender always runs first.
  const order = round % 2 ? [...contenders].reverse() : contenders;
  for (const [rt, name, cmd, file] of order) {
    const p = await start(cmd, file, ++port);
    const r = (results[`${rt}|${name}`] ??= { runtime: rt, name, routes: {}, rss: [] });
    for (const route of routes) {
      await check(port, route);
      const url = `http://127.0.0.1:${port}${route.path}`;
      load(url, route, 1); // warm up (JIT)
      const m = load(url, route, seconds);
      if (m.ok !== m.total) throw new Error(`${rt} ${name} ${route.path}: ${m.total - m.ok} responses were not 200`);
      (r.routes[route.key] ??= []).push(m);
      console.log(rt.padEnd(5), name.padEnd(16), route.key.padEnd(6), Math.round(m.rps).toString().padStart(7), "req/s", "p99", m.p99.toFixed(2), "ms");
    }
    r.rss.push(rss(p.pid));
    p.kill();
    await new Promise((ok) => p.once("exit", ok));
  }
}
const median = (xs) => { const s = [...xs].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
for (const r of Object.values(results)) {
  r.median = Object.fromEntries(Object.entries(r.routes).map(([k, ms]) => [k, { rps: median(ms.map((m) => m.rps)), p99: median(ms.map((m) => m.p99)) }]));
  r.rssMedian = median(r.rss);
}
mkdirSync(join(here, "results"), { recursive: true });
writeFileSync(join(here, "results/server.json"), JSON.stringify({ machine, bun: execFileSync(bun, ["--version"], { encoding: "utf8" }).trim(), seconds, rounds, results }, null, 1));
