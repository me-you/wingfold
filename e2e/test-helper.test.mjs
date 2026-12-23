// @wingfold/kit/test against examples/kit-app: requests in the same process (no
// server, no port), cookies kept like a browser (a form action's cookie, a
// session's log in and log out), a ctx for calling load / actions directly,
// and components rendered in jsdom, a WebAssembly one included.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFile, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";

const root = resolve(import.meta.dirname, "..");
process.env.WF_BINARY = join(root, "target/debug/wingfold");
const { testApp } = await import(join(root, "packages/kit/test/index.js"));

let app;
before(async () => {
  app = await testApp({ cwd: import.meta.dirname, app: "../examples/kit-app", out: mkdtempSync(join(tmpdir(), "wf-test-helper-")) });
});

test("API: GET with a query, POST with a JSON body, an error status", async () => {
  assert.deepEqual(await (await app.get("/api/hello?name=Wingfold")).json(), { hello: "Wingfold" });
  assert.deepEqual(await (await app.post("/api/hello", { n: 21 })).json(), { doubled: 42 });
  assert.equal((await app.get("/api/hello?name=" + "x".repeat(21))).status, 400);
});

test("a page: server-rendered HTML with its <title>", async () => {
  const p = await app.page("/scores?delay=0");
  assert.equal(p.status, 200);
  assert.equal(p.title, "Scores (Winter 2026) | Wingfold demo");
  assert.match(p.html, /<button class="bump">Linus: 50<\/button>/, "without the hydration markers");
});

test("a form action: the cookie it sets is kept and sent with the next request", async () => {
  app.clearCookies();
  const res = await app.form("/guestbook", { name: "Bo", message: "Hello" });
  assert.equal(res.status, 200);
  assert.equal(app.cookies.name, "Bo");
  const { html } = await app.page("/guestbook");
  assert.match(html, /Hello/);
  assert.match(html, /value="Bo"/, "load read the name from the cookie");
  // ?/clear deletes it (Max-Age=0) and redirects.
  const clear = await app.form("/guestbook?/clear", {});
  assert.equal(clear.status, 303);
  assert.equal(app.cookies.name, undefined);
});

test("sessions: log in, a required() endpoint sees the user, log out", async () => {
  app.clearCookies();
  assert.equal((await app.get("/api/me")).status, 401);
  assert.equal((await app.form("/account?/login", { name: "ada", password: "nope" })).status, 400);
  assert.equal((await app.form("/account?/login", { name: "ada", password: "lovelace" })).status, 200);
  assert.ok(app.cookies.wf_session, "the encrypted session cookie");
  assert.deepEqual(await (await app.get("/api/me")).json(), { id: 1, name: "ada" });
  await app.form("/account?/logout", {});
  assert.equal((await app.get("/api/me")).status, 401);
});

test("ctx + module: load and an action called directly", async () => {
  const page = await app.module("routes/guestbook/+page.ts");
  const data = await page.load(app.ctx({ path: "/guestbook", cookies: { name: "Cy" } }));
  assert.equal(data.name, "Cy");
  assert.ok(Array.isArray(data.entries));
  const ctx = app.ctx({ path: "/guestbook", body: new URLSearchParams({ name: "Cy", message: "hi" }), headers: { "content-type": "application/x-www-form-urlencoded" } });
  const r = await page.actions.default(ctx);
  assert.ok(r.added >= 1);
  assert.match(ctx.out.cookies.join(), /^name=Cy;/, "the cookie the action set");
  const missing = await page.actions.default(app.ctx({ path: "/guestbook", body: new URLSearchParams({ name: "Cy" }) }));
  assert.equal(missing.status, 400);
  // A [param] route: the params given.
  const user = await app.module("routes/users/[id]/+page.ts");
  assert.ok(await user.load(app.ctx({ path: "/users/1", params: { id: "1" } })));
});

test("render: a component in jsdom, clicked", async () => {
  const c = await app.render("lib/Counter.wf", { start: 4 });
  assert.equal(c.text, "Clicks: 4");
  await c.click("button");
  await c.click("button");
  assert.equal(c.text, "Clicks: 6");
  assert.match(c.html, /^<button class="counter[^"]*">Clicks: 6<\/button>$/);
  c.destroy();
  assert.equal(document.body.innerHTML, "");
});

