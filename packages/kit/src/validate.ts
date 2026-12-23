// Input validation for endpoints and form actions: any Standard Schema
// (https://standardschema.dev — zod, valibot, ArkType, …) and Wingfold's own `v`,
// which is one too.
//
//   const Todo = v.object({ title: v.string({ min: 1, max: 100 }), done: v.boolean() });
//   type Todo = Infer<typeof Todo>;

/** The Standard Schema interface (v1), as zod / valibot / ArkType implement it. */
export interface StandardSchemaV1<Input = unknown, Output = Input> {
  readonly "~standard": {
    readonly version: 1;
    readonly vendor: string;
    readonly validate: (value: unknown) => StandardResult<Output> | Promise<StandardResult<Output>>;
    readonly types?: { readonly input: Input; readonly output: Output };
  };
}

/**
 * Standard JSON Schema (v1): a schema that can describe itself as JSON
 * Schema (zod 4, ArkType, valibot through `toStandardJsonSchema`, Wingfold's `v`).
 * Used for the OpenAPI document.
 */
export interface StandardJSONSchemaV1 {
  readonly "~standard": {
    readonly jsonSchema?: {
      readonly input: (o: { readonly target: string }) => Record<string, unknown>;
      readonly output: (o: { readonly target: string }) => Record<string, unknown>;
    };
  };
}

/** JSON Schema (draft 2020-12, without `$schema`) of a schema's input or output; `{}` when it can't say. */
export function jsonSchemaOf(schema: unknown, io: "input" | "output" = "input"): Record<string, unknown> {
  const conv = (schema as Partial<StandardJSONSchemaV1> | undefined)?.["~standard"]?.jsonSchema;
  if (!conv) return {};
  try {
    const { $schema: _, ...rest } = conv[io]({ target: "draft-2020-12" });
    return rest;
  } catch {
    return {};
  }
}

export type StandardResult<O> = { readonly value: O; readonly issues?: undefined } | { readonly issues: ReadonlyArray<StandardIssue> };

export interface StandardIssue {
  readonly message: string;
  readonly path?: ReadonlyArray<PropertyKey | { readonly key: PropertyKey }>;
}

/** What a schema accepts / gives. */
export type Infer<S> = S extends { readonly "~standard": { readonly types?: { readonly output: infer O } } } ? O : S extends StandardSchemaV1<unknown, infer O> ? O : never;
export type InferInput<S> = S extends { readonly "~standard": { readonly types?: { readonly input: infer I } } } ? I : S extends StandardSchemaV1<infer I, unknown> ? I : never;

/** One problem with the input: where (`"items.0.title"`, `""` for the whole) and what. */
export interface Issue {
  path: string;
  message: string;
}

export type Validated<O> = { ok: true; value: O } | { ok: false; issues: Issue[] };

/** Runs any Standard Schema. */
export async function validate<S extends StandardSchemaV1>(schema: S, value: unknown): Promise<Validated<Infer<S>>> {
  const std = schema?.["~standard"];
  if (!std || std.version !== 1 || typeof std.validate !== "function") throw new TypeError("not a Standard Schema (v1): " + String(schema));
  const r = await std.validate(value);
  if (r.issues) return { ok: false, issues: r.issues.map(toIssue) };
  return { ok: true, value: r.value as Infer<S> };
}

function toIssue(i: StandardIssue): Issue {
  const path = (i.path ?? []).map((p) => String(typeof p === "object" && p !== null ? p.key : p)).join(".");
  return { path, message: i.message };
}

// ------------------------------------------------------------------ v

/**
 * Wingfold's own schemas: small, no dependencies, Standard Schema v1.
 * Strings from a form or a query (`"42"`, `"on"`) are read as numbers and
 * booleans where the schema says so (`coerce`, on by default for those inputs).
 */
type Json = Record<string, unknown>;
type IO = "input" | "output";
const DRAFTS: Record<string, string> = { "draft-2020-12": "https://json-schema.org/draft/2020-12/schema", "draft-07": "http://json-schema.org/draft-07/schema#" };

