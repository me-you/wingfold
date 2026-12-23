// Deno: Deno.serve with a fetch handler over the generated matcher; client
// files (/_wf/...) read with Deno.readFile and kept in memory once read.

import { type App, type Ctx, type Result, type Route, BaseCtx, assetPath, failure, filePaths, fromFile, missing, notFound, pageFile, prepare, run, serveFile } from "./core.ts";
import { accept as acceptSocket, wantsSocket } from "./socket.ts";

interface DenoSocket {
  binaryType: string;
  send(d: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  onopen: (() => void) | null;
  onmessage: ((e: { data: string | ArrayBuffer }) => void) | null;
  onclose: ((e: { code: number; reason: string }) => void) | null;
}

declare const Deno: {
  upgradeWebSocket(req: Request): { socket: DenoSocket; response: Response };
  serve(opts: { port?: number; hostname?: string; onListen?: (a: { port: number }) => void }, handler: (req: Request) => Response | Promise<Response>): unknown;
  readFile(path: URL): Promise<Uint8Array>;
};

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

class DenoCtx extends BaseCtx {
  get ip() {
    return addrs.get(this.req);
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

const read = (u: URL) => Deno.readFile(u).catch(() => null);

/** A WebSocket request: accepted, or the answer instead. */
async function upgrade(app: App, route: Route, req: Request, ctx: Ctx): Promise<Response> {
  const r = await acceptSocket(app, route, ctx);
  if (!("open" in r)) return send(r);
  const { socket, response } = Deno.upgradeWebSocket(req);
  socket.binaryType = "arraybuffer";
  socket.onopen = () => r.open({ send: (d) => socket.send(d), close: (code, reason) => socket.close(code, reason) });
  socket.onmessage = (e) => r.message(typeof e.data === "string" ? e.data : new Uint8Array(e.data));
  socket.onclose = (e) => r.close(e.code, e.reason);
  return response;
}

/** Request → the client's address (from Deno.serve's connection info). */
const addrs = new WeakMap<Request, string>();

export function serve(app: App, opts: { port?: number; hostname?: string; onListen?: (a: { port: number }) => void } = {}) {
  prepare(app);
  // Read once: in the generated app they are getters that build a URL on every read.
  const files = app.files;
  const assets = app.assets;
  return Deno.serve({ port: opts.port ?? 3000, hostname: opts.hostname, onListen: opts.onListen }, (req, info) => {
    const addr = (info?.remoteAddr as { hostname?: string } | undefined)?.hostname;
    if (addr) addrs.set(req, addr);
    const u = req.url;
    const s = u.indexOf("/", u.indexOf("//") + 2);
    const q = u.indexOf("?", s);
    const path = q < 0 ? u.slice(s) : u.slice(s, q);
    const search = q < 0 ? "" : u.slice(q + 1);
    const accept = req.headers.get("accept-encoding") ?? undefined;
    const m = app.match(path);
    if (m === null) {
      if (path.startsWith("/_wf/")) {
        const rel = assetPath(path);
        return send(rel ? serveFile(read, assets, [rel], accept, req.headers.get("accept") ?? undefined).then((x) => x ?? notFound) : notFound);
      }
      // A file of its own (app/static, a prerendered page), else the 404 page.
      const rels = files && (req.method === "GET" || req.method === "HEAD") ? filePaths(path) : null;
      const miss = () => missing(app, new DenoCtx(req, path, search, {}));
      return send(rels ? serveFile(read, files!, rels, accept).then((x) => x ?? miss()) : miss());
    }
    try {
      const route = app.routes[m[0]];
      const ctx = new DenoCtx(req, path, search, m[1]);
      if (route.socket && wantsSocket((n) => req.headers.get(n) ?? undefined)) return upgrade(app, route, req, ctx);
      if (route.prerender === true && files && fromFile(route, req.method, search, (n) => req.headers.get(n) ?? undefined)) {
        return send(serveFile(read, files, [pageFile(path)], accept).then((x) => x ?? run(app, route, ctx)));
      }
      return send(run(app, route, ctx));
    } catch (e) {
      return send(failure(e));
    }
  });
}
