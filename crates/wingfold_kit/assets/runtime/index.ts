/**
 * Wingfold runtime — JS backend.
 *
 * The JS backend is the baseline: the same IR compiled to plain JS, using
 * the same fine-grained update model the WASM core will use. It is also
 * the fallback for anything that cannot run in WASM.
 *
 * Reactivity: push dirty flags, pull values. Effects are batched and
 * flushed in a microtask, or synchronously right after a DOM event handler.
 */

import type { WasmInstance } from "./engine.ts";

// ------------------------------------------------------------------ owners

/** A unit of lifetime: a component, a block, an `{#each}` row. */
interface Owner {
  parent: Owner | null;
  children: Owner[];
  effects: Effect[];
  cleanups: (() => void)[];
  destroyed: boolean;
}

let owner: Owner | null = null;

function newOwner(parent: Owner | null): Owner {
  const o: Owner = { parent, children: [], effects: [], cleanups: [], destroyed: false };
  parent?.children.push(o);
  return o;
}

function withOwner<T>(o: Owner | null, fn: () => T): T {
  const prev = owner;
  owner = o;
  try {
    return fn();
  } finally {
    owner = prev;
  }
}

function destroyOwner(o: Owner): void {
  if (o.destroyed) return;
  o.destroyed = true;
  for (const c of o.children) destroyOwner(c);
  for (const e of o.effects) disposeEffect(e);
  for (let i = o.cleanups.length - 1; i >= 0; i--) o.cleanups[i]();
  // A parent on its way out drops its children with it.
  if (o.parent && !o.parent.destroyed) {
    const list = o.parent.children;
    const i = list[list.length - 1] === o ? list.length - 1 : list.indexOf(o);
    if (i >= 0) list.splice(i, 1);
  }
}

/** Runs `fn` when the current owner is destroyed. */
export function onDestroy(fn: () => void): void {
  owner?.cleanups.push(fn);
}

/**
 * `$effect(() => { … })`: runs once the component is in the document, again
 * whenever what it read changes; the function it returns runs before each
 * re-run and when the component goes away.
 */
export function user_effect(fn: () => void | (() => void)): void {
  const o = owner ?? newOwner(null);
  queueMicrotask(() => {
    if (o.destroyed) return;
    withOwner(o, () =>
      effect(() => {
        writing = false; // the component's code, not the runtime's writes (`runEffect` puts it back)
        return fn();
      }),
    );
  });
}

// ---------------------------------------------------------------- context

const contexts = new WeakMap<Owner, Map<unknown, unknown>>();

/** `$context.set(key, value)`: seen by this component and every component below it. */
export function set_context<T>(key: unknown, value: T): T {
  const o = owner ?? newOwner(null);
  let m = contexts.get(o);
  if (!m) contexts.set(o, (m = new Map()));
  m.set(key, value);
  return value;
}

/** `$context.get(key)`: the nearest value set above (or here); `undefined` if none. */
export function get_context<T>(key: unknown): T | undefined {
  for (let o = owner; o; o = o.parent) {
    const m = contexts.get(o);
    if (m?.has(key)) return m.get(key) as T;
  }
  return undefined;
}

export function has_context(key: unknown): boolean {
  for (let o = owner; o; o = o.parent) if (contexts.get(o)?.has(key)) return true;
  return false;
}

// ---------------------------------------------------------------- signals

type Reaction = Derived<any> | Effect;

export class Signal<T> {
  v: T;
  /** Made with the first subscriber: most signals of a list's rows never have one. */
  subs: Set<Reaction> | null = null;
  /**
   * Changes to the list it holds, kept once an `{#each}` shows it (so the
   * each updates only the rows that changed): an index = that element was
   * replaced or edited in place; LIST = order or length changed, no element
   * edited; ANY = edited in place in an unknown way.
   */
  log: number[] | null = null;
  logStart = 0;
  constructor(v: T) {
    this.v = v;
  }
}

const LIST = -1;
const ANY = -2;

function logChange(s: Signal<any>, c: number): void {
  const l = s.log;
  if (!l) return;
  l.push(c);
  if (l.length > 8192) {
    l.splice(0, 4096);
    s.logStart += 4096;
  }
}

/** The item of an `{#each}` row that the list writes itself: when it is edited, its row is written at the next flush. */
class RowItem<T> extends Signal<T> {
  w: RowWriter;
  r: DrawnRow;
  constructor(v: T, w: RowWriter, r: DrawnRow) {
    super(v);
    this.w = w;
    this.r = r;
  }
}

export class Derived<T> {
  v: T = undefined as T;
  fn: () => T;
  dirty = true;
  deps = new Set<Signal<any> | Derived<any>>();
  subs: Set<Reaction> | null = null;
  constructor(fn: () => T) {
    this.fn = fn;
  }
}

class Effect {
  static nextId = 0;
  id = Effect.nextId++;
  fn: () => void | (() => void);
  deps = new Set<Signal<any> | Derived<any>>();
  cleanup: (() => void) | void = undefined;
  owner: Owner;
  queued = false;
  disposed = false;
  constructor(fn: () => void | (() => void), o: Owner) {
    this.fn = fn;
    this.owner = o;
  }
}

/** Constant value with the signal read interface (snippet args, each keys). */
export class Value<T> {
  v: T;
  constructor(v: T) {
    this.v = v;
  }
}

/**
 * What `engine.ts` adds: signals whose value lives in a compiled engine (static JS
 * or WebAssembly). Null until a component that has one loads it.
 */
export interface EngineHooks {
  Slot: abstract new (...args: any[]) => Signal<any>;
  read(s: Signal<any>): void;
  set<T>(s: Signal<T>, v: T): T;
  mutate<T, R>(s: Signal<T>, fn: (v: T) => R): R;
  /** An engine array as numbers, for a worker; null for anything else. */
  records(s: unknown): unknown;
}

export let engine: EngineHooks | null = null;

export function use_engine(e: EngineHooks): void {
  engine = e;
}

/** Changes on their way to and from the Worker of `<script worker>` components (`engine-worker.ts`). */
let settled: (() => Promise<void>) | null = null;

export function use_worker(f: () => Promise<void>): void {
  settled = f;
}

/**
 * Resolves once every change sent to the Worker has come back and been applied
 * (at once without `<script worker>` components). For tests and measurements.
 */
export const worker_settled = (): Promise<void> => settled?.() ?? Promise.resolve();

let current: Reaction | null = null;
let untracking = false;
/** The runtime is writing the page: the handlers of events that this causes wait (`event`). */
let writing = false;

/** Runs `fn`, which writes the page. */
export function write_page(fn: () => void): void {
  const prev = writing;
  writing = true;
  try {
    fn();
  } finally {
    writing = prev;
  }
}

