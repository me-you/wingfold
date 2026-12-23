// Ready-made middleware. Each is a `Handle`: use it in app/hooks.ts,
// a +middleware.ts, `sequence(…)`, or `endpoint({ use: […] })`.
//
//   // app/hooks.ts
//   export const handle = sequence(logger(), securityHeaders(), csrf());
//   // app/routes/api/+middleware.ts
//   export const handle = sequence(cors({ origin: ["https://example.com"] }), rateLimit({ max: 100 }), bodyLimit({ max: 64 * 1024 }));

import type { Ctx, Handle, Result } from "./core.ts";

/** Adds headers to a result (a Response's own headers too); `overwrite`: replace ones already there. */
export function withHeaders(r: Result, headers: Record<string, string>, overwrite = true): Result {
  if (r.response) {
    try {
      for (const [k, v] of Object.entries(headers)) if (overwrite || !r.response.headers.has(k)) r.response.headers.set(k, v);
      return r;
    } catch {
      // Immutable headers (a fetched Response): a copy.
      const res = new Response(r.response.body, r.response);
      for (const [k, v] of Object.entries(headers)) if (overwrite || !res.headers.has(k)) res.headers.set(k, v);
      return { ...r, response: res };
    }
  }
  const lower = new Set(Object.keys(r.headers ?? {}).map((k) => k.toLowerCase()));
  const add = overwrite ? headers : Object.fromEntries(Object.entries(headers).filter(([k]) => !lower.has(k.toLowerCase())));
  return { ...r, headers: { ...r.headers, ...add } };
}

const text = (status: number, body: string, headers: Record<string, string> = {}): Result => ({ status, type: "text/plain; charset=utf-8", body, headers });

// ------------------------------------------------------------------ cors

export interface CorsOptions {
  /** Allowed origins: `"*"` (default), a list, or a test. */
  origin?: "*" | string[] | ((origin: string) => boolean);
  methods?: string[];
  /** Request headers allowed (default: whatever the preflight asks for). */
  headers?: string[];
  /** Response headers the page may read. */
  expose?: string[];
  /** Cookies / auth: needs a list or a test for `origin`, not `"*"`. */
  credentials?: boolean;
  /** Seconds a browser may keep the preflight's answer (default 600). */
  maxAge?: number;
}

/** Cross-origin requests: answers preflights (`OPTIONS`) and adds `Access-Control-*`. */
export function cors(o: CorsOptions = {}): Handle {
  const origin = o.origin ?? "*";
  if (o.credentials && origin === "*") throw new Error("cors: credentials need a list of origins or a function (\"*\" cannot be used)");
  const allowed = (from: string | undefined): string | null => {
    if (origin === "*") return "*";
    if (!from) return null;
    if (Array.isArray(origin)) return origin.includes(from) ? from : null;
    return origin(from) ? from : null;
  };
  return async (ctx, next) => {
    const from = ctx.header("origin");
    const allow = allowed(from);
    const base: Record<string, string> = {};
    if (allow) base["access-control-allow-origin"] = allow;
    if (origin !== "*") base.vary = "origin";
    if (allow && o.credentials) base["access-control-allow-credentials"] = "true";
    // A preflight: answered here.
    if (ctx.method === "OPTIONS" && ctx.header("access-control-request-method")) {
      if (!allow) return text(403, "Forbidden: origin");
      const h = { ...base };
      h["access-control-allow-methods"] = (o.methods ?? ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"]).join(", ");
      const asked = ctx.header("access-control-request-headers");
      const hs = o.headers?.join(", ") ?? asked;
      if (hs) h["access-control-allow-headers"] = hs;
      h["access-control-max-age"] = String(o.maxAge ?? 600);
      if (!o.headers && asked) h.vary = (h.vary ? h.vary + ", " : "") + "access-control-request-headers";
      return { status: 204, type: "", body: null, headers: h };
    }
    const r = await next();
    if (allow && o.expose?.length) base["access-control-expose-headers"] = o.expose.join(", ");
    return withHeaders(r, base);
  };
}

// ------------------------------------------------------------- rateLimit

export interface RateLimitOptions {
  /** Requests allowed per window (default 60). */
  max?: number;
  /** Window in milliseconds (default 60 000). */
  window?: number;
  /**
   * Who is counted: by default the client's address (`ctx.ip`). Behind a proxy
   * that is the proxy's: give the real one, e.g.
   * `(ctx) => ctx.header("x-forwarded-for")?.split(",")[0].trim()` (only if your proxy sets it).
   */
  key?: (ctx: Ctx) => string | undefined;
}

/**
 * At most `max` requests per `window` for each client (fixed windows), else
 * 429 with `Retry-After`. Counts are kept in this process's memory: several
 * processes or Workers isolates each count on their own.
 */
export function rateLimit(o: RateLimitOptions = {}): Handle {
  const max = o.max ?? 60;
  const windowMs = o.window ?? 60_000;
  const key = o.key ?? ((ctx: Ctx) => ctx.ip);
  const counts = new Map<string, { n: number; reset: number }>();
  let sweep = 0;
  return async (ctx, next) => {
    const now = Date.now();
    if (now > sweep) {
      for (const [k, c] of counts) if (c.reset <= now) counts.delete(k);
      sweep = now + windowMs;
    }
    const k = key(ctx) ?? "?";
    let c = counts.get(k);
    if (!c || c.reset <= now) counts.set(k, (c = { n: 0, reset: now + windowMs }));
    c.n++;
    const secs = Math.max(1, Math.ceil((c.reset - now) / 1000));
    const h = { "ratelimit-limit": String(max), "ratelimit-remaining": String(Math.max(0, max - c.n)), "ratelimit-reset": String(secs) };
    if (c.n > max) return text(429, "Too Many Requests", { ...h, "retry-after": String(secs) });
    return withHeaders(await next(), h);
  };
}

// ------------------------------------------------------------------ csrf

export interface CsrfOptions {
  /** Other origins allowed to post forms here (`https://login.example.com`). */
  allow?: string[];
}

const FORM_TYPES = ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];

