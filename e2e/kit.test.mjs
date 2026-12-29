// wingfold kit: builds examples/kit-app, runs the same build on Node (node:http)
// and Bun (Bun.serve routes), and checks pages, data, params, endpoints,
// client files and errors over HTTP. Then the client build takes the
// server-rendered page over in jsdom and stays interactive.
import { test, before, beforeEach, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { request as httpRequest } from "node:http";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { brotliDecompressSync, gunzipSync } from "node:zlib";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { register } from "node:module";
import { JSDOM as BaseJSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
// The real path: on macOS the temp folder is behind a link (/var → /private/var),
// and Node resolves relative imports to real paths, so the client files would be
// loaded twice (two runtimes) if the hook below handed out the linked path.
const out = realpathSync(mkdtempSync(join(tmpdir(), "wingfold-kit-")));
const servers = [];

function start(cmd, args, port) {
  const p = spawn(cmd, args, { env: { ...process.env, PORT: String(port) }, stdio: ["ignore", "pipe", "inherit"] });
  servers.push(p);
  return new Promise((ok, fail) => {
    p.stdout.once("data", () => ok(`http://localhost:${port}`));
    p.once("exit", (c) => fail(new Error(`${cmd} exited ${c}`)));
  });
}

const runtimes = {};

// bun / deno from e2e/node_modules, or the ones on the PATH when those don't run
// (a package manager that skips install scripts leaves a stub there: ENOEXEC).
function runner(name) {
  for (const bin of [join(import.meta.dirname, "node_modules/.bin", name), name]) {
    try {
      execFileSync(bin, ["--version"], { stdio: "pipe" });
      return bin;
    } catch {}
  }
  throw new Error(`${name} が実行できない（e2e で \`npm rebuild ${name}\` を流すか、${name} を入れる）`);
}

// As a browser: a request that is not GET carries the page's own Origin (Kit
// refuses cross-site form posts by default). A test that wants none says so
// with `origin: null`.
const nodeFetch = globalThis.fetch;
globalThis.fetch = (url, init = {}) => {
  const method = (init.method ?? "GET").toUpperCase();
  if (method === "GET" || method === "HEAD") return nodeFetch(url, init);
  const headers = new Headers(init.headers);
  if (!headers.has("origin")) headers.set("origin", new URL(String(url)).origin);
  else if (headers.get("origin") === "null") headers.delete("origin");
  return nodeFetch(url, { ...init, headers });
};
// Client files are content-hashed: source URL → built URL (dist/manifest.json).
let manifest = {};
const h = (url) => manifest[url] ?? url;
const rx = (url) => h(url).replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
// Tests that build do it with execFileSync, which stops this process for seconds. Meanwhile a
// server may close an idle connection (Node's does after 5 s): time to notice, or the next fetch
// goes into the closed connection and fails.
beforeEach(() => new Promise((ok) => setTimeout(ok, 20)));

before(async () => {
  execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", join(root, "examples/kit-app"), "--out", out, "--title", "wingfold kit"], { stdio: "pipe" });
  runtimes.node = await start(process.execPath, [join(out, "server/node.js")], 3201);
  runtimes.bun = await start(runner("bun"), [join(out, "server/bun.js")], 3202);
  runtimes.deno = await start(runner("deno"), ["run", "--allow-net", "--allow-read", "--allow-env", join(out, "server/deno.js")], 3203);
  // The client tests import the built client files as the browser would (`/_wf/...`).
  manifest = JSON.parse(readFileSync(join(out, "manifest.json"), "utf8"));
  const clientBase = pathToFileURL(join(out, "client/_wf/")).href;
  register(
    "data:text/javascript," +
      encodeURIComponent(
        `const m = ${JSON.stringify(manifest)}; export async function resolve(s, c, next) { if (m[s]) s = m[s]; return s.startsWith("/_wf/") ? { url: ${JSON.stringify(clientBase)} + s.slice(5), shortCircuit: true } : next(s, c); }`,
      ),
  );
});
after(() => servers.forEach((p) => p.kill()));

// jsdom does not fetch stylesheets: this one does, as a browser would — from
// the server, firing load (or error) — and records what it fetched.
const stylesheets = [];
function JSDOM(html, opts) {
  const dom = new BaseJSDOM(html, opts);
  const w = dom.window;
  new w.MutationObserver((records) => {
    for (const r of records)
      for (const n of r.addedNodes)
        if (n.localName === "link" && n.rel === "stylesheet") {
          const href = n.getAttribute("href");
          fetch(new URL(href, opts.url)).then(
            async (res) => {
              stylesheets.push({ href, status: res.status, css: await res.text() });
              n.dispatchEvent(new w.Event(res.ok ? "load" : "error"));
            },
            () => n.dispatchEvent(new w.Event("error")),
          );
        }
  }).observe(w.document.head, { childList: true });
  return dom;
}

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: page with data, escaping, scoped CSS and client script`, async () => {
    const res = await fetch(runtimes[rt] + "/");
    assert.equal(res.status, 200);
    assert.match(res.headers.get("content-type"), /^text\/html/);
    const raw = await res.text();
    assert.match(raw, /<div id="wf-app"><!--\[-->/, "one region for the client to hydrate");
    assert.match(raw, /Clicks: <!--t-->3<!---->/, "text slots are marked");
    const html = raw.replace(/<!--[^>]*-->/g, "");
    assert.match(html, /<title>2 people \| Wingfold demo<\/title>/, "title() of the page");
    assert.match(html, /<h1>Users &lt;list&gt;<\/h1>/);
    assert.match(html, /<a href="\/users\/2">Linus &amp; Grace<\/a>/);
    assert.match(html, /<button class="counter wf-[0-9a-f]{6}">Clicks: 3<\/button>/);
    const inline = html.match(/<style data-wf-css>([^<]*)<\/style>/)?.[1] ?? "";
    assert.match(inline, /\.counter\.wf-[0-9a-f]{6}\{font-weight:700\}/, "the page's CSS inline, minified: its components, layout included");
    assert.match(inline, /\.site\.wf-[0-9a-f]{6}\{/, "the layout's rules");
    assert.ok(!/\.user\b/.test(inline), "not the rules of other pages");
    assert.match(html, new RegExp(`<link rel="prefetch" href="${rx("/_wf/css/app.css")}" as="style">`), "the shared CSS fetched ahead for the next pages");
    assert.ok(!html.includes("<style>"), "no component <style> of its own");
    const about = await (await fetch(runtimes[rt] + "/about")).text();
    assert.match(about, /<style data-wf-css>[^<]*\.tone-long\{letter-spacing:\.02em\}/, "a class chosen in code keeps its rule");
    assert.match(html, /"title":"Users \\u003clist>"/, "data embedded, < escaped");
    const start = `Promise.all([import("${h("/_wf/runtime/index.js")}"), import("${h("/_wf/routes.js")}"), import("${h("/_wf/app/routes/+layout.js")}"), import("${h("/_wf/app/routes/+page.js")}")]).then(([r, routes, ...c]) => r.start(routes, c.map((m) => m.default))).catch(__wf_q.fail);</script></body></html>`;
    assert.ok(html.endsWith(start), "a classic script with dynamic imports (starts before a streamed page has ended), with the content-hashed names");
  });

  test(`${rt}: params, endpoints, files and errors`, async () => {
    const base = runtimes[rt];
    const user = (await (await fetch(base + "/users/42")).text()).replace(/<!--[^>]*-->/g, "");
    const userHead = user.slice(0, user.indexOf("</head>"));
    assert.ok(userHead.includes('<script type="application/ld+json" data-wf>{"@context":"https://schema.org","@type":"Person","identifier":42,"name":"User 42"}</script>'), "jsonld() of the page");
    assert.ok(userHead.includes('<script src="https://cdn.example.com/profile-card.js" async data-wf></script>'), "scripts() of the page");
    const userData = await (await fetch(base + "/users/42", { headers: { "x-wf-data": "1" } })).json();
    assert.deepEqual(userData.scripts, [{ src: "https://cdn.example.com/profile-card.js", async: true }]);
    assert.equal(userData.jsonld[0].identifier, 42);
    assert.match(user, /<p class="user">User 42<\/p>/);
    assert.match(user, /<title>User 42 \| Wingfold demo<\/title>/);
    assert.deepEqual(await (await fetch(base + "/api/hello?name=Wingfold")).json(), { hello: "Wingfold" });
    assert.deepEqual(await (await fetch(base + "/api/hello", { method: "POST", body: '{"n":21}' })).json(), { doubled: 42 });
    assert.equal((await fetch(base + "/api/hello", { method: "DELETE" })).status, 405);
    assert.equal((await fetch(base + "/nope")).status, 404);
    const bad = await fetch(base + "/api/hello?name=" + "x".repeat(30));
    assert.equal(bad.status, 400);
    assert.deepEqual(await bad.json(), { message: "name is too long" }, "error() in an endpoint: JSON with its status");
    const js = await fetch(base + h("/_wf/app/routes/users/[id]/+page.js").replace("[id]", "%5Bid%5D"));
    assert.equal(js.status, 200);
    assert.match(js.headers.get("content-type"), /javascript/);
    assert.equal((await fetch(base + "/_wf/%2e%2e/app.js")).status, 404, "no way out of the client directory");
  });
}

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: redirect() and error() in load, error pages inside the layout`, async () => {
    const base = runtimes[rt];
    const r = await fetch(base + "/users/0", { redirect: "manual" });
    assert.equal(r.status, 303);
    assert.equal(r.headers.get("location"), "/users/1");
    assert.deepEqual(await (await fetch(base + "/users/0", { headers: { "x-wf-data": "1" } })).json(), { redirect: "/users/1" });

    const missingUser = await fetch(base + "/users/42%20x");
    assert.equal(missingUser.status, 404);
    const html = (await missingUser.text()).replace(/<!--[^>]*-->/g, "");
    assert.match(html, /<header class="site/, "inside the root layout");
    assert.match(html, /<h1 class="error">404<\/h1><p class="message">No user (?:&quot;|")42 x(?:&quot;|")<\/p>/);
    const data = await fetch(base + "/users/abc", { headers: { "x-wf-data": "1" } });
    assert.equal(data.status, 404);
    const body = await data.json();
    assert.deepEqual(body.error, { status: 404, message: "No user \"abc\"" });
    assert.deepEqual(body.layoutData, [{ site: "Wingfold demo", name: null }], "with what the error page's layouts need, for the client to show it in place");

    const nope = await fetch(base + "/no/such/page");
    assert.equal(nope.status, 404);
    assert.match((await nope.text()).replace(/<!--[^>]*-->/g, ""), /<h1 class="error">404<\/h1><p class="message">Not Found<\/p>/, "routes/+error.wf for unmatched paths");
  });
}

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: <meta>, response headers, cookies and form actions`, async () => {
    const base = runtimes[rt];
    const strip = (h) => h.replace(/<!--[^>]*-->/g, "");
    const page = await fetch(base + "/guestbook");
    assert.equal(page.headers.get("cache-control"), "no-store", "setHeaders() in load");
    const html = strip(await page.text());
    assert.match(
      html,
      /<title>Guestbook \| Wingfold demo<\/title><meta name="description" content="\d+ entries" data-wf><meta property="og:site_name" content="Wingfold demo" data-wf><meta property="og:title" content="Guestbook" data-wf>/,
      "meta() of the layout and the page, the page's description winning",
    );
    assert.match(strip(await (await fetch(base + "/")).text()), /<meta name="description" content="The Wingfold demo app" data-wf>/, "the layout's alone");

    const post = (body, q = "", headers = {}) =>
      fetch(base + "/guestbook" + q, { method: "POST", body: new URLSearchParams(body), headers, redirect: "manual" });
    const bad = await post({ name: "", message: "hi" });
    assert.equal(bad.status, 400, "fail(400, …): the page again with that status");
    assert.equal(bad.headers.get("set-cookie"), null);
    assert.match(strip(await bad.text()), /<p class="problem">Enter a name<\/p>/);

    const name = rt + "-" + Date.now();
    const ok = await post({ name, message: "hi <b>" });
    assert.equal(ok.status, 200);
    assert.match(ok.headers.get("set-cookie"), new RegExp(`^name=${name}; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax$`), "no Secure on localhost");
    const after = strip(await ok.text());
    assert.match(after, /<p class="done">Added entry \d+<\/p>/);
    assert.match(after, new RegExp(`<li><b>${name}</b>: hi &lt;b&gt;</li>`), "the loads ran after the action");
    assert.match(after, new RegExp(`<span class="who wf-[0-9a-f]{6}">${name}</span>`), "a cookie set in the action is seen by the loads");
    assert.match(strip(await (await fetch(base + "/", { headers: { cookie: `x=1; name=${encodeURIComponent("Zoë Ann")}` } })).text()), /Zoë Ann/, "cookies.get, decoded");

    const data = await post({ name: "", message: "" }, "", { "x-wf-data": "1" });
    assert.equal(data.status, 200);
    const p = await data.json();
    assert.deepEqual([p.form, p.failed], [{ missing: "name", name: "", message: "" }, true], "data request: form and failed");

    const clear = await post({}, "?/clear");
    assert.equal(clear.status, 303, "redirect() in an action");
    assert.equal(clear.headers.get("location"), "/");
    assert.match(clear.headers.get("set-cookie"), /^name=; Path=\/; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; SameSite=Lax$/, "cookies.delete, kept with the redirect");
    assert.deepEqual(await (await post({}, "?/clear", { "x-wf-data": "1" })).json(), { redirect: "/" });
    assert.equal((await post({}, "?/nope")).status, 404, "no such action");
    const put = await fetch(base + "/guestbook", { method: "PUT" });
    assert.equal(put.status, 405);
    assert.equal(put.headers.get("allow"), "GET, HEAD, POST");
    assert.equal((await fetch(base + "/", { method: "POST" })).headers.get("allow"), "GET, HEAD", "a page without actions takes no posts");
  });
}

test("layouts: nested, each with its own data, and the data-only response", async () => {
  const html = (await (await fetch(runtimes.node + "/users/2")).text()).replace(/<!--[^>]*-->/g, "");
  assert.match(html, /<header class="site wf-[0-9a-f]{6}"><b class="wf-[0-9a-f]{6}">Wingfold demo<\/b>/, "root layout with its load() data");
  assert.match(html, /<main class="wf-[0-9a-f]{6}"><section class="users"><p class="user">User 2<\/p><\/section><\/main>/, "users layout inside it");
  const res = await fetch(runtimes.bun + "/users/2", { headers: { "x-wf-data": "1" } });
  assert.match(res.headers.get("content-type"), /json/);
  assert.deepEqual(await res.json(), { params: { id: "2" }, data: { id: 2 }, layoutData: [{ site: "Wingfold demo", name: null }, null], title: "User 2 | Wingfold demo", meta: { description: "The Wingfold demo app", "og:site_name": "Wingfold demo" }, links: [{ rel: "icon", href: "/favicon.svg", type: "image/svg+xml" }], scripts: [{ src: "https://cdn.example.com/profile-card.js", async: true }], jsonld: [{ "@context": "https://schema.org", "@type": "Person", identifier: 2, name: "User 2" }], locale: "ja" });
});

test("client: hydrates the page, navigates between pages, back and forward", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/")).text();
  const dom = new JSDOM(html, { url: base + "/" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = () => document.getElementById("wf-app");
  const text = () => app().textContent.replace(/\s+/g, "");
  const until = async (pred, what) => {
    for (let i = 0; i < 200 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(pred(), what);
  };
  const ssrText = app().textContent.replace(/\{.*\}/, "").replace(/\s+/g, "");
  const ssrElements = [...app().querySelectorAll("*")].filter((e) => e.id !== "wf-data");

  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const { default: Layout } = await import("/_wf/app/routes/+layout.js");
  const { default: Page } = await import("/_wf/app/routes/+page.js");
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, [Layout, Page]);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, [], "hydrated without a mismatch");
  const elements = [...app().querySelectorAll("*")];
  assert.ok(elements.length === ssrElements.length && elements.every((e, i) => e === ssrElements[i]), "layout and page kept the server's elements");
  assert.equal(text(), ssrText, "same text as the server rendered");

  const click = (el) => el.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  const counter = () => app().querySelector("button.counter");
  const visits = () => app().querySelector("button.visits");
  click(counter());
  assert.equal(counter().textContent, "Clicks: 4");
  click(visits());
  click(visits());
  assert.equal(visits().textContent, "Layout state: 2");
  const header = app().querySelector("header.site");

  click(app().querySelector('nav a[href="/users/2"]'));
  await until(() => text().includes("User2"), "navigated to /users/2");
  const sheets = [...document.querySelectorAll('link[rel="stylesheet"]')].map((l) => l.getAttribute("href"));
  assert.ok(sheets.includes(h("/_wf/css/app.css")), "the shared CSS added on the first navigation: " + sheets);
  const own = stylesheets.find((s) => s.css.includes(".user{"));
  assert.ok(own && own.status === 200 && sheets.includes(own.href), "the user page's own CSS loaded before it was shown");
  assert.ok(!stylesheets.some((s) => s.css.includes("never-used")), "rules no page uses are gone");
  assert.equal(document.querySelector("style[data-wf-css]"), null, "the first page's inline CSS gives way to the files");
  assert.equal(location.pathname, "/users/2");
  assert.equal(app().querySelector("header.site"), header, "the root layout stayed (same element)");
  assert.equal(visits().textContent, "Layout state: 2", "and kept its state");
  const section = app().querySelector("section.users");
  assert.ok(section, "the users layout came in");

  assert.equal(document.title, "User 2 | Wingfold demo", "title follows the page");

  click(app().querySelector('nav a[href="/users/1"]'));
  await until(() => text().includes("User1"), "navigated to /users/1");
  const ld = document.head.querySelectorAll('script[type="application/ld+json"][data-wf]');
  assert.equal(ld.length, 1, "JSON-LD follows the page (replaced, not added)");
  assert.equal(JSON.parse(ld[0].textContent).identifier, 1);
  assert.equal(document.head.querySelectorAll('script[src="https://cdn.example.com/profile-card.js"]').length, 1, "an external script is added once");
  assert.equal(app().querySelector("section.users"), section, "same page component: only its params changed");
  assert.equal(app().querySelector("header.site"), header);

  history.back();
  await until(() => text().includes("User2"), "back to /users/2");
  history.back();
  await until(() => !!counter(), "back home");
  assert.equal(location.pathname, "/");
  assert.equal(app().querySelector("section.users"), null, "users layout gone");
  assert.equal(app().querySelector("header.site"), header, "root layout still the same");
  assert.equal(visits().textContent, "Layout state: 2");
  assert.equal(counter().textContent, "Clicks: 3", "the page itself is new");
  click(counter());
  assert.equal(counter().textContent, "Clicks: 4", "and works");

  // A link whose load redirects ends up at the target, in-app.
  const zero = document.createElement("a");
  zero.href = "/users/0";
  app().append(zero);
  click(zero);
  await until(() => location.pathname === "/users/1" && text().includes("User1"), "followed the redirect to /users/1");
  assert.equal(document.title, "User 1 | Wingfold demo");
  assert.equal(app().querySelector("header.site"), header, "still the same layout");
  history.back();
  await until(() => location.pathname === "/" && !!counter(), "back home (the redirecting URL was never an entry)");

  const api = app().ownerDocument.createElement("a");
  api.href = "/api/hello";
  app().append(api);
  const ev = new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
  api.dispatchEvent(ev);
  assert.equal(ev.defaultPrevented, false, "links to non-pages are left to the browser");
});

test("an error page hydrates too", async () => {
  const html = await (await fetch(runtimes.node + "/users/abc")).text();
  const dom = new JSDOM(html, { url: runtimes.node + "/users/abc" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = document.getElementById("wf-app");
  const before = [...app.querySelectorAll("*")].filter((e) => e.id !== "wf-data");
  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const { default: Layout } = await import("/_wf/app/routes/+layout.js");
  const { default: ErrorPage } = await import("/_wf/app/routes/+error.js");
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, [Layout, ErrorPage]);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, []);
  const after = [...app.querySelectorAll("*")];
  assert.ok(after.length === before.length && after.every((e, i) => e === before[i]), "the server's elements, in place");
  assert.equal(app.querySelector("h1.error").textContent, "404");
});

test("client: the typed client (app/$api.ts) calls the endpoints from a page: list, 401 without sign-in, add, toggle", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/todos")).text();
  const dom = new JSDOM(html, { url: base + "/todos" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  Object.assign(globalThis, { FormData: w.FormData, HTMLFormElement: w.HTMLFormElement });
  globalThis.addEventListener = w.addEventListener.bind(w);
  // As a browser: relative URLs, and the cookie the user signed in with.
  let jar = "";
  const realFetch = globalThis.fetch;
  const calls = [];
  globalThis.fetch = async (url, init = {}) => {
    calls.push(`${init.method ?? "GET"} ${url}`);
    return realFetch(new URL(String(url), base), { ...init, headers: { ...init.headers, ...(jar ? { cookie: jar } : {}) } });
  };
  try {
    const app = () => document.getElementById("wf-app");
    const until = async (pred, what) => {
      for (let i = 0; i < 300 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
      assert.ok(pred(), what);
    };
    const { start } = await import("/_wf/runtime/index.js");
    const routes = await import("/_wf/routes.js");
    const { default: Layout } = await import("/_wf/app/routes/+layout.js");
    const { default: Page } = await import("/_wf/app/routes/todos/+page.js");
    start(routes, [Layout, Page]);
    const items = () => [...app().querySelectorAll("ul.todos li")].map((li) => li.textContent.trim());
    await until(() => items().length > 0, "the list from GET /api/todos");
    assert.equal(calls[0], "GET /api/todos?limit=50", "the query from the typed call");
    assert.ok(items().some((t) => t.endsWith("Buy milk")));
    const input = app().querySelector("input.title");
    const type = (v) => {
      input.value = v;
      input.dispatchEvent(new w.Event("input", { bubbles: true }));
    };
    type("From the browser");
    app().querySelector("button.add").click();
    await until(() => app().querySelector("p.problem").textContent === "401", "ApiError(401) without sign-in");
    jar = "name=browser";
    app().querySelector("button.add").click();
    await until(() => items().some((t) => t.endsWith("From the browser")), "added with POST /api/todos");
    assert.ok(calls.includes("POST /api/todos"));
    const mine = [...app().querySelectorAll("ul.todos li")].find((li) => li.textContent.includes("From the browser"));
    mine.querySelector("button.toggle").click();
    await until(() => [...app().querySelectorAll("ul.todos li")].find((li) => li.textContent.includes("From the browser"))?.className === "done", "PATCH /api/todos/:id");
    assert.ok(calls.some((c) => /^PATCH \/api\/todos\/\d+$/.test(c)), "the :id filled in");
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("client: forms post in place (fail, success, reset), cookies reach the layout, an action's redirect is followed, <meta> follows the page", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/guestbook")).text();
  const dom = new JSDOM(html, { url: base + "/guestbook" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  Object.assign(globalThis, { FormData: w.FormData, HTMLFormElement: w.HTMLFormElement });
  globalThis.addEventListener = w.addEventListener.bind(w);
  // The browser keeps the cookies the server sets: here, by hand.
  let jar = "";
  const realFetch = globalThis.fetch;
  globalThis.fetch = async (url, init = {}) => {
    const r = await realFetch(url, { ...init, headers: { ...init.headers, cookie: jar } });
    const c = r.headers.get("set-cookie");
    if (c) jar = c.startsWith("name=;") ? "" : c.split(";")[0];
    return r;
  };
  const posts = [];
  w.HTMLFormElement.prototype.submit = () => posts.push("native");
  try {
    const app = () => document.getElementById("wf-app");
    const until = async (pred, what) => {
      for (let i = 0; i < 200 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
      assert.ok(pred(), what);
    };
    const { start } = await import("/_wf/runtime/index.js");
    const routes = await import("/_wf/routes.js");
    const { default: Layout } = await import("/_wf/app/routes/+layout.js");
    const { default: Page } = await import("/_wf/app/routes/guestbook/+page.js");
    const warnings = [];
    const warn = console.warn;
    console.warn = (m) => warnings.push(m);
    try {
      start(routes, [Layout, Page]);
    } finally {
      console.warn = warn;
    }
    assert.deepEqual(warnings, [], "hydrated without a mismatch");
    const header = app().querySelector("header.site");
    const input = (n) => app().querySelector(`input[name=${n}]`);
    const submit = (cls) => app().querySelector(`button.${cls}`).click();
    const metaDesc = () => document.head.querySelector('meta[name="description"]').getAttribute("content");
    const count = () => app().querySelectorAll("ul.entries li").length;
    const before = count();
    assert.equal(metaDesc(), `${before} entries`);

    input("message").value = "no name";
    submit("add");
    await until(() => !!app().querySelector("p.problem"), "fail(): the message shows, no reload");
    assert.equal(app().querySelector("p.problem").textContent, "Enter a name");
    assert.equal(input("message").value, "no name", "a failed form keeps what was typed");
    assert.equal(location.pathname, "/guestbook");

    input("name").value = "Cleo";
    input("message").value = "Hello";
    submit("add");
    await until(() => !!app().querySelector("p.done"), "success shows");
    assert.equal(app().querySelector("p.problem"), null);
    assert.equal(count(), before + 1, "fresh data after the action");
    assert.equal(app().querySelector("ul.entries li:last-child").textContent, "Cleo: Hello");
    assert.equal(app().querySelector("span.who").textContent, "Cleo", "the cookie the action set reached the layout's load");
    assert.equal(app().querySelector("header.site"), header, "the layout stayed");
    assert.equal(input("message").value, "", "the form was reset");
    assert.equal(metaDesc(), `${before + 1} entries`, "<meta> follows the data");
    assert.equal(document.head.querySelectorAll('meta[name="description"]').length, 1);

    submit("clear");
    await until(() => location.pathname === "/" && !!app().querySelector("button.counter"), "the action's redirect is followed in-app");
    assert.equal(app().querySelector("header.site"), header, "still the same layout");
    assert.equal(app().querySelector("span.who"), null, "the cookie was deleted");
    assert.equal(metaDesc(), "The Wingfold demo app");
    assert.equal(document.head.querySelector('meta[property="og:title"]'), null, "the page's own tags are gone");
    assert.deepEqual(posts, [], "never fell back to a native post");
  } finally {
    globalThis.fetch = realFetch;
  }
});

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: a page compiled to WebAssembly (sorting): its .wasm is preloaded and served`, async () => {
    const base = runtimes[rt];
    const html = await (await fetch(base + "/scores")).text();
    assert.match(html, new RegExp(`<link rel="preload" href="${rx("/_wf/app/routes/scores/page.wasm")}" as="fetch" type="application/wasm" crossorigin>`));
    assert.doesNotMatch(await (await fetch(base + "/")).text(), /rel="preload"/, "pages without WebAssembly preload nothing");
    const wasm = await fetch(base + h("/_wf/app/routes/scores/page.wasm"));
    assert.equal(wasm.status, 200);
    assert.equal(wasm.headers.get("content-type"), "application/wasm", "so browsers compile it while it downloads");
    const bytes = new Uint8Array(await wasm.arrayBuffer());
    assert.deepEqual([...bytes.subarray(0, 4)], [0, 0x61, 0x73, 0x6d]);
    assert.match(html.replace(/<!--[^>]*-->/g, ""), /<button class="bump">Linus: 50<\/button><\/li><li><button class="bump">Grace: 40<\/button><\/li><li><button class="bump">Ada: 30<\/button>/, "sorted on the server too");
  });
}

