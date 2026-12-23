// Node.js: node:http directly. No Request / Response objects per request:
// the path is cut from req.url, matched by the generated matcher, and the
// result written with writeHead / end (with Content-Length, so no chunking).

import { STATUS_CODES, createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { createSecureServer } from "node:http2";
import { createHash } from "node:crypto";
import { Buffer as Bytes } from "node:buffer";
import type { Duplex } from "node:stream";
import { readFile } from "node:fs/promises";
import { type App, type Result, BaseCtx, assetPath, earlyHints, failure, filePaths, fromFile, missing, notFound, pageFile, prepare, run, serveFile } from "./core.ts";
import { type Conn, accept, wantsSocket } from "./socket.ts";

declare const Buffer: { byteLength(s: string): number; concat(c: Uint8Array[]): Uint8Array & { toString(enc: string): string } };

function write(res: ServerResponse, r: Result) {
  if (r.response) return writeResponse(res, r.response);
  if (r.chunks) return writeChunks(res, r, r.chunks);
  if (r.body == null) {
    const h: Record<string, string | string[]> = { ...r.headers };
    if (r.cookies) h["set-cookie"] = r.cookies;
    res.writeHead(r.status, h);
    res.end();
    return;
  }
  const len = typeof r.body === "string" ? Buffer.byteLength(r.body) : r.body.byteLength;
  const h: Record<string, string | number | string[]> = { "content-type": r.type, "content-length": len };
  if (r.headers) Object.assign(h, r.headers);
  if (r.cookies) h["set-cookie"] = r.cookies;
  res.writeHead(r.status, h);
  res.end(r.body);
}

/** A streamed page: the start at once, the rest as it comes (chunked). */
async function writeChunks(res: ServerResponse, r: Result, chunks: AsyncIterable<string>) {
  const h: Record<string, string | string[]> = { "content-type": r.type, ...r.headers };
  if (r.cookies) h["set-cookie"] = r.cookies;
  res.writeHead(r.status, h);
  if (r.body != null) res.write(r.body);
  for await (const c of chunks) if (c) res.write(c);
  res.end();
}

async function writeResponse(res: ServerResponse, response: Response) {
  const body = new Uint8Array(await response.arrayBuffer());
  const h: Record<string, string | string[]> = {};
  response.headers.forEach((v, k) => (h[k] = v));
  const cookies = response.headers.getSetCookie();
  if (cookies.length) h["set-cookie"] = cookies;
  h["content-length"] = String(body.byteLength);
  res.writeHead(response.status, h);
  res.end(body);
}

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((ok, fail) => {
    const chunks: Uint8Array[] = [];
    req.on("data", (c: Uint8Array) => chunks.push(c));
    req.on("end", () => ok(Buffer.concat(chunks).toString("utf8")));
    req.on("error", fail);
  });
}

