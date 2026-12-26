// Components whose values live in a compiled engine: static JS (`js_engine`) or a
// WebAssembly module (`wasm_load`). Loaded with the first such component; what only
// tracks values at run time (index.ts) does without it.

import {
  at, currentOwner, cursor, drawRow, effect, event, flush, get, hot, hydrating, INDEX, isMarker, LIGHT,
  Mismatch, mountBlock, move_cursor, nodes, notify, onDestroy, reconcile, regionBefore, restore,
  RowWriter, seekList, seekRegion, set, Signal, slotText, state, template, track, unmountBlock, untrack,
  use_engine, watch_keys, write_page, WRITE_INDEX, type Block, type BlockFn, type DrawnRow, type WriteRow,
} from "./index.ts";
import { FORMAT_VERSION, HEADER_WORDS, MAGIC, NUM_LANE, Op } from "./ops.ts";
import type { Block as TemplateBlock, Blocks, Host as BlockHost } from "./blocks.ts";

function writeSlot(s: WasmSlot<any>, v: any): any {
  // A WASM-owned value: write through, let WASM propagate, apply the result.
  const i = s.inst;
  if (i.pending?.size) {
    i.pending.delete(s);
    flushSlots(i);
  }
  const t = i.m.types[s.k];
  if (t === 4) {
    const h = encodeArray(i.m, s.k, v as unknown as Record<string, unknown>[]);
    syncRanks(i.m);
    i.m.x.j(i.p, s.k, h);
  } else {
    const raw = t === 3 ? intern(i.m, String(v)) : Number(v);
    syncRanks(i.m);
    i.m.x.f(i.p, s.k, raw);
  }
  applyCommands(i);
  hot.engineRan?.(i);
  return v;
}

function editSlot<T, R>(s: WasmSlot<T>, fn: (v: T) => R): R {
  // JS-side edit of a WASM array: edit the decoded value, write it back once
  // at the end of the handler (every edit of the same tick shares the copy).
  const i = s.inst;
  if (!i.pending?.has(s)) {
    untrack(() => get(s));
    (i.pending ??= new Set()).add(s);
    if (!i.flushQueued) {
      i.flushQueued = true;
      queueMicrotask(() => flushSlots(i));
    }
  }
  return fn(s.v);
}

/** An engine array as `$derived.heavy` sends it to its worker (`heavy.ts`); null for anything else. */
function records(s: unknown): unknown {
  if (!(s instanceof WasmSlot) || s.inst.m.types[s.k] !== 4) return null;
  const i = s.inst;
  if (i.pending?.size) flushSlots(i);
  track(s);
  const schema = i.m.arrays[s.k];
  const d = slotView(i, s.k).slice();
  const t = schema.map(([, ty]) => ty);
  // The strings the records use, as two parallel lists (cheaper to copy than an object keyed by id).
  const n = schema.length + 1;
  const seen = new Set<number>();
  for (let f = 0; f < t.length; f++) if (t[f] === 3) for (let r = f; r < d.length; r += n) seen.add(d[r]);
  const ids = Int32Array.from(seen);
  const names = Array.from(ids, (id) => i.m.strs[id] ?? "");
  return { $wfa: 1, d, f: schema.map(([name]) => name), t, ids, names };
}

/**
 * A compiled module's exports, or the JS engine with the same calls. A module
 * exports them under one-letter names (`EXPORTS` in
 * `crates/wingfold_wasm/src/lib.rs` has the list; the letter after each name
 * below is its export), and handler `h<i>` under the decimal `i`. The JS engine
 * and the Worker engine use the same names.
 */