test("client: the WebAssembly page hydrates, re-sorts on click, and is reached by in-app navigation", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/scores")).text();
  const dom = new JSDOM(html, { url: base + "/scores" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = () => document.getElementById("wf-app");
  const names = () => [...app().querySelectorAll("ol.ranking button")].map((b) => b.textContent);
  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const { default: Layout } = await import("/_wf/app/routes/+layout.js");
  const { default: Page } = await import("/_wf/app/routes/scores/+page.js");
  const wasmName = h("/_wf/app/routes/scores/page.wasm").split("/").pop();
  assert.ok(readFileSync(join(out, "client", h("/_wf/app/routes/scores/+page.js")), "utf8").match(new RegExp(`\\.wasm_load\\(new URL\\(["'\`]\\./${wasmName.replace(/\./g, "\\.")}["'\`], ?import\\.meta\\.url\\)`)), "the client module uses WebAssembly (minified)");
  const before = [...app().querySelectorAll("*")];
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, [Layout, Page]);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, []);
  assert.ok([...app().querySelectorAll("*")].every((e, i) => e === before[i]), "hydrated in place");
  assert.deepEqual(names(), ["Linus: 50", "Grace: 40", "Ada: 30"]);
  const ada = app().querySelectorAll("ol.ranking button")[2];
  ada.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  assert.deepEqual(names(), ["Ada: 45", "Linus: 50", "Grace: 40"].sort((a, b) => Number(b.split(": ")[1]) - Number(a.split(": ")[1])), "re-sorted in WebAssembly");
  assert.equal(app().querySelectorAll("ol.ranking button")[1], ada, "the same element, moved (keyed)");

  const click = (el) => el.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  click(app().querySelector('nav a[href="/"]'));
  for (let i = 0; i < 200 && !app().querySelector("button.counter"); i++) await new Promise((r) => setTimeout(r, 10));
  click(app().querySelector('nav a[href="/scores"]'));
  for (let i = 0; i < 200 && !app().querySelector("ol.ranking"); i++) await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(names(), ["Linus: 50", "Grace: 40", "Ada: 30"], "a fresh page, back by navigation");
  assert.equal(document.head.querySelectorAll(`link[rel="preload"][href="${h("/_wf/app/routes/scores/page.wasm")}"]`).length, 1, "not preloaded twice");
});

