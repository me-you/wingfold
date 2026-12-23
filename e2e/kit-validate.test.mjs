// @wingfold/kit's validation (v, Standard Schema with zod and valibot) and its
// ready-made middleware, called directly (no server).
import { test } from "node:test";
import assert from "node:assert/strict";
import * as z from "zod";
import * as vb from "valibot";
import { formObject, v, validate } from "../packages/kit/src/validate.ts";
import { bodyLimit, cors, csrf, logger, rateLimit, securityHeaders } from "../packages/kit/src/middleware.ts";
import { endpoint, derive, action } from "../packages/kit/src/endpoint.ts";
import { toResult, ActionFailure } from "../packages/kit/src/core.ts";

test("v: outputs, messages and paths", () => {
  const S = v.object({ name: v.string({ min: 2, max: 5 }), age: v.int({ min: 0 }), plan: v.enum(["free", "pro"]).default("free"), tags: v.array(v.string()).optional(), mail: v.string({ email: true }).optional() });
  assert.deepEqual(S.parse({ name: " Ada ", age: 36 }), { ok: true, value: { name: "Ada", age: 36, plan: "free" } }, "trimmed, default filled, optional left out");
  const r = S.parse({ name: "A", age: 1.5, plan: "x", tags: ["a", 2], mail: "no" });
  assert.equal(r.ok, false);
  assert.deepEqual(
    r.issues.map((i) => i.path),
    ["name", "age", "plan", "tags.1", "mail"],
  );
  assert.equal(r.issues[0].message, "At least 2 characters");
  assert.deepEqual(v.object({ x: v.int() }, { strict: true }).parse({ x: 1, y: 2 }).issues, [{ path: "y", message: "Unknown field" }]);
  assert.deepEqual(v.string().refine((s) => s !== "admin", "That name is not allowed").parse("admin").issues, [{ path: "", message: "That name is not allowed" }]);
  assert.deepEqual(v.string().nullable().parse(null), { ok: true, value: null });
});

test("v: strings from forms and queries are read as numbers, booleans, arrays", () => {
  const f = new FormData();
  for (const [k, x] of [["n", "42"], ["on", "on"], ["tags", "a"], ["tags", "b"], ["one", "x"], ["addr.city", "Tokyo"], ["items.0.q", "3"], ["items.1.q", "4"]]) f.append(k, x);
  const raw = formObject(f);
  assert.deepEqual(raw, { n: "42", on: "on", tags: ["a", "b"], one: "x", addr: { city: "Tokyo" }, items: [{ q: "3" }, { q: "4" }] });
  const S = v.object({ n: v.int(), on: v.boolean(), off: v.boolean(), tags: v.array(v.string()), one: v.array(v.string()), addr: v.object({ city: v.string() }), items: v.array(v.object({ q: v.number() })), empty: v.int().optional() });
  assert.deepEqual(S.parse({ ...raw, empty: "" }, { coerce: true }), { ok: true, value: { n: 42, on: true, off: false, tags: ["a", "b"], one: ["x"], addr: { city: "Tokyo" }, items: [{ q: 3 }, { q: 4 }] } });
  assert.equal(S.parse(raw).ok, false, "without coerce, strings are not numbers");
});

test("Standard Schema: v is one, and zod / valibot schemas are taken as they are", async () => {
  const V = v.object({ title: v.string({ min: 1 }) });
  assert.equal(V["~standard"].vendor, "wingfold");
  assert.deepEqual(await validate(V, { title: "a" }), { ok: true, value: { title: "a" } });
  const Z = z.object({ title: z.string().min(1), n: z.coerce.number().int() });
  assert.deepEqual(await validate(Z, { title: "a", n: "3" }), { ok: true, value: { title: "a", n: 3 } });
  const zr = await validate(Z, { title: "", n: "x" });
  assert.deepEqual(zr.issues.map((i) => i.path), ["title", "n"]);
  const B = vb.object({ title: vb.pipe(vb.string(), vb.minLength(1)), tags: vb.array(vb.string()) });
  assert.deepEqual(await validate(B, { title: "a", tags: [] }), { ok: true, value: { title: "a", tags: [] } });
  const br = await validate(B, { title: "", tags: [1] });
  assert.deepEqual(br.issues.map((i) => i.path), ["title", "tags.0"]);
  await assert.rejects(validate({}, 1), /Standard Schema/);
});