export interface WasmExports {
  /** memory */
  a: WebAssembly.Memory | { buffer: ArrayBuffer };
  /** alloc(): a new frame */
  b(): number;
  /** free(p) */
  c(p: number): void;
  /** init(p) */
  d(p: number): void;
  /** render(p) */
  e(p: number): void;
  /** set(p, k, v): writes slot `k` */
  f(p: number, k: number, v: number): void;
  /** get(p, k): reads slot `k` */
  g(p: number, k: number): number;
  /** cmd_len(): command words written since `clear` */
  h(): number;
  /** clear(): empties the command and number lanes */
  i(): void;
  /** set_arr(p, k, h): array slot `k` takes array `h` (modules with array slots) */
  j(p: number, k: number, h: number): void;
  /** arr_new(nf, n): an array of `n` records of `nf` f64 (modules with array slots) */
  k(nf: number, n: number): number;
  /** arr_len(h) (modules with array slots) */
  l(h: number): number;
  /** arr_data(h): WASM: address of the records in linear memory (modules with array slots) */
  m?(h: number): number;
  /** rank_kinds(): orders the program compares strings by (bit 0 `<`, bit 1 `localeCompare`) */
  n?(): number;
  /** rank_table(n): room for `n` ids × 2 ranks: an address (WASM) or the table itself (JS engine) */
  o?(n: number): number | Int32Array;
  /** JS engine (and the Worker engine's copies): the records directly. */
  arr_view?(h: number, stride: number): Float64Array;
  /** Worker engine: the instance an id belongs to (its replies update it). */
  bind?(p: number, inst: WasmInstance): void;
  [handler: string]: unknown;
}

/** Element layout of an array slot: field names and type codes, in record order. */
export type Schema = [string, number][];

/** One compiled module per component type; its memory holds every instance's frame. */
export interface WasmModule {
  x: WasmExports;
  /** Per slot: 0 f64, 1 i32, 2 boolean, 3 string (string-table id). */
  types: number[];
  /** String table. Ids below `literals` are the compiler's constants. */
  strs: (string | undefined)[];
  ids: Map<string, number>;
  literals: number;
  freeIds: number[];
  /** Strings added since the last sweep. */
  added: number;
  /** Set while JS writes a new array, whose strings are not in any slot yet. */
  noSweep: boolean;
  insts: Set<WasmInstance>;
  /** Array slot → element layout. */
  arrays: Record<number, Schema>;
  /** String orders, when the program compares strings by order. */
  rk: Ranks | null;
  /** Blocks the module builds itself: its templates, and the applier its batches go through (`blocks.ts`). */
  blocks?: TemplateBlock[];
  ap?: Blocks;
}

/**
 * String ids sorted in each order the program uses. The engine reads one
 * rank per id and order; equal ranks compare equal. Kept sorted as strings
 * are added and written to the engine before it next runs.
 */
interface Ranks {
  kinds: number;
  /** Per order: ids sorted, and whether each equals the one before it. */
  order: number[][];
  eq: boolean[][];
  /** Ids added since the last sync. */
  pending: number[];
  /** Re-sort everything (first sync, or ids were freed). */
  full: boolean;
  dirty: boolean;
}

const collator = new Intl.Collator();
const ORDERS: ((a: string, b: string) => number)[] = [(a, b) => (a < b ? -1 : a > b ? 1 : 0), collator.compare];

/** Brings the engine's rank table up to date with the string table. */
function syncRanks(m: WasmModule): void {
  const r = m.rk;
  if (!r || !r.dirty) return;
  r.dirty = false;
  const strs = m.strs;
  const n = strs.length;
  const t = m.x.o!(n);
  const table = typeof t === "number" ? new Int32Array(m.x.a.buffer, t, n * 2) : t;
  for (let kind = 0; kind < 2; kind++) {
    if (!(r.kinds & (1 << kind))) continue;
    const cmp = ORDERS[kind];
    let order = r.order[kind];
    let eq = r.eq[kind];
    if (r.full || r.pending.length > 32) {
      order = [];
      for (let id = 0; id < n; id++) if (strs[id] !== undefined) order.push(id);
      order.sort((a, b) => cmp(strs[a]!, strs[b]!));
      eq = order.map((id, i) => i > 0 && cmp(strs[order[i - 1]]!, strs[id]!) === 0);
    } else {
      for (const id of r.pending) {
        const s = strs[id]!;
        let lo = 0;
        let hi = order.length;
        while (lo < hi) {
          const mid = (lo + hi) >> 1;
          if (cmp(strs[order[mid]]!, s) <= 0) lo = mid + 1;
          else hi = mid;
        }
        order.splice(lo, 0, id);
        eq.splice(lo, 0, lo > 0 && cmp(strs[order[lo - 1]]!, s) === 0);
        if (lo + 1 < order.length) eq[lo + 1] = cmp(s, strs[order[lo + 1]]!) === 0;
      }
    }
    r.order[kind] = order;
    r.eq[kind] = eq;
    let rank = 0;
    for (let i = 0; i < order.length; i++) {
      if (!eq[i]) rank++;
      table[order[i] * 2 + kind] = rank;
    }
  }
  r.pending.length = 0;
  r.full = false;
}