test("node: 103 Early Hints while an async load runs; <link>s and Link header for the page's JS and .wasm", async () => {
  const base = runtimes.node;
  const hints = [];
  const final = await new Promise((ok, fail) => {
    const req = httpRequest(base + "/scores", (res) => {
      let body = "";
      res.on("data", (c) => (body += c));
      res.on("end", () => ok({ status: res.statusCode, headers: res.headers, body }));
    });
    req.on("information", (info) => hints.push(info));
    req.on("error", fail);
    req.end();
  });
  assert.equal(hints.length, 1, "one 103 before the page");
  assert.equal(hints[0].statusCode, 103);
  const link = hints[0].headers.link;
  for (const want of [`<${h("/_wf/runtime/index.js")}>; rel=modulepreload`, `<${h("/_wf/app/routes/scores/+page.js")}>; rel=modulepreload`, `<${h("/_wf/app/routes/scores/page.wasm")}>; rel=preload; as=fetch; crossorigin`]) assert.ok(link.includes(want), `${want} in ${link}`);
  assert.equal(final.status, 200);
  assert.equal(final.headers.link, link, "the same as a Link header (Cloudflare turns it into Early Hints)");
  const head = final.body.slice(0, final.body.indexOf("</head>"));
  assert.match(head, /<link rel="icon" href="\/favicon\.svg" type="image\/svg\+xml" data-wf><link rel="canonical" href="https:\/\/example\.com\/scores" data-wf>/, "links() of the layout, then the page");
  assert.ok(head.includes(`<link rel="modulepreload" href="${h("/_wf/app/routes/+layout.js")}"><link rel="modulepreload" href="${h("/_wf/app/routes/scores/+page.js")}">`));
  // A page whose load is synchronous: no 103 (nothing to wait for).
  const sync = [];
  await new Promise((ok) => {
    const req = httpRequest(base + "/guestbook", (res) => {
      res.resume();
      res.on("end", ok);
    });
    req.on("information", (i) => sync.push(i));
    req.end();
  });
  assert.equal(sync.length, 0);
});