test("render: a WebAssembly page component (its .wasm read from the build)", async () => {
  const c = await app.render("routes/scores/+page.wf", { data: { season: "Winter 2026" } });
  await c.tick(20);
  const names = () => c.findAll("li button").map((b) => b.textContent);
  assert.deepEqual(names(), ["Linus: 50", "Grace: 40", "Ada: 30"]);
  await c.click(c.findAll("li button")[1]); // Grace +15
  await c.tick(10);
  assert.deepEqual(names(), ["Grace: 55", "Linus: 50", "Ada: 30"]);
  c.destroy();
});

test("a build folder reached through a symbolic link: one runtime, a click is handled once", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-test-link-"));
  mkdirSync(join(dir, "real"));
  symlinkSync(join(dir, "real"), join(dir, "link"), "junction");
  symlinkSync(root, join(dir, "repo"), "junction");
  const linked = await testApp({ cwd: join(dir, "repo/e2e"), app: "../examples/kit-app", out: join(dir, "link/out") });
  const counter = await linked.render(join(dir, "repo/examples/kit-app/lib/Counter.wf"), { start: 4 });
  await counter.click("button");
  assert.equal(counter.text, "Clicks: 5");
  counter.destroy();
  const c = await linked.render("routes/scores/+page.wf", { data: { season: "Winter 2026" } });
  await c.tick(20);
  await c.click(c.findAll("li button")[1]); // Grace +15
  await c.tick(10);
  assert.deepEqual(c.findAll("li button").map((b) => b.textContent), ["Grace: 55", "Linus: 50", "Ada: 30"]);
  c.destroy();
});

test("module: every kind of source file is found under the name the build gives it", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-test-module-"));
  const files = {
    "routes/+page.wf": "<p>x</p>\n",
    "routes/+page.ts": "export const load = () => ({ value: 1 });\n",
    "routes/+layout.wf": "<script>\n  let { children } = $props()\n</script>\n{@render children()}\n",
    "routes/+layout.ts": "export const load = () => ({ value: 2 });\n",
    "lib/basic.ts": "export const value = 3;\n",
    "lib/state.wf.ts": "let n = $state(4)\nexport const value = $derived(n)\n",
    "lib/Card.wf": "<p>card</p>\n",
  };
  for (const [f, text] of Object.entries(files)) {
    mkdirSync(join(dir, "app", f, ".."), { recursive: true });
    writeFileSync(join(dir, "app", f), text);
  }
  const small = await testApp({ cwd: dir });
  assert.equal((await small.module("routes/+page.ts")).load().value, 1);
  assert.equal((await small.module("routes/+layout.ts")).load().value, 2);
  assert.equal((await small.module("lib/basic.ts")).value, 3);
  assert.ok("value" in (await small.module("lib/state.wf.ts")));
  assert.equal(typeof (await small.module("lib/Card.wf")).default, "function");
});

test("test files in processes of their own: builds at the same time do not meet, and leave nothing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-test-parallel-"));
  mkdirSync(join(dir, "app/routes/api"), { recursive: true });
  writeFileSync(join(dir, "app/routes/+page.wf"), "<p>hello</p>\n");
  writeFileSync(join(dir, "app/routes/api/+server.ts"), "export const GET = () => ({ ok: true });\n");
  writeFileSync(join(dir, "one.mjs"), `import { testApp } from ${JSON.stringify(join(root, "packages/kit/test/index.js"))};
const app = await testApp();
const page = await app.page("/");
const { ok } = await (await app.get("/api")).json();
if (page.html.includes("<p>hello</p>") && ok) console.log("fine");
`);
  // What a killed process left behind.
  const gone = spawnSync(process.execPath, ["-e", ""]).pid;
  mkdirSync(join(dir, `.wf/test-${gone}-0`), { recursive: true });
  const runs = await Promise.all(Array.from({ length: 6 }, () => promisify(execFile)(process.execPath, ["one.mjs"], { cwd: dir })));
  for (const r of runs) assert.match(r.stdout, /^fine$/m);
  assert.deepEqual(readdirSync(join(dir, ".wf")).filter((f) => f.startsWith("test-")), []);
  assert.ok(existsSync(join(dir, "app/$api.ts")));
  assert.deepEqual(readdirSync(join(dir, "app")).filter((f) => f.includes(".tmp")), []);
});

