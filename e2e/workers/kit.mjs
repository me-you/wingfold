// wingfold kit's Workers entry in workerd: pages, params and endpoints through the
// generated matcher; client files from Workers Static Assets.
import { execFileSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";
import { unstable_startWorker } from "wrangler";

const here = import.meta.dirname;
const root = resolve(here, "../..");
rmSync(join(here, "kit-dist"), { recursive: true, force: true });
execFileSync(join(root, "target/debug/wingfold"), ["kit", "build", join(root, "examples/kit-app"), "--out", join(here, "kit-dist")], { stdio: "pipe" });

// Client files are content-hashed: source URL → built URL.
const manifest = JSON.parse(readFileSync(join(here, "kit-dist/manifest.json"), "utf8"));
const h = (u) => manifest[u];
const worker = await unstable_startWorker({ config: join(here, "kit-worker.toml"), dev: { server: { port: 0 }, inspector: false } });
try {
  // As a browser: a request that is not GET carries the page's own Origin (Kit refuses cross-site form posts).
  const get = (p, init = {}) => {
    const m = (init.method ?? "GET").toUpperCase();
    const headers = m === "GET" || m === "HEAD" ? init.headers : { origin: "http://example.com", ...init.headers };
    return worker.fetch("http://example.com" + p, { ...init, headers });
  };
  const home = await (await get("/")).text();
  assert.match(home, /<h1>Users &lt;list&gt;<\/h1>/);
  assert.match((await (await get("/users/9")).text()).replace(/<!--[^>]*-->/g, ""), /User 9/);
  assert.deepEqual(await (await get("/api/hello?name=cf")).json(), { hello: "cf" });
  assert.deepEqual(await (await get("/api/hello", { method: "POST", body: '{"n":4}' })).json(), { doubled: 8 });
  const oa = await (await get("/openapi.json")).json();
  assert.equal(oa.paths["/api/todos/{id}"].get.parameters[0].schema.type, "integer", "OpenAPI document on Workers");
  assert.equal(oa.paths["/api/todos"].get.parameters.find((p) => p.name === "limit").schema.default, 1, "app/$env.server.ts on Workers: TODO_LIMIT from the Worker's vars, at module load");
  // i18n: the locale's prefix.
  assert.match(await (await get("/en/i18n")).text(), /<html lang="en">[\s\S]*<h1>Hello, Ada<\/h1>/, "i18n on Workers");
  // Sessions (Web Crypto in workerd too).
  assert.equal((await get("/api/me")).status, 401);
  const login = await get("/account?/login", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: "name=ada&password=lovelace" });
  const sid = login.headers.getSetCookie().find((c) => c.startsWith("wf_session=")).split(";")[0];
  assert.deepEqual(await (await get("/api/me", { headers: { cookie: sid } })).json(), { id: 1, name: "ada" }, "session on Workers");
  // WebSocket (+socket.ts). On Workers a connection is written only from its own request:
  // what it sends comes back to it (publish to the others needs Durable Objects).
  const url = new URL("/chat/cf", await worker.url);
  url.protocol = "ws:";
  const a = await new Promise((ok, fail) => {
    const s = new WebSocket(url + "?name=ada");
    const got = [];
    s.onmessage = (e) => got.push(JSON.parse(e.data));
    s.onopen = () => ok({ s, got });
    s.onerror = () => fail(new Error("WebSocket on Workers"));
  });
  a.s.send(JSON.stringify({ text: "hi" }));
  a.s.send(JSON.stringify({ text: "" }));
  for (let i = 0; i < 200 && a.got.length < 3; i++) await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(a.got.map((m) => m.kind ?? m.error), ["joined", "said", "invalid"], "WebSocket on Workers: accepted, messages checked and answered");
  a.s.close();
  const missing = await get("/missing");
  assert.equal(missing.status, 404);
  assert.match((await missing.text()).replace(/<!--[^>]*-->/g, ""), /<h1 class="error">404<\/h1>/, "routes/+error.wf");
  const moved = await get("/users/0", { redirect: "manual" });
  assert.equal(moved.status, 303);
  assert.equal(moved.headers.get("location"), "/users/1");
  assert.equal((await get("/users/abc")).status, 404);
  assert.match((await (await get("/users/9")).text()), /<title>User 9 \| Wingfold demo<\/title>/);
  const gb = await get("/guestbook");
  assert.equal(gb.headers.get("cache-control"), "no-store");
  assert.match(await gb.text(), /<meta property="og:title" content="Guestbook" data-wf>/);
  const posted = await get("/guestbook", { method: "POST", body: new URLSearchParams({ name: "cf", message: "hi" }) });
  assert.equal(posted.status, 200);
  assert.match(posted.headers.get("set-cookie"), /^name=cf; Path=\/; Max-Age=2592000; HttpOnly; Secure; SameSite=Lax$/, "Secure away from localhost");
  assert.match((await posted.text()).replace(/<!--[^>]*-->/g, ""), /<li><b>cf<\/b>: hi<\/li>/);
  const cleared = await get("/guestbook?/clear", { method: "POST", body: "", redirect: "manual" });
  assert.equal(cleared.status, 303);
  assert.match(cleared.headers.get("set-cookie"), /^name=; /);
  const scores = await (await get("/scores")).text();
  assert.ok(scores.includes(`<link rel="preload" href="${h("/_wf/app/routes/scores/page.wasm")}" as="fetch" type="application/wasm" crossorigin>`));
  const wasm = await get(h("/_wf/app/routes/scores/page.wasm"));
  assert.equal(wasm.status, 200);
  assert.equal(wasm.headers.get("content-type"), "application/wasm", "Static Assets serve it for streaming compilation");
  const feed = await (await get("/feed?delay=50")).text();
  assert.match(feed.replace(/<!--[^>]*-->/g, ""), /<p class="loading">Loading posts…<\/p>/, "streamed: the page with its pending blocks");
  assert.ok(feed.indexOf("__wf.s(1, false") < feed.indexOf("__wf.s(0, true") && feed.endsWith("</body></html>"), "then the values, in the order they settled");
  const js = await get(h("/_wf/runtime/index.js"));
  assert.equal(js.headers.get("cache-control"), "public, max-age=31536000, immutable", "_headers: the hashed files are immutable");
  assert.equal(js.status, 200);
  // Prerendered pages and app/static are Static Assets: served without the Worker.
  const about = await get("/about");
  assert.equal(about.status, 200);
  assert.equal(await about.text(), readFileSync(join(here, "kit-dist/client/about.html"), "utf8"), "about.html as it was built");
  assert.match((await (await get("/docs/routing")).text()).replace(/<!--[^>]*-->/g, ""), /<h1>Routing<\/h1>/);
  assert.deepEqual((await (await get("/docs/intro/__data.json")).json()).data, { slug: "intro", name: "Introduction" });
  const notBuilt = await get("/docs/zzz");
  assert.equal(notBuilt.status, 404, "not in entries(): rendered by the Worker");
  assert.match(await notBuilt.text(), /No page (?:&quot;|")zzz(?:&quot;|")/);
  const icon = await get("/favicon.svg");
  assert.equal(icon.status, 200);
  assert.match(icon.headers.get("content-type"), /^image\/svg\+xml/);
  assert.equal((await get("/favicon.svg.br")).status, 404, ".assetsignore: the .br / .gz copies are not uploaded");
  console.log("workerd: prerendered pages and app/static as expected");
  assert.deepEqual(await (await get("/api/whoami", { headers: { cookie: "name=cf" } })).json(), { visitor: "cf", trail: ["hooks", "api"] }, "hooks.ts and +middleware.ts: ctx.locals");
  assert.equal((await get("/users/9")).headers.get("x-area"), "users", "+middleware.ts on the folder's pages");
  assert.equal((await get("/users/999")).status, 404, "error() in +middleware.ts");
  assert.equal((await get("/api/hello", { method: "OPTIONS", headers: { origin: "https://other.test", "access-control-request-method": "POST" } })).status, 204, "cors() in +middleware.ts answers the preflight");
  // endpoint(): validation, derive(), rateLimit() (by user), and ctx.ip from cf-connecting-ip.
  const bad = await get("/api/todos?limit=0");
  assert.equal(bad.status, 400);
  assert.equal((await bad.json()).where, "query");
  const post = (body, name = "cf") => get("/api/todos", { method: "POST", headers: { "content-type": "application/json", cookie: `name=${name}` }, body });
  assert.equal((await post('{"title":""}')).status, 400);
  const made = await post('{"title":"From Workers"}');
  assert.equal(made.status, 200);
  assert.equal((await made.json()).owner, "cf");
  assert.equal((await get("/api/todos/abc")).status, 400);
  const signup = await get("/signup", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded", origin: "https://evil.test" }, body: "name=Ada" });
  assert.equal(signup.status, 403, "csrf()");
  assert.equal((await get("/")).headers.get("x-content-type-options"), "nosniff", "securityHeaders()");
  assert.equal((await get("/admin/x")).status, 403, "hooks.ts: error()");
  assert.equal((await get("/users/9")).headers.get("x-handled-by"), "hooks.ts");
  console.log("workerd: app/hooks.ts and +middleware.ts as expected");
  const homeCss = await (await get("/")).text();
  assert.match(homeCss, /<style data-wf-css>[^<]*\.counter\.wf-[0-9a-f]{6}\{font-weight:700\}/, "the page's CSS inline");
  const sheet = await get(h("/_wf/css/app.css"));
  assert.equal(sheet.status, 200);
  assert.match(sheet.headers.get("content-type"), /^text\/css/);
  assert.equal(sheet.headers.get("cache-control"), "public, max-age=31536000, immutable");
  assert.match(await sheet.text(), /--accent:#0b7285/);
  console.log("workerd: CSS (inline and shared files) as expected");
  const aboutHtml = await (await get("/about")).text();
  const imgUrl = aboutHtml.match(/<img src="([^"]+\.webp)"/)[1];
  const img = await get(imgUrl, { headers: { accept: "image/avif,image/webp" } });
  assert.equal(img.status, 200);
  assert.equal(img.headers.get("content-type"), "image/webp", "Workers: the WebP (no AVIF negotiation)");
  console.log("workerd: images (WebP in several widths) as expected");
  console.log("workerd: wingfold kit pages, parameters, API, static files, titles, redirects, error pages, <meta>, cookies, forms, WebAssembly components (.wasm preload and serving), streaming and long-term caching of hashed files all as expected");
} finally {
  await worker.dispose();
}
