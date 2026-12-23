// Requests per second for the same four routes on every contender, measured
// with oha (64 connections). Usage: node run.mjs [seconds] [rounds]
// Needs: `wingfold kit build app --out dist` done (npm run bench does it), oha on
// the PATH or in OHA, bun in ../node_modules/.bin.
import { spawn, execFileSync } from "node:child_process";
import { join } from "node:path";

const here = import.meta.dirname;
const seconds = Number(process.argv[2] ?? 4);
const rounds = Number(process.argv[3] ?? 2);
const oha = process.env.OHA ?? "oha";
const bun = join(here, "../node_modules/.bin/bun");
const node = process.execPath;
execFileSync(join(here, "../../target/release/wingfold"), ["kit", "build", join(here, "app"), "--out", join(here, "dist")], { stdio: "pipe" });

const contenders = [
  ["Bun", "wingfold kit", bun, "dist/server/bun.js"],
  ["Bun", "Elysia", bun, "elysia.mjs"],
  ["Bun", "Hono", bun, "hono.mjs"],
  ["Bun", "plain Bun.serve", bun, "bare.mjs"],
  ["Node", "wingfold kit", node, "dist/server/node.js"],
  ["Node", "Elysia", node, "elysia.mjs"],
  ["Node", "Hono", node, "hono.mjs"],
  ["Node", "plain node:http", node, "bare.mjs"],
];
const routes = ["/", "/json", "/users/42", "/page/7"];

function start(cmd, file, port) {
  const p = spawn(cmd, [join(here, file)], { env: { ...process.env, PORT: String(port), NODE_ENV: "production" }, stdio: ["ignore", "pipe", "inherit"] });
  return new Promise((ok) => p.stdout.once("data", () => ok(p)));
}

function load(url, secs) {
  const out = execFileSync(oha, ["-z", `${secs}s`, "-c", "64", "--no-tui", "--output-format", "json", url], { encoding: "utf8", maxBuffer: 1 << 26 });
  const r = JSON.parse(out);
  const ok = r.statusCodeDistribution?.["200"] ?? 0;
  return { rps: r.summary.requestsPerSec, ok, total: Object.values(r.statusCodeDistribution ?? {}).reduce((a, b) => a + b, 0) };
}

const results = {};
let port = 5100;
for (let round = 0; round < rounds; round++) {
  for (const [rt, name, cmd, file] of contenders) {
    const p = await start(cmd, file, ++port);
    for (const r of routes) {
      const url = `http://127.0.0.1:${port}${r}`;
      load(url, 1); // warm up (JIT)
      const { rps, ok, total } = load(url, seconds);
      if (ok !== total) throw new Error(`${rt} ${name} ${r}: ${total - ok} responses were not 200`);
      ((results[`${rt}|${name}`] ??= {})[r] ??= []).push(rps);
    }
    p.kill();
    await new Promise((ok) => p.once("exit", ok));
  }
}

const fmt = (xs) => {
  const lo = Math.round(Math.min(...xs) / 100) * 100;
  const hi = Math.round(Math.max(...xs) / 100) * 100;
  return lo === hi ? `${lo.toLocaleString()}` : `${lo.toLocaleString()}–${hi.toLocaleString()}`;
};
console.log(`| Runtime | Server | ${routes.join(" | ")} |`);
console.log(`|---|---|${routes.map(() => "---").join("|")}|`);
for (const [key, byRoute] of Object.entries(results)) {
  const [rt, name] = key.split("|");
  console.log(`| ${rt} | ${name} | ${routes.map((r) => fmt(byRoute[r])).join(" | ")} |`);
}