/** Every loaded module, for diagnostics and tests. */
export const wasm_modules = new Set<WasmModule>();

export function makeModule(x: WasmExports, types: number[], strings: string[], arrays: Record<number, Schema>): WasmModule {
  // Checked once here rather than on every transaction.
  const head = new Uint32Array(x.a.buffer, 0, 2);
  if (head[0] !== MAGIC || head[1] !== FORMAT_VERSION) {
    const made = head[0] !== MAGIC ? "an older Wingfold" : `command format version ${head[1]}`;
    throw new Error(`this module was built with ${made}; rebuild it with the same Wingfold version as the runtime`);
  }
  const ids = new Map<string, number>();
  strings.forEach((s, i) => ids.set(s, i));
  const kinds = x.n ? x.n() : 0;
  const rk: Ranks | null = kinds ? { kinds, order: [[], []], eq: [[], []], pending: [], full: true, dirty: true } : null;
  const m: WasmModule = { x, types, strs: [...strings], ids, literals: strings.length, freeIds: [], added: 0, noSweep: false, insts: new Set(), arrays, rk };
  wasm_modules.add(m);
  return m;
}

const SWEEP_EVERY = 256;

/**
 * Gives a string its id. Equal strings always share an id, so WASM compares
 * strings by id. Strings written from JS (input fields, fetched data) are
 * added to the table; ones no live instance holds are swept periodically.
 */
function intern(m: WasmModule, s: string): number {
  const known = m.ids.get(s);
  if (known !== undefined) return known;
  if (++m.added > SWEEP_EVERY && !m.noSweep) sweep(m);
  const id = m.freeIds.length ? m.freeIds.pop()! : m.strs.length;
  m.strs[id] = s;
  m.ids.set(s, id);
  if (m.rk) {
    m.rk.pending.push(id);
    m.rk.dirty = true;
  }
  return id;
}

/** Frees string ids that no live instance's string slot refers to. */
function sweep(m: WasmModule): void {
  m.added = 0;
  const live = new Set<number>();
  for (const i of m.insts) {
    m.types.forEach((t, k) => {
      if (t === 3) live.add(m.x.g(i.p, k));
      if (t === 4) {
        // Strings inside array records are live too.
        const schema = m.arrays[k];
        const strFields = schema.flatMap(([, ft], f) => (ft === 3 ? [f] : []));
        if (!strFields.length) return;
        const stride = schema.length + 1;
        const view = arrayView(m, m.x.g(i.p, k), stride);
        for (let o = 0; o < view.length; o += stride) for (const f of strFields) live.add(view[o + f]);
      }
    });
  }
  for (let id = m.literals; id < m.strs.length; id++) {
    const s = m.strs[id];
    if (s !== undefined && !live.has(id)) {
      m.ids.delete(s);
      m.strs[id] = undefined;
      m.freeIds.push(id);
      if (m.rk) m.rk.full = m.rk.dirty = true;
    }
  }
}

/** Number of strings currently in a module's table (for tests). */
export function wasm_string_count(m: WasmModule): number {
  return m.ids.size;
}

export interface WasmInstance {
  m: WasmModule;
  /** Frame address in linear memory. */
  p: number;
  slots: WasmSlot<any>[];
  /** Node table of the commands (0, the mount root, is unused). */
  nodes: Node[];
  /** Array slot → current records view (dropped when the slot changes). */
  views: (Float64Array | undefined)[];
  /** Array slot → change logs of the `{#each}` blocks showing it. */
  rowLogs: Set<RowLog>[];
  /** Slots edited from JS (`rows[i].label = …`) and not yet written back to the engine. */
  pending?: Set<WasmSlot<any>>;
  flushQueued?: boolean;
  /** Hydrating: lists the module builds (anchor → the next server row to take over). */
  rows?: Map<Node, Node | null>;
}