function unlink(r: Reaction): void {
  for (const d of r.deps) d.subs!.delete(r);
  r.deps.clear();
}

export function state<T>(v: T): Signal<T> {
  const s = new Signal(v);
  hot.state?.(s);
  return s;
}

/** `$state` inside a function: each call makes its own. */
export function local_state<T>(v: T): Signal<T> {
  return new Signal(v);
}

/** `$derived` inside a function. */
export function local_derived<T>(fn: () => T): Derived<T> {
  return new Derived(fn);
}

/**
 * Development builds (hot.js, devtools.js): sees each state a component creates (to
 * keep it across an edit), its deriveds, the DOM range of each block, each
 * write and each effect run (for the debug panel). Null otherwise: nothing
 * extra runs.
 */
export const hot: {
  state: ((s: Signal<unknown>) => void) | null;
  derived: ((d: Derived<unknown>) => void) | null;
  block: ((o: object, start: Node, end: Node) => void) | null;
  write: ((s: Signal<unknown>) => void) | null;
  run: ((o: object) => void) | null;
  /** A component got its engine instance (static JS or WASM): its `$state`s live there. */
  engine: ((i: WasmInstance) => void) | null;
  /** An engine instance ran (a handler, a write from JS): its values may have changed. */
  engineRan: ((i: WasmInstance) => void) | null;
  /** An engine instance is about to write what these commands say (before `engineRan`). */
  engineWrites: ((i: WasmInstance, commands: Uint32Array) => void) | null;
  /** The mount places of the component that just finished running (hot updates). */
  live: (() => Set<() => void> | undefined) | null;
  /** The owner code runs under now (a component's, while its script runs). */
  owner: () => object | null;
} = { state: null, derived: null, block: null, write: null, run: null, engine: null, engineRan: null, engineWrites: null, live: null, owner: () => owner };

/** Development builds (`hot.ts`): how to mount the component that just ran here again, with its newest code, until destroyed. */
function hotSwap(swap: () => void, o: Owner): void {
  const live = hot.live?.();
  if (!live) return;
  live.add(swap);
  o.cleanups.push(() => live.delete(swap));
}

export function derived<T>(fn: () => T): Derived<T> {
  const d = new Derived(fn);
  hot.derived?.(d);
  return d;
}

export function value<T>(v: T): Value<T> {
  return new Value(v);
}

/**
 * Reads a signal and records the dependency. Anything that is not a signal
 * is returned as is: names imported from a `.wf.ts` module may be plain
 * functions or constants, which the compiler cannot tell apart per file.
 */
export function get<T>(s: Signal<T> | Derived<T> | Value<T> | T): T {
  if (engine && s instanceof engine.Slot) engine.read(s);
  if (s instanceof Derived) {
    if (s.dirty) recompute(s);
  } else if (s instanceof Value) {
    return s.v;
  } else if (!(s instanceof Signal)) {
    return s as T;
  }
  if (current && !untracking) {
    (s.subs ??= new Set()).add(current);
    current.deps.add(s);
  }
  return s.v;
}

function recompute<T>(d: Derived<T>): void {
  unlink(d);
  const prev = current;
  const prevUntracking = untracking;
  current = d;
  untracking = false;
  try {
    d.v = d.fn();
  } finally {
    current = prev;
    untracking = prevUntracking;
  }
  d.dirty = false;
}

/** The value of `s` now, with no dependency on it. */
export function peek<T>(s: Signal<T> | Derived<T> | T): T {
  const prev = untracking;
  untracking = true;
  try {
    return get(s);
  } finally {
    untracking = prev;
  }
}

/** Records a dependency on `s` without reading (or decoding) its value. */
export function track(s: Signal<any>): void {
  if (current && !untracking) {
    (s.subs ??= new Set()).add(current);
    current.deps.add(s);
  }
}

export function untrack<T>(fn: () => T): T {
  const prev = untracking;
  untracking = true;
  try {
    return fn();
  } finally {
    untracking = prev;
  }
}

export function set<T>(s: Signal<T>, v: T): T {
  if (engine && s instanceof engine.Slot) return engine.set(s, v);
  if (!Object.is(s.v, v)) {
    s.v = v;
    logChange(s, LIST);
    notify(s);
    hot.write?.(s);
  }
  return v;
}

/** `x++` / `x--`: returns the old value. */
export function update(s: Signal<number>, d: number): number {
  const old = peek(s);
  set(s, old + d);
  return old;
}

/** `++x` / `--x`: returns the new value. */
export function update_pre(s: Signal<number>, d: number): number {
  return set(s, peek(s) + d);
}

/** In-place change of an object or array held by a signal (`list.push(x)`). */
export function mutate<T, R>(s: Signal<T>, fn: (v: T) => R): R {
  if (engine && s instanceof engine.Slot) return engine.mutate(s, fn);
  const r = fn(s.v);
  logChange(s, ANY);
  notify(s);
  hot.write?.(s);
  return r;
}

/**
 * `sel === row.id` in `{#each}` rows, compiled to `$.is(selector, row.id)`:
 * one boolean signal per compared value, so a change of `sel` updates only
 * the row it leaves and the row it reaches.
 */
export class Selector {
  keys = new Map<unknown, Signal<boolean>>();
  cur: unknown;
  src: Signal<unknown> | Derived<unknown>;
  constructor(src: Signal<unknown> | Derived<unknown>) {
    this.src = src;
  }
}

export function selector(src: Signal<unknown> | Derived<unknown>): Selector {
  const sel = new Selector(src);
  effect(() => {
    const v = get(src);
    untrack(() => {
      const prev = sel.cur;
      sel.cur = v;
      if (Object.is(prev, v)) return;
      const a = sel.keys.get(prev);
      if (a) set(a, false);
      const b = sel.keys.get(v);
      if (b) set(b, true);
      // Values no row compares with any more.
      if (sel.keys.size > 256) for (const [k, s] of sel.keys) if (!s.subs?.size) sel.keys.delete(k);
    });
  });
  return sel;
}

export function is(sel: Selector, key: unknown): boolean {
  if (current && !untracking) {
    let s = sel.keys.get(key);
    if (!s) sel.keys.set(key, (s = new Signal(sel.cur === key)));
    get(s);
  }
  // The source's value now (a handler may run before the selector's effect).
  return untrack(() => get(sel.src)) === key;
}

/** `list[i] = x` / `list[i].done = true`: only element `i` changed. */
export function mutate_at<T, R>(s: Signal<T>, i: unknown, fn: (v: T) => R): R {
  if (engine && s instanceof engine.Slot) return engine.mutate(s, fn);
  const r = fn(s.v);
  logChange(s, typeof i === "number" && i >= 0 && Number.isInteger(i) ? i : ANY);
  notify(s);
  return r;
}

