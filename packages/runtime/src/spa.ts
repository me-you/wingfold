// @wingfold/runtime/spa: a router for single-page apps, in the browser only.
//
//   import { createRouter, lazy } from "@wingfold/runtime/spa";
//   import Layout from "./wf/Layout.js";
//   import Home from "./wf/Home.js";
//
//   createRouter({
//     layout: Layout,                                    // {@render children()} shows the page
//     routes: [
//       { path: "/", component: Home, title: "Home" },
//       { path: "/users/:id", component: lazy(() => import("./wf/User.js")),
//         load: ({ params }) => fetch(`/api/users/${params.id}`).then((r) => r.json()) },
//       { path: "/docs", component: DocsLayout, children: [
//         { path: "", component: DocsIndex },
//         { path: "*rest", component: DocsPage },
//       ] },
//     ],
//     notFound: NotFound,
//   }).mount(document.getElementById("app")!);
//
// Routes are written in code (no files, no server): use it with components built by
// `wingfold build` and any server that returns the same index.html for every path
// (or `mode: "hash"`). Pages rendered on the server, with data from `load` on the
// server, are what Kit's router does.
//
// Each level (the app layout, nested layouts, the page) gets `params`, `query` and
// `data` (what its `load` returned) as props; layouts also get `children`. Moving to
// another page keeps the levels both pages share (same components): they keep their
// state and DOM and only get the new props. Links (`<a href>`) inside the base are
// followed without a full load; back and forward restore the scroll position.

import { at, component, flush, get, mount_props, nodes, set, state, template, untrack, type Component, type ComponentLike, type Props } from "./index.ts";
import { dev, type How } from "./dev-hooks.ts";

/** A component loaded when its route is first shown (`lazy(() => import("./wf/Page.js"))`). */
export interface Lazy {
  readonly lazy: () => Promise<{ default: Component }>;
}

export function lazy(load: () => Promise<{ default: ComponentLike }>): Lazy {
  return { lazy: load };
}

export interface RouteContext {
  params: Record<string, string>;
  query: Record<string, string>;
  url: URL;
  /** Aborted when another navigation starts before this one is shown. */
  signal: AbortSignal;
}

export interface Route {
  /** `/users/:id`, `:id?` (optional), `*rest` (the rest of the path), `""` (the parent's own path). */
  path: string;
  /** The page, or with `children` the layout around them. */
  component?: ComponentLike | Lazy;
  children?: Route[];
  /** Data for this level, as the prop `data`. Runs before the page is shown (levels in parallel). */
  load?: (ctx: RouteContext) => unknown;
  /** Go there instead. */
  redirect?: string | ((ctx: RouteContext) => string);
  /** `document.title` (the innermost route with one wins). */
  title?: string | ((ctx: RouteContext & { data: unknown }) => string);
}

export interface RouterOptions {
  routes: Route[];
  /** Around every page (gets `children`). */
  layout?: ComponentLike | Lazy;
  /** Shown inside the layout when no route matches (gets `path`). */
  notFound?: ComponentLike | Lazy;
  /** Shown in place of the page when a `load` throws (gets `error`). */
  error?: ComponentLike | Lazy;
  /** The app lives under this path (`/app`): links outside it load normally. */
  base?: string;
  /** "history" (default): real paths, the server returns index.html for each. "hash": `#/users/1`. */
  mode?: "history" | "hash";
  /** `document.title` for routes without one. */
  title?: string;
}

/** The route shown now. */
export interface RouteInfo {
  path: string;
  params: Record<string, string>;
  query: Record<string, string>;
  hash: string;
  /** The pattern that matched (`/users/:id`), null when none did. */
  pattern: string | null;
}

export interface Router {
  /** Shows the current URL's page in `target` and starts following links. */
  mount(target: Element): Router;
  /** Goes to a path of the app (`replace`: without a new history entry). */
  navigate(href: string, opts?: { replace?: boolean }): Promise<void>;
  /** Resolves once the first page is shown. */
  readonly ready: Promise<void>;
  destroy(): void;
}

// ------------------------------------------------------------------ matching

interface Chain {
  /** The routes from the outermost to the page (those with a component are levels). */
  routes: Route[];
  pattern: string;
  segs: string[];
  score: number[];
}

