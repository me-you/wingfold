// Endpoint-level middleware and validation, with types that reach the handler
// and the typed client:
//
//   // +server.ts
//   export const POST = endpoint(
//     { use: [auth, rateLimit({ max: 10 })], params: v.object({ id: v.int() }), body: v.object({ title: v.string({ min: 1 }) }) },
//     (ctx, { params, body }) => save(ctx.locals.user, params.id, body.title),
//   );
//
//   // +page.ts
//   export const actions = { create: action({ use: [auth], form: Todo }, (ctx, todo) => …) };

import { type Ctx, type Handle, type Result, ActionFailure, fail, sequence, toResult } from "./core.ts";
import { type Infer, type InferInput, type Issue, type StandardSchemaV1, check, formObject, queryObject } from "./validate.ts";

// ------------------------------------------------------------ middleware

/**
 * Middleware that adds typed values to `ctx.locals` before the handler:
 *
 *   export const auth = derive(async (ctx) => {
 *     const user = await findUser(ctx.cookies.get("session"));
 *     if (!user) error(401, "Login required");
 *     return { user };
 *   });
 *
 * In `endpoint({ use: [auth] }, (ctx) => ctx.locals.user.name)` the handler
 * sees `ctx.locals.user` with its type. It is a `Handle` too (hooks.ts,
 * +middleware.ts, `sequence`).
 */
export interface Derived<A extends object> extends Handle {
  /** Type only: what it adds to `ctx.locals`. */
  readonly "~adds"?: A;
}

export function derive<A extends object>(fn: (ctx: Ctx) => A | Promise<A>): Derived<A> {
  return async (ctx, next) => {
    Object.assign(ctx.locals, await fn(ctx));
    return next();
  };
}

/** A middleware in `use`: a `Handle` (wraps the request) or a `derive` (adds to locals). */
export type Use = Handle | Derived<object>;

type Adds<U> = U extends Derived<infer A> ? (unknown extends A ? {} : A) : {};
type UnionToIntersection<U> = (U extends unknown ? (x: U) => void : never) extends (x: infer I) => void ? I : never;
export type LocalsOf<Us> = Us extends readonly unknown[] ? (Us["length"] extends 0 ? {} : UnionToIntersection<Adds<Us[number]>>) : {};

/** The handler's ctx: `locals` with what its `use` adds. */
export type CtxWith<Us> = Omit<Ctx, "locals"> & { readonly locals: Ctx["locals"] & LocalsOf<Us> };

// -------------------------------------------------------------- results

/** A response already made (by a middleware, or a 400 for invalid input): passed on as it is. */
export class Answer {
  result: Result;
  constructor(result: Result) {
    this.result = result;
  }
}

export interface InvalidBody {
  error: "invalid";
  /** Which input: `params`, `query`, `body` or `form`. */
  where: string;
  issues: Issue[];
}

/** What a middleware chain gave: a Result, or a Response a middleware returned. */
const asResult = (r: Result | Response): Result => (r instanceof Response ? toResult(r) : r);

const invalid = (where: string, issues: Issue[]): Answer =>
  new Answer({ status: 400, type: "application/json; charset=utf-8", body: JSON.stringify({ error: "invalid", where, issues } satisfies InvalidBody) });

// --------------------------------------------------------------- endpoint

export interface EndpointSpec {
  use?: readonly Use[];
  /** Route parameters (`[id]`): strings, read as numbers / booleans by `v`. */
  params?: StandardSchemaV1;
  /** The query string. */
  query?: StandardSchemaV1;
  /** JSON, or form fields (urlencoded / multipart). */
  body?: StandardSchemaV1;
  /** For the OpenAPI document only: what it returns (not checked). */
  response?: StandardSchemaV1;
  /** For the OpenAPI document: what it is. */
  doc?: EndpointDoc;
}

export interface EndpointDoc {
  summary?: string;
  description?: string;
  tags?: string[];
  deprecated?: boolean;
  /** Other responses: status → what it means (`{ 404: "Not found" }`). */
  responses?: Record<number, string>;
}

type Out<S, K extends string, Else> = S extends { [P in K]: infer X } ? (X extends StandardSchemaV1 ? Infer<X> : Else) : Else;
type In<S, K extends string, Else> = S extends { [P in K]: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : Else) : Else;

/** What the handler gets, validated. */
export interface EndpointInput<S> {
  params: Out<S, "params", Record<string, string>>;
  query: Out<S, "query", Record<string, string | string[]>>;
  body: Out<S, "body", undefined>;
}

/** What a caller sends (the typed client reads this). */
export interface EndpointArgs<S> {
  params: In<S, "params", Record<string, string>>;
  query: In<S, "query", Record<string, string | number | boolean | (string | number | boolean)[]> | undefined>;
  body: In<S, "body", undefined>;
}

/** An endpoint made by `endpoint()`: a handler, with its input and output types. */
export interface Endpoint<S, R> {
  (ctx: Ctx): Promise<unknown>;
  /** Its spec (also at run time: the OpenAPI document reads it). */
  readonly "~spec"?: S;
  readonly "~out"?: R;
}

