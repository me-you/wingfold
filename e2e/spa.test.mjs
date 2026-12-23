// The SPA router (runtime/spa.ts) with components built by `wingfold build --dev`,
// in jsdom: matching, params and query, lazy pages, load, layouts kept between
// pages, links, back, redirects, not found, and the debug panel's Page tab.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const runtime = pathToFileURL(join(root, "packages/runtime/src/index.ts")).href;
const tick = () => new Promise((r) => setTimeout(r, 20));

test("SPA router with wingfold build --dev", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-spa-"));
  try {
    mkdirSync(join(dir, "src"));
    const files = {
      "Layout.wf": `<script lang="ts">
  import { isActive, route } from "${pathToFileURL(join(root, "packages/runtime/src/spa.ts")).href}"
  let { children }: { children: Snippet } = $props()
  let clicks = $state(0)
</script>

<nav><a href="/" class:on={isActive("/", true)}>Home</a> <a href="/users/1">One</a> <a href="/users/2?tab=posts">Two</a> <a href="https://example.com/">Out</a></nav>
<button class="keep" onclick={() => clicks++}>{clicks}</button>
<p class="at">{route().path}</p>
<main>{@render children()}</main>`,
      "Home.wf": `<h1>Home</h1>`,
      "User.wf": `<script lang="ts">
  let { params, query, data }: { params: { id: string }; query: Record<string, string>; data: { name: string } } = $props()
  let likes = $state(0)
</script>

<h1>User {params.id} {data.name} {query.tab ?? "-"}</h1>
<button class="like" onclick={() => likes++}>{likes}</button>`,
      "NotFound.wf": `<script lang="ts">
  let { path }: { path: string } = $props()
</script>

<h1>Missing {path}</h1>`,
    };
    for (const [f, src] of Object.entries(files)) writeFileSync(join(dir, "src", f), src);
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["build", "src", "--out", "out", "--dev", "--runtime", runtime], { cwd: dir, stdio: "pipe" });

    const dom = new JSDOM(`<!doctype html><div id="app"></div>`, { url: "http://localhost/old", pretendToBeVisual: true });
    const w = dom.window;
    for (const k of ["window", "document", "history", "location", "Node", "Element", "HTMLElement", "Comment", "DocumentFragment", "MouseEvent", "KeyboardEvent", "Event", "getComputedStyle", "requestAnimationFrame", "sessionStorage", "localStorage", "innerWidth", "innerHeight"]) {
      globalThis[k] = typeof w[k] === "function" && !/^[A-Z]/.test(k) ? w[k].bind(w) : w[k];
    }
    globalThis.addEventListener = w.addEventListener.bind(w);
    globalThis.removeEventListener = w.removeEventListener.bind(w);
    globalThis.scrollTo = () => {};
    Object.defineProperty(globalThis, "scrollX", { get: () => 0, configurable: true });
    Object.defineProperty(globalThis, "scrollY", { get: () => 0, configurable: true });

    const imp = (f) => import(pathToFileURL(join(dir, "out", f)).href);
    const spa = await import(pathToFileURL(join(root, "packages/runtime/src/spa.ts")).href);
    const [{ default: Layout }, { default: Home }, { default: NotFound }] = await Promise.all([imp("Layout.js"), imp("Home.js"), imp("NotFound.js")]);
    let userLoads = 0;
    const router = spa.createRouter({
      layout: Layout,
      title: "App",
      routes: [
        { path: "/", component: Home, title: "Home" },
        {
          path: "/users/:id",
          component: spa.lazy(() => imp("User.js")),
          load: ({ params }) => (userLoads++, { name: ["", "Ada", "Grace"][Number(params.id)] }),
          title: ({ data }) => data.name,
        },
        { path: "/old", redirect: "/" },
      ],
      notFound: NotFound,
    });
    router.mount(document.getElementById("app"));
    await router.ready;
    const $ = (s) => document.querySelector(s);
    const click = async (sel) => {
      $(sel).dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
      for (let i = 0; i < 10; i++) await tick();
    };

    assert.equal(location.pathname, "/", "the redirect replaced /old");
    assert.equal($("main h1").textContent, "Home");
    assert.equal(document.title, "Home");
    assert.equal($("nav a.on")?.textContent, "Home", "isActive");
    await click(".keep");
    await click(".keep");
    assert.equal($(".keep").textContent, "2");

    await click('a[href="/users/1"]');
    assert.equal(location.pathname, "/users/1");
    assert.equal($("main h1").textContent, "User 1 Ada -", "lazy page, params, load");
    assert.equal(document.title, "Ada");
    assert.equal($(".keep").textContent, "2", "the layout kept its state");
    assert.equal($(".at").textContent, "/users/1", "route() follows");
    assert.equal($("nav a.on"), null);
    await click(".like");
    const h1 = $("main h1");

    await click('a[href="/users/2?tab=posts"]');
    assert.equal($("main h1").textContent, "User 2 Grace posts", "new params, query and data");
    assert.equal($("main h1"), h1, "the same page component stays (same element)");
    assert.equal($(".like").textContent, "1", "and keeps its state");
    assert.equal(userLoads, 2);

    // jsdom cannot load other pages: stop the browser's own navigation after the router had its chance.
    w.addEventListener("click", (e) => e.preventDefault());
    const out = $('a[href="https://example.com/"]');
    const ev = new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    out.dispatchEvent(ev);
    assert.equal(location.pathname, "/users/2", "an outside link is not taken over");

    await spa.navigate("/nowhere");
    assert.equal($("main h1").textContent, "Missing /nowhere");
    assert.equal(document.title, "App");

    history.back();
    await until(() => location.pathname === "/users/2" && $("main h1")?.textContent === "User 2 Grace posts");

    const snap = w.__wf_devtools?.snapshot?.() ?? globalThis.window.__wf_devtools.snapshot();
    assert.equal(snap.kit, false);
    assert.deepEqual(snap.tabs, ["tree", "updates", "page"], "no Server tab without Kit's server");
    assert.ok(snap.instances.some((i) => i.name === "Layout" && i.file === "src/Layout.wf" && i.state.some(([n]) => n === "clicks") === i.state.length > 0));
    assert.equal(snap.page.route, '"/users/:id"');
    assert.deepEqual(snap.visits.map((v) => v.how), ["load", "navigate", "navigate", "navigate", "back"]);
    router.destroy();
    document.getElementById("app").textContent = "";
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("--dev: the panel reads and writes values kept by the static-JS engine", async () => {
  // Runs after the test above (same jsdom globals and panel).
  const dir = mkdtempSync(join(tmpdir(), "wf-engine-"));
  try {
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["build", join(root, "examples/Counter.wf"), "--out", dir, "--dev", "--static-js", "--runtime", runtime], { stdio: "pipe" });
    const { mount } = await import(runtime);
    const { default: Counter } = await import(pathToFileURL(join(dir, "Counter.js")).href);
    const host = document.createElement("div");
    document.body.append(host);
    mount(Counter, host);
    const tools = window.__wf_devtools;
    const inst = tools.snapshot().instances.find((i) => i.name === "Counter");
    assert.deepEqual(inst.state, [["count", "0"], ["label", '"Click"']], "the engine's $state, by name");
    assert.deepEqual(inst.derived, [["double", "0"]]);
    assert.equal(tools.setState(inst.id, "count", "4"), null);
    assert.equal(host.querySelector("button").textContent, "Click: 4", "written through the engine");
    host.querySelector("button").dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
    const ups = tools.snapshot().updates.filter((u) => u.component === "Counter").map((u) => [u.name, u.value]);
    assert.deepEqual(ups, [["count", "4"], ["count", "5"]], "engine changes reach Updates");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

async function until(f, what = "condition", ms = 3000) {
  const t = Date.now();
  while (!f()) {
    if (Date.now() - t > ms) throw new Error("timed out: " + what);
    await tick();
  }
}