test("two apps of one project in one process: each is itself", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-test-two-"));
  for (const name of ["alpha", "beta"]) {
    mkdirSync(join(dir, name, "routes"), { recursive: true });
    writeFileSync(join(dir, name, "routes/+page.wf"), `<p>${name}</p>\n`);
    writeFileSync(join(dir, name, "state.wf.ts"), `export const value = "${name}";\n`);
  }
  const alpha = await testApp({ cwd: dir, app: "alpha" });
  const beta = await testApp({ cwd: dir, app: "beta" });
  for (const [app, name] of [[alpha, "alpha"], [beta, "beta"], [await testApp({ cwd: dir, app: "./alpha" }), "alpha"]]) {
    assert.match((await app.page("/")).html, new RegExp(`<p>${name}</p>`));
    assert.equal((await app.module("state.wf.ts")).value, name);
  }
  assert.equal((await testApp({ cwd: dir, app: "./alpha" })).out, alpha.out, "one build per app");
  await testApp({ cwd: dir, app: "alpha", out: "same" });
  await assert.rejects(testApp({ cwd: dir, app: "beta", out: "same" }), /holds the build of .*alpha.*another `out`/);
});

test("a component's fetch goes to the app that rendered it, with that testApp's cookies", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-test-fetch-"));
  symlinkSync(join(root, "e2e/node_modules"), join(dir, "node_modules"), "junction");
  for (const name of ["alpha", "beta"]) {
    mkdirSync(join(dir, name, "routes/api"), { recursive: true });
    writeFileSync(join(dir, name, "routes/+page.wf"), `<p>${name}</p>\n`);
    writeFileSync(join(dir, name, "routes/api/+server.ts"), `export const GET = (ctx) => ({ name: "${name}", user: ctx.cookies.get("user") ?? "none" });
export const POST = (ctx) => { ctx.cookies.set("user", ctx.query.get("user")); return { ok: true }; };\n`);
    writeFileSync(join(dir, name, "Probe.wf"), `<script lang="ts">
  let first = $state("-")
  let text = $state("-")
  const ask = async () => { const r = await (await fetch("/api")).json(); return r.name + ":" + r.user }
  $effect(() => { ask().then((v) => { first = v }) })
  async function read() {
    await new Promise((r) => setTimeout(r, 20))
    text = await ask()
  }
</script>
<button onclick={read}>{first} {text}</button>
`);
  }
  // Two apps, and two sessions of the first one.
  const alpha = await testApp({ cwd: dir, app: "alpha" });
  const guest = await testApp({ cwd: dir, app: "alpha" });
  const beta = await testApp({ cwd: dir, app: "beta" });
  await alpha.post("/api?user=ann");
  await beta.post("/api?user=bob");
  const views = await Promise.all([alpha, guest, beta].map((app) => app.render("Probe.wf")));
  const want = ["alpha:ann", "alpha:none", "beta:bob"];
  await views[0].tick(100);
  assert.deepEqual(views.map((v) => v.text.trim()), want.map((w) => `${w} -`), "while mounting");
  await Promise.all(views.map((v) => v.click("button"))); // (all three wait at the same time)
  await views[0].tick(200);
  assert.deepEqual(views.map((v) => v.text.trim()), want.map((w) => `${w} ${w}`), "after a click and a wait");
  for (const v of views) v.destroy();
});

test("Bun's test runner: this file passes there too", { skip: Boolean(process.versions.bun) }, () => {
  const bun = join(root, "e2e/node_modules/.bin", process.platform === "win32" ? "bun.exe" : "bun");
  const r = spawnSync(bun, ["test", "./test-helper.test.mjs"], { cwd: import.meta.dirname, encoding: "utf8" });
  assert.equal(r.status, 0, r.error?.message ?? r.stdout + r.stderr);
  assert.match(r.stderr, /^ 0 fail$/m);
});
