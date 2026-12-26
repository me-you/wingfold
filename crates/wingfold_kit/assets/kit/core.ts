// The part of a Wingfold app's server that is the same everywhere: running a
// matched route and turning what it returns into status, type and body.
// Adapters (bun.ts, node.ts, workers.ts) do the I/O in each platform's own way.
//
// `wingfold kit build` generates the app (routes, compiled pages, a matcher) and
// copies this file next to it with the server runtime import resolved.

import { context } from "@wingfold/runtime/server";

/** What a page's `load` and an endpoint receive. */
declare global {
  // eslint-disable-next-line @typescript-eslint/no-namespace
  namespace WF {
    /**
     * What hooks.ts / +middleware.ts put in `ctx.locals`, for every handler:
     *
     *   declare global { namespace WF { interface Locals { user?: User } } }
     */
    // eslint-disable-next-line @typescript-eslint/no-empty-object-type
    interface Locals {}
  }
}

export * from "./validate.ts";
export * from "./endpoint.ts";
export * from "./middleware.ts";
export * from "./socket.ts";
export { command, type ArgsOf, type Command, type RunInfo } from "./command.ts";
export { invalidate, type CacheOptions, type PageCache } from "./cache.ts";
export * from "./session.ts";
export { readEnv, type EnvVar } from "./env.ts";
import { Answer } from "./endpoint.ts";
import { crossSite, crossSiteRefused } from "./middleware.ts";
import { cacheOf, cached, invalidate } from "./cache.ts";
import { begin, end, span, timeline, traceOf, type Trace } from "./trace.ts";

export interface Ctx {
  method: string;
  /** Path without the query string. */
  path: string;
  /** app/wf.json "i18n": the request's locale (its path's prefix, or the default). */
  readonly locale?: string;
  params: Record<string, string>;
  /** Parsed on first use. */
  readonly query: URLSearchParams;
  header(name: string): string | undefined;
  text(): Promise<string>;
  json(): Promise<unknown>;
  /** A form's fields (urlencoded or multipart). */
  form(): Promise<FormData>;
  /** The platform's Request (Bun, Workers); built on first use on Node. */
  readonly request: Request;
  /** Cookies of the request; `set` / `delete` go out with the response. */
  readonly cookies: Cookies;
  /** Headers for the response (`cache-control`, …): not `set-cookie`, see `cookies`. */
  setHeaders(headers: Record<string, string>): void;
  /** Per-request values a hook sets for the loads, actions and endpoints (`ctx.locals.user`). */
  readonly locals: WF.Locals & Record<string, unknown>;
  /**
   * The client's address as the server sees it (the socket's; on Workers
   * `cf-connecting-ip`). Behind a proxy that is the proxy: see `rateLimit({ key })`.
   */
  readonly ip: string | undefined;
}

/**
 * `export function handle(ctx, next)` in app/hooks.ts: wraps every page, data
 * and API request (not static files). Set `ctx.locals`, stop with
 * `redirect()` / `error()`, or change what `next()` returns.
 */
export type Handle = (ctx: Ctx, next: () => Promise<Result>) => Result | Response | Promise<Result | Response>;

/**
 * Handles one after another: `export const handle = sequence(auth, cors, log)`.
 * The first is the outermost (it sees the request first and the result last).
 */
export function sequence(...handles: Handle[]): Handle {
  return (ctx, next) => {
    const step = async (i: number): Promise<Result> => {
      if (i === handles.length) return next();
      const r = await handles[i](ctx, () => step(i + 1));
      return r instanceof Response ? toResult(r) : r;
    };
    return step(0);
  };
}

export interface CookieOptions {
  /** Default `/`. */
  path?: string;
  domain?: string;
  /** Seconds. */
  maxAge?: number;
  expires?: Date;
  /** Default true: scripts in the page can't read it. */
  httpOnly?: boolean;
  /** Default true, except on localhost (plain http while developing). */
  secure?: boolean;
  /** Default `lax`. */
  sameSite?: "lax" | "strict" | "none";
}

export interface Cookies {
  get(name: string): string | undefined;
  getAll(): Record<string, string>;
  set(name: string, value: string, opts?: CookieOptions): void;
  delete(name: string, opts?: CookieOptions): void;
}

export type Handler = (ctx: Ctx) => unknown;

/** A server-rendered component: props in, HTML out. */
export type Render = (props: Record<string, unknown>, r: ReturnType<typeof context>) => string;

/** `export function title({ data, params })` in +page.ts / +layout.ts. */
export type TitleFn = (p: { data: unknown; params: Record<string, string> }) => string | undefined;

/**
 * `export function meta({ data, params })` in +page.ts / +layout.ts:
 * `{ description: "…", "og:title": "…" }` → `<meta name|property=… content=…>`.
 * Layouts' and the page's are merged, the page's winning.
 */
export type MetaFn = (p: { data: unknown; params: Record<string, string> }) => Record<string, string> | undefined;

/**
 * `export function links({ data, params })` in +page.ts / +layout.ts:
 * `[{ rel: "canonical", href: "…" }, …]` → `<link …>` in <head>. Layouts' first, then the page's.
 */
export type LinksFn = (p: { data: unknown; params: Record<string, string> }) => Record<string, string>[] | undefined;

/** `export function scripts({ data, params })`: `[{ src: "…", async: true }, …]` → `<script src>` in <head>. */
export type ScriptsFn = (p: { data: unknown; params: Record<string, string> }) => Record<string, string | boolean>[] | undefined;

/** `export function jsonld({ data, params })`: an object (or several) → `<script type="application/ld+json">`. */
export type JsonLdFn = (p: { data: unknown; params: Record<string, string> }) => object | object[] | undefined;

/** What a +page.ts / +layout.ts module may export for <head>, read from the module itself. */
export interface HeadModule {
  scripts?: ScriptsFn;
  jsonld?: JsonLdFn;
}

/** `export const actions = { default(ctx) {…}, login(ctx) {…} }` in +page.ts: form posts to the page. */
export type Actions = Record<string, Handler>;

/** A page or an error page, with the layouts around it (outermost first). */
/** The page's CSS from `wingfold kit build`: its rules inline (if they fit), and the files with them. */
export interface PageCss {
  inline: string | null;
  files: string[];
}

export interface View {
  page: Render;
  css?: PageCss;
  title?: TitleFn;
  meta?: MetaFn;
  links?: LinksFn;
  layouts?: Render[];
  layoutLoads?: (Handler | undefined)[];
  layoutTitles?: (TitleFn | undefined)[];
  layoutMetas?: (MetaFn | undefined)[];
  layoutLinks?: (LinksFn | undefined)[];
  /** The page's and the layouts' data modules: `scripts()` and `jsonld()`. */
  mod?: HeadModule;
  layoutMods?: (HeadModule | undefined)[];
  /** Client modules: the layouts, then the page. */
  client?: string[];
  /** What those modules fetch: parts of the runtime, .wasm files. Preloaded with the HTML. */
  preload?: string[];
  /** Filled in at start-up: the HTML after the content. */
  tail?: string;
  /** Filled in at start-up: <link>s that fetch the page's JS and .wasm early, and the same as `Link` values. */
  early?: { html: string; links: string[]; header?: { link: string } };
}

