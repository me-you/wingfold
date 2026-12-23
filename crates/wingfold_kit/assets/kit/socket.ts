// WebSocket routes: `routes/**/+socket.ts`.
//
//   // routes/chat/[room]/+socket.ts
//   export default socket(
//     { use: [auth], params: v.object({ room: v.string() }), input: Message, output: Event },
//     {
//       open(ws) { ws.subscribe(ws.params.room); },
//       message(ws, m) { ws.publish(ws.params.room, { from: ws.ctx.locals.user.name, text: m.text }); },
//       close(ws) { … },
//     },
//   );
//
// The same on Node, Bun, Deno and Workers. Before the connection is accepted
// the request goes through what an HTTP request goes through: the Origin
// check (as for form posts: a page of another site may not open it with the
// user's cookies), `params` / `query`, app/hooks.ts, +middleware.ts and
// `use` (a middleware that answers itself — 401, say — refuses it).
//
// Messages are JSON both ways (binary frames: `Uint8Array` as they are).
// What the client sends is checked with `input`; an invalid message is not
// passed on, the client gets `{ error: "invalid", issues }` back. `output`
// types what `send` / `publish` take and what the typed client receives.
//
// Topics (`subscribe`, `publish`) are kept in the server process's memory:
// several processes each have their own (a shared channel — Redis, say — is
// needed across them). On Workers a connection can only be written from the
// request that opened it: `send` to its own connection works, `publish` to
// the others does not (that needs Durable Objects).

import { type App, type Ctx, type Result, type Route, HttpError, Redirect, failure, sequence, toResult } from "./core.ts";
import type { CtxWith, Use } from "./endpoint.ts";
import { crossSiteRefused } from "./middleware.ts";
import { type Infer, type InferInput, type Issue, type StandardSchemaV1, check, queryObject } from "./validate.ts";

export interface SocketSpec {
  use?: readonly Use[];
  params?: StandardSchemaV1;
  query?: StandardSchemaV1;
  /** Each message the client sends (JSON): checked. */
  input?: StandardSchemaV1;
  /** What the server sends: types only (`send`, `publish`, the typed client). */
  output?: StandardSchemaV1;
}

type Pick_<S, K extends string, Else> = S extends { [P in K]: infer X } ? (X extends StandardSchemaV1 ? Infer<X> : Else) : Else;
type PickIn<S, K extends string, Else> = S extends { [P in K]: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : Else) : Else;

/** What a handler gets from the client. */
export type SocketIn<S> = Pick_<S, "input", unknown>;
/** What the server sends. */
export type SocketOut<S> = Pick_<S, "output", unknown>;
/** What the typed client sends (the schema's input). */
export type SocketClientIn<S> = PickIn<S, "input", unknown>;

export interface SocketHandlers<S extends SocketSpec> {
  /** Accepted: the connection is open. */
  open?(ws: Socket<S>): unknown;
  /** A message, checked against `input`. */
  message?(ws: Socket<S>, data: SocketIn<S>): unknown;
  /** Closed by either side (`ws.topics` are left already). */
  close?(ws: Socket<S>, code: number, reason: string): unknown;
}

/** What `socket()` makes: the default export of a +socket.ts. */
export interface SocketRoute<S extends SocketSpec = SocketSpec> {
  readonly "~spec": S;
  readonly handlers: SocketHandlers<S>;
}

export function socket<const S extends SocketSpec>(spec: S, handlers: SocketHandlers<S>): SocketRoute<S> {
  return { "~spec": spec, handlers };
}

/** The adapter's side of one connection. */
export interface RawSocket {
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
}

const topics = new Map<string, Set<Socket<SocketSpec>>>();

const encode = (v: unknown): string | Uint8Array => (v instanceof Uint8Array ? v : JSON.stringify(v));

/**
 * Sends to every connection subscribed to `topic` (in this process), but
 * `except`. Usable from any server code (an endpoint, an action). Returns how
 * many got it.
 */
export function publish(topic: string, value: unknown, except?: Socket<SocketSpec>): number {
  const set = topics.get(topic);
  if (!set) return 0;
  const data = encode(value);
  let n = 0;
  for (const s of set) {
    if (s === except || !s.raw || s.closed) continue;
    try {
      s.raw.send(data);
      n++;
    } catch {
      // Workers: a connection opened by another request can't be written from this one.
    }
  }
  return n;
}

/** How many connections are subscribed to `topic` (in this process). */
export const subscribers = (topic: string): number => topics.get(topic)?.size ?? 0;