/** `list.splice(…)` / `list.push(x)` / `list.sort()`: order or length changed, no element edited. */
export function mutate_list<T, R>(s: Signal<T>, fn: (v: T) => R): R {
  if (engine && s instanceof engine.Slot) return engine.mutate(s, fn);
  const r = fn(s.v);
  logChange(s, LIST);
  notify(s);
  return r;
}

const queue: Effect[] = [];
let scheduled = false;

export function notify(s: Signal<any> | Derived<any>): void {
  if (s instanceof RowItem) s.w.later(s);
  if (s.subs?.size) mark(s.subs);
}

function mark(subs: Set<Reaction>): void {
  for (const r of [...subs]) {
    if (r instanceof Derived) {
      if (!r.dirty) {
        r.dirty = true;
        notify(r);
      }
    } else enqueue(r);
  }
}

function enqueue(e: Effect): void {
  if (e.queued || e.disposed) return;
  e.queued = true;
  queue.push(e);
  if (scheduled) return;
  scheduled = true;
  queueMicrotask(flush);
}

/** Runs every pending effect now. */
export function flush(): void {
  scheduled = false;
  while (queue.length) {
    const batch = queue.splice(0).sort((a, b) => a.id - b.id);
    for (const e of batch) {
      e.queued = false;
      if (!e.disposed && !e.owner.destroyed) {
        hot.run?.(e.owner);
        runEffect(e);
      }
    }
  }
}

function runEffect(e: Effect): void {
  if (typeof e.cleanup === "function") e.cleanup();
  unlink(e);
  const prev = current;
  const prevUntracking = untracking;
  const prevWriting = writing;
  current = e;
  untracking = false;
  writing = true;
  try {
    e.cleanup = withOwner(e.owner, e.fn);
  } finally {
    current = prev;
    untracking = prevUntracking;
    writing = prevWriting;
  }
}

function disposeEffect(e: Effect): void {
  e.disposed = true;
  if (typeof e.cleanup === "function") e.cleanup();
  unlink(e);
}

/** Creates an effect owned by the current owner and runs it once now. */
export function effect(fn: () => void | (() => void)): void {
  const o = owner ?? newOwner(null);
  const e = new Effect(fn, o);
  o.effects.push(e);
  runEffect(e);
}

// --------------------------------------------------------------- hydration
//
// Server-rendered HTML (wingfold kit) has the same nodes as the client's templates,
// plus markers around what the client inserts before its `<!>` anchors:
//
//   text slot     <!--t-->value<!---->        (the marker keeps the text apart)
//   block slot    <!--[-->…<!--]--><!---->    (if / each row / component / render)
//   list          <!--[--><!--[-->row<!--]-->…<!--]--><!---->
//
// While hydrating, a template is not cloned: it is walked side by side with
// the DOM from `cursor`, and each template node is matched to the existing
// node. Blocks take over their [ … ] range. Any difference throws Mismatch,
// and `hydrate` falls back to rendering from scratch.

export let hydrating = false;
/** Next DOM node to take over. */
export let cursor: Node | null = null;

/** `blocks.ts` moves on through the server's nodes. */
export function move_cursor(n: Node | null): Node | null {
  return (cursor = n);
}

export class Mismatch extends Error {}

export const isMarker = (n: Node | null | undefined, d: string): boolean => !!n && n.nodeType === 8 && (n as Comment).data === d;

/** The `]` closing the region opened by `open`. */
function regionEnd(open: Node): Node {
  let depth = 0;
  for (let n: Node | null = open; n; n = n.nextSibling) {
    if (isMarker(n, "[")) depth++;
    else if (isMarker(n, "]") && --depth === 0) return n;
  }
  throw new Mismatch("unclosed region");
}

/** The `[` of the region that ends right before `anchor`. */
export function regionBefore(anchor: Node): Node {
  let depth = 0;
  for (let n: Node | null = anchor.previousSibling; n; n = n.previousSibling) {
    if (isMarker(n, "]")) depth++;
    else if (isMarker(n, "[") && --depth === 0) return n;
  }
  throw new Mismatch("no region before an anchor");
}

/** Matches template nodes to DOM nodes from `dom` on; returns the node after them. */
function claim(tnodes: NodeListOf<ChildNode>, dom: Node | null, map: Map<Node, Node>): Node | null {
  for (let i = 0; i < tnodes.length; i++) {
    const t = tnodes[i];
    if (t.nodeType === 8) {
      // An anchor: skip what the server rendered into the slot before it.
      if (isMarker(dom, "t")) {
        dom = dom!.nextSibling;
        if (dom && dom.nodeType === 3) dom = dom.nextSibling;
      } else if (isMarker(dom, "[")) {
        dom = regionEnd(dom!).nextSibling;
      }
      if (!dom || dom.nodeType !== 8) throw new Mismatch("anchor");
    } else if (!dom || dom.nodeType !== t.nodeType || (t.nodeType === 1 && dom.nodeName !== t.nodeName)) {
      throw new Mismatch(`expected ${t.nodeName}, found ${dom?.nodeName}`);
    }
    map.set(t, dom);
    if (t.nodeType === 1 && t.firstChild) claim(t.childNodes, dom.firstChild, map);
    dom = dom.nextSibling;
  }
  return dom;
}

/** What a template returns while hydrating: the matched nodes, not a fragment. */
interface Claimed {
  claimed: true;
  top: Node[];
  tpl: NodeListOf<ChildNode>;
  map: Map<Node, Node>;
}

/** The text node of a text slot: the server's while hydrating, else a new one. */
export function slotText(anchor: Node): Text {
  if (hydrating) {
    const prev = anchor.previousSibling;
    if (prev && prev.nodeType === 3 && isMarker(prev.previousSibling, "t")) {
      prev.previousSibling!.remove();
      return prev as Text;
    }
    if (isMarker(prev, "t")) {
      const t = document.createTextNode("");
      prev!.parentNode!.replaceChild(t, prev!);
      return t;
    }
    throw new Mismatch("text slot");
  }
  const t = document.createTextNode("");
  anchor.parentNode!.insertBefore(t, anchor);
  return t;
}

/**
 * Hydrating a block slot: continue from the start of its region. Returns the
 * cursor to put back afterwards (the enclosing block continues from there).
 */
export function seekRegion(anchor: Node): Node | null {
  const saved = cursor;
  if (hydrating) cursor = regionBefore(anchor);
  return saved;
}

/** Hydrating a list: its rows are the regions inside its outer region (whose markers go). */
export function seekList(anchor: Node): Node | null {
  const saved = cursor;
  if (!hydrating) return saved;
  const open = regionBefore(anchor);
  const close = anchor.previousSibling!;
  cursor = open.nextSibling;
  open.parentNode!.removeChild(open);
  close.parentNode!.removeChild(close);
  return saved;
}

