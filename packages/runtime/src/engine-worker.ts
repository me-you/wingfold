import { hot, use_worker } from "./index.ts";
import { makeModule, runCommands, type Schema, type WasmExports, type WasmInstance, type WasmModule } from "./engine.ts";
import { HEADER_WORDS, NUM_LANE, Op } from "./ops.ts";

// ------------------------------------------------ `<script worker>`: the engine in a Worker
//
// The component's WASM module runs in a Worker shared by the page. The main
// thread keeps the DOM, the JS side of the component, and a copy of the engine's
// values (`raw` per slot, arrays as copies), which JS code reads as before.
//
//   main                                   Worker
//   a handler / a write from JS  ───────►  runs it in its copy of the module
//   (the written value shows at once)
//   copies the values, applies   ◄───────  commands + every slot + changed rows
//
// An instance starts on the main thread: its first render is computed here as
// always (no wait, no flash), then its calls so far are replayed in the Worker
// and it moves there. Without a Worker (none, blocked by a Content-Security-
// Policy, failed to load) instances stay on the main thread, as without `worker`.

/** Instance ids and copied-array handles of the Worker engine start here (above any WASM address). */
const REMOTE_BASE = 0x40000000;

interface RemoteFrame {
  /** Frame in the local module while the instance runs here; -1 once it runs in the Worker. */
  p: number;
  /** Calls so far, replayed in the Worker when the instance moves. */
  log: unknown[][] | null;
  rendered: boolean;
  /** In the Worker: each slot's value (array slots: a copied-array handle). */
  raw: Float64Array | null;
  /** Per slot, the sequence number of the last write from here (replies older than it don't overwrite it). */
  written: Uint32Array | null;
  inst?: WasmInstance;
}

interface RemoteModule {
  id: number;
  host: WorkerHost;
  L: WasmExports;
  types: number[];
  arrays: Record<number, Schema>;
  ready: boolean;
  frames: Map<number, RemoteFrame>;
  nextV: number;
  /** Copied arrays: handle → records and stride. */
  arrs: Map<number, { d: Float64Array; s: number }>;
  nextH: number;
  ranks: Int32Array | null;
  ranksLocal: boolean;
  ranksRemote: boolean;
}

interface WorkerHost {
  w: Worker;
  mods: Map<number, RemoteModule>;
  /** Calls sent and not answered yet. */
  pending: number;
  waiters: (() => void)[];
  seq: number;
}

let workerHost: WorkerHost | null | undefined;

/** Words per command (head word included) and where its number-lane reference is, for the Worker's copy. */
const OP_WORDS: Record<number, [number, number]> = {
  [Op.SetText]: [3, -1],
  [Op.SetTextNum]: [3, 2],
  [Op.SetTextBool]: [3, -1],
  [Op.SetAttr]: [4, -1],
  [Op.SetAttrNum]: [4, 3],
  [Op.SetAttrBool]: [4, -1],
  [Op.Notify]: [2, -1],
  [Op.RowChanged]: [3, 2],
  [Op.ArrayReshaped]: [2, -1],
};

/** `file`: the build wrote worker.js next to the runtime (Kit); otherwise the Worker comes from a blob. */
let workerHostStart: Promise<WorkerHost | null> | undefined;

/** The page's Worker, started once (every `worker` module waits for the same start). */
function startWorkerHost(file: boolean): Promise<WorkerHost | null> {
  return (workerHostStart ??= openWorkerHost(file));
}

async function openWorkerHost(file: boolean): Promise<WorkerHost | null> {
  workerHost = null;
  if (typeof Worker === "undefined" || (!file && typeof Blob === "undefined")) return null;
  try {
    // The Worker's code is loaded only by pages that use `worker` (and not at all with worker files).
    const w = file
      ? new Worker(new URL("./worker.js", import.meta.url), { type: "module" })
      : new Worker(URL.createObjectURL(new Blob([`(${(await import("./worker-main.ts")).workerMain.toString()})()`], { type: "text/javascript" })));
    const host: WorkerHost = { w, mods: new Map(), pending: 0, waiters: [], seq: 0 };
    w.onmessage = (e: MessageEvent) => workerReply(host, e.data);
    // Blocked or failed to start: no module becomes ready, so every instance stays on the main thread.
    w.onerror = () => {
      host.pending = 0;
      settleWorker(host);
    };
    w.postMessage(["init", { H: HEADER_WORDS, NUM: NUM_LANE, ops: OP_WORDS }]);
    workerHost = host;
  } catch {
    workerHost = null;
  }
  return workerHost;
}

function settleWorker(host: WorkerHost): void {
  if (host.pending > 0) return;
  const ws = host.waiters.splice(0);
  for (const f of ws) f();
}

use_worker(() => {
  const host = workerHost;
  if (!host || host.pending === 0) return Promise.resolve();
  return new Promise((ok) => host.waiters.push(ok));
});