export interface Route extends Partial<View> {
  /** `/users/:id` */
  path: string;
  load?: Handler;
  /** Form actions of the page (POST). */
  actions?: Actions;
  /** Endpoint: `GET`, `POST`, … from `+server.ts`. */
  api?: Record<string, Handler | undefined>;
  /** WebSocket: the default export of `+socket.ts` (socket.ts). */
  socket?: unknown;
  /** The nearest +error.wf, shown when this route throws. */
  error?: View;
  /** `export const prerender = true` (the page's or a layout's): made into files at build time. */
  prerender?: boolean;
  /** `handle` of each `+middleware.ts` from routes/ down to the route's folder, outermost first. */
  mw?: Handle[];
  /** `wingfold kit dev`: the files of `mw` (for the server's timeline). */
  mwFiles?: string[];
  /** `wingfold kit dev`: the files of `layoutLoads` ("" where none) and of `load` (for the server's timeline). */
  files?: { layouts: string[]; load: string | null };
  /** `export function entries()` of a prerendered route with parameters: the params to build. */
  entries?: () => Record<string, string>[] | Promise<Record<string, string>[]>;
}

export interface App {
  routes: Route[];
  /** `[route index, params]` for a path, or null. */
  match(path: string): [number, Record<string, string>] | null;
  /** URL of the built client files (`/_wf/...` is served from here). */
  assets: string;
  /** URL of the files served at their own path: prerendered pages and app/static. */
  files?: string;
  /** `wingfold kit dev`: the event stream of hot updates (runtime/hmr.js). */
  dev?: string;
  /** `handle` from app/hooks.ts. */
  handle?: Handle;
  /**
   * Form posts from other sites are refused (403) unless this is `false`;
   * `{ allow }`: origins that may post here too. From app/wf.json's `"csrf"`.
   */
  csrf?: false | { allow?: string[] };
  /** CSS for pages without their own (error pages): the shared file. */
  css?: PageCss;
  /** app/wf.json "i18n" and app/i18n/*.json (each locale's messages, the default's filled in). */
  i18n?: I18nSettings;
  /**
   * app/wf.json "proxy": requests under `prefix` that no route of the app answers go on to
   * `target()` (another server, such as an API written in Rust), as they are.
   */
  proxy?: { prefix: string; target: () => string }[];
  /** Client runtime module, as the browser imports it. */
  runtime: string;
  /** The router and the client's route table (content-hashed names in a build). */
  routesModule?: string;
  title?: string;
  /** routes/+error.wf: shown for paths no route matches. */
  notFound?: View;
}

/** A finished response: written by each adapter natively. */
export interface Result {
  status: number;
  type: string;
  body: string | Uint8Array | null;
  headers?: Record<string, string>;
  /** `set-cookie` values, one header each. */
  cookies?: string[];
  /** Sent after `body`, as they come (streamed page data); then the response ends. */
  chunks?: AsyncIterable<string>;
  /** An endpoint returned a Response itself. */
  response?: Response;
}

// ---------------------------------------------------------------- errors

/** Thrown by `error(...)`: the nearest +error.wf is shown with this status. */
export class HttpError {
  status: number;
  message: string;
  constructor(status: number, message: string) {
    this.status = status;
    this.message = message;
  }
}

/** Thrown by `redirect(...)`. */
export class Redirect {
  status: number;
  location: string;
  constructor(status: number, location: string) {
    this.status = status;
    this.location = location;
  }
}

const REASONS: Record<number, string> = { 400: "Bad Request", 401: "Unauthorized", 403: "Forbidden", 404: "Not Found", 500: "Internal Error" };

/** In `load` or an endpoint: stop and answer with an error (`throw error(404)` reads well too). */
export function error(status: number, message?: string): never {
  throw new HttpError(status, message ?? REASONS[status] ?? "Error");
}

/** In `load` or an endpoint: stop and send the browser elsewhere (303 by default for pages). */
export function redirect(status: number, location: string): never {
  throw new Redirect(status, location);
}

/** Returned by `fail(...)` from an action: the page again, with this status and `form`. */
export class ActionFailure<T = unknown> {
  status: number;
  data: T;
  constructor(status: number, data: T) {
    this.status = status;
    this.data = data;
  }
}

/** From an action: the input was not accepted (`return fail(400, { missing: "name" })`). */
export function fail<T>(status: number, data: T): ActionFailure<T> {
  return new ActionFailure(status, data);
}

// ------------------------------------------------------------------ i18n

export interface I18nSettings {
  locales: string[];
  default: string;
  messages: Record<string, Record<string, unknown>>;
}

/** The locale of a path: its first segment if that is a locale (not the default), else the default. */
export function localeOf(cfg: { locales: string[]; default: string }, path: string): string {
  const seg = path.split("/")[1];
  return seg !== cfg.default && cfg.locales.includes(seg) ? seg : cfg.default;
}

/** The path without its locale: `/en/about` → `/about`. */
export function stripLocale(cfg: { locales: string[]; default: string }, path: string): string {
  const seg = path.split("/")[1];
  return seg !== cfg.default && cfg.locales.includes(seg) ? path.slice(seg.length + 1) || "/" : path;
}

// --------------------------------------------------------------- request

const COOKIE_NAME = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

function parseCookies(header: string | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  if (!header) return out;
  for (const part of header.split(";")) {
    const eq = part.indexOf("=");
    if (eq < 0) continue;
    const name = part.slice(0, eq).trim();
    if (!name || name in out) continue;
    let v = part.slice(eq + 1).trim();
    if (v.length > 1 && v[0] === '"' && v[v.length - 1] === '"') v = v.slice(1, -1);
    try {
      out[name] = decodeURIComponent(v);
    } catch {
      out[name] = v;
    }
  }
  return out;
}

function serializeCookie(name: string, value: string, o: CookieOptions, local: boolean): string {
  if (!COOKIE_NAME.test(name)) throw new Error(`a character that cannot be in a cookie name: ${JSON.stringify(name)}`);
  let c = name + "=" + encodeURIComponent(value) + "; Path=" + (o.path ?? "/");
  if (o.domain) c += "; Domain=" + o.domain;
  if (o.maxAge !== undefined) c += "; Max-Age=" + Math.floor(o.maxAge);
  if (o.expires) c += "; Expires=" + o.expires.toUTCString();
  if (o.httpOnly ?? true) c += "; HttpOnly";
  if (o.secure ?? !local) c += "; Secure";
  const ss = o.sameSite ?? "lax";
  return c + "; SameSite=" + ss[0].toUpperCase() + ss.slice(1);
}

/**
 * What every adapter's Ctx shares: cookies, response headers, forms. The
 * adapter supplies `header`, `text` and `request`; nothing here is computed
 * until a handler asks for it.
 */
