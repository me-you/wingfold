// The same calls, run in workerd and in Node: 500 random `step(o, k)` calls on
// Ledger's engine, with every slot sampled every 50 calls (arrays by length).

// A module's exports have one-letter names (`WasmExports` in packages/runtime/src/engine.ts).
const engine = (x) => ({ alloc: x.b, init: x.d, get: x.g, clear: x.i, arr_len: x.l, step: x[0] });

export function run(m) {
  const x = engine(m.x);
  const p = x.alloc();
  x.init(p);
  let r = 7;
  const rand = (n) => ((r = (Math.imul(r, 1103515245) + 12345) >>> 0), (r >>> 8) % n);
  const samples = [];
  for (let i = 0; i < 500; i++) {
    x.step(p, rand(8), rand(1000));
    x.clear(); // DOM commands: nothing renders here
    if (i % 50 === 49) samples.push(m.types.map((t, k) => (t === 4 ? x.arr_len(x.get(p, k)) : x.get(p, k))));
  }
  return samples;
}
