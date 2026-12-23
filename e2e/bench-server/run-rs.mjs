// Wingfold Kit's TypeScript server (Node, Bun) against its Rust server (bench-rs, the
// same routes): requests per second, p99 latency and peak memory, with oha
// (64 connections). Usage: node run-rs.mjs [seconds] [rounds]
// Needs: oha on the PATH (or OHA), `cargo build --release -p bench-rs -p wingfold_cli`.
// Other Rust servers (rs-others: axum and actix-web by hand, Leptos and Dioxus
// rendering the page), when built: `cd rs-others && cargo build --release`.
import { spawn, execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const here = import.meta.dirname;
const seconds = Number(process.argv[2] ?? 5);
const rounds = Number(process.argv[3] ?? 2);
const oha = process.env.OHA ?? "oha";
const release = join(here, "../../target/release");
execFileSync(join(release, "wingfold"), ["kit", "build", join(here, "app"), "--out", join(here, "dist")], { stdio: "pipe" });

const contenders = [
  ["Node", "wingfold kit (TypeScript)", process.execPath, [join(here, "dist/server/node.js")]],
  ["Bun", "wingfold kit (TypeScript)", join(here, "../node_modules/.bin/bun"), [join(here, "dist/server/bun.js")]],
  ["Rust", "wingfold kit (Rust)", join(release, "bench-rs"), []],
];
const others = join(here, "rs-others/target/release/bench-rs-others");
if (existsSync(others)) {
  contenders.push(
    ["Rust", "axum (handwritten HTML)", others, ["axum"]],
    ["Rust", "actix-web (handwritten HTML)", others, ["actix"]],
    ["Rust", "axum + Leptos 0.8 SSR", others, ["leptos"]],
    ["Rust", "axum + Dioxus 0.7 SSR", others, ["dioxus"]],
  );
}
const routes = ["/", "/json", "/users/42", "/page/7"];

function start(cmd, args, port) {
  const p = spawn(cmd, args, { env: { ...process.env, PORT: String(port), NODE_ENV: "production" }, stdio: ["ignore", "pipe", "inherit"] });
  return new Promise((ok) => p.stdout.once("data", () => ok(p)));
}

/** Peak resident memory of a process so far (MB). */
const peak = (pid) => Number(readFileSync(`/proc/${pid}/status`, "utf8").match(/VmHWM:\s+(\d+)/)[1]) / 1024;

function load(url, secs) {
  const out = execFileSync(oha, ["-z", `${secs}s`, "-c", "64", "--no-tui", "--output-format", "json", url], { encoding: "utf8", maxBuffer: 1 << 26 });
  const r = JSON.parse(out);
  const ok = r.statusCodeDistribution?.["200"] ?? 0;
  const total = Object.values(r.statusCodeDistribution ?? {}).reduce((a, b) => a + b, 0);
  return { rps: r.summary.requestsPerSec, p99: r.latencyPercentiles.p99 * 1000, ok, total };
}

const results = {};
let port = 5500;
for (let round = 0; round < rounds; round++) {
  for (const [rt, name, cmd, args] of contenders) {
    const p = await start(cmd, args, ++port);
    const key = `${rt}|${name}`;
    const res = (results[key] ??= { rps: {}, p99: {}, mem: [] });
    for (const r of routes) {
      const url = `http://127.0.0.1:${port}${r}`;
      load(url, 1); // warm up (JIT)
      const { rps, p99, ok, total } = load(url, seconds);
      if (ok !== total) throw new Error(`${key} ${r}: ${total - ok} responses were not 200`);
      (res.rps[r] ??= []).push(rps);
      (res.p99[r] ??= []).push(p99);
    }
    res.mem.push(peak(p.pid));
    p.kill();
    await new Promise((ok) => p.once("exit", ok));
  }
}

const best = (xs) => Math.max(...xs);
const fmt = (n) => Math.round(n).toLocaleString("en-US");
console.log(`| Runtime | Server | ${routes.join(" | ")} | p99 of /page/7 | Peak memory |`);
console.log(`|---|---|${routes.map(() => "---:").join("|")}|---:|---:|`);
for (const [key, r] of Object.entries(results)) {
  const [rt, name] = key.split("|");
  console.log(`| ${rt} | ${name} | ${routes.map((x) => fmt(best(r.rps[x]))).join(" | ")} | ${Math.min(...r.p99["/page/7"]).toFixed(2)} ms | ${fmt(Math.max(...r.mem))} MB |`);
}