export class Socket<S extends SocketSpec = SocketSpec> {
  /** The request that opened it: cookies, `locals` (what `use` added), `ip`, headers. */
  readonly ctx: CtxWith<S["use"]>;
  readonly params: Pick_<S, "params", Record<string, string>>;
  readonly query: Pick_<S, "query", Record<string, string | string[]>>;
  /** Topics it is subscribed to. */
  readonly topics = new Set<string>();
  closed = false;
  /** @internal */
  raw: RawSocket | null = null;
  constructor(ctx: Ctx, params: unknown, query: unknown) {
    this.ctx = ctx as CtxWith<S["use"]>;
    this.params = params as this["params"];
    this.query = query as this["query"];
  }
  /** Objects as JSON, `Uint8Array` as a binary message. */
  send(value: SocketOut<S>): void {
    if (this.raw && !this.closed) this.raw.send(encode(value));
  }
  close(code = 1000, reason = ""): void {
    if (!this.closed) this.raw?.close(code, reason);
  }
  subscribe(topic: string): void {
    this.topics.add(topic);
    let set = topics.get(topic);
    if (!set) topics.set(topic, (set = new Set()));
    set.add(this as Socket<SocketSpec>);
  }
  unsubscribe(topic: string): void {
    this.topics.delete(topic);
    const set = topics.get(topic);
    set?.delete(this as Socket<SocketSpec>);
    if (set?.size === 0) topics.delete(topic);
  }
  /** To the others subscribed to `topic` (not this one). */
  publish(topic: string, value: SocketOut<S>): number {
    return publish(topic, value, this as Socket<SocketSpec>);
  }
}

/** One accepted connection: the adapter calls these as its events come. */
export interface Conn {
  open(raw: RawSocket): void;
  message(data: string | Uint8Array): void;
  close(code: number, reason: string): void;
}

/** The request asks for a WebSocket. */
export const wantsSocket = (header: (name: string) => string | undefined) => header("upgrade")?.toLowerCase() === "websocket";

const TEXT = "text/plain; charset=utf-8";

function thrown(e: unknown): Result {
  if (e instanceof HttpError) return { status: e.status, type: TEXT, body: e.message };
  if (e instanceof Redirect) return { status: e.status, type: TEXT, body: null, headers: { location: e.location } };
  return failure(e);
}

const invalid = (where: string, issues: Issue[]): Result => ({ status: 400, type: "application/json; charset=utf-8", body: JSON.stringify({ error: "invalid", where, issues }) });

/**
 * The checks before a connection is accepted: a `Conn` (accept it), or the
 * HTTP answer instead (403 another site, 400 invalid params, what a
 * middleware answered).
 */
export async function accept(app: App, route: Route, ctx: Ctx): Promise<Conn | Result> {
  const def = route.socket as SocketRoute | undefined;
  if (!def) return { status: 426, type: TEXT, body: "Upgrade Required" };
  const spec = def["~spec"];
  // A page of another site could open it with the user's cookies (no CORS for WebSockets).
  const from = ctx.header("origin");
  const host = ctx.header("host");
  if (from && app.csrf !== false && from !== `https://${host}` && from !== `http://${host}` && !app.csrf?.allow?.includes(from)) return crossSiteRefused();
  let params: unknown = ctx.params;
  let query: unknown = queryObject(ctx.query);
  try {
    if (spec.params) {
      const r = await check(spec.params, params, true);
      if (!r.ok) return invalid("params", r.issues);
      params = r.value;
    }
    if (spec.query) {
      const r = await check(spec.query, query, true);
      if (!r.ok) return invalid("query", r.issues);
      query = r.value;
    }
    const handles = [...(app.handle ? [app.handle] : []), ...(route.mw ?? []), ...((spec.use ?? []) as typeof route.mw & {})];
    if (handles.length) {
      const yes: Result = { status: 101, type: "", body: null };
      const r = await sequence(...handles)(ctx, async () => yes);
      // Passed on (possibly with headers added on the way out: they don't apply to a 101).
      const out = r instanceof Response ? toResult(r) : r;
      if (out.status !== 101) return out;
    }
  } catch (e) {
    return thrown(e);
  }
  const ws = new Socket(ctx, params, query);
  const h = def.handlers as SocketHandlers<SocketSpec>;
  const guard = (f: () => unknown) => {
    try {
      const r = f();
      if (r instanceof Promise) r.catch(fail);
    } catch (e) {
      fail(e);
    }
  };
  const fail = (e: unknown) => {
    console.error(e);
    ws.close(1011, "Internal Error");
  };
  return {
    open(raw) {
      ws.raw = raw;
      if (h.open) guard(() => h.open!(ws));
    },
    message(data) {
      if (ws.closed) return;
      let value: unknown = data;
      if (typeof data === "string") {
        try {
          value = JSON.parse(data);
        } catch {
          // Not JSON: the text as it is.
        }
      }
      guard(async () => {
        if (spec.input) {
          const r = await check(spec.input, value, false);
          if (!r.ok) return ws.raw?.send(JSON.stringify({ error: "invalid", issues: r.issues }));
          value = r.value;
        }
        return h.message?.(ws, value);
      });
    },
    close(code, reason) {
      if (ws.closed) return;
      ws.closed = true;
      for (const t of [...ws.topics]) ws.unsubscribe(t);
      if (h.close) guard(() => h.close!(ws, code, reason));
    },
  };
}
