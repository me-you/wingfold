// Sessions in a cookie, and password hashing — Web Crypto only, so the same
// on Node, Bun, Deno and Workers.
//
//   // lib/auth.server.ts
//   export const auth = session<{ id: number; name: string }>({ secret: env.SESSION_SECRET });
//
//   // hooks.ts: every request gets ctx.locals.session
//   export const handle = auth;
//   // an endpoint / action only for signed-in users: ctx.locals.user (typed), else 401
//   export const POST = endpoint({ use: [auth.required()] }, (ctx) => ctx.locals.user.name);
//   // a page: sent to the login page instead
//   export const handle = auth.required({ redirect: "/login" });   // +middleware.ts
//
//   ctx.locals.session.set({ id: 1, name: "ada" });   // signed in (the cookie is written)
//   ctx.locals.session.destroy();                      // signed out
//
// The cookie holds the data itself, encrypted and authenticated (AES-256-GCM,
// a key derived from the secret with HKDF): the browser can neither read nor
// change it. It expires with `maxAge` (inside the cookie too, so an old copy
// is refused). Several secrets: the first encrypts, all decrypt (rotation).
// About 4 KB fits in a cookie: keep ids, not records.

import { type Ctx, type Handle, type Result, error, redirect } from "./core.ts";
import type { Derived } from "./endpoint.ts";
import { type Infer, type StandardSchemaV1, validate } from "./validate.ts";

export interface SessionOptions {
  /** At least 32 characters. Several: the first encrypts, all are tried (rotation). A function: read per request (Workers' env). */
  secret: string | string[] | ((ctx: Ctx) => string | string[]);
  /** Cookie name (default `wf_session`). */
  cookie?: string;
  /** Seconds it lasts (default 7 days). */
  maxAge?: number;
  /** Renew the expiry on every request that has a session (default false). */
  rolling?: boolean;
  /** Checked when read: a session whose data no longer fits is dropped. */
  schema?: StandardSchemaV1;
  sameSite?: "lax" | "strict" | "none";
}

export interface Session<T> {
  /** The signed-in data, or null. */
  readonly data: T | null;
  /** Starts (or replaces) the session: writes the cookie. */
  set(data: T): void;
  /** Ends it: deletes the cookie. */
  destroy(): void;
}

export interface SessionHandle<T> extends Derived<{ session: Session<T> }> {
  /** Only with a session: adds `ctx.locals.user` (its data); else 401, or a redirect to `redirect`. */
  required(o?: { redirect?: string; message?: string }): Derived<{ session: Session<T>; user: T }>;
  /** Reads the session of a request (without being a middleware). */
  read(ctx: Ctx): Promise<T | null>;
}

const enc = new TextEncoder();
const dec = new TextDecoder();

const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
function unb64(s: string): Uint8Array<ArrayBuffer> | null {
  try {
    const bin = atob(s.replace(/-/g, "+").replace(/_/g, "/"));
    return Uint8Array.from(bin, (c) => c.charCodeAt(0)) as Uint8Array<ArrayBuffer>;
  } catch {
    return null;
  }
}

const keys = new Map<string, Promise<CryptoKey>>();

/** AES-GCM key of a secret (HKDF-SHA-256), made once. */
function keyOf(secret: string): Promise<CryptoKey> {
  let k = keys.get(secret);
  if (!k) {
    k = crypto.subtle
      .importKey("raw", enc.encode(secret), "HKDF", false, ["deriveKey"])
      .then((base) => crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt: enc.encode("wf-session"), info: enc.encode("aes-256-gcm") }, base, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]));
    keys.set(secret, k);
  }
  return k;
}

function secretsOf(o: SessionOptions, ctx: Ctx): string[] {
  const s = typeof o.secret === "function" ? o.secret(ctx) : o.secret;
  const list = Array.isArray(s) ? s : [s];
  if (!list.length || list.some((x) => typeof x !== "string" || x.length < 32)) throw new Error("session: the secret must be at least 32 characters (pass a random value in an environment variable)");
  return list;
}

/** `{ d: data, e: expiry (seconds) }` → iv + ciphertext, base64url. */
export async function seal(value: unknown, secret: string, maxAge: number): Promise<string> {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const body = enc.encode(JSON.stringify({ d: value, e: Math.floor(Date.now() / 1000) + maxAge }));
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await keyOf(secret), body));
  const out = new Uint8Array(12 + ct.length);
  out.set(iv);
  out.set(ct, 12);
  return b64(out);
}

/** The value, or null (not ours, changed, expired). */
export async function unseal(token: string, secrets: string[]): Promise<unknown> {
  const raw = unb64(token);
  if (!raw || raw.length < 12 + 16) return null;
  for (const s of secrets) {
    try {
      const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: raw.subarray(0, 12) }, await keyOf(s), raw.subarray(12));
      const { d, e } = JSON.parse(dec.decode(plain)) as { d: unknown; e: number };
      return e > Date.now() / 1000 ? d : null;
    } catch {
      // Another secret, or not ours.
    }
  }
  return null;
}

