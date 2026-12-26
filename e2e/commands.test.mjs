// app/commands: `wingfold kit run`, dist/server/run.js on Node.js, Bun and Deno (arguments, exit codes,
// signals), what the build refuses, dist/server/cron.js, and what the platforms' schedulers get.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { testApp } from "@wingfold/kit/test";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
process.env.WF_BINARY = wf;

const FILES = {
  "app/wf.json": '{ "env": { "GREETING": { "default": "hello" } } }',
  "app/routes/+page.wf": "<h1>Home</h1>\n",
  "app/lib/secret.server.ts": 'export const SECRET = "do-not-ship-this";\n',
  "app/commands/_shared.ts": 'export const shared = "shared-by-commands";\n',
  "app/commands/greet.ts": `import { command, v } from "@wingfold/kit";
import { env } from "../$env.server.ts";
import { SECRET } from "../lib/secret.server.ts";
import { shared } from "./_shared.ts";

export const description = "Says hello";
export const schedule = "0 3 * * 1-5";

export const run = command(
  { times: v.int({ min: 1 }).default(1), dryRun: v.boolean(), to: v.array(v.string()), mood: v.enum(["glad", "sad"]).optional() },
  ({ args, scheduledAt }) => {
    console.log("in-a-command " + JSON.stringify({ ...args, greeting: env.GREETING, secret: SECRET.length, shared, at: scheduledAt?.toISOString() }));
    return args.times;
  },
);
`,
  "app/commands/db/seed.ts": `import type { RunInfo } from "@wingfold/kit";

export async function run({ args }: RunInfo) {
  console.log("x".repeat(200_000) + JSON.stringify(args) + "end");
  // Like the pool of a database: keeps the process alive.
  setInterval(() => {}, 1000);
}
`,
  "app/commands/fail.ts": 'export function run() {\n  throw new Error("it broke");\n}\n',
  "app/commands/wait.ts": `export async function run({ signal }: { signal: AbortSignal }) {
  console.log("waiting");
  await new Promise((_, stop) => {
    const t = setInterval(() => {}, 1000);
    signal.addEventListener("abort", () => { clearInterval(t); console.log("cleaned up"); stop(signal.reason); });
  });
}
`,
};

function project(files = FILES) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "wf-commands-")));
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  }
  writeFileSync(join(dir, "package.json"), '{ "type": "module" }');
  symlinkSync(join(root, "e2e/node_modules"), join(dir, "node_modules"));
  return dir;
}

const env = { ...process.env, VERCEL: "", NETLIFY: "" };
const build = (dir, ...args) => spawnSync(wf, ["kit", "build", "app", "--out", "dist", ...args], { cwd: dir, encoding: "utf8", env });
const has = (program) => spawnSync(program, ["--version"]).status === 0;
/** Every file under a folder, as one text. */
const everything = (dir) => readdirSync(dir, { recursive: true, withFileTypes: true }).filter((e) => e.isFile() && !/\.(br|gz)$/.test(e.name)).map((e) => readFileSync(join(e.parentPath, e.name), "utf8")).join("\n");

let dir;
before(() => {
  dir = project();
  const r = build(dir);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stderr, /commands: db:seed, fail, greet, wait/);
  assert.match(r.stderr, /node dist\/server\/cron\.js/);
});

