// `wingfold test`: the app is built once and the test files share processes, but not what they
// leave behind (the app's modules, the page, process.env, hooks); failures, files that do not
// load, --name, --isolate and the exit codes.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const root = resolve(import.meta.dirname, "..");
const bin = join(root, "target/debug", process.platform === "win32" ? "wingfold.exe" : "wingfold");
const kit = JSON.stringify(pathToFileURL(join(root, "packages/kit/test/index.js")).href);
let dir;

function write(files) {
  for (const [f, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, f)), { recursive: true });
    writeFileSync(join(dir, f), text);
  }
}

function run(args = [], env = {}) {
  const { TEST_DATABASE_URL: _, GITHUB_ACTIONS: __, ...clean } = process.env;
  const r = spawnSync(bin, ["test", "--reporter", "tap", ...args], { cwd: dir, encoding: "utf8", env: { ...clean, ...env }, timeout: 60_000 });
  const n = (k) => Number(new RegExp(`^# ${k} (\\d+)`, "m").exec(r.stdout)?.[1]);
  return { code: r.status, out: r.stdout, err: r.stderr, text: r.stdout + r.stderr, tests: n("tests"), pass: n("pass"), fail: n("fail") };
}

const head = `import { test, before, beforeEach, after, describe, mock } from "node:test";
import assert from "node:assert/strict";
import { testApp } from ${kit};
`;

before(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), "wf-test-command-")));
  symlinkSync(join(root, "e2e/node_modules"), join(dir, "node_modules"), "junction");
  write({
    "package.json": `{ "type": "module" }`,
    "app/routes/+page.wf": "<h1>Welcome</h1>\n",
    "app/lib/state.server.ts": `export const url = process.env.DATABASE_URL ?? "none";\nexport const rows: string[] = [];\n`,
    "app/routes/api/rows/+server.ts": `import { rows, url } from "../../../lib/state.server.ts";
export const GET = () => ({ rows, url });
export const POST = async (ctx: any) => { rows.push((await ctx.req.json()).name); return { ok: true }; };\n`,
    "app/lib/Counter.wf": `<script lang="ts">\n  let count = $state(0)\n</script>\n<button onclick={() => count++}>Clicks: {count}</button>\n`,
  });
});

const fresh = (files) => {
  rmSync(join(dir, "tests"), { recursive: true, force: true });
  write(Object.fromEntries(Object.entries(files).map(([f, t]) => [`tests/${f}`, t])));
};

/** The same file twice: the second one finds nothing of the first. */
const alone = (name) => `${head}
let runs = 0;
let app: any;
beforeEach(() => { runs++; });
before(async () => {
  assert.equal(process.env.DATABASE_URL, undefined);
  process.env.DATABASE_URL = "${name}";
  app = await testApp();
});
after(async () => { assert.equal((await (await app.get("/api/rows")).json()).rows.length, 1, "the app is still there"); });
test("the app's state is this file's", async () => {
  assert.deepEqual(await (await app.get("/api/rows")).json(), { rows: [], url: "${name}" });
  await app.post("/api/rows", { name: "x" });
});
test("the page is this file's", async () => {
  assert.equal(globalThis.document, undefined);
  const c = await app.render("app/lib/Counter.wf");
  assert.equal(document.body.children.length, 1);
  await c.click("button");
  await c.click("button");
  assert.equal(c.text, "Clicks: 2");
  localStorage.setItem("left", "behind"); // (and the component is not destroyed)
});
describe("group", () => {
  test("a slow one", async () => {
    await new Promise((r) => setTimeout(r, 30));
    assert.equal(runs, 3, "only this file's beforeEach");
  });
});
`;