export function session<T extends object>(o: SessionOptions & { schema?: StandardSchemaV1<unknown, T> }): SessionHandle<T> {
  // A fixed secret is checked at once (a mistake shows when the server starts).
  if (typeof o.secret !== "function") secretsOf(o, null as unknown as Ctx);
  const name = o.cookie ?? "wf_session";
  const maxAge = o.maxAge ?? 7 * 24 * 3600;
  const cookieOpts = { path: "/", httpOnly: true, sameSite: o.sameSite ?? "lax", maxAge } as const;
  const read = async (ctx: Ctx): Promise<T | null> => {
    const token = ctx.cookies.get(name);
    if (!token) return null;
    let data = await unseal(token, secretsOf(o, ctx));
    if (data != null && o.schema) {
      const r = await validate(o.schema, data);
      data = r.ok ? r.value : null;
    }
    return (data ?? null) as T | null;
  };
  const open = async (ctx: Ctx): Promise<Session<T>> => {
    const existing = (ctx.locals as { session?: Session<T> }).session;
    if (existing) return existing;
    let data: T | null = await read(ctx);
    const secrets = secretsOf(o, ctx);
    // A cookie is written when the response goes (set → sealed then).
    let pending: Promise<void> | null = null;
    const write = (v: T | null) => {
      pending = v === null ? (ctx.cookies.delete(name, { path: "/" }), Promise.resolve()) : seal(v, secrets[0], maxAge).then((t) => {
        if (t.length > 4000) throw new Error("session: the data is too large (a cookie holds about 4 KB; store only an id or similar)");
        ctx.cookies.set(name, t, cookieOpts);
      });
    };
    const s: Session<T> & { flush(): Promise<void> | null } = {
      get data() {
        return data;
      },
      set(v: T) {
        data = v;
        write(v);
      },
      destroy() {
        data = null;
        write(null);
      },
      flush: () => pending,
    };
    if (o.rolling && data) write(data);
    return s;
  };
  // Waits for a cookie being sealed, and makes sure the response carries it
  // (around hooks.ts the response took the cookies before it was sealed).
  const around = async (ctx: Ctx, next: () => Promise<Result | Response>, s: Session<T>) => {
    const r = await next();
    await (s as Session<T> & { flush(): Promise<void> | null }).flush();
    const lines = (ctx as { out?: { cookies?: string[] } }).out?.cookies?.filter((l) => l.startsWith(name + "=")) ?? [];
    if (lines.length && !(r instanceof Response)) {
      const have = new Set(r.cookies ?? []);
      const add = lines.filter((l) => !have.has(l));
      if (add.length) r.cookies = [...(r.cookies ?? []), ...add];
    }
    return r;
  };
  const handle = (async (ctx, next) => {
    const s = await open(ctx);
    Object.assign(ctx.locals, { session: s });
    return around(ctx, next, s);
  }) as SessionHandle<T>;
  handle.read = read;
  handle.required = (r = {}) =>
    (async (ctx, next) => {
      const s = await open(ctx);
      if (!s.data) {
        if (r.redirect) redirect(303, r.redirect);
        error(401, r.message ?? "Login required");
      }
      Object.assign(ctx.locals, { session: s, user: s.data });
      return around(ctx, next, s);
    }) as Handle as Derived<{ session: Session<T>; user: T }>;
  return handle;
}

/** What `session()` holds, from its schema. */
export type SessionData<S> = S extends StandardSchemaV1 ? Infer<S> : never;

// ---------------------------------------------------------------- passwords

const ITERATIONS = 600_000;

/** PBKDF2-SHA-256 (600,000 rounds, a random salt): `pbkdf2$600000$<salt>$<hash>`. */
export async function hashPassword(password: string, iterations = ITERATIONS): Promise<string> {
  const salt = crypto.getRandomValues(new Uint8Array(16));
  return `pbkdf2$${iterations}$${b64(salt)}$${b64(await derive(password, salt, iterations))}`;
}

/** Whether `password` is the one `hashPassword` made `stored` from (compared in constant time). */
export async function verifyPassword(password: string, stored: string): Promise<boolean> {
  const [kind, n, salt, hash] = stored.split("$");
  const s = salt && unb64(salt);
  const h = hash && unb64(hash);
  if (kind !== "pbkdf2" || !s || !h || !(Number(n) > 0)) return false;
  const got = await derive(password, s, Number(n));
  let diff = got.length ^ h.length;
  for (let i = 0; i < got.length; i++) diff |= got[i] ^ (h[i] ?? 0);
  return diff === 0;
}

async function derive(password: string, salt: Uint8Array<ArrayBuffer>, iterations: number): Promise<Uint8Array> {
  const key = await crypto.subtle.importKey("raw", enc.encode(password), "PBKDF2", false, ["deriveBits"]);
  return new Uint8Array(await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt, iterations }, key, 256));
}