function workerReply(host: WorkerHost, msg: any[]): void {
  if (msg[0] === "ready") {
    const r = host.mods.get(msg[1]);
    if (r) r.ready = true;
    return;
  }
  if (msg[0] === "error") {
    console.error("wingfold: error in the worker:", msg[1]);
    return;
  }
  const [, id, v, seq, cmds, nums, raw, arrs] = msg as [string, number, number, number, Uint32Array, Float64Array, Float64Array, any[]];
  host.pending--;
  const r = host.mods.get(id);
  const f = r?.frames.get(v);
  if (r && f && f.raw && f.written) {
    for (let k = 0; k < raw.length; k++) if (r.types[k] !== 4 && f.written[k] <= seq) f.raw[k] = raw[k];
    for (const a of arrs) {
      const k = a[0] as number;
      if (f.written[k] > seq) continue;
      const stride = r.arrays[k].length + 1;
      if (a[1] === 0) {
        r.arrs.delete(f.raw[k]);
        f.raw[k] = remoteArray(r, a[2], stride);
      } else {
        const d = r.arrs.get(f.raw[k])!.d;
        const idx = a[2] as Int32Array;
        const recs = a[3] as Float64Array;
        for (let j = 0; j < idx.length; j++) d.set(recs.subarray(j * stride, (j + 1) * stride), idx[j] * stride);
      }
    }
    if (f.inst && cmds.length > HEADER_WORDS) {
      hot.engineWrites?.(f.inst, cmds);
      runCommands(f.inst, cmds, nums);
      hot.engineRan?.(f.inst);
    }
  }
  settleWorker(host);
}

function remoteArray(r: RemoteModule, d: Float64Array, s: number): number {
  const h = r.nextH++;
  r.arrs.set(h, { d, s });
  return h;
}

/** The engine object a `<script worker>` component's module uses (same calls as the WASM exports). */
function remoteEngine(
  L: WasmExports,
  host: WorkerHost,
  module: WebAssembly.Module,
  types: number[],
  arrays: Record<number, Schema>,
  quiet: number[],
): WasmExports {
  const r: RemoteModule = {
    id: host.mods.size,
    host,
    L,
    types,
    arrays,
    ready: false,
    frames: new Map(),
    nextV: REMOTE_BASE,
    arrs: new Map(),
    nextH: REMOTE_BASE,
    ranks: null,
    ranksLocal: false,
    ranksRemote: false,
  };
  host.mods.set(r.id, r);
  const strides = types.map((t, k) => (t === 4 ? arrays[k].length + 1 : 0));
  host.w.postMessage(["mod", r.id, module, types, strides, quiet]);

  const frame = (v: number): RemoteFrame => r.frames.get(v)!;
  /** Ranks for the local module, when the program compares strings by order. */
  const localRanks = (): void => {
    if (!r.ranksLocal || !r.ranks) return;
    r.ranksLocal = false;
    const t = L.o!(r.ranks.length / 2) as number;
    new Int32Array(L.a.buffer, t, r.ranks.length).set(r.ranks);
  };
  const post = (v: number, c: unknown[], answered = true): number => {
    const seq = ++host.seq;
    let ranks: Int32Array | null = null;
    if (r.ranksRemote && r.ranks) {
      r.ranksRemote = false;
      ranks = r.ranks.slice();
    }
    if (answered) host.pending++;
    host.w.postMessage(["call", r.id, v, seq, c, ranks]);
    return seq;
  };
  /** Moves a rendered instance to the Worker: replays its calls there and keeps a copy of its values here. */
  const move = (v: number, f: RemoteFrame): void => {
    if (!r.ready || f.p < 0 || !f.rendered) return;
    const raw = new Float64Array(types.length);
    for (let k = 0; k < types.length; k++) {
      const v0 = L.g(f.p, k);
      if (types[k] !== 4) {
        raw[k] = v0;
        continue;
      }
      const s = strides[k];
      raw[k] = remoteArray(r, new Float64Array(L.a.buffer, L.m!(v0), L.l(v0) * s).slice(), s);
    }
    let ranks: Int32Array | null = null;
    if (r.ranks) {
      r.ranksRemote = false;
      ranks = r.ranks.slice();
    }
    host.w.postMessage(["new", r.id, v, f.log, ranks]);
    L.c(f.p);
    f.p = -1;
    f.log = null;
    f.raw = raw;
    f.written = new Uint32Array(types.length);
    // Views of the local copy are gone with it.
    if (f.inst) f.inst.views = [];
  };

  const x: WasmExports = {
    get a() {
      return L.a;
    },
    b() {
      const v = r.nextV++;
      r.frames.set(v, { p: L.b(), log: [["alloc"]], rendered: false, raw: null, written: null });
      return v;
    },
    c(v) {
      const f = frame(v);
      if (f.p >= 0) L.c(f.p);
      else {
        post(v, ["free"], false);
        f.raw!.forEach((h, k) => types[k] === 4 && r.arrs.delete(h));
      }
      r.frames.delete(v);
    },
    bind(v, inst) {
      frame(v).inst = inst;
    },
    d(v) {
      const f = frame(v);
      localRanks();
      L.d(f.p);
      f.log!.push(["init"]);
    },
    e(v) {
      const f = frame(v);
      if (f.p < 0) {
        post(v, ["render"]);
        return;
      }
      localRanks();
      L.e(f.p);
      f.log!.push(["render"]);
      f.rendered = true;
    },
    f(v, k, raw) {
      const f = frame(v);
      move(v, f);
      if (f.p >= 0) {
        localRanks();
        L.f(f.p, k, raw);
        f.log!.push(["set", k, raw]);
      } else {
        f.raw![k] = raw;
        f.written![k] = post(v, ["set", k, raw]);
      }
    },
    j(v, k, h) {
      const f = frame(v);
      move(v, f);
      const a = r.arrs.get(h)!;
      if (f.p >= 0) {
        r.arrs.delete(h);
        const hl = L.k(a.s, a.d.length / a.s);
        new Float64Array(L.a.buffer, L.m!(hl), a.d.length).set(a.d);
        localRanks();
        L.j(f.p, k, hl);
        f.log!.push(["arr", k, a.d, a.s]);
      } else {
        if (f.raw![k] !== h) r.arrs.delete(f.raw![k]);
        f.raw![k] = h;
        f.written![k] = post(v, ["arr", k, a.d.slice(), a.s]);
      }
    },
    g(v, k) {
      const f = frame(v);
      return f.p >= 0 ? L.g(f.p, k) : f.raw![k];
    },
    // Arrays written from JS are made here as copies; the local module or the Worker gets them on `set_arr`.
    k(stride, n) {
      return remoteArray(r, new Float64Array(stride * n), stride);
    },
    l(h) {
      const a = r.arrs.get(h);
      return a ? a.d.length / a.s : L.l(h);
    },
    arr_view(h, stride) {
      const a = r.arrs.get(h);
      return a ? a.d : new Float64Array(L.a.buffer, L.m!(h), L.l(h) * stride);
    },
    h: () => L.h(),
    i: () => L.i(),
  };
  if (L.n) {
    x.n = () => L.n!();
    x.o = (n: number) => {
      if (!r.ranks || r.ranks.length !== n * 2) r.ranks = new Int32Array(n * 2);
      r.ranksLocal = r.ranksRemote = true;
      return r.ranks;
    };
  }
  for (const name of Object.keys(L)) {
    if (!/^\d+$/.test(name)) continue;
    x[name] = (v: number, ...args: number[]) => {
      const f = frame(v);
      move(v, f);
      if (f.p >= 0) {
        localRanks();
        (L[name] as (p: number, ...a: number[]) => void)(f.p, ...args);
        f.log!.push(["h", name, args]);
      } else post(v, ["h", name, args]);
    };
  }
  return x;
}