/** Reads and checks the body: JSON, or form fields (strings read as numbers / booleans by `v`). */
async function readBody(ctx: Ctx): Promise<{ value: unknown; form: boolean } | Answer> {
  const type = (ctx.header("content-type") ?? "").toLowerCase();
  if (type.includes("application/x-www-form-urlencoded") || type.includes("multipart/form-data")) return { value: formObject(await ctx.form()), form: true };
  const text = await ctx.text();
  if (text === "") return { value: undefined, form: false };
  try {
    return { value: JSON.parse(text), form: false };
  } catch {
    return invalid("body", [{ path: "", message: "Not valid JSON" }]);
  }
}

export function endpoint<const S extends EndpointSpec, R>(spec: S, fn: (ctx: CtxWith<S["use"]>, input: EndpointInput<S>) => R | Promise<R>): Endpoint<S, Awaited<R>> {
  const inner = async (ctx: Ctx): Promise<unknown> => {
    const input: Record<string, unknown> = { params: ctx.params, query: queryObject(ctx.query), body: undefined };
    for (const where of ["params", "query"] as const) {
      const schema = spec[where];
      if (!schema) continue;
      const r = await check(schema, input[where], true);
      if (!r.ok) return invalid(where, r.issues);
      input[where] = r.value;
    }
    if (spec.body) {
      const b = await readBody(ctx);
      if (b instanceof Answer) return b;
      const r = await check(spec.body, b.value, b.form);
      if (!r.ok) return invalid("body", r.issues);
      input.body = r.value;
    }
    return fn(ctx as CtxWith<S["use"]>, input as unknown as EndpointInput<S>);
  };
  const use = spec.use ?? [];
  const chain = use.length ? sequence(...(use as Handle[])) : null;
  const handler = chain ? async (ctx: Ctx) => new Answer(asResult(await chain(ctx, async () => toResult(await inner(ctx))))) : inner;
  return Object.assign(handler, { "~spec": spec }) as Endpoint<S, Awaited<R>>;
}

// ----------------------------------------------------------------- action

/** What a page's `form` gets when an action's input is not accepted. */
export interface FormInvalid<I = Record<string, unknown>> {
  invalid: true;
  issues: Issue[];
  /** Field → its first message (for showing next to the field). */
  errors: Record<string, string>;
  /** What was sent (to fill the form again; files left out). */
  values: Partial<I>;
}

export interface ActionSpec {
  use?: readonly Use[];
  /** The form's fields (strings read as numbers / booleans / arrays by `v`). */
  form?: StandardSchemaV1;
}

/**
 * A form action with middleware and validation: invalid input is
 * `fail(400, { invalid, issues, errors, values })` for the page's `form`.
 */
export function action<const S extends ActionSpec, R>(
  spec: S,
  fn: (ctx: CtxWith<S["use"]>, form: S extends { form: infer F } ? (F extends StandardSchemaV1 ? Infer<F> : FormData) : FormData) => R | Promise<R>,
): (ctx: Ctx) => Promise<unknown> {
  const inner = async (ctx: Ctx): Promise<unknown> => {
    const data = await ctx.form();
    if (!spec.form) return fn(ctx as CtxWith<S["use"]>, data as never);
    const raw = formObject(data);
    const r = await check(spec.form, raw, true);
    if (!r.ok) {
      const errors: Record<string, string> = {};
      for (const i of r.issues) errors[i.path] ??= i.message;
      const values = Object.fromEntries(Object.entries(raw).filter(([, x]) => typeof x === "string" || (Array.isArray(x) && x.every((y) => typeof y === "string"))));
      return fail(400, { invalid: true, issues: r.issues, errors, values } satisfies FormInvalid);
    }
    return fn(ctx as CtxWith<S["use"]>, r.value as never);
  };
  const use = spec.use ?? [];
  if (!use.length) return inner;
  const chain = sequence(...(use as Handle[]));
  return async (ctx: Ctx) => {
    // The action's value goes around the middleware; a middleware's own answer replaces it.
    let value: unknown;
    const mark: Result = { status: 200, type: "", body: null };
    const r = await chain(ctx, async () => {
      value = await inner(ctx);
      return mark;
    });
    if (r !== mark) return new Answer(asResult(r));
    // Headers a middleware added on the way out (CORS, security headers, …).
    if (mark.headers) ctx.setHeaders(mark.headers);
    return value;
  };
}

export { ActionFailure };

// ------------------------------------------------------- typed client types
//
// app/$api.ts (written by `wingfold kit build`) uses these:
//   api("/api/users/:id").GET({ params: { id: 1 } })   → Promise<what GET returns>

type Method = "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS";

