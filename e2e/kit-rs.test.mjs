// Wingfold Kit with a Rust server: builds examples/kit-app-rs with cargo (its
// build.rs runs wingfold_build), runs the binary, and checks pages, data
// requests, errors, redirects, endpoints, cookies, files and CSRF over
// HTTP. Then the client takes the Rust server's page over in jsdom (the
// same check as for the TypeScript server: no mismatch, same elements).
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { brotliDecompressSync } from "node:zlib";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { register } from "node:module";
import { JSDOM as BaseJSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
let base = "";
let server;
let manifest = {};

before(async () => {
  // The build script's output folder: where the client files are (for the jsdom test).
  const lines = execFileSync("cargo", ["build", "-q", "-p", "kit-app-rs", "--message-format=json"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }).split("\n");
  const outDir = lines
    .filter((l) => l.startsWith("{"))
    .map((l) => JSON.parse(l))
    .find((m) => m.reason === "build-script-executed" && m.package_id.includes("kit-app-rs"))?.out_dir;
  assert.ok(outDir, "found the build script's output");
  manifest = JSON.parse(readFileSync(join(outDir, "wf/manifest.json"), "utf8"));
  const clientBase = pathToFileURL(join(outDir, "wf/client/_wf/")).href;
  register(
    "data:text/javascript," +
      encodeURIComponent(
        `const m = ${JSON.stringify(manifest)}; export async function resolve(s, c, next) { if (m[s]) s = m[s]; return s.startsWith("/_wf/") ? { url: ${JSON.stringify(clientBase)} + s.slice(5), shortCircuit: true } : next(s, c); }`,
      ),
  );
  server = spawn(join(root, "target/debug/kit-app-rs"), { env: { ...process.env, PORT: "3251" }, stdio: ["ignore", "pipe", "pipe"] });
  await new Promise((ok, fail) => {
    server.stdout.once("data", ok);
    server.once("exit", (c) => fail(new Error(`kit-app-rs exited ${c}`)));
  });
  base = "http://localhost:3251";
});
after(() => server?.kill());

// As a browser: a request that is not GET carries the page's own Origin (the CSRF check).
const nodeFetch = globalThis.fetch;
globalThis.fetch = (url, init = {}) => {
  const method = (init.method ?? "GET").toUpperCase();
  if (method === "GET" || method === "HEAD") return nodeFetch(url, init);
  const headers = new Headers(init.headers);
  if (!headers.has("origin")) headers.set("origin", new URL(String(url)).origin);
  return nodeFetch(url, { ...init, headers });
};

// jsdom does not fetch stylesheets: this one does, as a browser would, and fires load
// (the router shows a page once its CSS is in).
function JSDOM(html, opts) {
  const dom = new BaseJSDOM(html, opts);
  const w = dom.window;
  new w.MutationObserver((records) => {
    for (const r of records)
      for (const n of r.addedNodes)
        if (n.localName === "link" && n.rel === "stylesheet")
          fetch(new URL(n.getAttribute("href"), opts.url)).then(
            (res) => n.dispatchEvent(new w.Event(res.ok ? "load" : "error")),
            () => n.dispatchEvent(new w.Event("error")),
          );
  }).observe(w.document.head, { childList: true });
  return dom;
}

const get = (path, init) => fetch(base + path, init);
const json = (path, init = {}) => get(path, { ...init, headers: { ...init.headers, "x-wf-data": "1" } });
const plain = (html) => html.replace(/<!--[^>]*-->/g, "");

test("a page: load's data rendered inside the layout, the props for the client, title, preloads", async () => {
  const res = await get("/");
  assert.equal(res.status, 200);
  assert.match(res.headers.get("content-type"), /text\/html/);
  assert.match(res.headers.get("link"), /rel=modulepreload/, "Link header for the page's modules");
  const html = await res.text();
  assert.match(html, /^<!doctype html><html lang="ja"><head><meta charset="utf-8">/, "app/wf.json \"i18n\": the page's locale");
  assert.match(html, /<title>Wingfold Rust demo<\/title>/, "the layout's title()");
  assert.match(html, /<div id="wf-app"><!--\[-->/, "one region for the client to hydrate");
  const text = plain(html);
  assert.match(text, /<p class="total">2 people<\/p>/);
  assert.match(text, /<li><a href="\/users\/1">Ada<\/a><\/li><li><a href="\/users\/2">Linus<\/a><\/li>/, "{#each} over the Rust Vec");
  assert.match(text, /<button class="counter wf-[0-9a-f]{6}">Clicks: 1<\/button>/, "a component with a prop and scoped CSS");
  const data = JSON.parse(html.match(/<script type="application\/json" id="wf-data">(.*?)<\/script>/)[1]);
  assert.equal(data.i18n.locale, "ja");
  assert.equal(data.i18n.messages["nav.home"], "ホーム", "the locale's messages, for the browser's t()");
  delete data.i18n;
  assert.deepEqual(data, { params: {}, data: { users: [{ id: 1, name: "Ada" }, { id: 2, name: "Linus" }], total: 2 }, layoutData: [{ site: "Wingfold Rust demo", visitor: null }], title: "Wingfold Rust demo", links: [{ href: "/favicon.svg", rel: "icon", type: "image/svg+xml" }], locale: "ja" });
  assert.match(html, /<link href="\/favicon.svg" rel="icon" type="image\/svg\+xml" data-wf>/, "the layout's links()");
  assert.match(plain(html), /<button class="counter wf-[0-9a-f]{6}">Clicks: 1<\/button><\/p>|Clicks: 1<\/button>/);
  assert.match(html, /Clicks: <!--t-->1<!----><\/button><!--\]--><!----><!--\[--><!--\]--><!---->/, "<script ssr=\"client\">: an empty region for the browser to draw in");
  assert.match(html, /<style data-wf-css>[^<]*\.counter/, "the page's CSS inline");
  const head = await get("/", { method: "HEAD" });
  assert.equal(head.status, 200);
  assert.equal(await head.text(), "");
});

test("params, title() and meta() of the page, escaping, and the data-only response", async () => {
  const html = await (await get("/users/2")).text();
  assert.match(html, /<title>Linus<\/title>/);
  assert.match(html, /<meta name="description" content="&lt;kernel&gt; &amp; git" data-wf><meta property="og:title" content="Linus" data-wf>/);
  assert.match(plain(html), /<p class="bio">&lt;kernel&gt; &amp; git<\/p>/);
  assert.ok(!html.includes('"bio":"<'), "< in the data JSON is escaped");
  const res = await json("/users/2");
  assert.match(res.headers.get("content-type"), /x-ndjson/, "a value comes later (Defer): the props, then a line per value");
  const [first, ...more] = (await res.text()).trim().split("\n").map((l) => JSON.parse(l));
  assert.deepEqual(more, [{ p: 0, ok: false, v: { message: "Could not load the posts" } }], "error() in a deferred value: its message, as a rejection");
  assert.deepEqual(first, {
    params: { id: "2" },
    data: { id: 2, name: "Linus", bio: "<kernel> & git", posts_label: "投稿 2 件", posts: { __wf_p: 0 } },
    layoutData: [{ site: "Wingfold Rust demo", visitor: null }],
    title: "Linus",
    meta: { description: "<kernel> & git", "og:title": "Linus" },
    links: [{ href: "/favicon.svg", rel: "icon", type: "image/svg+xml" }],
    jsonld: [{ "@context": "https://schema.org", "@type": "Person", identifier: 2, name: "Linus" }],
    locale: "ja",
  });
  assert.match(html, /<script type="application\/ld\+json" data-wf>\{"@context":"https:\/\/schema.org","@type":"Person","identifier":2,"name":"Linus"\}<\/script>/, "jsonld()");
});

test("error() and failures in load: the error page inside the layout, with the status; no route: the 404 page", async () => {
  const missing = await get("/users/9");
  assert.equal(missing.status, 404);
  const m = plain(await missing.text());
  assert.match(m, /<header class="site wf-[0-9a-f]{6}">/, "inside the layout");
  assert.match(m, /<h1 class="error">404<\/h1><p class="message">No such user<\/p>/);
  const bad = await get("/users/abc");
  assert.equal(bad.status, 404, "ctx.param() that does not parse");
  assert.match(plain(await bad.text()), /<p class="message">Not Found<\/p>/);
  const boom = await get("/boom");
  assert.equal(boom.status, 500);
  const b = await boom.text();
  assert.match(plain(b), /<p class="message">Internal Error<\/p>/);
  assert.ok(!b.includes("invalid digit"), "the error itself stays on the server");
  const none = await get("/nope");
  assert.equal(none.status, 404);
  assert.match(plain(await none.text()), /<h1 class="error">404<\/h1>/);
  const data = await json("/users/9");
  assert.equal(data.status, 404);
  assert.deepEqual(await data.json(), { params: { id: "9" }, error: { status: 404, message: "No such user" }, layoutData: [{ site: "Wingfold Rust demo", visitor: null }], title: "Wingfold Rust demo", links: [{ href: "/favicon.svg", rel: "icon", type: "image/svg+xml" }], locale: "ja" });
});

test("redirect() in load; data requests get it as JSON", async () => {
  const r = await get("/go?to=/users/2", { redirect: "manual" });
  assert.equal(r.status, 307);
  assert.equal(r.headers.get("location"), "/users/2");
  assert.deepEqual(await (await json("/go?to=/users/1")).json(), { redirect: "/users/1" });
  assert.equal((await get("/go?to=//evil.example", { redirect: "manual" })).status, 400);
});

test("endpoints: Query, Json, cookies set by one request and read by the next page; 400, 405", async () => {
  assert.deepEqual(await (await get("/api/hello")).json(), { hello: "world" });
  assert.deepEqual(await (await get("/api/hello?name=Wingfold")).json(), { hello: "Wingfold" });
  const post = await get("/api/hello", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Grace" }) });
  assert.equal(post.status, 200);
  assert.deepEqual(await post.json(), { hello: "Grace" });
  const cookie = post.headers.get("set-cookie");
  assert.equal(cookie, "name=Grace; Path=/; HttpOnly; SameSite=Lax", "HttpOnly, SameSite=Lax; not Secure on localhost");
  const page = plain(await (await get("/", { headers: { cookie: "name=Grace" } })).text());
  assert.match(page, /<span class="who wf-[0-9a-f]{6}">Grace<\/span>/, "the layout read the cookie");
  const long = await get("/api/hello", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "x".repeat(51) }) });
  assert.equal(long.status, 400);
  assert.deepEqual(await long.json(), { message: "A name is at most 50 characters" });
  const broken = await get("/api/hello", { method: "POST", headers: { "content-type": "application/json" }, body: "{" });
  assert.equal(broken.status, 400);
  assert.deepEqual(await broken.json(), { error: "invalid", where: "body", issues: [{ path: "", message: "Not valid JSON" }] });
  const wrong = await get("/api/hello", { method: "POST", headers: { "content-type": "application/json" }, body: '{"name": 5}' });
  assert.equal(wrong.status, 400);
  assert.deepEqual((await wrong.json()).issues.map((i) => i.path), ["name"], "where the body does not fit (as the TypeScript server answers)");
  assert.equal((await get("/api/hello", { method: "DELETE" })).status, 405);
  const toPage = await get("/", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" });
  assert.equal(toPage.status, 405);
  assert.equal(toPage.headers.get("allow"), "GET, HEAD");
});