const join = (a: string, b: string) => {
  const p = `${a.replace(/\/$/, "")}/${b.replace(/^\//, "")}`;
  return p.length > 1 ? p.replace(/\/$/, "") : "/";
};

function flatten(routes: Route[], parent: Route[] = [], prefix = ""): Chain[] {
  const out: Chain[] = [];
  for (const r of routes) {
    const pattern = join(prefix || "/", r.path);
    const chain = [...parent, r];
    if (r.children?.length) out.push(...flatten(r.children, chain, pattern));
    else {
      const segs = pattern.split("/").filter(Boolean);
      // static before :param before :optional? before *rest; longer before shorter
      const score = segs.map((s) => (s.startsWith("*") ? 1 : s.startsWith(":") ? (s.endsWith("?") ? 2 : 3) : 4));
      out.push({ routes: chain, pattern, segs, score });
    }
  }
  return out;
}

function byScore(a: Chain, b: Chain): number {
  for (let i = 0; i < Math.max(a.score.length, b.score.length); i++) {
    const d = (b.score[i] ?? 0) - (a.score[i] ?? 0);
    if (d) return d;
  }
  return 0;
}

function match(c: Chain, path: string): Record<string, string> | null {
  const parts = path.split("/").filter(Boolean).map((p) => {
    try {
      return decodeURIComponent(p);
    } catch {
      return p;
    }
  });
  const params: Record<string, string> = {};
  let i = 0;
  for (const s of c.segs) {
    if (s.startsWith("*")) {
      if (s.length > 1) params[s.slice(1)] = parts.slice(i).join("/");
      return params;
    }
    if (s.startsWith(":")) {
      const opt = s.endsWith("?");
      const name = s.slice(1, opt ? -1 : undefined);
      if (i < parts.length) params[name] = parts[i++];
      else if (!opt) return null;
      continue;
    }
    if (parts[i] !== s) return null;
    i++;
  }
  return i === parts.length ? params : null;
}

// ------------------------------------------------------------------ the router

/** The router that is mounted (for `navigate`, `route` and `isActive` from anywhere). */
let active: { navigate: Router["navigate"]; base: string } | null = null;
const current = state<RouteInfo>({ path: "/", params: {}, query: {}, hash: "", pattern: null });

/** For `@wingfold/runtime/spa/testing`: the route signal, and whether a router is mounted. */
export const _route = { current, mounted: () => active !== null };

/** The route shown now. Reactive: read in a component or `$derived`, it updates on navigation. */
export function route(): RouteInfo {
  return get(current);
}

/** Whether `href` is the current path (or, unless `exact`, a parent of it): for nav links. */
export function isActive(href: string, exact = false): boolean {
  const path = get(current).path;
  const want = new URL(href, "http://x" + path).pathname.replace(/\/$/, "") || "/";
  return exact || want === "/" ? path === want : path === want || path.startsWith(want + "/");
}

/** Goes to a path of the mounted app. */
export function navigate(href: string, opts?: { replace?: boolean }): Promise<void> {
  if (!active) throw new Error("navigate: no router is mounted");
  return active.navigate(href, opts);
}

interface Level {
  comp: Component;
  params: ReturnType<typeof state<Record<string, string>>>;
  query: ReturnType<typeof state<Record<string, string>>>;
  data: ReturnType<typeof state<unknown>>;
  extra: ReturnType<typeof state<Record<string, unknown>>>;
  children?: ReturnType<typeof state<() => DocumentFragment>>;
}

const slot = template("<!>");