/**
 * Writes the JS-side edits of engine slots back, once per slot however many
 * edits a handler made (`for (…) rows[i].label += "!"` decodes and encodes the
 * array once, not once per row).
 */
function flushSlots(i: WasmInstance): void {
  i.flushQueued = false;
  if (!i.pending?.size) return;
  const slots = [...i.pending];
  i.pending.clear();
  for (const s of slots) set(s, s.v);
}

/** What changed in an array slot since a `{#each}` last looked. */
interface RowLog {
  rows: Set<number>;
  reshaped: boolean;
}

/** Records of array slot `k`, cached until the slot changes or memory grows. */
function slotView(i: WasmInstance, k: number): Float64Array {
  const v = i.views[k];
  if (v && v.buffer.byteLength !== 0 && (i.m.x.arr_view || v.buffer === i.m.x.a.buffer)) return v;
  const fresh = arrayView(i.m, i.m.x.g(i.p, k), i.m.arrays[k].length + 1);
  i.views[k] = fresh;
  return fresh;
}

/** JS-side view of a WASM slot, so JS code and effects can depend on it. */
export class WasmSlot<T> extends Signal<T> {
  inst: WasmInstance;
  k: number;
  /** The engine value changed since `v` was last decoded. */
  stale = true;
  constructor(inst: WasmInstance, k: number) {
    super(undefined as T);
    this.inst = inst;
    this.k = k;
  }
}

/**
 * Loads a component's compiled module. `src` is one of:
 * - a `URL` of the `.wasm` file (`--wasm-load fetch`, the default): compiled
 *   while it downloads where the server sends `application/wasm`;
 * - a `WebAssembly.Module` (`--wasm-load import`): already compiled by the
 *   platform or bundler. Cloudflare Workers only accept this form;
 * - the bytes as base64 (`--wasm-load embed`).
 */
export async function wasm_load(
  src: string | URL | WebAssembly.Module,
  types: number[],
  strings: string[] = [""],
  arrays: Record<number, Schema> = {},
  blocks?: [number[], string, number[][]][],
): Promise<WasmModule> {
  // Block building and ByteMod's applier, only for modules that build blocks (loaded with the module).
  const core = blocks ? import("./blocks.ts") : null;
  // A module that builds lists applies its commands mid-call when its lanes fill up.
  let mod: WasmModule | undefined;
  const imports = {
    w: {
      f: (p: number) => {
        for (const i of mod!.insts) if (i.p === p) applyCommands(i);
      },
    },
  };
  let instance: WebAssembly.Instance;
  if (src instanceof WebAssembly.Module) {
    instance = await WebAssembly.instantiate(src, imports);
  } else if (typeof src === "string") {
    const bytes = Uint8Array.from(atob(src), (c) => c.charCodeAt(0));
    instance = (await WebAssembly.instantiate(bytes, imports)).instance;
  } else {
    instance = await instantiateUrl(src, imports);
  }
  const m = (mod = makeModule(instance.exports as unknown as WasmExports, types, strings, arrays));
  if (blocks && core) {
    m.ap = (await core).blocks(blockHost, m.strs, blocks);
    m.blocks = m.ap.list;
  }
  return m;
}

async function instantiateUrl(url: URL, imports: WebAssembly.Imports = {}): Promise<WebAssembly.Instance> {
  if (url.protocol === "file:") {
    // Node, Deno and Bun running the built files directly: fetch() has no file: URLs everywhere.
    // The specifier is built at run time so bundlers for browsers and Workers don't try to include it.
    const spec = ["node:fs", "promises"].join("/");
    const fs = await import(/* @vite-ignore */ spec);
    return (await WebAssembly.instantiate(await fs.readFile(url), imports)).instance;
  }
  const res = await fetch(url);
  if (!res.ok) throw new Error(`cannot load ${url} (${res.status})`);
  if (typeof WebAssembly.instantiateStreaming === "function" && res.headers.get("content-type")?.startsWith("application/wasm")) {
    return (await WebAssembly.instantiateStreaming(res, imports)).instance;
  }
  return (await WebAssembly.instantiate(await res.arrayBuffer(), imports)).instance;
}