export abstract class BaseCtx {
  abstract get method(): string;
  abstract header(name: string): string | undefined;
  abstract text(): Promise<string>;
  abstract get request(): Request;
  #jar: Record<string, string> | undefined;
  #cookies: Cookies | undefined;
  /** Set by `setHeaders` / `cookies.set`: added to whatever the response is. */
  out: { headers?: Record<string, string>; cookies?: string[] } | undefined;
  #locals: Record<string, unknown> | undefined;
  get locals(): Ctx["locals"] {
    return (this.#locals ??= {}) as Ctx["locals"];
  }
  /** The adapter's: the client's address. */
  get ip(): string | undefined {
    return undefined;
  }

  /** The request's cookies were read: the response is this visitor's own (never put in the page cache). */
  readCookies = false;

  get locale(): string | undefined {
    const cfg = (globalThis as { __wf_i18n_cfg?: I18nSettings }).__wf_i18n_cfg;
    return cfg && localeOf(cfg, (this as unknown as Ctx).path);
  }

  get cookies(): Cookies {
    if (this.#cookies) return this.#cookies;
    const jar = () => {
      this.readCookies = true;
      return (this.#jar ??= parseCookies(this.header("cookie")));
    };
    const host = this.header("host") ?? "";
    const local = /^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$/.test(host);
    const put = (line: string) => {
      const o = (this.out ??= {});
      (o.cookies ??= []).push(line);
    };
    return (this.#cookies = {
      get: (name) => jar()[name],
      getAll: () => ({ ...jar() }),
      set: (name, value, opts = {}) => {
        put(serializeCookie(name, value, opts, local));
        jar()[name] = value;
      },
      delete: (name, opts = {}) => {
        put(serializeCookie(name, "", { ...opts, maxAge: 0, expires: new Date(0) }, local));
        delete jar()[name];
      },
    });
  }

  setHeaders(headers: Record<string, string>): void {
    const o = (this.out ??= {});
    const h = (o.headers ??= {});
    for (const [k, v] of Object.entries(headers)) {
      const key = k.toLowerCase();
      if (key === "set-cookie") throw new Error("set cookies with ctx.cookies.set, not setHeaders");
      h[key] = v;
    }
  }

  async json(): Promise<unknown> {
    return JSON.parse(await this.text());
  }

  async form(): Promise<FormData> {
    const type = this.header("content-type") ?? "";
    if (type.startsWith("application/x-www-form-urlencoded")) {
      const f = new FormData();
      for (const [k, v] of new URLSearchParams(await this.text())) f.append(k, v);
      return f;
    }
    return this.request.formData();
  }
}

// ---------------------------------------------------------------- results

const TEXT = "text/plain; charset=utf-8";
const JSON_TYPE = "application/json";
const HTML = "text/html; charset=utf-8";

export const notFound: Result = { status: 404, type: TEXT, body: "Not Found" };
export const notAllowed: Result = { status: 405, type: TEXT, body: "Method Not Allowed" };
const noContent: Result = { status: 204, type: TEXT, body: null };

/** Elysia-style return values: string → text, object → JSON, Response as is. */
export function toResult(v: unknown): Result {
  if (typeof v === "string") return { status: 200, type: TEXT, body: v };
  if (v instanceof Answer) return v.result;
  if (v == null) return noContent;
  if (typeof Response !== "undefined" && v instanceof Response) return { status: v.status, type: "", body: null, response: v };
  if (v instanceof Uint8Array) return { status: 200, type: "application/octet-stream", body: v };
  return { status: 200, type: JSON_TYPE, body: JSON.stringify(v) };
}

const json = (status: number, v: unknown): Result => ({ status, type: JSON_TYPE, body: JSON.stringify(v) });

function then<T>(v: T | Promise<T>, f: (v: T) => Result | Promise<Result>): Result | Promise<Result> {
  return v instanceof Promise ? v.then(f) : f(v);
}

/** JSON inside <script>: `<` escaped so the data can't close the tag. */
function scriptJson(v: unknown): string {
  return JSON.stringify(v).replace(/</g, "\\u003c");
}

const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** In-app navigation asks for the data only (JSON instead of HTML). */
const wantsData = (ctx: Ctx) => ctx.header("x-wf-data") !== undefined;

// ------------------------------------------------------------------ pages

/**
 * The script that starts the client. A classic script with dynamic imports
 * (not a module script, which would wait for the whole document): on a
 * streamed page the client takes over while the rest is still coming. It also
 * sets up `__wf`, which the streamed values settle (`__wf.s(id, ok, value)`).
 */
const routesOf = (app: App) => app.routesModule ?? app.runtime.replace(/runtime\/index\.js$/, "routes.js");

function tail(app: App, mods: string[]): string {
  const routes = routesOf(app);
  return (
    "</div><script>" +
    STREAM_REGISTRY +
    "Promise.all([" +
    [app.runtime, routes, ...mods].map((m) => "import(" + JSON.stringify(m) + ")").join(", ") +
    "]).then(([r, routes, ...c]) => r.start(routes, c.map((m) => m.default))).catch(__wf_q.fail);</script>" +
    // `wingfold kit dev`: hot updates from the dev server (runtime/hmr.js).
    (app.dev ? '<script type="module">import(' + JSON.stringify(app.runtime.replace(/index\.js$/, "hmr.js")) + ").then((m) => m.connect(" + JSON.stringify(app.dev) + "));</script>" : "")
  );
}

/** Settled values that arrive before the client asks for them wait in `v`; promises it is waiting on are in `r`. */
const STREAM_REGISTRY =
  "var __wf = window.__wf || (window.__wf = { v: {}, r: {}, s(i, ok, x) { const r = this.r[i]; if (r) { delete this.r[i]; r[ok ? 0 : 1](x); } else this.v[i] = [ok, x]; } });";
/**
 * Keeps clicks, typing and submits until the client has started (`start` in router.ts gives them
 * to the components). Forms that say where they post go to the server as without JavaScript;
 * the others would only load the page again. If the client cannot load, they do.
 */
const EARLY_EVENTS =
  '(()=>{const q=[],t=["click","input","change","keydown","submit"],f=e=>{const n=e.target,k=e.type,b=e.submitter,l=q[q.length-1];if(k=="keydown"&&e.key!="Enter")return;if(k=="submit"){if(["action","method"].some(a=>n.hasAttribute(a)||b&&b.hasAttribute("form"+a)))return;e.preventDefault()}if(k=="input"&&l&&l.type==k&&l.target==n)q.pop();q.push(e)},off=()=>t.forEach(k=>removeEventListener(k,f,!0));t.forEach(k=>addEventListener(k,f,!0));__wf_q={q,off,fail(e){off();for(const s of q.splice(0))s.type=="submit"&&s.target.requestSubmit(s.submitter);throw e}}})()';
const MAX_LINKS = 24;
const END = "</body></html>";

/** Fixed HTML for each page and error page, computed once. */
export function prepare(app: App): App {
  // A typed client written by wingfold_build's api_client calls this server when it runs on
  // the server (in a load): it has no page address to start from.
  if (app.proxy?.length) Object.defineProperty(globalThis, "__wf_api", { configurable: true, get: () => app.proxy![0].target() });
  if (app.i18n && !(app.match as { i18n?: boolean }).i18n) {
    // `/en/about` is `/about` in English: the routes are matched without the prefix.
    const cfg = app.i18n;
    const match = app.match;
    app.match = Object.assign((path: string) => match(stripLocale(cfg, path)), { i18n: true });
    const g = globalThis as { __wf_i18n_cfg?: I18nSettings; __wf_i18n_all?: unknown };
    g.__wf_i18n_cfg = cfg;
    g.__wf_i18n_all = cfg.messages;
  }
  const views = new Set<View>();
  for (const r of app.routes) {
    if (r.page) views.add(r as View);
    if (r.error) views.add(r.error);
  }
  if (app.notFound) views.add(app.notFound);
  for (const v of views) {
    v.tail = tail(app, v.client ?? []);
    v.early = early(app, v);
  }
  return app;
}

/**
 * What a page loads before it can start: the runtime (with the router), the routes,
 * its components' modules (which import each other one by one otherwise) and
 * their .wasm files (fetched only once their module runs otherwise).
 */
function early(app: App, v: View): { html: string; links: string[]; header?: { link: string } } {
  const routes = routesOf(app);
  const modules = [app.runtime, routes, ...(v.client ?? [])];
  let html = "";
  const links: string[] = [];
  // The components its modules import and the parts of the runtime they use: found last otherwise.
  modules.push(...(v.preload ?? []).filter((u) => u.endsWith(".js")));
  for (const m of modules) {
    html += '<link rel="modulepreload" href="' + escapeAttr(m) + '">';
    links.push("<" + m + ">; rel=modulepreload");
  }
  for (const u of v.preload ?? []) {
    if (u.endsWith(".js")) continue;
    html += '<link rel="preload" href="' + escapeAttr(u) + '" as="fetch" type="application/wasm" crossorigin>';
    links.push("<" + u + ">; rel=preload; as=fetch; crossorigin");
  }
  html += "<script>" + EARLY_EVENTS + "</script>";
  // (A long header is refused by some proxies: the first ones, the rest is in the HTML.)
  links.length = Math.min(links.length, MAX_LINKS);
  return { html, links, header: { link: links.join(", ") } };
}

/**
 * The `Link` values for 103 Early Hints: a page whose `load` is still running
 * (adapters send them while they wait). Not for data requests or other methods.
 */
export function earlyHints(route: Route, ctx: Ctx): string[] | null {
  return route.page && ctx.method === "GET" && !wantsData(ctx) ? (route as View).early?.links ?? null : null;
}

const escapeAttr = (s: string) => escapeHtml(s).replace(/"/g, "&quot;");

/** Open Graph and friends use `property`, the rest `name`. */
export const metaAttr = (key: string) => (/^(og|article|book|profile|fb|music|video):/.test(key) ? "property" : "name");

/**
 * The page's CSS in <head>. Its rules inline: the page paints without waiting
 * for a stylesheet, and the files (shared, the page's own) are only fetched
 * ahead for the next pages. Too big to inline: the files, as stylesheets.
 */
function cssTags(css: PageCss | undefined): string {
  if (!css) return "";
  if (css.inline !== null) {
    let s = "<style data-wf-css>" + css.inline.replace(/<\/style/gi, "<\\/style") + "</style>";
    for (const f of css.files) s += '<link rel="prefetch" href="' + escapeAttr(f) + '" as="style">';
    return s;
  }
  return css.files.map((f) => '<link rel="stylesheet" href="' + escapeAttr(f) + '">').join("");
}

const head = (title: string, meta: Record<string, string> | undefined, links: Record<string, string>[] | undefined, css: string, early: string, props: Record<string, unknown>, pageCss = "") => {
  let m = "";
  if (meta) for (const [k, v] of Object.entries(meta)) m += "<meta " + metaAttr(k) + '="' + escapeAttr(k) + '" content="' + escapeAttr(v) + '" data-wf>';
  if (links) for (const l of links) m += "<link" + Object.entries(l).map(([k, v]) => " " + k.replace(/[^\w-]/g, "") + '="' + escapeAttr(String(v)) + '"').join("") + " data-wf>";
  for (const j of (props.jsonld as object[] | undefined) ?? []) m += '<script type="application/ld+json" data-wf>' + scriptJson(j) + "</script>";
  for (const sc of (props.scripts as Record<string, string | boolean>[] | undefined) ?? []) m += scriptTag(sc);
  // The page's JS and .wasm, asked for here: they download together instead of one after another.
  m += early;
  return (
    "<!doctype html><html" +
    (props.locale ? ' lang="' + escapeAttr(String(props.locale)) + '"' : "") +
    '><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>' +
    escapeHtml(title) +
    "</title>" +
    m +
    pageCss +
    (css ? "<style>" + css + "</style>" : "") +
    '</head><body><div id="wf-app">'
  );
};

/**
 * The page inside its layouts. A layout's `children` renders the next level
 * as the client's router does: in a component slot (`<!--[-->…<!--]--><!---->`),
 * so the client hydrates it.
 */
function compose(view: View, props: Record<string, unknown>, r: ReturnType<typeof context>): string {
  const params = props.params;
  const layouts = view.layouts ?? [];
  const layoutData = (props.layoutData as unknown[] | undefined) ?? [];
  const level = (i: number): string =>
    i === layouts.length
      ? view.page({ data: props.data, params, error: props.error, form: props.form }, r)
      : layouts[i]({ data: layoutData[i], params, children: () => "<!--[-->" + level(i + 1) + "<!--]--><!---->" }, r);
  return level(0);
}

/** The page's own title, else the innermost layout's, else the app's. */
function titleOf(app: App, view: View, props: Record<string, unknown>): string | undefined {
  const params = props.params as Record<string, string>;
  const own = view.title?.({ data: props.data, params });
  if (own !== undefined) return own;
  const titles = view.layoutTitles ?? [];
  const layoutData = (props.layoutData as unknown[] | undefined) ?? [];
  for (let i = titles.length - 1; i >= 0; i--) {
    const t = titles[i]?.({ data: layoutData[i], params });
    if (t !== undefined) return t;
  }
  return undefined;
}

/** Layouts' `meta()` merged outermost first, then the page's. */
function metaOf(view: View, props: Record<string, unknown>): Record<string, string> | undefined {
  const params = props.params as Record<string, string>;
  const layoutData = (props.layoutData as unknown[] | undefined) ?? [];
  let out: Record<string, string> | undefined;
  const add = (m: Record<string, string> | undefined) => {
    if (m) out = { ...out, ...m };
  };
  (view.layoutMetas ?? []).forEach((f, i) => add(f?.({ data: layoutData[i], params })));
  add(view.meta?.({ data: props.data, params }));
  return out;
}

/** Layouts' `links()` then the page's, without repeats. */
function linksOf(view: View, props: Record<string, unknown>): Record<string, string>[] | undefined {
  const params = props.params as Record<string, string>;
  const layoutData = (props.layoutData as unknown[] | undefined) ?? [];
  const out: Record<string, string>[] = [];
  const seen = new Set<string>();
  const add = (ls: Record<string, string>[] | undefined) => {
    for (const l of ls ?? []) {
      const k = JSON.stringify(l);
      if (!seen.has(k)) {
        seen.add(k);
        out.push(l);
      }
    }
  };
  (view.layoutLinks ?? []).forEach((f, i) => add(f?.({ data: layoutData[i], params })));
  add(view.links?.({ data: props.data, params }));
  return out.length ? out : undefined;
}

/** Layouts' `scripts()` then the page's (one per src), and their JSON-LD. */
function headScriptsOf(view: View, props: Record<string, unknown>): { scripts?: Record<string, string | boolean>[]; jsonld?: object[] } {
  const params = props.params as Record<string, string>;
  const layoutData = (props.layoutData as unknown[] | undefined) ?? [];
  const scripts: Record<string, string | boolean>[] = [];
  const seen = new Set<unknown>();
  const jsonld: object[] = [];
  const add = (m: HeadModule | undefined, data: unknown) => {
    for (const sc of m?.scripts?.({ data, params }) ?? []) {
      if (seen.has(sc.src)) continue;
      seen.add(sc.src);
      scripts.push(sc);
    }
    const j = m?.jsonld?.({ data, params });
    if (j) jsonld.push(...(Array.isArray(j) ? j : [j]));
  };
  (view.layoutMods ?? []).forEach((m, i) => add(m, layoutData[i]));
  add(view.mod, props.data);
  return { scripts: scripts.length ? scripts : undefined, jsonld: jsonld.length ? jsonld : undefined };
}

/** `<script src=… async>` from `{ src, async: true }`; `false` leaves the attribute out. */
const scriptTag = (sc: Record<string, string | boolean>) =>
  "<script" +
  Object.entries(sc)
    .filter(([, v]) => v !== false)
    .map(([k, v]) => " " + k.replace(/[^\w-]/g, "") + (v === true ? "" : '="' + escapeAttr(String(v)) + '"'))
    .join("") +
  " data-wf></script>";

function html(app: App, view: View, props: Record<string, unknown>, status: number, tailHtml = view.tail!): Result {
  const title = (props.title as string | undefined) ?? app.title ?? "Wingfold";
  const r = context();
  if (app.i18n) {
    // Rendering is synchronous: the page's locale for `t()` (app/$i18n.ts) while it runs.
    const locale = (props.locale as string | undefined) ?? app.i18n.default;
    const messages = app.i18n.messages[locale];
    (globalThis as { __wf_i18n?: unknown }).__wf_i18n = { locale, messages };
    // And for the browser: its locale's messages only.
    props.i18n = { locale, locales: app.i18n.locales, default: app.i18n.default, messages };
  }
  const body = compose(view, props, r);
  const pending = new Map<Promise<unknown>, number>();
  const json = withMarkers(pending, () => scriptJson(props));
  const data = '<script type="application/json" id="wf-data">' + json + "</script>";
  // The page in one region: the client hydrates it in place.
  const page = head(title, props.meta as Record<string, string> | undefined, props.links as Record<string, string>[] | undefined, r.styles(), view.early?.html ?? "", props, cssTags(view.css ?? app.css)) + "<!--[-->" + body + "<!--]-->" + data + tailHtml;
  if (!pending.size) return { status, type: HTML, headers: view.early?.header, body: page + END };
  // `{#await}` showed these as pending: each value follows as a script when it settles.
  return {
    status,
    type: HTML,
    headers: view.early?.header,
    body: page,
    chunks: settle(pending, (id, ok, v) => "<script>__wf.s(" + id + ", " + ok + ", " + scriptJson(v) + ")</script>", END),
  };
}

// ---------------------------------------------------------------- streaming

/**
 * Serializes with every Promise in the data (at any depth: `{ user, posts: db.posts() }`,
 * `{ user: { friends: db.friends(id) } }`) written as `{ "__wf_p": id }` and
 * collected into `ids`, to be sent when it settles. Done with a `toJSON` on
 * Promise, active for the length of the (synchronous) call, so JSON.stringify's
 * own single walk finds them: nothing walks the data twice, and pages without
 * promises cost what they did.
 *
 * The `toJSON` is put on Promise.prototype once and stays: adding and removing it
 * on every request changes a built-in prototype each time, which slows down every
 * promise afterwards (about 9% of a page's requests per second on Node). Outside
 * the call it does what it did before (an earlier `toJSON`, else the promise as `{}`).
 */
let markIds: Map<Promise<unknown>, number> | null = null;
let markToJSON: (() => unknown) | null = null;

function installMarker(): void {
  const proto = Promise.prototype as { toJSON?: unknown };
  const had = Object.getOwnPropertyDescriptor(proto, "toJSON");
  const before = typeof had?.value === "function" ? (had.value as (this: unknown) => unknown) : null;
  markToJSON = function (this: Promise<unknown>) {
    const ids = markIds;
    if (ids === null) return before ? before.call(this) : this;
    let id = ids.get(this);
    if (id === undefined) ids.set(this, (id = ids.size));
    return { __wf_p: id };
  };
  Object.defineProperty(proto, "toJSON", { configurable: true, writable: true, value: markToJSON });
}

function withMarkers(ids: Map<Promise<unknown>, number>, f: () => string): string {
  // Put back if something replaced it since.
  if ((Promise.prototype as { toJSON?: unknown }).toJSON !== markToJSON || markToJSON === null) installMarker();
  const prev = markIds;
  markIds = ids;
  try {
    return f();
  } finally {
    markIds = prev;
  }
}

/** What a rejection carries to the client: an Error with its message. */
const rejection = (e: unknown) => ({ message: e instanceof Error ? e.message : String(e) });

/** The values in the order they settle, each written by `line`, then `end`. */
async function* settle(ids: Map<Promise<unknown>, number>, line: (id: number, ok: boolean, v: unknown) => string, end: string): AsyncIterable<string> {
  const ready: string[] = [];
  let wake: (() => void) | null = null;
  let left = ids.size;
  for (const [p, id] of ids) {
    (p as Promise<unknown>).then(
      (v) => ready.push(line(id, true, v)),
      (e) => ready.push(line(id, false, rejection(e))),
    ).finally(() => {
      left--;
      wake?.();
    });
  }
  while (left > 0 || ready.length) {
    if (!ready.length) await new Promise<void>((r) => (wake = r));
    wake = null;
    while (ready.length) yield ready.shift()!;
  }
  yield end;
}

/** `[layout data…, page data]` → what the page and its layouts get. */
function pageProps(app: App, view: View, ctx: Ctx, parts: unknown[]): Record<string, unknown> {
  const data = parts[parts.length - 1];
  const props: Record<string, unknown> = { params: ctx.params };
  if (data !== undefined) props.data = data;
  if (parts.length > 1) props.layoutData = parts.slice(0, -1);
  const title = titleOf(app, view, props);
  if (title !== undefined) props.title = title;
  const meta = metaOf(view, props);
  if (meta !== undefined) props.meta = meta;
  const links = linksOf(view, props);
  if (links !== undefined) props.links = links;
  const { scripts, jsonld } = headScriptsOf(view, props);
  if (scripts) props.scripts = scripts;
  if (jsonld) props.jsonld = jsonld;
  if (app.i18n) props.locale = ctx.locale;
  return props;
}

/** `form`: what an action returned (`failed`: through `fail(...)`, with `status`). */
function renderPage(app: App, route: Route, ctx: Ctx, parts: unknown[], form?: { value: unknown; status: number; failed: boolean }): Result {
  const t = traceOf(ctx);
  if (!t) return renderPageNow(app, route, ctx, parts, form);
  return span(t, "render", wantsData(ctx) ? "data (JSON)" : "render (HTML)", () => renderPageNow(app, route, ctx, parts, form));
}

function renderPageNow(app: App, route: Route, ctx: Ctx, parts: unknown[], form?: { value: unknown; status: number; failed: boolean }): Result {
  const props = pageProps(app, route as View, ctx, parts);
  if (form && form.value !== undefined) props.form = form.value;
  if (wantsData(ctx)) {
    if (form?.failed) props.failed = true;
    const pending = new Map<Promise<unknown>, number>();
    const body = withMarkers(pending, () => JSON.stringify(props));
    if (!pending.size) return { status: 200, type: JSON_TYPE, body };
    // The props first, then one line per value as it settles (NDJSON).
    return {
      status: 200,
      type: "application/x-ndjson",
      body: body + "\n",
      chunks: settle(pending, (id, ok, v) => JSON.stringify({ p: id, ok, v }) + "\n", ""),
    };
  }
  return html(app, route as View, props, form?.status ?? 200);
}

/** The action a form post names: `?/login` → `login`, else `default`. */
function actionName(ctx: Ctx): string {
  for (const k of ctx.query.keys()) if (k.startsWith("/")) return k.slice(1);
  return "default";
}

/** A form post to a page: its action, then the page again with what it returned. */
function act(app: App, route: Route, ctx: Ctx): Result | Promise<Result> {
  const name = actionName(ctx);
  const fn = route.actions![name];
  if (!fn) throw new HttpError(404, `no action named "${name}"`);
  return then(span(traceOf(ctx), `action-${name}`, `action (${name})`, () => fn(ctx)), (v) => {
    // A middleware answered (429, a redirect page, …), not the action.
    if (v instanceof Answer) return v.result;
    const failed = v instanceof ActionFailure;
    const form = { value: failed ? v.data : v, status: failed ? v.status : 200, failed };
    return then(loadAll(route.layoutLoads ?? [], route.load, ctx), (p) => renderPage(app, route, ctx, p, form));
  });
}

/** Runs loads together; synchronous ones stay synchronous. */
function loadAll(loads: (Handler | undefined)[], last: Handler | undefined, ctx: Ctx): unknown[] | Promise<unknown[]> {
  const parts: unknown[] = [];
  let async = false;
  const t = traceOf(ctx);
  for (let i = 0; i < loads.length; i++) {
    const l = loads[i];
    const v = l ? (t ? span(t, `load-layout-${i + 1}`, `load (${t.files?.layouts[i] ? t.files.layouts[i] : `layout ${i + 1}`})`, () => l(ctx)) : l(ctx)) : undefined;
    if (v instanceof Promise) async = true;
    parts.push(v);
  }
  const v = last ? (t ? span(t, "load-page", `load (${t.files?.load ? t.files.load : "page"})`, () => last(ctx)) : last(ctx)) : undefined;
  if (v instanceof Promise) async = true;
  parts.push(v);
  return async ? Promise.all(parts) : parts;
}

/** An error page inside its layouts (without them if their own loads fail). */
function renderError(app: App, view: View | undefined, ctx: Ctx, status: number, message: string): Result | Promise<Result> {
  const err = { status, message };
  if (!view) return wantsData(ctx) ? json(status, { error: err }) : { status, type: TEXT, body: message };
  const props = (layoutData: unknown[] | null): Record<string, unknown> => {
    const p: Record<string, unknown> = { params: ctx.params, error: err };
    if (layoutData && layoutData.length) p.layoutData = layoutData;
    p.title = titleOf(app, view, p) ?? message;
    const meta = metaOf(view, p);
    if (meta !== undefined) p.meta = meta;
    const links = linksOf(view, p);
    if (links !== undefined) p.links = links;
    const { scripts, jsonld } = headScriptsOf(view, p);
    if (scripts) p.scripts = scripts;
    if (jsonld) p.jsonld = jsonld;
    return p;
  };
  // Data requests get what the client needs to show the error page in place
  // (inside its layouts); `bare` when those layouts couldn't load: the client loads the URL itself.
  const bare = (): Result => {
    if (wantsData(ctx)) return json(status, { error: err, bare: true });
    const alone: View = { page: view.page, title: view.title, client: view.client?.slice(-1), preload: view.preload };
    alone.early = early(app, alone);
    return html(app, alone, props(null), status, tail(app, alone.client ?? []));
  };
  try {
    const parts = loadAll(view.layoutLoads ?? [], undefined, ctx);
    const show = (p: unknown[]) => (wantsData(ctx) ? json(status, props(p.slice(0, -1))) : html(app, view, props(p.slice(0, -1)), status));
    return parts instanceof Promise ? parts.then(show, bare) : show(parts);
  } catch {
    return bare();
  }
}

function caught(app: App, route: Route | null, ctx: Ctx, e: unknown): Result | Promise<Result> {
  if (e instanceof Redirect) {
    if (wantsData(ctx)) return json(200, { redirect: e.location });
    // After a form post, always a GET of the new page (303), as browsers expect.
    const status = ctx.method === "POST" && route?.page && e.status !== 307 && e.status !== 308 ? 303 : e.status;
    return { status, type: TEXT, body: null, headers: { location: e.location } };
  }
  const known = e instanceof HttpError;
  if (!known) console.error(e);
  const status = known ? e.status : 500;
  const message = known ? e.message : REASONS[500];
  if (route?.api) return json(status, { message });
  return renderError(app, route ? route.error : app.notFound, ctx, status, message);
}

/** Headers and cookies the handlers set, added to the response (whatever it turned out to be). */
function finish(ctx: Ctx, r: Result): Result {
  const out = (ctx as Partial<BaseCtx>).out;
  if (!out) return r;
  if (r.response) {
    const res = new Response(r.response.body, r.response);
    if (out.headers) for (const [k, v] of Object.entries(out.headers)) res.headers.set(k, v);
    if (out.cookies) for (const c of out.cookies) res.headers.append("set-cookie", c);
    return { ...r, response: res };
  }
  const headers = out.headers ? { ...out.headers, ...r.headers } : r.headers;
  const cookies = out.cookies ? [...(r.cookies ?? []), ...out.cookies] : r.cookies;
  return { ...r, headers, cookies };
}

const pageNotAllowed = (route: Route): Result => ({ ...notAllowed, headers: { allow: route.actions ? "GET, HEAD, POST" : "GET, HEAD" } });

/** Runs a matched route. Synchronous unless the route itself is async. */
export function run(app: App, route: Route, ctx: Ctx): Result | Promise<Result> {
  if (!app.dev) return runTraced(app, route, ctx, undefined);
  // `wingfold kit dev`: the request's timeline (trace.ts).
  const t = begin(ctx, route.api ? "api" : ctx.method === "POST" ? "action" : wantsData(ctx) ? "data" : "page");
  t.files = route.files;
  const r = runTraced(app, route, ctx, t);
  return r instanceof Promise ? r.then((x) => end(t, x)) : end(t, r);
}

function runTraced(app: App, route: Route, ctx: Ctx, t: Trace | undefined): Result | Promise<Result> {
  // Before hooks and middleware: a cross-site form post reaches no code of the app.
  if (app.csrf !== false && crossSite(ctx, app.csrf?.allow)) return crossSiteRefused();
  let handles = app.handle ? [app.handle, ...(route.mw ?? [])] : (route.mw ?? []);
  if (t && handles.length) {
    handles = handles.map((h, i): Handle => {
      const hook = i === 0 && !!app.handle;
      const n = app.handle ? i : i + 1;
      const file = route.mwFiles?.[n - 1];
      return (c, next) => span(t, hook ? "hooks" : `middleware-${n}`, hook ? "app/hooks.ts" : file ? file : `+middleware.ts (no. ${n})`, () => h(c, next));
    });
  }
  const go = () => (handles.length ? hooked(app, route, ctx, handles, () => runRoute(app, route, ctx)) : runRoute(app, route, ctx));
  // `export const cache` (cache.ts): the page from memory while it is fresh.
  const cache = !route.api && ctx.method === "GET" ? cacheOf(route) : null;
  if (cache) {
    if (t) t.cache = "miss";
    return cached(ctx, cache, go);
  }
  const r = go();
  // A form action that went through: the page it changed is rendered again next time.
  if (ctx.method === "POST" && route.actions) {
    const drop = (x: Result) => void (x.status < 400 && invalidate(ctx.path));
    if (r instanceof Promise) r.then(drop, () => {});
    else drop(r);
  }
  return r;
}

/**
 * app/hooks.ts, then each `+middleware.ts` down to the route, around a request;
 * what they throw is answered like a load's error.
 */
async function hooked(app: App, route: Route | null, ctx: Ctx, handles: Handle[], next: () => Result | Promise<Result>): Promise<Result> {
  try {
    const r = await sequence(...handles)(ctx, async () => next());
    return r instanceof Response ? toResult(r) : r;
  } catch (e) {
    return finish(ctx, await caught(app, route, ctx, e));
  }
}

function runRoute(app: App, route: Route, ctx: Ctx): Result | Promise<Result> {
  let r: Result | Promise<Result>;
  try {
    if (route.api) {
      const fn = route.api[ctx.method] ?? (ctx.method === "HEAD" ? route.api.GET : undefined);
      if (!fn) return notAllowed;
      const t = traceOf(ctx);
      if (!t) {
        // No trace (production): one step from the handler's value to the response.
        const v = fn(ctx);
        if (v instanceof Promise) {
          const fail = (e: unknown) => then(caught(app, route, ctx, e), (x) => finish(ctx, x));
          return v.then((x) => {
            try {
              return finish(ctx, toResult(x));
            } catch (e) {
              return fail(e);
            }
          }, fail);
        }
        return finish(ctx, toResult(v));
      }
      r = then(span(t, `api-${ctx.method}`, `${ctx.method} handler`, () => fn(ctx)), toResult);
    } else if (ctx.method === "GET" || ctx.method === "HEAD") {
      const loaded = loadAll(route.layoutLoads ?? [], route.load, ctx);
      // A load still running: the Node adapter sends 103 Early Hints meanwhile.
      if (loaded instanceof Promise) (ctx as { loading?: boolean }).loading = true;
      r = then(loaded, (p) => renderPage(app, route, ctx, p));
    } else if (ctx.method === "POST" && route.actions) {
      r = act(app, route, ctx);
    } else {
      return pageNotAllowed(route);
    }
    if (r instanceof Promise) r = r.catch((e) => caught(app, route, ctx, e));
  } catch (e) {
    r = caught(app, route, ctx, e);
  }
  return r instanceof Promise ? r.then((x) => finish(ctx, x)) : finish(ctx, r);
}

/** No route for the path: routes/+error.wf with 404, or plain text. */
export function missing(app: App, ctx: Ctx): Result | Promise<Result> {
  // `wingfold kit dev`: the server's timeline, for the debug panel (trace.ts).
  if (app.dev && ctx.path === "/__wf_dev/timeline") return json(200, { records: timeline(Number(ctx.query.get("since") ?? 0)) });
  // app/wf.json "proxy": a path the app has no route for, under a proxied prefix.
  if (app.proxy) {
    for (const p of app.proxy) {
      if (ctx.path === p.prefix || ctx.path.startsWith(p.prefix + "/")) {
        // The same check as for the app's own routes. The server behind sees this server as the
        // one asking, so it is told the request passed it (sec-fetch-site: same-origin).
        if (app.csrf !== false && crossSite(ctx, app.csrf?.allow)) return crossSiteRefused();
        return forward(ctx, p.target());
      }
    }
  }
  const page = () => {
    const r = renderError(app, app.notFound, ctx, 404, REASONS[404]);
    return r instanceof Promise ? r.then((x) => finish(ctx, x)) : finish(ctx, r);
  };
  return app.handle ? hooked(app, null, ctx, [app.handle], page) : page();
}

// Headers that belong to one connection, not to the request or the response.
const HOP = ["connection", "keep-alive", "proxy-connection", "transfer-encoding", "upgrade", "te", "trailer", "host"];

/**
 * Sends the request on to `base` (app/wf.json "proxy") and answers with what comes back.
 * The path and query stay the same; `x-forwarded-*` say who asked.
 */
async function forward(ctx: Ctx, base: string): Promise<Result> {
  const req = ctx.request;
  const query = ctx.query.toString();
  const url = new URL(base.replace(/\/$/, "") + ctx.path + (query ? "?" + query : ""));
  const headers = new Headers(req.headers);
  for (const h of HOP) headers.delete(h);
  const host = req.headers.get("host");
  if (host) headers.set("x-forwarded-host", host);
  headers.set("x-forwarded-proto", new URL(req.url).protocol.replace(":", ""));
  if (ctx.ip) headers.set("x-forwarded-for", ctx.ip);
  headers.set("sec-fetch-site", "same-origin");
  const body = ctx.method === "GET" || ctx.method === "HEAD" ? undefined : await req.arrayBuffer();
  let res: Response;
  try {
    res = await fetch(url, { method: ctx.method, headers, body, redirect: "manual" });
  } catch (e) {
    console.error(`proxy: ${url.origin} did not answer (${(e as Error).message})`);
    return { status: 502, type: TEXT, body: "Bad Gateway" };
  }
  // fetch has already decoded the body: its length and encoding no longer apply.
  const out = new Headers(res.headers);
  for (const h of [...HOP, "content-encoding", "content-length"]) out.delete(h);
  return { status: res.status, type: "", body: null, response: new Response(ctx.method === "HEAD" ? null : res.body, { status: res.status, statusText: res.statusText, headers: out }) };
}

export function failure(e: unknown): Result {
  console.error(e);
  return { status: 500, type: TEXT, body: "Internal Server Error" };
}

const TYPES: Record<string, string> = {
  js: "text/javascript; charset=utf-8",
  css: "text/css; charset=utf-8",
  wasm: "application/wasm",
  json: JSON_TYPE,
  html: HTML,
  svg: "image/svg+xml",
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  avif: "image/avif",
  ico: "image/x-icon",
  txt: TEXT,
  xml: "application/xml",
  map: JSON_TYPE,
  woff2: "font/woff2",
  woff: "font/woff",
  pdf: "application/pdf",
  mp4: "video/mp4",
  webm: "video/webm",
};

/** Client files are content-hashed (`name.0123456789.js`): a new build means new names, so they never change. */
export const IMMUTABLE = "public, max-age=31536000, immutable";

// ------------------------------------------------------------------ files

/**
 * The files a path may be served from, under `app.files`: `/about` →
 * `about`, `about.html`, `about/index.html`; null for paths that leave it.
 */
export function filePaths(path: string): string[] | null {
  let rel: string;
  try {
    rel = decodeURIComponent(path).slice(1);
  } catch {
    return null;
  }
  if (rel === "") return ["index.html"];
  const segs = rel.split("/");
  if (rel.endsWith("/")) segs.pop();
  // Not: `..`, hidden files (`.assetsignore`), Wingfold's own (`_wf`, `_headers`).
  if (segs.some((s) => s === "" || s.startsWith(".") || s.includes("\\")) || ["_wf", "_headers", "_redirects"].includes(segs[0])) return null;
  const r = segs.join("/");
  return rel.endsWith("/") ? [r + "/index.html"] : [r, r + ".html", r + "/index.html"];
}

/** Where a prerendered page is written (and read): `/` → `index.html`, `/a/b` → `a/b.html`. */
export const pageFile = (path: string) => (path === "/" ? "index.html" : decodeURIComponent(path).slice(1) + ".html");

/** Its page data, for in-app navigation: `/` → `__data.json`, `/a/b` → `a/b/__data.json`. */
export const dataFile = (path: string) => (path === "/" ? "" : decodeURIComponent(path).slice(1) + "/") + "__data.json";

/** A GET of a prerendered page itself (no query, not a data request): served from its file. */
export const fromFile = (route: Route, method: string, search: string, header: (n: string) => string | undefined) =>
  route.prerender === true && (method === "GET" || method === "HEAD") && search === "" && header("x-wf-data") === undefined;

const COMPRESSIBLE = /\.(js|css|html|json|svg|wasm|txt|xml|map)$/;
const files = new Map<string, Promise<Result | null>>();

/**
 * The first of `rels` that exists under `base`, read with `read` (null if
 * missing) and kept in memory. Where the build wrote `.br` / `.gz` next to it
 * and the client accepts them, that is sent instead (with Content-Encoding).
 */
export function serveFile(read: (url: URL) => Promise<Uint8Array | null>, base: string, rels: string[], accept: string | undefined, types?: string): Promise<Result | null> {
  const enc = accept?.includes("br") ? "br" : accept?.includes("gzip") ? "gzip" : "";
  // An optimized image (`/_wf/img/….webp`): its AVIF copy when the browser takes AVIF.
  const img = rels.length === 1 && rels[0].startsWith("img/") && rels[0].endsWith(".webp");
  if (img && types?.includes("image/avif")) rels = [rels[0].slice(0, -5) + ".avif", rels[0]];
  const key = base + "\0" + rels.join("\0") + "\0" + enc;
  let hit = files.get(key);
  if (!hit) {
    hit = (async () => {
      for (const rel of rels) {
        const body = await read(new URL(rel, base));
        if (!body) continue;
        const headers: Record<string, string> = {};
        if (isHashed(rel)) headers["cache-control"] = IMMUTABLE;
        if (img) headers.vary = "accept";
        let out = body;
        if (COMPRESSIBLE.test(rel)) {
          headers.vary = "accept-encoding";
          const z = enc && (await read(new URL(rel + (enc === "br" ? ".br" : ".gz"), base)));
          if (z) {
            out = z;
            headers["content-encoding"] = enc;
          }
        }
        return { status: 200, type: assetType(rel), body: out, headers };
      }
      return null;
    })();
    files.set(key, hit);
  }
  return hit;
}

// ------------------------------------------------------------- prerender

class StaticCtx extends BaseCtx {
  readonly query = new URLSearchParams();
  readonly path: string;
  readonly params: Record<string, string>;
  private data: boolean;
  constructor(path: string, params: Record<string, string>, data: boolean) {
    super();
    this.path = path;
    this.params = params;
    this.data = data;
  }
  get method() {
    return "GET";
  }
  header(name: string) {
    return name === "x-wf-data" && this.data ? "1" : name === "host" ? "localhost" : undefined;
  }
  text() {
    return Promise.resolve("");
  }
  get request() {
    return new Request("http://localhost" + this.path);
  }
}

/** Every promise in the data awaited (at any depth): a prerendered page has its values in place. */
async function settled(v: unknown): Promise<unknown> {
  if (v instanceof Promise) return settled(await v);
  if (Array.isArray(v)) return Promise.all(v.map(settled));
  if (v && typeof v === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(v))) {
    const out: Record<string, unknown> = {};
    for (const [k, x] of Object.entries(v)) out[k] = await settled(x);
    return out;
  }
  return v;
}

/**
 * A page as files (build time): its HTML and its page data, with the loads'
 * promises awaited. Anything but a 200 is an error (a redirect, `error()`).
 */
export async function prerender(app: App, route: Route, path: string, params: Record<string, string>): Promise<{ html: string; data: string }> {
  const wait = (h: Handler | undefined) => h && ((c: Ctx) => settled(h(c)));
  const r: Route = { ...route, load: wait(route.load), layoutLoads: route.layoutLoads?.map(wait) };
  const out: string[] = [];
  for (const data of [false, true]) {
    const res = await run(app, r, new StaticCtx(path, params, data));
    if (res.status !== 200) throw new Error(`${path}: ${res.status}${res.headers?.location ? " → " + res.headers.location : ""} ${typeof res.body === "string" ? res.body.slice(0, 200) : ""}`);
    if (res.cookies?.length) throw new Error(`${path}: a prerendered page cannot set cookies`);
    let body = typeof res.body === "string" ? res.body : "";
    for await (const c of res.chunks ?? []) body += c;
    out.push(body);
  }
  return { html: out[0], data: out[1] };
}
export const isHashed = (path: string) => /\.[0-9a-f]{10}\.(js|wasm|css|webp|avif)$/.test(path);

export function assetType(path: string): string {
  return TYPES[path.slice(path.lastIndexOf(".") + 1)] ?? "application/octet-stream";
}

/** `/_wf/a/b.js` → `a/b.js`, or null for anything that leaves the directory. */
export function assetPath(path: string): string | null {
  let rel: string;
  try {
    rel = decodeURIComponent(path.slice("/_wf/".length));
  } catch {
    return null;
  }
  return rel.split("/").some((s) => s === ".." || s === "" || s.includes("\\")) ? null : rel;
}