export function createRouter(opts: RouterOptions): Router {
  const base = (opts.base ?? "").replace(/\/$/, "");
  const hashMode = opts.mode === "hash";
  const chains = flatten(opts.routes).sort(byScore);
  const loaded = new Map<Lazy, Component>();
  let target: Element;
  let levels: Level[] = [];
  let root: { destroy(): void } | null = null;
  let seq = 0;
  let abort: AbortController | null = null;
  let readyResolve!: () => void;
  const ready = new Promise<void>((r) => (readyResolve = r));

  /** The app's path of a URL (null: outside the app). */
  const pathOf = (url: URL): string | null => {
    if (hashMode) return url.hash.replace(/^#/, "").split("?")[0] || "/";
    if (base && url.pathname !== base && !url.pathname.startsWith(base + "/")) return null;
    return url.pathname.slice(base.length) || "/";
  };
  const queryOf = (url: URL): Record<string, string> => {
    const q = hashMode ? new URLSearchParams(url.hash.split("?")[1] ?? "") : url.searchParams;
    const out: Record<string, string> = {};
    q.forEach((v, k) => (out[k] = v));
    return out;
  };
  const hrefOf = (path: string) => (hashMode ? `#${path}` : base + path);

  async function resolve(c: ComponentLike | Lazy): Promise<Component> {
    if (typeof c === "function") return c;
    let got = loaded.get(c);
    if (!got) {
      got = (await c.lazy()).default;
      loaded.set(c, got);
    }
    return got;
  }

  function propsOf(l: Level): Props {
    const p: Props = {
      params: () => get(l.params),
      query: () => get(l.query),
      data: () => get(l.data),
    };
    for (const k of Object.keys(untrack(() => get(l.extra)))) p[k] = () => get(l.extra)[k];
    if (l.children) {
      const ch = l.children;
      p.children = () => get(ch);
    }
    return p;
  }

  function inner(i: number): () => DocumentFragment {
    return () => {
      const f = slot();
      component(at(nodes(f), [0]), levels[i].comp, propsOf(levels[i]));
      return f;
    };
  }

  interface Shown {
    comp: Component;
    data: unknown;
    extra: Record<string, unknown>;
  }

  function show(list: Shown[], params: Record<string, string>, query: Record<string, string>): void {
    let keep = 0;
    while (keep < list.length && keep < levels.length && levels[keep].comp === list[keep].comp) {
      if ((keep === list.length - 1) !== (keep === levels.length - 1)) break;
      keep++;
    }
    for (let i = 0; i < keep; i++) {
      set(levels[i].params, params);
      set(levels[i].query, query);
      set(levels[i].data, list[i].data);
      set(levels[i].extra, list[i].extra);
    }
    for (let i = keep; i < list.length; i++) {
      levels[i] = {
        comp: list[i].comp,
        params: state(params),
        query: state(query),
        data: state(list[i].data),
        extra: state(list[i].extra),
      };
    }
    levels.length = list.length;
    for (let i = Math.max(keep, 1) - 1; i < list.length - 1; i++) {
      if (i >= keep || !levels[i].children) levels[i].children = state(inner(i + 1));
    }
    if (keep === 0) {
      root?.destroy();
      root = mount_props(levels[0].comp, target, propsOf(levels[0]));
    } else if (keep < list.length) {
      set(levels[keep - 1].children!, inner(keep));
    }
    flush();
  }

  async function go(url: URL, how: How, push: "push" | "replace" | null): Promise<void> {
    const t0 = performance.now();
    const mine = ++seq;
    abort?.abort();
    const ctrl = (abort = new AbortController());
    const path = pathOf(url) ?? "/";
    const query = queryOf(url);
    let chain: Chain | null = null;
    let params: Record<string, string> = {};
    for (const c of chains) {
      const p = match(c, path);
      if (p) {
        chain = c;
        params = p;
        break;
      }
    }
    const ctx: RouteContext = { params, query, url, signal: ctrl.signal };
    // A redirect anywhere on the way: go there instead (this URL never shows).
    for (const r of chain?.routes ?? []) {
      if (r.redirect) {
        const to = typeof r.redirect === "function" ? r.redirect(ctx) : r.redirect;
        if (hashMode) {
          // the browser moves the hash; `hashchange` shows the page
          location.replace(new URL(hrefOf(to), location.href).href);
          if (how === "load") return go(new URL(location.href), how, null);
          return;
        }
        return go(new URL(hrefOf(to), location.href), how, push ?? "replace");
      }
    }
    const withComp = (chain?.routes ?? []).filter((r) => r.component);
    let list: Shown[];
    let title = opts.title;
    let failed: unknown = undefined;
    try {
      const comps = await Promise.all([
        opts.layout ? resolve(opts.layout) : null,
        ...(chain ? withComp.map((r) => resolve(r.component!)) : [opts.notFound ? resolve(opts.notFound) : null]),
      ]);
      const datas = chain ? await Promise.all(withComp.map((r) => (r.load ? r.load(ctx) : undefined))) : [];
      if (mine !== seq) return;
      list = [];
      if (comps[0]) list.push({ comp: comps[0], data: undefined, extra: {} });
      if (chain) {
        withComp.forEach((r, i) => {
          list.push({ comp: comps[i + 1]!, data: datas[i], extra: {} });
          const t = r.title;
          if (t !== undefined) title = typeof t === "function" ? t({ ...ctx, data: datas[i] }) : t;
        });
      } else if (comps[1]) list.push({ comp: comps[1], data: undefined, extra: { path } });
    } catch (e) {
      if (mine !== seq || ctrl.signal.aborted) return;
      failed = e;
      if (!opts.error) {
        console.error(e);
        throw e;
      }
      const [lay, err] = await Promise.all([opts.layout ? resolve(opts.layout) : null, resolve(opts.error)]);
      if (mine !== seq) return;
      list = [];
      if (lay) list.push({ comp: lay, data: undefined, extra: {} });
      list.push({ comp: err, data: undefined, extra: { error: e } });
    }
    if (hashMode) {
      // the hash already changed (links, navigate(), back): nothing to write to the history
    } else if (push && how !== "load") {
      const y = scrollY;
      history.replaceState({ ...(history.state ?? {}), wfScroll: [scrollX, y] }, "");
      if (push === "push") history.pushState({}, "", url.href);
      else history.replaceState({}, "", url.href);
    } else if (push === "replace") history.replaceState(history.state ?? {}, "", url.href);
    if (!list.length) {
      root?.destroy();
      root = null;
      levels = [];
    } else show(list, params, query);
    if (title !== undefined) document.title = title;
    const hash = hashMode ? "" : url.hash;
    set(current, { path, params, query, hash, pattern: chain?.pattern ?? null });
    // Scroll: back / forward to where it was, a #fragment to its element, anything else to the top.
    if (how === "back") {
      const s = (history.state as { wfScroll?: [number, number] } | null)?.wfScroll;
      if (s) scrollTo(s[0], s[1]);
    } else if (how !== "load") {
      const el = hash && document.getElementById(decodeURIComponent(hash.slice(1)));
      if (el) el.scrollIntoView();
      else scrollTo(0, 0);
    }
    dev.page = { route: chain?.pattern ?? "(not found)", params, query, data: list.length ? untrack(() => get(levels[levels.length - 1].data)) : undefined, title, error: failed };
    dev.hook?.(dev.page, how, location.href, performance.now() - t0);
  }

  function onClick(e: MouseEvent): void {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
    if (!a || (a.target && a.target !== "_self") || a.hasAttribute("download") || a.getAttribute("rel") === "external" || a.hasAttribute("data-wf-reload")) return;
    if (hashMode) {
      // `#/path` links: set the hash here, since a <base> or an embedded frame (srcdoc)
      // would make the browser resolve them against another page
      const raw = a.getAttribute("href") ?? "";
      if (!raw.startsWith("#")) return;
      e.preventDefault();
      if (location.hash !== raw) location.hash = raw;
      return;
    }
    const url = new URL(a.href, location.href);
    if (url.origin !== location.origin) return;
    if (pathOf(url) === null) return;
    // Only the #fragment differs: let the browser scroll.
    if (url.pathname === location.pathname && url.search === location.search && url.hash) return;
    e.preventDefault();
    void go(url, "navigate", "push");
  }
  const onPop = () => void go(new URL(location.href), "back", null);

  const router: Router = {
    ready,
    mount(t) {
      target = t;
      dev.router = "spa";
      active = { navigate: router.navigate, base };
      if ("scrollRestoration" in history) history.scrollRestoration = "manual";
      document.addEventListener("click", onClick);
      addEventListener(hashMode ? "hashchange" : "popstate", onPop);
      void go(new URL(location.href), "load", null).then(readyResolve, readyResolve);
      return router;
    },
    navigate(href, o) {
      const url = new URL(href.startsWith("/") ? hrefOf(href) : href, location.href);
      if (hashMode) {
        // change the hash only (works in sandboxed frames too); `hashchange` shows the page
        if (url.hash === location.hash) return go(url, "navigate", null);
        if (o?.replace) location.replace(url.href);
        else location.hash = url.hash;
        return Promise.resolve();
      }
      return go(url, "navigate", o?.replace ? "replace" : "push");
    },
    destroy() {
      document.removeEventListener("click", onClick);
      removeEventListener(hashMode ? "hashchange" : "popstate", onPop);
      root?.destroy();
      root = null;
      levels = [];
      if (active?.navigate === router.navigate) active = null;
    },
  };
  return router;
}