test("cross-site form posts are refused before any code of the app runs", async () => {
  const form = { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded", origin: "https://evil.example" }, body: "name=x" };
  const r = await get("/api/hello", form);
  assert.equal(r.status, 403);
  assert.equal(r.headers.get("set-cookie"), null);
  const same = await get("/api/hello", { ...form, headers: { ...form.headers, origin: base } });
  assert.notEqual(same.status, 403, "from the site itself: on to the endpoint");
});

test("files: client files hashed and immutable, brotli when accepted; app/static at its own path", async () => {
  const runtime = manifest["/_wf/runtime/index.js"];
  assert.match(runtime, /^\/_wf\/runtime\/index\.[0-9a-f]{10}\.js$/);
  const r = await get(runtime, { headers: { "accept-encoding": "br" } });
  assert.equal(r.status, 200);
  assert.equal(r.headers.get("cache-control"), "public, max-age=31536000, immutable");
  assert.match(r.headers.get("content-type"), /javascript/);
  const raw = await fetch(base + runtime, { headers: { "accept-encoding": "identity" } });
  assert.equal(raw.headers.get("content-encoding"), null);
  const { request } = await import("node:http");
  const br = await new Promise((ok) => request(base + runtime, { headers: { "accept-encoding": "br" } }, (res) => {
    const chunks = [];
    res.on("data", (c) => chunks.push(c));
    res.on("end", () => ok({ enc: res.headers["content-encoding"], body: Buffer.concat(chunks) }));
  }).end());
  assert.equal(br.enc, "br");
  assert.equal(brotliDecompressSync(br.body).toString(), await raw.text());
  assert.equal(await (await get("/robots.txt")).text(), readFileSync(join(root, "examples/kit-app-rs/app/static/robots.txt"), "utf8"));
  assert.equal((await get("/_wf/nope.js")).status, 404);
  assert.equal((await get("/../Cargo.toml")).status, 404);
});

test("$types.ts from the Rust structs", () => {
  const t = readFileSync(join(root, "examples/kit-app-rs/app/routes/users/[id]/$types.ts"), "utf8");
  assert.match(t, /export interface Data \{\n  id: number;\n  name: string;\n  bio: string;\n  posts_label: string;\n  posts: Promise<string\[\]>;\n\}/, "Defer<T> as Promise<T>");
  const top = readFileSync(join(root, "examples/kit-app-rs/app/routes/$types.ts"), "utf8");
  assert.match(top, /export interface LayoutData \{\n  site: string;\n  visitor: string \| null;\n\}/, "+layout.rs's Data as LayoutData");
  assert.match(top, /export interface Person \{/);
});

async function hydrate(path, modules) {
  const html = await (await get(path)).text();
  const dom = new JSDOM(html, { url: base + path });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, history: w.history, scrollTo() {} });
  // The router reads forms with these (as a browser's own).
  Object.assign(globalThis, { FormData: w.FormData, HTMLFormElement: w.HTMLFormElement });
  w.HTMLFormElement.prototype.submit = () => assert.fail("posted natively instead of in place");
  globalThis.addEventListener = w.addEventListener.bind(w);
  const app = () => document.getElementById("wf-app");
  const before = [...app().querySelectorAll("*")].filter((e) => e.id !== "wf-data");
  const { start } = await import("/_wf/runtime/index.js");
  const routes = await import("/_wf/routes.js");
  const comps = await Promise.all(modules.map((m) => import(m).then((x) => x.default)));
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    start(routes, comps);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, [], "hydrated without a mismatch");
  // What a client-only component (`<script ssr="client">`) drew is new; the rest is the server's.
  const after = [...app().querySelectorAll("*")].filter((e) => !e.closest(".wide"));
  assert.ok(after.length === before.length && after.every((e, i) => e === before[i]), "the Rust server's elements, kept in place");
  return { w, app };
}