export function restore(saved: Node | null): void {
  if (hydrating) cursor = saved;
}

// -------------------------------------------------------------------- DOM

/** `within`: the element the nodes go into, if the parser has to know (their namespace is its). */
export function template(html: string, within?: "svg" | "math"): () => DocumentFragment {
  let tpl: HTMLTemplateElement | null = null;
  // The template's nodes imported into the live document once; each use clones them there
  // (importing every time adopts each node from the template's inert document).
  // A template of one element is cloned as that element, with no fragment around it.
  let live: Node | null = null;
  return () => {
    if (!tpl) {
      tpl = document.createElement("template");
      tpl.innerHTML = within ? `<${within}>${html}` : html;
      if (within) tpl.content.firstChild!.replaceWith(...tpl.content.firstChild!.childNodes);
    }
    if (hydrating) {
      const map = new Map<Node, Node>();
      const tnodes = tpl.content.childNodes;
      cursor = claim(tnodes, cursor, map);
      const c: Claimed = { claimed: true, top: Array.from(tnodes, (n) => map.get(n)!), tpl: tnodes, map };
      return c as unknown as DocumentFragment;
    }
    if (!live) {
      live = document.importNode(tpl.content, true);
      const only = live.firstChild;
      if (only && only === live.lastChild && only.nodeType === 1) live = only;
    }
    return live.cloneNode(true) as DocumentFragment;
  };
}

type Top = Node[] & { claimed?: Claimed };

export function nodes(f: DocumentFragment): Node[] {
  const c = f as unknown as Claimed;
  if (c.claimed) {
    const top: Top = c.top.slice();
    top.claimed = c;
    return top;
  }
  if (f.nodeType === 1) return [f];
  return Array.from(f.childNodes);
}

/** Follows a child-index path from a block's top-level nodes. */
export function at(top: Node[], path: number[]): Node {
  const c = (top as Top).claimed;
  if (c) {
    // Paths are template positions: follow them in the template, then map.
    let t: Node = c.tpl[path[0]];
    for (let i = 1; i < path.length; i++) t = t.childNodes[path[i]];
    return c.map.get(t)!;
  }
  // Sibling links instead of childNodes[i]: no live NodeList per step.
  let n = top[path[0]];
  for (let i = 1; i < path.length; i++) {
    n = n.firstChild!;
    for (let k = path[i]; k > 0; k--) n = n.nextSibling!;
  }
  return n;
}

/** Text for `{value}`: like `String(v)`, except null / undefined show nothing. */
function str(v: unknown): string {
  return v == null ? "" : String(v);
}

export function text(anchor: Node, fn: () => unknown): void {
  const t = slotText(anchor);
  effect(() => put(t, fn()));
}

/** Writes a text node, if its text changed. */
export function put(t: Node, v: unknown): void {
  const s = str(v);
  if ((t as Text).data !== s) (t as Text).data = s;
}

export { slotText as text_slot };

/** The one text node of an element whose whole content is `{value}`. */
export function text_in(el: Node): Node {
  return el.firstChild ?? el.appendChild(document.createTextNode(""));
}

export function el_text(el: Node, fn: () => unknown): void {
  effect(() => {
    const s = str(fn());
    if (el.textContent !== s) el.textContent = s;
  });
}

const PROPS = new Set(["value", "checked", "selected", "disabled", "indeterminate"]);

export function attr(el: Node, name: string, fn: () => unknown): void {
  effect(() => put_attr(el, name, fn()));
}

/** Writes an attribute, if it changed. */
export function put_attr(el: Node, name: string, v: unknown): void {
  const e = el as Element;
  if (PROPS.has(name)) {
    (e as any)[name] = name === "value" ? str(v) : !!v;
  } else if (v == null || v === false) {
    if (e.hasAttribute(name)) e.removeAttribute(name);
  } else {
    const s = v === true ? "" : name === "class" ? String(v).trim() : String(v);
    if (e.getAttribute(name) !== s) e.setAttribute(name, s);
  }
}

/**
 * `{...obj}` on an element: attributes, and handlers (`onclick: () => …`). What is written later on
 * the element wins, as in an object: `known` are the events it had before this spread, so one that a
 * later `onclick={…}` has is left alone, and the handler of an earlier one runs while `obj` has none.
 */
export function spread(el: Node, fn: () => Record<string, unknown>): void {
  let prev: string[] = [];
  const known = Object.getOwnPropertySymbols(el);
  const events = new Set<string>();
  effect(() => {
    const obj = fn() ?? {};
    for (const k of prev) if (!(k in obj)) (el as Element).removeAttribute(k);
    prev = Object.keys(obj);
    for (const k of prev) {
      const v = obj[k];
      if (typeof v === "function" && k.startsWith("on") && !events.has(k)) {
        events.add(k);
        const type = k.slice(2);
        const before = (el as any)[handlers[type]] as (() => unknown) | undefined;
        // Read as the event comes: the handler may have changed, or gone.
        if (!before || known.includes(handlers[type])) {
          event(el, type, () => {
            const now = fn() ?? {};
            return k in now ? now[k] : before?.();
          });
        }
      }
      if (v == null || v === false || typeof v === "function") (el as Element).removeAttribute(k);
      else (el as Element).setAttribute(k, v === true ? "" : String(v));
    }
  });
}

const delegated = new WeakMap<Document, Set<string>>();
/**
 * Event type → the property that holds an element's handler. Symbols of this runtime: a page may
 * have two (apps built apart from each other), and each calls only its own handlers.
 */
const handlers: Record<string, symbol> = {};

/**
 * Events that bubble and are common enough to share one listener. Any other is attached to its element.
 * The compiler has the same list (`DELEGATED` in wingfold_js) and calls `event_doc` or `event_on` itself.
 */
const DELEGATED = /* @__PURE__ */ new Set([
  "beforeinput", "change", "click", "contextmenu", "dblclick", "focusin", "focusout", "input",
  "keydown", "keyup", "mousedown", "mousemove", "mouseout", "mouseover", "mouseup",
  "pointerdown", "pointermove", "pointerout", "pointerover", "pointerup", "reset", "submit",
]);

/** Calls a handler. The listener may be the document's: while the handler runs, `currentTarget` is its element. */
function call(el: Node, ev: Event, h: unknown): void {
  if (typeof h !== "function") return;
  Object.defineProperty(ev, "currentTarget", { configurable: true, value: el });
  try {
    h.call(el, ev);
  } finally {
    delete (ev as any).currentTarget;
  }
}

/** An event whose type is known only here (WebAssembly's blocks, components compiled before 0.3). */
export function event(el: Node, type: string, getHandler: () => unknown): void {
  (DELEGATED.has(type) ? event_doc : event_on)(el, type, getHandler);
}