test("files share a process and nothing else", () => {
  fresh({
    "a.test.ts": alone("a"),
    "b.test.ts": alone("b"),
    "c.test.ts": `${head}
test("mocks and the folder are put back", () => { mock.method(Math, "random", () => 7); process.chdir("tests"); });`,
    "d.test.ts": `${head}
test("mocks and the folder were put back", () => { assert.notEqual(Math.random(), 7); assert.ok(!process.cwd().endsWith("tests")); });`,
  });
  const r = run(["--workers", "1"]);
  assert.equal(r.code, 0, r.text);
  assert.deepEqual([r.tests, r.pass, r.fail], [8, 8, 0], r.text);
  assert.match(r.out, /# Subtest: tests\/a\.test\.ts/);
  assert.deepEqual(readdirSync(join(dir, ".wf")), [], "nothing is left");
  // Two processes: the same.
  const two = run(["--workers", "2"]);
  assert.deepEqual([two.code, two.tests, two.fail], [0, 8, 0], two.text);
});

test("failures: a test, a file that does not load; the others still run", () => {
  fresh({
    "a.test.ts": `${head}test("bad", async () => { await new Promise((r) => setTimeout(r, 10)); assert.equal(1, 2); });`,
    "b.test.ts": `import "./nowhere.ts";`,
    "c.test.ts": `${head}test("good", () => {});`,
  });
  const r = run();
  assert.equal(r.code, 1, r.text);
  assert.match(r.out, /not ok \d+ - bad/);
  assert.match(r.out, /Cannot find module .*nowhere\.ts/);
  assert.match(r.out, /\n\s+ok \d+ - good/);
  // A file that does not load is a failure on its own, too.
  assert.equal(run(["tests/b.test.ts"]).code, 1);
  assert.equal(run(["tests/c.test.ts"]).code, 0);
});

test("--name: by text or /regex/, within groups, without the files that have none", () => {
  fresh({
    "a.test.ts": `${head}
describe("sign in", () => { test("works", () => {}); test.skip("later", () => {}); });
test("sign out", () => {});
test("other", () => { throw new Error("not asked for"); });`,
    "b.test.ts": `import test from "node:test";\ntest("other", () => { throw new Error("not asked for"); });`,
  });
  const r = run(["--name", "sign"]);
  assert.deepEqual([r.code, r.tests, r.pass], [0, 3, 2], r.text);
  assert.doesNotMatch(r.out, /b\.test\.ts/);
  assert.equal(run(["--name", "/^SIGN O/i"]).tests, 1);
  const none = run(["--name", "nothing"]);
  assert.equal(none.code, 2);
  assert.match(none.err, /no test matches nothing/);
});

test("--frontend and --backend: every test is on one side, also in a file with both", () => {
  fresh({
    "both.test.ts": `${head}
const app = await testApp();
test("an endpoint", async () => { assert.equal((await app.get("/api/rows")).status, 200); assert.equal(globalThis.document, undefined); });
describe("group", () => {
  test("a component", async () => { assert.equal((await app.render("app/lib/Counter.wf")).text, "Clicks: 0"); });
  test("a page", async () => { assert.match((await app.page("/")).html, /Welcome/); });
});`,
    "api.test.ts": `${head}test("only an endpoint", () => {});`,
    // By a helper: the file says it.
    "helper.test.ts": `// @wingfold-test frontend\n${head}const open = async () => (await testApp()).render("app/lib/Counter.wf");\ntest("by a helper", async () => { await open(); });`,
  });
  const names = (r) => [...r.out.matchAll(/ok \d+ - (an? \w+|only an endpoint|by a helper)$/gm)].map((m) => m[1]).sort();
  const front = run(["--frontend"]);
  assert.deepEqual([front.code, names(front)], [0, ["a component", "by a helper"]], front.text);
  const back = run(["--backend"]);
  assert.deepEqual([back.code, names(back)], [0, ["a page", "an endpoint", "only an endpoint"]], back.text);
  assert.equal(run().tests, front.tests + back.tests);
  assert.equal(run(["--backend", "--name", "group"]).tests, 1);
  assert.equal(run(["--frontend", "--backend"]).code, 2);
  const none = run(["--frontend", "tests/api.test.ts"]);
  assert.equal(none.code, 2);
  assert.match(none.err, /there are no frontend tests/);
});

test("a process of its own: --isolate, or the comment in a file", () => {
  const leave = `test("leaves something", () => { assert.equal((globalThis as any).left, undefined); (globalThis as any).left = 1; });`;
  fresh({ "a.test.ts": head + leave, "b.test.ts": head + leave });
  assert.equal(run(["--workers", "1"]).code, 1, "globalThis is shared");
  assert.equal(run(["--isolate"]).code, 0);
  fresh({ "a.test.ts": head + leave, "b.test.ts": `// @wingfold-test isolate\n${head}${leave}` });
  const r = run(["--workers", "1"]);
  assert.equal(r.code, 0, r.text);
});

test("something left open: the tests end, and it is said", () => {
  fresh({ "a.test.ts": `${head}test("opens", () => { setInterval(() => {}, 1000); });\ntest("fails", () => { assert.fail(); });` });
  const r = run();
  assert.equal(r.code, 1, r.text);
  assert.equal(r.tests, 2);
  assert.match(r.text, /something keeps the process open \(Timeout\)/);
});

test("what cannot run: exit code 2", () => {
  fresh({});
  assert.deepEqual([run().code, run(["--nope"]).code, run(["nowhere"]).code, run(["--app", "other"]).code], [2, 2, 2, 2]);
  assert.match(run().err, /no test files/);
  fresh({ "a.test.ts": `${head}test("x", () => {});` });
  write({ "app/routes/broken/+page.wf": "{#if}\n" });
  const r = run();
  rmSync(join(dir, "app/routes/broken"), { recursive: true });
  assert.equal(r.code, 2);
  assert.match(r.err, /broken/);
});

test("WF_TEST_WORKER: a number no other running process has", () => {
  const one = `test("n", async () => {
  const n = Number(process.env.WF_TEST_WORKER);
  assert.ok(n >= 1 && n <= 2, String(n));
  const lock = "tests/lock-" + n;
  mkdirSync(lock);
  await new Promise((r) => setTimeout(r, 100));
  rmdirSync(lock);
});`;
  const files = Object.fromEntries([1, 2, 3, 4, 5].map((i) => [`${i}.test.ts`, `import { mkdirSync, rmdirSync } from "node:fs";\n${head}${one}`]));
  fresh(files);
  const r = run(["--isolate", "--workers", "2"]);
  assert.deepEqual([r.code, r.tests], [0, 5], r.text);
});

test("GitHub Actions: a failure is shown at its line", () => {
  fresh({ "a.test.ts": `${head}test("sums, all", () => {\n  assert.equal(1 + 1, 3);\n});` });
  const r = run([], { GITHUB_ACTIONS: "true" });
  assert.match(r.err, /^::error file=tests\/a\.test\.ts,line=5,title=sums%2C all::Expected values to be strictly equal:%0A/m);
  assert.doesNotMatch(run().err, /::error/);
});

test("--watch: a changed test file runs alone, another file runs all; not in a CI", { timeout: 60_000 }, async () => {
  assert.equal(run(["--watch"], { CI: "true" }).code, 2);
  fresh({ "a.test.ts": `${head}test("one", () => {});`, "b.test.ts": `${head}test("two", () => { writeFileSync("tests/out.txt", String(Date.now())); });`.replace("import {", `import { writeFileSync } from "node:fs";\nimport {`) });
  const { NODE_TEST_CONTEXT: _, CI: __, TEST_DATABASE_URL: ___, ...env } = process.env;
  const child = spawn(bin, ["test", "--watch", "--reporter", "tap"], { cwd: dir, env });
  let out = "";
  child.stdout.on("data", (d) => { out += d; });
  child.stderr.on("data", (d) => { out += d; });
  const ended = new Promise((r) => child.on("exit", r));
  /** What the runs print until it waits again. */
  const next = async () => {
    while (!/watching /.test(out)) await new Promise((r) => setTimeout(r, 30));
    const text = out;
    out = "";
    return text;
  };
  const names = (t) => [...new Set([...t.matchAll(/ok \d+ - (one|two|three)$/gm)].map((m) => m[1]))];
  try {
    assert.deepEqual(names(await next()), ["one", "two"], "(and what a test writes does not run it forever)");
    write({ "tests/a.test.ts": `${head}test("three", () => {});` });
    assert.deepEqual(names(await next()), ["three"]);
    write({ "app/lib/state.server.ts": `export const url = "";\nexport const rows: string[] = [];\n` });
    assert.deepEqual(names(await next()), ["three", "two"]);
  } finally {
    child.kill("SIGINT");
    if (process.platform === "win32") child.kill();
  }
  await ended;
});