test("client: the Rust server's page hydrates, stays interactive, and moves between pages with data requests", async () => {
  const { w, app } = await hydrate("/", ["/_wf/app/routes/+layout.js", "/_wf/app/routes/+page.js"]);
  const click = (el) => el.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  const counter = () => app().querySelector("button.counter");
  click(counter());
  assert.equal(counter().textContent, "Clicks: 2");
  const visits = () => app().querySelector("button.visits");
  click(visits());
  assert.equal(visits().textContent, "Layout state: 1");
  const header = app().querySelector("header.site");
  click(app().querySelector('nav a[href="/users/1"]'));
  for (let i = 0; i < 200 && !app().querySelector("h1.user"); i++) await new Promise((r) => setTimeout(r, 10));
  assert.equal(app().querySelector("h1.user")?.textContent, "Ada", "navigated with the page's data from the Rust server");
  assert.equal(document.title, "Ada");
  assert.equal(document.head.querySelector('meta[name="description"]')?.getAttribute("content"), "Wrote programs for the Analytical Engine");
  assert.equal(app().querySelector("header.site"), header, "the layout stayed");
  assert.equal(visits().textContent, "Layout state: 1", "and kept its state");
});

test("client: an error page from the Rust server hydrates too", async () => {
  const { app } = await hydrate("/users/9", ["/_wf/app/routes/+layout.js", "/_wf/app/routes/+error.js"]);
  assert.equal(app().querySelector("h1.error").textContent, "404");
});