/** `onfocus={…}`: one listener on the element. */
export function event_on(el: Node, type: string, getHandler: () => unknown): void {
  const key = (handlers[type] ??= Symbol(type));
  const known = key in el;
  (el as any)[key] = getHandler;
  if (known) return;
  const run = (ev: Event) => {
    // An `$effect` may cause the event (`input.focus()`): it does not depend on what the
    // handler reads, and what the handler changed is shown after it.
    untrack(() => call(el, ev, (el as any)[key]()));
    if (!current) flush();
  };
  el.addEventListener(type, (ev) => {
    if (!writing) return run(ev);
    // Caused by the runtime's own write (a custom element's event as it is placed, Chrome's
    // `blur` as a focused field is removed): a handler in the middle of an update could change
    // what is being written, so it runs right after it, unless the element is gone.
    queueMicrotask(() => {
      if (el.isConnected) run(ev);
    });
  });
}

/** `onclick={…}`: one listener per event type, on the document. */
export function event_doc(el: Node, type: string, getHandler: () => unknown): void {
  const key = (handlers[type] ??= Symbol(type));
  (el as any)[key] = getHandler;
  const doc = document;
  let types = delegated.get(doc);
  if (!types) delegated.set(doc, (types = new Set()));
  if (types.has(type)) return;
  types.add(type);
  doc.addEventListener(type, (ev) => {
    let n = ev.target as Node | null;
    while (n) {
      const g = (n as any)[key];
      if (g) {
        call(n, ev, g());
        if (ev.cancelBubble) break;
      }
      n = n.parentNode;
    }
    flush();
  });
}

/** Fields the user changed before the page had started (router.ts): hydration leaves what they hold. */
export const typed = new Set<Node>();

/** `bind:value={s}` / `bind:checked={s}` */
export function bind(el: Node, prop: string, s: Signal<any>): void {
  if (prop === "this") {
    // The element itself: set now (the $effects that read it run after the
    // element is in the page), and back to null when its block goes away.
    set(s, el);
    owner?.cleanups.push(() => {
      if (untrack(() => get(s)) === el) set(s, null);
    });
    return;
  }
  const e = el as HTMLInputElement;
  const isCheck = prop === "checked";
  const isNumber = e.type === "number" || e.type === "range";
  effect(() => {
    const v = get(s);
    if ((e as any)[prop] !== v && !typed.has(e)) (e as any)[prop] = isCheck ? !!v : str(v);
  });
  e.addEventListener(isCheck ? "change" : "input", () => {
    const raw = (e as any)[prop];
    set(s, isNumber && !isCheck ? (raw === "" ? null : Number(raw)) : raw);
    flush();
  });
}

/**
 * `value={fn()}` / `bind:value={to}` of a `<select>`: the option (`multiple`: an array, the options)
 * chosen, now and whenever the options change. What the user chose is kept the same way.
 * `undefined`: left as it is.
 */
export function select(el: Node, fn: () => unknown, to?: Signal<any>): void {
  const e = el as HTMLSelectElement;
  let want: unknown;
  const put = () => {
    if (want === undefined || typed.has(e)) return;
    if (e.multiple) {
      const values = (Array.isArray(want) ? want : [want]).map(str);
      for (const o of e.options) {
        const on = values.includes(o.value);
        if (o.selected !== on) o.selected = on;
      }
    } else if (e.value !== str(want)) e.value = str(want);
  };
  effect(() => {
    want = fn();
    put();
  });
  e.addEventListener("change", () => {
    want = e.multiple ? Array.from(e.selectedOptions, (o) => o.value) : e.value;
    if (to) {
      set(to, want);
      flush();
    }
  });
  const seen = new (document.defaultView as typeof window & typeof globalThis).MutationObserver(put);
  seen.observe(e, { childList: true, subtree: true, characterData: true, attributeFilter: ["value"] });
  onDestroy(() => seen.disconnect());
}

// ------------------------------------------------------------------ blocks

/** Mounted DOM range for an `{#if}` branch, `{#each}` row, component, … */
export interface Block {
  start: Node;
  end: Node;
  /** null: nothing in it to clean up (`each_engine`'s light rows). */
  owner: Owner | null;
}

export function mountBlock(
  anchor: Node,
  build: () => DocumentFragment | null | undefined,
  parent: Owner,
  track = false,
  light = false,
): Block {
  const o = light ? null : newOwner(parent);
  if (hydrating) {
    // Take over the region at the cursor: its markers are the block's ends.
    const open = cursor;
    if (!isMarker(open, "[")) throw new Mismatch("block");
    cursor = open!.nextSibling;
    withOwner(o, () => (track ? build() : untrack(build)));
    const close = cursor;
    if (!isMarker(close, "]")) throw new Mismatch("block end");
    cursor = close!.nextSibling;
    if (o) hot.block?.(o, open!, close!);
    return { start: open!, end: close!, owner: o };
  }
  return insertBlock(withOwner(o, () => (track ? build() : untrack(build))), anchor, o);
}

/** Puts what a block's code built before `anchor`. */
function insertBlock(frag: DocumentFragment | null | undefined, anchor: Node, o: Owner | null): Block {
  frag ??= document.createDocumentFragment();
  // One element (a list row's <tr>, say): it is both ends. Nothing is ever inserted
  // beside it (inserted content goes before anchors, which sit inside the element).
  const first = frag.firstChild;
  const only = frag.nodeType === 1 ? frag : first && first === frag.lastChild && first.nodeType === 1 ? first : null;
  if (only) {
    anchor.parentNode!.insertBefore(only, anchor);
    if (o) hot.block?.(o, only, only);
    return { start: only, end: only, owner: o };
  }
  const start = document.createTextNode("");
  frag.insertBefore(start, first);
  const end = frag.lastChild!;
  anchor.parentNode!.insertBefore(frag, anchor);
  if (o) hot.block?.(o, start, end);
  return { start, end, owner: o };
}

function rangeNodes(b: Block): Node[] {
  const out: Node[] = [];
  let n: Node | null = b.start;
  while (n) {
    out.push(n);
    if (n === b.end) break;
    n = n.nextSibling;
  }
  return out;
}

export function unmountBlock(b: Block): void {
  if (b.owner) destroyOwner(b.owner);
  write_page(() => {
    if (b.start === b.end) return (b.start as ChildNode).remove();
    for (const n of rangeNodes(b)) n.parentNode?.removeChild(n);
  });
}

function moveBlock(b: Block, before: Node): void {
  const parent = before.parentNode!;
  if (b.start === b.end) return void parent.insertBefore(b.start, before);
  for (const n of rangeNodes(b)) parent.insertBefore(n, before);
}

export function currentOwner(): Owner {
  return owner ?? newOwner(null);
}

export type BlockFn = () => DocumentFragment;

