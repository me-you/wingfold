// The OpenAPI 3.1 document of an app's endpoints, made from what `endpoint()`
// was given: route parameters, query, body (and `response` / `doc`, for the
// document only). Turned on in app/wf.json (`"openapi"`): the build adds a
// route that serves it, and, if asked, a page that shows it (Swagger UI).
//
// Schemas are read through Standard JSON Schema: Wingfold's `v`, zod 4, ArkType,
// valibot (`toStandardJsonSchema`). Others are described as "anything".
// Plain `export function GET(ctx)` handlers are listed with their path only.

import type { Result, Route } from "./core.ts";
import { Answer, type EndpointDoc } from "./endpoint.ts";
import { jsonSchemaOf } from "./validate.ts";

export interface OpenApiConfig {
  /** Where the document is served (default `/openapi.json`). */
  path: string;
  /** Where Swagger UI is served (`false`: nowhere). */
  docs: string | false;
  title: string;
  version: string;
  description?: string;
  servers?: { url: string; description?: string }[];
}

type Json = Record<string, unknown>;

interface Spec {
  params?: unknown;
  query?: unknown;
  body?: unknown;
  response?: unknown;
  doc?: EndpointDoc;
}

const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] as const;

/** `/api/todos/:id` → `/api/todos/{id}` */
const openPath = (path: string) => path.replace(/:(\w+)/g, "{$1}");

/** `GET` `/api/todos/:id` → `getApiTodosById` */
function operationId(method: string, path: string): string {
  const words = path
    .split("/")
    .filter(Boolean)
    .map((s) => (s.startsWith(":") ? "By " + s.slice(1) : s))
    .join(" ")
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean);
  return method.toLowerCase() + words.map((w) => w[0].toUpperCase() + w.slice(1)).join("");
}

/** What a 400 for invalid input looks like (endpoint.ts: InvalidBody). */
const INVALID: Json = {
  type: "object",
  properties: {
    error: { const: "invalid" },
    where: { enum: ["params", "query", "body"] },
    issues: { type: "array", items: { type: "object", properties: { path: { type: "string" }, message: { type: "string" } }, required: ["path", "message"] } },
  },
  required: ["error", "where", "issues"],
};

function operation(method: string, path: string, spec: Spec | undefined): Json {
  const op: Json = { operationId: operationId(method, path) };
  const doc = spec?.doc;
  if (doc?.summary) op.summary = doc.summary;
  if (doc?.description) op.description = doc.description;
  if (doc?.tags?.length) op.tags = doc.tags;
  if (doc?.deprecated) op.deprecated = true;

  const parameters: Json[] = [];
  const params = jsonSchemaOf(spec?.params) as { properties?: Record<string, Json> };
  for (const [, name] of path.matchAll(/:(\w+)/g)) {
    parameters.push({ name, in: "path", required: true, schema: params.properties?.[name] ?? { type: "string" } });
  }
  if (spec?.query) {
    const q = jsonSchemaOf(spec.query) as { properties?: Record<string, Json>; required?: string[] };
    for (const [name, schema] of Object.entries(q.properties ?? {})) {
      const p: Json = { name, in: "query", schema };
      if (q.required?.includes(name)) p.required = true;
      // Arrays: `?tag=a&tag=b`.
      if (schema.type === "array") Object.assign(p, { style: "form", explode: true });
      parameters.push(p);
    }
  }
  if (parameters.length) op.parameters = parameters;

  if (spec?.body) {
    const schema = jsonSchemaOf(spec.body);
    const content: Json = { "application/json": { schema } };
    // Forms too (strings read as numbers / booleans); files only in multipart.
    const text = JSON.stringify(schema);
    if (text.includes('"format":"binary"')) content["multipart/form-data"] = { schema };
    else content["application/x-www-form-urlencoded"] = { schema };
    op.requestBody = { required: true, content };
  }

  const responses: Json = {};
  const out = spec?.response ? jsonSchemaOf(spec.response, "output") : null;
  responses["200"] = out ? { description: "OK", content: { "application/json": { schema: out } } } : { description: "OK" };
  if (spec?.params || spec?.query || spec?.body) responses["400"] = { description: "Invalid input", content: { "application/json": { schema: INVALID } } };
  for (const [status, description] of Object.entries(doc?.responses ?? {})) {
    responses[status] = { description, content: { "application/json": { schema: { type: "object", properties: { message: { type: "string" } } } } } };
  }
  op.responses = responses;
  return op;
}

/** The document for these routes. */
export function document(routes: Route[], cfg: OpenApiConfig): Json {
  const paths: Json = {};
  for (const r of routes) {
    if (!r.api || r.path === cfg.path || r.path === cfg.docs) continue;
    const item: Json = {};
    for (const m of METHODS) {
      const h = r.api[m] as ({ "~spec"?: Spec } & ((...a: never[]) => unknown)) | undefined;
      if (h) item[m.toLowerCase()] = operation(m, r.path, h["~spec"]);
    }
    if (Object.keys(item).length) paths[openPath(r.path)] = item;
  }
  const info: Json = { title: cfg.title, version: cfg.version };
  if (cfg.description) info.description = cfg.description;
  const doc: Json = { openapi: "3.1.0", info };
  if (cfg.servers?.length) doc.servers = cfg.servers;
  doc.paths = paths;
  return doc;
}

const cache = new WeakMap<Route[], string>();

/** GET of the document (made once, on the first request). */
export function openapi(routes: Route[], cfg: OpenApiConfig): Answer {
  let body = cache.get(routes);
  if (body === undefined) cache.set(routes, (body = JSON.stringify(document(routes, cfg))));
  return new Answer({ status: 200, type: "application/json; charset=utf-8", body, headers: { "access-control-allow-origin": "*" } } satisfies Result);
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);

/** The page that shows it: Swagger UI, from jsDelivr. */
export function openapiDocs(cfg: OpenApiConfig): Answer {
  const ui = "https://cdn.jsdelivr.net/npm/swagger-ui-dist@5";
  const body =
    '<!doctype html><html lang="ja"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">' +
    `<title>${esc(cfg.title)}</title><link rel="stylesheet" href="${ui}/swagger-ui.css"></head>` +
    `<body><div id="swagger-ui"></div><script src="${ui}/swagger-ui-bundle.js"></script>` +
    `<script>SwaggerUIBundle({ url: ${JSON.stringify(cfg.path).replace(/</g, "\\u003c")}, dom_id: "#swagger-ui" });</script></body></html>`;
  return new Answer({ status: 200, type: "text/html; charset=utf-8", body });
}