test("client: errors from load and from actions show the error page in place, inside the layout", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/guestbook")).text();
  const dom = new JSDOM(html, { url: base + "/guestbook" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  Object.assign(globalThis, { FormData: w.FormData, HTMLFormElement: w.HTMLFormElement });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const posts = [];
  w.HTMLFormElement.prototype.submit = () => posts.push("native");
  const app = () => document.getElementById("wf-app");
  const until = async (pred, what) => {
    for (let i = 0; i < 200 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(pred(), what);
  };
  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const { default: Layout } = await import("/_wf/app/routes/+layout.js");
  const { default: Page } = await import("/_wf/app/routes/guestbook/+page.js");
  start(routes, [Layout, Page]);
  const header = app().querySelector("header.site");
  const visits = () => app().querySelector("button.visits");
  visits().click();
  assert.equal(document.head.querySelectorAll('link[rel="icon"][data-wf]').length, 1);

  app().querySelector("button.lock").click();
  await until(() => !!app().querySelector("h1.error"), "the action's error page, in place");
  assert.equal(app().querySelector("h1.error").textContent, "403");
  assert.equal(app().querySelector("p.message").textContent, "Only admins can lock the guestbook");
  assert.equal(app().querySelector("header.site"), header, "inside the same layout, its state kept");
  assert.equal(visits().textContent, "Layout state: 1");
  assert.deepEqual(posts, [], "the action was not posted again");

  const bad = document.createElement("a");
  bad.href = "/users/abc";
  app().append(bad);
  bad.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  await until(() => location.pathname === "/users/abc", "moved to the URL");
  await until(() => app().querySelector("p.message")?.textContent === "No user \"abc\"", "load's error(404), in place");
  assert.equal(app().querySelector("header.site"), header, "no full load: the same layout");
  assert.equal(visits().textContent, "Layout state: 1");

  const scores = document.createElement("a");
  scores.href = "/scores";
  app().append(scores);
  scores.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  await until(() => !!app().querySelector("ol.ranking"), "and on to a page again");
  assert.equal(app().querySelector("h1.error"), null);
  assert.equal(document.head.querySelector('link[rel="canonical"][data-wf]').getAttribute("href"), "https://example.com/scores", "<link>s follow the page");
  assert.equal(document.title, "Scores (Winter 2026) | Wingfold demo");
});

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: promises returned by load are streamed: the page first ({#await} pending), each value when it settles`, async () => {
    const base = runtimes[rt];
    const t0 = Date.now();
    const res = await fetch(base + "/feed?delay=400");
    assert.equal(res.status, 200);
    const reader = res.body.getReader();
    const dec = new TextDecoder();
    const parts = [];
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      parts.push({ at: Date.now() - t0, text: dec.decode(value, { stream: true }) });
    }
    const all = parts.map((p) => p.text).join("");
    const firstAt = parts.find((p) => p.text.includes("Loading posts"))?.at;
    const postsAt = parts.find((p) => p.text.includes("__wf.s(0, true"))?.at;
    assert.ok(firstAt < 300, `the page with its pending blocks came first (${firstAt} ms)`);
    assert.ok(postsAt >= 380, `the value when it settled (${postsAt} ms)`);
    const page = all.replace(/<!--[^>]*-->/g, "");
    assert.match(page, /<p class="now">the part that comes first<\/p><p class="author">Ada \(… followers\)<\/p><p class="loading">Loading posts…<\/p><p class="loading">Counting…<\/p>/);
    assert.match(page, /"posts":\{"__wf_p":0\},"stats":\{"__wf_p":1\},"author":\{"name":"Ada","followers":\{"__wf_p":2\}\}/, "promises as markers in the page data, nested ones too");
    assert.ok(all.indexOf("<script>__wf.s(2, true, 1234)</script>") > 0, "the nested promise is streamed");
    const i1 = all.indexOf('<script>__wf.s(1, false, {"message":"Could not load the stats"})</script>');
    const i0 = all.indexOf('<script>__wf.s(0, true, [{"id":1,"title":"Streaming is in"},{"id":2,"title":"{#await} works"}])</script>');
    assert.ok(i1 > 0 && i0 > i1, "in the order they settled (the rejection first)");
    assert.ok(all.endsWith("</body></html>"));

    const data = await fetch(base + "/feed?delay=50", { headers: { "x-wf-data": "1" } });
    assert.match(data.headers.get("content-type"), /ndjson/);
    const lines = (await data.text()).trim().split("\n").map((l) => JSON.parse(l));
    assert.deepEqual(lines[0].data, { now: "the part that comes first", posts: { __wf_p: 0 }, stats: { __wf_p: 1 }, author: { name: "Ada", followers: { __wf_p: 2 } } });
    assert.deepEqual(lines.slice(1), [
      { p: 2, ok: true, v: 1234 },
      { p: 1, ok: false, v: { message: "Could not load the stats" } },
      { p: 0, ok: true, v: [{ id: 1, title: "Streaming is in" }, { id: 2, title: "{#await} works" }] },
    ]);
  });
}

