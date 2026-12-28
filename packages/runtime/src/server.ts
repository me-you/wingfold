// Server side of the runtime: what server-rendered components call.
// No DOM, no effects: a component runs its script once and returns HTML.

/** Collects the CSS of the components a page rendered (each once). */
export interface RenderContext {
  css(id: string, text: string): void;
  styles(): string;
}

export function context(): RenderContext {
  const seen = new Map<string, string>();
  return {
    css(id, text) {
      if (!seen.has(id)) seen.set(id, text);
    },
    styles() {
      let s = "";
      for (const t of seen.values()) s += t;
      return s;
    },
  };
}

// ---------------------------------------------------------------- context
// A page renders synchronously, each component inside its parent's call:
// a stack of frames, one per component on the way down.
const frames: (Map<unknown, unknown> | null)[] = [];

export function ctx_push(): number {
  frames.push(null);
  return frames.length;
}

export function ctx_pop(n: number): void {
  frames.length = n - 1;
}

export function set_context<T>(key: unknown, value: T): T {
  const i = frames.length - 1;
  if (i >= 0) (frames[i] ??= new Map()).set(key, value);
  return value;
}

export function get_context<T>(key: unknown): T | undefined {
  for (let i = frames.length - 1; i >= 0; i--) if (frames[i]?.has(key)) return frames[i]!.get(key) as T;
  return undefined;
}

export function has_context(key: unknown): boolean {
  for (let i = frames.length - 1; i >= 0; i--) if (frames[i]?.has(key)) return true;
  return false;
}

/** `$effect` does not run on the server (no document; the browser runs it after hydration). */
export function user_effect(_fn: () => unknown): void {}

const TEXT = /[&<>]/;
const ATTR = /[&"]/;

// The regexes above only tell whether a string needs escaping (most do not: they are returned
// as they are). The escaping itself is a loop: `replace` with a function is several times slower.
function escapeText(s: string): string {
  let out = "";
  let last = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c === 38 || c === 60 || c === 62) {
      out += s.slice(last, i) + (c === 38 ? "&amp;" : c === 60 ? "&lt;" : "&gt;");
      last = i + 1;
    }
  }
  return out + s.slice(last);
}

function escapeAttr(s: string): string {
  let out = "";
  let last = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c === 38 || c === 34) {
      out += s.slice(last, i) + (c === 38 ? "&amp;" : "&quot;");
      last = i + 1;
    }
  }
  return out + s.slice(last);
}

/** Value as text, as the client shows it (`null` / `undefined` → ""). */
export function str(v: unknown): string {
  return v == null ? "" : typeof v === "string" ? v : String(v);
}

/** `{expr}` in markup. */
export function esc(v: unknown): string {
  if (typeof v === "number") return "" + v;
  const s = str(v);
  return TEXT.test(s) ? escapeText(s) : s;
}

/** `name={expr}`: absent for null / undefined / false, bare for true. */
export function attr(name: string, v: unknown): string {
  if (v == null || v === false) return "";
  if (v === true) return " " + name;
  // class: folded `class:` directives can leave a space at either end.
  const s = name === "class" ? str(v).trim() : str(v);
  return " " + name + '="' + (ATTR.test(s) ? escapeAttr(s) : s) + '"';
}

/** `{...obj}` on an element: event handlers and functions are client-only. */
export function spread(obj: Record<string, unknown> | null | undefined): string {
  let out = "";
  if (obj) for (const k in obj) if (typeof obj[k] !== "function") out += attr(k, obj[k]);
  return out;
}

/**
 * The content of a `<select>` with `selected` on the options that have the value (an array: one of
 * the values), as the client chooses them. `undefined`: as it is.
 */
export function select(html: string, v: unknown): string {
  if (v === undefined) return html;
  const many = Array.isArray(v);
  const want = (many ? v : [v]).map(str);
  let out = "";
  let last = 0; // `html` up to here is in `out`
  let found = false;
  for (let i = html.indexOf("<"); i >= 0; i = html.indexOf("<", i)) {
    if (html.startsWith("<!--", i)) {
      i += 4;
      continue;
    }
    const option = /^<option[ >]/.test(html.slice(i, i + 8));
    while (i < html.length && html[i] !== " " && html[i] !== ">") i++;
    let value: string | null = null;
    while (html[i] === " ") {
      const from = i++;
      while (i < html.length && !" =>".includes(html[i]!)) i++;
      const name = html.slice(from + 1, i);
      let of = "";
      if (html[i] === "=") {
        const end = html.indexOf('"', i + 2);
        if (end < 0) return html;
        of = html.slice(i + 2, end);
        i = end + 1;
      }
      if (!option) continue;
      if (name === "value") value = of;
      else if (name === "selected") {
        out += html.slice(last, from);
        last = i;
      }
    }
    if (!option || (found && !many)) continue;
    if (value === null) {
      const end = html.indexOf("</option", i);
      if (end < 0) return html;
      // Without `value`, the text is the value (without the tags and comments in it).
      const text = html.slice(i + 1, end).split("<").map((s, n) => (n ? s.slice(s.indexOf(">") + 1) : s));
      value = text.join("").replace(/[ \t\n\f\r]+/g, " ").replace(/^ | $/g, "");
    }
    if (want.includes(value.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&"))) {
      out += html.slice(last, i) + " selected";
      last = i;
      found = true;
    }
  }
  return out + html.slice(last);
}

// Runes on the server: plain boxes. `derived` recomputes when any state
// changed since it was last read (scripts may set state before the markup).

let version = 0;

class Box<T> {
  v: T;
  constructor(v: T) {
    this.v = v;
  }
}

class Derived<T> {
  fn: () => T;
  v: T | undefined = undefined;
  at = -1;
  constructor(fn: () => T) {
    this.fn = fn;
  }
}

export function state<T>(v: T): Box<T> {
  return new Box(v);
}

export function derived<T>(fn: () => T): Derived<T> {
  return new Derived(fn);
}

/** On the server the value is computed right away (no worker). */
export const derived_heavy = derived;

export { state as local_state, derived as local_derived };

export function get<T>(x: Box<T> | Derived<T> | T): T {
  if (x instanceof Box) return x.v;
  if (x instanceof Derived) {
    if (x.at !== version) {
      x.v = x.fn();
      x.at = version;
    }
    return x.v as T;
  }
  return x as T;
}

export function set<T>(b: Box<T>, v: T): T {
  b.v = v;
  version++;
  return v;
}

export function update(b: Box<number>, d: number): number {
  const old = b.v;
  set(b, old + d);
  return old;
}

export function update_pre(b: Box<number>, d: number): number {
  return set(b, b.v + d);
}

export function mutate<T, R>(b: Box<T>, fn: (v: T) => R): R {
  version++;
  return fn(b.v);
}

export function mutate_at<T, R>(b: Box<T>, _i: unknown, fn: (v: T) => R): R {
  return mutate(b, fn);
}

/** `sel === row.id` in rows: on the server just the comparison. */
export function selector<T>(b: T): T {
  return b;
}

export function is(sel: unknown, key: unknown): boolean {
  return get(sel as Box<unknown>) === key;
}

export function mutate_list<T, R>(b: Box<T>, fn: (v: T) => R): R {
  return mutate(b, fn);
}

/** Props on the server are plain values. */
export function prop<T>(props: Record<string, unknown>, name: string, fallback?: T): T {
  const v = props[name];
  return (v === undefined ? fallback : v) as T;
}

/** `{#await}` on the server: a promise shows the pending block, anything else the `then` block. */
export function thenable(v: unknown): boolean {
  return v != null && typeof (v as { then?: unknown }).then === "function";
}
