// Bun: routes go to Bun.serve's own router (matched natively, in Zig), each
// handler builds the Response directly.

import { type App, type Result, type Route, BaseCtx, assetPath, failure, filePaths, fromFile, missing, notAllowed, notFound, pageFile, prepare, run, serveFile } from "./core.ts";
import { type Conn, accept, wantsSocket } from "./socket.ts";

declare const Bun: any;

const EMPTY: Record<string, string> = {};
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

function send(r: Result | Promise<Result>): Response | Promise<Response> {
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

class BunCtx extends BaseCtx {
  /** Set by `serve`: Bun's server (for the client's address). */
  static server: { requestIP(req: Request): { address: string } | null } | undefined;
  get ip() {
    return BunCtx.server?.requestIP(this.req)?.address;
  }
  req: Request;
  params: Record<string, string>;
  #query: URLSearchParams | undefined;
  constructor(req: Request, params: Record<string, string> | undefined) {
    super();
    this.req = req;
    this.params = params ?? EMPTY;
  }
  get method() {
    return this.req.method;
  }
  get path() {
    const u = this.req.url;
    const s = u.indexOf("/", u.indexOf("//") + 2);
    const q = u.indexOf("?", s);
    return q < 0 ? u.slice(s) : u.slice(s, q);
  }
  get query() {
    if (!this.#query) {
      const u = this.req.url;
      const q = u.indexOf("?");
      this.#query = new URLSearchParams(q < 0 ? "" : u.slice(q + 1));
    }
    return this.#query;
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

/** A file's bytes, or null (missing, or a directory). */
const read = async (u: URL) => {
  try {
    return new Uint8Array(await Bun.file(u).arrayBuffer());
  } catch {
    return null;
  }
};

const search = (url: string) => {
  const q = url.indexOf("?");
  return q < 0 ? "" : url.slice(q + 1);
};

const METHODS = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

interface BunServer {
  upgrade(req: Request, o: { data: Conn }): boolean;
}
interface BunSocket {
  data: Conn;
  send(d: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
}

/** A WebSocket request: accepted (Bun takes the connection over), or the answer instead. */
async function upgrade(app: App, route: Route, req: Request & { params?: Record<string, string> }, server: BunServer): Promise<Response | undefined> {
  try {
    const r = await accept(app, route, new BunCtx(req, req.params));
    if ("open" in r) return server.upgrade(req, { data: r }) ? undefined : new Response("WebSocket expected", { status: 400 });
    return send(r);
  } catch (e) {
    return send(failure(e));
  }
}

export function serve(app: App, opts: { port?: number; hostname?: string } = {}) {
  prepare(app);
  // Read once: in the generated app they are getters that build a URL on every read.
  const files = app.files;
  const assets = app.assets;
  const routes: Record<string, unknown> = {};
  for (const route of app.routes) {
    const handle = (req: Request & { params?: Record<string, string> }) => {
      try {
        const ctx = new BunCtx(req, req.params);
        // A prerendered page: its file (rendered again only if it is not there).
        if (route.prerender === true && files && fromFile(route, req.method, search(req.url), (n) => req.headers.get(n) ?? undefined)) {
          return send(serveFile(read, files, [pageFile(ctx.path)], req.headers.get("accept-encoding") ?? undefined).then((x) => x ?? run(app, route, ctx)));
        }
        return send(run(app, route, ctx));
      } catch (e) {
        return send(failure(e));
      }
    };
    if (route.socket) {
      // +socket.ts: a WebSocket when asked for one, the route's page / endpoint otherwise.
      routes[route.path] = (req: Request & { params?: Record<string, string> }, server: BunServer) => (wantsSocket((n) => req.headers.get(n) ?? undefined) ? upgrade(app, route, req, server) : handle(req));
    } else if (route.api) {
      // Per method: Bun picks the handler itself; methods the route lacks get 405 —
      // through hooks.ts / +middleware.ts when there are any (a CORS preflight is answered there).
      const byMethod: Record<string, unknown> = {};
      const wrapped = !!app.handle || !!route.mw?.length;
      for (const m of METHODS) byMethod[m] = route.api[m] || (m === "HEAD" && route.api.GET) || wrapped ? handle : () => send(notAllowed);
      routes[route.path] = byMethod;
    } else {
      routes[route.path] = handle;
    }
  }
  // app/wf.json "i18n": each route under each locale's prefix too (`/en/about`).
  if (app.i18n) {
    for (const l of app.i18n.locales) {
      if (l === app.i18n.default) continue;
      for (const route of app.routes) routes["/" + l + (route.path === "/" ? "" : route.path)] = routes[route.path];
    }
  }
  routes["/_wf/*"] = (req: Request) => {
    const rel = assetPath(new URL(req.url).pathname);
    return send(rel ? serveFile(read, assets, [rel], req.headers.get("accept-encoding") ?? undefined, req.headers.get("accept") ?? undefined).then((x) => x ?? notFound) : notFound);
  };
  const server = Bun.serve({
    port: opts.port ?? 3000,
    hostname: opts.hostname,
    routes,
    websocket: {
      open(ws: BunSocket) {
        ws.data.open({ send: (d) => ws.send(d), close: (code, reason) => ws.close(code, reason) });
      },
      message(ws: BunSocket, m: string | Uint8Array) {
        ws.data.message(typeof m === "string" ? m : new Uint8Array(m));
      },
      close(ws: BunSocket, code: number, reason: string) {
        ws.data.close(code, reason);
      },
    },
    fetch: (req: Request) => {
      // A file of its own (app/static, a prerendered page), else the 404 page.
      const ctx = new BunCtx(req, undefined);
      const rels = files && (req.method === "GET" || req.method === "HEAD") ? filePaths(ctx.path) : null;
      const miss = () => missing(app, ctx);
      return send(rels ? serveFile(read, files!, rels, req.headers.get("accept-encoding") ?? undefined).then((x) => x ?? miss()) : miss());
    },
  });
  BunCtx.server = server;
  return server;
}