test("client: a streamed page hydrates while pending and fills in as values arrive; in-app navigation streams too", async () => {
  const base = runtimes.node;
  const full = await (await fetch(base + "/feed?delay=30")).text();
  // The page as the browser has it before the values: up to the start script.
  const cut = full.indexOf("<script>__wf.s(");
  const settles = [...full.slice(cut).matchAll(/<script>(__wf\.s\([^<]*\))<\/script>/g)].map((m) => m[1]);
  assert.equal(settles.length, 3);
  const dom = new JSDOM(full.slice(0, cut) + "</body></html>", { url: base + "/feed", runScripts: "outside-only" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = () => document.getElementById("wf-app");
  const until = async (pred, what) => {
    for (let i = 0; i < 300 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(pred(), what);
  };
  // The registry the start script sets up (its imports are done by hand here).
  w.eval(full.slice(full.indexOf("<script>var __wf") + 8, full.indexOf("Promise.all([")));
  const before = [...app().querySelectorAll("*")].filter((e) => e.id !== "wf-data");
  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const { default: Layout } = await import("/_wf/app/routes/+layout.js");
  const { default: Page } = await import("/_wf/app/routes/feed/+page.js");
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, [Layout, Page]);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, [], "hydrated without a mismatch while pending");
  assert.ok([...app().querySelectorAll("*")].every((e, i) => e === before[i]), "the server's elements, in place");
  assert.equal(app().querySelectorAll("p.loading").length, 2);
  // The rest of the stream arrives: first the nested one (data.author.followers).
  w.eval(settles.shift());
  await until(() => app().querySelector("b.followers")?.textContent === "1234", "a nested promise fills in too");
  w.eval(settles[0]);
  await until(() => !!app().querySelector("p.failed"), "the rejection shows in {:catch}");
  assert.equal(app().querySelector("p.failed").textContent, "Could not load the stats");
  assert.equal(app().querySelectorAll("p.loading").length, 1);
  w.eval(settles[1]);
  await until(() => app().querySelectorAll("ul.posts li").length === 2, "the posts show in {:then}");
  const header = app().querySelector("header.site");

  const click = (el) => el.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  click(app().querySelector('nav a[href="/"]'));
  await until(() => !!app().querySelector("button.counter"), "home");
  click(app().querySelector('nav a[href="/feed"]'));
  await until(() => app().querySelectorAll("p.loading").length === 2, "navigated: pending first (the data came as NDJSON)");
  await until(() => app().querySelectorAll("ul.posts li").length === 2 && !!app().querySelector("p.failed") && !!app().querySelector("b.followers"), "then the values, in place");
  assert.equal(app().querySelector("header.site"), header, "same layout throughout");
});

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: client files have content-hashed names and are served as immutable`, async () => {
    const base = runtimes[rt];
    const urls = Object.values(manifest);
    assert.ok(urls.length > 10 && urls.every((u) => /\.[0-9a-f]{10}\.(js|wasm|css)$/.test(u)), JSON.stringify(urls.slice(0, 3)));
    for (const u of [h("/_wf/runtime/index.js"), h("/_wf/app/routes/scores/page.wasm")]) {
      const r = await fetch(base + u);
      assert.equal(r.status, 200, u);
      assert.equal(r.headers.get("cache-control"), "public, max-age=31536000, immutable", u);
    }
    assert.equal((await fetch(base + "/_wf/runtime/index.js")).status, 404, "the unhashed name is gone");
    const html = await (await fetch(base + "/")).text();
    assert.ok(!/\/_wf\/[^"]*[^0-9a-f]\.js"/.test(html.replace(/[0-9a-f]{10}\.js"/g, "")), "the page names only hashed files");
  });
}

test("CSS aggressive mode: class names shortened alike in HTML, CSS and client code; keep and safelist honored", async () => {
  const app = mkdtempSync(join(tmpdir(), "wingfold-kit-css-"));
  cpSync(join(root, "examples/kit-app"), app, { recursive: true });
  writeFileSync(join(app, "wf.json"), JSON.stringify({ ...JSON.parse(readFileSync(join(app, "wf.json"), "utf8")), css: { mode: "aggressive", keep: ["user"], safelist: ["never-*"] } }));
  const built = mkdtempSync(join(tmpdir(), "wingfold-kit-css-out-"));
  const log = execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", app, "--out", built], { stdio: "pipe" }).toString() + "";
  const base = await start(process.execPath, [join(built, "server/node.js")], 3209);
  const html = await (await fetch(base + "/")).text();
  const button = html.match(/<button class="([^"]+)">Clicks/)[1].split(" ");
  assert.ok(button.every((c) => c.length <= 2), "counter and its scope class shortened: " + button);
  const inline = html.match(/<style data-wf-css>([^<]*)<\/style>/)[1];
  assert.ok(inline.includes(`.${button[0]}.${button[1]}{font-weight:700}`) || inline.includes(`.${button[1]}.${button[0]}{font-weight:700}`), inline);
  assert.ok(!/counter|wf-[0-9a-f]{6}/.test(inline + html.slice(html.indexOf("<body"))), "no long name left");
  const m = JSON.parse(readFileSync(join(built, "manifest.json"), "utf8"));
  const client = readFileSync(join(built, "client", m["/_wf/app/lib/Counter.js"]), "utf8");
  assert.ok(client.includes(button.join(" ")) && !client.includes("counter"), "the client renders the same names (hydrates without a mismatch)");
  const user = await (await fetch(base + "/users/1")).text();
  assert.match(user, /<p class="user">/, "keep: the name stays");
  const css = readdirSync(join(built, "client/_wf/css")).filter((f) => f.endsWith(".css")).map((f) => readFileSync(join(built, "client/_wf/css", f), "utf8")).join("");
  assert.ok(css.includes(".user{") && css.includes(".never-used{color:red}") && !css.includes(".gone"), "kept, safelisted and pruned: " + css);
});

for (const rt of ["node", "bun", "deno"])
  test(`${rt}: OpenAPI document of the endpoints (app/wf.json "openapi") and Swagger UI`, async () => {
    const base = runtimes[rt];
    const r = await fetch(base + "/openapi.json");
    assert.equal(r.status, 200);
    assert.match(r.headers.get("content-type"), /application\/json/);
    const doc = await r.json();
    assert.equal(doc.openapi, "3.1.0");
    assert.deepEqual(doc.info, { title: "Wingfold demo API", version: "1.0.0" });
    assert.deepEqual(Object.keys(doc.paths).sort(), ["/api/hello", "/api/me", "/api/todos", "/api/todos/{id}", "/api/whoami"]);
    const get = doc.paths["/api/todos"].get;
    assert.equal(get.summary, "List todos");
    assert.deepEqual(get.parameters.find((p) => p.name === "limit").schema, { type: "integer", minimum: 1, maximum: 100, default: 20 });
    assert.equal(get.responses["200"].content["application/json"].schema.items.properties.created.format, "date-time");
    assert.deepEqual(doc.paths["/api/todos"].post.requestBody.content["application/json"].schema.required, ["title"], "priority has a default: may be left out");
    assert.equal(doc.paths["/api/todos/{id}"].get.responses["404"].description, "Not found");
    const { Validator } = await import("@seriousme/openapi-schema-validator");
    const result = await new Validator().validate(doc);
    assert.ok(result.valid, JSON.stringify(result.errors));
    const ui = await (await fetch(base + "/api-docs")).text();
    assert.match(ui, /SwaggerUIBundle\(\{ url: "\/openapi\.json"/);
  });

// A WebSocket handshake by hand: the HTTP answer when refused, or 101.
function handshake(base, path, headers = {}) {
  return new Promise((ok, fail) => {
    const u = new URL(path, base);
    const req = httpRequest({ host: u.hostname, port: u.port, path: u.pathname + u.search, headers: { connection: "Upgrade", upgrade: "websocket", "sec-websocket-version": "13", "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ==", ...headers } });
    req.on("upgrade", (res, sock) => {
      sock.destroy();
      ok({ status: 101, headers: res.headers });
    });
    req.on("response", (res) => {
      let body = "";
      res.on("data", (c) => (body += c));
      res.on("end", () => ok({ status: res.statusCode, body }));
    });
    req.on("error", fail);
    req.end();
  });
}

for (const rt of ["node", "bun", "deno"])
  test(`${rt}: WebSocket (+socket.ts): params / query / input checked, topics, close; Origin checked; the typed client`, async () => {
    const base = runtimes[rt];
    const ws = base.replace("http", "ws");
    const open = (path) =>
      new Promise((ok, fail) => {
        const s = new WebSocket(ws + path);
        const got = [];
        s.onmessage = (e) => got.push(JSON.parse(e.data));
        s.onopen = () => ok({ s, got });
        s.onerror = () => fail(new Error("could not connect: " + path));
      });
    const until = async (f, what) => {
      for (let i = 0; i < 200 && !f(); i++) await new Promise((r) => setTimeout(r, 10));
      assert.ok(f(), what);
    };
    const a = await open("/chat/r-" + rt + "?name=ada");
    const b = await open("/chat/r-" + rt + "?name=bob");
    const other = await open("/chat/elsewhere-" + rt);
    a.s.send(JSON.stringify({ text: "Hello" }));
    await until(() => b.got.some((m) => m.kind === "said"), "published to the room");
    const said = b.got.find((m) => m.kind === "said");
    assert.deepEqual({ ...said, at: 0 }, { kind: "said", name: "ada", text: "Hello", at: 0 });
    assert.ok(a.got.some((m) => m.kind === "joined" && m.name === "bob"), "a sees bob join");
    assert.deepEqual(other.got.map((m) => m.name), ["guest"], "another room: only its own (query default)");
    a.s.send(JSON.stringify({ text: "" }));
    await until(() => a.got.some((m) => m.error), "an invalid message is answered");
    assert.deepEqual(a.got.find((m) => m.error), { error: "invalid", issues: [{ path: "text", message: "Required" }] });
    assert.equal(b.got.filter((m) => m.kind === "said").length, 1, "not passed on");
    a.s.send("x".repeat(70000));
    await until(() => a.got.filter((m) => m.error).length === 2, "a big message (64-bit length) is read and checked");
    b.s.close();
    await until(() => a.got.some((m) => m.kind === "left" && m.name === "bob"), "close: the others are told");
    a.s.close();
    other.s.close();

    assert.equal((await handshake(base, "/chat/lobby", { origin: base })).status, 101, "same origin");
    assert.equal((await handshake(base, "/chat/lobby")).status, 101, "no Origin (not a browser)");
    const evil = await handshake(base, "/chat/lobby", { origin: "https://evil.test" });
    assert.equal(evil.status, 403, "another site's page may not open it with the user's cookies");
    const bad = await handshake(base, "/chat/NOT-OK", { origin: base });
    assert.equal(bad.status, 400);
    assert.equal(JSON.parse(bad.body).where, "params");
    assert.notEqual((await handshake(base, "/about")).status, 101, "no +socket.ts: not upgraded");

    // The typed client of app/$api.ts.
    const saved = globalThis.location;
    globalThis.location = { href: base + "/" };
    try {
      const { socket } = await import(h("/_wf/app/$api.js"));
      const c = socket("/chat/:room").connect({ params: { room: "typed-" + rt }, query: { name: "cli" } });
      const seen = [];
      c.on((m) => seen.push(m));
      c.send({ text: "before open" });
      await c.opened;
      await until(() => seen.some((m) => m.text === "before open"), "sent once open, received back typed");
      c.close();
    } finally {
      globalThis.location = saved;
    }
  });

for (const rt of ["node", "bun", "deno"])
  test(`${rt}: page cache (export const cache): hit, stale-while-revalidate, visitors with cookies get their own page, an action drops it`, async () => {
    const base = runtimes[rt];
    const page = async (headers = {}) => {
      const r = await fetch(base + "/cached?rt=" + rt, { headers });
      const html = await r.text();
      return { n: Number(/Renders: (?:<!--t-->)?(\d+)/.exec(html)[1]), cache: r.headers.get("x-wf-cache"), control: r.headers.get("cache-control") };
    };
    const first = await page();
    assert.equal(first.cache, null, "rendered");
    const again = await page();
    assert.equal(again.n, first.n, "the same page: not rendered again");
    assert.equal(again.cache, "hit");
    assert.equal(again.control, null, "hooks.ts reads cookies: no CDN caching (it would not tell visitors apart)");
    const mine = await page({ cookie: "name=ada" });
    assert.ok(mine.n > first.n && mine.cache === null, "a visitor with cookies: their own page");
    assert.equal((await page()).n, first.n, "…not kept for the others");
    const data = await fetch(base + "/cached?rt=" + rt, { headers: { "x-wf-data": "1" } }).then((r) => r.json());
    assert.ok(data.data.renders > first.n, "the data for navigation: kept apart from the HTML");
    await new Promise((r) => setTimeout(r, 1100));
    const stale = await page();
    assert.equal(stale.cache, "stale");
    assert.equal(stale.n, first.n, "stale: still served at once…");
    let fresh;
    for (let i = 0; i < 50 && !(fresh = await page()).cache; i++) await new Promise((r) => setTimeout(r, 20));
    assert.ok(fresh.n > first.n, "…and rendered again behind it");
    const kept = fresh.n;
    assert.equal((await fetch(base + "/cached?rt=" + rt, { method: "POST", body: new URLSearchParams() })).status, 200);
    const after = await page();
    assert.ok(after.n > kept && after.cache === null, "a form action that went through: the page is rendered again");
  });

test("page cache: a page that reads no cookies gets Cache-Control for CDNs; invalidate()", async () => {
  const { cached, invalidate } = await import("../packages/kit/src/cache.ts");
  const ctx = (path, headers = {}) => ({ path, query: new URLSearchParams(), header: (n) => headers[n], readCookies: false });
  let n = 0;
  const render = () => ({ status: 200, type: "text/html", body: "page " + ++n });
  const o = { maxAge: 60, staleWhileRevalidate: 600 };
  const r1 = cached(ctx("/a"), o, render);
  assert.equal(r1.headers["cache-control"], "public, max-age=0, s-maxage=60, stale-while-revalidate=600");
  assert.equal(cached(ctx("/a"), o, render).body, "page 1");
  assert.equal(cached(ctx("/a", { cookie: "x=1" }), o, render).body, "page 1", "did not read cookies: the same for everyone");
  assert.equal(cached(ctx("/a", { "accept-language": "en" }), { ...o, vary: ["accept-language"] }, render).body, "page 2", "vary: kept apart");
  const err = cached(ctx("/e"), o, () => ({ status: 404, type: "text/plain", body: "no" }));
  assert.equal(err.headers, undefined, "not 200: not kept, no header");
  assert.equal(invalidate("/a"), 2);
  assert.equal(cached(ctx("/a"), o, render).body, "page 3");
  assert.equal(invalidate((p) => p.startsWith("/")), 1);
});

for (const rt of ["node", "bun", "deno"])
  test(`${rt}: sessions: log in (encrypted cookie), required() endpoint, the page sees the user, log out; wrong password and tampering refused`, async () => {
    const base = runtimes[rt];
    const post = (path, body, cookie) => raw(base, path, { "content-type": "application/x-www-form-urlencoded", ...(cookie ? { cookie } : {}) }, "POST", body);
    assert.equal((await fetch(base + "/api/me")).status, 401, "no session: 401");
    assert.equal((await post("/account?/login", "name=ada&password=nope")).status, 400, "wrong password");
    const ok = await post("/account?/login", "name=ada&password=lovelace");
    assert.equal(ok.status, 200);
    const line = [].concat(ok.headers["set-cookie"]).find((c) => c.startsWith("wf_session="));
    assert.match(line, /^wf_session=[\w-]+; Path=\/; Max-Age=86400; HttpOnly; SameSite=Lax$/);
    assert.ok(!line.includes("ada"), "the data is encrypted");
    const cookie = line.split(";")[0];
    assert.deepEqual(await (await fetch(base + "/api/me", { headers: { cookie } })).json(), { id: 1, name: "ada" });
    assert.match((await (await fetch(base + "/account", { headers: { cookie } })).text()).replace(/<!--[^>]*-->/g, ""), /<p class="who">Logged in as ada<\/p>/);
    const forged = cookie.slice(0, -3) + (cookie.endsWith("AAA") ? "BBB" : "AAA");
    assert.equal((await fetch(base + "/api/me", { headers: { cookie: forged } })).status, 401, "changed cookie: refused");
    const out = await post("/account?/logout", "", cookie);
    assert.match([].concat(out.headers["set-cookie"]).join(), /wf_session=; Path=\/; Max-Age=0/);
  });

test("typed env (app/wf.json \"env\"): server values checked at start, public values fixed at build (.env too); the browser's code may not import server-only modules", async () => {
  const copy = () => {
    const app = mkdtempSync(join(tmpdir(), "wingfold-kit-env-"));
    cpSync(join(root, "examples/kit-app"), app, { recursive: true });
    return app;
  };
  const build = (app) => {
    const built = mkdtempSync(join(tmpdir(), "wingfold-kit-env-out-"));
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", app, "--out", built], { stdio: "pipe", env: { ...process.env, PUBLIC_SITE_NAME: "" } });
    return built;
  };
  // Generated files: types from the declaration.
  const app = copy();
  writeFileSync(join(app, ".env"), 'PUBLIC_SITE_NAME="from .env"\n');
  const built = build(app);
  const pub = readFileSync(join(app, "$env.ts"), "utf8");
  assert.match(pub, /readonly PUBLIC_SITE_NAME: string;/);
  assert.match(pub, /PUBLIC_SITE_NAME: "from \.env",/, "public: fixed at build time, from app/.env");
  assert.match(readFileSync(join(app, "$env.server.ts"), "utf8"), /readonly TODO_LIMIT: number;/);
  const base = await start(process.execPath, [join(built, "server/node.js")], 3214);
  assert.match(await (await fetch(base + "/")).text(), /<b class="wf-[0-9a-f]{6}">from \.env<\/b>/);

  // Server values: a wrong one stops the server with the list.
  const bad = spawn(process.execPath, [join(built, "server/node.js")], { env: { ...process.env, PORT: "3215", TODO_LIMIT: "many", SESSION_SECRET: "short" }, stdio: ["ignore", "ignore", "pipe"] });
  let err = "";
  bad.stderr.on("data", (d) => (err += d));
  const code = await new Promise((r) => bad.on("exit", r));
  assert.notEqual(code, 0);
  assert.match(err, /SESSION_SECRET: the length must be at least 32/);
  assert.match(err, /TODO_LIMIT must be an integer/);

  // A public value with no default and none given: the build stops.
  const app2 = copy();
  writeFileSync(join(app2, "wf.json"), JSON.stringify({ env: { PUBLIC_API: { public: true } } }));
  assert.throws(() => build(app2), (e) => /PUBLIC_API/.test(String(e.stderr)));

  // The browser's code importing the server's: the build stops.
  for (const [file, line] of [
    ["lib/Counter.wf", 'import { env } from "../$env.server.ts"'],
    ["routes/todos/+page.wf", 'import { login } from "../../lib/session.server.ts"'],
  ]) {
    const app3 = copy();
    const f = join(app3, file);
    writeFileSync(f, readFileSync(f, "utf8").replace("<script lang=\"ts\">", "<script lang=\"ts\">\n  " + line));
    assert.throws(() => build(app3), (e) => /imports the server-only .*\.server\.ts/.test(String(e.stderr)), file);
  }
  // Types only: fine.
  const app4 = copy();
  const f4 = join(app4, "routes/account/+page.wf");
  writeFileSync(f4, readFileSync(f4, "utf8").replace("<script lang=\"ts\">", '<script lang="ts">\n  import type { User } from "../../lib/session.server.ts"'));
  build(app4);
});

for (const rt of ["node", "bun", "deno"])
  test(`${rt}: i18n: locale from the path's prefix, <html lang>, t() with parameters and plurals, Intl formats, translator() in load`, async () => {
    const base = runtimes[rt];
    const page = async (path) => {
      const r = await fetch(base + path);
      return { status: r.status, html: (await r.text()).replace(/<!--[^>]*-->/g, "") };
    };
    const ja = await page("/i18n");
    assert.match(ja.html, /^<!doctype html><html lang="ja">/);
    assert.match(ja.html, /<title>こんにちは、Ada さん<\/title>/, "translator(ctx.locale) in load, title from it");
    assert.match(ja.html, /<p class="items">カートは空です<\/p>/, "plural: =0");
    // The yen sign is the runtime's ICU data: full-width on V8, half-width on Bun on macOS.
    assert.match(ja.html, /<p class="price">[￥¥]1,235<\/p>/, "Intl number format of the locale");
    assert.match(ja.html, /<a class="switch" href="\/en\/i18n">English<\/a>/, "href() to the other locale");
    const en = await page("/en/i18n");
    assert.match(en.html, /^<!doctype html><html lang="en">/);
    assert.match(en.html, /<h1>Hello, Ada<\/h1>/);
    assert.match(en.html, /<p class="day">December 9, 2026<\/p>/);
    assert.match(en.html, /<p class="price">\$1,234\.50<\/p>/);
    assert.match(en.html, /<a class="switch" href="\/i18n">日本語<\/a>/, "the default locale: no prefix");
    assert.ok(en.html.includes('"i18n":{"locale":"en","locales":["ja","en"],"default":"ja","messages":{') && en.html.includes('"greeting":"Hello, {name}"'), "the browser gets its locale's messages");
    assert.ok(!en.html.includes("こんにちは、{name}"), "…not the other locales'");
    assert.match((await page("/en/about")).html, /<html lang="en">/, "every route under the prefix");
    assert.equal((await page("/ja/i18n")).status, 404, "the default locale has no prefix");
    assert.equal((await page("/fr/i18n")).status, 404, "not a locale of the app");
    const data = await (await fetch(base + "/en/i18n", { headers: { "x-wf-data": "1" } })).json();
    assert.equal(data.locale, "en");
    assert.equal(data.i18n, undefined, "data for navigation: the locale, not the messages again");
  });

