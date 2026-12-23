// Written by wingfold_build from app/routes/**/+server.rs and +socket.rs: typed calls to this app's endpoints
// from the browser. Do not edit: it is written again on each build.

import type { ApiMethods, StandardSchemaV1 } from "@wingfold/kit";

interface T3_User {
  id: string;
}

interface T1_Message {
  message: string;
}

/** Path (as the server matches it) → its +server.rs. */
export type Routes = {
  "/": {
    GET: { "~spec"?: {  }; "~out"?: string };
  };
  "/json": {
    GET: { "~spec"?: {  }; "~out"?: T1_Message };
  };
  "/users/:id": {
    GET: { "~spec"?: {  }; "~out"?: T3_User };
  };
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