/**
 * Form posts (and other bodies a page on another site could send without
 * CORS) only from this origin: their `Origin` must be the server's own, else 403.
 * Requests with `Sec-Fetch-Site: same-origin` pass.
 */
export function csrf(o: CsrfOptions = {}): Handle {
  return (ctx, next) => (crossSite(ctx, o.allow) ? crossSiteRefused() : next());
}

/**
 * A request another site's page could send without CORS (a form post, a
 * `text/plain` body) whose `Origin` is not this server's (or one of `allow`).
 * Kit refuses these for every route unless `"csrf": false` in app/wf.json.
 */
export function crossSite(ctx: Ctx, allow?: string[]): boolean {
  const m = ctx.method;
  if (m === "GET" || m === "HEAD" || m === "OPTIONS") return false;
  const ct = ctx.header("content-type");
  if (ct) {
    // JSON (the usual API body) is never a form type: no need to take the value apart.
    if (ct.startsWith("application/json")) return false;
    const semi = ct.indexOf(";");
    const type = (semi < 0 ? ct : ct.slice(0, semi)).trim().toLowerCase();
    if (type && !FORM_TYPES.includes(type)) return false;
  }
  if (ctx.header("sec-fetch-site") === "same-origin") return false;
  const from = ctx.header("origin");
  const host = ctx.header("host");
  if (!from) return true;
  return !((host && (from === `https://${host}` || from === `http://${host}`)) || allow?.includes(from));
}

export const crossSiteRefused = (): Result => text(403, "Forbidden: cross-site form post");

// -------------------------------------------------------- securityHeaders

export interface SecurityHeadersOptions {
  /** `Strict-Transport-Security` (HTTPS only sites): true = 180 days with subdomains. */
  hsts?: boolean | string;
  /** `X-Frame-Options` (default `SAMEORIGIN`; `false` to leave out). */
  frame?: "DENY" | "SAMEORIGIN" | false;
  /** `Content-Security-Policy`, as you write it (none by default). */
  csp?: string;
  /** `Referrer-Policy` (default `strict-origin-when-cross-origin`). */
  referrer?: string;
  /** `Permissions-Policy` (default: camera, microphone, geolocation off). */
  permissions?: string | false;
}

/** Common security headers; ones a handler already set stay. */
export function securityHeaders(o: SecurityHeadersOptions = {}): Handle {
  const h: Record<string, string> = {
    "x-content-type-options": "nosniff",
    "referrer-policy": o.referrer ?? "strict-origin-when-cross-origin",
    "cross-origin-opener-policy": "same-origin",
  };
  if (o.frame !== false) h["x-frame-options"] = o.frame ?? "SAMEORIGIN";
  if (o.permissions !== false) h["permissions-policy"] = o.permissions ?? "camera=(), microphone=(), geolocation=()";
  if (o.hsts) h["strict-transport-security"] = o.hsts === true ? "max-age=15552000; includeSubDomains" : o.hsts;
  if (o.csp) h["content-security-policy"] = o.csp;
  return async (_ctx, next) => withHeaders(await next(), h, false);
}

// ---------------------------------------------------------------- logger

/** One line per request: `GET /users/1 200 3.2ms`. */
export function logger(log: (line: string) => void = console.log): Handle {
  return async (ctx, next) => {
    const t = performance.now();
    let status = 500;
    try {
      const r = await next();
      status = r.response?.status ?? r.status;
      return r;
    } finally {
      log(`${ctx.method} ${ctx.path} ${status} ${(performance.now() - t).toFixed(1)}ms`);
    }
  };
}

// ------------------------------------------------------------- bodyLimit

/**
 * Bodies of at most `max` bytes (by `Content-Length`), else 413. A body
 * without `Content-Length` (chunked) is refused with 411 unless `chunked: true`
 * (it could not be measured before it is read).
 */
export function bodyLimit(o: { max: number; chunked?: boolean }): Handle {
  return (ctx, next) => {
    const m = ctx.method;
    if (m === "GET" || m === "HEAD" || m === "OPTIONS") return next();
    const len = ctx.header("content-length");
    if (len === undefined) {
      if (ctx.header("transfer-encoding") && !o.chunked) return text(411, "Length Required");
      return next();
    }
    if (Number(len) > o.max) return text(413, "Payload Too Large");
    return next();
  };
}