test("client: i18n page hydrates in its locale, t() follows state (plural forms), links to another locale load in full", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/en/i18n")).text();
  const dom = new JSDOM(html, { url: base + "/en/i18n" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const { start } = await import(h("/_wf/runtime/index.js"));
  const routes = await import(h("/_wf/routes.js"));
  const { default: Layout } = await import(h("/_wf/app/routes/+layout.js"));
  const { default: Page } = await import(h("/_wf/app/routes/i18n/+page.js"));
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, [Layout, Page]);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, [], "hydrated without a mismatch (the same messages as the server)");
  const items = () => document.querySelector(".items").textContent;
  assert.equal(items(), "Your cart is empty");
  document.querySelector("button.add").dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
  assert.equal(items(), "1 item in your cart", "plural: one");
  document.querySelector("button.add").dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
  assert.equal(items(), "2 items in your cart", "plural: other");
  const link = document.querySelector("a.switch");
  const ev = new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
  link.dispatchEvent(ev);
  assert.equal(ev.defaultPrevented, false, "another locale: left to the browser (its messages come with the page)");
});

test('OpenAPI from app/wf.json: true → only the document (Swagger UI only in wingfold kit dev unless asked); a taken path stops the build', async () => {
  const build = (setting) => {
    const app = mkdtempSync(join(tmpdir(), "wingfold-kit-oa-"));
    cpSync(join(root, "examples/kit-app"), app, { recursive: true });
    writeFileSync(join(app, "wf.json"), JSON.stringify({ ...JSON.parse(readFileSync(join(app, "wf.json"), "utf8")), openapi: setting }));
    const built = mkdtempSync(join(tmpdir(), "wingfold-kit-oa-out-"));
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", app, "--out", built], { stdio: "pipe" });
    return built;
  };
  const base = await start(process.execPath, [join(build(true), "server/node.js")], 3213);
  assert.equal((await fetch(base + "/openapi.json")).status, 200);
  assert.equal((await fetch(base + "/api-docs")).status, 404, "no Swagger UI in a build unless asked");
  assert.equal((await (await fetch(base + "/openapi.json")).json()).info.title, "Wingfold", "the app's title");
  assert.throws(() => build({ path: "/about" }), (e) => /\/about is already a route/.test(String(e.stderr)));
  assert.throws(() => build({ docs: 3 }), (e) => /openapi\.docs/.test(String(e.stderr)));
});

test('CSRF from app/wf.json: { "allow": [origins] } lets those post, false turns the check off, anything else stops the build', async () => {
  const build = (setting, port) => {
    const app = mkdtempSync(join(tmpdir(), "wingfold-kit-csrf-"));
    cpSync(join(root, "examples/kit-app"), app, { recursive: true });
    writeFileSync(join(app, "wf.json"), JSON.stringify({ ...JSON.parse(readFileSync(join(app, "wf.json"), "utf8")), csrf: setting }));
    const built = mkdtempSync(join(tmpdir(), "wingfold-kit-csrf-out-"));
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", app, "--out", built], { stdio: "pipe" });
    return start(process.execPath, [join(built, "server/node.js")], port);
  };
  const post = (base, origin) => raw(base, "/api/todos", { "content-type": "text/plain", origin, cookie: "name=csrf" }, "POST", '{"title":"x"}');
  const allowed = await build({ allow: ["https://partner.test"] }, 3210);
  assert.notEqual((await post(allowed, "https://partner.test")).status, 403, "an allowed origin");
  assert.equal((await post(allowed, "https://evil.test")).status, 403, "any other site still refused");
  const off = await build(false, 3211);
  assert.notEqual((await post(off, "https://evil.test")).status, 403, "false: no check");
  assert.throws(() => build({ allow: "https://partner.test" }, 3212), (e) => /csrf\.allow/.test(String(e.stderr)), "a wrong setting stops the build with what is expected");
});

test("the runtime served has what the app uses, and no more", () => {
  const dir = mkdtempSync(join(tmpdir(), "wingfold-kit-shake-"));
  const build = (page, ...args) => {
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(join(dir, "app/routes"), { recursive: true });
    writeFileSync(join(dir, "app/routes/+page.wf"), page);
    const r = spawnSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", join(dir, "app"), "--out", join(dir, "dist"), ...args], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
    const runtime = join(dir, "dist/client/_wf/runtime");
    const files = readdirSync(runtime).filter((f) => f.endsWith(".js"));
    return { files: files.map((f) => f.replace(/\.[0-9a-f]{10}\.js$/, ".js")).sort(), index: readFileSync(join(runtime, files.find((f) => f.startsWith("index"))), "utf8") };
  };
  const plain = build("<h1>Hello</h1>\n");
  assert.deepEqual(plain.files, ["index.js", "ops.js"], "no engine without a component that has one");
  const click = build(`<script lang="ts">\n  let n = $state(0)\n</script>\n<button onclick={() => n++}>{n}</button>\n`);
  assert.doesNotMatch(plain.index, /contextmenu|MutationObserver/);
  assert.ok(click.index.length > plain.index.length);
  assert.doesNotMatch(click.index, /MutationObserver|engineRan/, "no <select>, nothing for development tools");
  assert.match(build(`<script lang="ts">\n  let v = $state("a")\n</script>\n<select bind:value={v}><option>a</option></select>\n`).index, /MutationObserver/);
  const whole = build("<h1>Hello</h1>\n", "--no-hash");
  assert.ok(whole.files.includes("engine.js") && /MutationObserver/.test(whole.index), "whole with plain names (tests, tools)");
});

test("builds are deterministic: the same sources, the same hashed names", () => {
  const again = mkdtempSync(join(tmpdir(), "wingfold-kit-hash-"));
  execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", join(root, "examples/kit-app"), "--out", again, "--title", "wingfold kit"], { stdio: "pipe" });
  assert.deepEqual(JSON.parse(readFileSync(join(again, "manifest.json"), "utf8")), manifest, "the same sources: the same names (deterministic)");
});