for (const [program, ...args] of [["node"], ["bun"], ["deno", "run", "-A"]]) {
  test(`dist/server/run.js on ${program}`, { skip: !has(program) && `no ${program}` }, async () => {
    const run = (...a) => spawnSync(program, [...args, "dist/server/run.js", ...a], { cwd: dir, encoding: "utf8", env, timeout: 20_000 });
    const list = run();
    assert.equal(list.status, 0, list.stderr);
    assert.match(list.stdout, /greet\s+Says hello\s+\(0 3 \* \* 1-5 UTC\)/);
    assert.match(list.stdout, /db:seed/);

    const ok = run("greet", "--times", "3", "--dry-run", "--to=ada", "--to", "bob");
    assert.equal(ok.status, 0, ok.stderr);
    assert.deepEqual(JSON.parse(ok.stdout.replace("in-a-command ", "")), { times: 3, dryRun: true, to: ["ada", "bob"], greeting: "hello", secret: 16, shared: "shared-by-commands" });
    assert.match(run("greet").stdout, /"times":1,"dryRun":false,"to":\[\]/);

    for (const [a, message] of [
      [["greet", "--times", "0"], /--times: /],
      [["greet", "--times", "many"], /--times: /],
      [["greet", "--times"], /--times needs a value/],
      [["greet", "--dry-run", "x"], /unexpected argument: x/],
      [["greet", "--dryrun"], /unknown argument: --dryrun/],
      [["greet", "--mood", "odd"], /--mood: Must be one of/],
      [["greet", "--times", "1", "--times", "2"], /given twice/],
      [["db:seed", "--x", "1"], /unknown argument: --x/],
      [["nothing"], /there is no command nothing[\s\S]*Commands:/],
      [["constructor"], /there is no command constructor/],
    ]) {
      const r = run(...a);
      assert.equal(r.status, 2, `${a.join(" ")}: ${r.stdout}${r.stderr}`);
      assert.match(r.stderr, message);
    }

    const help = run("greet", "--help");
    assert.equal(help.status, 0);
    assert.match(help.stdout, /--times <integer>\s+default 1/);
    assert.match(help.stdout, /--mood <glad\|sad>/);
    assert.match(help.stdout, /--dry-run\n/);

    // Ends although a timer still runs, with everything written.
    const seed = run("db:seed");
    assert.equal(seed.status, 0, seed.stderr);
    assert.equal(seed.stdout.length, 200_000 + "{}end\n".length);

    const failed = run("fail");
    assert.equal(failed.status, 1);
    assert.match(failed.stderr, /it broke/);

    for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) {
      const child = spawn(program, [...args, "dist/server/run.js", "wait"], { cwd: dir, env, stdio: ["ignore", "pipe", "inherit"] });
      let out = "";
      const ended = new Promise((ok) => child.on("exit", (c) => ok(c)));
      await new Promise((ok) => child.stdout.on("data", (d) => ((out += d), out.includes("waiting") && ok())));
      child.kill(signal);
      assert.equal(await ended, code, signal);
      assert.match(out, /cleaned up/);
    }
  });
}

test("the browser's files have nothing of the commands, and its code cannot import them", () => {
  const client = everything(join(dir, "dist/client"));
  for (const s of ["in-a-command", "shared-by-commands", "do-not-ship-this", "db:seed"]) assert.ok(!client.includes(s), s);
  assert.ok(!readFileSync(join(dir, "dist/server/app.js"), "utf8").includes("commands"), "the web server does not load them");
  const d = project({ ...FILES, "app/lib/a.ts": 'import { run } from "../commands/greet.ts";\nexport const x = run;\n' });
  const r = build(d);
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /server-only \.\.\/commands\/greet\.ts/);
});

test("without app/commands nothing is written for them", () => {
  const d = project({ "app/routes/+page.wf": "<h1>Home</h1>\n" });
  assert.equal(build(d).status, 0);
  for (const f of ["commands.js", "run.js", "cron.js", "_wf/kit/commands.js", "_wf/kit/run.js", "_wf/kit/schedule.js", "_wf/kit/cron.js"]) assert.ok(!existsSync(join(d, "dist/server", f)), f);
  assert.match(readFileSync(join(d, "dist/server/workers.js"), "utf8"), /export default handler\(app\);/);
  const run = spawnSync(wf, ["kit", "run", "app"], { cwd: d, encoding: "utf8" });
  assert.equal(run.status, 2);
  assert.match(run.stderr, /there are no commands/);
});

