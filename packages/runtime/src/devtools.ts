// `wingfold kit dev`: the debug panel. Only dev builds load this file (hmr.js starts it).
//
// A small button at the bottom right of the page (or Alt+Shift+D) opens it:
//
// - Components: the tree of the components on the page (each `.wf` file mounted)
//   with the elements and text each one renders (or the components alone:
//   "DOM" off), the engine each runs on (and why, in the detail), their props,
//   `$state` (editable: type a value, Enter) and `$derived`; hovering a row outlines it on the page, "Pick on page" picks
//   the element clicked (and shows the component it belongs to).
// The panel can be resized by dragging its left or top edge (or the corner);
// the size is kept.
// - Updates: each change of a `$state` (which component, which name, the new
//   value) and, optionally, a flash over each component as it updates.
// - Page: what the server gave the page now (params, data, layoutData,
//   form, error, locale) and each page shown so far (first load, links,
//   history, form posts, refreshes after a server edit), with how long it took.
//   With the SPA router (spa.ts): the route, its params and query, the pages shown.
// - Server: what the server did for each request (Kit only).
//
// `wingfold kit dev` loads it through hmr.js; `wingfold build --dev` through dev.js
// (Components and Updates; Page with the SPA router; the Server tab is Kit's).
//
// Nothing of this is in a production build: the runtime only calls the hooks
// of `hot` (index.ts) and `dev` (router.ts) when this file set them.
//
// `window.__wf_devtools` gives the same from the console (and to a browser
// extension later): `instances()`, `at(element)`, `select(id)`, `page()`,
// `updates()`, `visits()`.

import { flush, get, hot, onDestroy, set, untrack, type Component, type Derived, type Props, type Signal } from "./index.ts";
import { engine_read, engine_write, type WasmInstance } from "./engine.ts";
import { words } from "./blocks.ts";
import { dev, type How } from "./dev-hooks.ts";
import type { Names, Runs } from "./hot.ts";
import { HEADER_WORDS, Op } from "./ops.ts";

interface Owner {
  parent: Owner | null;
}

interface Inst {
  id: number;
  file: string;
  name: string;
  owner: Owner;
  props: Props;
  /** Its `$state`s (signals, or slots of its static-JS / WASM engine): read and write. */
  states: { name: string; get: () => unknown; set: (v: unknown) => void }[];
  deriveds: { name: string; get: () => unknown }[];
  /** Engine slots and what the Updates tab last saw of them. */
  engine?: { inst: WasmInstance; states: [string, number][]; last: Map<number, string>; wrote: boolean; runs: number };
  /** The engine it runs on, and why (from the compiler). */
  runs?: Runs;
  alive: boolean;
  /** Times one of its effects ran again, or its engine wrote the page (its DOM updated). */
  updates: number;
}

interface Update {
  t: number;
  inst: number;
  name: string;
  value: string;
}

interface Visit {
  t: number;
  how: How;
  url: string;
  ms: number;
}

/** A request the server recorded (kit trace.ts / wingfold_server trace.rs). */
interface ServerSpan {
  key: string;
  label: string;
  start: number;
  end: number;
  error?: boolean;
}

interface ServerRecord {
  id: number;
  at: number;
  method: string;
  path: string;
  kind: "page" | "data" | "action" | "api";
  status: number;
  ms: number;
  done: number | null;
  cache: string | null;
  spans: ServerSpan[];
}

const insts = new Map<number, Inst>();
const server: ServerRecord[] = [];
let serverWanted = 0;
let serverTimer: ReturnType<typeof setInterval> | null = null;
let serverError: string | null = null;
const opened = new Set<number>();
const byOwner = new WeakMap<Owner, Inst>();
const ranges = new WeakMap<Owner, [Node, Node]>();
const bySignal = new WeakMap<Signal<unknown>, [Inst, string]>();
const byEngine = new WeakMap<WasmInstance, Inst>();
const updates: Update[] = [];
const visits: Visit[] = [];
let nextId = 1;
let started = false;
/** Started by `wingfold kit dev` (the Server tab, the Kit router's page data). */
let kit = true;
/** Goes up with every change the panels show (the DevTools extension polls it). */
let version = 0;