// A ctx for the middleware: headers, method, locals, ip.
function ctx({ method = "GET", headers = {}, ip = "1.2.3.4", body = "" } = {}) {
  const h = Object.fromEntries(Object.entries(headers).map(([k, x]) => [k.toLowerCase(), x]));
  const out = { headers: {} };
  return {
    method,
    path: "/x",
    params: {},
    query: new URLSearchParams(),
    ip,
    locals: {},
    header: (n) => h[n.toLowerCase()],
    text: async () => body,
    json: async () => JSON.parse(body),
    form: async () => new URLSearchParams(body),
    setHeaders: (x) => Object.assign(out.headers, x),
    out,
  };
}
const ok = async () => ({ status: 200, type: "text/plain", body: "ok" });

test("cors: preflights answered, origins checked, headers added", async () => {
  const any = cors();
  const pre = await any(ctx({ method: "OPTIONS", headers: { origin: "https://a.test", "access-control-request-method": "POST", "access-control-request-headers": "content-type" } }), ok);
  assert.equal(pre.status, 204);
  assert.equal(pre.headers["access-control-allow-origin"], "*");
  assert.equal(pre.headers["access-control-allow-headers"], "content-type");
  const listed = cors({ origin: ["https://a.test"], credentials: true, expose: ["x-total"] });
  const r = await listed(ctx({ headers: { origin: "https://a.test" } }), ok);
  assert.equal(r.headers["access-control-allow-origin"], "https://a.test");
  assert.equal(r.headers["access-control-allow-credentials"], "true");
  assert.equal(r.headers["access-control-expose-headers"], "x-total");
  assert.equal(r.headers.vary, "origin");
  const other = await listed(ctx({ headers: { origin: "https://evil.test" } }), ok);
  assert.equal(other.headers["access-control-allow-origin"], undefined, "an origin not in the list gets nothing");
  assert.equal((await listed(ctx({ method: "OPTIONS", headers: { origin: "https://evil.test", "access-control-request-method": "POST" } }), ok)).status, 403);
  assert.throws(() => cors({ credentials: true }), /credentials/);
});

test("rateLimit: max per window per client, then 429 with Retry-After", async () => {
  const rl = rateLimit({ max: 2, window: 60_000 });
  const a = () => rl(ctx({ ip: "1.1.1.1" }), ok);
  assert.equal((await a()).headers["ratelimit-remaining"], "1");
  assert.equal((await a()).status, 200);
  const third = await a();
  assert.equal(third.status, 429);
  assert.ok(Number(third.headers["retry-after"]) > 0);
  assert.equal((await rl(ctx({ ip: "2.2.2.2" }), ok)).status, 200, "another client counts on its own");
  const byUser = rateLimit({ max: 1, key: (c) => c.header("x-user") });
  assert.equal((await byUser(ctx({ headers: { "x-user": "a" } }), ok)).status, 200);
  assert.equal((await byUser(ctx({ headers: { "x-user": "a" } }), ok)).status, 429);
  assert.equal((await byUser(ctx({ headers: { "x-user": "b" } }), ok)).status, 200);
});