/**
 * The same compiled program as a JS object with the WASM module's exports
 * (`wingfold build --static-js`). Lets the WASM engine be compared like for like.
 */
export function js_engine(x: unknown, types: number[], strings: string[] = [""], arrays: Record<number, Schema> = {}): WasmModule {
  return makeModule(x as WasmExports, types, strings, arrays);
}

/** The records of array `h`, as a Float64Array view (no copy). `stride` = fields + 1 (revision). */
function arrayView(m: WasmModule, h: number, stride: number): Float64Array {
  if (m.x.arr_view) return m.x.arr_view(h, stride);
  return new Float64Array(m.x.a.buffer, m.x.m!(h), m.x.l(h) * stride);
}

function fieldValue(m: WasmModule, type: number, raw: number): unknown {
  return type === 2 ? raw !== 0 : type === 3 ? m.strs[raw] : raw;
}

let jsRevision = 0;

/** Engine array → plain JS objects (for JS code that reads the whole array). */
function decodeArray(m: WasmModule, k: number, h: number): Record<string, unknown>[] {
  const schema = m.arrays[k];
  const nf = schema.length;
  const view = arrayView(m, h, nf + 1);
  const out: Record<string, unknown>[] = [];
  for (let o = 0; o < view.length; o += nf + 1) {
    const obj: Record<string, unknown> = {};
    for (let f = 0; f < nf; f++) obj[schema[f][0]] = fieldValue(m, schema[f][1], view[o + f]);
    out.push(obj);
  }
  return out;
}

/** JS array of objects → a new engine array, laid out by the slot's interface. */
function encodeArray(m: WasmModule, k: number, items: Record<string, unknown>[]): number {
  const schema = m.arrays[k];
  const stride = schema.length + 1;
  const list = Array.from(items ?? []);
  const values = new Float64Array(list.length * stride);
  m.noSweep = true;
  try {
    list.forEach((item, i) => {
      schema.forEach(([name, type], f) => {
        const v = item?.[name];
        values[i * stride + f] = type === 3 ? intern(m, v == null ? "" : String(v)) : type === 2 ? (v ? 1 : 0) : Number(v ?? 0);
      });
      // Revisions from JS are negative, so they never collide with the engine's.
      values[i * stride + stride - 1] = --jsRevision;
    });
  } finally {
    m.noSweep = false;
  }
  const h = m.x.k(stride, list.length);
  arrayView(m, h, stride).set(values); // view after allocation: memory may have grown
  return h;
}

function slotValue(m: WasmModule, k: number, raw: number): unknown {
  const t = m.types[k];
  return t === 4 ? decodeArray(m, k, raw) : fieldValue(m, t, raw);
}

/** Allocates and initialises this component instance's frame. */
export function wasm_instance(m: WasmModule): WasmInstance {
  const p = m.x.b();
  syncRanks(m);
  m.x.d(p);
  const inst: WasmInstance = { m, p, slots: [], nodes: [], views: [], rowLogs: [] };
  m.insts.add(inst);
  m.x.bind?.(p, inst);
  hot.engine?.(inst);
  onDestroy(() => {
    m.insts.delete(inst);
    m.x.c(p);
  });
  return inst;
}

export function wasm_slot(i: WasmInstance, k: number): WasmSlot<any> {
  const s = new WasmSlot<any>(i, k);
  i.slots[k] = s;
  return s;
}

/** Text rendered by WASM: a text node in front of the `<!>` anchor. */
export function wasm_text(i: WasmInstance, k: number, anchor: Node): void {
  i.nodes[k] = slotText(anchor);
}

/** A node the module refers to (`list`: the anchor of a list it builds). */
export function wasm_node(i: WasmInstance, k: number, el: Node, list?: 1): void {
  i.nodes[k] = el;
  if (list && hydrating) {
    // The list's region markers go; its rows are taken over in order.
    const open = regionBefore(el);
    const close = el.previousSibling!;
    (i.rows ??= new Map()).set(el, open.nextSibling === close ? el : open.nextSibling);
    open.parentNode!.removeChild(open);
    close.parentNode!.removeChild(close);
  }
}

