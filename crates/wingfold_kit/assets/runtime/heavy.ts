// `$derived.heavy`: loaded with the first component or module that uses it.

import { Derived, effect, engine, get, set, Signal, state, untrack } from "./index.ts";

/**
 * `$derived.heavy`: a derived value applied on a later task; until the first
 * result it is `undefined`, and a result overtaken by a newer one is dropped.
 *
 * With `job` (the compiler found everything the expression needs: the values
 * it reads, functions written in the same file, built-ins), the expression runs
 * in a worker shared by the component's instances. `args` reads the values on
 * this thread (that is what it depends on); they are copied to the worker. At
 * most one run per value is in the worker at a time: newer inputs wait for it
 * and only the latest of them is sent.
 *
 * Without `job`, or where the worker can't be used (no Worker, a Content-Security-
 * Policy without `worker-src blob:`, values that can't be copied, an error in
 * the worker), the expression runs here on the next task, as it always did.
 */
export function derived_heavy<T>(fn: () => T, job?: HeavyJob | null, args?: () => unknown[]): Signal<T | undefined> {
  const s = state<T | undefined>(undefined);
  let token = 0;
  if (!job || !args || typeof Worker === "undefined") {
    effect(() => {
      const v = fn();
      const t = ++token;
      setTimeout(() => {
        if (t === token) set(s, v);
      }, 0);
    });
    return s;
  }
  let busy = false;
  let queued: unknown[] | null = null;
  const send = (a: unknown[], t: number): void => {
    busy = true;
    heavyRun(job, a, (ok, v) => {
      busy = false;
      if (queued) {
        const q = queued;
        queued = null;
        send(q, token);
      } else if (t === token) set(s, ok ? (v as T) : untrack(fn));
    });
  };
  effect(() => {
    const a = args();
    ++token;
    if (busy) queued = a;
    else send(a, token);
  });
  return s;
}

/** The worker of a module's `$derived.heavy` expressions, started on first use. */
export interface HeavyWorker {
  /** The compiled expressions (`const $j = [...]`) and the functions they call. */
  src: string;
  /** Modules of the app it imports functions from: `[url, [[exported, local]…]]`. */
  imports: [string, [string, string][]][];
  /** The worker as a file the build wrote (`Name.heavy.js`, Kit): then `src` and `imports` are empty. */
  url?: string;
  /** `null`: can't be used here (the expressions run on the main thread). */
  w?: Worker | null;
  next: number;
  waiting: Map<number, (ok: boolean, v: unknown) => void>;
}

/** One expression of a worker: `[worker, index in $j]`. */
export type HeavyJob = [HeavyWorker, number];

export function heavy_worker(src: string, imports: [string, [string, string][]][] = [], url?: string): HeavyWorker {
  return { src, imports, url, next: 0, waiting: new Map() };
}

// Worker side: runs `$j[j](...a)` and answers `[id, 0, value]`, or `[id, 1]`
// when it threw or the value can't be copied back (the caller recomputes).
// An engine array arrives as its records (`heavy_arg`) and becomes objects here, off the main thread.
const HEAVY_BOOT =
  "\nconst $wa=(v)=>{if(!v||v.$wfa!==1)return v;const{d,f,t,ids,names}=v,s=new Map(),n=f.length+1,o=[];for(let k=0;k<ids.length;k++)s.set(ids[k],names[k]);for(let r=0;r<d.length;r+=n){const x={};for(let k=0;k<f.length;k++){const raw=d[r+k];x[f[k]]=t[k]===2?raw!==0:t[k]===3?s.get(raw):raw}o.push(x)}return o};" +
  "onmessage=(e)=>{const[i,j,a]=e.data;let m;try{m=[i,0,$j[j](...a.map($wa))]}catch(x){m=[i,1]}try{postMessage(m)}catch(x){postMessage([i,1])}};";

/**
 * A value read for a `$derived.heavy` that runs in a worker. An engine array is sent
 * as a copy of its records (and the strings they use) rather than as objects: copying
 * numbers is much cheaper than building and cloning objects, and the worker builds them.
 */
export function heavy_arg<T>(s: Signal<T> | Derived<T> | T): unknown {
  return engine?.records(s) ?? get(s);
}

function heavyFail(h: HeavyWorker): void {
  h.w = null;
  const all = [...h.waiting.values()];
  h.waiting.clear();
  for (const cb of all) cb(false, undefined);
}

function heavyStart(h: HeavyWorker): Worker | null {
  if (h.w !== undefined) return h.w;
  try {
    // With imports, a module worker that loads them (by absolute URL: a blob has no base to resolve from).
    const head = h.imports
      .map(([url, names]) => {
        const ns = names.find(([n]) => n === "*");
        const list = names.filter(([n]) => n !== "*").map(([n, l]) => (n === l ? n : `${n === "default" ? "default" : n} as ${l}`));
        const parts = [ns ? `* as ${ns[1]}` : "", list.length ? `{ ${list.join(", ")} }` : ""].filter(Boolean);
        return parts.map((p) => `import ${p} from ${JSON.stringify(url)};\n`).join("");
      })
      .join("");
    const w = h.url
      ? new Worker(h.url, { type: "module" })
      : new Worker(URL.createObjectURL(new Blob([head + h.src + HEAVY_BOOT], { type: "text/javascript" })), h.imports.length ? { type: "module" } : undefined);
    w.onmessage = (e: MessageEvent) => {
      const [id, err, v] = e.data as [number, number, unknown];
      const cb = h.waiting.get(id);
      h.waiting.delete(id);
      cb?.(err === 0, v);
    };
    // Blocked by a Content-Security-Policy, or the source failed to load.
    w.onerror = () => heavyFail(h);
    h.w = w;
  } catch {
    h.w = null;
  }
  return h.w;
}

function heavyRun(job: HeavyJob, a: unknown[], cb: (ok: boolean, v: unknown) => void): void {
  const [h, j] = job;
  const w = heavyStart(h);
  if (w) {
    const id = h.next++;
    h.waiting.set(id, cb);
    try {
      w.postMessage([id, j, a]);
      return;
    } catch {
      // A value that can't be copied (a function, a DOM node): this time on the main thread.
      h.waiting.delete(id);
    }
  }
  setTimeout(() => cb(false, undefined), 0);
}