test("the build refuses what would not run", () => {
  for (const [file, code, message] of [
    ["app/commands/Bad.ts", "export function run() {}", /"Bad" cannot be part of a command's name/],
    ["app/commands/x.ts", "export const y = 1;", /a command must have/],
    ["app/commands/x.ts", 'const h = 3;\nexport const schedule = `0 ${h} * * *`;\nexport function run() {}', /schedule must be a plain string/],
    ["app/commands/x.ts", 'export const schedule = "0 3 1 * 1";\nexport function run() {}', /cannot be combined/],
    ["app/wf.json", '{ "timezone": "Asia/Tokio" }', /there is no timezone "Asia\/Tokio"/],
  ]) {
    const r = build(project({ "app/routes/+page.wf": "<h1>Home</h1>\n", [file]: code }));
    assert.notEqual(r.status, 0, code);
    assert.match(r.stderr, message);
  }
});

test("wingfold kit run: builds apart from kit dev, gives app/.env, passes the exit code on", async () => {
  writeFileSync(join(dir, "app/.env"), "GREETING=from-dotenv\n");
  const run = (...a) => spawnSync(wf, ["kit", "run", ...a], { cwd: dir, encoding: "utf8", env });
  const r = run("app", "greet", "--times", "2");
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /^in-a-command .*"times":2.*"greeting":"from-dotenv"/);
  assert.equal(run("app", "greet", "--times", "0").status, 2);
  assert.equal(run("app", "fail").status, 1);
  assert.match(run("app").stdout, /Commands:/);
  if (has("bun")) assert.equal(run("--runtime", "bun", "app", "greet").status, 0);
  rmSync(join(dir, "app/.env"));

  // A signal to wingfold alone reaches the command; its build is removed.
  const child = spawn(wf, ["kit", "run", "app", "wait"], { cwd: dir, env, stdio: ["ignore", "pipe", "inherit"] });
  let out = "";
  const ended = new Promise((ok) => child.on("exit", (c) => ok(c)));
  await new Promise((ok) => child.stdout.on("data", (d) => ((out += d), out.includes("waiting") && ok())));
  child.kill("SIGTERM");
  assert.equal(await ended, 143);
  assert.match(out, /cleaned up/);
  assert.deepEqual(readdirSync(join(dir, ".wf")).filter((n) => n.startsWith("run-")), []);
});

test("app.run of @wingfold/kit/test", async () => {
  const app = await testApp({ cwd: dir });
  assert.equal(await app.run("greet", { times: 4 }), 4);
  await assert.rejects(app.run("greet", { times: 0 }), /--times/);
  await assert.rejects(app.run("fail"), /it broke/);
  await assert.rejects(app.run("nothing"), /there is no command/);
});

// -------------------------------------------------------------- schedules

/** Node with a clock 60 times as fast, starting at `from`: a minute is a second. */
function fastCron(d, from) {
  writeFileSync(join(d, "clock.mjs"), `const { now } = Date, start = now(), later = setTimeout;
Date.now = () => ${Date.parse(from)} + (now() - start) * 60;
globalThis.setTimeout = (f, ms, ...a) => later(f, ms / 60, ...a);
`);
  return spawn(process.execPath, ["--import", pathToFileURL(join(d, "clock.mjs")).href, "dist/server/cron.js"], { cwd: d, env, stdio: ["ignore", "pipe", "pipe"] });
}
const at = 'export async function run({ scheduledAt }) { console.log(import.meta.url.match(/(\\w+)\\.js$/)[1] + " at " + scheduledAt.toISOString());';

test("cron.js: at its minute, in the timezone, not twice at once, on after a failure, stops with its commands", { timeout: 60_000 }, async () => {
  const d = project({
    "app/wf.json": '{ "timezone": "Asia/Tokyo" }',
    "app/routes/+page.wf": "<h1>Home</h1>\n",
    "app/commands/daily.ts": `export const schedule = "2 3 * * *";\n${at} }`,
    "app/commands/never.ts": `export const schedule = "2 18 * * *";\n${at} }`,
    "app/commands/fail.ts": 'export const schedule = "* * * * *";\nexport function run() { throw new Error("it broke"); }',
    "app/commands/slow.ts": `export const schedule = "*/2 * * * *";\n${at} await new Promise((r) => setTimeout(r, 2600)); }`,
  });
  assert.equal(build(d).status, 0);
  // 02:59:30 in Tokyo.
  const cron = fastCron(d, "2027-01-04T17:59:30Z");
  let out = "";
  cron.stdout.on("data", (x) => (out += x));
  cron.stderr.on("data", (x) => (out += x));
  const ended = new Promise((ok) => cron.on("exit", (c) => ok(c)));
  await new Promise((r) => setTimeout(r, 7000));
  cron.kill("SIGTERM");
  assert.equal(await ended, 0, out);
  assert.match(out, /4 scheduled commands \(Asia\/Tokyo\)/);
  assert.equal(out.match(/daily at /g)?.length, 1, out);
  assert.match(out, /daily at 2027-01-04T18:02:00\.000Z/);
  assert.doesNotMatch(out, /never at/);
  assert.match(out, /slow: skipped/);
  assert.ok(out.match(/fail: failed \(exit code 1\)/g).length >= 3, out);
});