export function wasm_render(i: WasmInstance): void {
  syncRanks(i.m);
  i.m.x.e(i.p);
  applyCommands(i);
}

/** Runs a compiled handler: one call into WASM, one pass over the commands. */
export function wasm_call(i: WasmInstance, h: number, ...args: number[]): void {
  flushSlots(i);
  syncRanks(i.m);
  (i.m.x[h] as (p: number, ...a: number[]) => void)(i.p, ...args);
  applyCommands(i);
  hot.engineRan?.(i);
}

/** The debug panel: the current value of engine slot `k` (a `$state` or `$derived` kept by the engine). */
export function engine_read(i: WasmInstance, k: number): unknown {
  flushSlots(i);
  return slotValue(i.m, k, i.m.x.g(i.p, k));
}

/** The debug panel: writes engine slot `k` as JS code would (the page updates). */
export function engine_write(i: WasmInstance, k: number, v: unknown): void {
  set(i.slots[k] ?? new WasmSlot<unknown>(i, k), v);
  flush();
}

/** A string argument for a compiled handler. */
export function wasm_str(i: WasmInstance, s: unknown): number {
  return intern(i.m, String(s));
}

/** Number-lane entries (32 KiB of f64). */
const NUM_LANE_LEN = 4096;

function applyCommands(i: WasmInstance): void {
  const x = i.m.x;
  const n = x.h();
  if (n === 0) return;
  const buf = x.a.buffer;
  try {
    const c = new Uint32Array(buf, 0, HEADER_WORDS + n);
    const nums = new Float64Array(buf, NUM_LANE, NUM_LANE_LEN);
    hot.engineWrites?.(i, c);
    write_page(() => (i.m.ap ? i.m.ap.apply(i, c, nums) : runCommands(i, c, nums)));
  } finally {
    x.i();
  }
}

/** What `blocks.ts` borrows from the runtime (it imports nothing from it). */
const blockHost: BlockHost = {
  template,
  nodes,
  at,
  event,
  call: wasm_call,
  hydrating: () => hydrating,
  cursor: (n) => (n === undefined ? cursor : move_cursor(n)),
  seekRegion,
  restore,
  isMarker,
  slotText,
  mismatch: (what) => new Mismatch(what),
  notify: notifySlot,
  rowChanged,
  arrayReshaped,
};

function notifySlot(i: WasmInstance, k: number): void {
  i.views[k] = undefined;
  const s = i.slots[k];
  if (s) {
    s.stale = true;
    notify(s);
  }
}

function rowChanged(i: WasmInstance, k: number, row: number): void {
  const logs = i.rowLogs[k];
  if (logs) for (const log of logs) if (!log.reshaped) log.rows.add(row);
}

function arrayReshaped(i: WasmInstance, k: number): void {
  const logs = i.rowLogs[k];
  if (logs)
    for (const log of logs) {
      log.reshaped = true;
      log.rows.clear();
    }
}