test("csrf: form posts only from the same origin", async () => {
  const c = csrf({ allow: ["https://login.test"] });
  const post = (headers) => c(ctx({ method: "POST", headers: { host: "app.test", "content-type": "application/x-www-form-urlencoded", ...headers } }), ok);
  assert.equal((await post({ origin: "https://evil.test" })).status, 403);
  assert.equal((await post({})).status, 403, "no Origin: refused");
  assert.equal((await post({ origin: "https://app.test" })).status, 200);
  assert.equal((await post({ origin: "https://login.test" })).status, 200, "allowed origin");
  assert.equal((await post({ "sec-fetch-site": "same-origin" })).status, 200);
  assert.equal((await c(ctx({ method: "POST", headers: { host: "app.test", "content-type": "application/json", origin: "https://evil.test" } }), ok)).status, 200, "JSON needs CORS anyway: not checked");
  assert.equal((await c(ctx({ method: "GET", headers: { origin: "https://evil.test" } }), ok)).status, 200);
});

test("securityHeaders, logger, bodyLimit", async () => {
  const sh = await securityHeaders({ hsts: true, csp: "default-src 'self'" })(ctx(), async () => ({ status: 200, type: "", body: "", headers: { "x-frame-options": "DENY" } }));
  assert.equal(sh.headers["x-content-type-options"], "nosniff");
  assert.equal(sh.headers["x-frame-options"], "DENY", "a header the handler set stays");
  assert.equal(sh.headers["strict-transport-security"], "max-age=15552000; includeSubDomains");
  assert.equal(sh.headers["content-security-policy"], "default-src 'self'");
  const lines = [];
  await logger((l) => lines.push(l))(ctx({ method: "POST" }), ok);
  assert.match(lines[0], /^POST \/x 200 \d+\.\dms$/);
  const bl = bodyLimit({ max: 10 });
  assert.equal((await bl(ctx({ method: "POST", headers: { "content-length": "11" } }), ok)).status, 413);
  assert.equal((await bl(ctx({ method: "POST", headers: { "content-length": "10" } }), ok)).status, 200);
  assert.equal((await bl(ctx({ method: "POST", headers: { "transfer-encoding": "chunked" } }), ok)).status, 411);
  assert.equal((await bodyLimit({ max: 10, chunked: true })(ctx({ method: "POST", headers: { "transfer-encoding": "chunked" } }), ok)).status, 200);
});

test("endpoint(): use, derive and validation; action(): fail(400) with errors and values", async () => {
  const seen = [];
  const who = derive((c) => ({ user: c.header("x-user") }));
  const E = endpoint({ use: [who], body: v.object({ n: v.int({ min: 1 }) }) }, (c, { body }) => {
    seen.push(c.locals.user);
    return { double: body.n * 2 };
  });
  const r1 = toResult(await E(ctx({ method: "POST", headers: { "x-user": "ada", "content-type": "application/json" }, body: '{"n":2}' })));
  assert.deepEqual(JSON.parse(r1.body), { double: 4 });
  assert.deepEqual(seen, ["ada"]);
  const r2 = toResult(await E(ctx({ method: "POST", headers: { "content-type": "application/json" }, body: '{"n":0}' })));
  assert.equal(r2.status, 400);
  assert.deepEqual(JSON.parse(r2.body), { error: "invalid", where: "body", issues: [{ path: "n", message: "Must be at least 1" }] });
  assert.equal(toResult(await E(ctx({ method: "POST", headers: { "content-type": "application/json" }, body: "{" }))).status, 400);
  const formBody = toResult(await E(ctx({ method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: "n=5" })));
  assert.deepEqual(JSON.parse(formBody.body), { double: 10 }, "form fields read as numbers");
  const A = action({ form: v.object({ name: v.string({ min: 2 }), age: v.int() }) }, (_c, f) => ({ hi: f.name }));
  const fa = await A(ctx({ method: "POST", body: "name=A&age=x" }));
  assert.ok(fa instanceof ActionFailure);
  assert.equal(fa.status, 400);
  assert.deepEqual(fa.data.errors, { name: "At least 2 characters", age: "Not a number" });
  assert.deepEqual(fa.data.values, { name: "A", age: "x" });
  assert.deepEqual(await A(ctx({ method: "POST", body: "name=Ada&age=36" })), { hi: "Ada" });
});

