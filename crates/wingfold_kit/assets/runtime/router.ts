// Navigation in the browser for wingfold kit apps.
//
// A page is its layouts (outermost first) and the page component. The router
// mounts them itself: each level gets `data`, `params` and (layouts)
// `children` as signals, and a layout's `{@render children()}` shows the next
// level. Moving to another page keeps the levels both pages share — the same
// layout modules, and the page itself when it is the same component — and
// only updates their data; the first level that differs gets new children.
// So layouts keep their state and DOM across navigation.
//
// Links to pages of the app are followed without a full load: the route is
// matched with the same matcher the server uses, the modules imported and
// (if the page or its layouts have `load`) the data fetched as JSON, at once.
// The server renders the same structure, so the first page is hydrated.
// A `load` that redirects is followed here; one that fails shows the nearest
// +error.wf in place, inside its layouts (the server sends what it needs).
//
// Forms that post to a page with actions are sent with fetch too: the page
// gets what the action returned as `form` (and fresh data), or the browser
// follows the action's redirect, without a full load. `data-wf-reload` on a
// form leaves it to the browser.

import { dev, type How } from "./dev-hooks.ts";
import { at, component, flush, get, hydrate_props, mount_props, nodes, set, state, template, typed, type Component, type Props } from "./index.ts";

export interface ClientRoute {
  /** Client modules of the layouts (outermost first) and of the page. */
  layouts?: string[];
  page?: string;
  /** The page or one of its layouts has `load`: fetch data when moving here. */
  load?: boolean;
  /** The page has form actions. */
  actions?: boolean;
  /** Prerendered at build time: its data is a file (`/a/b` → `/a/b/__data.json`). */
  prerender?: boolean;
  /** What its components fetch besides their modules: parts of the runtime, .wasm files (preloaded). */
  preload?: string[];
  /** Its stylesheets (the shared one, its own): loaded before it is shown. */
  css?: string[];
  /** The nearest +error.wf (inside its layouts): shown in place when `load` or an action fails. */
  error?: ClientRoute;
}

export interface ClientRoutes {
  /** The app's title, for pages without one of their own. */
  title?: string;
  /** Same order as the server's routes; API routes have no page. */
  routes: ClientRoute[];
  match(path: string): [number, Record<string, string>] | null;
}

/** What the server embeds / returns for a page. */
interface PageProps {
  params: Record<string, string>;
  data?: unknown;
  layoutData?: unknown[];
  title?: string;
  /** `<meta>` and `<link>` of the page and its layouts. */
  meta?: Record<string, string>;
  links?: Record<string, string>[];
  /** External scripts (`<script src>`) and JSON-LD of the page and its layouts. */
  scripts?: Record<string, string | boolean>[];
  jsonld?: object[];
  /** An error page whose layouts couldn't load: shown by loading the URL. */
  bare?: boolean;
  /** What a form action returned. */
  form?: unknown;
  /** The action returned `fail(...)` (data requests only). */
  failed?: boolean;
  /** Error pages: what went wrong. */
  error?: { status: number; message: string };
  /** A `load` redirected (data requests only). */
  redirect?: string;
  /** app/wf.json "i18n": the page's locale (data requests), and on the first page its messages. */
  locale?: string;
  i18n?: { locale: string; locales: string[]; default: string; messages: Record<string, unknown> };
}

type Sig<T> = ReturnType<typeof state<T>>;

export { dev, type How };


interface Level {
  comp: Component;
  data: Sig<unknown>;
  params: Sig<Record<string, string>>;
  /** The page level: the error, on error pages, and what a form action returned. */
  error?: Sig<PageProps["error"]>;
  form?: Sig<unknown>;
  /** Layouts: what `{@render children()}` shows. */
  children?: Sig<() => DocumentFragment>;
}