export abstract class Schema<O, I = O> implements StandardSchemaV1<I, O>, StandardJSONSchemaV1 {
  declare readonly "~types"?: O;
  /** @internal (value, path, issues, coerce strings) → the output, or `undefined` with issues added. */
  abstract check(value: unknown, path: string, issues: Issue[], coerce: boolean): O | undefined;
  /** @internal Its JSON Schema (input: what a caller sends; output: what the check gives). */
  abstract json(io: IO): Json;
  /** @internal A key of an object that may be left out (input) / may be missing (output). */
  absent(_io: IO): boolean {
    return false;
  }

  readonly "~standard": StandardSchemaV1<I, O>["~standard"] & StandardJSONSchemaV1["~standard"] = {
    version: 1 as const,
    vendor: "wingfold",
    validate: (value: unknown): StandardResult<O> => {
      const issues: Issue[] = [];
      const out = this.check(value, "", issues, false);
      return issues.length ? { issues: issues.map((i) => ({ message: i.message, path: i.path ? i.path.split(".") : undefined })) } : { value: out as O };
    },
    jsonSchema: {
      input: (o: { readonly target: string }) => this.jsonFor(o.target, "input"),
      output: (o: { readonly target: string }) => this.jsonFor(o.target, "output"),
    },
  };

  private jsonFor(target: string, io: IO): Json {
    const uri = DRAFTS[target];
    if (!uri) throw new Error(`wingfold: JSON Schema ${target} is not supported (draft-2020-12 / draft-07)`);
    return { $schema: uri, ...this.json(io) };
  }

  /** Throws nothing: `{ ok, value }` or `{ ok: false, issues }`. `coerce`: read strings as numbers / booleans. */
  parse(value: unknown, opts: { coerce?: boolean } = {}): Validated<O> {
    const issues: Issue[] = [];
    const out = this.check(value, "", issues, opts.coerce ?? false);
    return issues.length ? { ok: false, issues } : { ok: true, value: out as O };
  }

  optional(): Schema<O | undefined, I | undefined> {
    return new Optional<O, I>(this);
  }

  nullable(): Schema<O | null, I | null> {
    return new Nullable<O, I>(this);
  }

  /** A value when the input is missing (`undefined` / `""` from a form): callers may leave it out. */
  default(value: O): Schema<O, I | undefined> {
    return new Default<O, I>(this, value);
  }

  /** An extra check: `v.string().refine((s) => s !== "admin", "That name is not allowed")`. */
  refine(ok: (value: O) => boolean, message: string): Schema<O, I> {
    return new Refine<O, I>(this, ok, message);
  }
}

const join = (path: string, key: string | number) => (path ? path + "." + key : String(key));
const missing = (v: unknown) => v === undefined;

class Optional<O, I> extends Schema<O | undefined, I | undefined> {
  inner: Schema<O, I>;
  constructor(inner: Schema<O, I>) {
    super();
    this.inner = inner;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    if (missing(v) || (coerce && v === "")) return undefined;
    return this.inner.check(v, path, issues, coerce);
  }
  json(io: IO) {
    return this.inner.json(io);
  }
  absent() {
    return true;
  }
}

class Nullable<O, I> extends Schema<O | null, I | null> {
  inner: Schema<O, I>;
  constructor(inner: Schema<O, I>) {
    super();
    this.inner = inner;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    return v === null ? null : this.inner.check(v, path, issues, coerce);
  }
  json(io: IO): Json {
    const j = this.inner.json(io);
    if (typeof j.type === "string") return { ...j, type: [j.type, "null"] };
    if (Array.isArray(j.enum)) return { ...j, enum: [...j.enum, null] };
    return { anyOf: [j, { type: "null" }] };
  }
  absent(io: IO) {
    return this.inner.absent(io);
  }
}

class Default<O, I> extends Schema<O, I | undefined> {
  inner: Schema<O, I>;
  value: O;
  constructor(inner: Schema<O, I>, value: O) {
    super();
    this.inner = inner;
    this.value = value;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    if (missing(v) || (coerce && v === "")) return this.value;
    return this.inner.check(v, path, issues, coerce);
  }
  json(io: IO): Json {
    return { ...this.inner.json(io), default: this.value };
  }
  absent(io: IO) {
    return io === "input";
  }
}