export function if_block(anchor: Node, branches: [() => unknown, BlockFn][], alternate: BlockFn | null): void {
  const parent = currentOwner();
  let active = -2;
  let block: Block | null = null;
  onDestroy(() => block && unmountBlock(block));
  effect(() => {
    let idx = -1;
    for (let i = 0; i < branches.length; i++) {
      if (branches[i][0]()) {
        idx = i;
        break;
      }
    }
    if (idx === active) return;
    active = idx;
    if (block) unmountBlock(block);
    const fn = idx >= 0 ? branches[idx][1] : alternate;
    const saved = seekRegion(anchor);
    block = fn ? mountBlock(anchor, fn, parent) : null;
    restore(saved);
  });
}

const isThenable = (v: unknown): v is PromiseLike<unknown> => v != null && typeof (v as { then?: unknown }).then === "function";

/**
 * `{#await}`: the pending block while the value is a promise that hasn't
 * settled, then `then` with its value (or `catch` with the error). A value
 * that is not a promise goes to `then` at once. The value is a signal for
 * the branch, so a new value of the same kind updates it in place; a promise
 * that was replaced before it settled is ignored. As on the server, a promise
 * shows the pending block first even if it has settled already, so the
 * server's HTML is taken over as it is.
 */
export function await_block(
  anchor: Node,
  value: () => unknown,
  pending: BlockFn | null,
  then: ((v: Signal<unknown>) => DocumentFragment) | null,
  catch_: ((e: Signal<unknown>) => DocumentFragment) | null,
): void {
  const kind = state(0); // 0 pending, 1 then, 2 catch
  const v = state<unknown>(undefined);
  const e = state<unknown>(undefined);
  let token = 0;
  effect(() => {
    const p = value();
    const mine = ++token;
    if (!isThenable(p)) {
      set(v, p);
      set(kind, 1);
      return;
    }
    set(kind, 0);
    p.then(
      (x) => {
        if (mine !== token) return;
        set(v, x);
        set(kind, 1);
      },
      (err) => {
        if (mine !== token) return;
        set(e, err);
        set(kind, 2);
      },
    );
  });
  if_block(
    anchor,
    [
      [() => get(kind) === 0, pending ?? (() => document.createDocumentFragment())],
      [() => get(kind) === 1, then ? () => then(v) : () => document.createDocumentFragment()],
      [() => get(kind) === 2, catch_ ? () => catch_(e) : () => document.createDocumentFragment()],
    ],
    null,
  );
}

/** Bits of an each's `flags` (crates/wingfold_js/src/direct.rs). */
export const LIGHT = 1;
export const WRITE_INDEX = 2;
export const INDEX = 4;

/** Puts a row's values into its nodes; the item and the index are plain values. */
export type WriteRow = (parts: Node[], item: any, index: number) => void;

/**
 * Writes the rows of one `{#each}`: no effect per binding, no effect per row.
 * What the rows read besides their item (`sel`, a function's state) is
 * collected in one effect of the list, which writes every row again. Rows with
 * signals of their own (stores in a list) would make that every row for each
 * change, so past a few signals new rows get an effect each.
 */
export class RowWriter {
  e: Effect;
  /** New rows keep themselves up to date. */
  solo = false;
  write: WriteRow;
  /** Writes of single rows (an item edited in a handler: `t.done = true`), due at the next flush. */
  private due = new Set<RowItem<any>>();
  private one: Effect;
  /** The row's key may have changed with its item. */
  rekey: ((r: any) => void) | null = null;
  constructor(write: WriteRow) {
    this.write = write;
    const o = currentOwner();
    this.e = new Effect(() => {}, o);
    this.one = new Effect(() => {
      for (const { r, v } of this.due) {
        this.put(r.parts, v, r.at);
        this.rekey?.(r);
      }
      this.due.clear();
    }, o);
    o.effects.push(this.e, this.one);
  }
  later(i: RowItem<any>): void {
    this.due.add(i);
    enqueue(this.one);
  }
  /** From here on `all` runs when something the rows read changes, after the list's own effect. */
  start(all: () => void): void {
    this.e.fn = all;
    this.e.id = Effect.nextId++;
    this.one.id = Effect.nextId++;
  }
  /** `item` was written with its list. */
  done(item: Signal<any> | null): void {
    this.due.delete(item as RowItem<any>);
  }
  put(parts: Node[], item: unknown, index: number): void {
    const prev = current;
    const prevUntracking = untracking;
    current = this.e;
    untracking = false;
    try {
      this.write(parts, item, index);
    } finally {
      current = prev;
      untracking = prevUntracking;
    }
    if (this.e.deps.size > 16) this.solo = true;
  }
}

/** Puts `next[from…]` before `anchor` in order; `seq`: where each was before (-1: new). */
export function place(seq: Int32Array, next: { block: Block }[], from: number, anchor: Node): void {
  const n = seq.length;
  // Longest increasing subsequence of the old positions (patience sorting, O(n log n)).
  const tails: number[] = [];
  const prev = new Int32Array(n).fill(-1);
  for (let j = 0; j < n; j++) {
    const v = seq[j];
    if (v < 0) continue;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (seq[tails[mid]] < v) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) prev[j] = tails[lo - 1];
    tails[lo] = j;
  }
  const keep = new Uint8Array(n);
  for (let j = tails.length ? tails[tails.length - 1] : -1; j >= 0; j = prev[j]) keep[j] = 1;
  // From the end: each row goes right before the one after it.
  let ref: Node = anchor;
  for (let j = n - 1; j >= 0; j--) {
    const b = next[from + j].block;
    if (!keep[j] && b.end.nextSibling !== ref) moveBlock(b, ref);
    ref = b.start;
  }
}

export interface DrawnRow {
  /** Where it is. */
  at: number;
  item: Signal<any> | null;
  /** null: nothing in the row needs the index as a signal. */
  index: Signal<number> | null;
  /** The nodes the list's `RowWriter` fills in. */
  parts: Node[];
  /** It has an effect for what the list would write (`RowWriter.solo`). */
  solo: boolean;
  block: Block;
}

/** Mounts a row before `before`. `arg`: what its code gets as the item; `item`: the item now. */
export function drawRow(
  r: DrawnRow,
  row: (item: any, index: any, parts: Node[]) => DocumentFragment,
  w: RowWriter | null,
  arg: unknown,
  item: unknown,
  before: Node,
  parent: Owner,
  light: boolean,
): void {
  const build = () => {
    const f = row(arg, r.index, r.parts);
    if (r.solo) effect(() => w!.write(r.parts, get(r.item!), get(r.index!)));
    else w?.put(r.parts, item, r.at);
    return f;
  };
  r.block = mountBlock(before, build, parent, false, light && !r.solo);
}

/**
 * Draws rows and puts them before `before` at once: rows are put together off the
 * page, so the page is changed one time however many there are.
 */
