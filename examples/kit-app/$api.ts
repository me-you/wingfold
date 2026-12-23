// Written by `wingfold kit build` from app/routes/**/+server.ts and +socket.ts: typed calls to this
// app's endpoints from the browser. Do not edit: it is written again on each build.

import type { ApiMethods, LiveSocket, SocketConnect } from "@wingfold/kit";

/** Path (as the server matches it) → its +server.ts. */
export type Routes = {
  "/api/hello": typeof import("./routes/api/hello/+server");
  "/api/me": typeof import("./routes/api/me/+server");
  "/api/todos": typeof import("./routes/api/todos/+server");
  "/api/todos/:id": typeof import("./routes/api/todos/[id]/+server");
  "/api/whoami": typeof import("./routes/api/whoami/+server");
};

/** Path → its +socket.ts. */
export type Sockets = {
  "/chat/:room": typeof import("./routes/chat/[room]/+socket").default;
};

/** An endpoint answered with a status other than 2xx. */
export class ApiError extends Error {
  status: number;
  /** The body, parsed when it is JSON (`{ error: "invalid", where, issues }` for invalid input). */
  body: unknown;
  constructor(status: number, body: unknown) {
    super(`${status} ${typeof body === "string" ? body : JSON.stringify(body)}`);
    this.status = status;
    this.body = body;
  }
}

type Args = { params?: Record<string, unknown>; query?: Record<string, unknown>; body?: unknown };

/** `/api/users/:id` + params and query → the URL. */
function urlOf(path: string, args: Args): string {
  let url = path.replace(/:(\w+)/g, (_, name: string) => {
    const v = args.params?.[name];
    if (v === undefined) throw new TypeError(`${path}: params.${name} is missing`);
    return encodeURIComponent(String(v));
  });
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(args.query ?? {})) {
    if (v === undefined) continue;
    for (const x of Array.isArray(v) ? v : [v]) q.append(k, String(x));
  }
  if (q.size) url += "?" + q;
  return url;
}

async function send(path: string, method: string, args: Args = {}): Promise<unknown> {
  const url = urlOf(path, args);
  const init: RequestInit = { method, headers: { accept: "application/json" }, credentials: "same-origin" };
  if (args.body instanceof FormData) init.body = args.body;
  else if (args.body !== undefined) {
    init.body = JSON.stringify(args.body);
    (init.headers as Record<string, string>)["content-type"] = "application/json";
  }
  const res = await fetch(url, init);
  const type = res.headers.get("content-type") ?? "";
  const body = res.status === 204 || method === "HEAD" ? undefined : type.includes("json") ? await res.json() : type.startsWith("text/") ? await res.text() : new Uint8Array(await res.arrayBuffer());
  if (!res.ok) throw new ApiError(res.status, body);
  return body;
}

/** The endpoint at `path` (as in routes/, `:id` for `[id]`): its methods as typed calls. */
export function api<P extends keyof Routes & string>(path: P): ApiMethods<Routes[P], P> {
  return new Proxy({}, { get: (_, method) => (args?: Args) => send(path, String(method), args) }) as ApiMethods<Routes[P], P>;
}

/** The WebSocket at `path` (its +socket.ts): connect, then send and receive typed messages (JSON). */
export function socket<P extends keyof Sockets & string>(path: P): SocketConnect<Sockets[P], P> {
  return { connect: (args: Args = {}) => live(urlOf(path, args)) } as SocketConnect<Sockets[P], P>;
}

function live(path: string): LiveSocket<unknown, unknown> {
  const url = new URL(path, location.href);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(url);
  ws.binaryType = "arraybuffer";
  const waiting: (string | BufferSource)[] = [];
  const listeners = new Set<(v: unknown) => void>();
  const opened = new Promise<void>((ok, fail) => {
    ws.addEventListener("open", () => {
      for (const m of waiting.splice(0)) ws.send(m);
      ok();
    });
    ws.addEventListener("error", () => fail(new Error(`${path}: cannot connect the WebSocket`)));
  });
  opened.catch(() => {});
  ws.addEventListener("message", (e) => {
    let v: unknown = e.data;
    if (typeof v === "string") {
      try {
        v = JSON.parse(v);
      } catch {}
    } else v = new Uint8Array(v as ArrayBuffer);
    for (const f of listeners) f(v);
  });
  return {
    ws,
    opened,
    send(v) {
      const m = v instanceof Uint8Array ? (v as BufferSource) : JSON.stringify(v);
      if (ws.readyState === WebSocket.OPEN) ws.send(m);
      else waiting.push(m);
    },
    on(f) {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    close: (code, reason) => ws.close(code, reason),
  };
}