let manifest: ClientRoutes;
/** app/wf.json "i18n": the page's locale, and the locale of a path (another one: a full load). */
let locale: string | undefined;
let localeOf: ((path: string) => string) | undefined;
let target: Element;
let levels: Level[] = [];
let root: { destroy(): void } | null = null;
/** Increases with each navigation, so a slow one can't overwrite a newer one. */
let seq = 0;
/** The page on screen (path and query): moving to another `#hash` of it loads nothing. */
let shown = "";

const slot = template("<!>");

function props(l: Level): Props {
  const p: Props = { data: () => get(l.data), params: () => get(l.params) };
  if (l.error) {
    const e = l.error;
    p.error = () => get(e);
  }
  if (l.form) {
    const f = l.form;
    p.form = () => get(f);
  }
  if (l.children) {
    const c = l.children;
    p.children = () => get(c);
  }
  return p;
}

/** The levels from `i` on, as the snippet the level above renders. */
function inner(i: number): () => DocumentFragment {
  return () => {
    const f = slot();
    component(at(nodes(f), [0]), levels[i].comp, props(levels[i]));
    return f;
  };
}

function makeLevels(comps: Component[], p: PageProps, from: number): void {
  for (let i = from; i < comps.length; i++) {
    const isPage = i === comps.length - 1;
    const level: Level = { comp: comps[i], data: state(isPage ? p.data : p.layoutData?.[i]), params: state(p.params) };
    if (isPage) {
      level.error = state(p.error);
      level.form = state(p.form);
    }
    levels[i] = level;
  }
  levels.length = comps.length;
  for (let i = from; i < comps.length - 1; i++) levels[i].children = state(inner(i + 1));
}

// ------------------------------------------------------------- streamed data

/**
 * Values of promises `load` returned, sent after the page (or the first JSON
 * line): `s(id, ok, value)` settles one. Values may arrive before anyone asks
 * (kept in `v`) or after (the promise waiting in `r`).
 */
interface Registry {
  v: Record<number, [boolean, unknown]>;
  r: Record<number, [(x: unknown) => void, (e: unknown) => void]>;
  s(id: number, ok: boolean, x: unknown): void;
}

function registry(): Registry {
  return {
    v: {},
    r: {},
    s(i, ok, x) {
      const r = this.r[i];
      if (r) {
        delete this.r[i];
        r[ok ? 0 : 1](x);
      } else this.v[i] = [ok, x];
    },
  };
}

const failure = (e: unknown) => Object.assign(new Error((e as { message?: string })?.message ?? String(e)), { cause: e });

/** JSON.parse reviver: `{ "__wf_p": id }` → the promise of that value. */
function revive(reg: Registry) {
  return (_: string, v: unknown) => {
    if (v === null || typeof v !== "object" || typeof (v as { __wf_p?: unknown }).__wf_p !== "number" || Object.keys(v).length !== 1) return v;
    const id = (v as { __wf_p: number }).__wf_p;
    const got = reg.v[id];
    if (got) {
      delete reg.v[id];
      return got[0] ? Promise.resolve(got[1]) : Promise.reject(failure(got[1]));
    }
    return new Promise((res, rej) => (reg.r[id] = [res, (e) => rej(failure(e))]));
  };
}

/** An NDJSON data response: the props now, each streamed value when its line comes. */
async function streamedProps(r: Response): Promise<PageProps> {
  const reg = registry();
  const reader = r.body!.pipeThrough(new TextDecoderStream()).getReader();
  let buf = "";
  let props: PageProps | null = null;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buf += value;
    let nl: number;
    while ((nl = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, nl);
      buf = buf.slice(nl + 1);
      if (!props) {
        props = JSON.parse(line, revive(reg)) as PageProps;
        // The rest settles in the background; the page shows now.
        void (async () => {
          for (;;) {
            let nl2: number;
            while ((nl2 = buf.indexOf("\n")) >= 0) {
              const m = JSON.parse(buf.slice(0, nl2)) as { p: number; ok: boolean; v: unknown };
              buf = buf.slice(nl2 + 1);
              reg.s(m.p, m.ok, m.v);
            }
            const next = await reader.read();
            if (next.done) return;
            buf += next.value;
          }
        })();
        return props;
      }
    }
  }
  if (!props) throw new Error("empty data response");
  return props;
}