test("JSON Schema (Standard JSON Schema): v describes its input and output; zod and valibot read the same way", async () => {
  const { jsonSchemaOf } = await import("../packages/kit/src/validate.ts");
  const S = v.object(
    {
      name: v.string({ min: 1, max: 20, pattern: /[a-z]+/ }),
      email: v.string({ email: true }),
      age: v.int({ min: 0 }).optional(),
      plan: v.enum(["free", "pro"]).default("free"),
      tags: v.array(v.string(), { max: 3 }),
      note: v.string().nullable(),
      photo: v.file({ types: ["image/png"] }).optional(),
    },
    { strict: true },
  );
  const input = jsonSchemaOf(S, "input");
  assert.deepEqual(input, {
    type: "object",
    properties: {
      name: { type: "string", minLength: 1, maxLength: 20, pattern: "^(?:[a-z]+)$" },
      email: { type: "string", format: "email" },
      age: { type: "integer", minimum: 0 },
      plan: { enum: ["free", "pro"], type: "string", default: "free" },
      tags: { type: "array", items: { type: "string" }, maxItems: 3 },
      note: { type: ["string", "null"] },
      photo: { type: "string", format: "binary", contentMediaType: "image/png" },
    },
    required: ["name", "email", "tags", "note"],
    additionalProperties: false,
  });
  assert.deepEqual(jsonSchemaOf(S, "output").required, ["name", "email", "plan", "tags", "note"], "a default is always there in the output");
  assert.equal(S["~standard"].jsonSchema.input({ target: "draft-07" }).$schema, "http://json-schema.org/draft-07/schema#");
  assert.throws(() => S["~standard"].jsonSchema.input({ target: "openapi-3.0" }), /openapi-3\.0/);
  assert.deepEqual(jsonSchemaOf(v.literal(3)), { const: 3, type: "integer" });

  assert.deepEqual(jsonSchemaOf(z.object({ a: z.string().min(1) })), { type: "object", properties: { a: { type: "string", minLength: 1 } }, required: ["a"] }, "zod 4: its own converter");
  const { toStandardJsonSchema } = await import("@valibot/to-json-schema");
  assert.deepEqual(jsonSchemaOf(toStandardJsonSchema(vb.object({ a: vb.string() }))).required, ["a"], "valibot through toStandardJsonSchema");
  assert.deepEqual(jsonSchemaOf(vb.string()), {}, "a schema that can't say: anything");
});

test("OpenAPI document: paths, parameters, bodies, responses; valid OpenAPI 3.1", async () => {
  const { document } = await import("../packages/kit/src/openapi.ts");
  const { Validator } = await import("@seriousme/openapi-schema-validator");
  const routes = [
    { path: "/api/items/:id", api: { GET: endpoint({ params: v.object({ id: v.int({ min: 1 }) }), response: v.object({ id: v.int() }), doc: { summary: "One item", tags: ["items"], responses: { 404: "Not found" } } }, () => ({ id: 1 })), DELETE: () => null } },
    { path: "/api/items", api: { GET: endpoint({ query: z.object({ q: z.string().optional(), tag: z.array(z.string()) }) }, () => []), POST: endpoint({ body: v.object({ title: v.string(), file: v.file() }) }, () => 1) } },
    { path: "/about", page: () => "" },
    { path: "/openapi.json", api: { GET: () => null } },
  ];
  const doc = document(routes, { path: "/openapi.json", docs: false, title: "T", version: "2.0.0", servers: [{ url: "https://api.example.com" }] });
  assert.deepEqual(Object.keys(doc.paths), ["/api/items/{id}", "/api/items"], "endpoints only, not the document itself or pages");
  const one = doc.paths["/api/items/{id}"];
  assert.deepEqual(one.get.parameters, [{ name: "id", in: "path", required: true, schema: { type: "integer", minimum: 1 } }]);
  assert.equal(one.get.operationId, "getApiItemsById");
  assert.equal(one.get.summary, "One item");
  assert.deepEqual(one.get.responses["200"].content["application/json"].schema, { type: "object", properties: { id: { type: "integer" } }, required: ["id"] });
  assert.ok(one.get.responses["400"] && one.get.responses["404"].description === "Not found");
  assert.deepEqual(one.delete.parameters[0].schema, { type: "string" }, "a plain handler: its path parameters as strings");
  const list = doc.paths["/api/items"];
  assert.deepEqual(list.get.parameters.map((p) => [p.name, !!p.required, p.explode ?? false]), [["q", false, false], ["tag", true, true]], "query from zod");
  assert.deepEqual(Object.keys(list.post.requestBody.content), ["application/json", "multipart/form-data"], "a file: multipart");
  const result = await new Validator().validate(doc);
  assert.ok(result.valid, JSON.stringify(result.errors));
});

