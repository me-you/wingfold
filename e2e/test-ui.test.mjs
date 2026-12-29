// `wingfold test` in a project without a Kit app: test files import components as they are
// (`.wf`, `.wf.ts`), each file has its own copy of the project's modules and of the runtime, and
// what a bundler would take (styles, assets, imports without an extension) loads too.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const bin = join(root, "target/debug", process.platform === "win32" ? "wingfold.exe" : "wingfold");
let dir;

function write(files) {
  for (const [f, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, f)), { recursive: true });
    writeFileSync(join(dir, f), text);
  }
}

function run(args = []) {
  const r = spawnSync(bin, ["test", "--reporter", "tap", "--workers", "1", ...args], { cwd: dir, encoding: "utf8", timeout: 60_000 });
  const n = (k) => Number(new RegExp(`^# ${k} (\\d+)`, "m").exec(r.stdout)?.[1]);
  return { code: r.status, out: r.stdout, text: r.stdout + r.stderr, tests: n("tests"), fail: n("fail") };
}

const head = `import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { render } from "@wingfold/runtime/testing";
`;
const fresh = (files) => {
  rmSync(join(dir, "tests"), { recursive: true, force: true });
  write(Object.fromEntries(Object.entries(files).map(([f, t]) => [`tests/${f}`, head + t])));
};

before(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), "wf-test-ui-")));
  mkdirSync(join(dir, "node_modules/@wingfold"), { recursive: true });
  symlinkSync(join(root, "packages/runtime"), join(dir, "node_modules/@wingfold/runtime"), "junction");
  symlinkSync(join(root, "e2e/node_modules/jsdom"), join(dir, "node_modules/jsdom"), "junction");
  write({
    "package.json": `{ "type": "module" }`,
    "src/Counter.wf": `<script lang="ts">\n  let { start = 0 }: { start?: number } = $props()\n  let count = $state(start)\n</script>\n<button onclick={() => count++}>Clicks: {count}</button>\n<style>button { color: red }</style>\n`,
    "src/store.wf.ts": `export const cart = $state({ items: [] as string[] })\nexport const size = $derived(cart.items.length)\n`,
    "src/util.ts": `export const shout = (s: string): string => s.toUpperCase();\n`,
    "src/logo.svg": "<svg/>",
    "src/app.css": "body {}",
    "src/Cart.wf": `<script lang="ts">
  import Counter from "./Counter.wf"
  import { cart, size } from "./store.wf.ts"
  import { shout } from "./util"
  import logo from "./logo.svg"
  import "./app.css"
</script>
<img src={logo} alt={shout("logo")}>
<p>{size}</p>
<input oninput={(e) => cart.items = [...cart.items, e.currentTarget.value]}>
<Counter start={5} />
`,
    "src/Sum.wf": `<script lang="ts" engine="wasm">\n  let n = $state(3)\n  let square = $derived(n * n)\n</script>\n<button onclick={() => n++}>{square}</button>\n`,
    "src/Heavy.wf": `<script lang="ts">\n  let n = $state(4)\n  let v = $derived.heavy(n * 10)\n</script>\n<button onclick={() => n++}>{v}</button>\n`,
    "src/User.wf": `<script lang="ts">
  let name = $state("…")
  $effect(() => { fetch("/api/user").then((r) => r.json()).then((u) => { name = u.name }) })
</script>
<p>{name}</p>
`,
    "src/Broken.wf": "<p>{#if}</p>\n",
    "node_modules/some-ui/package.json": `{ "name": "some-ui", "type": "module", "exports": { "./Badge.wf": "./Badge.wf" } }`,
    "node_modules/some-ui/Badge.wf": `<script lang="ts">\n  let { text }: { text: string } = $props()\n</script>\n<b>{text}</b>\n`,
  });
});

const cart = `
import Cart from "../src/Cart.wf";
import { cart } from "../src/store.wf.ts";
test("components, a store, assets", async () => {
  const c = await render(Cart);
  assert.equal(c.find("p")!.textContent, "0", "the store is this file's");
  assert.equal(c.find("img")!.getAttribute("alt"), "LOGO");
  assert.match(c.find("img")!.getAttribute("src")!, /logo\\.svg$/);
  await c.type("input", "tea");
  assert.equal(c.find("p")!.textContent, "1");
  await c.click("button");
  assert.equal(c.find("button")!.textContent, "Clicks: 6");
});`;

test("components import each other, stores, assets; the next file starts from nothing", () => {
  fresh({ "a.test.ts": cart, "b.test.ts": cart });
  const r = run();
  assert.deepEqual([r.code, r.tests, r.fail], [0, 2, 0], r.text);
});

test("WebAssembly, $derived.heavy, a package's component, the router", () => {
  fresh({
    "a.test.ts": `
import Sum from "../src/Sum.wf";
import Heavy from "../src/Heavy.wf";
import Badge from "some-ui/Badge.wf";
import { route, createRouter } from "@wingfold/runtime/spa";
import { setRoute } from "@wingfold/runtime/spa/testing";
test("wasm", async () => {
  const c = await render(Sum);
  await c.tick(20);
  assert.equal(c.text.trim(), "9");
  await c.click("button");
  assert.equal(c.text.trim(), "16");
});
test("heavy", async () => {
  const c = await render(Heavy);
  await c.tick(20);
  assert.equal(c.text.trim(), "40");
});
test("a package", async () => { assert.equal((await render(Badge, { text: "new" })).html, "<b>new</b>"); });
test("the route", () => { setRoute({ path: "/users/7", params: { id: "7" } }); assert.equal(route().params.id, "7"); });`,
    "b.test.ts": `
import { peekRoute } from "@wingfold/runtime/spa/testing";
test("no route of another file", () => { assert.notEqual(peekRoute().path, "/users/7"); });`,
  });
  const r = run();
  assert.deepEqual([r.code, r.tests, r.fail], [0, 5, 0], r.text);
});

test("fetch put in place by a test, and back after its file", () => {
  fresh({
    "a.test.ts": `
import User from "../src/User.wf";
test("shows the user", async () => {
  globalThis.fetch = (async () => Response.json({ name: "Ada" })) as typeof fetch;
  const c = await render(User);
  await c.tick(5);
  assert.equal(c.text.trim(), "Ada");
});`,
    "b.test.ts": `test("the real one", () => { assert.match(String(fetch), /native|undici|lazy|input/); assert.doesNotMatch(String(fetch), /Ada/); });`,
  });
  const r = run();
  assert.deepEqual([r.code, r.fail], [0, 0], r.text);
});

test("a component with an error fails the file that imports it, with its place", () => {
  fresh({ "a.test.ts": `import Broken from "../src/Broken.wf";\ntest("x", () => render(Broken));`, "b.test.ts": `test("fine", () => {});` });
  const r = run();
  assert.equal(r.code, 1);
  assert.match(r.out, /Broken\.wf:1:\d+: /);
  assert.match(r.out, /ok \d+ - fine/);
});

test("--frontend and --backend", () => {
  fresh({ "a.test.ts": cart + `\ntest("plain", () => {});` });
  assert.equal(run(["--frontend"]).tests, 1);
  assert.equal(run(["--backend"]).tests, 1);
  assert.equal(run(["--app", "app"]).code, 2, "there is no app");
});