/** `/api/users/:id/posts/:post` → `{ id: …; post: … }`. */
export type PathParams<P extends string> = P extends `${string}:${infer N}/${infer Rest}`
  ? { [K in N]: string | number } & PathParams<`/${Rest}`>
  : P extends `${string}:${infer N}`
    ? { [K in N]: string | number }
    : {};

type QueryValue = string | number | boolean | (string | number | boolean)[] | undefined;
type Flat<T> = { [K in keyof T]: T[K] } & {};
type RequiredKeys<T> = { [K in keyof T]-?: {} extends Pick<T, K> ? never : K }[keyof T];
/** params / query: optional when nothing in them is required. */
type Arg<K extends string, T> = [T] extends [undefined] ? {} : undefined extends T ? { [P in K]?: T } : [RequiredKeys<T>] extends [never] ? { [P in K]?: T } : { [P in K]: T };
/** body: optional only when the schema takes `undefined`. */
type BodyArg<T> = [T] extends [undefined] ? {} : undefined extends T ? { body?: T | FormData } : { body: T | FormData };

type SpecArgs<S, P extends string> = Flat<
  Arg<"params", S extends { params: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : PathParams<P>) : PathParams<P>> &
    Arg<"query", S extends { query: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : never) : Record<string, QueryValue> | undefined> &
    BodyArg<S extends { body: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : never) : undefined>
>;
type LooseArgs<P extends string> = Flat<Arg<"params", PathParams<P>> & { query?: Record<string, QueryValue>; body?: unknown }>;

/** What a caller sends to a handler. */
export type ApiArgs<H, P extends string> = "~spec" extends keyof H ? (H extends { "~spec"?: infer S } ? SpecArgs<S, P> : LooseArgs<P>) : LooseArgs<P>;

/** What a call gives back: the handler's value as JSON (a Response: unknown). */
export type ApiOut<H> = "~out" extends keyof H
  ? H extends { "~out"?: infer R }
    ? Unwrapped<R>
    : unknown
  : H extends (...a: never[]) => infer R
    ? Unwrapped<Awaited<R>>
    : unknown;
type Unwrapped<R> = R extends Response | Answer ? unknown : R extends string ? string : R extends Uint8Array ? Uint8Array : R extends null | undefined | void ? undefined : Jsonified<R>;
/** What JSON.stringify → JSON.parse makes of it (dates become strings, functions disappear). */
export type Jsonified<T> = T extends Date
  ? string
  : T extends { toJSON(): infer J }
    ? J
    : T extends (...a: never[]) => unknown
      ? never
      : T extends readonly (infer I)[]
        ? Jsonified<I>[]
        : T extends object
          ? { [K in keyof T as T[K] extends (...a: never[]) => unknown ? never : K]: Jsonified<T[K]> }
          : T;

/** The methods of one route's +server.ts, as calls. */
export type ApiMethods<M, P extends string> = {
  [K in keyof M as K extends Method ? K : never]: {} extends ApiArgs<M[K], P>
    ? (args?: ApiArgs<M[K], P>) => Promise<ApiOut<M[K]>>
    : (args: ApiArgs<M[K], P>) => Promise<ApiOut<M[K]>>;
};

// ------------------------------------------------------ typed socket client
//
//   const chat = socket("/chat/:room").connect({ params: { room: "general" } });
//   chat.on((event) => …);          // what the server sends (its `output`)
//   chat.send({ text: "Hello" });  // what it takes (its `input`)

/** A connection from the typed client. Messages sent before it opens wait for it. */
export interface LiveSocket<In, Out> {
  send(value: In): void;
  /** Each message from the server; returns a function that stops listening. */
  on(listener: (value: Out) => void): () => void;
  close(code?: number, reason?: string): void;
  /** Resolves when open (rejects if it could not connect). */
  readonly opened: Promise<void>;
  readonly ws: WebSocket;
}

type SocketSpecOf<D> = D extends { "~spec": infer S } ? S : {};
type SocketConnectArgs<S, P extends string> = Flat<
  Arg<"params", S extends { params: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : PathParams<P>) : PathParams<P>> &
    Arg<"query", S extends { query: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : never) : Record<string, QueryValue> | undefined>
>;
type SocketInOf<S> = S extends { input: infer X } ? (X extends StandardSchemaV1 ? InferInput<X> : unknown) : unknown;
type SocketOutOf<S> = S extends { output: infer X } ? (X extends StandardSchemaV1 ? Jsonified<Infer<X>> : unknown) : unknown;

/** `socket(path)` of the typed client: the route's +socket.ts as a typed connection. */
export type SocketConnect<D, P extends string> = {} extends SocketConnectArgs<SocketSpecOf<D>, P>
  ? { connect(args?: SocketConnectArgs<SocketSpecOf<D>, P>): LiveSocket<SocketInOf<SocketSpecOf<D>>, SocketOutOf<SocketSpecOf<D>>> }
  : { connect(args: SocketConnectArgs<SocketSpecOf<D>, P>): LiveSocket<SocketInOf<SocketSpecOf<D>>, SocketOutOf<SocketSpecOf<D>>> };
