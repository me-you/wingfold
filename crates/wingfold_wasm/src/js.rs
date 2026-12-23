//! Program → JS engine with the same exports and command protocol as the
//! WASM module (the default output). Arrays are `{ len, cap, nf, d }` with
//! records packed into one Float64Array, mirroring the WASM layout.

use std::fmt::Write as _;

use crate::tree::*;
use crate::{
    export_name, op, Agg, Incr, Init, Program, CMD_AREA, FORMAT_VERSION, HEADER, MAGIC, NUM_AREA,
};

struct Fx<'l> {
    temps: u32,
    loops: &'l [LoopFn],
    incr: &'l [Incr],
}

fn h(k: u32) -> String {
    format!("s[{k}]")
}

impl Fx<'_> {
    fn temp(&mut self) -> String {
        self.temps += 1;
        format!("$t{}", self.temps - 1)
    }

    fn args(&mut self, args: &[E]) -> String {
        let mut v = vec!["f".to_string()];
        v.extend(args.iter().map(|a| self.e(a)));
        v.join(", ")
    }

    /// This loop's element and its outer elements, passed on to a nested loop.
    fn outers(&self, id: u32) -> String {
        (0..self.loops[id as usize].outers)
            .map(|j| {
                if j == 0 {
                    ", d, o".to_string()
                } else {
                    format!(", d{j}, o{j}")
                }
            })
            .collect()
    }

    fn e(&mut self, e: &E) -> String {
        match e {
            E::Num(v) => format!("({v:?})"),
            E::Str(id) => format!("{id}"),
            E::Load(k) => format!("s[{k}]"),
            E::Local(n) => format!("l{n}"),
            E::Field(0, fi) => format!("d[o + {fi}]"),
            E::Field(k, fi) => format!("d{k}[o{k} + {fi}]"),
            E::Acc => "r".into(),
            E::Loop(id, args) => format!("L{id}({}{})", self.args(args), self.outers(*id)),
            E::Len(k) => format!("A[{}].len", h(*k)),
            E::IndexField(k, i, fi) => format!("ix({}, {}, {fi})", h(*k), self.e(i)),
            E::Neg(x) => format!("(-{})", self.e(x)),
            E::Not(x) => format!("({} === 0 ? 1 : 0)", self.e(x)),
            E::Arith(op, a, b) => {
                let o = match op {
                    Arith::Add => "+",
                    Arith::Sub => "-",
                    Arith::Mul => "*",
                    Arith::Div => "/",
                    Arith::Rem => "%",
                };
                format!("({} {o} {})", self.e(a), self.e(b))
            }
            E::Cmp(op, a, b) => {
                let o = match op {
                    Cmp::Eq => "===",
                    Cmp::Ne => "!==",
                    Cmp::Lt => "<",
                    Cmp::Le => "<=",
                    Cmp::Gt => ">",
                    Cmp::Ge => ">=",
                };
                format!("({} {o} {} ? 1 : 0)", self.e(a), self.e(b))
            }
            E::And(a, b) => {
                let t = self.temp();
                format!("(({t} = {}) !== 0 ? {} : {t})", self.e(a), self.e(b))
            }
            E::Or(a, b) => {
                let t = self.temp();
                format!("(({t} = {}) !== 0 ? {t} : {})", self.e(a), self.e(b))
            }
            E::Cond(t, a, b) => format!("({} !== 0 ? {} : {})", self.e(t), self.e(a), self.e(b)),
            E::Math(m, x) => {
                let x = self.e(x);
                match m {
                    Math1::Abs => format!("Math.abs({x})"),
                    Math1::Floor => format!("Math.floor({x})"),
                    Math1::Ceil => format!("Math.ceil({x})"),
                    Math1::Trunc => format!("Math.trunc({x})"),
                    Math1::Sqrt => format!("Math.sqrt({x})"),
                    Math1::Round => format!("Math.floor({x} + 0.5)"),
                }
            }
            E::Min(xs) | E::Max(xs) => {
                let f = if matches!(e, E::Min(_)) { "min" } else { "max" };
                let args: Vec<String> = xs.iter().map(|x| self.e(x)).collect();
                format!("Math.{f}({})", args.join(", "))
            }
            E::ToInt(x) => format!("Math.trunc({})", self.e(x)),
            E::ToBool(x) => format!("({} !== 0 ? 1 : 0)", self.e(x)),
            E::Rank(kind, x) => format!("rk[{} * 2 + {kind}]", self.e(x)),
        }
    }

    fn s(&mut self, s: &S, out: &mut String) {
        match s {
            S::Write(k, e) => {
                let v = self.e(e);
                let _ = write!(out, "w(f, {k}, {v}); ");
            }
            S::If(t, a, b) => {
                let t = self.e(t);
                let _ = write!(out, "if ({t} !== 0) {{ ");
                a.iter().for_each(|x| self.s(x, out));
                out.push_str("} else { ");
                b.iter().for_each(|x| self.s(x, out));
                out.push_str("} ");
            }
            S::Propagate => out.push_str("propagate(f); "),
            S::Local(n, e) => {
                let v = self.e(e);
                let _ = write!(out, "l{n} = {v}; ");
            }
            S::Push(k, vals) => {
                let vs: Vec<String> = vals.iter().map(|v| self.e(v)).collect();
                let incr: Vec<Incr> = self.incr.iter().filter(|x| x.src == *k).cloned().collect();
                let add: String = incr
                    .iter()
                    .map(|x| {
                        let (dk, c) = (x.d, self.e(&x.c));
                        match x.agg {
                            Agg::Sum => format!("w(f, {dk}, s[{dk}] + {c}); "),
                            Agg::Max => format!("w(f, {dk}, Math.max(s[{dk}], {c})); "),
                            Agg::Min => format!("w(f, {dk}, Math.min(s[{dk}], {c})); "),
                        }
                    })
                    .collect();
                let add = if add.is_empty() {
                    String::new()
                } else {
                    format!("{{ const d = A[{}].d, o = q; {add}}} ", h(*k))
                };
                let _ = write!(out, "{{ const v = [{}]; const q = arr_push({}); A[{}].d.set(v, q); {add}c1({}, {k}); }} ", vs.join(", "), h(*k), h(*k), op::ARRAY_RESHAPED);
            }
            S::SetField(k, i, fi, v) => {
                let (i, v) = (self.e(i), self.e(v));
                let incr: Vec<Incr> = self.incr.iter().filter(|x| x.src == *k).cloned().collect();
                if incr.is_empty() {
                    let _ = write!(
                        out,
                        "{{ const i = Math.trunc({i}); sx({}, i, {fi}, {v}); cn({}, {k}, i); }} ",
                        h(*k),
                        op::ROW_CHANGED
                    );
                } else {
                    // Old contribution of the record, write, then add the difference.
                    let olds: Vec<String> = incr.iter().map(|x| self.e(&x.c)).collect();
                    let news: Vec<String> = incr.iter().map(|x| self.e(&x.c)).collect();
                    let save: String = olds
                        .iter()
                        .enumerate()
                        .map(|(n, c)| format!("old{n} = {c}; "))
                        .collect();
                    let apply: String = incr
                        .iter()
                        .zip(&news)
                        .enumerate()
                        .map(|(n, (x, c))| {
                            let dk = x.d;
                            match x.agg {
                                Agg::Sum => format!("w(f, {dk}, s[{dk}] + ({c} - old{n})); "),
                                // A new extreme is kept; losing the old one needs a full pass (NaN too).
                                Agg::Max => format!("{{ const nv = {c}; if (nv >= s[{dk}]) w(f, {dk}, nv); else if (!(nv < s[{dk}]) || !(old{n} < s[{dk}])) f.u[{k}] = 1; }} "),
                                Agg::Min => format!("{{ const nv = {c}; if (nv <= s[{dk}]) w(f, {dk}, nv); else if (!(nv > s[{dk}]) || !(old{n} > s[{dk}])) f.u[{k}] = 1; }} "),
                            }
                        })
                        .collect();
                    let decl: String = (0..incr.len())
                        .map(|n| format!("old{n}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = write!(
                        out,
                        "{{ const i = Math.trunc({i}), a = A[{hk}], ok = i >= 0 && i < a.len; let {decl}; \
if (ok) {{ const d = a.d, o = i * a.nf; {save}}} sx({hk}, i, {fi}, {v}); \
if (ok) {{ const d = A[{hk}].d, o = i * a.nf; {apply}}} cn({}, {k}, i); }} ",
                        op::ROW_CHANGED,
                        hk = h(*k)
                    );
                }
            }
            S::Splice(k, i, n) => {
                let (i, n) = (self.e(i), self.e(n));
                let _ = write!(
                    out,
                    "arr_splice({}, {i}, {n}); c1({}, {k}); ",
                    h(*k),
                    op::ARRAY_RESHAPED
                );
            }
            S::Clear(k) => {
                let _ = write!(
                    out,
                    "A[{}].len = 0; c1({}, {k}); ",
                    h(*k),
                    op::ARRAY_RESHAPED
                );
            }
            S::Run(id, args) => {
                let a = self.args(args);
                let _ = write!(out, "L{id}({a}{}); ", self.outers(*id));
            }
            S::Touch(k, full) => {
                let _ = write!(out, "f.c[{k}] = 1; ");
                if *full {
                    let _ = write!(out, "f.u[{k}] = 1; ");
                }
            }
        }
    }

    /// Sort code for array handle `h` by comparator `cmp`.
    fn sort(&mut self, cmp: &E, h: &str) -> String {
        let generic = sort_code(h, &self.e(cmp));
        match crate::sort_keys(cmp) {
            Some(keys) => {
                let plain = !keys.iter().any(|(k, _)| format!("{k:?}").contains("Rank("));
                let keys: Vec<(String, bool)> =
                    keys.iter().map(|(k, desc)| (self.e(k), *desc)).collect();
                keyed_sort_code(h, &keys, &generic, plain)
            }
            None => generic,
        }
    }

    fn locals(&self) -> String {
        if self.temps == 0 {
            String::new()
        } else {
            format!(
                "let {};",
                (0..self.temps)
                    .map(|i| format!("$t{i}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// Stable bottom-up merge sort of array handle `h` with comparator `cmp`
/// inlined (`a` = `d1[o1 + f]`, `b` = `d[o + f]`); one copy per sort site, so
/// the comparator is never a shared, polymorphic call. Same algorithm as the
/// WASM engine: `b` goes first only if `cmp(a, b) > 0`.
fn sort_code(h: &str, cmp: &str) -> String {
    format!(
        "{{ const a = A[{h}], nf = a.nf, n = a.len; if (n > 1) {{ const d = a.d, d1 = d; let idx = new Int32Array(n), tmp = new Int32Array(n); \
for (let i = 0; i < n; i++) idx[i] = i; \
let mv = false; \
for (let wd = 1; wd < n; wd *= 2) {{ for (let lo = 0; lo < n; lo += 2 * wd) {{ const mid = Math.min(lo + wd, n), hi = Math.min(lo + 2 * wd, n); \
if (mid >= hi) {{ for (let q = lo; q < hi; q++) tmp[q] = idx[q]; continue; }} \
{{ const o1 = idx[mid - 1] * nf, o = idx[mid] * nf; if (!(({cmp}) > 0)) {{ for (let q = lo; q < hi; q++) tmp[q] = idx[q]; continue; }} }} \
mv = true; let i = lo, j = mid, k = lo; \
while (i < mid && j < hi) {{ const o1 = idx[i] * nf, o = idx[j] * nf; if (({cmp}) > 0) tmp[k++] = idx[j++]; else tmp[k++] = idx[i++]; }} \
while (i < mid) tmp[k++] = idx[i++]; while (j < hi) tmp[k++] = idx[j++]; }} const t = idx; idx = tmp; tmp = t; }} \
if (mv) permute(a, idx); }} }}"
    )
}

/// Sort by keys read once per record (`keys`: expressions over `d[o + f]`,
/// and whether descending; `+ 0` makes -0 and 0 the same key) and ordered by
/// the runtime's `ksort`; `generic` (the comparator sort) when a key is NaN,
/// where `||` and `>` stop agreeing with key order.
///
/// `plain`: no key is a string's rank, so keys that are not small integers
/// are left to `generic` (see `ksort`).
fn keyed_sort_code(h: &str, keys: &[(String, bool)], generic: &str, plain: bool) -> String {
    let decl: Vec<String> = (0..keys.len())
        .map(|j| format!("K{j} = new Float64Array(n)"))
        .collect();
    let mut fill = String::new();
    for (j, (k, desc)) in keys.iter().enumerate() {
        let _ = write!(
            fill,
            "{{ const v = {k}; if (v !== v) nan = true; K{j}[i] = {} + 0; }} ",
            if *desc { "-v" } else { "v" }
        );
    }
    let list: Vec<String> = (0..keys.len()).map(|j| format!("K{j}")).collect();
    format!(
        "{{ const a = A[{h}], nf = a.nf, n = a.len; if (n > 1) {{ const d = a.d, {}; let nan = false; \
for (let i = 0, o = 0; i < n; i++, o += nf) {{ {fill}}} \
const idx = nan ? undefined : ksort([{}], n, {plain}); if (idx === undefined) {generic} else if (idx) permute(a, idx); }} }}",
        decl.join(", "),
        list.join(", ")
    )
}

fn changed_any(deps: &[u32]) -> String {
    if deps.is_empty() {
        return "0".into();
    }
    deps.iter()
        .map(|k| format!("c[{k}]"))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn func(prog: &Program, sig: &str, pre: &str, build: impl FnOnce(&mut Fx) -> String) -> String {
    let mut fx = Fx {
        temps: 0,
        loops: &prog.loops,
        incr: &prog.incr,
    };
    let body = build(&mut fx);
    format!("  {sig} {{ {pre} {}\n{body}  }}\n", fx.locals())
}

const RUNTIME: &str = r#"
  const A = [null], AF = [];
  let REV = 0;
  function arr_new(nf, n) { const a = { len: n, cap: n, nf, d: new Float64Array(n * nf) }; const h = AF.length ? AF.pop() : A.length; A[h] = a; return h; }
  function arr_free(h) { A[h] = null; AF.push(h); }
  function arr_push(h) {
    const a = A[h];
    if (a.len === a.cap) { const c = a.cap ? a.cap * 2 : 4; const d = new Float64Array(c * a.nf); d.set(a.d.subarray(0, a.len * a.nf)); a.d = d; a.cap = c; }
    const o = a.len * a.nf; a.d.fill(0, o, o + a.nf); a.d[o + a.nf - 1] = ++REV; a.len++; return o;
  }
  function arr_splice(h, i, n) {
    const a = A[h]; i = Math.trunc(i); n = Math.trunc(n);
    if (i < 0) i = Math.max(0, a.len + i);
    if (i > a.len) i = a.len;
    n = Math.max(0, Math.min(n, a.len - i));
    a.d.copyWithin(i * a.nf, (i + n) * a.nf, a.len * a.nf); a.len -= n;
  }
  function ix(h, i, fi) { const a = A[h]; i = Math.trunc(i); return i >= 0 && i < a.len ? a.d[i * a.nf + fi] : 0; }
  function sx(h, i, fi, v) { const a = A[h]; i = Math.trunc(i); if (i >= 0 && i < a.len) { const o = i * a.nf; if (a.d[o + fi] !== v) { a.d[o + fi] = v; a.d[o + a.nf - 1] = ++REV; } } }
  function permute(a, idx) {
    const d = a.d, nf = a.nf, n = idx.length, nd = new Float64Array(a.cap * nf);
    for (let k = 0, w = 0; k < n; k++) { const from = idx[k] * nf; for (let f = 0; f < nf; f++) nd[w++] = d[from + f]; }
    a.d = nd;
  }
  // Stable order of records 0..n-1 by keys K[0], K[1], … (no NaN), null if
  // they are in order already, undefined to leave it to the comparator. Integer keys whose combined range fits 32
  // bits: LSD radix sort of the packed key, 8 bits a pass, passes where every
  // record has the same digit skipped. Otherwise radix sorts on the keys' bits.
  function ksort(K, n, plain) {
    const nk = K.length, K0 = K[0];
    sorted: {
      if (nk === 1) { for (let i = 1; i < n; i++) if (K0[i - 1] > K0[i]) break sorted; }
      else for (let i = 1; i < n; i++) for (let j = 0; j < nk; j++) { const x = K[j][i - 1], y = K[j][i]; if (x < y) break; if (x > y) break sorted; }
      return null;
    }
    let idx = new Int32Array(n), tmp = new Int32Array(n);
    for (let i = 0; i < n; i++) idx[i] = i;
    let span = 1; const lo = [], rg = [];
    for (let j = 0; j < nk && span <= 4294967296; j++) {
      const k = K[j]; let mn = k[0], mx = k[0];
      for (let i = 1; i < n; i++) { const v = k[i]; if (v < mn) mn = v; else if (v > mx) mx = v; }
      for (let i = 0; i < n; i++) if (k[i] !== Math.floor(k[i])) { span = Infinity; break; }
      lo.push(mn); rg.push(mx - mn + 1); span *= mx - mn + 1;
    }
    if (span <= 4294967296) {
      let P = new Uint32Array(n), PT = new Uint32Array(n);
      if (nk === 1) { const m = lo[0]; for (let i = 0; i < n; i++) P[i] = K0[i] - m; }
      else for (let i = 0; i < n; i++) { let p = 0; for (let j = 0; j < nk; j++) p = p * rg[j] + (K[j][i] - lo[j]); P[i] = p; }
      const cnt = new Int32Array(256);
      for (let sh = 0; sh < 32 && 2 ** sh < span; sh += 8) {
        cnt.fill(0);
        for (let i = 0; i < n; i++) cnt[(P[i] >>> sh) & 255]++;
        if (cnt[(P[0] >>> sh) & 255] === n) continue;
        for (let c = 0, s = 0; c < 256; c++) { const t = cnt[c]; cnt[c] = s; s += t; }
        for (let i = 0; i < n; i++) { const v = P[i], q = cnt[(v >>> sh) & 255]++; PT[q] = v; tmp[q] = idx[i]; }
        let t = P; P = PT; PT = t; t = idx; idx = tmp; tmp = t;
      }
      return idx;
    }
    // Numbers read straight from the records compare about as fast as their
    // keys: the comparator's own merge sort does better than 8 radix passes.
    if (plain) return undefined;
    // Any other keys: LSD radix sort on their bits (sign flipped for
    // positives, all bits for negatives, so unsigned order is numeric
    // order), the last key first; one counting pass per key for all 8 bytes.
    let H = new Uint32Array(n), L = new Uint32Array(n), HT = new Uint32Array(n), LT = new Uint32Array(n);
    const cnt = new Int32Array(2048);
    for (let j = nk - 1; j >= 0; j--) {
      const u = new Uint32Array(K[j].buffer, K[j].byteOffset, 2 * n);
      cnt.fill(0);
      for (let i = 0; i < n; i++) {
        const r = idx[i] * 2; let l = u[r], h = u[r + 1];
        if (h & 0x80000000) { h = ~h >>> 0; l = ~l >>> 0; } else h = (h | 0x80000000) >>> 0;
        H[i] = h; L[i] = l;
        cnt[l & 255]++; cnt[256 + ((l >>> 8) & 255)]++; cnt[512 + ((l >>> 16) & 255)]++; cnt[768 + (l >>> 24)]++;
        cnt[1024 + (h & 255)]++; cnt[1280 + ((h >>> 8) & 255)]++; cnt[1536 + ((h >>> 16) & 255)]++; cnt[1792 + (h >>> 24)]++;
      }
      for (let p = 0; p < 8; p++) {
        const b = p * 256, sh = (p & 3) * 8, hw = p >= 4;
        if (cnt[b + (((hw ? H[0] : L[0]) >>> sh) & 255)] === n) continue;
        for (let c = 0, s = 0; c < 256; c++) { const t = cnt[b + c]; cnt[b + c] = s; s += t; }
        if (hw) for (let i = 0; i < n; i++) { const h = H[i], q = cnt[b + ((h >>> sh) & 255)]++; HT[q] = h; LT[q] = L[i]; tmp[q] = idx[i]; }
        else for (let i = 0; i < n; i++) { const l = L[i], q = cnt[b + ((l >>> sh) & 255)]++; HT[q] = H[i]; LT[q] = l; tmp[q] = idx[i]; }
        let t = H; H = HT; HT = t; t = L; L = LT; LT = t; t = idx; idx = tmp; tmp = t;
      }
    }
    return idx;
  }
  function w(f, k, v) { const s = f.s; if (s[k] !== v) { s[k] = v; f.c[k] = 1; } }
  function wa(f, k, v) { const s = f.s; if (s[k] !== v) { if (s[k]) arr_free(s[k]); s[k] = v; f.c[k] = 1; f.u[k] = 1; c1(RESHAPED, k); } }
"#;

/// A JS expression evaluating to an object with the WASM module's exports.
pub fn emit(prog: &Program) -> String {
    let n = prog.n;
    let mut j = String::from("(() => {\n");
    let _ = writeln!(j, "  const N = {n};");
    // Same layout as the WASM module's memory: command lane, then number lane.
    let (cw, nb, ne) = (CMD_AREA / 4, CMD_AREA / 8, (CMD_AREA + NUM_AREA) / 8);
    let h0 = HEADER / 4;
    let _ = writeln!(
        j,
        "  const buf = new ArrayBuffer({}), U = new Uint32Array(buf), F = new Float64Array(buf);",
        CMD_AREA + NUM_AREA
    );
    let _ = writeln!(j, "  U[0] = {MAGIC}; U[1] = {FORMAT_VERSION};");
    let _ = writeln!(j, "  let cmd = {h0}, num = {nb}, rk = new Int32Array(0);");
    let _ = writeln!(j, "  const frames = [], freeList = [];");
    let _ = writeln!(
        j,
        "  function c1(h, a) {{ if (cmd <= {}) {{ U[cmd] = h; U[cmd + 1] = a; cmd += 2; }} }}",
        cw - 2
    );
    let _ = writeln!(j, "  function c2(h, a, b) {{ if (cmd <= {}) {{ U[cmd] = h; U[cmd + 1] = a; U[cmd + 2] = b; cmd += 3; }} }}", cw - 3);
    let _ = writeln!(j, "  function c3(h, a, b, c) {{ if (cmd <= {}) {{ U[cmd] = h; U[cmd + 1] = a; U[cmd + 2] = b; U[cmd + 3] = c; cmd += 4; }} }}", cw - 4);
    let _ = writeln!(j, "  function cn(h, a, v) {{ if (cmd <= {} && num < {ne}) {{ U[cmd] = h; U[cmd + 1] = a; U[cmd + 2] = num - {nb}; F[num++] = v; cmd += 3; }} }}", cw - 3);
    let _ = writeln!(j, "  function c2n(h, a, b, v) {{ if (cmd <= {} && num < {ne}) {{ U[cmd] = h; U[cmd + 1] = a; U[cmd + 2] = b; U[cmd + 3] = num - {nb}; F[num++] = v; cmd += 4; }} }}", cw - 4);
    j.push_str(&RUNTIME.replace("RESHAPED", &op::ARRAY_RESHAPED.to_string()));

    for (id, l) in prog.loops.iter().enumerate() {
        let mut params: String = (0..l.nargs).map(|i| format!(", l{i}")).collect();
        for j in 1..=l.outers {
            params.push_str(&format!(", d{j}, o{j}"));
        }
        j.push_str(&func(prog, &format!("function L{id}(f{params})"), &format!("const s = f.s, a = A[s[{}]], d = a.d, nf = a.nf, end = a.len * nf; let r = 0, j = 0;", l.slot), |fx| {
            let preds = if l.preds.is_empty() {
                "true".to_string()
            } else {
                l.preds.iter().map(|p| format!("{} !== 0", fx.e(p))).collect::<Vec<_>>().join(" && ")
            };
            let (init, body, finish) = match &l.kind {
                LoopKind::Count => (String::new(), "r++;".to_string(), String::new()),
                LoopKind::Some(q) => (String::new(), format!("if ({} !== 0) {{ r = 1; break; }}", fx.e(q)), String::new()),
                LoopKind::Every(q) => ("r = 1;".into(), format!("if ({} === 0) {{ r = 0; break; }}", fx.e(q)), String::new()),
                LoopKind::FindIndex(q) => ("r = -1;".into(), format!("if ({} !== 0) {{ r = j; break; }} j++;", fx.e(q)), String::new()),
                LoopKind::Reduce { init, body } => (format!("r = {};", fx.e(init)), format!("r = {};", fx.e(body)), String::new()),
                LoopKind::FilterNew => (
                    format!("const nh = arr_new({}, 0);", l.nf),
                    "const q = arr_push(nh); A[nh].d.set(d.subarray(o, o + nf), q);".into(),
                    "r = nh;".into(),
                ),
                LoopKind::MapNew { fields, out_nf } => {
                    let mut body = "const q = arr_push(nh); const dd = A[nh].d;".to_string();
                    for (i, f) in fields.iter().enumerate() {
                        let v = fx.e(f);
                        let _ = write!(body, " dd[q + {i}] = {v};");
                    }
                    (format!("const nh = arr_new({out_nf}, 0);"), body, "r = nh;".into())
                }
                LoopKind::SortNew(cmp) => (
                    format!("const nh = arr_new({}, 0);", l.nf),
                    "const q = arr_push(nh); A[nh].d.set(d.subarray(o, o + nf), q);".into(),
                    format!("{} r = nh;", fx.sort(cmp, "nh")),
                ),
                LoopKind::SortInPlace(cmp) => {
                    (String::new(), String::new(), format!("{} c1({}, {});", fx.sort(cmp, &format!("s[{}]", l.slot)), op::ARRAY_RESHAPED, l.slot))
                }
                LoopKind::Compact => (
                    "let wo = 0;".into(),
                    "if (wo !== o) d.copyWithin(wo, o, o + nf); wo += nf;".into(),
                    format!("a.len = wo / nf; c1({}, {});", op::ARRAY_RESHAPED, l.slot),
                ),
            };
            format!("    {init}\n    for (let o = 0; o < end; o += nf) {{ if ({preds}) {{ {body} }} }}\n    {finish}\n    return r;\n")
        }));
    }

    j.push_str(&func(
        prog,
        "function propagate(f)",
        "const s = f.s, c = f.c;",
        |fx| {
            let mut b = String::new();
            for (k, e, deps, arr) in &prog.deriveds {
                if !deps.is_empty() {
                    let v = fx.e(e);
                    let wf = if *arr { "wa" } else { "w" };
                    // Delta-maintained: only a reshaped source needs a full pass.
                    let test = match prog.incr.iter().find(|x| x.d == *k) {
                        Some(x) => format!("f.u[{}]", x.src),
                        None => changed_any(deps),
                    };
                    let _ = writeln!(b, "    if ({test}) {wf}(f, {k}, {v});");
                }
            }
            b
        },
    ));
    j.push_str(&func(
        prog,
        "function bindings(f, all)",
        "const s = f.s, c = f.c;",
        |fx| {
            let mut b = String::new();
            for (node, op, name, e, deps) in &prog.bindings {
                let v = fx.e(e);
                let cmd = match *op {
                    op::SET_TEXT => format!("c2({op}, {node}, {v})"),
                    op::SET_TEXT_BOOL => format!("c2({op}, {node}, +({v}) !== 0 ? 1 : 0)"),
                    op::SET_ATTR => format!("c3({op}, {node}, {name}, {v})"),
                    op::SET_ATTR_BOOL => format!("c3({op}, {node}, {name}, +({v}) !== 0 ? 1 : 0)"),
                    op::SET_ATTR_NUM => format!("c2n({op}, {node}, {name}, {v})"),
                    _ => format!("cn({op}, {node}, {v})"),
                };
                let _ = writeln!(b, "    if (all | {}) {cmd};", changed_any(deps));
            }
            b
        },
    ));
    let _ = writeln!(
        j,
        "  function commit(f) {{ propagate(f); bindings(f, 0); const c = f.c; for (let k = 0; k < N; k++) if (c[k]) c1({}, k); c.fill(0); f.u.fill(0); }}",
        op::NOTIFY
    );

    let free_arrays: String = prog
        .array_slots
        .iter()
        .map(|k| format!("if (f.s[{k}]) arr_free(f.s[{k}]); "))
        .collect();
    // The same calls as a module's exports, under the same short names (`crate::EXPORTS`).
    let x = |name: &str| export_name(name);
    let _ = writeln!(j, "  return {{\n    {}: {{ buffer: buf }},", x("memory"));
    let _ = write!(j, "    {}", x("alloc"));
    j.push_str("() { const p = freeList.length ? freeList.pop() : frames.length; frames[p] = { s: new Float64Array(N), c: new Uint8Array(N), u: new Uint8Array(N) }; return p; },\n");
    let _ = writeln!(
        j,
        "    {}(p) {{ const f = frames[p]; {free_arrays}frames[p] = null; freeList.push(p); }},",
        x("free")
    );
    j.push_str(&func(
        prog,
        &format!("  {}(p)", x("init")),
        "const f = frames[p], s = f.s;",
        |fx| {
            let mut b = String::new();
            for init in &prog.inits {
                match init {
                    Init::Scalar(k, e) => {
                        let _ = writeln!(b, "      s[{k}] = {};", fx.e(e));
                    }
                    Init::Array(k, nf, rows) => {
                        let _ = writeln!(b, "      s[{k}] = arr_new({nf}, 0);");
                        for row in rows {
                            let vs: Vec<String> = row.iter().map(|v| fx.e(v)).collect();
                            let _ = writeln!(
                                b,
                                "      {{ const q = arr_push(s[{k}]); A[s[{k}]].d.set([{}], q); }}",
                                vs.join(", ")
                            );
                        }
                    }
                }
            }
            for (k, e, _, _) in &prog.deriveds {
                let _ = writeln!(b, "      s[{k}] = {};", fx.e(e));
            }
            b
        },
    ));
    let _ = writeln!(
        j,
        "  ,\n    {}(p) {{ bindings(frames[p], 1); }},",
        x("render")
    );
    let _ = writeln!(
        j,
        "    {}(p, k, v) {{ const f = frames[p]; w(f, k, v); commit(f); }},",
        x("set")
    );
    let _ = writeln!(
        j,
        "    {}(p, k, h) {{ const f = frames[p]; wa(f, k, h); commit(f); }},",
        x("set_arr")
    );
    let _ = writeln!(j, "    {}(p, k) {{ return frames[p].s[k]; }},", x("get"));
    let _ = writeln!(
        j,
        "    {}: arr_new, {}(h) {{ return A[h].len; }}, arr_view(h) {{ const a = A[h]; return a.d.subarray(0, a.len * a.nf); }},",
        x("arr_new"),
        x("arr_len")
    );
    if prog.ranks != 0 {
        let _ = writeln!(j, "    {}() {{ return {}; }},", x("rank_kinds"), prog.ranks);
        let _ = writeln!(
            j,
            "    {}(n) {{ if (rk.length < n * 2) rk = new Int32Array(n * 4 + 128); return rk; }},",
            x("rank_table")
        );
    }
    let _ = writeln!(j, "    {}() {{ return cmd - {h0}; }},", x("cmd_len"));
    let _ = writeln!(j, "    {}() {{ cmd = {h0}; num = {nb}; }},", x("clear"));
    for (i, hd) in prog.handlers.iter().enumerate() {
        let params: String = (0..hd.nparams).map(|x| format!(", l{x}")).collect();
        let locals = if hd.nlocals > hd.nparams {
            format!(
                "let {};",
                (hd.nparams..hd.nlocals)
                    .map(|x| format!("l{x}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        j.push_str(&func(
            prog,
            &format!("  {}(p{params})", x(&format!("h{i}"))),
            &format!("const f = frames[p], s = f.s; {locals}"),
            |fx| {
                let mut b = String::from("      ");
                hd.body.iter().for_each(|s| fx.s(s, &mut b));
                b.push_str("commit(f);\n");
                b
            },
        ));
        j.push_str("  ,\n");
    }
    j.push_str("  };\n})()");
    j
}
