// The server's environment variables, as app/wf.json "env" declares them
// (app/$env.server.ts calls this): read, checked, typed.
//
// Node, Bun and Deno: read when the server starts — a missing or wrong value
// stops it with the list. Workers: the env of the first request (the
// adapter hands it over), checked on first use.

export interface EnvVar {
  type?: "string" | "int" | "number" | "boolean" | "url" | "enum";
  values?: string[];
  optional?: boolean;
  default?: string | number | boolean;
  /** Length of a string, value of a number. */
  min?: number;
  max?: number;
}

type Source = Record<string, unknown>;

/** Where the values are: the Workers env (set by its adapter), process.env, Deno.env. */
function source(): Source | null {
  const g = globalThis as { __wf_env?: Source; process?: { env: Source }; Deno?: { env: { toObject(): Source } } };
  if (g.__wf_env) return g.__wf_env;
  if (g.process?.env) return g.process.env;
  try {
    return g.Deno?.env.toObject() ?? null;
  } catch {
    // Deno without --allow-env.
    return null;
  }
}

function parse(name: string, raw: string, s: EnvVar): unknown {
  const range = (n: number, what: string) => {
    if (s.min !== undefined && n < s.min) throw `${name}: the ${what} must be at least ${s.min}`;
    if (s.max !== undefined && n > s.max) throw `${name}: the ${what} must be at most ${s.max}`;
  };
  switch (s.type ?? "string") {
    case "int": {
      if (!/^\s*-?\d+\s*$/.test(raw)) throw `${name} must be an integer`;
      const n = Number(raw);
      range(n, "value");
      return n;
    }
    case "number": {
      const n = Number(raw);
      if (raw.trim() === "" || !Number.isFinite(n)) throw `${name} must be a number`;
      range(n, "value");
      return n;
    }
    case "boolean": {
      const v = raw.trim().toLowerCase();
      if (["true", "1", "yes", "on"].includes(v)) return true;
      if (["false", "0", "no", "off", ""].includes(v)) return false;
      throw `${name} must be true or false`;
    }
    case "enum":
      if (!s.values?.includes(raw)) throw `${name} must be one of ${s.values?.join(" / ")}`;
      return raw;
    case "url":
      if (!URL.canParse(raw)) throw `${name} must be a URL`;
      return raw;
    default:
      range([...raw].length, "length");
      return raw;
  }
}

function check(spec: Record<string, EnvVar>, from: Source): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const problems: string[] = [];
  for (const [name, s] of Object.entries(spec)) {
    const raw = from[name];
    if (raw === undefined || raw === "") {
      if (s.default !== undefined) out[name] = s.default;
      else if (s.optional) out[name] = undefined;
      else problems.push(`${name} is missing`);
      continue;
    }
    try {
      // Workers bindings may be numbers / booleans already (vars in wrangler.toml).
      out[name] = typeof raw === "string" ? parse(name, raw, s) : raw;
    } catch (e) {
      problems.push(String(e));
    }
  }
  if (problems.length) throw new Error("invalid environment variables (\"env\" in app/wf.json):\n  " + problems.join("\n  "));
  return Object.freeze(out);
}

/** The variables of `spec`, checked: now if the environment is there, else on first use (Workers). */
export function readEnv<T>(spec: Record<string, EnvVar>): T {
  // Workers: the bindings come with the first request (process.env, if any, may not have them).
  const workers = (globalThis as { navigator?: { userAgent?: string } }).navigator?.userAgent === "Cloudflare-Workers";
  const now = workers ? null : source();
  if (now) return check(spec, now) as T;
  let values: Record<string, unknown> | null = null;
  const get = () => {
    if (values) return values;
    const s = source();
    if (!s) throw new Error("cannot read the environment variables (on Workers, use them after the first request)");
    return (values = check(spec, s));
  };
  return new Proxy({} as Record<string, unknown>, {
    get: (_, k) => get()[k as string],
    has: (_, k) => k in get(),
    ownKeys: () => Reflect.ownKeys(get()),
    getOwnPropertyDescriptor: (_, k) => Object.getOwnPropertyDescriptor(get(), k),
  }) as T;
}
