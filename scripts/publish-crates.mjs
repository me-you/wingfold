// Publishes the workspace's crates to crates.io, one by one in the order of their
// dependencies (release.yml; CARGO_REGISTRY_TOKEN).
//
// crates.io takes 5 new crates at once, then one every 10 minutes (new versions of
// existing crates: 30, then one a minute), and `cargo publish --workspace` stops at
// that limit. This waits as long as crates.io says and goes on. Run again after a
// failure, it skips what is there already.
//
//   node scripts/publish-crates.mjs          publish
//   node scripts/publish-crates.mjs --list   only print the crates in their order
import { execFileSync, spawnSync } from "node:child_process";
import { realpathSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");

/** The crates to publish (those without `publish = false`), each after the ones it depends on. */
export function crates() {
  const meta = JSON.parse(execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }));
  const all = new Map(meta.packages.filter((p) => p.publish === null || p.publish.length).map((p) => [p.name, p]));
  const out = [];
  const add = (p) => {
    if (out.includes(p)) return;
    for (const d of p.dependencies) if (d.kind !== "dev" && all.has(d.name)) add(all.get(d.name));
    out.push(p);
  };
  for (const p of all.values()) add(p);
  return out.map(({ name, version }) => ({ name, version }));
}

/** How long to wait (ms) when cargo's output is crates.io's rate limit; null for any other error. */
export function retryAfter(output, now = Date.now()) {
  if (!/\b429\b|too many (new )?(crates|versions|updates)/i.test(output)) return null;
  const at = Date.parse(/try again after (.+? GMT)/i.exec(output)?.[1] ?? "");
  // (a little later than it says; 10 minutes when it says nothing)
  return Number.isNaN(at) ? 600_000 : Math.max(at - now, 0) + 5_000;
}

/** `published(crate)`, `publish(crate)` → { ok, output } and `sleep(ms)` come from outside: the tests have their own. */
export async function publishAll(list, { published, publish, sleep, log = console.log }) {
  for (const c of list) {
    const id = `${c.name} ${c.version}`;
    if (await published(c)) {
      log(`${id} is published`);
      continue;
    }
    for (let tries = 1; ; tries++) {
      const r = await publish(c);
      if (r.ok) break;
      const wait = retryAfter(r.output);
      if (wait === null || tries === 10) throw new Error(`${id} was not published\n${r.output}`);
      log(`crates.io's limit: ${id} again in ${Math.ceil(wait / 60_000)} min`);
      await sleep(wait);
    }
    // The next crates need it in the index.
    for (let i = 0; !(await published(c)); i++) {
      if (i === 60) throw new Error(`${id} was uploaded but is not in the index after 10 minutes: run this again`);
      await sleep(10_000);
    }
    log(`${id}: published`);
  }
}

/** Is this version in crates.io's index? */
async function published({ name, version }) {
  const res = await fetch(`https://index.crates.io/${name.slice(0, 2)}/${name.slice(2, 4)}/${name}`, { cache: "no-store" });
  if (res.status === 404) return false;
  if (!res.ok) throw new Error(`crates.io's index: ${res.status} for ${name}`);
  return (await res.text()).split("\n").some((l) => l && JSON.parse(l).vers === version);
}

/** (--no-verify: release.yml has built every crate as packed before anything is published.) */
function publish({ name }) {
  const r = spawnSync("cargo", ["publish", "--locked", "--no-verify", "-p", name], { cwd: root, encoding: "utf8" });
  const output = r.error?.message ?? r.stdout + r.stderr;
  process.stderr.write(output);
  return { ok: r.status === 0, output };
}

if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  const list = crates();
  if (process.argv.includes("--list")) for (const c of list) console.log(`${c.name} ${c.version}`);
  else await publishAll(list, { published, publish, sleep: (ms) => new Promise((r) => setTimeout(r, ms)) });
}