/** Starts the app: hydrates the page the server rendered and takes over links. */
export function start(m: ClientRoutes, comps: Component[]): void {
  manifest = m;
  dev.router = "kit";
  target = document.getElementById("wf-app")!;
  for (const l of document.head.querySelectorAll('link[rel="modulepreload"], link[rel="preload"][as="fetch"]')) preloaded.add((l as HTMLLinkElement).getAttribute("href")!);
  const d = document.getElementById("wf-data");
  // Streamed values settle into `window.__wf` (set up by the page's start script).
  const w = window as unknown as { __wf?: Registry };
  const reg = (w.__wf ??= registry());
  const p: PageProps = d ? JSON.parse(d.textContent ?? "{}", revive(reg)) : { params: {} };
  d?.remove();
  if (p.i18n) {
    // The page's locale for `t()` (app/$i18n.ts); routes matched without the locale's prefix.
    const { locales, default: def } = p.i18n;
    (globalThis as { __wf_i18n?: unknown }).__wf_i18n = { locale: p.i18n.locale, messages: p.i18n.messages };
    locale = p.i18n.locale;
    const match = m.match;
    const strip = (path: string) => {
      const seg = path.split("/")[1];
      return seg !== def && locales.includes(seg) ? path.slice(seg.length + 1) || "/" : path;
    };
    localeOf = (path) => {
      const seg = path.split("/")[1];
      return seg !== def && locales.includes(seg) ? seg : def;
    };
    manifest = { ...m, match: (path) => match(strip(path)) };
  }
  dev.page = p;
  makeLevels(comps, p, 0);
  const replay = takeEarly();
  root = hydrate_props(levels[0].comp, target, props(levels[0]));
  shown = location.pathname + location.search;
  document.addEventListener("click", onClick);
  document.addEventListener("submit", onSubmit);
  addEventListener("popstate", () => {
    // Back or forward between `#hash`es of the same page: the browser scrolls.
    if (location.pathname + location.search === shown) return;
    void go(location.href, false, "back");
  });
  replay();
}

/** What the script in the page's `<head>` keeps until the client has started. */
interface Early {
  q: Event[];
  /** Stops listening. */
  off(): void;
}

let replaying = false;

/**
 * What the user did before the page had started: clicks, typing and submits are kept by a
 * script in the page's `<head>` and given to the components here, in order. The browser has
 * done its own part already (a box is ticked, a link followed), so only the handlers run:
 * the events are plain `Event`s with the original's fields, which have no default action.
 */
function takeEarly(): () => void {
  const early = (window as unknown as { __wf_q?: Early }).__wf_q;
  if (!early) return () => {};
  early.off();
  // What the fields hold now: hydration writes the components' first values.
  const fields = new Map<HTMLInputElement, [string, boolean]>();
  for (const e of early.q) {
    const el = e.target as HTMLInputElement;
    if (e.type !== "input" && e.type !== "change") continue;
    fields.set(el, [el.value, el.checked]);
    typed.add(el);
  }
  return () => {
    typed.clear();
    for (const [el, [value, checked]] of fields) {
      if (el.type !== "file" && el.value !== value) el.value = value;
      if (el.checked !== checked) el.checked = checked;
    }
    // The browser went on after an event that a handler cancels now: Enter clicks a button and
    // submits, a click submits. What followed from it is left out.
    let key: HTMLInputElement | null = null;
    let click: Element | null = null;
    replaying = true;
    for (const e of early.q.splice(0)) {
      const el = e.target as Element;
      if (!el.isConnected) continue;
      try {
        if (e.type === "submit") {
          const by = (e as SubmitEvent).submitter;
          if (key?.form === el || (by && click && by.contains(click))) continue;
          (el as HTMLFormElement).requestSubmit(by?.isConnected ? by : null);
          continue;
        }
        if (e.type === "click" && key && (e as MouseEvent).detail === 0 && (key === el || (key.form && key.form === (el as HTMLInputElement).form))) continue;
        const again = new Event(e.type, { bubbles: true, cancelable: e.cancelable, composed: e.composed });
        for (const k in e) if (!(k in again)) Object.defineProperty(again, k, { value: e[k as keyof Event] });
        el.dispatchEvent(again);
        const cancelled: Element | null = again.defaultPrevented ? el : null;
        if (e.type === "click") click = cancelled;
        else key = e.type === "keydown" ? (cancelled as HTMLInputElement | null) : null;
      } catch (err) {
        reportError(err);
      }
    }
    replaying = false;
  };
}