const namesOf = (fn: Component, kind: "state" | "derived") =>
  [...String(fn).matchAll(kind === "state" ? /let (\w+) = \$\.state\(/g : /let (\w+) = \$\.derived\(/g)].map((m) => m[1]);

/** hmr.js: a component instance was made (its script ran under `owner`). */
export function created(
  file: string,
  impl: Component,
  owner: object | null,
  props: Props,
  states: Signal<unknown>[],
  deriveds: Derived<unknown>[],
  /**
   * The names, from the compiler (a bundler may shorten them in the code): signals in
   * order of creation, and the engine's slots (`[name, derived]` by slot number).
   */
  names?: Names,
  /** The component's static-JS / WASM engine instance, if it has one. */
  engine?: WasmInstance | null,
): void {
  if (!owner) return;
  const sn = names?.state ?? namesOf(impl, "state");
  const dn = names?.derived ?? namesOf(impl, "derived");
  const base = file.split("/").pop()!.replace(/\.(js|wf)$/, "");
  // Props with a default (`{ start = 0 }`) come first, as deriveds of the runtime's own: only the named ones are the script's.
  const own = deriveds.slice(Math.max(0, deriveds.length - dn.length));
  const inst: Inst = {
    id: nextId++,
    file: file.replace(/^\/_wf\//, "").replace(/\.js$/, ".wf"),
    // `wingfold build --dev` gives the source file (its name survives minifying; the function's may not).
    name: file.endsWith(".wf") || base.startsWith("+") || !impl.name || impl.name === "default" ? base : impl.name,
    owner: owner as Owner,
    props,
    // The script's own come first; signals made later while rendering ({#each} rows…) are the runtime's.
    states: states.slice(0, sn.length).map((s, i) => ({ name: sn[i], get: () => s.v, set: (v: unknown) => (set(s, v), flush()) })),
    deriveds: own.map((d, i) => ({ name: dn[i], get: () => get(d) })),
    runs: names?.runs,
    alive: true,
    updates: 0,
  };
  // Values the engine keeps (static JS, WASM): read and written through the engine.
  const slots = names?.engine ?? [];
  if (engine && slots.length) {
    const st: [string, number][] = [];
    slots.forEach(([name, derived], k) => {
      if (derived) inst.deriveds.push({ name, get: () => engine_read(engine, k) });
      else {
        inst.states.push({ name, get: () => engine_read(engine, k), set: (v) => engine_write(engine, k, v) });
        st.push([name, k]);
      }
    });
    inst.engine = { inst: engine, states: st, last: new Map(st.map(([, k]) => [k, fingerprint(read(() => engine_read(engine, k)))])), wrote: false, runs: 0 };
    byEngine.set(engine, inst);
  }
  insts.set(inst.id, inst);
  byOwner.set(inst.owner, inst);
  states.slice(0, sn.length).forEach((s, k) => bySignal.set(s, [inst, sn[k]]));
  version++;
  onDestroy(() => {
    inst.alive = false;
    insts.delete(inst.id);
    if (selected === inst.id) selected = null;
    changed();
  });
  schedule();
}

/** Something the panels show changed. */
function changed(): void {
  version++;
  schedule();
}

/** The component an owner belongs to (itself or the nearest above). */
function instOf(o: Owner | null, skipSelf = false): Inst | null {
  let x = skipSelf ? o?.parent ?? null : o;
  while (x) {
    const i = byOwner.get(x);
    if (i) return i;
    x = x.parent;
  }
  return null;
}

// The runtime's hooks, from the start: components mount (and hydrate) before
// the page connects to the dev server. hmr.js (imported by every component
// module of a dev build) imports this file first.
hot.block = (o, s, e) => void ranges.set(o as Owner, [s, e]);
hot.write = (s) => {
  const hit = bySignal.get(s);
  if (!hit) return;
  updates.push({ t: Date.now(), inst: hit[0].id, name: hit[1], value: preview(s.v, 120) });
  if (updates.length > 300) updates.splice(0, 100);
  changed();
};
/** The whole value as text, to see whether it changed (a preview is cut short). */
function fingerprint(v: unknown): string {
  try {
    return JSON.stringify(v) ?? String(v);
  } catch {
    return preview(v, 1e6);
  }
}

// An engine writes the page itself, without an effect: an update of its component,
// unless it only tells JS what changed (then effects write).
hot.engineWrites = (e, c) => {
  const en = byEngine.get(e)?.engine;
  if (!en) return;
  for (let k = HEADER_WORDS; k < c.length && !en.wrote; k += words(c[k])) {
    en.wrote = c[k] !== Op.Notify && c[k] !== Op.RowChanged && c[k] !== Op.ArrayReshaped;
  }
};

/** Below this many items, WebAssembly saves at most about 0.02 ms per update (sorting; less for a pass over the array). */
const FEW_ITEMS = 100;
/** Updates to see before saying so: the data may still be loading. */
const ENOUGH_RUNS = 5;
/** Files whose components have had enough items. */
const enough = new Set<string>();
/** Files told about, and what the panel says next to their components. */
const small = new Map<string, string>();

/** Says so (once in the console, and in the panel) when WebAssembly was picked for work on an array that turns out to be small. */
function judgeSize(i: Inst, e: WasmInstance): void {
  if (!i.runs?.items || enough.has(i.file)) return;
  let most = 0;
  e.m.types.forEach((t, k) => {
    if (t === 4) most = Math.max(most, e.m.x.l(e.m.x.g(e.p, k)));
  });
  if (most >= FEW_ITEMS) {
    enough.add(i.file);
    if (small.delete(i.file)) changed();
    return;
  }
  if (small.has(i.file) || most === 0 || ++i.engine!.runs < ENOUGH_RUNS) return;
  const text =
    `Wasm was picked (${i.runs.why}), but its largest array has only ${most} item${most === 1 ? "" : "s"}. ` +
    `With so few, static JS is as fast and needs no .wasm file: consider <script lang="ts" engine="js"> (engine="wasm" keeps Wasm, without this message).`;
  small.set(i.file, text);
  console.warn(`wingfold: ${i.name} (${i.file}): ${text}`);
  changed();
}

/** What `judgeSize` said about this component (not after an edit that sets its engine). */
const noteOf = (i: Inst): string | null => (i.runs?.items && small.get(i.file)) || null;

// An engine ran: count it if it wrote the page, and log the `$state`s it changed (they are not signals JS writes).
hot.engineRan = (e) => {
  const inst = byEngine.get(e);
  const en = inst?.engine;
  if (!inst || !en) return;
  if (en.wrote) {
    en.wrote = false;
    updated(inst);
  }
  judgeSize(inst, e);
  let any = false;
  for (const [name, k] of en.states) {
    const v = read(() => engine_read(e, k));
    const now = fingerprint(v);
    if (en.last.get(k) === now) continue;
    en.last.set(k, now);
    updates.push({ t: Date.now(), inst: inst.id, name, value: preview(v, 120) });
    any = true;
  }
  if (!any) return;
  if (updates.length > 300) updates.splice(0, 100);
  changed();
};
hot.run = (o) => {
  const i = instOf(o as Owner);
  if (i) updated(i);
};

/** The component's DOM updated. */
function updated(i: Inst): void {
  i.updates++;
  version++;
  if (flashOn) flash(i);
}

/** Shows the panel's button and listens to the router (once). `kit`: started by `wingfold kit dev`. */
export function start(opts: { kit?: boolean } = {}): void {
  if (started) return;
  started = true;
  kit = opts.kit ?? true;
  dev.hook = (_p, how, url, ms) => {
    visits.push({ t: Date.now(), how, url, ms });
    if (visits.length > 100) visits.shift();
    changed();
  };
  // The Kit router says nothing about the first page (the server rendered it); the SPA router reports it.
  if (kit) visits.push({ t: Date.now(), how: "load", url: location.href, ms: performance.now() });
  (window as unknown as { __wf_devtools: unknown }).__wf_devtools = {
    kit: () => kit,
    instances: () => [...insts.values()].map(summary),
    select: (id: number) => (open(true), select(id)),
    at: (n: Node) => {
      const i = instAt(n);
      return i && summary(i);
    },
    page: () => dev.page,
    updates: () => updates.slice(),
    visits: () => visits.slice(),
    // For the DevTools extension (chrome.devtools.inspectedWindow.eval: JSON only).
    version: () => version,
    snapshot,
    setState,
    highlight: (id: number | null) => outline(id === null ? null : insts.get(id) ?? null),
    element: (id: number) => firstElement(insts.get(id)),
    flash: (on: boolean) => {
      flashOn = on;
      store.set("flash", on ? "1" : "0");
      changed();
    },
    pick: (on: boolean) => (on ? startPicking() : stopPicking()),
    clearUpdates: () => {
      updates.length = 0;
      changed();
    },
    /** The extension shows the server's timeline: fetch it (for a few seconds after each call). */
    watchServer: () => wantServer(),
    clearServer: () => {
      server.length = 0;
      changed();
    },
  };
  const boot = () => mountPanel();
  if (document.body) boot();
  else addEventListener("DOMContentLoaded", boot);
}

function summary(i: Inst) {
  return {
    id: i.id,
    name: i.name,
    file: i.file,
    parent: instOf(i.owner, true)?.id ?? null,
    props: Object.fromEntries(Object.keys(i.props).map((k) => [k, read(() => i.props[k]())])),
    state: Object.fromEntries(i.states.map((x) => [x.name, read(x.get)])),
    derived: Object.fromEntries(i.deriveds.map((x) => [x.name, read(x.get)])),
    updates: i.updates,
    engine: i.runs?.on ?? null,
    engineWhy: runsText(i),
    engineNote: noteOf(i),
  };
}

/** `auto → Wasm (sorts an array)`; `Wasm (the component sets engine="wasm")`; `static JS (set for the whole build)`. */
function runsText(i: Inst): string | null {
  const r = i.runs;
  if (!r) return null;
  if (r.by === "auto") return `auto → ${r.on} (${r.why})`;
  return `${r.on} (${r.by === "component" ? `the component sets ${r.why}` : "set for the whole build"})`;
}

/** Everything the extension's panel shows, as JSON (values as text). */
function snapshot() {
  const p = dev.page;
  return {
    version,
    kit,
    tabs: tabsShown(),
    flash: flashOn,
    selected,
    picking,
    url: location.pathname + location.search,
    instances: [...insts.values()].sort(order).map((i) => ({
      id: i.id,
      name: i.name,
      file: i.file,
      parent: instOf(i.owner, true)?.id ?? null,
      updates: i.updates,
      engine: i.runs?.on ?? null,
      engineWhy: runsText(i),
      engineNote: noteOf(i),
      props: Object.keys(i.props).map((k) => [k, preview(read(() => i.props[k]()))]),
      state: i.states.map((x) => [x.name, editable(read(x.get))]),
      derived: i.deriveds.map((x) => [x.name, preview(read(x.get))]),
    })),
    updates: updates.slice(-200).map((u) => ({ ...u, component: insts.get(u.inst)?.name ?? null })),
    page: p
      ? Object.fromEntries(
          (["route", "params", "query", "data", "layoutData", "form", "error", "title", "locale"] as const).filter((k) => p[k] !== undefined).map((k) => [k, preview(p[k], 4000)]),
        )
      : {},
    visits: visits.slice(),
    server: server.slice(-100),
    serverError,
  };
}

/** Fetches the server's timeline every second while someone looks at it. */
function wantServer(): void {
  serverWanted = Date.now();
  if (serverTimer) return;
  serverTimer = setInterval(() => void pollServer(), 1000);
  void pollServer();
}

async function pollServer(): Promise<void> {
  const looking = isOpen && tab === "server";
  if (!looking && Date.now() - serverWanted > 3000) {
    if (serverTimer) clearInterval(serverTimer);
    serverTimer = null;
    return;
  }
  // From the newest kept, or the oldest still streaming (its end comes later).
  const pendingIds = server.filter((r) => r.done === null).map((r) => r.id - 1);
  const since = Math.min(server.length ? server[server.length - 1].id : 0, ...pendingIds);
  try {
    const res = await fetch(new URL(`/__wf_dev/timeline?since=${since}`, location.href));
    if (!res.ok) throw new Error(`${res.status}`);
    const { records } = (await res.json()) as { records: ServerRecord[] };
    serverError = null;
    let any = false;
    for (const r of records) {
      const i = server.findIndex((x) => x.id === r.id);
      if (i >= 0) {
        if (JSON.stringify(server[i]) === JSON.stringify(r)) continue;
        server[i] = r;
      } else server.push(r);
      any = true;
    }
    if (server.length > 300) server.splice(0, server.length - 300);
    if (any) changed();
  } catch (e) {
    const msg = `cannot read the server's records (${(e as Error).message}). If the server just restarted, wait a moment`;
    if (serverError !== msg) {
      serverError = msg;
      changed();
    }
  }
}

/** Writes a `$state` from text (JSON): null, or why it could not. */
function setState(id: number, name: string, text: string): string | null {
  const i = insts.get(id);
  const st = i?.states.find((x) => x.name === name);
  if (!st) return "that component is gone";
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return "not valid JSON (put strings in \"…\")";
  }
  st.set(v);
  return null;
}

/** The first element of a component's DOM (for the Elements panel). */
function firstElement(i: Inst | undefined): Element | null {
  const r = i && ranges.get(i.owner);
  if (!r) return null;
  for (let n: Node | null = r[0]; n; n = n.nextSibling) {
    if (n.nodeType === 1) return n as Element;
    if (n === r[1]) break;
  }
  return r[0].parentElement;
}

function read(fn: () => unknown): unknown {
  try {
    return untrack(fn);
  } catch (e) {
    return `(unreadable: ${(e as Error).message})`;
  }
}

/** A short, safe text for any value (cycles, DOM nodes, promises, long lists). */
export function preview(v: unknown, max = 400): string {
  const seen = new WeakSet<object>();
  const walk = (x: unknown, depth: number): string => {
    if (x === undefined) return "undefined";
    if (x === null || typeof x === "number" || typeof x === "boolean") return String(x);
    if (typeof x === "string") return JSON.stringify(x);
    if (typeof x === "bigint") return `${x}n`;
    if (typeof x === "function") return `ƒ ${x.name || "()"}`;
    if (typeof x !== "object") return String(x);
    if (x instanceof Promise || typeof (x as { then?: unknown }).then === "function") return "Promise";
    if (typeof (x as Node).nodeType === "number" && typeof (x as Node).nodeName === "string") return `<${(x as Node).nodeName.toLowerCase()}>`;
    if (x instanceof Date) return `Date(${x.toISOString()})`;
    if (seen.has(x)) return "(circular)";
    seen.add(x);
    if (depth > 4) return Array.isArray(x) ? `[…${x.length}]` : "{…}";
    if (Array.isArray(x)) {
      const items = x.slice(0, 20).map((y) => walk(y, depth + 1));
      if (x.length > 20) items.push(`…${x.length - 20} more`);
      return `[${items.join(", ")}]`;
    }
    const keys = Object.keys(x);
    const items = keys.slice(0, 20).map((k) => `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : JSON.stringify(k)}: ${walk((x as Record<string, unknown>)[k], depth + 1)}`);
    if (keys.length > 20) items.push(`…${keys.length - 20} more`);
    return `{${items.join(", ")}}`;
  };
  const s = walk(v, 0);
  return s.length > max ? s.slice(0, max) + "…" : s;
}

/** The value a state editor starts with (JSON when it can be, else the preview). */
function editable(v: unknown): string {
  try {
    const j = JSON.stringify(v);
    if (j !== undefined) return j;
  } catch {
    // a cycle, a bigint: shown, not editable as JSON
  }
  return preview(v);
}

// ---------------------------------------------------------------- the panel

const css = `
:host{all:initial}
*{box-sizing:border-box}
.btn{position:fixed;right:12px;bottom:12px;z-index:2147483646;width:40px;height:40px;display:grid;place-items:center;padding:0;background:#161b25;border:1px solid #3a4356;border-radius:12px;cursor:pointer;box-shadow:0 2px 10px rgba(0,0,0,.3);transition:transform .15s,border-color .15s}
.btn:hover{transform:translateY(-1px);border-color:#6d6af2}
.btn[aria-expanded=true]{border-color:#8b7cf6;box-shadow:0 0 0 3px rgba(139,124,246,.25),0 2px 10px rgba(0,0,0,.3)}
.btn svg{width:24px;height:24px;display:block}
.panel{position:fixed;right:12px;bottom:60px;z-index:2147483646;width:min(460px,calc(100vw - 24px));height:min(520px,calc(100vh - 84px));display:flex;flex-direction:column;background:#161b25;color:#dfe5ee;border:1px solid #3a4356;border-radius:10px;font:12px/1.5 system-ui,sans-serif;box-shadow:0 8px 28px rgba(0,0,0,.35);overflow:hidden}
.panel[hidden]{display:none}
.rz{position:absolute;z-index:1}
.rz-l{left:0;top:10px;bottom:0;width:6px;cursor:ew-resize}
.rz-t{top:0;left:10px;right:0;height:6px;cursor:ns-resize}
.rz-tl{left:0;top:0;width:12px;height:12px;cursor:nwse-resize}
.panel.resizing{user-select:none}
.tw{display:inline-block;width:12px;color:#7d889b;text-align:center}
.el{color:#e599f7}
.at{color:#ffd43b}
.tx{color:#cfd7e3}
.row.node{font-family:ui-monospace,monospace;font-size:11.5px}
.head{display:flex;gap:4px;align-items:center;padding:6px 8px;border-bottom:1px solid #2c3445;background:#1d2330}
.tab{background:none;border:0;color:#9aa6ba;font:inherit;padding:4px 8px;border-radius:6px;cursor:pointer}
.tab[aria-selected=true]{background:#2c3445;color:#fff}
.sp{flex:1}
.tool{background:none;border:1px solid #3a4356;color:#cfd7e3;font:inherit;padding:2px 8px;border-radius:6px;cursor:pointer}
.tool[aria-pressed=true]{background:#3b5bdb;border-color:#3b5bdb;color:#fff}
.body{flex:1;overflow:auto;padding:6px 8px;container-type:size}
.split{display:flex;flex-direction:column;height:100%}
.tree{flex:1 1 45%;overflow:auto;border-bottom:1px solid #2c3445;padding-bottom:4px}
.detail{flex:1 1 55%;overflow:auto;padding-top:6px}
@container (min-width:640px){.split{flex-direction:row}.tree{flex:1 1 55%;border-bottom:0;border-right:1px solid #2c3445;padding:0 6px 0 0}.detail{flex:1 1 45%;padding:0 0 0 10px}}
.row{padding:1px 4px;border-radius:4px;cursor:pointer;white-space:nowrap}
.row:hover{background:#232b3a}
.row[aria-current=true]{background:#2f3d5a}
.name{color:#8fc1ff}
.dim{color:#7d889b}
.n{color:#f0b46b}
h3{font-size:11px;margin:8px 0 2px;color:#9aa6ba;font-weight:600}
.kv{display:grid;grid-template-columns:max-content 1fr;gap:2px 8px;align-items:start}
.k{color:#c7a6ff}
.v{font-family:ui-monospace,monospace;word-break:break-all;white-space:pre-wrap}
input.v{width:100%;background:#0f131a;color:#e8ecf3;border:1px solid #2c3445;border-radius:4px;padding:1px 4px;font:12px ui-monospace,monospace}
input.v:focus{outline:none;border-color:#3b5bdb}
input.bad{border-color:#e03131}
.log{font-family:ui-monospace,monospace;border-bottom:1px solid #212837;padding:2px 0}
.empty{color:#7d889b;padding:8px 0}
.bad{color:#ff6b6b}
.tag{font-size:11px;border:1px solid #3a4356;border-radius:3px;padding:0 4px;color:#cfd7e3}
.fall{padding:2px 0 6px 8px;border-bottom:1px solid #212837}
.step{display:grid;grid-template-columns:minmax(120px,42%) 1fr 64px;gap:6px;align-items:center;font-size:11px}
.lbl{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:#c7a6ff}
.track{position:relative;height:8px;background:#0f131a;border-radius:2px}
.bar{position:absolute;top:0;height:8px;background:#3b5bdb;border-radius:2px}
.bar.err{background:#e03131}
.step .n{text-align:right}
`;

let host: HTMLElement | null = null;
let root: ShadowRoot;
let panel: HTMLElement;
let bodyEl: HTMLElement;
let isOpen = false;
let tab: "tree" | "updates" | "page" | "server" = "tree";
let selected: number | null = null;
let flashOn = false;
let picking = false;
let pending = false;
let box: HTMLElement | null = null;
/** Components tab: the elements and text too (off: the components alone). */
let domView = true;
/** The element or text node picked in the tree (or on the page). */
let selNode: Node | null = null;
/** Elements opened / closed in the tree by hand (an element holding a component starts open). */
let openEls = new WeakSet<Node>();
let closedEls = new WeakSet<Node>();
/** Components folded in the tree. */
const foldedInsts = new Set<number>();
/** The component each node row of the last render belongs to. */
let rowOwner = new WeakMap<Node, Inst>();
/** Scroll the current row into view on the next render. */
let reveal = false;

const MIN_W = 300;
const MIN_H = 220;

const store = {
  get(k: string): string | null {
    try {
      return sessionStorage.getItem("wf-devtools:" + k);
    } catch {
      return null;
    }
  },
  set(k: string, v: string): void {
    try {
      sessionStorage.setItem("wf-devtools:" + k, v);
    } catch {
      // storage off: the panel just forgets
    }
  },
};

/** The panel's size, kept across pages and reloads. */
const sizeStore = {
  get(): [number, number] | null {
    try {
      const v = JSON.parse(localStorage.getItem("wf-devtools:size") ?? "null");
      return Array.isArray(v) && v.length === 2 ? [Number(v[0]), Number(v[1])] : null;
    } catch {
      return null;
    }
  },
  set(w: number, h: number): void {
    try {
      localStorage.setItem("wf-devtools:size", JSON.stringify([w, h]));
    } catch {
      // storage off: the size is just not kept
    }
  },
};

function applySize(w: number, h: number): void {
  const maxW = Math.max(MIN_W, innerWidth - 24);
  const maxH = Math.max(MIN_H, innerHeight - 72);
  panel.style.width = `${Math.round(Math.min(Math.max(w, MIN_W), maxW))}px`;
  panel.style.height = `${Math.round(Math.min(Math.max(h, MIN_H), maxH))}px`;
}

/** Drag handles on the left edge, the top edge and the top-left corner (the panel sits at the bottom right). */
function resizeHandles(): HTMLElement[] {
  return (["l", "t", "tl"] as const).map((k) => {
    const h = el("div", { class: `rz rz-${k}`, title: "Drag to resize (double-click: default size)" });
    h.onpointerdown = (e) => {
      e.preventDefault();
      h.setPointerCapture(e.pointerId);
      const r = panel.getBoundingClientRect();
      const x0 = e.clientX;
      const y0 = e.clientY;
      panel.classList.add("resizing");
      h.onpointermove = (m) => {
        const w = k === "t" ? r.width : r.width + (x0 - m.clientX);
        const hh = k === "l" ? r.height : r.height + (y0 - m.clientY);
        applySize(w, hh);
      };
      h.onpointerup = h.onpointercancel = () => {
        h.onpointermove = null;
        h.onpointerup = h.onpointercancel = null;
        panel.classList.remove("resizing");
        const now = panel.getBoundingClientRect();
        sizeStore.set(now.width, now.height);
      };
    };
    h.ondblclick = () => {
      panel.style.width = "";
      panel.style.height = "";
      try {
        localStorage.removeItem("wf-devtools:size");
      } catch {
        // nothing kept
      }
    };
    return h;
  });
}

/** The Wingfold logo (the same as the site's), for the panel's button. */
const LOGO = `<svg viewBox="0 0 32 32" fill="none" aria-hidden="true"><defs><linearGradient id="wf-dt-a" x1="4" y1="4" x2="28" y2="28" gradientUnits="userSpaceOnUse"><stop stop-color="#8B7CF6"/><stop offset="1" stop-color="#5B5BF0"/></linearGradient><linearGradient id="wf-dt-b" x1="12" y1="10" x2="30" y2="26" gradientUnits="userSpaceOnUse"><stop stop-color="#7DD3FC"/><stop offset="1" stop-color="#818CF8"/></linearGradient></defs><path d="M3 6.5c0-1.1 1.2-1.8 2.2-1.2L17 12.4v15.2L4 19.8a2 2 0 0 1-1-1.7V6.5Z" fill="url(#wf-dt-a)"/><path d="M17 12.4 27.8 5.9c1-.6 2.2.1 2.2 1.3v10.4a2 2 0 0 1-1 1.7L17 27.6V12.4Z" fill="url(#wf-dt-b)" opacity=".92"/><path d="M17 12.4v15.2" stroke="#fff" stroke-opacity=".55" stroke-width="1.2"/></svg>`;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function mountPanel(): void {
  if (host) return;
  host = el("div", { "data-wf-devtools": "" });
  root = host.attachShadow({ mode: "open" });
  root.append(el("style", {}, css));
  const btn = el("button", { class: "btn", title: "Wingfold debug panel (Alt+Shift+D)", "aria-label": "Wingfold debug panel", "aria-expanded": "false" });
  btn.innerHTML = LOGO;
  btn.onclick = () => open(!isOpen);
  panel = el("div", { class: "panel", hidden: "" });
  root.append(btn, panel);
  document.documentElement.append(host);
  addEventListener("keydown", (e) => {
    if (e.altKey && e.shiftKey && e.code === "KeyD") {
      e.preventDefault();
      open(!isOpen);
    }
    if (e.key === "Escape" && picking) stopPicking();
  });
  tab = (store.get("tab") as typeof tab) ?? "tree";
  flashOn = store.get("flash") === "1";
  domView = store.get("dom") !== "0";
  const size = sizeStore.get();
  if (size) applySize(size[0], size[1]);
  addEventListener("resize", () => {
    const now = sizeStore.get();
    if (now && isOpen) applySize(now[0], now[1]);
  });
  if (store.get("open") === "1") open(true);
}

function open(on: boolean): void {
  if (!host) mountPanel();
  isOpen = on;
  store.set("open", on ? "1" : "0");
  panel.hidden = !on;
  root.querySelector(".btn")?.setAttribute("aria-expanded", String(on));
  if (!on) {
    outline(null);
    stopPicking();
  }
  render();
}

function select(id: number | null): void {
  selected = id;
  selNode = null;
  tab = "tree";
  if (id !== null) {
    const i = insts.get(id);
    for (let x = i ? instOf(i.owner, true) : null; x; x = instOf(x.owner, true)) foldedInsts.delete(x.id);
    reveal = true;
  }
  changed();
  render();
}

/** Picks an element or text node: opens the tree down to it and shows its component. */
function selectNode(n: Node): void {
  const i = instAt(n);
  selected = i?.id ?? null;
  selNode = n.nodeType === 1 || n.nodeType === 3 ? n : null;
  tab = "tree";
  store.set("tab", "tree");
  for (let x = n.parentNode; x; x = x.parentNode) {
    openEls.add(x);
    closedEls.delete(x);
  }
  for (let x: Inst | null = i; x; x = instOf(x.owner, true)) foldedInsts.delete(x.id);
  reveal = true;
  changed();
  render();
}

function schedule(): void {
  if (!isOpen || pending) return;
  pending = true;
  const later = globalThis.requestAnimationFrame ?? ((f: () => void) => setTimeout(f, 16));
  later(() => {
    pending = false;
    // Typing into a state: wait (a render would take the field away).
    if (root.activeElement?.tagName === "INPUT") return;
    render();
  });
}

function render(): void {
  if (!host || !isOpen) return;
  const shown = tabsShown();
  if (!shown.includes(tab)) tab = "tree";
  const labels: Record<typeof tab, string> = { tree: "Components", updates: "Updates", page: "Page", server: "Server" };
  const tabs = shown.map((k) => [k, labels[k]] as const);
  const head = el("div", { class: "head" });
  for (const [k, label] of tabs) {
    const b = el("button", { class: "tab", "aria-selected": String(tab === k) }, label);
    b.onclick = () => {
      tab = k;
      store.set("tab", k);
      render();
    };
    head.append(b);
  }
  head.append(el("span", { class: "sp" }));
  if (tab === "tree") {
    const dom = el("button", { class: "tool", "aria-pressed": String(domView), title: "Show the elements and text inside the components" }, "DOM");
    dom.onclick = () => {
      domView = !domView;
      store.set("dom", domView ? "1" : "0");
      reveal = true;
      render();
    };
    const pick = el("button", { class: "tool", "aria-pressed": String(picking), title: "Click an element on the page to pick it (Esc to stop)" }, "Pick on page");
    pick.onclick = () => (picking ? stopPicking() : startPicking());
    head.append(dom, pick);
  }
  if (tab === "updates") {
    const f = el("button", { class: "tool", "aria-pressed": String(flashOn), title: "Flash updated components on the page" }, "Flash updates");
    f.onclick = () => {
      flashOn = !flashOn;
      store.set("flash", flashOn ? "1" : "0");
      render();
    };
    const c = el("button", { class: "tool" }, "Clear");
    c.onclick = () => {
      updates.length = 0;
      render();
    };
    head.append(f, c);
  }
  if (tab === "server") {
    wantServer();
    const c = el("button", { class: "tool" }, "Clear");
    c.onclick = () => {
      server.length = 0;
      render();
    };
    head.append(c);
  }
  bodyEl = el("div", { class: "body" });
  if (tab === "tree") renderTree(bodyEl);
  else if (tab === "updates") renderUpdates(bodyEl);
  else if (tab === "server") renderServer(bodyEl, server, serverError, opened, render);
  else renderPage(bodyEl);
  // Keep where the lists were scrolled to (a render replaces them).
  const kept = [".tree", ".detail", ".body"].map((q) => panel.querySelector(q)?.scrollTop ?? 0);
  panel.replaceChildren(...resizeHandles(), head, bodyEl);
  [".tree", ".detail", ".body"].forEach((q, k) => {
    const e = panel.querySelector(q);
    if (e) e.scrollTop = kept[k];
  });
  if (reveal) {
    reveal = false;
    panel.querySelector('.tree [aria-current="true"]')?.scrollIntoView?.({ block: "nearest" });
  }
}

/** The tabs there is something for: Page with a router, Server with Kit. */
function tabsShown(): ("tree" | "updates" | "page" | "server")[] {
  const out: ("tree" | "updates" | "page" | "server")[] = ["tree", "updates"];
  if (kit || dev.router) out.push("page");
  if (kit) out.push("server");
  return out;
}

function children(): Map<number | null, Inst[]> {
  const m = new Map<number | null, Inst[]>();
  for (const i of insts.values()) {
    const p = instOf(i.owner, true)?.id ?? null;
    let l = m.get(p);
    if (!l) m.set(p, (l = []));
    l.push(i);
  }
  for (const l of m.values()) l.sort((a, b) => order(a, b));
  return m;
}

/** Document order of two instances (by their first node), creation order otherwise. */
function order(a: Inst, b: Inst): number {
  const ra = ranges.get(a.owner)?.[0];
  const rb = ranges.get(b.owner)?.[0];
  if (ra && rb && ra !== rb && ra.isConnected && rb.isConnected) return ra.compareDocumentPosition(rb) & 4 /* DOCUMENT_POSITION_FOLLOWING */ ? -1 : 1;
  return a.id - b.id;
}

function depthOf(i: Inst): number {
  let d = 0;
  for (let x = instOf(i.owner, true); x; x = instOf(x.owner, true)) d++;
  return d;
}

/** A short text for an element: `div#id.a.b`. */
function tagOf(e: Element): string {
  let t = e.tagName.toLowerCase();
  if (e.id) t += `#${e.id}`;
  const cls = typeof e.className === "string" ? e.className.trim() : "";
  if (cls) t += `.${cls.split(/\s+/).filter((c) => !c.startsWith("wf-")).slice(0, 3).join(".")}`;
  return t.replace(/\.$/, "");
}

function shortText(t: string, max = 60): string {
  const one = t.replace(/\s+/g, " ").trim();
  return one.length > max ? `${one.slice(0, max)}…` : one;
}

/** What is worth a row inside an element: elements and text that is not blank. */
function shownKids(n: Node): Node[] {
  const out: Node[] = [];
  for (let c = n.firstChild; c; c = c.nextSibling) {
    if (c.nodeType === 1 || (c.nodeType === 3 && c.textContent!.trim())) out.push(c);
  }
  return out;
}

function renderTree(body: HTMLElement): void {
  const tree = el("div", { class: "tree" });
  const kids = children();
  const compRow = (i: Inst, depth: number, foldable: boolean) => {
    const folded = foldedInsts.has(i.id);
    const tw = el("span", { class: "tw" }, foldable ? (folded ? "▸" : "▾") : "");
    const r = el(
      "div",
      { class: "row", "aria-current": String(i.id === selected && !selNode), style: `padding-left:${4 + depth * 14}px` },
      tw,
      el("span", { class: "name" }, `<${i.name}>`),
      " ",
      el("span", { class: "dim" }, i.file),
    );
    if (i.runs) r.append(" ", el("span", { class: "tag", title: runsText(i)! }, i.runs.on));
    const note = noteOf(i);
    if (note) r.append(" ", el("span", { class: "n", title: note }, "few items"));
    if (i.updates) r.append(" ", el("span", { class: "n", title: "Times updated" }, `×${i.updates}`));
    const toggle = () => {
      if (folded) foldedInsts.delete(i.id);
      else foldedInsts.add(i.id);
      render();
    };
    tw.onclick = (e) => {
      e.stopPropagation();
      if (foldable) toggle();
    };
    r.ondblclick = () => foldable && toggle();
    r.onclick = () => select(i.id);
    r.onmouseenter = () => outline(i);
    r.onmouseleave = () => outline(null);
    tree.append(r);
  };

  if (!domView) {
    const add = (i: Inst, depth: number) => {
      const ks = kids.get(i.id) ?? [];
      compRow(i, depth, ks.length > 0);
      if (!foldedInsts.has(i.id)) for (const c of ks) add(c, depth + 1);
    };
    for (const i of kids.get(null) ?? []) add(i, 0);
  } else {
    // Components and the nodes between their markers, in document order.
    const starts = new Map<Node, Inst[]>();
    for (const i of insts.values()) {
      const r = ranges.get(i.owner);
      if (!r || !r[0].isConnected) continue;
      let l = starts.get(r[0]);
      if (!l) starts.set(r[0], (l = []));
      l.push(i);
    }
    for (const l of starts.values()) l.sort((a, b) => depthOf(a) - depthOf(b));
    const shown = new Set<number>();
    rowOwner = new WeakMap();
    // Elements on the way to a component: open unless closed by hand.
    const onPath = new WeakSet<Node>();
    for (const start of starts.keys()) for (let x = start.parentNode; x && !onPath.has(x); x = x.parentNode) onPath.add(x);
    let rows = 0;
    const LIMIT = 4000;

    const nodeRow = (n: Node, depth: number, cur: Inst | null) => {
      if (rows++ > LIMIT) return;
      if (cur) rowOwner.set(n, cur);
      const pad = `padding-left:${4 + depth * 14}px`;
      const current = String(n === selNode);
      if (n.nodeType === 3) {
        const r = el("div", { class: "row node", "aria-current": current, style: pad }, el("span", { class: "tw" }), el("span", { class: "tx" }, `"${shortText(n.textContent!)}"`));
        r.onclick = () => selectNode(n);
        r.onmouseenter = () => outlineNode(n);
        r.onmouseleave = () => outline(null);
        tree.append(r);
        return;
      }
      const e = n as Element;
      const ks = shownKids(e);
      const onlyText = ks.length > 0 && ks.every((k) => k.nodeType === 3) && !hasComponentInside(e, starts);
      const foldable = ks.length > 0 && !onlyText;
      const opened = openEls.has(e) || (onPath.has(e) && !closedEls.has(e));
      const tw = el("span", { class: "tw" }, foldable ? (opened ? "▾" : "▸") : "");
      const r = el("div", { class: "row node", "aria-current": current, style: pad }, tw, el("span", { class: "el" }, `<${tagOf(e)}>`));
      if (onlyText) r.append(el("span", { class: "tx" }, shortText(e.textContent!)), el("span", { class: "el" }, `</${e.tagName.toLowerCase()}>`));
      else if (foldable && !opened) r.append(el("span", { class: "dim" }, "…"));
      const toggle = () => {
        if (opened) {
          openEls.delete(e);
          closedEls.add(e);
        } else {
          openEls.add(e);
          closedEls.delete(e);
        }
        render();
      };
      tw.onclick = (ev) => {
        ev.stopPropagation();
        if (foldable) toggle();
      };
      r.ondblclick = () => foldable && toggle();
      r.onclick = () => selectNode(e);
      r.onmouseenter = () => outlineNode(e);
      r.onmouseleave = () => outline(null);
      tree.append(r);
      if (foldable && opened) walk(e.firstChild, null, depth + 1, cur);
    };

    const enter = (i: Inst, depth: number) => {
      shown.add(i.id);
      compRow(i, depth, true);
      const r = ranges.get(i.owner)!;
      if (!foldedInsts.has(i.id)) walk(r[0], r[1], depth + 1, i);
      return r[1];
    };

    // The nodes from `first` to `last` (siblings; `last` null: to the end).
    function walk(first: Node | null, last: Node | null, depth: number, cur: Inst | null): void {
      for (let n = first; n; n = n.nextSibling) {
        if (rows > LIMIT) return;
        const next = starts.get(n)?.find((i) => !shown.has(i.id));
        if (next) {
          n = enter(next, depth);
          if (n === last) return;
          continue;
        }
        if (n === host) continue;
        if (n.nodeType === 1 || (n.nodeType === 3 && n.textContent!.trim())) nodeRow(n, depth, cur);
        if (n === last) return;
      }
    }

    for (const i of kids.get(null) ?? []) if (!shown.has(i.id)) enter(i, 0);
    if (rows > LIMIT) tree.append(el("div", { class: "empty" }, `Only the first ${LIMIT} rows are shown: fold some components`));
  }
  if (!insts.size) tree.append(el("div", { class: "empty" }, "No components yet"));
  const detail = el("div", { class: "detail" });
  const cur = selected !== null ? insts.get(selected) : undefined;
  if (selNode && selNode.isConnected) renderNode(detail, selNode);
  if (cur) renderDetail(detail, cur);
  else if (!selNode) detail.append(el("div", { class: "empty" }, "Pick a component or an element to see it (props, $state and $derived of its component)"));
  body.append(el("div", { class: "split" }, tree, detail));
}

/** Whether a component starts somewhere inside `e` (then its text is not shown inline). */
function hasComponentInside(e: Element, starts: Map<Node, Inst[]>): boolean {
  for (let c = e.firstChild; c; c = c.nextSibling) if (starts.has(c)) return true;
  return false;
}

/** The picked element or text: its tag, attributes and text, above its component. */
function renderNode(d: HTMLElement, n: Node): void {
  if (n.nodeType === 3) {
    d.append(el("h3", {}, "text"), el("div", { class: "v" }, preview(n.textContent, 2000)));
  } else {
    const e = n as Element;
    d.append(el("div", {}, el("span", { class: "el" }, `<${tagOf(e)}>`)));
    if (e.attributes.length) {
      d.append(el("h3", {}, "attributes"));
      const kv = el("div", { class: "kv" });
      for (const a of Array.from(e.attributes)) kv.append(el("span", { class: "at" }, a.name), el("span", { class: "v" }, a.value));
      d.append(kv);
    }
    const r = e.getBoundingClientRect();
    d.append(el("h3", {}, "box"), el("div", { class: "v dim" }, `${Math.round(r.width)} × ${Math.round(r.height)} at ${Math.round(r.left)}, ${Math.round(r.top)}`));
    const t = e.textContent ?? "";
    if (t.trim()) d.append(el("h3", {}, "text"), el("div", { class: "v" }, shortText(t, 300)));
  }
  d.append(el("h3", {}, "component"));
}

function renderDetail(d: HTMLElement, i: Inst): void {
  d.append(el("div", {}, el("span", { class: "name" }, `<${i.name}>`), " ", el("span", { class: "dim" }, i.file)));
  const why = runsText(i);
  if (why) d.append(el("h3", {}, "engine"), el("div", {}, why));
  const note = noteOf(i);
  if (note) d.append(el("div", { class: "n" }, note));
  const pk = Object.keys(i.props);
  if (pk.length) {
    d.append(el("h3", {}, "props"));
    const kv = el("div", { class: "kv" });
    for (const k of pk) kv.append(el("span", { class: "k" }, k), el("span", { class: "v" }, preview(read(() => i.props[k]()))));
    d.append(kv);
  }
  if (i.states.length) {
    d.append(el("h3", {}, "$state (Enter to change)"));
    const kv = el("div", { class: "kv" });
    for (const { name, get: value, set: write } of i.states) {
      const inp = el("input", { class: "v", spellcheck: "false", "aria-label": name });
      inp.value = editable(read(value));
      inp.onkeydown = (e) => {
        if (e.key === "Enter") {
          let v: unknown;
          try {
            v = JSON.parse(inp.value);
          } catch {
            inp.classList.add("bad");
            inp.title = "not valid JSON (put strings in \"…\")";
            return;
          }
          inp.classList.remove("bad");
          write(v);
          inp.blur();
          render();
        } else if (e.key === "Escape") {
          inp.blur();
          render();
        }
      };
      inp.onblur = () => schedule();
      kv.append(el("span", { class: "k" }, name), inp);
    }
    d.append(kv);
  }
  if (i.deriveds.length) {
    d.append(el("h3", {}, "$derived"));
    const kv = el("div", { class: "kv" });
    for (const x of i.deriveds) kv.append(el("span", { class: "k" }, x.name), el("span", { class: "v" }, preview(read(x.get))));
    d.append(kv);
  }
  if (!pk.length && !i.states.length && !i.deriveds.length) d.append(el("div", { class: "empty" }, "A component with no props and no state"));
}

function renderUpdates(body: HTMLElement): void {
  if (!updates.length) {
    body.append(el("div", { class: "empty" }, "Changes of $state show up here"));
    return;
  }
  for (const u of updates.slice().reverse()) {
    const i = insts.get(u.inst);
    const r = el(
      "div",
      { class: "log" },
      el("span", { class: "dim" }, time(u.t)),
      " ",
      el("span", { class: "name" }, `<${i?.name ?? "(removed component)"}>`),
      " ",
      el("span", { class: "k" }, u.name),
      " = ",
      el("span", { class: "v" }, u.value),
    );
    if (i) {
      r.style.cursor = "pointer";
      r.onclick = () => select(i.id);
      r.onmouseenter = () => outline(i);
      r.onmouseleave = () => outline(null);
    }
    body.append(r);
  }
}

const howLabel: Record<How, string> = { load: "first load", navigate: "navigation", back: "back / forward", submit: "form submission", refresh: "reloaded after a server change" };

function renderPage(body: HTMLElement): void {
  const p = dev.page;
  body.append(el("h3", {}, "Current page"));
  const kv = el("div", { class: "kv" });
  kv.append(el("span", { class: "k" }, "URL"), el("span", { class: "v" }, location.pathname + location.search));
  if (p) {
    const fields: [string, unknown][] = [
      ["route", p.route],
      ["params", p.params],
      ["query", p.query],
      ["data", p.data],
      ["layoutData", p.layoutData],
      ["form", p.form],
      ["error", p.error],
      ["title", p.title],
      ["locale", p.locale],
    ];
    for (const [k, v] of fields) if (v !== undefined) kv.append(el("span", { class: "k" }, k), el("span", { class: "v" }, preview(v, 4000)));
  }
  body.append(kv);
  body.append(el("h3", {}, "Pages shown"));
  for (const v of visits.slice().reverse()) {
    body.append(
      el(
        "div",
        { class: "log" },
        el("span", { class: "dim" }, time(v.t)),
        " ",
        el("span", { class: "k" }, howLabel[v.how]),
        " ",
        new URL(v.url).pathname + new URL(v.url).search,
        " ",
        el("span", { class: "n" }, `${Math.round(v.ms)} ms`),
      ),
    );
  }
}

const kindLabel: Record<ServerRecord["kind"], string> = { page: "page", data: "data", action: "action", api: "API" };

/** The server's requests, newest first; a click opens its steps as a waterfall. */
export function renderServer(body: HTMLElement, records: ServerRecord[], error: string | null, open: Set<number>, again: () => void): void {
  if (error) body.append(el("div", { class: "empty" }, error));
  if (!records.length) {
    body.append(el("div", { class: "empty" }, "When a page, data or API request comes in, the time it took on the server shows up here (hooks, middleware, load, actions, rendering, cache, streamed values)"));
    return;
  }
  for (const r of records.slice().reverse()) {
    const total = Math.max(r.done ?? r.ms, r.ms, ...r.spans.map((s) => s.end), 0.01);
    const status = el("span", { class: r.status >= 400 ? "bad" : "dim" }, String(r.status));
    const row = el(
      "div",
      { class: "log req", "data-id": String(r.id) },
      el("span", { class: "dim" }, time(r.at)),
      " ",
      el("span", { class: "k" }, r.method),
      " ",
      r.path,
      " ",
      el("span", { class: "dim" }, kindLabel[r.kind] ?? r.kind),
      " ",
      status,
      " ",
      el("span", { class: "n" }, `${r.ms} ms`),
    );
    if (r.done !== null && r.done > r.ms) row.append(el("span", { class: "dim" }, ` (${r.done} ms to the last value)`));
    if (r.done === null) row.append(el("span", { class: "dim" }, " (still sending)"));
    if (r.cache) row.append(" ", el("span", { class: "tag" }, `cache: ${r.cache}`));
    row.style.cursor = "pointer";
    row.onclick = () => {
      if (open.has(r.id)) open.delete(r.id);
      else open.add(r.id);
      again();
    };
    body.append(row);
    if (!open.has(r.id)) continue;
    const fall = el("div", { class: "fall" });
    const spans = r.spans.slice().sort((a, b) => a.start - b.start || (a.key.startsWith("value-") && b.key.startsWith("value-") ? a.end - b.end : b.end - a.end));
    if (!spans.length) fall.append(el("div", { class: "dim" }, r.cache === "hit" || r.cache === "stale" ? "Served from the cache, so no app code ran" : "No stages recorded"));
    for (const sp of spans) {
      const bar = el("div", { class: "bar" + (sp.error ? " err" : "") });
      bar.style.left = `${(sp.start / total) * 100}%`;
      bar.style.width = `max(2px, ${((sp.end - sp.start) / total) * 100}%)`;
      fall.append(el("div", { class: "step" }, el("span", { class: "lbl" }, sp.label), el("span", { class: "track" }, bar), el("span", { class: "n" }, `${Math.round((sp.end - sp.start) * 100) / 100} ms`)));
    }
    body.append(fall);
  }
}

function time(t: number): string {
  const d = new Date(t);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

// ------------------------------------------------------- outlines on the page

function rectOf(i: Inst): DOMRect | null {
  const r = ranges.get(i.owner);
  if (!r || !r[0].isConnected) return null;
  const range = document.createRange();
  range.setStartBefore(r[0]);
  range.setEndAfter(r[1]);
  const rect = range.getBoundingClientRect?.();
  return rect && (rect.width || rect.height) ? rect : null;
}

function overlayBox(rect: DOMRect, color: string, label?: string): HTMLElement {
  const b = el("div");
  b.style.cssText = `position:fixed;z-index:2147483645;pointer-events:none;left:${rect.left}px;top:${rect.top}px;width:${rect.width}px;height:${rect.height}px;outline:2px solid ${color};background:${color}22;border-radius:2px;transition:opacity .4s`;
  if (label) {
    const t = el("div", {}, label);
    t.style.cssText = `position:absolute;left:-2px;top:-20px;background:${color};color:#fff;font:600 11px/18px system-ui,sans-serif;padding:0 6px;border-radius:3px;white-space:nowrap`;
    b.append(t);
  }
  return b;
}

function outline(i: Inst | null): void {
  box?.remove();
  box = null;
  if (!i) return;
  const rect = rectOf(i);
  if (!rect) return;
  box = overlayBox(rect, "#3b5bdb", `<${i.name}>`);
  root.append(box);
}

function nodeRect(n: Node): DOMRect | null {
  if (!n.isConnected) return null;
  let rect: DOMRect | undefined;
  if (n.nodeType === 1) rect = (n as Element).getBoundingClientRect();
  else {
    const range = document.createRange();
    range.selectNodeContents(n);
    rect = range.getBoundingClientRect?.();
  }
  return rect && (rect.width || rect.height) ? rect : null;
}

/** Outlines one element or text node, labelled with its component and tag. */
function outlineNode(n: Node | null): void {
  box?.remove();
  box = null;
  if (!n) return;
  const rect = nodeRect(n);
  if (!rect) return;
  const i = rowOwner.get(n) ?? instAt(n);
  const what = n.nodeType === 1 ? tagOf(n as Element) : "text";
  box = overlayBox(rect, "#3b5bdb", i ? `<${i.name}> ${what}` : what);
  root.append(box);
}

function flash(i: Inst): void {
  const rect = rectOf(i);
  if (!rect || !host) return;
  const b = overlayBox(rect, "#f08c00");
  root.append(b);
  setTimeout(() => (b.style.opacity = "0"), 250);
  setTimeout(() => b.remove(), 700);
}

/** The innermost component whose DOM holds `n`: walks back from `n` to the nearest open start marker. */
export function instAt(n: Node): Inst | null {
  const starts = new Map<Node, Inst>();
  const ends = new Map<Node, Node>();
  for (const i of insts.values()) {
    const r = ranges.get(i.owner);
    if (!r || !r[0].isConnected) continue;
    const had = starts.get(r[0]);
    // Two components on one marker: the inner one (deeper) holds the nodes.
    if (!had || instOf(i.owner, true) === had) starts.set(r[0], i);
    ends.set(r[1], r[0]);
  }
  for (let x: Node | null = n; x; x = x.parentNode) {
    for (let y: Node | null = x; y; y = y.previousSibling) {
      const hit = starts.get(y);
      if (hit) return hit;
      // A component that ends before `n`: skip back over it.
      const start: Node | undefined = y !== x ? ends.get(y) : undefined;
      if (start && start.parentNode === y.parentNode) y = start;
    }
  }
  return null;
}

function onPickMove(e: MouseEvent): void {
  const t = e.target as Node;
  if (host?.contains(t)) return;
  outlineNode(t);
}

function onPickClick(e: MouseEvent): void {
  const t = e.target as Node;
  if (host?.contains(t)) return;
  e.preventDefault();
  e.stopPropagation();
  stopPicking();
  selectNode(t);
}

function startPicking(): void {
  if (picking) return;
  picking = true;
  version++;
  addEventListener("mousemove", onPickMove, true);
  addEventListener("click", onPickClick, true);
  render();
}

function stopPicking(): void {
  if (!picking) return;
  picking = false;
  version++;
  removeEventListener("mousemove", onPickMove, true);
  removeEventListener("click", onPickClick, true);
  outline(null);
  render();
}
