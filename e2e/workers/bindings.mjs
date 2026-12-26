// `wingfold kit run` of an app on Workers: `cloudflare:workers` has the bindings of the Wrangler
// configuration, with the data in the project's .wrangler, from the project's own Wrangler.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";

const root = resolve(import.meta.dirname, "../..");
const dir = realpathSync(mkdtempSync(join(tmpdir(), "wf-bindings-")));
const write = (path, text) => {
  mkdirSync(join(dir, path, ".."), { recursive: true });
  writeFileSync(join(dir, path), text);
};
write("package.json", '{ "type": "module" }');
write("app/routes/+page.wf", "<h1>Home</h1>\n");
write("app/lib/cache.server.ts", 'import { env } from "cloudflare:workers";\nexport const { CACHE, DB } = env as any;\n');
write(
  "app/commands/count.ts",
  `import { CACHE, DB } from "../lib/cache.server.ts";
export async function run() {
  await DB.exec("create table if not exists t (x)");
  await DB.prepare("insert into t values (1)").run();
  await CACHE.put("n", String((await DB.prepare("select count(*) n from t").first()).n));
  console.log("n=" + (await CACHE.get("n")));
}
`,
);
write("app/commands/hang.ts", 'import "../lib/cache.server.ts";\nexport async function run() { console.log("waiting"); await new Promise(() => setInterval(() => {}, 1000)); }\n');
write("app/commands/plain.ts", 'export function run() { console.log("plain"); }\n');
write(
  "wrangler.toml",
  'name = "bindings"\nmain = "dist/server/workers.js"\ncompatibility_date = "2025-09-01"\n[[kv_namespaces]]\nbinding = "CACHE"\nid = "cache"\n[[d1_databases]]\nbinding = "DB"\ndatabase_name = "db"\ndatabase_id = "db"\n',
);
const wrangler = join(dir, "node_modules/wrangler");
mkdirSync(join(dir, "node_modules"));
symlinkSync(join(import.meta.dirname, "node_modules/wrangler"), wrangler);

const wf = join(root, "target/debug/wingfold");
const run = (name, cwd = dir) => spawnSync(wf, ["kit", "run", join(dir, "app"), name], { cwd, encoding: "utf8", timeout: 60_000 });
/** How many workerd processes there are (Linux). */
const workerds = () =>
  process.platform !== "linux"
    ? 0
    : readdirSync("/proc").filter((p) => {
        try {
          return /^\d+$/.test(p) && readFileSync(`/proc/${p}/cmdline`, "utf8").includes("workerd");
        } catch {
          return false; // ended meanwhile
        }
      }).length;
const before = workerds();

const first = run("count");
assert.equal(first.status, 0, first.stderr);
assert.match(first.stdout, /n=1/);
// The data stays, and is the project's from any folder.
const elsewhere = mkdtempSync(join(tmpdir(), "wf-elsewhere-"));
assert.match(run("count", elsewhere).stdout, /n=2/);
assert.ok(!existsSync(join(elsewhere, ".wrangler")));
// The same data as Wrangler's.
const d1 = execFileSync(process.execPath, [join(wrangler, "bin/wrangler.js"), "d1", "execute", "db", "--local", "--json", "--command", "select count(*) n from t"], { cwd: dir, encoding: "utf8" });
assert.match(d1, /"n": 2/);

// Stopped by force (the second signal), Wrangler's process ends too.
const child = spawn(wf, ["kit", "run", "app", "hang"], { cwd: dir, stdio: ["ignore", "pipe", "inherit"] });
let out = "";
await new Promise((ok) => child.stdout.on("data", (d) => ((out += d), out.includes("waiting") && ok())));
const ended = new Promise((ok) => child.on("exit", ok));
child.kill("SIGTERM");
await new Promise((r) => setTimeout(r, 1000));
child.kill("SIGTERM");
assert.equal(await ended, 143);
await new Promise((r) => setTimeout(r, 1000));
assert.equal(workerds(), before, "no workerd stays");

// Without Wrangler: said so, and only to commands that need it.
renameSync(wrangler, wrangler + "-away");
assert.match(run("count").stderr, /npm install -D wrangler/);
assert.equal(run("plain").stdout, "plain\n");
renameSync(wrangler + "-away", wrangler);
renameSync(join(dir, "wrangler.toml"), join(dir, "other.toml"));
assert.match(run("count").stderr, /there is no Wrangler configuration/);
console.log("wingfold kit run has the bindings of Workers");
