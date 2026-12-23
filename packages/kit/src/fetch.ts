// The web-standard handler: `fetch(Request) → Response`, used by the Workers
// adapter and by the testing helpers (@wingfold/kit/test), which call a built app
// in the same process without a server.

import { type App, type Ctx, type Result, type Route, BaseCtx, failure, missing, prepare, run } from "./core.ts";
import { wantsSocket } from "./socket.ts";

/** How the platform answers a WebSocket request (Workers: a WebSocketPair). */
export type Upgrade = (app: App, route: Route, ctx: Ctx) => Promise<Response>;

const headers: Record<string, { "content-type": string }> = {};

/** A streamed page: the start at once, the rest as it comes. */
function streamed(r: Result, chunks: AsyncIterable<string>): Response {
  const enc = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    async start(c) {
      if (typeof r.body === "string") c.enqueue(enc.encode(r.body));
      for await (const s of chunks) if (s) c.enqueue(enc.encode(s));
      c.close();
    },
  });
  const h = new Headers({ "content-type": r.type, ...r.headers });
  for (const c of r.cookies ?? []) h.append("set-cookie", c);
  return new Response(body, { status: r.status, headers: h });
}

export function send(r: Result | Promise<Result>): Response | Promise<Response> {
  if (r instanceof Promise) return r.then(send, (e) => send(failure(e)));
  if (r.response) return r.response;
  if (r.chunks) return streamed(r, r.chunks);
  const h = r.headers ? { "content-type": r.type, ...r.headers } : (headers[r.type] ??= { "content-type": r.type });
  if (r.cookies) {
    const all = new Headers(h);
    for (const c of r.cookies) all.append("set-cookie", c);
    return new Response(r.body as BodyInit | null, { status: r.status, headers: all });
  }
  return new Response(r.body as BodyInit | null, { status: r.status, headers: h });
}

export class FetchCtx extends BaseCtx {
  get ip() {
    // Cloudflare, Netlify, then the first proxy hop.
    const h = this.req.headers;
    return h.get("cf-connecting-ip") ?? h.get("x-nf-client-connection-ip") ?? h.get("x-forwarded-for")?.split(",")[0].trim() ?? undefined;
  }
  req: Request;
  path: string;
  params: Record<string, string>;
  #search: string;
  #query: URLSearchParams | undefined;
  constructor(req: Request, path: string, search: string, params: Record<string, string>) {
    super();
    this.req = req;
    this.path = path;
    this.#search = search;
    this.params = params;
  }
  get method() {
    return this.req.method;
  }
  get query() {
    return (this.#query ??= new URLSearchParams(this.#search));
  }
  header(name: string) {
    return this.req.headers.get(name) ?? undefined;
  }
  text() {
    return this.req.text();
  }
  override json() {
    return this.req.json();
  }
  get request() {
    return this.req;
  }
}

export function handler(app: App, upgrade?: Upgrade) {
  prepare(app);
  return {
    fetch(req: Request, env?: Record<string, unknown>): Response | Promise<Response> {
      // The bindings (vars, secrets) for app/$env.server.ts: the same for every request.
      if (env) (globalThis as { __wf_env?: Record<string, unknown> }).__wf_env ??= env;
      const u = req.url;
      const s = u.indexOf("/", u.indexOf("//") + 2);
      const q = u.indexOf("?", s);
      const path = q < 0 ? u.slice(s) : u.slice(s, q);
      const m = app.match(path);
      if (m === null) return send(missing(app, new FetchCtx(req, path, q < 0 ? "" : u.slice(q + 1), {})));
      try {
        const route = app.routes[m[0]];
        const ctx = new FetchCtx(req, path, q < 0 ? "" : u.slice(q + 1), m[1]);
        if (upgrade && route.socket && wantsSocket((n) => req.headers.get(n) ?? undefined)) return upgrade(app, route, ctx);
        return send(run(app, route, ctx));
      } catch (e) {
        return send(failure(e));
      }
    },
  };
}