/** Scrolls to the element a `#hash` names (the top when there is none or it is not there). */
function scrollToHash(hash: string): void {
  let id = hash.slice(1);
  try {
    id = decodeURIComponent(id);
  } catch {}
  const el = id ? document.getElementById(id) : null;
  if (el) el.scrollIntoView();
  else scrollTo(0, 0);
}

/** Shows a page: keeps the shared levels, replaces the rest. */
function show(comps: Component[], p: PageProps): void {
  let keep = 0;
  while (keep < comps.length && keep < levels.length && levels[keep].comp === comps[keep]) {
    // A level kept as a layout must stay a layout (and the page the page).
    if ((keep === comps.length - 1) !== (keep === levels.length - 1)) break;
    keep++;
  }
  for (let i = 0; i < keep; i++) {
    const isPage = i === comps.length - 1;
    set(levels[i].data, isPage ? p.data : p.layoutData?.[i]);
    set(levels[i].params, p.params);
    if (isPage && levels[i].error) set(levels[i].error!, p.error);
    if (isPage && levels[i].form) set(levels[i].form!, p.form);
  }
  if (keep === 0) {
    root?.destroy();
    target.textContent = "";
    makeLevels(comps, p, 0);
    root = mount_props(levels[0].comp, target, props(levels[0]));
  } else if (keep < comps.length) {
    makeLevels(comps, p, keep);
    set(levels[keep - 1].children!, inner(keep));
  }
  flush();
}