function drawRows(count: number, before: Node, draw: (before: Node) => void): void {
  if (count < 2 || hydrating) return draw(before);
  const page = document.createDocumentFragment();
  const end = page.appendChild(document.createComment(""));
  draw(end);
  end.remove();
  before.parentNode!.insertBefore(page, before);
}

/** Removes `rows[from…to]`. A list that has its element to itself is emptied in one step. */
function removeRows(rows: DrawnRow[], from: number, to: number, anchor: Node): void {
  const parent = anchor.parentNode!;
  if (to - from > 1 && rows[from].block.start === parent.firstChild && rows[to - 1].block.end.nextSibling === anchor && !anchor.nextSibling) {
    // Last to first: each owner is the last of its parent's.
    for (let i = to - 1; i >= from; i--) if (rows[i].block.owner) destroyOwner(rows[i].block.owner!);
    parent.textContent = "";
    parent.appendChild(anchor);
  } else for (let i = from; i < to; i++) unmountBlock(rows[i].block);
}

/**
 * Turns `rows` into the rows of a list of `n` items, matched by key: rows at both ends
 * that stay are left alone, of the others only those out of order are moved.
 */
export function reconcile<R extends DrawnRow & { key: unknown }>(
  rows: R[],
  n: number,
  anchor: Node,
  keyAt: (i: number) => unknown,
  /** A row that stays, now at `i`. */
  keep: (r: R, i: number) => R,
  create: (i: number, before: Node) => R,
): R[] {
  const next: R[] = new Array(n);
  let from = 0;
  let oldEnd = rows.length;
  let end = n;
  for (; from < oldEnd && from < end && rows[from].key === keyAt(from); from++) next[from] = keep(rows[from], from);
  while (oldEnd > from && end > from && rows[oldEnd - 1].key === keyAt(end - 1)) {
    end--;
    next[end] = keep(rows[--oldEnd], end);
  }
  const after = end < n ? next[end].block.start : anchor;
  const all = (at: Node) => {
    for (let i = from; i < end; i++) next[i] = create(i, at);
  };
  if (from === oldEnd) {
    drawRows(end - from, after, all);
    return next;
  }
  const old = new Map<unknown, number>();
  if (from < end) for (let j = from; j < oldEnd; j++) if (!old.has(rows[j].key)) old.set(rows[j].key, j);
  const seq = new Int32Array(end - from);
  const kept = new Uint8Array(oldEnd);
  let stay = 0;
  for (let i = from; i < end; i++) {
    const key = keyAt(i);
    const j = old.get(key);
    if (j === undefined) seq[i - from] = -1;
    else {
      old.delete(key); // a second row with the key is a new one
      kept[j] = 1;
      seq[i - from] = j;
      stay++;
    }
  }
  if (stay === 0) {
    removeRows(rows, from, oldEnd, anchor);
    drawRows(end - from, after, all);
    return next;
  }
  for (let j = from; j < oldEnd; j++) if (!kept[j]) unmountBlock(rows[j].block);
  for (let i = from; i < end; i++) {
    const j = seq[i - from];
    next[i] = j < 0 ? create(i, after) : keep(rows[j], i);
  }
  place(seq, next, from, after);
  return next;
}

/**
 * `selected === row.id` in rows keyed by `row.id`: when `selected` changes, `write` gets
 * the value it had and the one it has, and writes the rows of those two keys.
 */
export function watch_keys(selected: (Signal<any> | Derived<any>)[], write: (a: unknown, b: unknown) => void): void {
  for (const s of selected) {
    let prev = peek(s);
    effect(() => {
      const old = prev;
      prev = get(s);
      if (!Object.is(old, prev)) untrack(() => write(old, prev));
    });
  }
}

export interface Row extends DrawnRow {
  key: unknown;
  item: Signal<any>;
}

export function each<T>(
  anchor: Node,
  list: () => Iterable<T> | ArrayLike<T> | null | undefined,
  key: ((item: Value<T>, index: Value<number>) => unknown) | null,
  row: (item: any, index: any, parts: Node[]) => DocumentFragment,
  fallback: BlockFn | null,
  write: WriteRow | null = null,
  flags = 0,
  selected: (Signal<any> | Derived<any>)[] | null = null,
): void {
  const parent = currentOwner();
  const w = write && new RowWriter(write);
  /** The row's item changed. */
  const tell = (r: Row) => {
    if (w && !r.solo) {
      w.put(r.parts, r.item.v, r.at);
      if (r.item.subs?.size) mark(r.item.subs);
      w.done(r.item);
    } else notify(r.item);
  };
  let order: Row[] = [];
  // One of each for all key calls: a key is computed at once and not kept reactive.
  const kv = new Value<T>(undefined as T);
  const ki = new Value(0);
  const keyOf = (item: T, i: number) => {
    if (!key) return i;
    kv.v = item;
    ki.v = i;
    return key(kv, ki);
  };
  let fb: Block | null = null;
  // The signal holding the list (when the each shows one directly) and how far its change log was read.
  let src: Signal<unknown> | null = null;
  let seen = 0;
  let last: unknown = undefined;

  effect(() => {
    const raw = (list() ?? []) as ArrayLike<T>;
    const items: T[] = Array.isArray(raw) ? raw : Array.from(raw);
    // Which rows to tell that their item changed (besides rows whose item is
    // another object): null = all of them (edits in place we cannot place).
    let touched: Set<number> | null = null;
    let moved = true;
    const me = current as Effect;
    let from: Signal<unknown> | null = null;
    for (const d of me.deps) if (d instanceof Signal && d.v === raw) from = d;
    if (from && from === src && from.log && seen >= from.logStart) {
      touched = new Set();
      moved = false;
      const log = from.log;
      for (let j = seen - from.logStart; j < log.length && touched; j++) {
        const c = log[j];
        if (c === ANY) touched = null;
        else if (c === LIST) moved = true;
        else touched.add(c);
      }
      // Indices recorded around a reorder may no longer point at the same rows.
      if (touched && moved && touched.size) touched = null;
    }
    const same = raw === last;
    if (from) {
      from.log ??= [];
      seen = from.logStart + from.log.length;
    }
    src = from;
    last = raw;
    const saved = seekList(anchor);
    untrack(() => {
      // Only elements changed, same length, same keys: tell those rows, nothing else to do.
      if (touched && !moved && same && items.length === order.length && [...touched].every((i) => i < items.length && order[i].key === keyOf(items[i], i))) {
        for (const i of touched) {
          order[i].item.v = items[i];
          tell(order[i]);
        }
        return;
      }
      const keys = key ? items.map(keyOf) : null;
      const light = !!(flags & LIGHT);
      if (items.length > 0 && fb) {
        unmountBlock(fb);
        fb = null;
      }
      order = reconcile(
        order,
        items.length,
        anchor,
        (i) => (keys ? keys[i] : i),
        (r, i) => {
          const item = items[i];
          // A row is told its item changed when it is another object, when it
          // was edited in place (`touched`), or when edits are unknown (null).
          const moved = r.at !== i;
          r.at = i;
          if (touched === null || r.item.v !== item || touched.has(i)) {
            r.item.v = item;
            tell(r);
          } else if (moved && w && !r.solo && flags & WRITE_INDEX) w.put(r.parts, item, i);
          if (r.index) set(r.index, i);
          return r;
        },
        (i, before) => {
          const item = items[i];
          const solo = !!w && w.solo;
          const r: Row = { key: keys ? keys[i] : i, at: i, item: null!, index: solo || !light || flags & INDEX ? state(i) : null, parts: [], solo, block: null! };
          r.item = w && !solo ? new RowItem(item, w, r) : new Signal(item);
          drawRow(r, row, w, r.item, item, before, parent, light);
          return r;
        },
      );
      if (order.length === 0 && fallback && !fb) fb = mountBlock(anchor, fallback, parent);
    });
    restore(saved);
  });
  w?.start(() => {
    for (const r of order) if (!r.solo) w.put(r.parts, r.item.v, r.at);
  });
  if (!selected || !w) return;
  w.rekey = (r) => (r.key = keyOf(r.item.v, r.at));
  watch_keys(selected, (a, b) => {
    for (const r of order) if (r.key === a || r.key === b) w.write(r.parts, r.item.v, r.at);
  });
}

