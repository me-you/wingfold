// Hot updates of components, whatever serves the page: `wingfold kit dev`
// (hmr.ts) and `@wingfold/vite`. Only development builds load this file.
//
// A component's code is looked up by its id each time it runs, so every place
// that already holds the component gets the newest code. After an edit, each
// place it is mounted is mounted again; everything else on the page stays as
// it was: other components, their state, what was typed into forms.
//
// The edited component keeps its own state too: the values of its `$state`s
// are handed to the new code in order, as long as the names and the order of
// its `$state`s did not change (otherwise they start over); those in the
// component's engine (static JS or WebAssembly) too. Components inside it
// keep theirs the same way.

import { flush, hot, onDestroy, type Component, type Derived, type Props, type Signal } from "./index.ts";
import { engine_read, engine_write, type WasmInstance } from "./engine.ts";

/** From the compiler: the engine a component runs on (`JS`, `static JS`, `Wasm`), who chose it, and why. */
export interface Runs {
  on: string;
  by: "auto" | "component" | "build";
  why: string;
  /** Wasm was picked for work that grows with the number of items. */
  items: boolean;
}

/** From the compiler: the names of a component's `$state`s, `$derived`s and engine slots, and its engine. */
export type Names = { state?: string[]; derived?: string[]; engine?: [string, boolean][]; runs?: Runs };

interface Entry {
  impl: Component;
  /** The names of its `$state`s, in order: kept state only goes to code with the same. */
  sig: string;
  /** From the compiler (newest code). */
  names?: Names;
  /** How to mount it again, for each place it is mounted. */
  live: Set<() => void>;
}

/** Told about each component created (the debug panel). */
type Created = (
  id: string,
  impl: Component,
  owner: object | null,
  props: Props,
  states: Signal<unknown>[],
  deriveds: Derived<unknown>[],
  names?: Names,
  engine?: WasmInstance | null,
) => void;

const entries = new Map<string, Entry>();
/** While an update runs: the state of the instances it replaced, per component, in order. */
let kept: Map<string, { sig: string; values: unknown[]; engine: unknown[] }[]> | null = null;
/** Engine values to put back once the new instances are mounted. */
let restore: (() => void)[] = [];
/** The component that just finished running: the place mounting it takes its `live`. */
let last: Entry | null = null;
let created: Created | null = null;

export function onCreated(fn: Created): void {
  created = fn;
}

hot.live = () => {
  const e = last;
  last = null;
  return e?.live;
};

const sigOf = (fn: Component, names?: Names) =>
  (String(fn).match(/let \w+ = \$\.state\(/g) ?? []).join() + JSON.stringify(names?.engine?.filter(([, derived]) => !derived) ?? []);

/** The code of component `id`: the first, or the newest after an edit. */
export function define(id: string, impl: Component, names?: Names): void {
  const e = entries.get(id);
  if (e) Object.assign(e, { impl, names, sig: sigOf(impl, names) });
  else entries.set(id, { impl, names, sig: sigOf(impl, names), live: new Set() });
}

/** Whether this page has loaded component `id`. */
export const has = (id: string): boolean => entries.has(id);

/** Runs the newest code of component `id`. */
export function run(id: string, props: Props): DocumentFragment {
  const e = entries.get(id)!;
  const sig = e.sig;
  const old = kept?.get(id)?.shift();
  const same = old && old.sig === sig ? old : undefined;
  const replay = same?.values;
  const log: Signal<unknown>[] = [];
  const ds: Derived<unknown>[] = [];
  let engine: WasmInstance | null = null;
  const prev = hot.state;
  const prevD = hot.derived;
  const prevE = hot.engine;
  // Its own engine instance is the first one made while its script runs.
  hot.engine = (x) => void (engine ??= x);
  hot.state = (s) => {
    if (replay && log.length < replay.length) s.v = replay[log.length];
    log.push(s);
  };
  hot.derived = (d) => void ds.push(d);
  const o = hot.owner();
  /** Its engine's `$state` slots. */
  const slots = (e.names?.engine ?? []).flatMap(([, derived], k) => (derived ? [] : [k]));
  try {
    return e.impl(props);
  } finally {
    hot.state = prev;
    hot.derived = prevD;
    hot.engine = prevE;
    created?.(id, e.impl, o, props, log, ds, e.names, engine);
    // Clean-ups run last to first: its engine is still there.
    onDestroy(() => {
      if (!kept) return;
      let q = kept.get(id);
      if (!q) kept.set(id, (q = []));
      q.push({ sig, values: log.map((s) => s.v), engine: engine ? slots.map((k) => engine_read(engine!, k)) : [] });
    });
    const i = engine as WasmInstance | null;
    if (i && same?.engine.length) restore.push(() => slots.forEach((k, n) => engine_write(i, k, same.engine[n])));
    last = e;
  }
}

/** Mounts every instance of these components again with their newest code. */
export function update(ids: string[]): void {
  kept = new Map();
  try {
    for (const id of ids) {
      const live = entries.get(id)?.live;
      if (!live) continue;
      for (const swap of [...live]) {
        if (live.has(swap)) swap();
        last = null;
      }
    }
    flush();
    for (const f of restore) f();
  } finally {
    restore = [];
    kept = null;
  }
}
