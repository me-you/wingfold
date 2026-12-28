// @wingfold/kit/test: test a Wingfold app in the same process as the test runner
// (wingfold test, node --test, Vitest, Bun's test, …), against the real build:
//
//   const app = await testApp();                  // `wingfold kit build app` into .wf (once per process)
//   const res = await app.get("/api/hello");      // a Response, no server or port
//   const page = await app.render("app/lib/Counter.wf", { start: 2 }); // in a DOM (jsdom)
//   const ctx = app.ctx({ path: "/users/1", params: { id: "1" } });   // for calling load / actions
//
// Plain JS (Node does not strip types inside node_modules); types in index.d.ts.

import { AsyncLocalStorage } from "node:async_hooks";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import * as nodeModule from "node:module";
import { basename, dirname, extname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { threadId } from "node:worker_threads";

const builds = new Map();
/**
 * Where a component's fetch("/api/…") goes: the testApp that rendered it (kept through its promises
 * and timers, so apps and sessions can be mixed), or the latest one for code that none of them started.
 */
const running = new AsyncLocalStorage();
let latest = null;
/** Each build's client folder: "/_wf/…" in its browser modules resolves there. */
const clients = [];

/**
 * Set by `wingfold test`, whose test files share a process: `app` (the app's folder) is already built
 * in `out`, `file` is the number of the test file and `cleanups` what to do after it.
 */
const shared = () => globalThis.__wf_test;
/**
 * What makes a build's modules the test file's own (their state, such as a database connection, is not
 * the previous file's): a query, which the modules they import get too (installHooks).
 */
const own = () => (shared() ? `?f=${shared().file}` : "");
/** Imports a file of a build. */
const load = (...path) => import(pathToFileURL(join(...path)).href + own());

/**
 * A path without symbolic links (its last parts may not exist yet). Node gives a module the URL
 * of its real file, so with a link in the way (macOS's /tmp and /var are ones) the runtime would
 * be loaded a second time under the other name, and every click handled twice.
 */
function real(path) {
  if (existsSync(path)) return realpathSync(path);
  const parent = dirname(path);
  return parent === path ? path : join(real(parent), basename(path));
}

/**
 * The build folder when none is given: one per process (and worker thread), as test runners start
 * a process per test file and builds in one folder would delete each other's files. Removed when
 * the process ends; those of processes that were killed, by the next one. In it, a folder per app:
 * Node keeps a module by its URL, so a second app in the same place would be the first one.
 */
function ownFolder(cwd, appDir) {
  const dir = join(cwd, ".wf");
  for (const name of existsSync(dir) ? readdirSync(dir) : []) {
    const pid = Number(/^test-(\d+)-\d+$/.exec(name)?.[1]);
    if (!pid || pid === process.pid) continue;
    try {
      process.kill(pid, 0); // (asks if it runs)
    } catch (e) {
      if (e.code === "ESRCH") rmSync(join(dir, name), { recursive: true, force: true });
    }
  }
  const out = join(dir, `test-${process.pid}-${threadId}`);
  if (!ownFolder.made.has(out)) {
    ownFolder.made.add(out);
    process.on("exit", () => rmSync(out, { recursive: true, force: true }));
  }
  if (!ownFolder.apps.has(appDir)) ownFolder.apps.set(appDir, `app-${ownFolder.apps.size}`);
  return join(out, ownFolder.apps.get(appDir));
}
ownFolder.made = new Set();
ownFolder.apps = new Map();
/** The URLs of the builds. */
const roots = [];
/** Build folder → the app whose modules were loaded from it. */
const appOf = new Map();

/** The folders built for an earlier test file of this process (`wingfold test`). */
const built = new Set();

/** The `wingfold` binary: $WF_BINARY, the app's @wingfold/cli, or `wingfold` on the PATH. */
async function wfBinary(cwd) {
  if (process.env.WF_BINARY) return process.env.WF_BINARY;
  try {
    const cli = createRequire(join(cwd, "package.json")).resolve("@wingfold/cli");
    const { binaryPath } = await import(pathToFileURL(cli).href);
    return binaryPath();
  } catch {
    return "wingfold";
  }
}

function installHooks() {
  if (installHooks.done) return;
  installHooks.done = true;
  const resolveSpec = (specifier, parentURL) => {
    if (!specifier.startsWith("/_wf/")) return null;
    const client = clients.find((c) => parentURL?.startsWith(c.url)) ?? clients[clients.length - 1];
    return client ? new URL("." + specifier.slice(4), client.url).href : null;
  };
  if (globalThis.Bun) {
    globalThis.Bun.plugin({
      name: "wingfold-test",
      setup(b) {
        b.onResolve({ filter: /^\/_wf\// }, ({ path, importer }) => {
          const url = resolveSpec(path, importer && pathToFileURL(importer).href);
          return url ? { path: fileURLToPath(url) } : undefined;
        });
      },
    });
  } else if (typeof nodeModule.registerHooks === "function") {
    nodeModule.registerHooks({
      resolve(specifier, context, next) {
        const file = /\?f=\d+$/.exec(context.parentURL ?? "")?.[0];
        const url = resolveSpec(specifier, context.parentURL);
        if (url) return { url: url + (file ?? ""), shortCircuit: true };
        const found = next(specifier, context);
        return file && !found.url.includes("?") && roots.some((r) => found.url.startsWith(r)) ? { ...found, url: found.url + file } : found;
      },
    });
  } else if (typeof nodeModule.register === "function") {
    // Older Node: the async hooks run in their own thread, so they get the folders as they come.
    const { port1, port2 } = new MessageChannel();
    const code = `let clients = [];
export function initialize({ port }) { port.on("message", (c) => clients.push(c)); port.unref(); }
export async function resolve(s, ctx, next) {
  if (!s.startsWith("/_wf/")) return next(s, ctx);
  const c = clients.find((c) => ctx.parentURL?.startsWith(c.url)) ?? clients[clients.length - 1];
  return c ? { url: new URL("." + s.slice(4), c.url).href, shortCircuit: true } : next(s, ctx);
}`;
    nodeModule.register("data:text/javascript," + encodeURIComponent(code), { data: { port: port2 }, transferList: [port2] });
    installHooks.port = port1;
  } else {
    throw new Error("@wingfold/kit/test needs Node.js 20.6 or later");
  }
  // WebAssembly components fetch their .wasm next to their module: a file: URL here.
  const original = globalThis.fetch;
  globalThis.fetch = (input, init) => {
    const href = typeof input === "string" ? input : input instanceof URL ? input.href : input?.url;
    // A component's request to its own app ("/api/…", or http://localhost/… in jsdom): the app in this process.
    const app = running.getStore() ?? latest;
    if (app && (href?.startsWith("/") || href?.startsWith(BASE + "/"))) return app.fetch(input instanceof Request ? input : href, init);
    if (href?.startsWith("file:")) {
      const type = { ".wasm": "application/wasm", ".json": "application/json", ".js": "text/javascript" }[extname(new URL(href).pathname)] ?? "application/octet-stream";
      return Promise.resolve(new Response(readFileSync(new URL(href)), { headers: { "content-type": type } }));
    }
    return original(input, init);
  };
  installHooks.fetch = globalThis.fetch;
}

async function build(cwd, app, out) {
  const wf = await wfBinary(cwd);
  const r = spawnSync(wf, ["kit", "build", app, "--out", out, "--no-hash", "--no-minify", "--no-compress"], { cwd, encoding: "utf8" });
  if (r.error) throw new Error(`cannot run Wingfold (${wf}): ${r.error.message}. Install @wingfold/cli, or give its path in WF_BINARY`);
  if (r.status !== 0) throw new Error(`wingfold kit build ${app} failed\n${r.stderr}`);
}

/** A DOM for render(): the one already there (jsdom / happy-dom set up by the test), or jsdom. */
async function ensureDom(cwd) {
  if (globalThis.document) return;
  let JSDOM;
  try {
    ({ JSDOM } = await import(pathToFileURL(createRequire(join(cwd, "package.json")).resolve("jsdom")).href));
  } catch {
    throw new Error("render() needs a browser DOM: npm i -D jsdom (or set up globalThis.document with happy-dom or similar before the tests)");
  }
  const dom = new JSDOM("<!doctype html><html><head></head><body></body></html>", { url: "http://localhost/", pretendToBeVisual: true });
  const w = dom.window;
  const set = ["window", "document"];
  globalThis.window = w;
  globalThis.document = w.document;
  for (const k of ["Node", "Element", "HTMLElement", "SVGElement", "Text", "Comment", "DocumentFragment", "Event", "CustomEvent", "MouseEvent", "KeyboardEvent", "InputEvent", "FocusEvent", "SubmitEvent", "FormData", "getComputedStyle", "requestAnimationFrame", "cancelAnimationFrame", "location", "history", "localStorage", "sessionStorage"]) {
    if (k in globalThis || !(k in w)) continue;
    globalThis[k] = typeof w[k] === "function" && /^[a-z]/.test(k) ? w[k].bind(w) : w[k];
    set.push(k);
  }
  // The next test file gets a page of its own.
  shared()?.cleanups.push(() => {
    for (const k of set) delete globalThis[k];
    w.close();
  });
}

const BASE = "http://localhost";

/** Cookies kept between requests, like a browser for one site. */
class Jar {
  map = new Map();
  header() {
    return [...this.map].map(([k, v]) => `${k}=${v}`).join("; ");
  }
  take(res) {
    const lines = res.headers.getSetCookie?.() ?? [];
    for (const line of lines) {
      const [pair, ...attrs] = line.split(";");
      const i = pair.indexOf("=");
      const name = pair.slice(0, i).trim();
      const value = pair.slice(i + 1).trim();
      const gone = attrs.some((a) => {
        const [k, v] = a.trim().split("=");
        return (k.toLowerCase() === "max-age" && Number(v) <= 0) || (k.toLowerCase() === "expires" && Date.parse(v) < Date.now());
      });
      if (gone || value === "") this.map.delete(name);
      else this.map.set(name, value);
    }
  }
}

function toRequest(input, init = {}, jar) {
  if (input instanceof Request && !Object.keys(init).length && !jar) return input;
  const url = typeof input === "string" && input.startsWith("/") ? BASE + input : input;
  const req = new Request(url, init);
  const headers = new Headers(req.headers);
  if (!headers.has("host")) headers.set("host", new URL(req.url).host);
  // Like a browser: a form or fetch from the page carries its origin (the CSRF check looks).
  if (!["GET", "HEAD"].includes(req.method) && !headers.has("origin")) headers.set("origin", new URL(req.url).origin);
  if (jar?.map.size && !headers.has("cookie")) headers.set("cookie", jar.header());
  return new Request(req, { headers });
}

/** A body: FormData / URLSearchParams / string / Blob as they are, anything else as JSON. */
function body(data, headers) {
  if (data === undefined || data instanceof FormData || data instanceof URLSearchParams || typeof data === "string" || data instanceof Blob || data instanceof ArrayBuffer) return { body: data, headers };
  return { body: JSON.stringify(data), headers: { "content-type": "application/json", ...headers } };
}

/**
 * A source file's path inside the build ("app/…" whatever the folder is called):
 * relative to the project ("app/lib/Counter.wf") or to the app ("lib/Counter.wf").
 */
function inApp(cwd, appDir, src) {
  for (const base of [cwd, appDir]) {
    for (const path of [resolve(base, src), real(resolve(base, src))]) {
      const rel = relative(appDir, path);
      if (rel && !rel.startsWith("..") && !isAbsolute(rel)) return "app/" + rel.split(sep).join("/");
    }
  }
  throw new Error(`${src} is not a file inside ${appDir}`);
}

/** The built file for a source path: app/routes/+page.ts → server/app/routes/+page.data.js. */
function serverFile(out, rel) {
  if (/(^|\/)\+(page|layout)\.ts$/.test(rel)) rel = rel.replace(/\.ts$/, ".data.js");
  else rel = rel.replace(/\.(wf\.ts|ts|wf|tsx|jsx)$/, ".js");
  return join(out, "server", rel);
}

export async function testApp(options = {}) {
  const cwd = real(resolve(options.cwd ?? process.cwd()));
  const app = options.app ?? "app";
  const appDir = real(resolve(cwd, app));
  // `wingfold test` has built its app, unless this one is asked for in another way.
  const made = shared()?.app === appDir && options.out === undefined && options.build === undefined;
  const out = made ? shared().out : real(resolve(cwd, options.out ?? (options.build === false ? ".wf/test" : ownFolder(cwd, appDir))));
  const key = `${cwd}\0${appDir}\0${out}\0${own()}`;
  const other = appOf.get(out);
  if (other && other !== appDir) throw new Error(`${out} holds the build of ${other} in this process: give ${appDir} another \`out\``);
  appOf.set(out, appDir);
  if (options.env) Object.assign(process.env, options.env);
  if (!builds.has(key)) {
    shared()?.cleanups.push(() => {
      builds.delete(key);
      latest = null;
      // (A test may have put its own there.)
      if (installHooks.fetch) globalThis.fetch = installHooks.fetch;
    });
    builds.set(
      key,
      (async () => {
        if (made || (options.build !== false && built.has(out))) {
          // Built already (by `wingfold test`, or for an earlier test file).
        } else if (options.build !== false) {
          await build(cwd, app, out);
          if (shared()) built.add(out);
        }
        else if (!existsSync(join(out, "server/app.js"))) throw new Error(`no build in ${out} (with build: false, run wingfold kit build ${app} --out ${out} --no-hash first)`);
        installHooks();
        const client = { url: pathToFileURL(join(out, "client/_wf")).href + "/" };
        if (!clients.some((c) => c.url === client.url)) {
          clients.push(client);
          roots.push(pathToFileURL(out).href + "/");
          installHooks.port?.postMessage(client);
        }
        const appModule = (await load(out, "server/app.js")).default;
        const kit = await load(out, "server/_wf/kit/fetch.js");
        return { handler: kit.handler(appModule), FetchCtx: kit.FetchCtx };
      })(),
    );
  }
  let ready;
  try {
    ready = await builds.get(key);
  } catch (e) {
    builds.delete(key);
    throw e;
  }
  const { handler, FetchCtx } = ready;
  const jar = new Jar();

  const t = {
    out,
    async fetch(input, init) {
      const res = await running.run(t, () => handler.fetch(toRequest(input, init, jar)));
      jar.take(res);
      return res;
    },
    get: (path, init) => t.fetch(path, { ...init, method: "GET" }),
    post: (path, data, init = {}) => t.fetch(path, { ...init, method: "POST", ...body(data, init.headers) }),
    put: (path, data, init = {}) => t.fetch(path, { ...init, method: "PUT", ...body(data, init.headers) }),
    patch: (path, data, init = {}) => t.fetch(path, { ...init, method: "PATCH", ...body(data, init.headers) }),
    delete: (path, init) => t.fetch(path, { ...init, method: "DELETE" }),
    /** A page: its HTML without Wingfold's hydration markers (`<!--[-->`, …), and its <title>. */
    async page(path, init) {
      const response = await t.fetch(path, init);
      const html = (await response.text()).replace(/<!--[^]*?-->/g, "");
      const title = /<title>([^]*?)<\/title>/.exec(html)?.[1];
      return { response, status: response.status, html, title };
    },
    /** A form post to a page's action: `form("/login?/signin", { user: "a" })`. */
    form: (path, fields, init = {}) => t.fetch(path, { ...init, method: "POST", body: fields instanceof FormData ? fields : new URLSearchParams(fields) }),
    get cookies() {
      return Object.fromEntries(jar.map);
    },
    clearCookies() {
      jar.map.clear();
    },
    ctx(o = {}) {
      const url = new URL(o.url ?? o.path ?? "/", BASE);
      const headers = new Headers(o.headers);
      if (o.cookies) headers.set("cookie", Object.entries(o.cookies).map(([k, v]) => `${k}=${v}`).join("; "));
      const b = o.body === undefined ? {} : body(o.body);
      for (const [k, v] of Object.entries(b.headers ?? {})) if (!headers.has(k)) headers.set(k, v);
      const req = toRequest(url.href, { method: o.method ?? (o.body === undefined ? "GET" : "POST"), headers, body: b.body });
      const ctx = new FetchCtx(req, url.pathname, url.search.slice(1), o.params ?? {});
      if (o.locals) Object.assign(ctx.locals, o.locals);
      return ctx;
    },
    /** A command of app/commands, with its arguments as an object (checked as on the command line); gives what it returns. */
    async run(name, args = {}, o = {}) {
      const list = join(out, "server/commands.js");
      if (!existsSync(list)) throw new Error(`there are no commands (${app}/commands/<name>.ts)`);
      const { commands } = await load(list);
      const { invoke } = await load(out, "server/_wf/kit/commands.js");
      return running.run(t, () => invoke(commands, name, args, o));
    },
    /** The built server module for a source file (`load`, `actions`, `GET`, …). */
    module(src) {
      const file = serverFile(out, inApp(cwd, appDir, src));
      if (!existsSync(file)) throw new Error(`no build of ${src} (${file})`);
      return load(file);
    },
    /** A component in the DOM, as the browser runs it. */
    async render(src, props = {}, opts = {}) {
      await ensureDom(cwd);
      const rel = inApp(cwd, appDir, src).replace(/\.wf$/, ".js");
      const file = join(out, "client/_wf", rel);
      if (!existsSync(file)) throw new Error(`no build of ${src} (${file}; components outside app/ are not built)`);
      const $ = await load(out, "client/_wf/runtime/index.js");
      const Component = (await running.run(t, () => load(file))).default;
      const container = opts.target ?? document.body.appendChild(document.createElement("div"));
      const mounted = running.run(t, () => $.mount(Component, container, props));
      const el = (s) => {
        const e = typeof s === "string" ? container.querySelector(s) : s;
        if (!e) throw new Error(`${s} not found: ${container.innerHTML}`);
        return e;
      };
      const send = (e, event) => running.run(t, () => e.dispatchEvent(event));
      const settle = () => new Promise((r) => setTimeout(r, 0));
      await settle();
      return {
        container,
        get html() {
          return container.innerHTML.replace(/<!--[^]*?-->/g, "");
        },
        get text() {
          return container.textContent;
        },
        find: (s) => container.querySelector(s),
        findAll: (s) => [...container.querySelectorAll(s)],
        async click(s) {
          send(el(s), new window.MouseEvent("click", { bubbles: true, cancelable: true }));
          await settle();
        },
        async type(s, value) {
          const e = el(s);
          e.value = value;
          send(e, new window.Event("input", { bubbles: true }));
          send(e, new window.Event("change", { bubbles: true }));
          await settle();
        },
        async fire(s, event) {
          send(el(s), typeof event === "string" ? new window.Event(event, { bubbles: true }) : event);
          await settle();
        },
        /** Lets effects, {#await} and pending fetches run. */
        tick: (ms = 0) => new Promise((r) => setTimeout(r, ms)),
        destroy() {
          running.run(t, () => mounted.destroy());
          if (!opts.target) container.remove();
        },
      };
    },
  };
  latest = t;
  return t;
}