class Refine<O, I> extends Schema<O, I> {
  inner: Schema<O, I>;
  ok: (v: O) => boolean;
  message: string;
  constructor(inner: Schema<O, I>, ok: (v: O) => boolean, message: string) {
    super();
    this.inner = inner;
    this.ok = ok;
    this.message = message;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    const before = issues.length;
    const out = this.inner.check(v, path, issues, coerce);
    if (issues.length === before && !this.ok(out as O)) issues.push({ path, message: this.message });
    return out;
  }
  json(io: IO) {
    return this.inner.json(io);
  }
  absent(io: IO) {
    return this.inner.absent(io);
  }
}

export interface StringOptions {
  min?: number;
  max?: number;
  /** Whole string must match. */
  pattern?: RegExp;
  email?: boolean;
  url?: boolean;
  /** Trim spaces first (default true). */
  trim?: boolean;
  message?: string;
}

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

class Str extends Schema<string> {
  o: StringOptions;
  constructor(o: StringOptions) {
    super();
    this.o = o;
  }
  check(v: unknown, path: string, issues: Issue[]) {
    if (typeof v !== "string") return void issues.push({ path, message: this.o.message ?? (missing(v) ? "Required" : "Not a string") });
    const s = this.o.trim === false ? v : v.trim();
    const n = [...s].length;
    const bad = (m: string) => void issues.push({ path, message: this.o.message ?? m });
    if (this.o.min !== undefined && n < this.o.min) return this.o.min === 1 ? bad("Required") : bad(`At least ${this.o.min} characters`);
    if (this.o.max !== undefined && n > this.o.max) return bad(`At most ${this.o.max} characters`);
    if (this.o.email && !EMAIL.test(s)) return bad("Not an email address");
    if (this.o.url && !URL.canParse?.(s)) return bad("Not a URL");
    if (this.o.pattern && !new RegExp(`^(?:${this.o.pattern.source})$`, this.o.pattern.flags).test(s)) return bad("Invalid format");
    return s;
  }
  json(): Json {
    const j: Json = { type: "string" };
    if (this.o.min !== undefined) j.minLength = this.o.min;
    if (this.o.max !== undefined) j.maxLength = this.o.max;
    if (this.o.pattern) j.pattern = `^(?:${this.o.pattern.source})$`;
    if (this.o.email) j.format = "email";
    if (this.o.url) j.format = "uri";
    return j;
  }
}

export interface NumberOptions {
  min?: number;
  max?: number;
  int?: boolean;
  message?: string;
}

class Num extends Schema<number> {
  o: NumberOptions;
  constructor(o: NumberOptions) {
    super();
    this.o = o;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    let n = v;
    if (coerce && typeof v === "string" && v.trim() !== "") n = Number(v);
    const bad = (m: string) => void issues.push({ path, message: this.o.message ?? m });
    if (typeof n !== "number" || !Number.isFinite(n)) return bad(missing(v) || v === "" ? "Required" : "Not a number");
    if (this.o.int && !Number.isInteger(n)) return bad("Must be an integer");
    if (this.o.min !== undefined && n < this.o.min) return bad(`Must be at least ${this.o.min}`);
    if (this.o.max !== undefined && n > this.o.max) return bad(`Must be at most ${this.o.max}`);
    return n;
  }
  json(): Json {
    const j: Json = { type: this.o.int ? "integer" : "number" };
    if (this.o.min !== undefined) j.minimum = this.o.min;
    if (this.o.max !== undefined) j.maximum = this.o.max;
    return j;
  }
}

class Bool extends Schema<boolean> {
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    if (typeof v === "boolean") return v;
    // A checkbox: present ("on") or absent.
    if (coerce && (v === undefined || typeof v === "string")) return v !== undefined && v !== "" && v !== "false" && v !== "off" && v !== "0";
    issues.push({ path, message: "Not a boolean" });
  }
  json(): Json {
    return { type: "boolean" };
  }
}