test("cron.js: a scheduled command that needs arguments stops it at the start", () => {
  const d = project({
    "app/routes/+page.wf": "<h1>Home</h1>\n",
    "app/commands/x.ts": 'import { command, v } from "@wingfold/kit";\nexport const schedule = "* * * * *";\nexport const run = command({ id: v.int() }, () => {});\n',
  });
  assert.equal(build(d).status, 0);
  const r = spawnSync("node", ["dist/server/cron.js"], { cwd: d, encoding: "utf8", timeout: 20_000 });
  assert.equal(r.status, 1, r.stderr);
  assert.match(r.stderr, /x: a command with a schedule runs without arguments: --id/);
});

test("the matcher: fields, timezones, and the hour that comes twice", async () => {
  const { matcher } = await import(pathToFileURL(join(dir, "dist/server/_wf/kit/schedule.js")).href);
  /** The minutes (UTC) in [from, to) when it is due. */
  const due = (schedule, tz, from, to) => {
    const m = matcher(schedule, tz);
    const out = [];
    for (let t = Date.parse(from); t < Date.parse(to); t += 60_000) if (m(t)) out.push(new Date(t).toISOString().slice(5, 16));
    return out;
  };
  assert.deepEqual(due("0-30/15 3 * * *", "UTC", "2027-01-04", "2027-01-05"), ["01-04T03:00", "01-04T03:15", "01-04T03:30"]);
  assert.deepEqual(due("0 3 * * 1", "Asia/Tokyo", "2027-01-01", "2027-01-08"), ["01-03T18:00"]);
  assert.deepEqual(due("0 0 1 * *", "Asia/Kolkata", "2027-01-15", "2027-03-15"), ["01-31T18:30", "02-28T18:30"]);
  // New York, 7 November 2027: 01:30 comes at 05:30 and at 06:30 UTC.
  assert.deepEqual(due("30 1 * * *", "America/New_York", "2027-11-07", "2027-11-08"), ["11-07T05:30"]);
  assert.equal(due("30 * * * *", "America/New_York", "2027-11-07", "2027-11-08").length, 24);
});

test("Workers: the scheduled handler, and the triggers the Wrangler configuration needs", async () => {
  const d = project({
    "app/wf.json": '{ "timezone": "America/New_York" }',
    "app/routes/+page.wf": "<h1>Home</h1>\n",
    "app/commands/a.ts": `export const schedule = "0 3 * * 1";\n${at} (globalThis.ran ??= []).push("a"); }`,
    "app/commands/b.ts": 'export const schedule = "0 3 * * 1";\nexport function run() { (globalThis.ran ??= []).push("b"); if (globalThis.breaks) throw new Error("b broke"); }',
  });
  writeFileSync(join(d, "wrangler.toml"), 'main = "dist/server/workers.js"\n');
  const first = build(d);
  assert.equal(first.status, 0, first.stderr);
  assert.match(first.stderr, /warning: wrangler\.toml lacks cron triggers/);
  assert.match(first.stderr, /crons = \["0 7,8 \* \* MON"\]/);
  writeFileSync(join(d, "wrangler.toml"), '[triggers]\ncrons = ["0 7,8 * * MON"]\n');
  assert.doesNotMatch(build(d).stderr, /warning/);
  assert.match(readFileSync(join(d, "dist/server/workers.js"), "utf8"), /const crons = \{"0 7,8 \* \* MON":\["a","b"\]\}/);
  const { workersScheduled } = await import(pathToFileURL(join(d, "dist/server/_wf/kit/schedule.js")).href);
  const { commands, timezone } = await import(pathToFileURL(join(d, "dist/server/commands.js")).href);
  const scheduled = workersScheduled(commands, { "0 7,8 * * MON": ["a", "b"] }, timezone);
  const fire = (time, cron = "0 7,8 * * MON") => scheduled({ cron, scheduledTime: Date.parse(time) });
  // In winter 03:00 is 08:00 UTC: the trigger at 07:00 runs nothing.
  await fire("2027-01-04T07:00:00Z");
  assert.equal(globalThis.ran, undefined);
  await fire("2027-01-04T08:00:03Z");
  assert.deepEqual(globalThis.ran.sort(), ["a", "b"]);
  await assert.rejects(fire("2027-01-04T08:00:00Z", "0 8 * * *"), /no command has the cron trigger/);
  globalThis.breaks = true;
  await assert.rejects(fire("2027-01-04T08:00:00Z"), /failed: b/);
});