test("form actions: a message per field and the values (400), success, fail(), redirect, unknown action", async () => {
  const post = (path, body, headers = {}) => get(path, { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded", ...headers }, body, redirect: "manual" });
  const bad = await post("/signup", "name=A&age=x&plan=gold");
  assert.equal(bad.status, 400);
  const page = plain(await bad.text());
  assert.match(page, /<span class="err" data-for="age">Not a number<\/span>/);
  assert.match(page, /<span class="err" data-for="email">Required<\/span>/, "every field at once, not only the first");
  assert.match(page, /<span class="err" data-for="plan">Must be one of free, pro<\/span>/);
  assert.match(page, /<input name="name" value="A">/, "what was sent, to fill the form again");
  const rules = await (await post("/signup", "name=A&email=x&age=5&plan=free", { "x-wf-data": "1" })).json();
  assert.equal(rules.failed, true);
  assert.deepEqual(rules.form.errors, { name: "Enter 2–20 characters", email: "Not an email address", age: "Must be 13–120", agree: "Please accept the terms" }, "Issues: rules of the action's own");
  const ok = await post("/signup", "name=Grace&email=g%40x.example&age=30&plan=pro&agree=on");
  assert.equal(ok.status, 200);
  assert.match(plain(await ok.text()), /<p class="welcome">Welcome, Grace \(30, pro\)<\/p>/);
  assert.match(ok.headers.get("set-cookie"), /^name=Grace; Path=\/; Max-Age=3600; HttpOnly; SameSite=Lax$/);
  assert.equal((await post("/signup?/full", "")).status, 409, "fail(409, …)");
  const home = await post("/signup?/home", "");
  assert.equal(home.status, 303);
  assert.equal(home.headers.get("location"), "/");
  assert.deepEqual(await (await post("/signup?/home", "", { "x-wf-data": "1" })).json(), { redirect: "/" });
  assert.equal((await post("/signup?/nope", "")).status, 404);
  assert.equal((await get("/signup", { method: "PUT" })).headers.get("allow"), "GET, HEAD, POST");
});

test("app/hooks.rs and +middleware.rs: ctx locals, order, error(), headers on the way out; not static files", async () => {
  assert.deepEqual(await (await get("/api/whoami")).json(), { visitor: "Guest", trail: ["hooks", "api"] });
  assert.equal((await (await get("/api/whoami", { headers: { cookie: "name=Ada" } })).json()).visitor, "Ada");
  const user = await get("/users/1");
  assert.equal(user.headers.get("x-handled-by"), "hooks.rs");
  assert.equal(user.headers.get("x-area"), "users", "routes/users/+middleware.rs");
  assert.equal(user.headers.get("x-content-type-options"), "nosniff", "security_headers() in the hook");
  assert.equal((await json("/users/1")).headers.get("x-area"), "users", "data requests too");
  assert.equal((await get("/")).headers.get("x-area"), null, "not outside its folder");
  assert.equal((await get("/api/whoami")).headers.get("access-control-allow-origin"), "*");
  const gone = await get("/users/999");
  assert.equal(gone.status, 404);
  assert.match(plain(await gone.text()), /No such user/, "error() in the middleware: the error page");
  const admin = await get("/admin/x");
  assert.equal(admin.status, 403);
  assert.match(plain(await admin.text()), /<p class="message">Admins only<\/p>/, "error() in the hook, for a path no route has");
  assert.equal((await get("/robots.txt")).headers.get("x-handled-by"), null, "static files skip the hooks");
});

test("app/wf.json \"env\": checked when the server starts (a wrong value stops it, with the reason)", () => {
  const r = spawnSync(join(root, "target/debug/kit-app-rs"), { env: { ...process.env, PORT: "3299", NAME_LIMIT: "500" }, encoding: "utf8", timeout: 10000 });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /NAME_LIMIT: the value must be at most 200/);
});

test("client: a form posts in place (errors, then success), and a client-only component is drawn while the page hydrates", async () => {
  const { w, app } = await hydrate("/", ["/_wf/app/routes/+layout.js", "/_wf/app/routes/+page.js"]);
  assert.equal(app().querySelector("p.wide")?.textContent, "Width " + (w.innerWidth + 1), "<script ssr=\"client\">: drawn in the browser");
  const { w: w2, app: app2 } = await hydrate("/signup", ["/_wf/app/routes/+layout.js", "/_wf/app/routes/signup/+page.js"]);
  const form = app2().querySelector("form");
  form.querySelector('[name="name"]').value = "Grace";
  form.querySelector('[name="age"]').value = "x";
  form.querySelector("button.send").click();
  const until = async (pred, what) => {
    for (let i = 0; i < 300 && !pred(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(pred(), what);
  };
  await until(() => app2().querySelector('[data-for="age"]')?.textContent === "Not a number", "the action's messages, in place");
  assert.equal(app2().querySelector('[name="name"]').value, "Grace", "the values kept");
  const f = app2().querySelector("form");
  f.querySelector('[name="email"]').value = "g@x.example";
  f.querySelector('[name="age"]').value = "30";
  f.querySelector('[name="agree"]').checked = true;
  f.querySelector("button.send").click();
  await until(() => !!app2().querySelector("p.welcome"), "success: the action's value on the page");
  assert.match(app2().querySelector("p.welcome").textContent, /Welcome, Grace \(30, free\)/);
});

test("wingfold create --rust: a Cargo project that builds and serves its pages and API", () => {
  const dir = join(mkdtempSync(join(tmpdir(), "wf-create-rs-")), "my-app");
  const made = spawnSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["create", dir, "--rust", "--wingfold-path", root], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  for (const f of ["Cargo.toml", "build.rs", "src/main.rs", "Dockerfile", "app/routes/+page.rs", "app/routes/api/hello/+server.rs", "AGENTS.md"]) assert.ok(existsSync(join(dir, f)), f);
  const target = join(root, "target/create-check");
  const built = spawnSync("cargo", ["build", "-q"], { cwd: dir, env: { ...process.env, CARGO_TARGET_DIR: target }, encoding: "utf8", timeout: 900000 });
  assert.equal(built.status, 0, built.stderr);
  assert.match(readFileSync(join(dir, "app/routes/$types.ts"), "utf8"), /export interface Data \{\n  items: string\[\];\n\}/);
  assert.match(readFileSync(join(dir, "app/$api.ts"), "utf8"), /"\/api\/hello": \{/);
  const shuttle = join(dirname(dir), "on-shuttle");
  assert.equal(spawnSync(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["create", shuttle, "--shuttle", "--wingfold-path", root]).status, 0);
  assert.match(readFileSync(join(shuttle, "src/main.rs"), "utf8"), /#\[shuttle_runtime::main\]/);
  assert.match(readFileSync(join(shuttle, "Cargo.toml"), "utf8"), /shuttle-axum = "0\.57"/);
  assert.ok(!existsSync(join(shuttle, "Dockerfile")));
});

test("sessions: a sealed cookie; the TypeScript server's format both ways (seal / unseal of @wingfold/kit)", async () => {
  const { seal, unseal } = await import(pathToFileURL(join(root, "packages/kit/src/session.ts")).href);
  const secret = "dev-only-secret-change-me-0123456789abcdef";
  const login = await get("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Ada", password: "pw" }) });
  assert.equal(login.status, 200, "verify_password of a hash made by @wingfold/kit's hashPassword");
  const c = login.headers.get("set-cookie");
  assert.match(c, /^wf_session=[\w-]+; Path=\/; Max-Age=604800; HttpOnly; SameSite=Lax$/);
  const token = c.split(";")[0].split("=")[1];
  assert.deepEqual(await unseal(token, [secret]), { id: 1, name: "Ada" }, "what Rust sealed, TypeScript opens");
  assert.deepEqual(await (await get("/api/me", { headers: { cookie: `wf_session=${token}` } })).json(), { id: 1, name: "Ada" });
  const fromTs = await seal({ id: 7, name: "from ts" }, secret, 60);
  assert.deepEqual(await (await get("/api/me", { headers: { cookie: `wf_session=${fromTs}` } })).json(), { id: 7, name: "from ts" }, "and the other way");
  assert.equal((await get("/api/me", { headers: { cookie: `wf_session=${token.slice(0, -2)}xx` } })).status, 401, "a changed cookie is refused");
  assert.equal((await get("/api/me", { headers: { cookie: `wf_session=${await seal({ id: 1 }, "x".repeat(32), 60)}` } })).status, 401, "another secret");
});

test("streaming: the page first ({#await} pending), the value as a script when it comes; an error as the rejection", async () => {
  const res = await get("/users/1");
  const html = await res.text();
  const page = plain(html);
  assert.match(page, /<p class="loading">Loading posts…<\/p>/, "the pending part, rendered by the server");
  assert.match(html, /"posts":\{"__wf_p":0\}/);
  assert.ok(html.endsWith('<script>__wf.s(0, true, ["Ada\'s first post","The second"])</script></body></html>'), "the value after the page, then the end");
  const html2 = await (await get("/users/2")).text();
  assert.ok(html2.endsWith('<script>__wf.s(0, false, {"message":"Could not load the posts"})</script></body></html>'));
});

test("page cache: served from memory (hit), stale while rendered again; a visitor with cookies gets their own", async () => {
  const n = async (init) => {
    const r = await get("/stats", init);
    return { n: Number(plain(await r.text()).match(/Render (\d+)/)[1]), cache: r.headers.get("x-wf-cache") };
  };
  const a = await n();
  const b = await n();
  assert.deepEqual(b, { n: a.n, cache: "hit" });
  const own = await n({ headers: { cookie: "x=1" } });
  assert.ok(own.n > a.n && own.cache === null, "the hooks read cookies: a visitor with some is not given the kept page");
  await new Promise((r) => setTimeout(r, 1100));
  const stale = await n();
  assert.deepEqual(stale, { n: a.n, cache: "stale" }, "after max_age: the old page, at once");
  await new Promise((r) => setTimeout(r, 100));
  const fresh = await n();
  assert.ok(fresh.n > own.n && fresh.cache === "hit", "rendered again in the background");
});

test("prerendered pages: rendered once at start (HTML and data, also as /about/__data.json); --prerender writes them", async () => {
  const at = async (path, init) => (await (await get(path, init)).text()).match(/"at":(\d+)/)[1];
  const one = await at("/about");
  assert.equal(await at("/about"), one, "the same page every time");
  const data = await at("/about/__data.json");
  assert.equal(await at("/about/__data.json"), data, "its data (rendered once too), as a static host serves it");
  assert.equal(await at("/about", { headers: { "x-wf-data": "1" } }), data);
  const dir = mkdtempSync(join(tmpdir(), "wf-prerender-"));
  const r = spawnSync(join(root, "target/debug/kit-app-rs"), ["--prerender", dir], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /^\/about\t\d+$/m);
  assert.match(readFileSync(join(dir, "about.html"), "utf8"), /<title>About this site<\/title>/);
  assert.equal(JSON.parse(readFileSync(join(dir, "about/__data.json"), "utf8")).title, "About this site");
  assert.ok(existsSync(join(dir, manifest["/_wf/runtime/index.js"].slice(1))), "with the client files");
});

test("i18n: the locale from the path, t() / href() / n() in the components, ctx.t() on the server", async () => {
  const en = await (await get("/en")).text();
  assert.match(en, /^<!doctype html><html lang="en">/);
  const p = plain(en);
  assert.match(p, /<a href="\/en" class="wf-[0-9a-f]{6}">Home<\/a>/, "href() keeps the locale");
  assert.match(p, /<p class="count">2 people · 1,234.5<\/p>/, "a plural form, and a number for the locale");
  assert.match(plain(await (await get("/en/users/1")).text()), /<p class="posts-label">2 posts<\/p>/, "ctx.t() in load");
  assert.match(plain(await (await get("/")).text()), /<p class="count">2 人 · 1,234.5<\/p>/);
  assert.equal((await json("/en/users/1")).headers.get("content-type"), "application/x-ndjson");
});

test("WebSocket (+socket.rs): open / message / close, topics, a message of the wrong shape, another site refused", async () => {
  const url = base.replace("http", "ws") + "/chat/lobby";
  const got = [];
  const a = new WebSocket(url + "?name=ada");
  await new Promise((r, f) => ((a.onopen = r), (a.onerror = f)));
  a.onmessage = (e) => got.push(JSON.parse(e.data));
  const b = new WebSocket(url + "?name=bob");
  const toB = [];
  b.onmessage = (e) => toB.push(JSON.parse(e.data));
  await new Promise((r) => (b.onopen = r));
  b.send(JSON.stringify({ text: "hi" }));
  b.send(JSON.stringify({ nope: 1 }));
  await new Promise((r) => setTimeout(r, 150));
  b.close();
  await new Promise((r) => setTimeout(r, 150));
  a.close();
  assert.deepEqual(got, [
    { kind: "joined", name: "ada" },
    { kind: "joined", name: "bob" },
    { kind: "said", name: "bob", text: "hi" },
    { kind: "left", name: "bob" },
  ]);
  assert.deepEqual(toB.at(-1), { error: "invalid", issues: [{ path: "text", message: "Required" }] });
  const evil = new WebSocket(url, { headers: { origin: "https://evil.example" } });
  await new Promise((r) => ((evil.onerror = r), (evil.onopen = () => assert.fail("opened from another site"))));
  const t = readFileSync(join(root, "examples/kit-app-rs/app/$api.ts"), "utf8");
  assert.match(t, /"\/chat\/:room": \{ "~spec": \{ input: StandardSchemaV1<T\d+_Said>; output: StandardSchemaV1<T\d+_Event>; query: StandardSchemaV1<T\d+_Who> \} \};/, "the typed client's socket()");
});

test("OpenAPI from +server.rs (types and /// comments), Swagger UI; uploads (multipart)", async () => {
  const doc = await (await get("/openapi.json")).json();
  assert.equal(doc.openapi, "3.1.0");
  assert.equal(doc.info.title, "Wingfold Rust demo API");
  const hello = doc.paths["/api/hello"];
  assert.equal(hello.get.summary, 'GET /api/hello?name=Wingfold → { "hello": "Wingfold" }');
  assert.deepEqual(hello.get.parameters, [{ name: "name", in: "query", schema: { type: "string" } }], "#[serde(default)]: not required");
  assert.deepEqual(hello.post.requestBody.content["application/json"].schema, { $ref: "#/components/schemas/Who" });
  assert.deepEqual(doc.components.schemas.User, { type: "object", properties: { id: { type: "integer" }, name: { type: "string" } }, required: ["id", "name"] }, "a struct of src/ (crate::auth::User)");
  assert.ok(hello.get.responses["400"], "inputs: the 400 of invalid input");
  assert.ok(doc.paths["/api/login"].delete.responses["204"]);
  assert.match(await (await get("/api-docs")).text(), /SwaggerUIBundle\(\{ url: "\/openapi.json"/);
  const multipart = (parts) => ({
    method: "POST",
    headers: { "content-type": "multipart/form-data; boundary=XwfX" },
    body: Buffer.concat([...parts.map((p) => Buffer.from(`--XwfX\r\n${p}\r\n`)), Buffer.from("--XwfX--\r\n")]),
  });
  const up = await get("/api/upload", multipart([
    'Content-Disposition: form-data; name="file"; filename="h.txt"\r\nContent-Type: text/plain\r\n\r\nhello',
    'Content-Disposition: form-data; name="note"\r\n\r\nZoë',
  ]));
  assert.deepEqual(await up.json(), { name: "h.txt", size: 5, content_type: "text/plain", note: "Zoë" });
  assert.equal((await get("/api/upload", multipart([]))).status, 400, "no file");
});

test("the app's own Rust tests (wingfold_server::test, no server)", () => {
  const r = spawnSync("cargo", ["test", "-q", "-p", "kit-app-rs"], { cwd: root, encoding: "utf8", timeout: 900000 });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stdout, /4 passed/);
});

test("the server's timeline: only under wingfold kit dev (a Server-Timing header, /__wf_dev/timeline); none in a normal build", async () => {
  const plainRes = await get("/users/1");
  await plainRes.text();
  assert.equal(plainRes.headers.get("server-timing"), null, "a normal build records nothing");
  assert.equal((await get("/__wf_dev/timeline")).status, 404);
  // The same app under the dev server (the build knows it: WF_DEV_RELOAD).
  const port = 3253;
  const dev = spawn(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "dev", join(root, "examples/kit-app-rs/app"), "--port", String(port)], { stdio: ["ignore", "ignore", "pipe"], detached: true });
  let log = "";
  dev.stderr.on("data", (d) => (log += d));
  try {
    const at = `http://127.0.0.1:${port}`;
    const t0 = Date.now();
    for (;;) {
      try {
        if ((await fetch(at + "/")).ok) break;
      } catch {}
      if (Date.now() - t0 > 600000) throw new Error("the dev server did not answer:\n" + log);
      await new Promise((r) => setTimeout(r, 500));
    }
    const r = await fetch(at + "/users/2");
    await r.text();
    assert.match(r.headers.get("server-timing"), /^load-layout-1;dur=[\d.]+, load-page;dur=[\d.]+, render;dur=[\d.]+, middleware-users;dur=[\d.]+, hooks;dur=[\d.]+, total;dur=[\d.]+$/);
    await (await fetch(at + "/api/hello?name=x")).text();
    const { records } = await (await fetch(at + "/__wf_dev/timeline?since=0")).json();
    const page = records.findLast((x) => x.path === "/users/2");
    assert.equal(page.kind, "page");
    assert.deepEqual(page.spans.map((s) => s.label), ["load (app/routes/+layout.rs)", "load (app/routes/users/[id]/+page.rs)", "render (HTML)", "app/routes/users/+middleware.rs", "app/hooks.rs", "streamed value 1"], "each step by its file, and the value sent later");
    assert.ok(page.done >= 50 && page.done > page.ms, "until the streamed value");
    const api = records.findLast((x) => x.path === "/api/hello?name=x");
    assert.equal(api.kind, "api");
    assert.ok(api.spans.some((s) => s.label === "GET handler"));
  } finally {
    process.kill(-dev.pid);
  }
});

test("commands (app/commands/*.rs): the list, arguments, exit codes, signals, wingfold kit run", { timeout: 300_000 }, async () => {
  const run = (...a) => spawnSync(join(root, "target/debug/kit-app-rs"), ["run", ...a], { encoding: "utf8", timeout: 20_000 });
  const list = run();
  assert.equal(list.status, 0, list.stderr);
  assert.match(list.stdout, /^Commands:\n  fail\n  users:count  Counts the users  \(0 3 \* \* 1-5 UTC\)\n  wait\n$/);
  const ok = run("users:count", "--prefix", "A", "--dry-run", "--tag=x", "--tag", "y");
  assert.equal(ok.status, 0, ok.stderr);
  assert.deepEqual(JSON.parse(ok.stdout), { prefix: "A", max: 100, dryRun: true, tag: ["x", "y"], scheduled: false });
  for (const [a, message] of [
    [["users:count", "--max", "many"], /--max: invalid type/],
    [["users:count", "--max", "0"], /--max: at least 1/],
    [["users:count", "--other"], /unknown argument: --other/],
    [["nothing"], /there is no command nothing[\s\S]*Commands:/],
  ]) {
    const r = run(...a);
    assert.equal(r.status, 2, r.stderr);
    assert.match(r.stderr, message);
  }
  const help = run("users:count", "--help").stdout;
  assert.match(help, /--prefix <text>\s+Only names that start with this/);
  assert.match(help, /--dry-run\n/);
  const failed = run("fail");
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /it broke/);
  for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) {
    const child = spawn(join(root, "target/debug/kit-app-rs"), ["run", "wait"], { stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    let err = "";
    child.stderr.on("data", (d) => (err += d));
    const ended = new Promise((ok) => child.on("close", (c) => ok(c)));
    await new Promise((ok) => child.stdout.on("data", (d) => ((out += d), out.includes("waiting") && ok())));
    child.kill(signal);
    assert.equal(await ended, code, signal);
    assert.match(out, /cleaned up/);
    assert.equal(err, "");
  }
  // cron: says what it runs, and stops when told.
  const cron = spawn(join(root, "target/debug/kit-app-rs"), ["cron"], { stdio: ["ignore", "pipe", "inherit"] });
  let out = "";
  const ended = new Promise((ok) => cron.on("exit", (c) => ok(c)));
  await new Promise((ok) => cron.stdout.on("data", (d) => ((out += d), out.includes("Run only one") && ok())));
  assert.match(out, /users:count  0 3 \* \* 1-5\n1 scheduled command \(UTC\)/);
  cron.kill("SIGTERM");
  assert.equal(await ended, 0);
  const kit = spawnSync(join(root, "target/debug/wingfold"), ["kit", "run", join(root, "examples/kit-app-rs/app"), "users:count", "--max", "5"], { encoding: "utf8" });
  assert.equal(kit.status, 0, kit.stderr);
  assert.match(kit.stdout, /"max":5/);
});
