// The Worker of `<script lang="ts" worker>` components (see index.ts). Self-contained, with no
// imports: the runtime starts it from this function's text (a blob) or, with worker files
// (Kit), from worker.ts, which imports this module.

/** The Worker. Self-contained: its source is this function's text. */
export function workerMain(): void {
  const g = globalThis as any;
  // Per module: `x` is its exports, under one-letter names (`WasmExports` in index.ts).
  const mods = new Map<number, any>();
  let C: any;
  let chain: Promise<void> = Promise.resolve();
  g.onmessage = (e: MessageEvent) => {
    chain = chain.then(() => handle(e.data)).catch((err: any) => g.postMessage(["error", String((err && err.stack) || err)]));
  };
  function ranks(s: any, r: Int32Array | null): void {
    if (!r) return;
    const t = s.x.o(r.length / 2);
    new Int32Array(s.x.a.buffer, t, r.length).set(r);
  }
  function run(s: any, p: number, c: any[]): void {
    const x = s.x;
    switch (c[0]) {
      case "init":
        x.d(p);
        break;
      case "render":
        x.e(p);
        break;
      case "set":
        x.f(p, c[1], c[2]);
        break;
      case "arr": {
        const data: Float64Array = c[2];
        const h = x.k(c[3], data.length / c[3]);
        new Float64Array(x.a.buffer, x.m(h), data.length).set(data);
        x.j(p, c[1], h);
        break;
      }
      case "h":
        x[c[1]](p, ...c[2]);
        break;
    }
  }
  /** Changed arrays since the last reply: whole (`[k, 0, records]`) or by row (`[k, 1, rows, records]`). */
  function arrays(s: any, v: number, p: number, send: boolean, out: any[], moved: Transferable[]): void {
    const x = s.x;
    for (let k = 0; k < s.types.length; k++) {
      // Arrays the main thread never reads (`quiet`) aren't sent back.
      if (s.types[k] !== 4 || s.quiet.includes(k)) continue;
      const stride = s.strides[k];
      const h = x.g(p, k);
      const len = x.l(h);
      const data = new Float64Array(x.a.buffer, x.m(h), len * stride);
      const key = v + ":" + k;
      const last = s.last.get(key);
      // Many rows changed (a sort): the whole copy, which the main thread takes as is, costs it less.
      let many = false;
      if (last && last.h === h && last.len === len) {
        let changed = 0;
        for (let i = 0; i < len && !many; i++) if (data[i * stride + stride - 1] !== last.revs[i] && ++changed * 8 > len) many = true;
      }
      if (!last || last.h !== h || last.len !== len || many) {
        const revs = new Float64Array(len);
        for (let i = 0; i < len; i++) revs[i] = data[i * stride + stride - 1];
        s.last.set(key, { h, len, revs });
        if (send) {
          const copy = data.slice();
          out.push([k, 0, copy]);
          moved.push(copy.buffer);
        }
        continue;
      }
      const rows: number[] = [];
      for (let i = 0; i < len; i++) {
        const r = data[i * stride + stride - 1];
        if (r !== last.revs[i]) {
          last.revs[i] = r;
          rows.push(i);
        }
      }
      if (send && rows.length) {
        const recs = new Float64Array(rows.length * stride);
        rows.forEach((i, j) => recs.set(data.subarray(i * stride, (i + 1) * stride), j * stride));
        const idx = Int32Array.from(rows);
        out.push([k, 1, idx, recs]);
        moved.push(idx.buffer, recs.buffer);
      }
    }
  }
  async function handle(m: any[]): Promise<void> {
    switch (m[0]) {
      case "init":
        C = m[1];
        return;
      case "mod": {
        const inst = await WebAssembly.instantiate(m[2] as WebAssembly.Module);
        mods.set(m[1], { x: inst.exports, types: m[3], strides: m[4], quiet: m[5], frames: new Map(), last: new Map() });
        g.postMessage(["ready", m[1]]);
        return;
      }
      case "new": {
        // Replays an instance's calls so far; its state then equals the main thread's copy.
        const s = mods.get(m[1]);
        ranks(s, m[4]);
        let p = 0;
        for (const c of m[3]) {
          if (c[0] === "alloc") {
            p = s.x.b();
            s.frames.set(m[2], p);
          } else run(s, p, c);
          s.x.i();
        }
        arrays(s, m[2], p, false, [], []);
        return;
      }
      case "call": {
        const s = mods.get(m[1]);
        const v = m[2];
        const p = s.frames.get(v);
        const c = m[4];
        ranks(s, m[5]);
        if (c[0] === "free") {
          s.x.c(p);
          s.frames.delete(v);
          for (const key of [...s.last.keys()]) if (key.startsWith(v + ":")) s.last.delete(key);
          return;
        }
        run(s, p, c);
        const x = s.x;
        const buf = x.a.buffer;
        const cmds = new Uint32Array(buf, 0, C.H + x.h()).slice();
        let need = 0;
        for (let at = C.H; at < cmds.length; ) {
          const [words, num] = C.ops[cmds[at]] ?? [1, -1];
          if (num >= 0) need = Math.max(need, cmds[at + num] + 1);
          at += words;
        }
        const nums = new Float64Array(buf, C.NUM, need).slice();
        x.i();
        const raw = new Float64Array(s.types.length);
        for (let k = 0; k < raw.length; k++) raw[k] = x.g(p, k);
        const arrs: any[] = [];
        const moved: Transferable[] = [cmds.buffer, nums.buffer, raw.buffer];
        arrays(s, v, p, true, arrs, moved);
        g.postMessage(["r", m[1], v, m[3], cmds, nums, raw, arrs], moved);
        return;
      }
    }
  }
}