test("session: sealed cookies (AES-GCM), tampering / expiry / other secrets refused, rotation; required(); passwords", async () => {
  const { seal, unseal, session, hashPassword, verifyPassword } = await import("../packages/kit/src/session.ts");
  const A = "a".repeat(32), B = "b".repeat(32);
  const t = await seal({ id: 1 }, A, 60);
  assert.doesNotMatch(Buffer.from(t, "base64url").toString("latin1") + t, /"id"/, "not readable");
  assert.deepEqual(await unseal(t, [A]), { id: 1 });
  assert.equal(await unseal(t.slice(0, -2) + (t.endsWith("A") ? "BB" : "AA"), [A]), null, "changed: refused");
  assert.equal(await unseal(t, [B]), null, "another secret: refused");
  assert.deepEqual(await unseal(t, [B, A]), { id: 1 }, "rotation: an old secret still opens it");
  assert.equal(await unseal(await seal({ id: 1 }, A, -1), [A]), null, "expired");
  assert.equal(await unseal("garbage", [A]), null);

  const ctx = (cookie) => {
    const out = {};
    return {
      out,
      locals: {},
      cookies: {
        get: (n) => (cookie && n === "wf_session" ? cookie : undefined),
        set: (n, v) => ((out.cookies ??= []).push(`${n}=${v}`)),
        delete: (n) => ((out.cookies ??= []).push(`${n}=; Max-Age=0`)),
      },
    };
  };
  assert.throws(() => session({ secret: "short" }), /32 characters/, "a short secret: refused when made");
  await assert.rejects(() => session({ secret: () => "short" }).read(ctx(t)), /32 characters/, "…or when read (a function)");
  const s = session({ secret: [B, A] });
  const signedIn = ctx(t);
  const r = await s.required()(signedIn, async () => ({ status: 200, type: "", body: null }));
  assert.equal(r.status, 200);
  assert.deepEqual(signedIn.locals.user, { id: 1 }, "required(): locals.user");
  await assert.rejects(() => s.required()(ctx(undefined), async () => ({})), (e) => e.status === 401);
  await assert.rejects(() => s.required({ redirect: "/login" })(ctx(undefined), async () => ({})), (e) => e.status === 303 && e.location === "/login");
  const fresh = ctx(undefined);
  const res = await s(fresh, async () => {
    fresh.locals.session.set({ id: 2 });
    return { status: 200, type: "", body: null };
  });
  assert.match(res.cookies[0], /^wf_session=[\w-]+$/, "set(): the cookie reaches the response once sealed");
  assert.deepEqual(await unseal(res.cookies[0].split("=")[1], [B]), { id: 2 }, "sealed with the first secret");
  const big = ctx(undefined);
  await assert.rejects(() => s(big, async () => (big.locals.session.set({ x: "y".repeat(5000) }), {})), /too large/);

  const h = await hashPassword("lovelace", 1000);
  assert.match(h, /^pbkdf2\$1000\$[\w-]{22}\$[\w-]{43}$/);
  assert.ok(await verifyPassword("lovelace", h));
  assert.ok(!(await verifyPassword("Lovelace", h)));
  assert.ok(!(await verifyPassword("lovelace", "nonsense")));
  assert.notEqual(await hashPassword("lovelace", 1000), h, "a new salt each time");
});
