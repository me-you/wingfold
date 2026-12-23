// npm packages in the browser, islands and headless libraries (e2e/islands-app):
// - wingfold kit build copies what the browser's modules import from node_modules to
//   /_wf/npm (ESM as is, CommonJS such as React as ESM);
// - @wingfold/runtime/react and @wingfold/runtime/vue put a React / Vue component inside a
//   Wingfold component, with live props (an "island");
// - @wingfold/runtime/table: TanStack's headless table core with Wingfold's $state, on the
//   server (the first HTML) and in the browser.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { testApp } from "../packages/kit/test/index.js";

const dir = resolve(import.meta.dirname, "islands-app");
process.env.WF_BINARY ??= resolve(import.meta.dirname, "../target/debug/wingfold");
let app;
before(async () => {
  app = await testApp({ cwd: dir });
});

test("the build: npm packages under /_wf/npm, imports rewritten, React as ESM with named exports", () => {
  const npm = join(app.out, "client/_wf/npm");
  for (const f of ["react/index.js", "react/jsx-runtime.js", "react-dom/client.js", "vue/dist/vue.runtime.esm-bundler.js", "@tanstack/table-core/build/lib/index.js"]) {
    assert.ok(existsSync(join(npm, f)), f);
  }
  // Only the production build of React (the development branch is not loaded).
  assert.ok(!existsSync(join(npm, "react/cjs/react.development.js")));
  const reactIndex = readFileSync(join(npm, "react/index.js"), "utf8");
  assert.match(reactIndex, /export default/);
  assert.match(reactIndex, /as useState/);
  const chart = readFileSync(join(app.out, "client/_wf/app/lib/Chart.js"), "utf8");
  assert.match(chart, /"\/_wf\/npm\/react\/jsx-runtime\.js"/, "JSX compiled for react/jsx-runtime, resolved");
  assert.doesNotMatch(chart, /from "react"/);
});

test("React island: props follow $state, React keeps its state, callbacks reach Wingfold, unmounted with the component", async () => {
  const r = await app.render("app/lib/ReactBox.wf");
  assert.equal(r.find(".sum").textContent, "6");
  await r.click(".add");
  assert.equal(r.find(".sum").textContent, "16", "new props from the $effect");
  await r.click(".react-btn");
  await r.tick();
  assert.equal(r.find(".react-btn").textContent, "clicked 1");
  assert.equal(r.find(".picked").textContent, "4", "a callback prop set Wingfold's $state");
  await r.click(".add");
  assert.equal(r.find(".sum").textContent, "26");
  assert.equal(r.find(".react-btn").textContent, "clicked 1", "the same root: React's state is kept");
  const island = r.find(".island");
  r.destroy();
  await r.tick();
  assert.equal(island.innerHTML, "", "unmounted");
});

test("Vue island: a built Vue component with live props and events", async () => {
  const r = await app.render("app/lib/VueBox.wf");
  assert.equal(r.find(".vue-btn").textContent, "count: 5");
  await r.click(".vue-btn");
  await r.tick();
  assert.equal(r.find(".vue-btn").textContent, "count: 6");
  assert.equal(r.find(".last").textContent, "6", "emit → onChange → Wingfold's $state");
  await r.click(".rename");
  await r.tick();
  assert.equal(r.find(".vue-btn").textContent, "total: 6", "new props, Vue's state kept");
  r.destroy();
});

test("TanStack Table: rendered from props, sorted with $state", async () => {
  const people = [
    { name: "Sato", age: 41 },
    { name: "Abe", age: 29 },
    { name: "Ito", age: 35 },
  ];
  const r = await app.render("app/lib/People.wf", { people });
  const names = () => r.findAll("tbody tr").map((tr) => tr.querySelector("td").textContent);
  assert.deepEqual(names(), ["Sato", "Abe", "Ito"]);
  assert.equal(r.find("tbody td:nth-child(2)").textContent, "41 years", "a column's cell function");
  const [nameTh, ageTh] = r.findAll("th");
  await r.click(nameTh);
  assert.deepEqual(names(), ["Abe", "Ito", "Sato"]);
  assert.equal(nameTh.textContent, "Name ↑");
  // A number column: TanStack sorts it descending first.
  await r.click(ageTh);
  assert.deepEqual(names(), ["Sato", "Ito", "Abe"]);
  assert.equal(ageTh.textContent, "Age ↓");
  assert.equal(nameTh.textContent, "Name", "one sorted column at a time");
  await r.click(ageTh);
  assert.deepEqual(names(), ["Abe", "Ito", "Sato"]);
  r.destroy();
});

test("the server renders the table in the first HTML (and the island's empty element)", async () => {
  const { status, html } = await app.page("/");
  assert.equal(status, 200);
  assert.match(html, /<td>Sato<\/td>\s*<td>41 years<\/td>/);
  assert.match(html, /<div class="island"><\/div>/);
});

test("wingfold kit dev: the server finds the project's node_modules (its output is in .wf/dev-*); stopping wingfold (SIGTERM) stops it", async () => {
  const { spawn } = await import("node:child_process");
  const port = 4317;
  const dev = spawn(process.env.WF_BINARY, ["kit", "dev", "app", "--port", String(port)], { cwd: dir, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  try {
    let html = "";
    for (let i = 0; i < 60 && !html.includes("<td>"); i++) {
      await new Promise((ok) => setTimeout(ok, 250));
      html = await fetch(`http://127.0.0.1:${port}/`).then((r) => r.text(), () => "");
    }
    assert.match(html, /<td>Sato<\/td>/, log);
    assert.doesNotMatch(log, /ERR_MODULE_NOT_FOUND/);
    // SIGTERM to wingfold alone (not its process group): the app server it started goes too.
    const exited = new Promise((ok) => dev.once("exit", ok));
    dev.kill("SIGTERM");
    await exited;
    await new Promise((ok) => setTimeout(ok, 300));
    const after = await fetch(`http://127.0.0.1:${port}/`).then(() => "answered", () => "closed");
    assert.equal(after, "closed", "the app server stopped with wingfold");
  } finally {
    dev.kill("SIGKILL");
  }
});