test("Vercel: a private function for the schedules, on production only", async () => {
  const d = project({ ...FILES, "app/commands/db/tidy.ts": 'export const schedule = "0 4 * * *";\nexport function run() { globalThis.tidied = true; }\n' });
  writeFileSync(join(d, "app/wf.json"), '{ "timezone": "Asia/Tokyo" }');
  writeFileSync(join(d, "app/commands/greet.ts"), 'export const schedule = "0 3 * * 1-5";\nexport function run({ scheduledAt }) { globalThis.greeted = scheduledAt; if (globalThis.fails) throw new Error("no"); }\n');
  const r = build(d, "--adapter", "vercel");
  assert.equal(r.status, 0, r.stderr);
  const out = join(d, ".vercel/output");
  const config = JSON.parse(readFileSync(join(out, "config.json"), "utf8"));
  assert.deepEqual(config.schedules, {
    db_tidy: { schedule: "0 4 * * *", timezone: "Asia/Tokyo", function: "_wf/schedule" },
    greet: { schedule: "0 3 * * 1-5", timezone: "Asia/Tokyo", function: "_wf/schedule" },
  });
  const func = join(out, "functions/_wf/schedule.func");
  assert.deepEqual(JSON.parse(readFileSync(join(func, ".vc-config.json"), "utf8")).experimentalTriggers, [{ type: "schedule/v1beta" }]);
  const { default: handler } = await import(pathToFileURL(join(func, "index.mjs")).href);
  const call = async (name) => {
    const res = { statusCode: 0, end() {} };
    await handler({ headers: { "ce-vssschedulename": name, "ce-vssscheduledat": "2027-01-03T18:00:00.000Z" } }, res);
    return res.statusCode;
  };
  delete process.env.VERCEL_ENV;
  assert.equal(await call("greet"), 500, "not known to be production");
  process.env.VERCEL_ENV = "preview";
  assert.equal(await call("greet"), 204);
  assert.equal(globalThis.greeted, undefined);
  process.env.VERCEL_ENV = "production";
  assert.equal(await call("greet"), 200);
  assert.equal(globalThis.greeted.toISOString(), "2027-01-03T18:00:00.000Z");
  assert.equal(await call("db_tidy"), 200);
  assert.equal(globalThis.tidied, true);
  assert.equal(await call("other"), 400);
  globalThis.fails = true;
  assert.equal(await call("greet"), 500);
  delete process.env.VERCEL_ENV;
});