class Lit<const T extends string | number | boolean> extends Schema<T> {
  values: readonly T[];
  constructor(values: readonly T[]) {
    super();
    this.values = values;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    const hit = this.values.find((x) => x === v || (coerce && typeof v === "string" && String(x) === v));
    if (hit !== undefined) return hit;
    issues.push({ path, message: `Must be one of ${this.values.map((x) => JSON.stringify(x)).join(", ")}` });
  }
  json(): Json {
    const types = [...new Set(this.values.map((x) => (typeof x === "number" ? (Number.isInteger(x) ? "integer" : "number") : typeof x)))];
    const j: Json = this.values.length === 1 ? { const: this.values[0] } : { enum: [...this.values] };
    if (types.length === 1) j.type = types[0];
    return j;
  }
}

class Arr<O, I> extends Schema<O[], I[]> {
  item: Schema<O, I>;
  o: { min?: number; max?: number };
  constructor(item: Schema<O, I>, o: { min?: number; max?: number }) {
    super();
    this.item = item;
    this.o = o;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    // From a form, one value of a repeated field is not an array.
    const list = Array.isArray(v) ? v : coerce && v !== undefined ? [v] : coerce ? [] : null;
    if (!list) return void issues.push({ path, message: "Not an array" });
    if (this.o.min !== undefined && list.length < this.o.min) return void issues.push({ path, message: `At least ${this.o.min} items` });
    if (this.o.max !== undefined && list.length > this.o.max) return void issues.push({ path, message: `At most ${this.o.max} items` });
    return list.map((x, i) => this.item.check(x, join(path, i), issues, coerce)) as O[];
  }
  json(io: IO): Json {
    const j: Json = { type: "array", items: this.item.json(io) };
    if (this.o.min !== undefined) j.minItems = this.o.min;
    if (this.o.max !== undefined) j.maxItems = this.o.max;
    return j;
  }
}

type Shape = Record<string, Schema<unknown, unknown>>;
type Optionals<S extends Shape> = { [K in keyof S]: undefined extends Infer<S[K]> ? K : never }[keyof S];
export type ObjectOf<S extends Shape> = { [K in Exclude<keyof S, Optionals<S>>]: Infer<S[K]> } & { [K in Optionals<S>]?: Infer<S[K]> } extends infer T ? { [K in keyof T]: T[K] } : never;
type InOptionals<S extends Shape> = { [K in keyof S]: undefined extends InferInput<S[K]> ? K : never }[keyof S];
/** What a caller sends for `v.object(shape)` (keys with a default may be left out). */
export type ObjectIn<S extends Shape> = { [K in Exclude<keyof S, InOptionals<S>>]: InferInput<S[K]> } & { [K in InOptionals<S>]?: InferInput<S[K]> } extends infer T ? { [K in keyof T]: T[K] } : never;

class Obj<S extends Shape> extends Schema<ObjectOf<S>, ObjectIn<S>> {
  readonly shape: S;
  strict: boolean;
  constructor(shape: S, strict: boolean) {
    super();
    this.shape = shape;
    this.strict = strict;
  }
  check(v: unknown, path: string, issues: Issue[], coerce: boolean) {
    if (typeof v !== "object" || v === null || Array.isArray(v)) return void issues.push({ path, message: "Not an object" });
    const out: Record<string, unknown> = {};
    for (const [k, s] of Object.entries(this.shape)) {
      const x = s.check((v as Record<string, unknown>)[k], join(path, k), issues, coerce);
      if (x !== undefined) out[k] = x;
    }
    if (this.strict) for (const k of Object.keys(v)) if (!(k in this.shape)) issues.push({ path: join(path, k), message: "Unknown field" });
    return out as ObjectOf<S>;
  }
  json(io: IO): Json {
    const properties: Json = {};
    const required: string[] = [];
    for (const [k, s] of Object.entries(this.shape)) {
      properties[k] = s.json(io);
      if (!s.absent(io)) required.push(k);
    }
    const j: Json = { type: "object", properties };
    if (required.length) j.required = required;
    if (this.strict) j.additionalProperties = false;
    return j;
  }
}