/** Applies one batch: `c` holds the header and the commands, `nums` the number lane. */
export function runCommands(i: WasmInstance, c: Uint32Array, nums: Float64Array): void {
  const end = c.length;
  const strs = i.m.strs;
  const nodes = i.nodes;
  let at = HEADER_WORDS;
  while (at < end) {
    switch (c[at]) {
      case Op.SetText:
      case Op.SetTextNum:
      case Op.SetTextBool: {
        const op = c[at];
        const v = c[at + 2];
        const s = op === Op.SetText ? strs[v]! : op === Op.SetTextNum ? String(nums[v]) : String(v !== 0);
        const node = nodes[c[at + 1]];
        if (node.textContent !== s) node.textContent = s;
        at += 3;
        break;
      }
      case Op.SetAttr: {
        const el = nodes[c[at + 1]] as Element;
        const name = strs[c[at + 2]]!;
        const v = strs[c[at + 3]]!;
        if (el.getAttribute(name) !== v) el.setAttribute(name, v);
        at += 4;
        break;
      }
      case Op.SetAttrNum:
        (nodes[c[at + 1]] as Element).setAttribute(strs[c[at + 2]]!, String(nums[c[at + 3]]));
        at += 4;
        break;
      case Op.SetAttrBool:
        if (c[at + 3] !== 0) (nodes[c[at + 1]] as Element).setAttribute(strs[c[at + 2]]!, "");
        else (nodes[c[at + 1]] as Element).removeAttribute(strs[c[at + 2]]!);
        at += 4;
        break;
      case Op.RowChanged:
        rowChanged(i, c[at + 1], nums[c[at + 2]]);
        at += 3;
        break;
      case Op.ArrayReshaped:
        arrayReshaped(i, c[at + 1]);
        at += 2;
        break;
      case Op.Notify:
        notifySlot(i, c[at + 1]);
        at += 2;
        break;
      default:
        throw new Error(`unknown command 0x${c[at].toString(16)}; rebuild with the same Wingfold version as the runtime`);
    }
  }
}

// --------------------------------------------------------- rows of engine arrays

/** Field getters over one record, read straight from engine memory. */
interface RowView {
  inst: WasmInstance;
  /** Current position in the array (changes when rows move). */
  i: number;
}

const rowClasses = new WeakMap<WasmModule, Map<number, new (inst: WasmInstance) => RowView>>();

function rowClass(m: WasmModule, k: number): new (inst: WasmInstance) => RowView {
  let byK = rowClasses.get(m);
  if (!byK) rowClasses.set(m, (byK = new Map()));
  let C = byK.get(k);
  if (C) return C;
  const schema = m.arrays[k];
  const stride = schema.length + 1;
  class Row implements RowView {
    inst: WasmInstance;
    i = 0;
    constructor(inst: WasmInstance) {
      this.inst = inst;
    }
  }
  schema.forEach(([name, type], f) => {
    Object.defineProperty(Row.prototype, name, {
      enumerable: true,
      get(this: Row) {
        return fieldValue(m, type, slotView(this.inst, k)[this.i * stride + f]);
      },
    });
  });
  byK.set(k, Row);
  return Row;
}

/** A row's fields at a place in the array (`o`: its first number), read while a list is written. */
interface RowCursor {
  d: Float64Array;
  o: number;
}

const cursors = new WeakMap<WasmModule, Map<number, new () => RowCursor>>();

function rowCursor(m: WasmModule, k: number): RowCursor {
  let byK = cursors.get(m);
  if (!byK) cursors.set(m, (byK = new Map()));
  let C = byK.get(k);
  if (!C) {
    C = class {
      d!: Float64Array;
      o = 0;
    };
    m.arrays[k].forEach(([name, type], f) =>
      Object.defineProperty(C!.prototype, name, {
        get(this: RowCursor) {
          return fieldValue(m, type, this.d[this.o + f]);
        },
      }),
    );
    byK.set(k, C);
  }
  return new C();
}

interface EngineRow extends DrawnRow {
  key: number;
  rev: number;
  view: RowView;
}

/**
 * `{#each}` over an engine array slot. Rows are keyed by a field (or by
 * position) and read their values from engine memory — the array is never
 * copied into JS objects.
 *
 * The engine reports which records it wrote in reconcile, so an update that
 * touches a few rows costs only those rows. When the array changes shape
 * (push, splice, filter, replacement) rows are matched by key, and only rows
 * whose revision changed are written again.
 *
 * In a light row (nothing but what `write` writes, and events) the item is the
 * view itself, not a signal of it.
 */
