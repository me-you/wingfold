// @wingfold/vite in a Vite project (vite-fixtures/app), in Chrome: the dev
// server (hot updates, errors in the overlay, source maps, plugins after it),
// one copy of the runtime, a route without a router, and the production build.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { SourceMap, createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromeSkip, launch } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const skip = chromeSkip() || (!existsSync(join(root, "packages/compiler/compiler.wasm")) && "packages/compiler/compiler.wasm: node scripts/build-compiler.mjs");
if (process.env.CI && skip) throw new Error(skip);
const vite = skip ? null : await import(createRequire(join(root, "packages/vite/index.js")).resolve("vite").replace(/index\.cjs$/, "dist/node/index.js"));
const { default: wingfold } = skip ? {} : await import("../packages/vite/index.js");

let app, dev, browser, base;
const logs = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** What uicat's plugin does with a component: wraps its default export. */
const wrap = {
  name: "wrap",
  enforce: "post",
  transform(code, id) {
    if (!/\.wf$/.test(id)) return null;
    const m = /^export default function (\w+)\(/m.exec(code);
    assert.ok(m, `${id}: a plain default function\n${code}`);
    return { code: `${code.replace(m[0], `function ${m[1]}(`)}\nexport default (p) => ((window.__props ??= []).push(["${m[1]}", Object.keys(p).map((k) => [k, p[k]()])]), ${m[1]}(p));\n`, map: null };
  },
};

before(async () => {
  if (skip) return;
  app = realpathSync(mkdtempSync(join(tmpdir(), "wingfold-vite-")));
  cpSync(join(root, "e2e/vite-fixtures/app"), app, { recursive: true });
  symlinkSync(join(root, "node_modules"), join(app, "node_modules"));
  writeFileSync(join(app, "src/testing.ts"), `export * from "@wingfold/runtime/spa";\nexport * from "@wingfold/runtime/spa/testing";\n`);
  dev = await vite.createServer({ root: app, configFile: false, logLevel: "silent", plugins: [wingfold(), wrap], server: { port: 0, host: "127.0.0.1", fs: { allow: [app, root] } } });
  await dev.listen();
  base = `http://127.0.0.1:${dev.httpServer.address().port}`;
  browser = await launch(mkdtempSync(join(tmpdir(), "wingfold-vite-chrome-")));
});
after(async () => {
  browser?.close();
  await dev?.close();
});

/** Loads a page and waits until `ok` (an expression) is true. */
async function page(url, ok) {
  const ev = await browser.open(url);
  const until = async (expr, what = expr) => {
    for (let i = 0; i < 200; i++) {
      if (await ev(`!!(${expr})`).catch(() => false)) return;
      await sleep(25);
    }
    assert.fail(`never: ${what}\n${await ev("document.querySelector('vite-error-overlay')?.shadowRoot.querySelector('pre')?.textContent").catch(String)}\n${await ev("document.documentElement.outerHTML").catch(String)}`);
  };
  await until(ok);
  return { ev, until };
}
const READY = `document.querySelector(".primes")?.textContent.includes("(")`;
const edit = (file, from, to) => {
  const p = join(app, "src", file);
  const s = readFileSync(p, "utf8");
  assert.ok(s.includes(from), `${file} has ${from}`);
  writeFileSync(p, s.replace(from, to));
};
const works = async ({ ev, until }) => {
  assert.equal(await ev(`document.querySelector("p.warm").textContent`), "Hello, Hanako! (3)");
  assert.equal(await ev(`getComputedStyle(document.querySelector("p.warm")).backgroundColor`), "rgb(255, 243, 224)");
  assert.equal(await ev(`document.querySelector(".primes").textContent`), "25 (worker)", "$derived.heavy ran in its worker, with its import");
  assert.equal(await ev(`(document.querySelectorAll("ol button")[2].click(), 1)`), 1);
  await until(`document.querySelector("ol").textContent === "2: 501: 453: 40"`, "the WebAssembly list re-sorted");
  await ev(`(document.querySelector(".add").click(), document.querySelector(".add").click(), 1)`);
  await until(`document.querySelector(".todos").textContent === "2 todos"`, "state from the .wf.ts module");
  await ev(`(document.querySelector(".count").click(), 1)`);
  await until(`document.querySelector(".count").textContent === "Click: 1"`);
};

test("dev: the app runs; plugins after it wrap components and read their props", { skip }, async () => {
  const p = await page(base, READY);
  await works(p);
  const props = await p.ev("window.__props");
  assert.deepEqual(props.find(([n]) => n === "Greeting"), ["Greeting", [["name", "Hanako"], ["tone", "warm"], ["count", 3]]]);
});

test("dev: one runtime, for compiled code and for what components import themselves", { skip }, async () => {
  const { ev } = await page(base, READY);
  const urls = await ev(`performance.getEntriesByType("resource").map((e) => new URL(e.name)).filter((u) => /runtime\\/src\\/(index|spa)\\./.test(u.pathname)).map((u) => u.pathname + u.search)`);
  assert.equal(new Set(urls).size, 2, urls.join("\n"));
});

test("dev: an edit swaps the component in place and keeps its state; CSS too", { skip }, async () => {
  const { ev, until } = await page(base, READY);
  await ev(`(document.querySelector(".typed").value = "kept", document.querySelector(".count").click(), document.querySelector(".count").click(), 1)`);
  await until(`document.querySelector(".count").textContent === "Click: 2"`);
  edit("Counter.wf", "{label}: {count}", "{label} = {count}");
  await until(`document.querySelector(".count").textContent === "Click = 2"`, "the new markup with the old state");
  await ev(`(document.querySelector(".count").click(), 1)`);
  await until(`document.querySelector(".many")`, "and it still works");
  edit("Greeting.wf", "rgb(255, 243, 224)", "rgb(1, 2, 3)");
  await until(`getComputedStyle(document.querySelector("p.warm")).backgroundColor === "rgb(1, 2, 3)"`);
  assert.equal(await ev(`document.querySelector(".typed").value`), "kept", "no reload");
  edit("Greeting.wf", "rgb(1, 2, 3)", "rgb(255, 243, 224)");
  edit("Counter.wf", "{label} = {count}", "{label}: {count}");
  await until(`document.querySelector(".count").textContent === "Click: 3"`);
});

test("dev: a compile error shows in Vite's overlay, with its place, until fixed", { skip }, async () => {
  const { ev, until } = await page(base, READY);
  const overlay = `document.querySelector("vite-error-overlay")?.shadowRoot.textContent`;
  edit("Counter.wf", "{#if count >= 3}", "{#if count >= }");
  await until(overlay, "the overlay");
  const text = await ev(overlay);
  assert.match(text, /Counter\.wf:11:/, text);
  assert.match(text, /WF\d+/);
  assert.match(text, /11 \| \{#if count >= \}/);
  await sleep(300); // Vite watches files with some throttling
  edit("Counter.wf", "{#if count >= }", "{#if count >= 3}");
  await until(`!document.querySelector("vite-error-overlay")`, "the overlay goes");
  assert.equal(await ev(`document.querySelector(".count").textContent.startsWith("Click")`), true);
});

test("source maps point into the .wf file: script, template and modules", { skip }, async () => {
  const at = async (file, needle, generated) => {
    const out = await dev.environments.client.transformRequest(`/src/${file}`);
    const source = readFileSync(join(app, "src", file), "utf8");
    const pos = (s, i) => [s.slice(0, i).split("\n").length, i - s.lastIndexOf("\n", i - 1) - 1];
    const g = out.code.indexOf(generated);
    assert.ok(g >= 0, `${generated} in\n${out.code}`);
    const [line, col] = pos(out.code, g);
    const e = new SourceMap(typeof out.map === "string" ? JSON.parse(out.map) : out.map).findEntry(line - 1, col);
    assert.ok(e.originalSource?.endsWith(file.split("/").pop()), JSON.stringify(e));
    assert.deepEqual([e.originalLine + 1, e.originalColumn], pos(source, source.indexOf(needle)), `${generated} → ${needle}`);
  };
  await at("Counter.wf", "throw new Error", "throw new Error");
  await at("NavLink.wf", "isActive(href", "isActive($.get(href)");
  await at("NavLink.wf", 'params.id ?? "-"', 'params.id ?? "-"');
  await at("todos.wf.ts", "push(title", "push(title");
});

test("setRoute without a router: route() and isActive() give it, peekRoute reads it", { skip }, async () => {
  const { ev } = await page(base, READY);
  const r = await ev(`(async () => {
    const T = await import("/src/testing.ts");
    const links = () => [...document.querySelectorAll("nav")].map((n) => n.innerHTML.replace(/<!--.*?-->/g, "").replace(/ class=""/g, "").trim())[0];
    const before = links();
    T.setRoute({ path: "/users/7", params: { id: "7" }, pattern: "/users/:id" });
    return { before, after: links(), peek: T.peekRoute() };
  })()`);
  assert.equal(r.before, '<a class="on" href="/">Home</a><small>/ -</small> <a href="/users/7">User 7</a><small>/ -</small>');
  assert.equal(r.after, '<a href="/">Home</a><small>/users/7 7</small> <a class="on" href="/users/7">User 7</a><small>/users/7 7</small>');
  assert.deepEqual(r.peek, { path: "/users/7", params: { id: "7" }, query: {}, hash: "", pattern: "/users/:id" });
  const mounted = await ev(`(async () => {
    const T = await import("/src/testing.ts");
    const el = document.createElement("div");
    const router = T.createRouter({ mode: "hash", routes: [] });
    router.mount(el);
    try { T.setRoute({ path: "/" }); return "no error"; } catch (e) { return e.message; }
  })()`);
  assert.match(mounted, /a router is mounted/);
});

for (const b of ["/", "/sub/", "./"]) {
  test(`production, base ${b}: the app runs and holds nothing of dev`, { skip }, async () => {
    const outDir = join(app, "dist");
    await vite.build({ root: app, configFile: false, logLevel: "silent", base: b, plugins: [wingfold()], build: { outDir, emptyOutDir: true } });
    const files = readdirSync(join(outDir, "assets"));
    assert.ok(files.some((f) => f.endsWith(".wasm")) && files.some((f) => f.endsWith(".css")), files.join(", "));
    for (const f of files.filter((f) => f.endsWith(".js"))) {
      const js = readFileSync(join(outDir, "assets", f), "utf8");
      assert.doesNotMatch(js, /setRoute|__wf_devtools|import\.meta\.hot|\$\.state\\\(/, f);
    }
    const server = await vite.preview({ root: app, configFile: false, logLevel: "silent", base: b, build: { outDir }, preview: { port: 0, host: "127.0.0.1" } });
    try {
      const port = server.httpServer.address().port;
      await works(await page(`http://127.0.0.1:${port}${b === "/sub/" ? b : "/"}`, READY));
    } finally {
      await new Promise((r) => server.httpServer.close(r));
    }
  });
}