class Custom<O> extends Schema<O> {
  test: (v: unknown) => v is O;
  message: string;
  schema: Json;
  constructor(test: (v: unknown) => v is O, message: string, schema: Json = {}) {
    super();
    this.test = test;
    this.message = message;
    this.schema = schema;
  }
  json(): Json {
    return this.schema;
  }
  check(v: unknown, path: string, issues: Issue[]) {
    if (this.test(v)) return v;
    issues.push({ path, message: this.message });
  }
}

export const v = {
  string: (o: StringOptions = {}): Schema<string> => new Str(o),
  number: (o: NumberOptions = {}): Schema<number> => new Num(o),
  int: (o: Omit<NumberOptions, "int"> = {}): Schema<number> => new Num({ ...o, int: true }),
  boolean: (): Schema<boolean> => new Bool(),
  /** One of the values: `v.enum(["low", "high"])`. */
  enum: <const T extends string | number | boolean>(values: readonly T[]): Schema<T> => new Lit(values),
  literal: <const T extends string | number | boolean>(value: T): Schema<T> => new Lit([value]),
  array: <O, I>(item: Schema<O, I>, o: { min?: number; max?: number } = {}): Schema<O[], I[]> => new Arr(item, o),
  /** Unknown keys are dropped (`strict: true`: they are an issue). */
  object: <S extends Shape>(shape: S, o: { strict?: boolean } = {}): Schema<ObjectOf<S>, ObjectIn<S>> & { shape: S } => new Obj(shape, o.strict ?? false),
  /** An uploaded file (multipart forms). */
  file: (o: { maxBytes?: number; types?: string[] } = {}): Schema<File> =>
    new Custom<File>(
      (x): x is File => typeof File !== "undefined" && x instanceof File && (o.maxBytes === undefined || x.size <= o.maxBytes) && (!o.types || o.types.includes(x.type)),
      o.maxBytes !== undefined || o.types ? "Wrong file type or size" : "Not a file",
      { type: "string", format: "binary", ...(o.types?.length === 1 ? { contentMediaType: o.types[0] } : {}) },
    ),
  /** Anything that passes `test` (`schema`: its JSON Schema, for the OpenAPI document). */
  custom: <O>(test: (v: unknown) => v is O, message = "Invalid format", schema: Record<string, unknown> = {}): Schema<O> => new Custom(test, message, schema),
};

/**
 * A form's fields as an object for a schema: repeated names become arrays,
 * `a.b` and `items.0.title` become nested objects / arrays.
 */
export function formObject(form: FormData): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [name, value] of form) {
    const keys = name.replace(/\[\]$/, "").split(".");
    let at: Record<string, unknown> = out;
    for (let i = 0; i < keys.length - 1; i++) {
      const k = keys[i];
      if (typeof at[k] !== "object" || at[k] === null) at[k] = /^\d+$/.test(keys[i + 1]) ? [] : {};
      at = at[k] as Record<string, unknown>;
    }
    const last = keys[keys.length - 1];
    if (last in at) at[last] = Array.isArray(at[last]) ? [...(at[last] as unknown[]), value] : [at[last], value];
    else at[last] = name.endsWith("[]") ? [value] : value;
  }
  return out;
}

/** A query string as an object for a schema (repeated names become arrays). */
export function queryObject(q: URLSearchParams): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const k of new Set(q.keys())) {
    const all = q.getAll(k);
    out[k] = all.length > 1 ? all : all[0];
  }
  return out;
}

/**
 * Validates with coercion when the schema is Wingfold's (form, query and params are
 * strings): other Standard Schemas get the value as it is (zod: `z.coerce`).
 */
export async function check<S extends StandardSchemaV1>(schema: S, value: unknown, coerce: boolean): Promise<Validated<Infer<S>>> {
  if (schema instanceof Schema) return schema.parse(value, { coerce }) as Validated<Infer<S>>;
  return validate(schema, value);
}