// Bun's and Deno's own servers cannot send 103 or speak HTTP/2: the Node
// entry (node:http / node:http2) runs on them too and does both.
test("a page that imports many modules: what routes.js preloads exists (the minifier joins long lists)", () => {
  const app = mkdtempSync(join(tmpdir(), "wingfold-kit-many-"));
  const built = mkdtempSync(join(tmpdir(), "wingfold-kit-many-out-"));
  try {
    const all = Array.from({ length: 30 }, (_, i) => i + 1);
    mkdirSync(join(app, "lib"));
    mkdirSync(join(app, "routes/b"), { recursive: true });
    for (const n of all) writeFileSync(join(app, `lib/m${n}.ts`), `export const v${n}: number = ${n}\n`);
    writeFileSync(join(app, "routes/+page.wf"), '<a href="/b/">b</a>\n');
    writeFileSync(join(app, "routes/b/+page.wf"), `<script lang="ts">\n${all.map((n) => `  import { v${n} } from "../../lib/m${n}.ts"\n`).join("")}</script>\n<p>${all.map((n) => `{v${n}}`).join(" ")}</p>\n`);
    execFileSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "build", app, "--out", built], { stdio: "pipe" });
    const names = JSON.parse(readFileSync(join(built, "manifest.json"), "utf8"));
    const text = readFileSync(join(built, "client", names["/_wf/routes.js"]), "utf8");
    assert.match(text, /\.split\(/, "the list is long enough to be joined");
    const files = text.match(/\/_wf\/[^`"',]+/g);
    for (const n of all) assert.ok(files.includes(names[`/_wf/app/lib/m${n}.js`]), `m${n}`);
    assert.deepEqual(files.filter((f) => !existsSync(join(built, "client", f))), []);
  } finally {
    rmSync(app, { recursive: true, force: true });
    rmSync(built, { recursive: true, force: true });
  }
});

const nodeEntry = {
  node: (f) => [process.execPath, [f]],
  bun: (f) => [runner("bun"), [f]],
  deno: (f) => [runner("deno"), ["run", "--allow-net", "--allow-read", "--allow-env", f]],
};
for (const [rt, port] of [["node", 3204], ["bun", 3205], ["deno", 3206]])
test(`server/node.js on ${rt} over TLS: HTTP/2, with 103 Early Hints (where browsers use them)`, async (t) => {
  const { connect } = await import("node:http2");
  const dir = mkdtempSync(join(tmpdir(), "wf-tls-"));
  try {
    execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", join(dir, "k.pem"), "-out", join(dir, "c.pem"), "-days", "1", "-subj", "/CN=localhost"], { stdio: "pipe" });
  } catch {
    t.skip("openssl is not available");
    return;
  }
  const [cmd, args] = nodeEntry[rt](join(out, "server/node.js"));
  const p = spawn(cmd, args, { env: { ...process.env, PORT: String(port), TLS_KEY: join(dir, "k.pem"), TLS_CERT: join(dir, "c.pem") }, stdio: ["ignore", "pipe", "inherit"] });
  servers.push(p);
  const first = await new Promise((ok) => p.stdout.once("data", (d) => ok(String(d))));
  assert.match(first, new RegExp(`^https://localhost:${port}`));
  const session = connect(`https://localhost:${port}`, { rejectUnauthorized: false });
  try {
    const statuses = [];
    const body = await new Promise((ok, fail) => {
      const req = session.request({ ":path": "/scores?delay=100" });
      req.on("headers", (h) => statuses.push([h[":status"], h.link]));
      req.on("response", (h) => statuses.push([h[":status"], h.link]));
      let b = "";
      req.on("data", (c) => (b += c));
      req.on("end", () => ok(b));
      req.on("error", fail);
      req.end();
    });
    assert.equal(statuses[0][0], 103, "the hints first");
    assert.ok(statuses[0][1].includes(`<${h("/_wf/app/routes/scores/page.wasm")}>; rel=preload`), statuses[0][1]);
    assert.equal(statuses[1][0], 200);
    assert.match(body, /Scores/);
  } finally {
    session.close();
  }
});

for (const [rt, port] of [["bun", 3207], ["deno", 3208]])
  test(`server/node.js on ${rt}: 103 Early Hints over HTTP/1.1`, async () => {
    const [cmd, args] = nodeEntry[rt](join(out, "server/node.js"));
    const base = await start(cmd, args, port);
    const hints = [];
    const status = await new Promise((ok, fail) => {
      const req = httpRequest(base + "/scores?delay=50", (res) => {
        res.resume();
        res.on("end", () => ok(res.statusCode));
      });
      req.on("information", (i) => hints.push(i.statusCode));
      req.on("error", fail);
      req.end();
    });
    assert.deepEqual(hints, [103]);
    assert.equal(status, 200);
  });

/** A GET with exactly these headers (fetch would add its own Accept-Encoding and decode). */
function raw(base, path, headers = {}, method = "GET", body) {
  return new Promise((ok, fail) => {
    if (body !== undefined) headers = { "content-length": String(Buffer.byteLength(body)), ...headers };
    // As a browser (see fetch above): the page's own Origin unless the test gives one (null: none).
    if (method !== "GET" && method !== "HEAD" && method !== "OPTIONS" && !("origin" in headers)) headers = { ...headers, origin: base };
    if (headers.origin === null) {
      headers = { ...headers };
      delete headers.origin;
    }
    const req = httpRequest(base + path, { method, headers }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => ok({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
    });
    req.on("error", fail);
    req.end(body);
  });
}

const built = (rel) => readFileSync(join(out, "client", rel));

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: prerendered pages come from their files (brotli / gzip when accepted); other paths are rendered on request`, async () => {
    const base = runtimes[rt];
    const html = built("about.html").toString();
    assert.match(html.replace(/<!--[^>]*-->/g, ""), /<h1 class="about tone-long">a page made at build time<\/h1>(<img [^>]*>)+<p class="note">a value written after waiting<\/p>/, "the load's promise was awaited at build time");
    assert.ok(!html.includes("__wf.s("), "nothing left to stream");

    const br = await raw(base, "/about", { "accept-encoding": "gzip, deflate, br" });
    assert.equal(br.status, 200);
    assert.equal(br.headers["content-encoding"], "br");
    assert.equal(br.headers.vary, "accept-encoding");
    assert.match(br.headers["content-type"], /^text\/html/);
    assert.equal(brotliDecompressSync(br.body).toString(), html, "the built file");
    assert.ok(br.body.length < html.length / 2, `${br.body.length} bytes for ${html.length}`);
    const gz = await raw(base, "/about", { "accept-encoding": "gzip" });
    assert.equal(gz.headers["content-encoding"], "gzip");
    assert.equal(gunzipSync(gz.body).toString(), html);
    const plain = await raw(base, "/about");
    assert.equal(plain.headers["content-encoding"], undefined);
    assert.equal(plain.body.toString(), html);
    assert.equal((await raw(base, "/about", {}, "HEAD")).status, 200);

    // With a query string, or asked for its data: rendered as any page (here: streamed).
    const q = (await raw(base, "/about?fresh=1")).body.toString();
    assert.ok(q.includes("__wf.s(0, true"), "rendered now: the promise streamed");
    const data = JSON.parse((await raw(base, "/about/__data.json")).body.toString());
    assert.deepEqual(data.data, { what: "a page made at build time", note: "a value written after waiting" });
    assert.equal(data.title, "About this app | Wingfold demo");

    // entries(): one file each; another slug is rendered on request (here: its 404).
    for (const [slug, name] of [["intro", "Introduction"], ["routing", "Routing"]]) {
      const r = await raw(base, `/docs/${slug}`, { "accept-encoding": "br" });
      assert.equal(r.headers["content-encoding"], "br", slug);
      assert.match(brotliDecompressSync(r.body).toString(), new RegExp(`<title>${name} \\| Wingfold demo</title>`));
    }
    const zzz = await raw(base, "/docs/zzz", { "accept-encoding": "br" });
    assert.equal(zzz.status, 404);
    assert.match(zzz.body.toString(), /No page (?:&quot;|")zzz(?:&quot;|")/);

    // app/wf.json "i18n": the other locales are prerendered too (/en/about → en/about.html), and served from their files.
    const en = built("en/about.html").toString();
    assert.match(en, /<html lang="en">/, "made in its locale");
    assert.equal(JSON.parse(built("en/about/__data.json").toString()).data.what, "a page made at build time", "with its data");
    const enBr = await raw(base, "/en/about", { "accept-encoding": "br" });
    assert.equal(enBr.headers["content-encoding"], "br");
    assert.equal(brotliDecompressSync(enBr.body).toString(), en, "the built file");
    assert.match(built("en/docs/intro.html").toString(), /<title>Introduction \| Wingfold demo<\/title>/, "entries() in every locale");
  });

  test(`${rt}: app/static is served at its own path; client JS is minified and sent compressed`, async () => {
    const base = runtimes[rt];
    const icon = await raw(base, "/favicon.svg");
    assert.equal(icon.status, 200);
    assert.equal(icon.headers["content-type"], "image/svg+xml");
    assert.equal(icon.body.toString(), readFileSync(join(root, "examples/kit-app/static/favicon.svg"), "utf8"));
    const robots = await raw(base, "/robots.txt");
    assert.match(robots.headers["content-type"], /^text\/plain/);
    assert.equal(robots.body.toString(), "User-agent: *\nAllow: /\n");
    for (const p of ["/nope", "/%2e%2e/server/app.js", "/_wf", "/favicon.svg/x", "/.assetsignore", "/_headers", "/%2e%2e%2fserver%2fapp.js"]) {
      assert.equal((await raw(base, p)).status, 404, p);
    }
    assert.equal((await raw(base, "/about.html")).status, 200, "a prerendered page under its file name too");

    const router = h("/_wf/runtime/index.js");
    const js = built(router.slice(1).replace(/^_wf\//, "_wf/")).toString();
    assert.equal(js.trim().split("\n").length <= 3, true, "minified: a few lines at most");
    assert.ok(!/\n\s{2,}/.test(js), "no indentation left");
    const r = await raw(base, router, { "accept-encoding": "br" });
    assert.equal(r.headers["content-encoding"], "br");
    assert.equal(r.headers["cache-control"], "public, max-age=31536000, immutable");
    assert.equal(brotliDecompressSync(r.body).toString(), js);
    const wasm = await raw(base, h("/_wf/app/routes/scores/page.wasm"), { "accept-encoding": "gzip" });
    assert.equal(wasm.headers["content-type"], "application/wasm");
    assert.equal(wasm.headers["content-encoding"], "gzip");
    assert.deepEqual(new Uint8Array(gunzipSync(wasm.body)), new Uint8Array(built(h("/_wf/app/routes/scores/page.wasm").slice(1))));
  });
}

test("client: moving to a prerendered page reads its __data.json; a path not built falls back to the server", async () => {
  const base = runtimes.node;
  const html = await (await fetch(base + "/")).text();
  const dom = new JSDOM(html, { url: base + "/" });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = () => document.getElementById("wf-app");
  const until = async (pred, what) => {
    for (let i = 0; i < 300 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(pred(), what);
  };
  const asked = [];
  const real = globalThis.fetch;
  globalThis.fetch = (url, init) => (asked.push([String(url), init?.headers?.["x-wf-data"] ? "data" : "file"]), real(url, init));
  try {
    const { start } = await import("/_wf/runtime/index.js");
    const routes = await import("/_wf/routes.js");
    const { default: Layout } = await import("/_wf/app/routes/+layout.js");
    const { default: Page } = await import("/_wf/app/routes/+page.js");
    start(routes, [Layout, Page]);
    const go = (href) => {
      const a = document.createElement("a");
      a.href = href;
      app().append(a);
      a.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
    };
    go("/docs/routing");
    await until(() => app().querySelector("article.doc h1")?.textContent === "Routing", "the prerendered page");
    assert.deepEqual(asked.filter(([u]) => !u.includes("/_wf/")), [[base + "/docs/routing/__data.json", "file"]], "its data file, no request to the server's renderer");
    assert.equal(document.title, "Routing | Wingfold demo");
    asked.length = 0;
    go("/docs/zzz");
    await until(() => app().textContent.includes("No page \"zzz\""), "not built: the server's answer (its error page, in place)");
    assert.deepEqual(asked.filter(([u]) => !u.includes("/_wf/")), [[base + "/docs/zzz/__data.json", "file"], [base + "/docs/zzz", "data"]]);
    asked.length = 0;
    go("/about");
    await until(() => app().querySelector("p.note")?.textContent === "a value written after waiting", "about: the value as built");
  } finally {
    globalThis.fetch = real;
  }
});

for (const rt of ["node", "bun", "deno"]) {
  test(`${rt}: app/hooks.ts runs around pages, data and API requests (ctx.locals, error(), response headers); not static files`, async () => {
    const base = runtimes[rt];
    assert.deepEqual(JSON.parse((await raw(base, "/api/whoami")).body), { visitor: "Guest", trail: ["hooks", "api"] });
    assert.deepEqual(JSON.parse((await raw(base, "/api/whoami", { cookie: "name=Ada" })).body).visitor, "Ada", "ctx.locals set by the hook");
    const page = await raw(base, "/users/1");
    assert.equal(page.headers["x-handled-by"], "hooks.ts", "the hook changed the response");
    assert.equal((await raw(base, "/users/1", { "x-wf-data": "1" })).headers["x-handled-by"], "hooks.ts", "data requests too");
    const admin = await raw(base, "/admin/settings");
    assert.equal(admin.status, 403);
    assert.match(admin.body.toString().replace(/<!--[^>]*-->/g, ""), /<p class="message">Admins only<\/p>/, "error() in the hook: the error page");
    assert.equal((await raw(base, "/favicon.svg")).headers["x-handled-by"], undefined, "static files skip the hook");
  });

  test(`${rt}: endpoint(): params / query / body checked (400 with issues), derive() + rateLimit() per endpoint`, async () => {
    const base = runtimes[rt];
    const json = async (path, opts = {}) => {
      const r = await raw(base, path, opts.headers ?? {}, opts.method ?? "GET", opts.body);
      const isJson = (r.headers["content-type"] ?? "").includes("json");
      return { status: r.status, headers: r.headers, body: !r.body.length ? undefined : isJson ? JSON.parse(r.body) : r.body.toString() };
    };
    const list = await json("/api/todos");
    assert.equal(list.status, 200);
    assert.equal(list.body[0].title, "Buy milk");
    assert.equal(list.body[0].created, "1970-01-01T00:00:00.000Z");
    assert.equal(list.headers["x-content-type-options"], "nosniff");
    const badQuery = await json("/api/todos?limit=0");
    assert.equal(badQuery.status, 400);
    assert.deepEqual(badQuery.body, { error: "invalid", where: "query", issues: [{ path: "limit", message: "Must be at least 1" }] });
    const done = (await json("/api/todos?done=true")).body;
    assert.ok(done.every((t) => t.done === true) && !done.some((t) => t.title === "Buy milk"), "?done=true read as a boolean");
    const user = `u-${rt}`;
    const post = (body, type = "application/json", name = user) =>
      json("/api/todos", { method: "POST", headers: { "content-type": type, ...(name ? { cookie: `name=${name}` } : {}) }, body });
    assert.equal((await post('{"title":"x"}', "application/json", null)).status, 401, "auth (derive) stops it");
    const bad = await post('{"title":"","priority":"urgent"}');
    assert.equal(bad.status, 400);
    assert.deepEqual(bad.body.issues.map((i) => i.path), ["title", "priority"]);
    assert.equal((await post("{")).status, 400, "not JSON");
    const made = await post('{"title":"Milk","tags":["home"]}');
    assert.equal(made.status, 200);
    assert.equal(made.body.priority, "normal", "the default");
    assert.equal(made.body.owner, user, "ctx.locals.user from auth");
    const viaForm = await post("title=Caf%C3%A9&priority=high&tags=a&tags=b", "application/x-www-form-urlencoded");
    assert.deepEqual([viaForm.body.title, viaForm.body.priority, viaForm.body.tags], ["Café", "high", ["a", "b"]], "a form body, repeated fields as an array");
    // rateLimit({ max: 5 }) per user: 4 posts so far (refused ones count too; the 401 stopped before it).
    assert.equal((await post('{"title":"5"}')).status, 200);
    const sixth = await post('{"title":"6"}');
    assert.equal(sixth.status, 429);
    assert.ok(Number(sixth.headers["retry-after"]) > 0);
    assert.equal((await post('{"title":"other"}', "application/json", `${user}-2`)).status, 200, "another user counts on their own");
    // params: [id] read as an int.
    assert.equal((await json("/api/todos/abc")).body.where, "params");
    assert.equal((await json("/api/todos/999")).status, 404);
    assert.equal((await json(`/api/todos/${made.body.id}`)).body.title, "Milk");
    const patch = (name) => json(`/api/todos/${made.body.id}`, { method: "PATCH", headers: { "content-type": "application/json", cookie: `name=${name}` }, body: '{"done":true}' });
    assert.equal((await patch("someone-else")).status, 403);
    assert.equal((await patch(user)).body.done, true);
  });

  test(`${rt}: action(): invalid form → 400 page with each field's message and the values; cross-site form posts refused by default`, async () => {
    const base = runtimes[rt];
    const send = (body, origin = base) => raw(base, "/signup", { "content-type": "application/x-www-form-urlencoded", origin }, "POST", body);
    const bad = await send("name=A&email=no&age=9&plan=gold");
    assert.equal(bad.status, 400);
    const html = bad.body.toString().replace(/<!--[^>]*-->/g, "");
    const err = (k) => html.match(new RegExp(`data-for="${k}">([^<]*)<`))[1];
    assert.equal(err("name"), "At least 2 characters");
    assert.equal(err("email"), "Not an email address");
    assert.equal(err("age"), "Must be at least 13");
    assert.equal(err("plan"), "Must be one of \"free\", \"pro\"");
    assert.equal(err("agree"), "Please accept the terms", "an unchecked checkbox is false");
    assert.match(html, /<input name="name" value="A"/, "the value sent, to fill the form again");
    const good = await send("name=Ada&email=ada%40example.com&age=36&plan=pro&agree=on");
    assert.equal(good.status, 200);
    assert.match(good.body.toString().replace(/<!--[^>]*-->/g, ""), /<p class="welcome">Welcome, Ada \(36, pro\)<\/p>/);
    assert.equal((await send("name=Ada&email=a%40b.c&age=36&plan=pro&agree=on", "https://evil.test")).status, 403, "on by default: a form posted from another site");
    assert.equal((await send("name=Ada&email=a%40b.c&age=36&plan=pro&agree=on", null)).status, 403, "a form post without Origin");
    const api = await raw(base, "/api/todos", { "content-type": "text/plain", origin: "https://evil.test", cookie: "name=x" }, "POST", '{"title":"x"}');
    assert.equal(api.status, 403, "a text/plain body (sent cross-site without CORS) to an endpoint too");
    const json = await raw(base, "/api/todos", { "content-type": "application/json", origin: "https://evil.test", cookie: "name=csrf-json" }, "POST", '{"title":"x"}');
    assert.equal(json.status, 200, "JSON needs CORS from another site anyway: not refused here");
  });

  test(`${rt}: images of app/static are served as WebP widths (AVIF when accepted), with srcset, size and lazy loading`, async () => {
    const base = runtimes[rt];
    const html = (await raw(base, "/about")).body.toString();
    const imgs = html.match(/<img [^>]*>/g);
    assert.equal(imgs.length, 2);
    const [hero, small] = imgs;
    const ws = [...hero.matchAll(/\/_wf\/img\/harbor-(\d+)\.[0-9a-f]{10}\.webp (\d+)w/g)].map((m) => [Number(m[1]), Number(m[2])]);
    assert.deepEqual(ws, [[640, 640], [960, 960], [1280, 1280], [1600, 1600]], "widths up to the image's own (1600)");
    assert.match(hero, / sizes="100vw" width="1600" height="1000" loading="lazy" decoding="async"/);
    assert.match(hero, / alt="A photo of the harbor" class="hero"/, "the other attributes stay");
    assert.match(small, /harbor-320\.[0-9a-f]{10}\.webp 320w, \/_wf\/img\/harbor-640\.[0-9a-f]{10}\.webp 640w/, "width=320: 1x and 2x");
    assert.match(small, / sizes="320px" height="200"/, "the height from the image's ratio");
    assert.ok(!small.includes("loading="), "fetchpriority=high: not lazy");
    const url = hero.match(/src="([^"]+)"/)[1];
    const webp = await raw(base, url);
    assert.equal(webp.status, 200);
    assert.equal(webp.headers["content-type"], "image/webp");
    assert.equal(webp.headers["cache-control"], "public, max-age=31536000, immutable");
    assert.equal(webp.body.subarray(8, 12).toString(), "WEBP");
    const avif = await raw(base, url, { accept: "image/avif,image/webp,*/*" });
    assert.equal(avif.headers["content-type"], "image/avif", "AVIF for a browser that takes it");
    assert.equal(avif.headers.vary, "accept");
    assert.equal(avif.body.subarray(4, 12).toString(), "ftypavif");
    assert.ok(avif.body.length < webp.body.length, `AVIF smaller (${avif.body.length} < ${webp.body.length})`);
  });

  test(`${rt}: +middleware.ts wraps the routes under its folder, after hooks.ts (sequence, a Response, error())`, async () => {
    const base = runtimes[rt];
    const user = await raw(base, "/users/1");
    assert.equal(user.headers["x-area"], "users", "routes/users/+middleware.ts on /users/1");
    assert.equal(user.headers["x-handled-by"], "hooks.ts", "hooks.ts still around it");
    assert.equal((await raw(base, "/users/1", { "x-wf-data": "1" })).headers["x-area"], "users", "data requests too");
    assert.equal((await raw(base, "/")).headers["x-area"], undefined, "not outside its folder");
    const gone = await raw(base, "/users/999");
    assert.equal(gone.status, 404);
    assert.match(gone.body.toString().replace(/<!--[^>]*-->/g, ""), /No such user/, "error() in the middleware: the error page");
    const api = await raw(base, "/api/whoami");
    assert.equal(api.headers["access-control-allow-origin"], "*", "sequence(cors, trail) on the endpoint");
    assert.deepEqual(JSON.parse(api.body).trail, ["hooks", "api"], "hooks.ts first, then the folder's middleware");
    const pre = await raw(base, "/api/hello", { origin: "https://other.test", "access-control-request-method": "POST" }, "OPTIONS");
    assert.equal(pre.status, 204, "cors() answers the preflight");
    assert.equal(pre.headers["access-control-allow-methods"], "GET, POST");
    assert.equal(pre.headers["x-content-type-options"], "nosniff", "securityHeaders() in hooks.ts around it");
    assert.equal((await raw(base, "/users/1")).headers["access-control-allow-origin"], undefined, "the API's middleware stays under /api");
  });
}

test("the server's timeline is only for wingfold kit dev: no Server-Timing header, no /__wf_dev/timeline", async () => {
  const base = runtimes.node;
  const r = await fetch(base + "/account", { headers: { "x-wf-data": "1" } });
  await r.text();
  assert.equal(r.headers.get("server-timing"), null);
  assert.equal((await fetch(base + "/__wf_dev/timeline")).status, 404);
});
