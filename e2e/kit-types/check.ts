// Types of the typed client (examples/kit-app/$api.ts, written by wingfold kit build)
// and of endpoint() / derive() / v. Checked by tsc in kit-types.test.mjs:
// every `@ts-expect-error` must be an error, everything else must compile.
import { api, socket, ApiError } from "../../examples/kit-app/$api.ts";
import { href, t, translator } from "../../examples/kit-app/$i18n.ts";
import { type Infer, type InferInput, derive, endpoint, v } from "@wingfold/kit";

type Eq<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;
const is = <T extends true>() => {};

export async function calls() {
  // GET /api/todos: query checked, output = the handler's value as JSON (Date → string).
  const list = await api("/api/todos").GET({ query: { done: true, limit: 5 } });
  is<Eq<(typeof list)[number]["created"], string>>();
  is<Eq<(typeof list)[number]["priority"], "low" | "normal" | "high">>();
  await api("/api/todos").GET();
  // @ts-expect-error limit is a number
  await api("/api/todos").GET({ query: { limit: "5" } });

  // POST: the body is required; priority has a default, so it may be left out.
  const t = await api("/api/todos").POST({ body: { title: "x" } });
  is<Eq<typeof t.id, number>>();
  await api("/api/todos").POST({ body: { title: "x", priority: "high", tags: ["a"] } });
  // @ts-expect-error the body is required
  await api("/api/todos").POST();
  // @ts-expect-error title is a string
  await api("/api/todos").POST({ body: { title: 1 } });
  // @ts-expect-error not one of the priorities
  await api("/api/todos").POST({ body: { title: "x", priority: "urgent" } });

  // Path parameters from the path (:id), typed by the params schema.
  await api("/api/todos/:id").GET({ params: { id: 1 } });
  // @ts-expect-error id is required
  await api("/api/todos/:id").GET({});
  // @ts-expect-error no PUT in that +server.ts
  await api("/api/todos/:id").PUT;
  // @ts-expect-error no such endpoint
  api("/api/nope");

  // A plain handler (export function GET): its return type, args loose.
  const hello = await api("/api/hello").GET();
  is<Eq<typeof hello, { hello: string }>>();

  try {
    await api("/api/todos/:id").PATCH({ params: { id: 1 }, body: { done: true } });
  } catch (e) {
    if (e instanceof ApiError) is<Eq<typeof e.status, number>>();
  }
}

// derive(): what it adds reaches the handler's ctx.locals with its type.
const auth = derive(() => ({ user: { name: "x", admin: false } }));
const tenant = derive(() => ({ tenant: 42 }));
export const E = endpoint({ use: [auth, tenant], body: v.object({ n: v.int() }) }, (ctx, { body }) => {
  is<Eq<typeof ctx.locals.user.admin, boolean>>();
  is<Eq<typeof ctx.locals.tenant, number>>();
  is<Eq<typeof body.n, number>>();
  // @ts-expect-error not added by any middleware
  ctx.locals.user.missing;
  return { ok: true };
});

// v: output and input types.
const S = v.object({ a: v.string(), b: v.int().optional(), c: v.enum(["x", "y"]).default("x"), d: v.array(v.boolean()) });
is<Eq<Infer<typeof S>, { a: string; b?: number; c: "x" | "y"; d: boolean[] }>>();
is<Eq<InferInput<typeof S>, { a: string; b?: number; c?: "x" | "y"; d: boolean[] }>>();

export function sockets() {
  // +socket.ts: params required (the path has :room), query optional (name has a default).
  const chat = socket("/chat/:room").connect({ params: { room: "lobby" } });
  socket("/chat/:room").connect({ params: { room: "lobby" }, query: { name: "ada" } });
  // @ts-expect-error params are required
  socket("/chat/:room").connect();
  // @ts-expect-error no such socket
  socket("/chat");
  chat.send({ text: "Hello" });
  // @ts-expect-error text is a string
  chat.send({ text: 1 });
  chat.on((e) => {
    is<Eq<typeof e.kind, "joined" | "said" | "left">>();
    is<Eq<typeof e.text, string | undefined>>();
  });
}

export function messages() {
  t("cart.add");
  t("greeting", { name: "Ada" });
  t("cart.items", { count: 3 });
  // @ts-expect-error greeting takes { name }
  t("greeting");
  // @ts-expect-error count is a number
  t("cart.items", { count: "3" });
  // @ts-expect-error no such message
  t("nope");
  // @ts-expect-error cart.add takes no parameters
  t("cart.add", { x: 1 });
  href("/about", "en");
  // @ts-expect-error not a locale of the app
  href("/about", "fr");
  translator("en").t("greeting", { name: 1 });
}
