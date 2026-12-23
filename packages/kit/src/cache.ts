// Page cache: a page rendered once is served again from memory for a while.
//
//   // +page.ts (or +layout.ts: every page under it)
//   export const cache = 60;                                    // seconds
//   export const cache = { maxAge: 60, staleWhileRevalidate: 600, vary: ["accept-language"] };
//
// - Fresh (younger than maxAge): served as it is, without `load` or rendering.
// - Stale (within staleWhileRevalidate after that): served as it is, and
//   rendered again in the background for the next requests.
// - Only GET (the HTML and the data for in-app navigation, each by path and
//   query), only 200, and never a visitor's own page: a response that sets
//   cookies, or that read the cookies (in `load`, hooks.ts, a middleware) of a
//   request that had some, is not kept. One that read them when there were
//   none (a first visit, a visitor not signed in) is kept for requests without
//   cookies only: a signed-in visitor still gets their own page.
// - `Cache-Control: public, max-age=0, s-maxage=…, stale-while-revalidate=…`
//   on what may be kept, so a CDN in front keeps it too (the browser asks
//   again) — not on pages that read cookies (a CDN would not tell visitors apart).
// - `invalidate(path)` drops pages (after a change in the data, say); a form
//   action that succeeds drops its own page.
//
// Kept in the server process's memory (each process / Workers isolate has
// its own), at most 1000 pages (the least recently used go first).

import type { Ctx, HeadModule, Result, Route } from "./core.ts";

export interface CacheOptions {
  /** Seconds a page is served without rendering it again. */
  maxAge: number;
  /** Seconds after that it is still served while being rendered again. */
  staleWhileRevalidate?: number;
  /** Request headers the page depends on (each value is cached apart). */
  vary?: string[];
}

/** `export const cache` in +page.ts / +layout.ts. */
export type PageCache = number | false | CacheOptions;

interface Entry {
  path: string;
  result: Result;
  at: number;
  /** Made while reading cookies (there were none): only for requests without cookies. */
  cookieless: boolean;
  refreshing?: boolean;
}

const MAX = 1000;
const entries = new Map<string, Entry>();

/** The route's setting: the page's, else the nearest layout's. */
export function cacheOf(route: Route): CacheOptions | null {
  type WithCache = HeadModule & { cache?: PageCache };
  let c = (route.mod as WithCache | undefined)?.cache;
  for (let i = (route.layoutMods?.length ?? 0) - 1; c === undefined && i >= 0; i--) c = (route.layoutMods![i] as WithCache | undefined)?.cache;
  if (c === undefined || c === false || c === 0) return null;
  return typeof c === "number" ? { maxAge: c } : c;
}

/** Drops cached pages: one path (`/todos`), the paths `match` says yes to, or all. Returns how many. */
export function invalidate(path?: string | ((path: string) => boolean)): number {
  let n = 0;
  for (const [k, e] of entries) {
    if (path === undefined || (typeof path === "string" ? e.path === path : path(e.path))) {
      entries.delete(k);
      n++;
    }
  }
  return n;
}

function keyOf(ctx: Ctx, o: CacheOptions): string {
  const q = [...ctx.query].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  let k = (ctx.header("x-wf-data") === undefined ? "H" : "D") + ctx.path + "?" + new URLSearchParams(q);
  for (const h of o.vary ?? []) k += "\0" + (ctx.header(h) ?? "");
  return k;
}

const readCookies = (ctx: Ctx) => !!(ctx as { readCookies?: boolean }).readCookies;
const hasCookies = (ctx: Ctx) => !!ctx.header("cookie");
const keepable = (r: Result, ctx: Ctx) => r.status === 200 && !r.response && !r.cookies?.length && !(readCookies(ctx) && hasCookies(ctx));

function control(o: CacheOptions): string {
  return `public, max-age=0, s-maxage=${o.maxAge}` + (o.staleWhileRevalidate ? `, stale-while-revalidate=${o.staleWhileRevalidate}` : "");
}

function put(key: string, ctx: Ctx, r: Result): void {
  entries.delete(key);
  entries.set(key, { path: ctx.path, result: r, at: Date.now(), cookieless: readCookies(ctx) });
  if (entries.size > MAX) entries.delete(entries.keys().next().value!);
}

/** A streamed page: passed on as it comes, and kept whole once it has ended. */
function keepStreamed(key: string, ctx: Ctx, r: Result): Result {
  const chunks = r.chunks!;
  const parts: string[] = [typeof r.body === "string" ? r.body : ""];
  return {
    ...r,
    chunks: (async function* () {
      for await (const c of chunks) {
        parts.push(c);
        yield c;
      }
      put(key, ctx, { ...r, chunks: undefined, body: parts.join("") });
    })(),
  };
}

async function settle(r: Result): Promise<Result> {
  if (!r.chunks) return r;
  let body = typeof r.body === "string" ? r.body : "";
  for await (const c of r.chunks) body += c;
  return { ...r, chunks: undefined, body };
}

/** A CDN may keep it too, unless it depends on cookies (a CDN would not tell visitors apart). */
function withControl(r: Result, o: CacheOptions, ctx: Ctx): Result {
  if (r.headers?.["cache-control"] || readCookies(ctx)) return r;
  return { ...r, headers: { ...r.headers, "cache-control": control(o) } };
}

/** A GET of a page with `cache`: from memory, or rendered (and kept when it may be). */
export function cached(ctx: Ctx, o: CacheOptions, render: () => Result | Promise<Result>): Result | Promise<Result> {
  const key = keyOf(ctx, o);
  const e = entries.get(key);
  // Kept for visitors without cookies: this one has some, so it gets its own page.
  if (e?.cookieless && hasCookies(ctx)) return render();
  if (e) {
    const age = (Date.now() - e.at) / 1000;
    const stale = age >= o.maxAge;
    if (!stale || age < o.maxAge + (o.staleWhileRevalidate ?? 0)) {
      // Most recently used last (the oldest go first when full).
      entries.delete(key);
      entries.set(key, e);
      if (stale && !e.refreshing) {
        e.refreshing = true;
        Promise.resolve()
          .then(render)
          .then(settle)
          .then(
            (r) => (keepable(r, ctx) ? put(key, ctx, withControl(r, o, ctx)) : entries.delete(key)),
            () => entries.delete(key),
          )
          .finally(() => (e.refreshing = false));
      }
      return { ...e.result, headers: { ...e.result.headers, age: String(Math.floor(age)), "x-wf-cache": stale ? "stale" : "hit" } };
    }
    entries.delete(key);
  }
  const done = (r: Result): Result => {
    if (!keepable(r, ctx)) return r;
    const out = withControl(r, o, ctx);
    if (out.chunks) return keepStreamed(key, ctx, out);
    put(key, ctx, out);
    return out;
  };
  const r = render();
  return r instanceof Promise ? r.then(done) : done(r);
}