/**
 * `wasm_load` for a `<script worker>` component: the module is compiled once,
 * instantiated here (first renders) and in the page's Worker (everything after).
 */
export async function wasm_load_worker(
  src: string | URL | WebAssembly.Module,
  types: number[],
  strings: string[] = [""],
  arrays: Record<number, Schema> = {},
  /** Array slots the component's JS never reads (the compiler's list): their changes stay in the Worker. */
  quiet: number[] = [],
  /** The build wrote the Worker as a file next to the runtime (Kit; for pages that allow workers from 'self' only). */
  file = false,
): Promise<WasmModule> {
  // With the debug panel (development builds) every array comes back, so the panel shows current values.
  if (hot.engineRan) quiet = [];
  const module = await compileWasm(src);
  const local = (await WebAssembly.instantiate(module)).exports as unknown as WasmExports;
  const host = await startWorkerHost(file);
  return makeModule(host ? remoteEngine(local, host, module, types, arrays, quiet) : local, types, strings, arrays);
}

async function compileWasm(src: string | URL | WebAssembly.Module): Promise<WebAssembly.Module> {
  if (src instanceof WebAssembly.Module) return src;
  if (typeof src === "string") return WebAssembly.compile(Uint8Array.from(atob(src), (c) => c.charCodeAt(0)));
  if (src.protocol === "file:") {
    const spec = ["node:fs", "promises"].join("/");
    const fs = await import(/* @vite-ignore */ spec);
    return WebAssembly.compile(await fs.readFile(src));
  }
  const res = await fetch(src);
  if (!res.ok) throw new Error(`cannot load ${src} (${res.status})`);
  if (typeof WebAssembly.compileStreaming === "function" && res.headers.get("content-type")?.startsWith("application/wasm")) {
    return WebAssembly.compileStreaming(res);
  }
  return WebAssembly.compile(await res.arrayBuffer());
}