function onClick(e: MouseEvent): void {
  // (`replaying`: a link clicked before the page had started was followed by the browser.)
  if (replaying || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  const a = (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
  if (!a || (a.target && a.target !== "_self") || a.hasAttribute("download") || a.getAttribute("rel") === "external") return;
  const url = new URL(a.href, location.href);
  if (url.origin !== location.origin || url.pathname.startsWith("/_wf/")) return;
  // `#section` of the page on screen: the browser jumps there itself.
  if (url.hash && url.pathname + url.search === shown) return;
  // Another language: its messages come with the page.
  if (localeOf && localeOf(url.pathname) !== locale) return;
  const hit = manifest.match(url.pathname);
  if (!hit || !manifest.routes[hit[0]].page) return; // not a page: let the browser load it
  e.preventDefault();
  void go(url.href, true);
}

/** Fetches the current page's data again and shows it in place (`wingfold kit dev` after a server change). */
export function refresh(): Promise<void> {
  return go(location.href, false, "refresh");
}

/** Goes to a page of the app (a full load for anything else). */
export async function navigate(href: string): Promise<void> {
  return go(new URL(href, location.href).href, true);
}

const preloaded = new Set<string>();

/** Starts these downloads with the modules: a module asks for its own only once it is read or runs. */
function preloadFiles(urls: string[] | undefined): void {
  for (const u of urls ?? []) {
    if (preloaded.has(u)) continue;
    preloaded.add(u);
    const l = document.createElement("link");
    if (u.endsWith(".js")) l.rel = "modulepreload";
    else {
      l.rel = "preload";
      l.as = "fetch";
      l.type = "application/wasm";
      l.crossOrigin = "anonymous";
    }
    l.href = u;
    document.head.append(l);
  }
}

/**
 * The route's stylesheets, added to <head> once each; resolves when they are
 * loaded (or failed), so the page never shows without its CSS.
 */
function loadCss(urls: string[] | undefined): Promise<unknown> {
  const waits: Promise<void>[] = [];
  for (const href of urls ?? []) {
    if ([...document.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')].some((l) => l.getAttribute("href") === href)) continue;
    const l = document.createElement("link");
    l.rel = "stylesheet";
    l.href = href;
    waits.push(new Promise<void>((ok) => ((l.onload = l.onerror = () => ok()), setTimeout(ok, 3000))));
    document.head.append(l);
  }
  return Promise.all(waits);
}

const modules = (route: ClientRoute) => {
  preloadFiles(route.preload);
  const css = loadCss(route.css);
  return Promise.all([...(route.layouts ?? []), route.page!].map((u) => import(u) as Promise<{ default: Component }>)).then(async (m) => {
    await css;
    // The first page's inline CSS: its rules are in the files now (kept, it would reorder the cascade).
    if (route.css?.length) document.querySelector("style[data-wf-css]")?.remove();
    return m;
  });
};

/**
 * The page's `<meta>`, `<link>` and JSON-LD: the server's tags (`data-wf`)
 * replaced by this page's. External scripts are only added (one that has run
 * once stays loaded; taking its tag away would not undo it).
 */
function setHead(p: PageProps): void {
  for (const m of document.head.querySelectorAll('meta[data-wf], link[data-wf], script[type="application/ld+json"][data-wf]')) m.remove();
  for (const j of p.jsonld ?? []) {
    const e = document.createElement("script");
    e.type = "application/ld+json";
    e.textContent = JSON.stringify(j);
    e.setAttribute("data-wf", "");
    document.head.append(e);
  }
  for (const sc of p.scripts ?? []) {
    const src = String(sc.src ?? "");
    if (!src || [...document.scripts].some((x) => x.getAttribute("src") === src)) continue;
    const e = document.createElement("script");
    for (const [k, v] of Object.entries(sc)) if (v !== false) e.setAttribute(k, v === true ? "" : String(v));
    e.setAttribute("data-wf", "");
    document.head.append(e);
  }
  for (const [k, v] of Object.entries(p.meta ?? {})) {
    const m = document.createElement("meta");
    m.setAttribute(/^(og|article|book|profile|fb|music|video):/.test(k) ? "property" : "name", k);
    m.setAttribute("content", v);
    m.setAttribute("data-wf", "");
    document.head.append(m);
  }
  for (const l of p.links ?? []) {
    const e = document.createElement("link");
    for (const [k, v] of Object.entries(l)) e.setAttribute(k, String(v));
    e.setAttribute("data-wf", "");
    document.head.append(e);
  }
}

/**
 * Page data from the server. An error the server describes (a `load` or an
 * action threw `error(...)`) comes back as `failed` with the error page's props.
 */
async function request(url: string, init?: RequestInit): Promise<{ p: PageProps; failed: boolean }> {
  const r = await fetch(url, { ...init, headers: { "x-wf-data": "1" } });
  if (r.ok && r.headers.get("content-type")?.includes("ndjson")) return { p: await streamedProps(r), failed: false };
  if (r.ok) return { p: (await r.json()) as PageProps, failed: false };
  const p = r.headers.get("content-type")?.includes("json") ? ((await r.json()) as PageProps) : null;
  if (!p?.error || p.bare) throw new Error(String(r.status));
  return { p, failed: true };
}

/**
 * A prerendered page's data from its file (works on a static host too). Not
 * there (a path that was not built): asked of the server like any page.
 */
async function prerendered(url: URL): Promise<{ p: PageProps; failed: boolean }> {
  const r = await fetch(new URL((url.pathname === "/" ? "" : url.pathname.replace(/\/$/, "")) + "/__data.json", url).href);
  if (r.ok && r.headers.get("content-type")?.includes("json")) return { p: (await r.json()) as PageProps, failed: false };
  return request(url.href);
}

function present(mods: { default: Component }[], p: PageProps, how: How, t0: number): void {
  dev.page = p;
  show(
    mods.map((m) => m.default),
    p,
  );
  document.title = p.title ?? manifest.title ?? document.title;
  setHead(p);
  dev.hook?.(p, how, location.href, performance.now() - t0);
}

async function go(href: string, push: boolean, how: How = "navigate"): Promise<void> {
  const t0 = performance.now();
  const url = new URL(href);
  const hit = manifest.match(url.pathname);
  const route = hit && manifest.routes[hit[0]];
  if (!hit || !route?.page) {
    location.href = href;
    return;
  }
  const mine = ++seq;
  try {
    const [mods, got] = await Promise.all([
      modules(route),
      route.prerender && !url.search ? prerendered(url) : route.load ? request(url.href) : Promise.resolve({ p: { params: hit[1] } as PageProps, failed: false }),
    ]);
    if (mine !== seq) return;
    // Another language (a redirect, history): its messages come with the page.
    if (got.p.locale !== undefined && got.p.locale !== locale) {
      location.href = href;
      return;
    }
    // A `load` redirected: go there instead (this URL never shows).
    if (got.p.redirect) return go(new URL(got.p.redirect, url).href, push, how);
    // A `load` threw: its error page, in place.
    const page = got.failed ? await errorModules(route) : mods;
    if (mine !== seq) return;
    if (push) history.pushState(null, "", href);
    shown = url.pathname + url.search;
    present(page, got.p, how, t0);
    if (push) scrollToHash(url.hash);
  } catch {
    // Data or module failed: let the server answer the URL itself.
    if (mine === seq) location.href = href;
  }
}

/** The modules of a route's error page (it has one whenever the server answered with an error page). */
function errorModules(route: ClientRoute): Promise<{ default: Component }[]> {
  if (!route.error) throw new Error("no error page");
  return modules(route.error);
}

function onSubmit(e: SubmitEvent): void {
  const form = e.target as HTMLFormElement;
  if (e.defaultPrevented || form.hasAttribute("data-wf-reload")) return;
  const by = e.submitter as HTMLButtonElement | HTMLInputElement | null;
  const method = (by?.getAttribute("formmethod") ?? form.getAttribute("method") ?? "get").toLowerCase();
  if (method !== "post") return;
  const url = new URL(by?.getAttribute("formaction") ?? form.getAttribute("action") ?? location.href, location.href);
  if (url.origin !== location.origin) return;
  const hit = manifest.match(url.pathname);
  const route = hit && manifest.routes[hit[0]];
  if (!route?.page || !route.actions) return; // an endpoint or a page without actions: the browser posts
  e.preventDefault();
  const body = new FormData(form);
  if (by?.name) body.append(by.name, by.value);
  const multipart = (by?.getAttribute("formenctype") ?? form.getAttribute("enctype")) === "multipart/form-data";
  void submit(form, url, route, multipart ? body : new URLSearchParams(body as unknown as Record<string, string>));
}

/** Posts a form to its action; on success the form is reset, as after a full post. */
async function submit(form: HTMLFormElement, url: URL, route: ClientRoute, body: FormData | URLSearchParams): Promise<void> {
  const mine = ++seq;
  const t0 = performance.now();
  try {
    const [mods, got] = await Promise.all([modules(route), request(url.href, { method: "POST", body })]);
    if (mine !== seq) return;
    if (got.p.redirect) return go(new URL(got.p.redirect, url).href, true);
    // The action threw `error(...)`: its error page, in place (the action ran once).
    const page = got.failed ? await errorModules(route) : mods;
    if (mine !== seq) return;
    // Posted to another page: show its URL (without the action's `?/name`).
    if (url.pathname !== location.pathname) history.pushState(null, "", url.pathname);
    shown = location.pathname + location.search;
    present(page, got.p, "submit", t0);
    if (!got.failed && !got.p.failed) form.reset();
  } catch {
    // No answer from the server: post natively.
    if (mine === seq) HTMLFormElement.prototype.submit.call(form);
  }
}
