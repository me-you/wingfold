/**
 * WebAssembly modules that build blocks themselves (`{#if}`, keyed `{#each}`):
 * their batches go through ByteMod's light applier, and hydration takes over
 * the server's nodes for the blocks a batch would copy from templates. The
 * runtime loads this file (and the applier) only for such modules.
 */
import { CoreApplier } from "./bytemod-core.js";
import { HEADER_WORDS, Op } from "./ops.ts";
import type { WasmInstance } from "./engine.ts";

/** What the runtime lends this file: its hydration state and a few helpers (passed in, not imported, so this file imports nothing from the runtime). */
export interface Host {
  template(html: string): () => DocumentFragment;
  nodes(f: DocumentFragment): Node[];
  at(top: Node[], path: number[]): Node;
  event(el: Node, type: string, getHandler: () => unknown): void;
  call(i: WasmInstance, h: number, ...args: number[]): void;
  hydrating(): boolean;
  /** The hydration cursor; sets it when given a node (or null). */
  cursor(n?: Node | null): Node | null;
  seekRegion(anchor: Node): Node | null;
  restore(saved: Node | null): void;
  isMarker(n: Node | null | undefined, d: string): boolean;
  slotText(anchor: Node): Text;
  mismatch(what: string): Error;
  notify(i: WasmInstance, k: number): void;
  rowChanged(i: WasmInstance, k: number, row: number): void;
  arrayReshaped(i: WasmInstance, k: number): void;
}

/** A module's templates: HTML (hydration takes over the server's nodes through it), marked places as [kind, ...path], ByteMod words. */
export interface Block {
  html: () => DocumentFragment;
  marks: number[][];
  words: Uint32Array;
}

export interface Blocks {
  list: Block[];
  apply(i: WasmInstance, c: Uint32Array, nums: Float64Array): void;
}

const NO_SPANS = new Uint32Array(0);

export function blocks(host: Host, strs: (string | undefined)[], defs: [number[], string, number[][]][]): Blocks {
  const list: Block[] = defs.map((b) => ({ html: host.template(b[1]), marks: b[2], words: Uint32Array.from(b[0]) }));
  let inst: WasmInstance | null = null;
  const ap = new CoreApplier(
    document.createElement("div"),
    { strings: strs as string[], templates: list.map((b) => b.words) },
    { onHost: (code, a, nums) => hostOp(inst!, code, a, nums), skipUnchanged: true },
  );

  /** The commands Wingfold adds to ByteMod's (0xC0–0xEF). */
  function hostOp(i: WasmInstance, code: number, a: Uint32Array, nums: Float64Array): void {
    const ns = i.nodes;
    switch (code) {
      case Op.Notify & 0xff:
        host.notify(i, a[0]);
        break;
      case Op.RowChanged & 0xff:
        host.rowChanged(i, a[0], nums[a[1]]);
        break;
      case Op.ArrayReshaped & 0xff:
        host.arrayReshaped(i, a[0]);
        break;
      case Op.Place & 0xff: {
        const ref = ns[a[1]];
        ref.parentNode!.insertBefore(ns[a[0]], ref);
        break;
      }
      case Op.Event & 0xff:
      case Op.EventKey & 0xff: {
        const h = a[2];
        const args = code === (Op.EventKey & 0xff) ? [nums[a[3]]] : [];
        host.event(ns[a[0]], strs[a[1]]!, () => () => host.call(i, h, ...args));
        break;
      }
      case Op.Drop & 0xff:
        for (let k = 1; k <= a[2]; k++) (ns[a[0] + k] as ChildNode).remove();
        for (let k = 0; k < a[1]; k++) ns[a[0] + k] = undefined!;
        break;
    }
  }

  /**
   * Hydrating: the blocks the batch would copy from templates are taken over
   * from the server's HTML instead (through the block's HTML template, as for
   * blocks JS builds), and the copy and its placing are left out of the batch.
   */
  function claim(i: WasmInstance, c: Uint32Array): Uint32Array {
    const skip = new Set<number>();
    for (let pos = HEADER_WORDS; pos < c.length; pos += words(c[pos])) {
      if ((c[pos] & 0xff) !== 0x04) continue;
      const id = c[pos + 1];
      const b = list[c[pos + 2]];
      // Its anchor: from the PLACE that follows.
      let anchor: Node | undefined;
      for (let j = pos + 3; j < c.length; j += words(c[j])) {
        if (c[j] === Op.Place && c[j + 1] === id) {
          anchor = i.nodes[c[j + 2]];
          skip.add(j);
          break;
        }
      }
      if (!anchor) continue;
      skip.add(pos);
      // A list's rows are taken in order; another block from the region before its anchor.
      const row = i.rows?.has(anchor);
      const saved = row ? host.cursor() : host.seekRegion(anchor);
      if (row) host.cursor(i.rows!.get(anchor)!);
      const open = host.cursor();
      if (!host.isMarker(open, "[")) throw host.mismatch("block");
      host.cursor(open!.nextSibling);
      const top = host.nodes(b.html());
      b.marks.forEach((m, k) => {
        const n = host.at(top, m.slice(1));
        i.nodes[id + 1 + k] = m[0] === 1 ? host.slotText(n) : n;
      });
      const close = host.cursor();
      if (!host.isMarker(close, "]")) throw host.mismatch("block end");
      if (row) i.rows!.set(anchor, close!.nextSibling);
      // The block's markers go: the module tracks its nodes by ID.
      open!.parentNode!.removeChild(open!);
      close!.parentNode!.removeChild(close!);
      host.restore(saved);
      i.nodes[id] = document.createDocumentFragment();
    }
    if (!skip.size) return c;
    const out: number[] = [];
    for (let pos = HEADER_WORDS; pos < c.length; pos += words(c[pos])) {
      if (!skip.has(pos)) for (let k = 0, n = words(c[pos]); k < n; k++) out.push(c[pos + k]);
    }
    const r = new Uint32Array(HEADER_WORDS + out.length);
    r.set(c.subarray(0, HEADER_WORDS));
    r[2] = out.length;
    r.set(out, HEADER_WORDS);
    return r;
  }

  return {
    list,
    apply(i, c, nums) {
      ap.nodes = i.nodes;
      // The word count (header word 2) is not kept in memory: `cmd_len()` gives it.
      c[2] = c.length - HEADER_WORDS;
      if (host.hydrating()) c = claim(i, c);
      const outer = inst;
      inst = i;
      try {
        ap.apply({ cmds: c, nums, spans: NO_SPANS, text: "" });
      } finally {
        inst = outer;
      }
    },
  };
}

/** Words of a command Wingfold writes (head word included). */
export function words(head: number): number {
  const op = head & 0xff;
  if (op >= 0xc0 && op <= 0xef) return 1 + (head >>> 8);
  return op === 0x22 || op === 0x2c || op === 0x2d ? 4 : op >= 0x12 && op <= 0x14 ? 2 : 3;
}
