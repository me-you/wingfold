// Written by wingfold_build from app/routes/**/+server.rs and +socket.rs: typed calls to this app's endpoints
// from the browser. Do not edit: it is written again on each build.

import type { ApiMethods, StandardSchemaV1, LiveSocket, SocketConnect } from "@wingfold/kit";

interface T10_Who {
  name?: string;
}

interface T10_Event {
  kind: T10_Kind;
  name: string;
  text?: string;
}

type T10_Kind = "joined" | "said" | "left";

interface T10_Said {
  text: string;
}

interface T8_Who {
  visitor: string;
  trail: string[];
}

interface T7_Uploaded {
  name: string;
  size: number;
  content_type: string;
  note: string;
}

interface T17_User {
  id: number;
  name: string;
}

interface T5_Login {
  name: string;
  password: string;
}

interface T4_Hello {
  hello: string;
}

interface T4_Who {
  name?: string;
}

/** Path (as the server matches it) → its +server.rs. */
export type Routes = {
  "/api/hello": {
    GET: { "~spec"?: { query: StandardSchemaV1<T4_Who> }; "~out"?: T4_Hello };
    POST: { "~spec"?: { body: StandardSchemaV1<T4_Who> }; "~out"?: T4_Hello };
  };
  "/api/login": {
    POST: { "~spec"?: { body: StandardSchemaV1<T5_Login> }; "~out"?: T17_User };
    DELETE: { "~spec"?: {  }; "~out"?: undefined };
  };
  "/api/me": {
    GET: { "~spec"?: {  }; "~out"?: T17_User };
  };
  "/api/upload": {
    POST: { "~spec"?: {  }; "~out"?: T7_Uploaded };
  };
  "/api/whoami": {
    GET: { "~spec"?: {  }; "~out"?: T8_Who };
  };
};

/** Path → its +socket.rs. */
export type Sockets = {
  "/chat/:room": { "~spec": { input: StandardSchemaV1<T10_Said>; output: StandardSchemaV1<T10_Event>; query: StandardSchemaV1<T10_Who> } };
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