export type Props = Record<string, () => unknown>;
export type Component = (props: Props) => DocumentFragment;
/** A component as an app's TypeScript sees it: what a `.wf` import has, with or without the types of its props. */
export type ComponentLike = (props: any) => any;

export function component(anchor: Node, comp: Component, props: Props): void {
  const parent = currentOwner();
  const saved = seekRegion(anchor);
  let block = mountBlock(anchor, () => comp(props), parent);
  restore(saved);
  onDestroy(() => unmountBlock(block));
  hotSwap(
    () => {
      unmountBlock(block);
      block = mountBlock(anchor, () => comp(props), parent);
    },
    parent,
  );
}

/** `<Comp {...obj} />`: one getter per key present when the component is created. */
export function spread_props(fn: () => Record<string, unknown>): Props {
  const out: Props = {};
  for (const k of Object.keys(untrack(fn) ?? {})) out[k] = () => fn()?.[k];
  return out;
}

/** A prop received through `$props()`. */
export function prop<T>(props: Props, name: string, fallback?: T): Derived<T> {
  return derived(() => {
    const g = props[name];
    const v = g === undefined ? undefined : (g() as T);
    return v === undefined ? (fallback as T) : v;
  });
}

/** `{@render snippet(args)}`: re-mounts when the snippet or its arguments change. */
export function render(anchor: Node, fn: () => DocumentFragment | null | undefined): void {
  const parent = currentOwner();
  let block: Block | null = null;
  onDestroy(() => block && unmountBlock(block));
  effect(() => {
    if (block) unmountBlock(block);
    const saved = seekRegion(anchor);
    block = mountBlock(anchor, fn, parent, true);
    restore(saved);
  });
}

const injected = new Set<string>();

/** Adds a component's scoped CSS once per document. */
export function css(id: string, text: string): void {
  if (typeof document === "undefined" || injected.has(id)) return;
  injected.add(id);
  const style = document.createElement("style");
  style.setAttribute("data-wf", id);
  style.textContent = text;
  document.head.appendChild(style);
}

/** Mounts a component into `target`. */
type Mounted = { destroy(): void };

function getters(props: Record<string, unknown>): Props {
  const g: Props = {};
  for (const k of Object.keys(props)) g[k] = () => props[k];
  return g;
}

/**
 * Takes over server-rendered HTML in `target` (wrapped in `<!--[-->…<!--]-->`
 * by wingfold kit): no nodes are created for what is already there, effects and
 * events are attached to the existing ones. If the HTML doesn't match the
 * component, it is replaced by a fresh render.
 */
export function hydrate(comp: ComponentLike, target: Element, props: Record<string, unknown> = {}): Mounted {
  return hydrate_props(comp, target, getters(props));
}

/** `hydrate` with props given as getters (they may read signals: props then update). */
export function hydrate_props(comp: Component, target: Element, props: Props): Mounted {
  const root = newOwner(null);
  let first: Node | null = target.firstChild;
  while (first && !isMarker(first, "[")) first = first.nextSibling;
  try {
    if (!first) throw new Mismatch("no server-rendered region");
    hydrating = true;
    cursor = first;
    let block = withOwner(root, () => mountBlock(first!, () => comp(props), root));
    const end = document.createComment("");
    block.end.parentNode!.insertBefore(end, block.end.nextSibling);
    hotSwap(
      () => {
        unmountBlock(block);
        block = withOwner(root, () => mountBlock(end, () => comp(props), root));
      },
      root,
    );
    return {
      destroy() {
        unmountBlock(block);
        destroyOwner(root);
        end.remove();
      },
    };
  } catch (e) {
    if (!(e instanceof Mismatch)) throw e;
    console.warn(`wingfold: the server's HTML does not match, so the page is rendered again (${e.message})`);
    destroyOwner(root);
    target.textContent = "";
    hydrating = false;
    return mount_props(comp, target, props);
  } finally {
    hydrating = false;
    cursor = null;
  }
}

/**
 * `<script ssr="client">`: the server left this component's region empty. While the page
 * hydrates, the component is drawn into that region from scratch (the rest goes on hydrating).
 */
export function client_only(comp: Component): Component {
  return ((props: Props) => {
    if (!hydrating) return comp(props);
    const at = cursor;
    if (!isMarker(at, "]")) throw new Mismatch("client-only region");
    hydrating = false;
    try {
      const frag = comp(props) as unknown as Node | null | undefined;
      if (frag) at!.parentNode!.insertBefore(frag, at);
    } finally {
      hydrating = true;
      cursor = at;
    }
    return null;
  }) as unknown as Component;
}

export function mount(comp: ComponentLike, target: Element, props: Record<string, unknown> = {}): Mounted {
  return mount_props(comp, target, getters(props));
}

/** `mount` with props given as getters. */
export function mount_props(comp: Component, target: Element, props: Props): Mounted {
  const root = newOwner(null);
  const end = document.createComment("");
  target.appendChild(end);
  let block = withOwner(root, () => mountBlock(end, () => comp(props), root));
  hotSwap(
    () => {
      unmountBlock(block);
      block = withOwner(root, () => mountBlock(end, () => comp(props), root));
    },
    root,
  );
  return {
    destroy() {
      unmountBlock(block);
      destroyOwner(root);
      end.remove();
    },
  };
}