test("Vercel: the pages' function has nothing of the commands, their function nothing of the pages", async () => {
  const lib = (name) => `import { value } from "${name}";\nimport { both } from "for-both";\nexport const x = value + both;\n`;
  const d = project({
    "app/lib/page.server.ts": lib("for-pages"),
    "app/lib/command.server.ts": lib("for-commands"),
    "app/lib/shared.server.ts": 'export { both } from "for-both";\n',
    "app/routes/api/+server.ts": 'import { x } from "../../lib/page.server.ts";\nimport { both } from "../../lib/shared.server.ts";\nexport const GET = () => ({ x, both });\n',
    "app/commands/report.ts": 'import { x } from "../lib/command.server.ts";\nimport { both } from "../lib/shared.server.ts";\nexport const schedule = "0 3 * * *";\nexport function run() { globalThis.reported = x + both; }\n',
  });
  // (node_modules is a link to e2e's: the packages go in a folder above the server's files.)
  rmSync(join(d, "node_modules"));
  const pack = (name, code, dependencies = {}) => {
    mkdirSync(join(d, "node_modules", name), { recursive: true });
    writeFileSync(join(d, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", type: "module", main: "index.js", dependencies }));
    writeFileSync(join(d, "node_modules", name, "index.js"), code);
  };
  pack("for-pages", 'export const value = "p";');
  pack("for-commands", 'export { value } from "deep";', { deep: "1" });
  pack("deep", 'export const value = "c";');
  pack("for-both", 'export const both = "b";');
  const r = build(d, "--adapter", "vercel");
  assert.equal(r.status, 0, r.stderr);
  const functions = join(d, ".vercel/output/functions");
  const packages = (f) => readdirSync(join(functions, f, "node_modules")).sort();
  assert.deepEqual(packages("index.func"), ["for-both", "for-pages"]);
  assert.deepEqual(packages("_wf/schedule.func"), ["deep", "for-both", "for-commands"]);
  for (const f of ["commands.js", "run.js", "cron.js", "app/commands", "app/lib/command.server.js", "_wf/kit/schedule.js"]) {
    const path = join(functions, "index.func/server", f);
    assert.ok(!existsSync(path) || !readdirSync(path).length, f);
  }
  assert.ok(!existsSync(join(functions, "_wf/schedule.func/server/app.js")));
  assert.match(r.stderr, /npm packages put in the function: for-both, for-pages/);

  // Both still run, from their own files alone.
  rmSync(join(d, "node_modules"), { recursive: true });
  rmSync(join(d, "dist"), { recursive: true });
  const { default: page } = await import(pathToFileURL(join(functions, "index.func/index.mjs")).href);
  const server = createServer(page);
  await new Promise((ok) => server.listen(0, ok));
  assert.deepEqual(await (await fetch(`http://127.0.0.1:${server.address().port}/api`)).json(), { x: "pb", both: "b" });
  server.close();
  const { default: schedule } = await import(pathToFileURL(join(functions, "_wf/schedule.func/index.mjs")).href);
  process.env.VERCEL_ENV = "production";
  const res = { statusCode: 0, end() {} };
  await schedule({ headers: { "ce-vssschedulename": "report" } }, res);
  delete process.env.VERCEL_ENV;
  assert.equal(res.statusCode, 200);
  assert.equal(globalThis.reported, "cbb");
});

test("Netlify: a scheduled function per command, in UTC; one that is gone does not stay", async () => {
  const d = project({
    "app/wf.json": '{ "timezone": "Asia/Tokyo" }',
    "app/routes/+page.wf": "<h1>Home</h1>\n",
    "app/commands/db/tidy.ts": 'export const schedule = "* * * * *";\nexport function run({ scheduledAt }) { globalThis.netlify = scheduledAt; }\n',
    "app/commands/old.ts": 'export const schedule = "0 3 * * *";\nexport function run() {}\n',
  });
  const files = () => readdirSync(join(d, ".netlify/v1/functions")).sort();
  assert.equal(build(d, "--adapter", "netlify").status, 0);
  assert.deepEqual(files(), ["wf-cron-db_tidy.mjs", "wf-cron-old.mjs", "wf-server.mjs"]);
  assert.match(readFileSync(join(d, ".netlify/v1/functions/wf-cron-old.mjs"), "utf8"), /schedule: "0 18 \* \* \*"/);
  const { default: run } = await import(pathToFileURL(join(d, ".netlify/v1/functions/wf-cron-db_tidy.mjs")).href);
  await run();
  assert.equal(globalThis.netlify.getUTCSeconds(), 0);
  rmSync(join(d, "app/commands/old.ts"));
  assert.equal(build(d, "--adapter", "netlify").status, 0);
  assert.deepEqual(files(), ["wf-cron-db_tidy.mjs", "wf-server.mjs"]);
});