export function each_engine(
  anchor: Node,
  slot: WasmSlot<unknown>,
  keyField: number,
  row: (item: any, index: any, parts: Node[]) => DocumentFragment,
  fallback: BlockFn | null,
  write: WriteRow | null = null,
  flags = 0,
  selected: Signal<any>[] | null = null,
): void {
  const parent = currentOwner();
  const w = write && new RowWriter(write);
  const light = !!(flags & LIGHT);
  const inst = slot.inst;
  const k = slot.k;
  const nf = inst.m.arrays[k].length;
  const stride = nf + 1;
  const Row = rowClass(inst.m, k);
  const cur = rowCursor(inst.m, k);
  let rows: EngineRow[] = [];
  let fb: Block | null = null;
  /** Something the rows read changed: all are written at the next full pass. */
  let due = false;
  // Starts "reshaped" so the first run builds every row.
  const log: RowLog = { rows: new Set(), reshaped: true };
  (inst.rowLogs[k] ??= new Set()).add(log);
  onDestroy(() => {
    inst.rowLogs[k].delete(log);
  });

  const put = (r: EngineRow) => {
    if (!w || r.solo) return;
    cur.o = r.at * stride;
    w.put(r.parts, cur, r.at);
  };
  /** A row that stays, now at `i`. */
  const keep = (r: EngineRow, i: number) => {
    const rev = cur.d[i * stride + nf];
    const moved = r.at !== i;
    r.view.i = r.at = i;
    if (r.rev !== rev) {
      r.rev = rev;
      put(r);
      if (r.item) notify(r.item);
    } else if (due || (moved && flags & WRITE_INDEX)) put(r);
    if (r.index) set(r.index, i);
    return r;
  };
  const keyAt = (i: number) => (keyField >= 0 ? cur.d[i * stride + keyField] : i);
  const create = (i: number, before: Node): EngineRow => {
    const view = new Row(inst);
    view.i = i;
    cur.o = i * stride;
    const solo = !!w && w.solo;
    const item = light && !solo ? null : state<RowView>(view);
    const index = item || flags & INDEX ? state(i) : null;
    const r: EngineRow = { key: keyAt(i), rev: cur.d[cur.o + nf], view, at: i, item, index, parts: [], solo, block: null! };
    drawRow(r, row, w, light ? view : item, cur, before, parent, light);
    return r;
  };

  /** Only the rows the engine reported; false if a full pass is needed. */
  const partial = (): boolean => {
    if (cur.d.length / stride !== rows.length) return false;
    for (const i of log.rows) {
      // A changed key means the row now belongs elsewhere.
      if (!rows[i] || rows[i].key !== keyAt(i)) return false;
      keep(rows[i], i);
    }
    return true;
  };

  const full = () => {
    const n = cur.d.length / stride;
    if (n > 0 && fb) {
      unmountBlock(fb);
      fb = null;
    }
    rows = reconcile(rows, n, anchor, keyAt, keep, create);
    if (n === 0 && fallback && !fb) fb = mountBlock(anchor, fallback, parent);
  };

  effect(() => {
    track(slot);
    const saved = seekList(anchor);
    untrack(() => {
      cur.d = slotView(inst, k);
      if (due || log.reshaped || log.rows.size === 0 || !partial()) full();
      due = false;
      log.reshaped = false;
      log.rows.clear();
    });
    restore(saved);
  });
  w?.start(() => {
    // The array changed as well, and the rows are not in step with it yet: its effect writes them.
    if (log.reshaped) due = true;
    else {
      cur.d = slotView(inst, k);
      for (const r of rows) put(r);
    }
  });
  if (!selected || !w || keyField < 0) return;
  const type = inst.m.arrays[k][keyField][1];
  watch_keys(selected, (a, b) => {
    // Not in step with the array yet: its effect writes the rows.
    if (log.reshaped) return void (due = true);
    cur.d = slotView(inst, k);
    for (const r of rows) {
      const key = fieldValue(inst.m, type, r.key);
      if (key !== a && key !== b) continue;
      cur.o = r.at * stride;
      w.write(r.parts, cur, r.at);
    }
  });
}

use_engine({
  Slot: WasmSlot,
  read(s: WasmSlot<any>) {
    // Another engine value is read while JS edits wait: the engine sees them first.
    if (s.inst.pending?.size && !s.inst.pending.has(s)) flushSlots(s.inst);
    if (s.stale) {
      // Decoded only when JS actually reads it (arrays can be large).
      s.v = slotValue(s.inst.m, s.k, s.inst.m.x.g(s.inst.p, s.k));
      s.stale = false;
    }
  },
  set: writeSlot,
  mutate: editSlot,
  records,
});