class NodeCtx extends BaseCtx {
  req: IncomingMessage;
  path: string;
  params: Record<string, string>;
  #search: string;
  #query: URLSearchParams | undefined;
  constructor(req: IncomingMessage, path: string, search: string, params: Record<string, string>) {
    super();
    this.req = req;
    this.path = path;
    this.#search = search;
    this.params = params;
  }
  get method() {
    return this.req.method ?? "GET";
  }
  get ip() {
    return this.req.socket.remoteAddress;
  }
  get query() {
    return (this.#query ??= new URLSearchParams(this.#search));
  }
  header(name: string) {
    const v = this.req.headers[name.toLowerCase()];
    return Array.isArray(v) ? v.join(", ") : v;
  }
  text() {
    return readBody(this.req);
  }
  /** Built only when asked for: the slow, portable way. */
  get request(): Request {
    const host = this.header("host") ?? "localhost";
    const h = new Headers();
    for (const [k, v] of Object.entries(this.req.headers)) if (v !== undefined) h.set(k, Array.isArray(v) ? v.join(", ") : v);
    const body = this.method === "GET" || this.method === "HEAD" ? undefined : (this.req as unknown as ReadableStream);
    return new Request(`http://${host}${this.req.url}`, { method: this.method, headers: h, body, duplex: "half" } as RequestInit);
  }
}

const read = (u: URL) => readFile(u).then(
  (b) => new Uint8Array(b),
  () => null,
);

// ------------------------------------------------------------- WebSocket
//
// Node has no WebSocket server of its own: the protocol (RFC 6455) here —
// the handshake, frames (masked from the client, fragmented or not), ping /
// pong and the closing handshake. No extensions (compression).

const GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/** The largest message taken (larger: closed with 1009). */
const MAX_MESSAGE = 16 * 1024 * 1024;

/** An HTTP answer on a socket that asked to upgrade, then closed. */
function refuse(sock: Duplex, r: Result) {
  const body = r.body == null ? "" : typeof r.body === "string" ? r.body : Bytes.from(r.body).toString("utf8");
  const h: Record<string, string> = { "content-type": r.type || "text/plain; charset=utf-8", "content-length": String(Bytes.byteLength(body)), connection: "close", ...r.headers };
  sock.end(`HTTP/1.1 ${r.status} ${STATUS_CODES[r.status] ?? ""}\r\n` + Object.entries(h).map(([k, v]) => `${k}: ${v}\r\n`).join("") + "\r\n" + body);
}

function upgrade(app: App, req: IncomingMessage, sock: Duplex, head: Uint8Array) {
  const url = req.url ?? "/";
  const q = url.indexOf("?");
  const path = q < 0 ? url : url.slice(0, q);
  const m = app.match(path);
  const route = m && app.routes[m[0]];
  const key = req.headers["sec-websocket-key"];
  if (!route?.socket || !wantsSocket((n) => req.headers[n] as string | undefined)) return refuse(sock, notFound);
  if (typeof key !== "string" || req.headers["sec-websocket-version"] !== "13") return refuse(sock, { status: 400, type: "", body: "WebSocket version 13 expected" });
  accept(app, route, new NodeCtx(req, path, q < 0 ? "" : url.slice(q + 1), m![1])).then(
    (r) => {
      if (!("open" in r)) return refuse(sock, r);
      const digest = createHash("sha1").update(key + GUID).digest("base64");
      sock.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${digest}\r\n\r\n`);
      frames(sock, Bytes.from(head), r);
    },
    (e) => refuse(sock, failure(e)),
  );
}

function frames(sock: Duplex, head: Bytes, conn: Conn) {
  (sock as Duplex & { setNoDelay?(b: boolean): void }).setNoDelay?.(true);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let acc = head;
  let parts: Bytes[] = [];
  let size = 0;
  let kind = 0;
  let closeSent = false;
  let done = false;
  const frame = (op: number, payload: Uint8Array) => {
    const n = payload.length;
    const h = Bytes.alloc(n < 126 ? 2 : n < 65536 ? 4 : 10);
    h[0] = 0x80 | op;
    if (n < 126) h[1] = n;
    else if (n < 65536) {
      h[1] = 126;
      h.writeUInt16BE(n, 2);
    } else {
      h[1] = 127;
      h.writeBigUInt64BE(BigInt(n), 2);
    }
    sock.write(Bytes.concat([h, payload]));
  };
  const sendClose = (code: number, reason: string) => {
    if (closeSent || sock.destroyed) return;
    closeSent = true;
    const r = Bytes.from(reason, "utf8").subarray(0, 123);
    const p = Bytes.alloc(2 + r.length);
    p.writeUInt16BE(code, 0);
    r.copy(p, 2);
    frame(8, p);
  };
  const finish = (code: number, reason: string) => {
    if (done) return;
    done = true;
    conn.close(code, reason);
  };
  const fail = (code: number, reason = "") => {
    sendClose(code, reason);
    sock.end();
    finish(code, reason);
  };
  const message = (fin: boolean, op: number, data: Bytes) => {
    if (op >= 8) {
      if (op === 8) {
        const code = data.length >= 2 ? data.readUInt16BE(0) : 1005;
        const reason = data.subarray(2).toString("utf8");
        sendClose(code === 1005 ? 1000 : code, "");
        sock.end();
        finish(code, reason);
      } else if (op === 9) frame(10, data);
      return;
    }
    if (op !== 0) {
      kind = op;
      parts = [];
      size = 0;
    }
    parts.push(data);
    size += data.length;
    if (size > MAX_MESSAGE) return fail(1009, "message too big");
    if (!fin) return;
    const all = parts.length === 1 ? parts[0] : Bytes.concat(parts);
    parts = [];
    if (kind === 1) {
      let text: string;
      try {
        text = decoder.decode(all);
      } catch {
        return fail(1007, "not UTF-8");
      }
      conn.message(text);
    } else conn.message(new Uint8Array(all));
  };
  const parse = () => {
    while (acc.length >= 2 && !done) {
      const fin = (acc[0] & 0x80) !== 0;
      const op = acc[0] & 0x0f;
      let len = acc[1] & 0x7f;
      let off = 2;
      if (!(acc[1] & 0x80)) return fail(1002, "unmasked frame");
      if (len === 126) {
        if (acc.length < 4) return;
        len = acc.readUInt16BE(2);
        off = 4;
      } else if (len === 127) {
        if (acc.length < 10) return;
        const big = acc.readBigUInt64BE(2);
        if (big > BigInt(MAX_MESSAGE)) return fail(1009, "message too big");
        len = Number(big);
        off = 10;
      }
      if (len > MAX_MESSAGE) return fail(1009, "message too big");
      if (acc.length < off + 4 + len) return;
      const mask = acc.subarray(off, off + 4);
      const data = Bytes.from(acc.subarray(off + 4, off + 4 + len));
      for (let i = 0; i < data.length; i++) data[i] ^= mask[i & 3];
      acc = acc.subarray(off + 4 + len);
      message(fin, op, data);
    }
  };
  sock.on("data", (c: Bytes) => {
    acc = acc.length ? Bytes.concat([acc, c]) : c;
    parse();
  });
  sock.on("close", () => finish(1006, ""));
  sock.on("error", () => finish(1006, ""));
  conn.open({
    send(d) {
      if (closeSent || sock.destroyed) return;
      frame(typeof d === "string" ? 1 : 2, typeof d === "string" ? Bytes.from(d, "utf8") : d);
    },
    close(code = 1000, reason = "") {
      sendClose(code, reason);
      // The client answers with its own close frame; give up on it after a while.
      setTimeout(() => sock.destroy(), 3000).unref();
    },
  });
  if (acc.length) parse();
}

/**
 * `tls` (key and certificate, PEM): HTTP/2 over TLS, HTTP/1.1 for clients
 * without it. Browsers use 103 Early Hints only over HTTP/2 and later.
 */
/**
 * The request handler alone: `(req, res)` of node:http. `serve` listens with it;
 * a platform that brings its own server (Vercel's Node.js functions) calls it directly.
 */
export function handler(app: App): (req: IncomingMessage, res: ServerResponse) => void {
  // Read once: in the generated app they are getters that build a URL on every read.
  const files = app.files;
  const assets = app.assets;
  prepare(app);
  return (req: IncomingMessage, res: ServerResponse) => {
    const url = req.url ?? "/";
    const q = url.indexOf("?");
    const path = q < 0 ? url : url.slice(0, q);
    const search = q < 0 ? "" : url.slice(q + 1);
    const accept = req.headers["accept-encoding"] as string | undefined;
    const m = app.match(path);
    let r: Result | Promise<Result>;
    if (m === null) {
      if (path.startsWith("/_wf/")) {
        const rel = assetPath(path);
        r = rel ? serveFile(read, assets, [rel], accept, req.headers.accept).then((x) => x ?? notFound) : notFound;
      } else {
        // A file of its own (app/static, a prerendered page), else the 404 page.
        const rels = files && (req.method === "GET" || req.method === "HEAD") ? filePaths(path) : null;
        const miss = () => missing(app, new NodeCtx(req, path, search, {}));
        r = rels ? serveFile(read, files!, rels, accept).then((x) => x ?? miss()) : miss();
      }
    } else {
      try {
        const route = app.routes[m[0]];
        const ctx = new NodeCtx(req, path, search, m[1]);
        // A prerendered page: its file (rendered again only if it is not there).
        if (route.prerender === true && files && fromFile(route, req.method ?? "GET", search, (n) => req.headers[n] as string | undefined)) {
          r = serveFile(read, files, [pageFile(path)], accept).then((x) => x ?? run(app, route, ctx));
        } else r = run(app, route, ctx);
        // `load` is still running: 103 Early Hints, so the browser fetches the page's JS and .wasm meanwhile.
        // (With app/hooks.ts every response is a promise: hints only when a load is what is still running.)
        if (r instanceof Promise && typeof res.writeEarlyHints === "function" && ((!app.handle && !route.mw?.length) || (ctx as { loading?: boolean }).loading) && !fromFile(route, req.method ?? "GET", search, (n) => req.headers[n] as string | undefined)) {
          const links = earlyHints(route, ctx);
          if (links) res.writeEarlyHints({ link: links });
        }
      } catch (e) {
        r = failure(e);
      }
    }
    if (r instanceof Promise) r.then((x) => write(res, x), (e) => write(res, failure(e)));
    else write(res, r);
  };
}

export function serve(app: App, opts: { port?: number; hostname?: string; tls?: { key: string | Uint8Array; cert: string | Uint8Array } } = {}) {
  const handle = handler(app);
  // The HTTP/2 compatibility API has the same request and response shape.
  const server = opts.tls ? createSecureServer({ ...opts.tls, allowHTTP1: true }, handle as never) : createServer(handle);
  // WebSockets (+socket.ts): over HTTP/1.1, as browsers open them.
  if (app.routes.some((r) => r.socket)) server.on("upgrade", (req: IncomingMessage, sock: Duplex, head: Uint8Array) => upgrade(app, req, sock, head));
  // Bun's node:http2 cannot listen on every address (`::`) at once: give it one.
  const host = opts.hostname ?? (opts.tls && "Bun" in globalThis ? "0.0.0.0" : undefined);
  server.listen(opts.port ?? 3000, host);
  return server;
}
