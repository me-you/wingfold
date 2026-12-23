// Written by `wingfold kit build` from app/wf.json "i18n" and app/i18n/*.json. Do not edit: it is written again on each build.

export type Locale = "ja" | "en";
export const locales = ["ja","en"] as const;
export const defaultLocale: Locale = "ja";

/** Each message key and its parameters (from i18n/ja.json). */
export type Messages = {
  "cart.add": never;
  "cart.items": { count: number };
  "greeting": { name: string | number };
  "switch": never;
  "title": never;
};
export type MessageKey = keyof Messages;
type Args<K extends MessageKey> = [Messages[K]] extends [never] ? [] : [params: Messages[K]];

type Msg = string | Record<string, string>;
interface State {
  locale: Locale;
  messages: Record<string, Msg>;
}
// Set by Kit: on the server around each page's rendering, in the browser from the page.
const g = globalThis as unknown as { __wf_i18n?: State; __wf_i18n_all?: Record<string, Record<string, Msg>> };

const numbers = new Map<string, Intl.NumberFormat>();
const plurals = new Map<string, Intl.PluralRules>();
const num = (l: string, v: number) => {
  let f = numbers.get(l);
  if (!f) numbers.set(l, (f = new Intl.NumberFormat(l)));
  return f.format(v);
};

function render(l: string, msg: Msg | undefined, key: string, params: Record<string, unknown> = {}): string {
  if (msg === undefined) return key;
  let text: string;
  if (typeof msg === "string") text = msg;
  else {
    const count = Number(params.count ?? 0);
    let p = plurals.get(l);
    if (!p) plurals.set(l, (p = new Intl.PluralRules(l)));
    text = msg["=" + count] ?? msg[p.select(count)] ?? msg.other;
  }
  return text.replace(/\{(\w+)\}/g, (all, name: string) => {
    const v = params[name];
    return v === undefined ? all : typeof v === "number" ? num(l, v) : String(v);
  });
}

/** The page's locale. */
export function locale(): Locale {
  return g.__wf_i18n?.locale ?? defaultLocale;
}

/** The message `key` in the page's locale, with its parameters filled in (numbers formatted for the locale). */
export function t<K extends MessageKey>(key: K, ...[params]: Args<K>): string {
  const s = g.__wf_i18n;
  return render(s?.locale ?? defaultLocale, s?.messages[key], key, params as Record<string, unknown>);
}

/** `path` in `to` (default: the page's locale): `/about` → `/en/about`; the default locale has no prefix. */
export function href(path: string, to: Locale = locale()): string {
  const seg = path.split("/")[1];
  const bare = (locales as readonly string[]).includes(seg) ? path.slice(seg.length + 1) || "/" : path;
  return to === defaultLocale ? bare : "/" + to + (bare === "/" ? "" : bare);
}

/** A number for the page's locale (`Intl.NumberFormat`). */
export function n(value: number, o?: Intl.NumberFormatOptions, l: Locale = locale()): string {
  return new Intl.NumberFormat(l, o).format(value);
}

/** A date for the page's locale (`Intl.DateTimeFormat`). */
export function d(value: Date | number | string, o?: Intl.DateTimeFormatOptions, l: Locale = locale()): string {
  return new Intl.DateTimeFormat(l, o).format(typeof value === "string" ? new Date(value) : value);
}

/** For server code that runs apart from rendering (`load`, actions, endpoints): `translator(ctx.locale)`. */
export function translator(l: Locale) {
  const m = g.__wf_i18n_all?.[l] ?? (g.__wf_i18n?.locale === l ? g.__wf_i18n.messages : undefined);
  return {
    locale: l,
    t: <K extends MessageKey>(key: K, ...[params]: Args<K>): string => render(l, m?.[key], key, params as Record<string, unknown>),
    n: (value: number, o?: Intl.NumberFormatOptions) => n(value, o, l),
    d: (value: Date | number | string, o?: Intl.DateTimeFormatOptions) => d(value, o, l),
  };
}
