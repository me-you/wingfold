//! Program → WebAssembly text.
//!
//! Memory: [0, 64K) command lane · [64K, 96K) number lane · 128 bytes of
//! free-list heads by size class · heap (frames, array headers, array data)
//! after that.
//! Array header (16 bytes): len, cap, data pointer, record size.

use std::fmt::Write as _;

use crate::tree::*;
use crate::{
    export_name, op, Agg, Incr, Init, Program, CMD_AREA, FORMAT_VERSION, HEADER, MAGIC, NUM_AREA,
};

const BUCKETS: u32 = CMD_AREA + NUM_AREA;
const HEAP: u32 = BUCKETS + 128;

struct Fx<'l> {
    temps: u32,
    n: u32,
    loops: &'l [LoopFn],
    /// (derived slot, source array slot, one record's contribution)
    incr: &'l [Incr],
    /// Lists the module builds: (array slot, offset of the list's state).
    lists: Vec<(u32, u32)>,
}

/// `(export "…")` under the short name of export `name` (see `crate::EXPORTS`).
fn ex(name: &str) -> String {
    format!("(export \"{}\")", export_name(name))
}

fn handle(k: u32) -> String {
    format!(
        "(i32.trunc_sat_f64_u (f64.load offset={} (local.get $p)))",
        k * 8
    )
}

thread_local! {
    /// The module builds lists: a reshaped array also flags its rows for them.
    static LISTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn reshaped(k: u32) -> String {
    let shape = if LISTS.with(|l| l.get()) {
        format!(" (call $shape (local.get $p) (i32.const {k}))")
    } else {
        String::new()
    };
    format!(
        "(call $c1 (i32.const {}) (i32.const {k})){shape}",
        op::ARRAY_RESHAPED
    )
}

fn to_i32(x: &str) -> String {
    format!("(i32.trunc_sat_f64_s {x})")
}

impl Fx<'_> {
    fn temp(&mut self) -> String {
        self.temps += 1;
        format!("$t{}", self.temps - 1)
    }

    fn args(&mut self, args: &[E]) -> String {
        args.iter().map(|a| self.e(a)).collect::<Vec<_>>().join(" ")
    }

    fn e(&mut self, e: &E) -> String {
        match e {
            E::Num(v) => format!("(f64.const {v:?})"),
            E::Str(id) => format!("(f64.const {id})"),
            E::Load(k) => format!("(f64.load offset={} (local.get $p))", k * 8),
            E::Local(n) => format!("(local.get $l{n})"),
            E::Field(0, fi) => format!("(f64.load offset={} (local.get $o))", fi * 8),
            E::Field(d, fi) => format!("(f64.load offset={} (local.get $e{d}))", fi * 8),
            E::Acc => "(local.get $r)".into(),
            E::Loop(id, args) => {
                // Pass this loop's element and its outer elements on as the callee's outer elements.
                let outers: String = (0..self.loops[*id as usize].outers)
                    .map(|j| if j == 0 { " (local.get $o)".to_string() } else { format!(" (local.get $e{j})") })
                    .collect();
                format!("(call $L{id} (local.get $p) {}{outers})", self.args(args))
            }
            E::Len(k) => format!("(f64.convert_i32_u (i32.load {}))", handle(*k)),
            E::IndexField(k, i, fi) => {
                let i = self.e(i);
                format!("(call $ix {} {} (i32.const {fi}))", handle(*k), to_i32(&i))
            }
            E::Neg(x) => format!("(f64.neg {})", self.e(x)),
            E::Not(x) => format!("(f64.convert_i32_u (f64.eq {} (f64.const 0)))", self.e(x)),
            E::Arith(op, a, b) => {
                let (a, b) = (self.e(a), self.e(b));
                match op {
                    Arith::Add => format!("(f64.add {a} {b})"),
                    Arith::Sub => format!("(f64.sub {a} {b})"),
                    Arith::Mul => format!("(f64.mul {a} {b})"),
                    Arith::Div => format!("(f64.div {a} {b})"),
                    Arith::Rem => {
                        let (ta, tb) = (self.temp(), self.temp());
                        format!("(f64.sub (local.tee {ta} {a}) (f64.mul (local.tee {tb} {b}) (f64.trunc (f64.div (local.get {ta}) (local.get {tb})))))")
                    }
                }
            }
            E::Cmp(op, a, b) => {
                let o = match op {
                    Cmp::Eq => "eq",
                    Cmp::Ne => "ne",
                    Cmp::Lt => "lt",
                    Cmp::Le => "le",
                    Cmp::Gt => "gt",
                    Cmp::Ge => "ge",
                };
                format!("(f64.convert_i32_u (f64.{o} {} {}))", self.e(a), self.e(b))
            }
            E::And(a, b) | E::Or(a, b) => {
                let t = self.temp();
                let (a, b) = (self.e(a), self.e(b));
                let test = format!("(f64.ne (local.tee {t} {a}) (f64.const 0))");
                if matches!(e, E::And(..)) {
                    format!("(if (result f64) {test} (then {b}) (else (local.get {t})))")
                } else {
                    format!("(if (result f64) {test} (then (local.get {t})) (else {b}))")
                }
            }
            E::Cond(t, a, b) => {
                format!("(if (result f64) (f64.ne {} (f64.const 0)) (then {}) (else {}))", self.e(t), self.e(a), self.e(b))
            }
            E::Math(m, x) => {
                let x = self.e(x);
                match m {
                    Math1::Abs => format!("(f64.abs {x})"),
                    Math1::Floor => format!("(f64.floor {x})"),
                    Math1::Ceil => format!("(f64.ceil {x})"),
                    Math1::Trunc => format!("(f64.trunc {x})"),
                    Math1::Sqrt => format!("(f64.sqrt {x})"),
                    Math1::Round => format!("(f64.floor (f64.add {x} (f64.const 0.5)))"),
                }
            }
            E::Min(xs) | E::Max(xs) => {
                let o = if matches!(e, E::Min(_)) { "min" } else { "max" };
                let mut it = xs.iter();
                let mut acc = self.e(it.next().unwrap());
                for x in it {
                    acc = format!("(f64.{o} {acc} {})", self.e(x));
                }
                acc
            }
            E::ToInt(x) => format!("(f64.trunc {})", self.e(x)),
            E::ToBool(x) => format!("(f64.convert_i32_u (f64.ne {} (f64.const 0)))", self.e(x)),
            // Rank table: two i32 per string id (code-unit order, locale order).
            E::Rank(kind, x) => format!(
                "(f64.convert_i32_s (i32.load offset={} (i32.add (global.get $rk) (i32.shl (i32.trunc_sat_f64_u {}) (i32.const 3)))))",
                *kind as u32 * 4,
                self.e(x)
            ),
        }
    }

    fn s(&mut self, s: &S, out: &mut String) {
        match s {
            S::Write(k, e) => {
                let v = self.e(e);
                let _ = write!(out, "(call $write (local.get $p) (i32.const {k}) {v})");
            }
            S::If(t, a, b) => {
                let t = self.e(t);
                let mut then = String::new();
                a.iter().for_each(|x| self.s(x, &mut then));
                let mut els = String::new();
                b.iter().for_each(|x| self.s(x, &mut els));
                let _ = write!(
                    out,
                    "(if (f64.ne {t} (f64.const 0)) (then {then}) (else {els}))"
                );
            }
            S::Propagate => out.push_str("(call $propagate (local.get $p))"),
            S::Local(n, e) => {
                let v = self.e(e);
                let _ = write!(out, "(local.set $l{n} {v})");
            }
            S::Push(k, vals) => {
                // Arguments are evaluated before the push, as in JS.
                let temps: Vec<String> = vals.iter().map(|_| self.temp()).collect();
                for (t, v) in temps.iter().zip(vals) {
                    let v = self.e(v);
                    let _ = write!(out, "(local.set {t} {v})");
                }
                let _ = write!(out, "(local.set $q (call $arr_push {}))", handle(*k));
                for (i, t) in temps.iter().enumerate() {
                    let _ = write!(
                        out,
                        "(f64.store offset={} (local.get $q) (local.get {t}))",
                        i * 8
                    );
                }
                // A new record adds its contribution to counts and sums.
                let incr: Vec<Incr> = self.incr.iter().filter(|x| x.src == *k).cloned().collect();
                if !incr.is_empty() {
                    out.push_str("(local.set $o (local.get $q))");
                    for x in incr {
                        let (d, c) = (x.d, self.e(&x.c));
                        let f = match x.agg {
                            Agg::Sum => "f64.add",
                            Agg::Max => "f64.max",
                            Agg::Min => "f64.min",
                        };
                        let _ = write!(out, "(call $write (local.get $p) (i32.const {d}) ({f} (f64.load offset={} (local.get $p)) {c}))", d * 8);
                    }
                }
                out.push_str(&reshaped(*k));
            }
            S::SetField(k, i, fi, v) => {
                let t = self.temp();
                let i = self.e(i);
                let v = self.e(v);
                let _ = write!(out, "(local.set {t} (f64.trunc {i}))");
                // Aggregates over this array: remember the record's old contribution …
                let incr: Vec<Incr> = self.incr.iter().filter(|x| x.src == *k).cloned().collect();
                let mut olds = Vec::new();
                if !incr.is_empty() {
                    let _ = write!(
                        out,
                        "(local.set $o (call $rowptr {} {}))",
                        handle(*k),
                        to_i32(&format!("(local.get {t})"))
                    );
                    let mut save = String::new();
                    for x in &incr {
                        let old = self.temp();
                        let c = self.e(&x.c);
                        let _ = write!(save, "(local.set {old} {c})");
                        olds.push(old);
                    }
                    let _ = write!(out, "(if (local.get $o) (then {save}))");
                }
                let _ = write!(
                    out,
                    "(call $sx {} {} (i32.const {fi}) {v})",
                    handle(*k),
                    to_i32(&format!("(local.get {t})"))
                );
                // Lists showing this array: the row to write.
                for &(_, so) in self.lists.iter().filter(|(slot, _)| slot == k) {
                    let _ = write!(
                        out,
                        " (call $dirty (local.get $p) (i32.const {so}) {})",
                        to_i32(&format!("(local.get {t})"))
                    );
                }
                // … and add the difference once the record is written.
                if !incr.is_empty() {
                    let mut apply = String::new();
                    for (x, old) in incr.iter().zip(&olds) {
                        let (d, c) = (x.d, self.e(&x.c));
                        let cur = format!("(f64.load offset={} (local.get $p))", d * 8);
                        let full = format!(
                            "(i32.store8 offset={} (local.get $p) (i32.const 1))",
                            self.n * 9 + k
                        );
                        match x.agg {
                            Agg::Sum => {
                                let _ = write!(apply, "(call $write (local.get $p) (i32.const {d}) (f64.add {cur} (f64.sub {c} (local.get {old}))))");
                            }
                            Agg::Max | Agg::Min => {
                                // A new extreme is kept; losing the old one needs a full pass (NaN too).
                                let (keep, beyond) = if x.agg == Agg::Max {
                                    ("ge", "lt")
                                } else {
                                    ("le", "gt")
                                };
                                let nv = self.temp();
                                let _ = write!(
                                    apply,
                                    "(local.set {nv} {c}) (if (f64.{keep} (local.get {nv}) {cur}) (then (call $write (local.get $p) (i32.const {d}) (local.get {nv}))) (else (if (i32.or (i32.eqz (f64.{beyond} (local.get {nv}) {cur})) (i32.eqz (f64.{beyond} (local.get {old}) {cur}))) (then {full}))))"
                                );
                            }
                        }
                    }
                    let _ = write!(out, "(if (local.get $o) (then {apply}))");
                }
                let _ = write!(
                    out,
                    "(call $cn (i32.const {}) (i32.const {k}) (local.get {t}))",
                    op::ROW_CHANGED
                );
            }
            S::Splice(k, i, n) => {
                let (i, n) = (self.e(i), self.e(n));
                let _ = write!(
                    out,
                    "(call $arr_splice {} {} {}) {}",
                    handle(*k),
                    to_i32(&i),
                    to_i32(&n),
                    reshaped(*k)
                );
            }
            S::Clear(k) => {
                let _ = write!(
                    out,
                    "(i32.store {} (i32.const 0)) {}",
                    handle(*k),
                    reshaped(*k)
                );
            }
            S::Run(id, args) => {
                let a = self.args(args);
                // Run is only used for in-place compaction of the loop's slot.
                let _ = write!(out, "(drop (call $L{id} (local.get $p) {a}))");
            }
            S::Touch(k, full) => {
                let _ = write!(
                    out,
                    "(i32.store8 offset={} (local.get $p) (i32.const 1))",
                    self.n * 8 + k
                );
                if *full {
                    let _ = write!(
                        out,
                        "(i32.store8 offset={} (local.get $p) (i32.const 1))",
                        self.n * 9 + k
                    );
                }
            }
        }
    }

    /// Sort code for array handle local `x` by comparator `cmp`.
    fn sort(&mut self, cmp: &E, x: &str) -> String {
        let generic = sort_code(x, &self.e(cmp));
        match crate::sort_keys(cmp) {
            Some(keys) => {
                let keys: Vec<(String, bool)> =
                    keys.iter().map(|(k, desc)| (self.e(k), *desc)).collect();
                keyed_sort_code(x, &keys, &generic)
            }
            None => generic,
        }
    }

    fn changed_any(&self, deps: &[u32]) -> String {
        let mut it = deps
            .iter()
            .map(|k| format!("(i32.load8_u offset={} (local.get $p))", self.n * 8 + k));
        let first = it.next().unwrap_or_else(|| "(i32.const 0)".into());
        it.fold(first, |acc, x| format!("(i32.or {acc} {x})"))
    }

    fn locals(&self) -> String {
        (0..self.temps)
            .map(|i| format!("(local $t{i} f64)"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// One function: header, extra locals, then a body built with a fresh temp counter.
fn func(
    n: u32,
    prog: &Program,
    header: &str,
    extra: &str,
    build: impl FnOnce(&mut Fx) -> String,
) -> String {
    let each_at = n * 11 + 8 * prog.ifs.len() as u32;
    let mut fx = Fx {
        temps: 0,
        n,
        loops: &prog.loops,
        incr: &prog.incr,
        lists: prog
            .eachs
            .iter()
            .enumerate()
            .map(|(s, e)| (e.slot, each_at + 24 * s as u32))
            .collect(),
    };
    let body = build(&mut fx);
    format!("  (func {header} {extra} {}\n{body}  )\n", fx.locals())
}

fn write_value(k: u32, is_arr: bool, v: &str) -> String {
    let f = if is_arr { "$write_arr" } else { "$write" };
    format!("(call {f} (local.get $p) (i32.const {k}) {v})")
}

const SORT_LOCALS: &str = " (local $n i32) (local $idx i32) (local $tmp i32) (local $wd i32) (local $lo i32) (local $mid i32) (local $hi i32) (local $i i32) (local $jj i32) (local $kk i32) (local $sd i32) (local $sr i32) (local $nd i32) (local $e1 i32) (local $sw i32) (local $mv i32) (local $kb i32) (local $kv f64) (local $nan i32)";

/// Stable bottom-up merge sort of array `X` by comparator `cmp` (sees `a` at
/// `$e1`, `b` at `$o`; `b` goes first only if `cmp(a, b) > 0`, as in JS).
fn sort_code(x: &str, cmp: &str) -> String {
    let at = |arr: &str, i: &str| {
        format!("(i32.load (i32.add (local.get {arr}) (i32.shl (local.get {i}) (i32.const 2))))")
    };
    let put = |arr: &str, i: &str, v: &str| {
        format!(
            "(i32.store (i32.add (local.get {arr}) (i32.shl (local.get {i}) (i32.const 2))) {v})"
        )
    };
    let inc = |v: &str| format!("(local.set {v} (i32.add (local.get {v}) (i32.const 1)))");
    let rec = |i: &str| {
        format!(
            "(i32.add (local.get $sd) (i32.mul {} (local.get $sr)))",
            at("$idx", i)
        )
    };
    format!(
        r#"(local.set $n (i32.load (local.get {x})))
    (if (i32.ge_u (local.get $n) (i32.const 2)) (then
      (local.set $sr (i32.load offset=12 (local.get {x})))
      (local.set $sd (i32.load offset=8 (local.get {x})))
      (local.set $idx (call $malloc (i32.shl (local.get $n) (i32.const 2))))
      (local.set $tmp (call $malloc (i32.shl (local.get $n) (i32.const 2))))
      (local.set $i (i32.const 0))
      (block $b0 (loop $l0 (br_if $b0 (i32.ge_u (local.get $i) (local.get $n))) {put_i} {inc_i} (br $l0)))
      (local.set $wd (i32.const 1))
      (local.set $mv (i32.const 0))
      (block $b1 (loop $l1
        (br_if $b1 (i32.ge_u (local.get $wd) (local.get $n)))
        (local.set $lo (i32.const 0))
        (block $b2 (loop $l2
          (br_if $b2 (i32.ge_u (local.get $lo) (local.get $n)))
          (local.set $mid (select (i32.add (local.get $lo) (local.get $wd)) (local.get $n) (i32.lt_u (i32.add (local.get $lo) (local.get $wd)) (local.get $n))))
          (local.set $hi (select (i32.add (local.get $lo) (i32.shl (local.get $wd) (i32.const 1))) (local.get $n) (i32.lt_u (i32.add (local.get $lo) (i32.shl (local.get $wd) (i32.const 1))) (local.get $n))))
          ;; Runs already in order (last of the left ≤ first of the right): copy them as they are.
          (if (i32.lt_u (local.get $mid) (local.get $hi)) (then
            (local.set $e1 {rec_last})
            (local.set $o {rec_mid})))
          (if (i32.and (i32.lt_u (local.get $mid) (local.get $hi)) (f64.gt {cmp} (f64.const 0)))
            (then
          (local.set $mv (i32.const 1))
          (local.set $i (local.get $lo)) (local.set $jj (local.get $mid)) (local.set $kk (local.get $lo))
          (block $b3 (loop $l3
            (br_if $b3 (i32.eqz (i32.and (i32.lt_u (local.get $i) (local.get $mid)) (i32.lt_u (local.get $jj) (local.get $hi)))))
            (local.set $e1 {rec_i})
            (local.set $o {rec_j})
            (if (f64.gt {cmp} (f64.const 0))
              (then {take_j} {inc_j})
              (else {take_i} {inc_i}))
            {inc_k}
            (br $l3)))
          (block $b4 (loop $l4 (br_if $b4 (i32.ge_u (local.get $i) (local.get $mid))) {take_i} {inc_i} {inc_k} (br $l4)))
          (block $b5 (loop $l5 (br_if $b5 (i32.ge_u (local.get $jj) (local.get $hi))) {take_j} {inc_j} {inc_k} (br $l5))))
            (else
          (memory.copy (i32.add (local.get $tmp) (i32.shl (local.get $lo) (i32.const 2))) (i32.add (local.get $idx) (i32.shl (local.get $lo) (i32.const 2))) (i32.shl (i32.sub (local.get $hi) (local.get $lo)) (i32.const 2)))))
          (local.set $lo (local.get $hi))
          (br $l2)))
        (local.set $sw (local.get $idx)) (local.set $idx (local.get $tmp)) (local.set $tmp (local.get $sw))
        (local.set $wd (i32.shl (local.get $wd) (i32.const 1)))
        (br $l1)))
      (if (local.get $mv) (then
      (local.set $nd (call $malloc (i32.mul (local.get $n) (local.get $sr))))
      (local.set $kk (i32.const 0))
      (block $b6 (loop $l6
        (br_if $b6 (i32.ge_u (local.get $kk) (local.get $n)))
        (memory.copy (i32.add (local.get $nd) (i32.mul (local.get $kk) (local.get $sr))) {rec_k} (local.get $sr))
        {inc_k}
        (br $l6)))
      (call $mfree (local.get $sd) (i32.mul (i32.load offset=4 (local.get {x})) (local.get $sr)))
      (i32.store offset=8 (local.get {x}) (local.get $nd))
      (i32.store offset=4 (local.get {x}) (local.get $n))))
      (call $mfree (local.get $idx) (i32.shl (local.get $n) (i32.const 2)))
      (call $mfree (local.get $tmp) (i32.shl (local.get $n) (i32.const 2)))))"#,
        put_i = put("$idx", "$i", "(local.get $i)"),
        inc_i = inc("$i"),
        inc_j = inc("$jj"),
        inc_k = inc("$kk"),
        rec_i = rec("$i"),
        rec_j = rec("$jj"),
        rec_k = rec("$kk"),
        rec_last = "(i32.add (local.get $sd) (i32.mul (i32.load (i32.add (local.get $idx) (i32.shl (i32.sub (local.get $mid) (i32.const 1)) (i32.const 2)))) (local.get $sr)))",
        rec_mid = rec("$mid"),
        take_i = put("$tmp", "$kk", &at("$idx", "$i")),
        take_j = put("$tmp", "$kk", &at("$idx", "$jj")),
    )
}

/// Keyed sorting, shared by every sort site whose comparator orders by keys.
/// Keys: `nk` arrays of `n` f64 at `$k`, `$k + n*8`, …, no NaN.
const KSORT: &str = r#"
  (func $kgt (param $k i32) (param $nk i32) (param $n i32) (param $x i32) (param $y i32) (result i32) (local $j i32) (local $a f64) (local $b f64)
    (block $d (loop $l
      (br_if $d (i32.ge_u (local.get $j) (local.get $nk)))
      (local.set $a (f64.load (i32.add (local.get $k) (i32.shl (local.get $x) (i32.const 3)))))
      (local.set $b (f64.load (i32.add (local.get $k) (i32.shl (local.get $y) (i32.const 3)))))
      (if (f64.gt (local.get $a) (local.get $b)) (then (return (i32.const 1))))
      (if (f64.lt (local.get $a) (local.get $b)) (then (return (i32.const 0))))
      (local.set $k (i32.add (local.get $k) (i32.shl (local.get $n) (i32.const 3))))
      (local.set $j (i32.add (local.get $j) (i32.const 1)))
      (br $l)))
    (i32.const 0))
  ;; Records in key order: a new index list (to free, n*4 bytes), or 0 if they
  ;; are in order already. Integer keys whose combined range fits 32 bits: LSD
  ;; radix sort of the packed key, 8 bits a pass, passes where every record has
  ;; the same digit skipped. Otherwise radix sorts on the keys' bits.
  (func $ksort (param $k i32) (param $nk i32) (param $n i32) (result i32)
    (local $i i32) (local $j i32) (local $p i32) (local $v f64) (local $mn f64) (local $mx f64) (local $span f64) (local $acc f64)
    (local $sc i32) (local $P i32) (local $PT i32) (local $idx i32) (local $tmp i32) (local $cnt i32) (local $sh i32)
    (local $u i32) (local $c i32) (local $s i32) (local $t i32) (local $sz i32)
    (local $B i32) (local $BT i32) (local $x i64) (local $y i64)
    (block $unsorted
      (local.set $i (i32.const 1))
      (loop $l
        (if (i32.lt_u (local.get $i) (local.get $n)) (then
          (br_if $unsorted (call $kgt (local.get $k) (local.get $nk) (local.get $n) (i32.sub (local.get $i) (i32.const 1)) (local.get $i)))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $l))))
      (return (i32.const 0)))
    (local.set $sz (i32.shl (local.get $n) (i32.const 2)))
    (local.set $idx (call $malloc (local.get $sz)))
    (local.set $tmp (call $malloc (local.get $sz)))
    (local.set $i (i32.const 0))
    (block $d0 (loop $l0
      (br_if $d0 (i32.ge_u (local.get $i) (local.get $n)))
      (i32.store (i32.add (local.get $idx) (i32.shl (local.get $i) (i32.const 2))) (local.get $i))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $l0)))
    ;; Per key: least value at $sc + j*8, range at $sc + 32 + j*8.
    (local.set $sc (call $malloc (i32.const 64)))
    (local.set $span (f64.const 1))
    (local.set $p (local.get $k))
    (block $d1 (loop $l1
      (br_if $d1 (i32.ge_u (local.get $j) (local.get $nk)))
      (local.set $mn (f64.load (local.get $p)))
      (local.set $mx (local.get $mn))
      (local.set $i (i32.const 0))
      (block $d2 (loop $l2
        (br_if $d2 (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $v (f64.load (i32.add (local.get $p) (i32.shl (local.get $i) (i32.const 3)))))
        (local.set $mn (f64.min (local.get $mn) (local.get $v)))
        (local.set $mx (f64.max (local.get $mx) (local.get $v)))
        (if (f64.ne (local.get $v) (f64.floor (local.get $v))) (then (local.set $span (f64.const inf))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l2)))
      (f64.store (i32.add (local.get $sc) (i32.shl (local.get $j) (i32.const 3))) (local.get $mn))
      (f64.store offset=32 (i32.add (local.get $sc) (i32.shl (local.get $j) (i32.const 3))) (f64.add (f64.sub (local.get $mx) (local.get $mn)) (f64.const 1)))
      (local.set $span (f64.mul (local.get $span) (f64.add (f64.sub (local.get $mx) (local.get $mn)) (f64.const 1))))
      (local.set $p (i32.add (local.get $p) (i32.shl (local.get $n) (i32.const 3))))
      (local.set $j (i32.add (local.get $j) (i32.const 1)))
      (br $l1)))
    (if (f64.le (local.get $span) (f64.const 4294967296)) (then
      (local.set $P (call $malloc (local.get $sz)))
      (local.set $PT (call $malloc (local.get $sz)))
      (local.set $cnt (call $malloc (i32.const 1024)))
      (local.set $i (i32.const 0))
      (block $d3 (loop $l3
        (br_if $d3 (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $acc (f64.const 0))
        (local.set $p (i32.add (local.get $k) (i32.shl (local.get $i) (i32.const 3))))
        (local.set $j (i32.const 0))
        (block $d4 (loop $l4
          (br_if $d4 (i32.ge_u (local.get $j) (local.get $nk)))
          (local.set $acc (f64.add
            (f64.mul (local.get $acc) (f64.load offset=32 (i32.add (local.get $sc) (i32.shl (local.get $j) (i32.const 3)))))
            (f64.sub (f64.load (local.get $p)) (f64.load (i32.add (local.get $sc) (i32.shl (local.get $j) (i32.const 3)))))))
          (local.set $p (i32.add (local.get $p) (i32.shl (local.get $n) (i32.const 3))))
          (local.set $j (i32.add (local.get $j) (i32.const 1)))
          (br $l4)))
        (i32.store (i32.add (local.get $P) (i32.shl (local.get $i) (i32.const 2))) (i32.trunc_sat_f64_u (local.get $acc)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l3)))
      (local.set $sh (i32.const 0))
      (block $d5 (loop $l5
        (br_if $d5 (i32.ge_u (local.get $sh) (i32.const 32)))
        (br_if $d5 (f64.ge (f64.convert_i32_u (i32.shl (i32.const 1) (local.get $sh))) (local.get $span)))
        (memory.fill (local.get $cnt) (i32.const 0) (i32.const 1024))
        (local.set $i (i32.const 0))
        (block $d6 (loop $l6
          (br_if $d6 (i32.ge_u (local.get $i) (local.get $n)))
          (local.set $c (i32.add (local.get $cnt) (i32.shl (i32.and (i32.shr_u (i32.load (i32.add (local.get $P) (i32.shl (local.get $i) (i32.const 2)))) (local.get $sh)) (i32.const 255)) (i32.const 2))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $l6)))
        (if (i32.ne (local.get $n) (i32.load (i32.add (local.get $cnt) (i32.shl (i32.and (i32.shr_u (i32.load (local.get $P)) (local.get $sh)) (i32.const 255)) (i32.const 2))))) (then
          (local.set $s (i32.const 0))
          (local.set $i (i32.const 0))
          (block $d7 (loop $l7
            (br_if $d7 (i32.ge_u (local.get $i) (i32.const 256)))
            (local.set $c (i32.add (local.get $cnt) (i32.shl (local.get $i) (i32.const 2))))
            (local.set $t (i32.load (local.get $c)))
            (i32.store (local.get $c) (local.get $s))
            (local.set $s (i32.add (local.get $s) (local.get $t)))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $l7)))
          (local.set $i (i32.const 0))
          (block $d8 (loop $l8
            (br_if $d8 (i32.ge_u (local.get $i) (local.get $n)))
            (local.set $u (i32.load (i32.add (local.get $P) (i32.shl (local.get $i) (i32.const 2)))))
            (local.set $c (i32.add (local.get $cnt) (i32.shl (i32.and (i32.shr_u (local.get $u) (local.get $sh)) (i32.const 255)) (i32.const 2))))
            (local.set $t (i32.load (local.get $c)))
            (i32.store (local.get $c) (i32.add (local.get $t) (i32.const 1)))
            (local.set $t (i32.shl (local.get $t) (i32.const 2)))
            (i32.store (i32.add (local.get $PT) (local.get $t)) (local.get $u))
            (i32.store (i32.add (local.get $tmp) (local.get $t)) (i32.load (i32.add (local.get $idx) (i32.shl (local.get $i) (i32.const 2)))))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $l8)))
          (local.set $t (local.get $P)) (local.set $P (local.get $PT)) (local.set $PT (local.get $t))
          (local.set $t (local.get $idx)) (local.set $idx (local.get $tmp)) (local.set $tmp (local.get $t))))
        (local.set $sh (i32.add (local.get $sh) (i32.const 8)))
        (br $l5)))
      (call $mfree (local.get $P) (local.get $sz))
      (call $mfree (local.get $PT) (local.get $sz))
      (call $mfree (local.get $cnt) (i32.const 1024))
      (call $mfree (local.get $tmp) (local.get $sz))
      (call $mfree (local.get $sc) (i32.const 64))
      (return (local.get $idx))))
    ;; Any other keys: LSD radix sort on their bits (sign flipped for
    ;; positives, all bits for negatives, so unsigned order is numeric order),
    ;; the last key first; one counting pass per key for all 8 bytes.
    (local.set $B (call $malloc (i32.shl (local.get $n) (i32.const 3))))
    (local.set $BT (call $malloc (i32.shl (local.get $n) (i32.const 3))))
    (local.set $cnt (call $malloc (i32.const 8192)))
    (local.set $j (local.get $nk))
    (block $d9 (loop $l9
      (br_if $d9 (i32.eqz (local.get $j)))
      (local.set $j (i32.sub (local.get $j) (i32.const 1)))
      (local.set $p (i32.add (local.get $k) (i32.mul (local.get $j) (i32.shl (local.get $n) (i32.const 3)))))
      (memory.fill (local.get $cnt) (i32.const 0) (i32.const 8192))
      (local.set $i (i32.const 0))
      (block $d10 (loop $l10
        (br_if $d10 (i32.ge_u (local.get $i) (local.get $n)))
        (local.set $x (i64.load (i32.add (local.get $p) (i32.shl (i32.load (i32.add (local.get $idx) (i32.shl (local.get $i) (i32.const 2)))) (i32.const 3)))))
        (local.set $x (i64.xor (local.get $x) (i64.or (i64.shr_s (local.get $x) (i64.const 63)) (i64.const 0x8000000000000000))))
        (i64.store (i32.add (local.get $B) (i32.shl (local.get $i) (i32.const 3))) (local.get $x))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 0) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 0)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 1024) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 8)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 2048) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 16)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 3072) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 24)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 4096) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 32)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 5120) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 40)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 6144) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 48)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
          (local.set $c (i32.add (local.get $cnt) (i32.add (i32.const 7168) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (i64.const 56)) (i64.const 255))) (i32.const 2)))))
          (i32.store (local.get $c) (i32.add (i32.load (local.get $c)) (i32.const 1)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l10)))
      (local.set $sh (i32.const 0))
      (block $d11 (loop $l11
        (br_if $d11 (i32.ge_u (local.get $sh) (i32.const 8)))
        (local.set $s (i32.add (local.get $cnt) (i32.shl (local.get $sh) (i32.const 10))))
        (local.set $y (i64.extend_i32_u (i32.shl (local.get $sh) (i32.const 3))))
        (if (i32.ne (local.get $n) (i32.load (i32.add (local.get $s) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (i64.load (local.get $B)) (local.get $y)) (i64.const 255))) (i32.const 2))))) (then
          (local.set $u (i32.const 0))
          (local.set $i (i32.const 0))
          (block $d12 (loop $l12
            (br_if $d12 (i32.ge_u (local.get $i) (i32.const 256)))
            (local.set $c (i32.add (local.get $s) (i32.shl (local.get $i) (i32.const 2))))
            (local.set $t (i32.load (local.get $c)))
            (i32.store (local.get $c) (local.get $u))
            (local.set $u (i32.add (local.get $u) (local.get $t)))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $l12)))
          (local.set $i (i32.const 0))
          (block $d13 (loop $l13
            (br_if $d13 (i32.ge_u (local.get $i) (local.get $n)))
            (local.set $x (i64.load (i32.add (local.get $B) (i32.shl (local.get $i) (i32.const 3)))))
            (local.set $c (i32.add (local.get $s) (i32.shl (i32.wrap_i64 (i64.and (i64.shr_u (local.get $x) (local.get $y)) (i64.const 255))) (i32.const 2))))
            (local.set $t (i32.load (local.get $c)))
            (i32.store (local.get $c) (i32.add (local.get $t) (i32.const 1)))
            (i64.store (i32.add (local.get $BT) (i32.shl (local.get $t) (i32.const 3))) (local.get $x))
            (i32.store (i32.add (local.get $tmp) (i32.shl (local.get $t) (i32.const 2))) (i32.load (i32.add (local.get $idx) (i32.shl (local.get $i) (i32.const 2)))))
            (local.set $i (i32.add (local.get $i) (i32.const 1)))
            (br $l13)))
          (local.set $t (local.get $B)) (local.set $B (local.get $BT)) (local.set $BT (local.get $t))
          (local.set $t (local.get $idx)) (local.set $idx (local.get $tmp)) (local.set $tmp (local.get $t))))
        (local.set $sh (i32.add (local.get $sh) (i32.const 1)))
        (br $l11)))
      (br $l9)))
    (call $mfree (local.get $B) (i32.shl (local.get $n) (i32.const 3)))
    (call $mfree (local.get $BT) (i32.shl (local.get $n) (i32.const 3)))
    (call $mfree (local.get $cnt) (i32.const 8192))
    (call $mfree (local.get $tmp) (local.get $sz))
    (call $mfree (local.get $sc) (i32.const 64))
    (local.get $idx))
  ;; Rebuild array `$x`'s records in the order of index list `$idx`.
  (func $permute (param $x i32) (param $idx i32) (param $n i32) (local $sr i32) (local $sd i32) (local $nd i32) (local $k i32)
    (local.set $sr (i32.load offset=12 (local.get $x)))
    (local.set $sd (i32.load offset=8 (local.get $x)))
    (local.set $nd (call $malloc (i32.mul (local.get $n) (local.get $sr))))
    (block $d (loop $l
      (br_if $d (i32.ge_u (local.get $k) (local.get $n)))
      (memory.copy (i32.add (local.get $nd) (i32.mul (local.get $k) (local.get $sr)))
        (i32.add (local.get $sd) (i32.mul (i32.load (i32.add (local.get $idx) (i32.shl (local.get $k) (i32.const 2)))) (local.get $sr)))
        (local.get $sr))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br $l)))
    (call $mfree (local.get $sd) (i32.mul (i32.load offset=4 (local.get $x)) (local.get $sr)))
    (i32.store offset=8 (local.get $x) (local.get $nd))
    (i32.store offset=4 (local.get $x) (local.get $n)))
"#;

/// Sort array `X` by keys read once per record (WAT expressions over the
/// record at `$o`, and whether descending); `generic` when a key is NaN.
fn keyed_sort_code(x: &str, keys: &[(String, bool)], generic: &str) -> String {
    let nk = keys.len();
    let mut fill = String::new();
    for (j, (k, desc)) in keys.iter().enumerate() {
        // `+ 0` turns -0 into 0: they are equal keys, but not equal bits.
        let v = if *desc {
            "(f64.add (f64.neg (local.get $kv)) (f64.const 0))"
        } else {
            "(f64.add (local.get $kv) (f64.const 0))"
        };
        let _ = write!(
            fill,
            "(local.set $kv {k}) (local.set $nan (i32.or (local.get $nan) (f64.ne (local.get $kv) (local.get $kv)))) \
(f64.store (i32.add (local.get $kb) (i32.add (i32.mul (local.get $n) (i32.const {})) (i32.shl (local.get $i) (i32.const 3)))) {v}) ",
            j * 8
        );
    }
    format!(
        r#"(local.set $n (i32.load (local.get {x})))
    (if (i32.ge_u (local.get $n) (i32.const 2)) (then
      (local.set $kb (call $malloc (i32.mul (local.get $n) (i32.const {bytes}))))
      (local.set $nan (i32.const 0))
      (local.set $i (i32.const 0))
      (local.set $o (i32.load offset=8 (local.get {x})))
      (block $kd (loop $kl
        (br_if $kd (i32.ge_u (local.get $i) (local.get $n)))
        {fill}
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (local.set $o (i32.add (local.get $o) (i32.load offset=12 (local.get {x}))))
        (br $kl)))
      (if (local.get $nan)
        (then {generic})
        (else
          (local.set $idx (call $ksort (local.get $kb) (i32.const {nk}) (local.get $n)))
          (if (local.get $idx) (then
            (call $permute (local.get {x}) (local.get $idx) (local.get $n))
            (call $mfree (local.get $idx) (i32.shl (local.get $n) (i32.const 2)))))))
      (call $mfree (local.get $kb) (i32.mul (local.get $n) (i32.const {bytes})))))"#,
        bytes = nk * 8
    )
}

const RUNTIME: &str = r#"
  (func $class (param $size i32) (result i32)
    (if (i32.lt_u (local.get $size) (i32.const 16)) (then (local.set $size (i32.const 16))))
    (i32.sub (i32.const 32) (i32.clz (i32.sub (local.get $size) (i32.const 1)))))
  (func $malloc (param $size i32) (result i32) (local $c i32) (local $sz i32) (local $h i32) (local $r i32)
    (local.set $c (call $class (local.get $size)))
    (local.set $sz (i32.shl (i32.const 1) (local.get $c)))
    (local.set $h (i32.load offset=BUCKETS (i32.shl (local.get $c) (i32.const 2))))
    (if (local.get $h) (then
      (i32.store offset=BUCKETS (i32.shl (local.get $c) (i32.const 2)) (i32.load (local.get $h)))
      (memory.fill (local.get $h) (i32.const 0) (local.get $sz))
      (return (local.get $h))))
    (local.set $r (global.get $top))
    (global.set $top (i32.add (local.get $r) (local.get $sz)))
    (block $ok (loop $grow
      (br_if $ok (i32.le_u (global.get $top) (i32.shl (memory.size) (i32.const 16))))
      (if (i32.lt_s (memory.grow (i32.const 16)) (i32.const 0)) (then unreachable))
      (br $grow)))
    (local.get $r))
  (func $mfree (param $ptr i32) (param $size i32) (local $c i32)
    (local.set $c (call $class (local.get $size)))
    (i32.store (local.get $ptr) (i32.load offset=BUCKETS (i32.shl (local.get $c) (i32.const 2))))
    (i32.store offset=BUCKETS (i32.shl (local.get $c) (i32.const 2)) (local.get $ptr)))
  (func $arr_new (param $nf i32) (param $n i32) (result i32) (local $h i32) (local $rec i32)
    (local.set $rec (i32.shl (local.get $nf) (i32.const 3)))
    (local.set $h (call $malloc (i32.const 16)))
    (i32.store offset=12 (local.get $h) (local.get $rec))
    (if (local.get $n) (then
      (i32.store offset=8 (local.get $h) (call $malloc (i32.mul (local.get $n) (local.get $rec))))
      (i32.store offset=4 (local.get $h) (local.get $n))
      (i32.store (local.get $h) (local.get $n))))
    (local.get $h))
  (func $arr_free (param $h i32)
    (if (i32.load offset=4 (local.get $h)) (then
      (call $mfree (i32.load offset=8 (local.get $h)) (i32.mul (i32.load offset=4 (local.get $h)) (i32.load offset=12 (local.get $h))))))
    (call $mfree (local.get $h) (i32.const 16)))
  (func $arr_len (param $h i32) (result i32) (i32.load (local.get $h)))
  (func $arr_data (param $h i32) (result i32) (i32.load offset=8 (local.get $h)))
  (func $arr_push (param $h i32) (result i32) (local $len i32) (local $cap i32) (local $rec i32) (local $nd i32) (local $q i32)
    (local.set $len (i32.load (local.get $h)))
    (local.set $cap (i32.load offset=4 (local.get $h)))
    (local.set $rec (i32.load offset=12 (local.get $h)))
    (if (i32.eq (local.get $len) (local.get $cap)) (then
      (local.set $cap (select (i32.const 4) (i32.shl (local.get $cap) (i32.const 1)) (i32.eqz (local.get $cap))))
      (local.set $nd (call $malloc (i32.mul (local.get $cap) (local.get $rec))))
      (if (local.get $len) (then
        (memory.copy (local.get $nd) (i32.load offset=8 (local.get $h)) (i32.mul (local.get $len) (local.get $rec)))))
      (if (i32.load offset=4 (local.get $h)) (then
        (call $mfree (i32.load offset=8 (local.get $h)) (i32.mul (i32.load offset=4 (local.get $h)) (local.get $rec)))))
      (i32.store offset=8 (local.get $h) (local.get $nd))
      (i32.store offset=4 (local.get $h) (local.get $cap))))
    (local.set $q (i32.add (i32.load offset=8 (local.get $h)) (i32.mul (local.get $len) (local.get $rec))))
    (memory.fill (local.get $q) (i32.const 0) (local.get $rec))
    (call $bump_rev (local.get $q) (local.get $rec))
    (i32.store (local.get $h) (i32.add (local.get $len) (i32.const 1)))
    (local.get $q))
  (func $bump_rev (param $q i32) (param $rec i32)
    (global.set $rev (f64.add (global.get $rev) (f64.const 1)))
    (f64.store (i32.sub (i32.add (local.get $q) (local.get $rec)) (i32.const 8)) (global.get $rev)))
  (func $arr_splice (param $h i32) (param $i i32) (param $n i32) (local $len i32) (local $rec i32) (local $d i32)
    (local.set $len (i32.load (local.get $h)))
    (local.set $rec (i32.load offset=12 (local.get $h)))
    (if (i32.lt_s (local.get $i) (i32.const 0)) (then
      (local.set $i (i32.add (local.get $len) (local.get $i)))
      (if (i32.lt_s (local.get $i) (i32.const 0)) (then (local.set $i (i32.const 0))))))
    (if (i32.gt_s (local.get $i) (local.get $len)) (then (local.set $i (local.get $len))))
    (if (i32.lt_s (local.get $n) (i32.const 0)) (then (local.set $n (i32.const 0))))
    (if (i32.gt_s (local.get $n) (i32.sub (local.get $len) (local.get $i))) (then (local.set $n (i32.sub (local.get $len) (local.get $i)))))
    (local.set $d (i32.load offset=8 (local.get $h)))
    (memory.copy
      (i32.add (local.get $d) (i32.mul (local.get $i) (local.get $rec)))
      (i32.add (local.get $d) (i32.mul (i32.add (local.get $i) (local.get $n)) (local.get $rec)))
      (i32.mul (i32.sub (i32.sub (local.get $len) (local.get $i)) (local.get $n)) (local.get $rec)))
    (i32.store (local.get $h) (i32.sub (local.get $len) (local.get $n))))
  (func $ix (param $h i32) (param $i i32) (param $f i32) (result f64)
    (if (result f64) (i32.and (i32.ge_s (local.get $i) (i32.const 0)) (i32.lt_s (local.get $i) (i32.load (local.get $h))))
      (then (f64.load (i32.add (i32.add (i32.load offset=8 (local.get $h)) (i32.mul (local.get $i) (i32.load offset=12 (local.get $h)))) (i32.shl (local.get $f) (i32.const 3)))))
      (else (f64.const 0))))
  (func $rowptr (param $h i32) (param $i i32) (result i32)
    (if (result i32) (i32.and (i32.ge_s (local.get $i) (i32.const 0)) (i32.lt_s (local.get $i) (i32.load (local.get $h))))
      (then (i32.add (i32.load offset=8 (local.get $h)) (i32.mul (local.get $i) (i32.load offset=12 (local.get $h)))))
      (else (i32.const 0))))
  (func $sx (param $h i32) (param $i i32) (param $f i32) (param $v f64) (local $q i32) (local $a i32)
    (if (i32.and (i32.ge_s (local.get $i) (i32.const 0)) (i32.lt_s (local.get $i) (i32.load (local.get $h)))) (then
      (local.set $q (i32.add (i32.load offset=8 (local.get $h)) (i32.mul (local.get $i) (i32.load offset=12 (local.get $h)))))
      (local.set $a (i32.add (local.get $q) (i32.shl (local.get $f) (i32.const 3))))
      (if (f64.ne (f64.load (local.get $a)) (local.get $v)) (then
        (f64.store (local.get $a) (local.get $v))
        (call $bump_rev (local.get $q) (i32.load offset=12 (local.get $h))))))))
  (func $write (param $p i32) (param $k i32) (param $v f64) (local $a i32)
    (local.set $a (i32.add (local.get $p) (i32.shl (local.get $k) (i32.const 3))))
    (if (f64.ne (f64.load (local.get $a)) (local.get $v)) (then
      (f64.store (local.get $a) (local.get $v))
      (i32.store8 offset=FLAGS (i32.add (local.get $p) (local.get $k)) (i32.const 1)))))
  (func $write_arr (param $p i32) (param $k i32) (param $v f64) (local $a i32) (local $old i32)
    (local.set $a (i32.add (local.get $p) (i32.shl (local.get $k) (i32.const 3))))
    (local.set $old (i32.trunc_sat_f64_u (f64.load (local.get $a))))
    (if (i32.ne (local.get $old) (i32.trunc_sat_f64_u (local.get $v))) (then
      (if (local.get $old) (then (call $arr_free (local.get $old))))
      (call $c1 (i32.const RESHAPED) (local.get $k)) (call $shape (local.get $p) (local.get $k))
      (i32.store8 offset=FULLFLAGS (i32.add (local.get $p) (local.get $k)) (i32.const 1))
      (f64.store (local.get $a) (local.get $v))
      (i32.store8 offset=FLAGS (i32.add (local.get $p) (local.get $k)) (i32.const 1)))))
  (func $get (param $p i32) (param $k i32) (result f64)
    (f64.load (i32.add (local.get $p) (i32.shl (local.get $k) (i32.const 3)))))
  (func $cmd_len (result i32) (i32.shr_u (global.get $cmd) (i32.const 2)))
  (func $clear (global.set $cmd (i32.const 0)) (global.set $num (i32.const CMD_AREA)))
"#;

/// Command writers; `shake` keeps the ones the module's code calls.
/// A command that does not fit is dropped, as before.
const WRITERS: [&str; 6] = [
    r#"  (func $c1 (param $h i32) (param $a i32)
    (if (i32.le_u (global.get $cmd) (i32.const CMD_END_8)) (then
      (i32.store offset=12 (global.get $cmd) (local.get $h))
      (i32.store offset=16 (global.get $cmd) (local.get $a))
      (global.set $cmd (i32.add (global.get $cmd) (i32.const 8))))))
"#,
    r#"  (func $c2 (param $h i32) (param $a i32) (param $b i32)
    (if (i32.le_u (global.get $cmd) (i32.const CMD_END_12)) (then
      (i32.store offset=12 (global.get $cmd) (local.get $h))
      (i32.store offset=16 (global.get $cmd) (local.get $a))
      (i32.store offset=20 (global.get $cmd) (local.get $b))
      (global.set $cmd (i32.add (global.get $cmd) (i32.const 12))))))
"#,
    r#"  (func $c3 (param $h i32) (param $a i32) (param $b i32) (param $c i32)
    (if (i32.le_u (global.get $cmd) (i32.const CMD_END_16)) (then
      (i32.store offset=12 (global.get $cmd) (local.get $h))
      (i32.store offset=16 (global.get $cmd) (local.get $a))
      (i32.store offset=20 (global.get $cmd) (local.get $b))
      (i32.store offset=24 (global.get $cmd) (local.get $c))
      (global.set $cmd (i32.add (global.get $cmd) (i32.const 16))))))
"#,
    // The number goes to the number lane and its index into the command.
    r#"  (func $cn (param $h i32) (param $a i32) (param $v f64)
    (if (i32.lt_u (global.get $num) (i32.const NUM_END)) (then
      (f64.store (global.get $num) (local.get $v))
      (call $c2 (local.get $h) (local.get $a) (i32.shr_u (i32.sub (global.get $num) (i32.const CMD_AREA)) (i32.const 3)))
      (global.set $num (i32.add (global.get $num) (i32.const 8))))))
"#,
    r#"  (func $c3n (param $h i32) (param $a i32) (param $b i32) (param $c i32) (param $v f64)
    (if (i32.and (i32.lt_u (global.get $num) (i32.const NUM_END)) (i32.le_u (global.get $cmd) (i32.const CMD_END_20))) (then
      (f64.store (global.get $num) (local.get $v))
      (i32.store offset=12 (global.get $cmd) (local.get $h))
      (i32.store offset=16 (global.get $cmd) (local.get $a))
      (i32.store offset=20 (global.get $cmd) (local.get $b))
      (i32.store offset=24 (global.get $cmd) (local.get $c))
      (i32.store offset=28 (global.get $cmd) (i32.shr_u (i32.sub (global.get $num) (i32.const CMD_AREA)) (i32.const 3)))
      (global.set $cmd (i32.add (global.get $cmd) (i32.const 20)))
      (global.set $num (i32.add (global.get $num) (i32.const 8))))))
"#,
    r#"  (func $c2n (param $h i32) (param $a i32) (param $b i32) (param $v f64)
    (if (i32.lt_u (global.get $num) (i32.const NUM_END)) (then
      (f64.store (global.get $num) (local.get $v))
      (call $c3 (local.get $h) (local.get $a) (local.get $b) (i32.shr_u (i32.sub (global.get $num) (i32.const CMD_AREA)) (i32.const 3)))
      (global.set $num (i32.add (global.get $num) (i32.const 8))))))
"#,
];

/// The command that writes a text or attribute value to `node` (an i32 expression).
fn bind_cmd(fx: &mut Fx, op: u32, node: &str, name: u32, e: &E) -> String {
    let v = fx.e(e);
    match op {
        op::SET_TEXT => format!("(call $c2 (i32.const {op}) {node} (i32.trunc_sat_f64_u {v}))"),
        op::SET_TEXT_BOOL => {
            format!("(call $c2 (i32.const {op}) {node} (f64.ne {v} (f64.const 0)))")
        }
        op::SET_ATTR => format!(
            "(call $c3 (i32.const {op}) {node} (i32.const {name}) (i32.trunc_sat_f64_u {v}))"
        ),
        op::SET_ATTR_BOOL => format!(
            "(call $c3 (i32.const {op}) {node} (i32.const {name}) (f64.ne {v} (f64.const 0)))"
        ),
        op::SET_ATTR_NUM => format!("(call $c2n (i32.const {op}) {node} (i32.const {name}) {v})"),
        _ => format!("(call $cn (i32.const {op}) {node} {v})"),
    }
}

/// A root-block `{#if}` built by the module. Its state at `off` in the frame:
/// the branch shown (-2 before the first render, -1 none) and the region its
/// IDs are in. A new branch takes the other region, since IDs freed in a batch
/// may not be reused in the same batch.
fn if_site(fx: &mut Fx, site: &crate::IfSite, off: u32, b: &mut String) {
    let region = |reg: &str| {
        format!(
            "(i32.add (i32.const {}) (i32.mul {reg} (i32.const {})))",
            site.base, site.size
        )
    };
    let node = |mark: u32| format!("(i32.add (local.get $bb) (i32.const {}))", mark + 1);
    // The branch whose test holds: JS truthiness (NaN is false).
    let mut pick = String::new();
    let mut close = String::new();
    let mut fallback = "(i32.const -1)".to_string();
    for (j, (test, _)) in site.branches.iter().enumerate() {
        match test {
            Some(t) => {
                let v = fx.e(t);
                let _ = write!(pick, "(if (result i32) (f64.gt (f64.abs {v}) (f64.const 0)) (then (i32.const {j})) (else ");
                close.push_str("))");
            }
            None => fallback = format!("(i32.const {j})"),
        }
    }
    let pick = format!("{pick}{fallback}{close}");
    let tests = fx.changed_any(&site.reads);
    let _ = writeln!(
        b,
        "    (local.set $cur (i32.load offset={off} (local.get $p)))"
    );
    let _ = writeln!(b, "    (local.set $bi (local.get $cur))");
    let _ = writeln!(b, "    (if (i32.or (i32.or (local.get $all) (i32.lt_s (local.get $cur) (i32.const -1))) {tests}) (then (local.set $bi {pick})))");
    let _ = writeln!(b, "    (if (i32.ne (local.get $bi) (local.get $cur)) (then");
    // Take the old branch out and free its IDs.
    let _ = writeln!(
        b,
        "      (local.set $bb {})",
        region(&format!("(i32.load offset={} (local.get $p))", off + 4))
    );
    for (j, (_, blk)) in site.branches.iter().enumerate() {
        let mut out = String::new();
        for r in &blk.roots {
            let n = node(*r);
            // FREE_TREE releases the node's own ID too (SPEC.md 3.4).
            let _ = write!(
                out,
                "(call $c1 (i32.const {}) {n}) (call $c1 (i32.const {}) {n}) ",
                op::REMOVE,
                op::FREE_TREE
            );
        }
        let _ = write!(out, "(call $c1 (i32.const {}) (local.get $bb))", op::FREE);
        let _ = writeln!(
            b,
            "      (if (i32.eq (local.get $cur) (i32.const {j})) (then {out}))"
        );
    }
    // The new branch in the other region: copied, filled in, put in place (last, so that
    // an event a custom element sends as it is placed finds its handler).
    let _ = writeln!(b, "      (i32.store offset={} (local.get $p) (i32.xor (i32.load offset={} (local.get $p)) (i32.const 1)))", off + 4, off + 4);
    let _ = writeln!(
        b,
        "      (i32.store offset={off} (local.get $p) (local.get $bi))"
    );
    let _ = writeln!(
        b,
        "      (local.set $bb {})",
        region(&format!("(i32.load offset={} (local.get $p))", off + 4))
    );
    for (j, (_, blk)) in site.branches.iter().enumerate() {
        let mut out = format!(
            "(call $c2 (i32.const {}) (local.get $bb) (i32.const {}))",
            op::CLONE_TEMPLATE,
            blk.tpl
        );
        for (mark, ty, h, _) in &blk.events {
            let _ = write!(
                out,
                " (call $c3 (i32.const {}) {} (i32.const {ty}) (i32.const {h}))",
                op::EVENT,
                node(*mark)
            );
        }
        for (mark, op, name, e, _) in &blk.binds {
            out.push(' ');
            out.push_str(&bind_cmd(fx, *op, &node(*mark), *name, e));
        }
        let _ = write!(
            out,
            " (call $c2 (i32.const {}) (local.get $bb) (i32.const {}))",
            op::PLACE,
            site.anchor
        );
        let _ = writeln!(
            b,
            "      (if (i32.eq (local.get $bi) (i32.const {j})) (then {out}))"
        );
    }
    let _ = writeln!(b, "    ) (else");
    // The same branch: the values that changed.
    let _ = writeln!(
        b,
        "      (local.set $bb {})",
        region(&format!("(i32.load offset={} (local.get $p))", off + 4))
    );
    for (j, (_, blk)) in site.branches.iter().enumerate() {
        if blk.binds.is_empty() {
            continue;
        }
        let mut out = String::new();
        for (mark, op, name, e, deps) in &blk.binds {
            let test = fx.changed_any(deps);
            let cmd = bind_cmd(fx, *op, &node(*mark), *name, e);
            let _ = write!(out, "(if (i32.or (local.get $all) {test}) (then {cmd})) ");
        }
        let _ = writeln!(
            b,
            "      (if (i32.eq (local.get $cur) (i32.const {j})) (then {out}))"
        );
    }
    let _ = writeln!(b, "    ))");
}

/// Entry of a row an `{#each}` site has built: key (f64), the record's
/// revision when last written (f64), first node ID (i32), a scratch word.
const ENTRY: u32 = 24;

/// Row node IDs. Each site keeps the IDs of removed rows in a list
/// (`[so+8]`: capacity, length, usable count, IDs); IDs freed in a batch are
/// usable from the next one (ByteMod may not reuse them in the same batch).
const ROW_IDS: &str = r#"
  (func $id_get (param $p i32) (param $so i32) (param $size i32) (result i32) (local $fl i32) (local $x i32) (local $id i32)
    (local.set $fl (i32.load offset=8 (i32.add (local.get $p) (local.get $so))))
    (if (i32.load offset=8 (local.get $fl)) (then
      (local.set $x (i32.sub (i32.load offset=8 (local.get $fl)) (i32.const 1)))
      (local.set $id (i32.load offset=12 (i32.add (local.get $fl) (i32.shl (local.get $x) (i32.const 2)))))
      (i32.store offset=12 (i32.add (local.get $fl) (i32.shl (local.get $x) (i32.const 2)))
        (i32.load offset=12 (i32.add (local.get $fl) (i32.shl (i32.sub (i32.load offset=4 (local.get $fl)) (i32.const 1)) (i32.const 2)))))
      (i32.store offset=4 (local.get $fl) (i32.sub (i32.load offset=4 (local.get $fl)) (i32.const 1)))
      (i32.store offset=8 (local.get $fl) (local.get $x))
      (return (local.get $id))))
    (local.set $id (i32.load offset=IDN (local.get $p)))
    (i32.store offset=IDN (local.get $p) (i32.add (local.get $id) (local.get $size)))
    (local.get $id))
  (func $id_put (param $p i32) (param $so i32) (param $id i32) (local $fl i32) (local $nf i32) (local $cap i32)
    (local.set $fl (i32.load offset=8 (i32.add (local.get $p) (local.get $so))))
    (local.set $cap (i32.load (local.get $fl)))
    (if (i32.eq (i32.load offset=4 (local.get $fl)) (local.get $cap)) (then
      (local.set $nf (call $malloc (i32.add (i32.const 12) (i32.shl (local.get $cap) (i32.const 3)))))
      (memory.copy (local.get $nf) (local.get $fl) (i32.add (i32.const 12) (i32.shl (local.get $cap) (i32.const 2))))
      (i32.store (local.get $nf) (i32.shl (local.get $cap) (i32.const 1)))
      (call $mfree (local.get $fl) (i32.add (i32.const 12) (i32.shl (local.get $cap) (i32.const 2))))
      (local.set $fl (local.get $nf))
      (i32.store offset=8 (i32.add (local.get $p) (local.get $so)) (local.get $fl))))
    (i32.store offset=12 (i32.add (local.get $fl) (i32.shl (i32.load offset=4 (local.get $fl)) (i32.const 2))) (local.get $id))
    (i32.store offset=4 (local.get $fl) (i32.add (i32.load offset=4 (local.get $fl)) (i32.const 1))))
  (func $need (param $p i32) (param $w i32) (param $k i32)
    (if (i32.or
          (i32.gt_u (i32.add (global.get $cmd) (i32.shl (local.get $w) (i32.const 2))) (i32.const CMD_LIMIT))
          (i32.gt_u (i32.add (global.get $num) (i32.shl (local.get $k) (i32.const 3))) (i32.const NUM_END)))
      (then (call $flush (local.get $p)))))
  (func $dirty (param $p i32) (param $so i32) (param $i i32) (local $a i32)
    (local.set $a (i32.add (local.get $p) (local.get $so)))
    (if (i32.lt_u (local.get $i) (i32.load offset=12 (local.get $a))) (then (i32.store offset=12 (local.get $a) (local.get $i))))
    (if (i32.gt_u (local.get $i) (i32.load offset=16 (local.get $a))) (then (i32.store offset=16 (local.get $a) (local.get $i)))))
  (func $shape (param $p i32) (param $k i32)
    (i32.store8 offset=SHAPEFLAGS (i32.add (local.get $p) (local.get $k)) (i32.const 1)))
  (func $tab_put (param $tab i32) (param $mask i32) (param $k f64) (param $v i32) (local $x i32)
    (local.set $x (call $khash (local.get $k) (local.get $mask)))
    (block $y (loop $q (br_if $y (i32.lt_s (i32.load offset=8 (i32.add (local.get $tab) (i32.shl (local.get $x) (i32.const 4)))) (i32.const 0))) (local.set $x (i32.and (i32.add (local.get $x) (i32.const 1)) (local.get $mask))) (br $q)))
    (f64.store (i32.add (local.get $tab) (i32.shl (local.get $x) (i32.const 4))) (local.get $k))
    (i32.store offset=8 (i32.add (local.get $tab) (i32.shl (local.get $x) (i32.const 4))) (local.get $v)))
  (func $tab_get (param $tab i32) (param $mask i32) (param $k f64) (result i32) (local $x i32) (local $e i32)
    (local.set $x (call $khash (local.get $k) (local.get $mask)))
    (loop $q
      (local.set $e (i32.add (local.get $tab) (i32.shl (local.get $x) (i32.const 4))))
      (if (i32.lt_s (i32.load offset=8 (local.get $e)) (i32.const 0)) (then (return (i32.const -1))))
      (if (f64.eq (f64.load (local.get $e)) (local.get $k)) (then (return (i32.load offset=8 (local.get $e)))))
      (local.set $x (i32.and (i32.add (local.get $x) (i32.const 1)) (local.get $mask))) (br $q))
    (i32.const -1))
  (func $lis (param $src i32) (param $m i32) (local $tl i32) (local $prv i32) (local $len i32) (local $j i32) (local $v i32) (local $lo i32) (local $hi i32) (local $mid i32) (local $x i32)
    (local.set $tl (call $malloc (i32.shl (local.get $m) (i32.const 2)))) (local.set $prv (call $malloc (i32.shl (local.get $m) (i32.const 2))))
    (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $m)))
      (local.set $v (i32.load (i32.add (local.get $src) (i32.shl (local.get $j) (i32.const 2)))))
      (if (i32.ge_s (local.get $v) (i32.const 0)) (then
        (local.set $lo (i32.const 0)) (local.set $hi (local.get $len))
        (block $y (loop $q (br_if $y (i32.ge_u (local.get $lo) (local.get $hi)))
          (local.set $mid (i32.shr_u (i32.add (local.get $lo) (local.get $hi)) (i32.const 1)))
          (if (i32.lt_s (i32.load (i32.add (local.get $src) (i32.shl (i32.load (i32.add (local.get $tl) (i32.shl (local.get $mid) (i32.const 2)))) (i32.const 2)))) (local.get $v))
            (then (local.set $lo (i32.add (local.get $mid) (i32.const 1)))) (else (local.set $hi (local.get $mid))))
          (br $q)))
        (i32.store (i32.add (local.get $prv) (i32.shl (local.get $j) (i32.const 2))) (if (result i32) (local.get $lo) (then (i32.load (i32.add (local.get $tl) (i32.shl (i32.sub (local.get $lo) (i32.const 1)) (i32.const 2))))) (else (i32.const -1))))
        (i32.store (i32.add (local.get $tl) (i32.shl (local.get $lo) (i32.const 2))) (local.get $j))
        (if (i32.eq (local.get $lo) (local.get $len)) (then (local.set $len (i32.add (local.get $len) (i32.const 1)))))))
      (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))
    (if (local.get $len) (then (local.set $x (i32.load (i32.add (local.get $tl) (i32.shl (i32.sub (local.get $len) (i32.const 1)) (i32.const 2)))))
      (block $y (loop $q (br_if $y (i32.lt_s (local.get $x) (i32.const 0)))
        (local.set $v (i32.load (i32.add (local.get $prv) (i32.shl (local.get $x) (i32.const 2)))))
        (i32.store (i32.add (local.get $src) (i32.shl (local.get $x) (i32.const 2))) (i32.const -2))
        (local.set $x (local.get $v)) (br $q)))))
    (call $mfree (local.get $tl) (i32.shl (local.get $m) (i32.const 2)))
    (call $mfree (local.get $prv) (i32.shl (local.get $m) (i32.const 2))))
  (func $khash (param $k f64) (param $mask i32) (result i32) (local $x i64) (local $h i32)
    (local.set $x (i64.reinterpret_f64 (f64.add (local.get $k) (f64.const 0))))
    (local.set $h (i32.mul (i32.xor (i32.wrap_i64 (local.get $x)) (i32.wrap_i64 (i64.shr_u (local.get $x) (i64.const 32)))) (i32.const 0x9E3779B1)))
    (i32.and (i32.xor (local.get $h) (i32.shr_u (local.get $h) (i32.const 16))) (local.get $mask)))
"#;

/// The function that brings site `s`'s rows up to date (`$all`: write every value).
/// Its state at `so` in the frame: entries, their count, the free-ID list.
fn each_site(n: u32, prog: &Program, s: usize, so: u32) -> String {
    let site = &prog.eachs[s];
    let row = &site.row;
    let size = 1 + row.marks;
    let k = site.slot;
    let key = |o: &str, j: &str| -> String {
        if site.key >= 0 {
            format!("(f64.load offset={} {o})", site.key * 8)
        } else {
            format!("(f64.convert_i32_u {j})")
        }
    };
    let rev =
        |o: &str| format!("(f64.load (i32.sub (i32.add {o} (local.get $rec)) (i32.const 8)))");
    let node = |mark: u32| format!("(i32.add (local.get $bb) (i32.const {}))", mark + 1);
    let n_binds = row.binds.len() as u32;
    let w_row = 3 + 3 + 5 * row.events.len() as u32 + 4 * n_binds + 7 * row.roots.len() as u32 + 2;
    let need = format!(
        "(call $need (local.get $p) (i32.const {w_row}) (i32.const {}))",
        n_binds + row.events.len() as u32
    );
    let anchor = site.anchor;
    // The values of a row (entry `$e`, record `$o`): all of them for a written
    // record (or `$all`), else those whose component slots changed.
    let sync_fn = func(
        n,
        prog,
        &format!(
            "$S{s} (param $p i32) (param $all i32) (param $e i32) (param $o i32) (param $rec i32)"
        ),
        "(local $upd i32) (local $bb i32)",
        |fx| {
            let mut b = format!(
            "    (local.set $upd (i32.or (local.get $all) (f64.ne {r} (f64.load offset=8 (local.get $e))))) (f64.store offset=8 (local.get $e) {r}) (local.set $bb (i32.load offset=16 (local.get $e))) {need}\n",
            r = rev("(local.get $o)")
        );
            for (mark, op, name, e, deps) in &row.binds {
                let test = fx.changed_any(deps);
                let cmd = bind_cmd(fx, *op, &node(*mark), *name, e);
                let _ = writeln!(b, "    (if (i32.or (local.get $upd) {test}) (then {cmd}))");
            }
            b
        },
    );
    // A new row for the record at `$o` (position `$j`) into entry `$e`; with
    // `$place`, put in front of `$ref` once it is filled in, as a branch is
    // (hydration takes over a row at its copy and placing, so they stay
    // together in a batch).
    let create_fn = func(n, prog, &format!("$C{s} (param $p i32) (param $e i32) (param $o i32) (param $j i32) (param $rec i32) (param $ref i32) (param $place i32)"), "(local $bb i32)", |fx| {
        let mut b = format!(
            "    (local.set $bb (call $id_get (local.get $p) (i32.const {so}) (i32.const {size}))) (f64.store (local.get $e) {kv}) (f64.store offset=8 (local.get $e) {r}) (i32.store offset=16 (local.get $e) (local.get $bb)) {need}\n    (call $c2 (i32.const {clone}) (local.get $bb) (i32.const {tpl}))\n",
            kv = key("(local.get $o)", "(local.get $j)"),
            r = rev("(local.get $o)"),
            clone = op::CLONE_TEMPLATE,
            tpl = row.tpl,
        );
        for (mark, ty, h, keyed) in &row.events {
            if *keyed {
                let _ = writeln!(b, "    (call $c3n (i32.const {}) {} (i32.const {ty}) (i32.const {h}) (f64.load (local.get $e)))", op::EVENT_KEY, node(*mark));
            } else {
                let _ = writeln!(b, "    (call $c3 (i32.const {}) {} (i32.const {ty}) (i32.const {h}))", op::EVENT, node(*mark));
            }
        }
        for (mark, op, name, e, _) in &row.binds {
            let _ = writeln!(b, "    {}", bind_cmd(fx, *op, &node(*mark), *name, e));
        }
        let _ = writeln!(b, "    (if (local.get $place) (then (call $c2 (i32.const {}) (local.get $bb) (local.get $ref))))", op::PLACE);
        b
    });
    let main = func(n, prog, &format!("$E{s} (param $p i32) (param $all i32)"),
        "(local $h i32) (local $n i32) (local $d i32) (local $rec i32) (local $st i32) (local $c i32) (local $i i32) (local $oe i32) (local $ne i32) (local $o i32) (local $e i32) (local $bb i32) (local $nst i32) (local $j i32) (local $m i32) (local $tab i32) (local $mask i32) (local $x i32) (local $kv f64) (local $src i32) (local $lo i32) (local $hi i32) (local $ref i32) (local $fl i32) (local $v i32)",
        |fx| {
        let sync = format!("(call $S{s} (local.get $p) (local.get $all) (local.get $e) (local.get $o) (local.get $rec))");
        let create = |place: bool| format!("(call $C{s} (local.get $p) (local.get $e) (local.get $o) (local.get $j) (local.get $rec) (local.get $ref) (i32.const {}))", place as u32);
        // Roots are the first marks (see `tpl::build`).
        debug_assert!(row.roots.iter().enumerate().all(|(i, &r)| r == i as u32));
        let remove = format!(
            "(local.set $bb (i32.load offset=16 (local.get $e))) {need} (call $c3 (i32.const {}) (local.get $bb) (i32.const {size}) (i32.const {})) (call $id_put (local.get $p) (i32.const {so}) (local.get $bb))",
            op::DROP,
            row.roots.len()
        );
        let mut moves = format!("(local.set $bb (i32.load offset=16 (local.get $e))) {need}");
        for r in &row.roots {
            let _ = write!(moves, " (call $c2 (i32.const {}) {} (local.get $ref))", op::PLACE, node(*r));
        }
        let first_root = |e: &str| format!("(i32.add (i32.load offset=16 {e}) (i32.const {}))", row.roots[0] + 1);
        let ref_after = |j: &str| format!(
            "(local.set $ref (if (result i32) (i32.lt_u {j} (local.get $n)) (then {}) (else (i32.const {anchor}))))",
            first_root(&format!("(i32.add (local.get $nst) (i32.mul {j} (i32.const {ENTRY})))"))
        );
        let entry = |base: &str, j: &str| format!("(local.set $e (i32.add (local.get ${base}) (i32.mul {j} (i32.const {ENTRY}))))");
        let rowp = |j: &str| format!("(local.set $o (i32.add (local.get $d) (i32.mul {j} (local.get $rec))))");
        let kj = key("(local.get $o)", "(local.get $j)");
        let mut b = String::new();
        let _ = writeln!(b, "    (local.set $h {})", handle(k));
        let _ = writeln!(b, "    (if (local.get $h) (then (local.set $n (i32.load (local.get $h))) (local.set $d (i32.load offset=8 (local.get $h))) (local.set $rec (i32.load offset=12 (local.get $h)))))");
        let _ = writeln!(b, "    (local.set $st (i32.load offset={so} (local.get $p))) (local.set $c (i32.load offset={} (local.get $p)))", so + 4);
        // The free-ID list; IDs freed in earlier batches are usable now.
        let _ = writeln!(b, "    (local.set $fl (i32.load offset={} (local.get $p)))", so + 8);
        let _ = writeln!(b, "    (if (i32.eqz (local.get $fl)) (then (local.set $fl (call $malloc (i32.const 76))) (i32.store (local.get $fl) (i32.const 16)) (i32.store offset={} (local.get $p) (local.get $fl))))", so + 8);
        let _ = writeln!(b, "    (i32.store offset=8 (local.get $fl) (i32.load offset=4 (local.get $fl)))");
        // Only rows written by handlers (`arr[i].f = v`), none added, moved or
        // removed, and no other value the rows read: those rows alone.
        let reads = fx.changed_any(&site.reads);
        let _ = writeln!(b, "    (local.set $lo (i32.load offset={} (local.get $p))) (local.set $hi (i32.load offset={} (local.get $p)))", so + 12, so + 16);
        let _ = writeln!(b, "    (i32.store offset={} (local.get $p) (i32.const -1)) (i32.store offset={} (local.get $p) (i32.const 0))", so + 12, so + 16);
        let _ = writeln!(b, "    (block $full");
        let _ = writeln!(b, "      (br_if $full (i32.or (i32.or (local.get $all) (i32.load8_u offset={} (local.get $p))) (i32.or {reads} (i32.ne (local.get $c) (local.get $n)))))", n * 10 + k);
        let _ = writeln!(b, "      (br_if $full (i32.or (i32.eqz (local.get $n)) (i32.gt_u (local.get $lo) (local.get $hi))))");
        let _ = writeln!(b, "      (if (i32.ge_u (local.get $hi) (local.get $n)) (then (local.set $hi (i32.sub (local.get $n) (i32.const 1)))))");
        let _ = writeln!(b, "      (local.set $j (local.get $lo)) (block $x (loop $l (br_if $x (i32.gt_u (local.get $j) (local.get $hi)))");
        let _ = writeln!(b, "        {} {}", entry("st", "(local.get $j)"), rowp("(local.get $j)"));
        let _ = writeln!(b, "        (br_if $full (f64.ne (f64.load (local.get $e)) {kj}))");
        let _ = writeln!(b, "        {sync}");
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "      (return))");
        // Same keys at the start and at the end: values only.
        let _ = writeln!(b, "    (block $x (loop $l (br_if $x (i32.or (i32.ge_u (local.get $i) (local.get $c)) (i32.ge_u (local.get $i) (local.get $n))))");
        let _ = writeln!(b, "      (local.set $j (local.get $i)) {} {}", entry("st", "(local.get $i)"), rowp("(local.get $i)"));
        let _ = writeln!(b, "      (br_if $x (f64.ne (f64.load (local.get $e)) {kj}))");
        let _ = writeln!(b, "      {sync}");
        let _ = writeln!(b, "      (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "    (local.set $oe (local.get $c)) (local.set $ne (local.get $n))");
        let _ = writeln!(b, "    (block $x (loop $l (br_if $x (i32.or (i32.le_u (local.get $oe) (local.get $i)) (i32.le_u (local.get $ne) (local.get $i))))");
        let _ = writeln!(b, "      (local.set $j (i32.sub (local.get $ne) (i32.const 1))) {} {}", entry("st", "(i32.sub (local.get $oe) (i32.const 1))"), rowp("(local.get $j)"));
        let _ = writeln!(b, "      (br_if $x (f64.ne (f64.load (local.get $e)) {kj}))");
        let _ = writeln!(b, "      {sync}");
        let _ = writeln!(b, "      (local.set $oe (i32.sub (local.get $oe) (i32.const 1))) (local.set $ne (i32.sub (local.get $ne) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "    (if (i32.and (i32.eq (local.get $oe) (local.get $i)) (i32.eq (local.get $ne) (local.get $i))) (then (return)))");
        // The rows change: new entries (the same at both ends).
        let _ = writeln!(b, "    (if (local.get $n) (then (local.set $nst (call $malloc (i32.mul (local.get $n) (i32.const {ENTRY}))))))");
        let _ = writeln!(b, "    (memory.copy (local.get $nst) (local.get $st) (i32.mul (local.get $i) (i32.const {ENTRY})))");
        let _ = writeln!(b, "    (memory.copy (i32.add (local.get $nst) (i32.mul (local.get $ne) (i32.const {ENTRY}))) (i32.add (local.get $st) (i32.mul (local.get $oe) (i32.const {ENTRY}))) (i32.mul (i32.sub (local.get $c) (local.get $oe)) (i32.const {ENTRY})))");
        let _ = writeln!(b, "    (if (i32.eq (local.get $oe) (local.get $i)) (then");
        // Only new rows: in order, in front of the row after them.
        let _ = writeln!(b, "      {}", ref_after("(local.get $ne)"));
        let _ = writeln!(b, "      (local.set $j (local.get $i)) (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $ne)))");
        let _ = writeln!(b, "        {} {} {}", entry("nst", "(local.get $j)"), rowp("(local.get $j)"), create(true));
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "    ) (else (if (i32.eq (local.get $ne) (local.get $i)) (then");
        // Only removed rows.
        let _ = writeln!(b, "      (local.set $j (local.get $i)) (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $oe)))");
        let _ = writeln!(b, "        {} {remove}", entry("st", "(local.get $j)"));
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "    ) (else");
        // Both: the old rows by key (open addressing), …
        let _ = writeln!(b, "      (local.set $m (i32.sub (local.get $ne) (local.get $i)))");
        let _ = writeln!(b, "      (local.set $mask (i32.const 15)) (block $x (loop $l (br_if $x (i32.gt_u (local.get $mask) (i32.shl (i32.sub (local.get $oe) (local.get $i)) (i32.const 1)))) (local.set $mask (i32.or (i32.shl (local.get $mask) (i32.const 1)) (i32.const 1))) (br $l)))");
        let _ = writeln!(b, "      (local.set $tab (call $malloc (i32.shl (i32.add (local.get $mask) (i32.const 1)) (i32.const 4))))");
        let _ = writeln!(b, "      (memory.fill (local.get $tab) (i32.const 255) (i32.shl (i32.add (local.get $mask) (i32.const 1)) (i32.const 4)))");
        let _ = writeln!(b, "      (local.set $j (local.get $i)) (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $oe)))");
        let _ = writeln!(b, "        {} (i32.store offset=20 (local.get $e) (i32.const 0)) (local.set $kv (f64.load (local.get $e)))", entry("st", "(local.get $j)"));
        let _ = writeln!(b, "        (call $tab_put (local.get $tab) (local.get $mask) (local.get $kv) (local.get $j))");
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        // … each new position takes its old row (or a new one), …
        let _ = writeln!(b, "      (local.set $src (call $malloc (i32.shl (local.get $m) (i32.const 2))))");
        let _ = writeln!(b, "      (local.set $j (local.get $i)) (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $ne)))");
        let _ = writeln!(b, "        {} (local.set $kv {kj})", rowp("(local.get $j)"));
        let _ = writeln!(b, "        (local.set $v (call $tab_get (local.get $tab) (local.get $mask) (local.get $kv)))");
        let _ = writeln!(b, "        (if (i32.ge_s (local.get $v) (i32.const 0)) (then {} (if (i32.load offset=20 (local.get $e)) (then (local.set $v (i32.const -1))))))", entry("st", "(local.get $v)"));
        let _ = writeln!(b, "        (i32.store (i32.add (local.get $src) (i32.shl (i32.sub (local.get $j) (local.get $i)) (i32.const 2))) (local.get $v))");
        let _ = writeln!(b, "        (if (i32.ge_s (local.get $v) (i32.const 0)) (then");
        let _ = writeln!(b, "          (i32.store offset=20 (local.get $e) (i32.const 1)) (memory.copy (i32.add (local.get $nst) (i32.mul (local.get $j) (i32.const {ENTRY}))) (local.get $e) (i32.const {ENTRY}))");
        let _ = writeln!(b, "          {} {sync}", entry("nst", "(local.get $j)"));
        let _ = writeln!(b, "        ) (else {} {}))", entry("nst", "(local.get $j)"), create(false));
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        // … the old rows nobody took go, …
        let _ = writeln!(b, "      (local.set $j (local.get $i)) (block $x (loop $l (br_if $x (i32.ge_u (local.get $j) (local.get $oe)))");
        let _ = writeln!(b, "        {} (if (i32.eqz (i32.load offset=20 (local.get $e))) (then {remove}))", entry("st", "(local.get $j)"));
        let _ = writeln!(b, "        (local.set $j (i32.add (local.get $j) (i32.const 1))) (br $l)))");
        // … the longest run of kept rows already in order stays (marked -2), …
        let _ = writeln!(b, "      (call $lis (local.get $src) (local.get $m))");
        // … and the others go in place, from the end.
        let _ = writeln!(b, "      (local.set $j (local.get $ne)) (block $x (loop $l (br_if $x (i32.le_u (local.get $j) (local.get $i)))");
        let _ = writeln!(b, "        (local.set $j (i32.sub (local.get $j) (i32.const 1))) {} {}", ref_after("(i32.add (local.get $j) (i32.const 1))"), entry("nst", "(local.get $j)"));
        let _ = writeln!(b, "        (local.set $v (i32.load (i32.add (local.get $src) (i32.shl (i32.sub (local.get $j) (local.get $i)) (i32.const 2)))))");
        let _ = writeln!(b, "        (if (i32.eq (local.get $v) (i32.const -1)) (then (local.set $bb (i32.load offset=16 (local.get $e))) {need} (call $c2 (i32.const {}) (local.get $bb) (local.get $ref))))", op::PLACE);
        let _ = writeln!(b, "        (if (i32.ge_s (local.get $v) (i32.const 0)) (then {moves}))");
        let _ = writeln!(b, "        (br $l)))");
        let _ = writeln!(b, "      (call $mfree (local.get $tab) (i32.shl (i32.add (local.get $mask) (i32.const 1)) (i32.const 4)))");
        let _ = writeln!(b, "      (call $mfree (local.get $src) (i32.shl (local.get $m) (i32.const 2)))");
        let _ = writeln!(b, "    ))))");
        let _ = writeln!(b, "    (if (local.get $st) (then (call $mfree (local.get $st) (i32.mul (local.get $c) (i32.const {ENTRY})))))");
        let _ = writeln!(b, "    (i32.store offset={so} (local.get $p) (local.get $nst)) (i32.store offset={} (local.get $p) (local.get $n))", so + 4);
        b
    });
    format!("{sync_fn}{create_fn}{main}")
}

fn writers() -> String {
    WRITERS
        .iter()
        .map(|f| {
            // `$cmd` counts the bytes after the header.
            f.replace("CMD_END_8", &(CMD_AREA - HEADER - 8).to_string())
                .replace("CMD_END_12", &(CMD_AREA - HEADER - 12).to_string())
                .replace("CMD_END_16", &(CMD_AREA - HEADER - 16).to_string())
                .replace("CMD_END_20", &(CMD_AREA - HEADER - 20).to_string())
                .replace("NUM_END", &(CMD_AREA + NUM_AREA).to_string())
                .replace("CMD_AREA", &CMD_AREA.to_string())
        })
        .collect()
}

pub fn emit(prog: &Program) -> String {
    let n = prog.n;
    // values (8n) · changed flags (n) · reshaped flags (n) · rows moved,
    // added or removed (n, for the lists the module builds) · per `{#if}`
    // built by the module: its branch and region (two i32) · per `{#each}`:
    // entries, their count, free IDs, the range of rows written, unused
    // (six i32) · the next row ID
    let each_at = n * 11 + 8 * prog.ifs.len() as u32;
    LISTS.with(|l| l.set(!prog.eachs.is_empty()));
    let idn = each_at + 24 * prog.eachs.len() as u32;
    let frame = if prog.eachs.is_empty() {
        each_at
    } else {
        idn + 8
    }
    .max(16);
    let mut w = String::new();
    let _ = writeln!(w, "(module");
    if !prog.eachs.is_empty() {
        // Applies the commands so far when the lanes are full (large lists).
        let _ = writeln!(w, "  (import \"w\" \"f\" (func $flush (param i32)))");
    }
    let _ = writeln!(w, "  (memory {} 2)", ex("memory"));
    let _ = writeln!(w, "  (global $top (mut i32) (i32.const {HEAP}))");
    let _ = writeln!(w, "  (global $cmd (mut i32) (i32.const 0))");
    let _ = writeln!(w, "  (global $num (mut i32) (i32.const {CMD_AREA}))");
    // Command-lane header: magic and format version; the runtime checks them once.
    let header: String = [MAGIC, FORMAT_VERSION]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("\\{b:02x}"))
        .collect();
    let _ = writeln!(w, "  (data (i32.const 0) \"{header}\")");
    let _ = writeln!(w, "  (global $rev (mut f64) (f64.const 0))");
    let _ = writeln!(w, "  (global $rk (mut i32) (i32.const 0))");
    let _ = writeln!(w, "  (global $rkcap (mut i32) (i32.const 0))");
    w.push_str(
        &RUNTIME
            .replace("offset=BUCKETS", &format!("offset={BUCKETS}"))
            .replace("CMD_AREA", &CMD_AREA.to_string())
            .replace("offset=FLAGS", &format!("offset={}", n * 8))
            .replace("RESHAPED", &op::ARRAY_RESHAPED.to_string())
            .replace("offset=FULLFLAGS", &format!("offset={}", n * 9))
            .replace(
                " (call $shape (local.get $p) (local.get $k))",
                if prog.eachs.is_empty() {
                    ""
                } else {
                    " (call $shape (local.get $p) (local.get $k))"
                },
            ),
    );
    if prog.loops.iter().any(|l| matches!(&l.kind, LoopKind::SortNew(c) | LoopKind::SortInPlace(c) if crate::sort_keys(c).is_some())) {
        w.push_str(KSORT);
    }
    if !prog.eachs.is_empty() {
        w.push_str(
            &ROW_IDS
                .replace("offset=IDN", &format!("offset={idn}"))
                .replace("CMD_LIMIT", &(CMD_AREA - HEADER).to_string())
                .replace("NUM_END", &(CMD_AREA + NUM_AREA).to_string())
                .replace("offset=SHAPEFLAGS", &format!("offset={}", n * 10)),
        );
        for s in 0..prog.eachs.len() {
            w.push_str(&each_site(n, prog, s, each_at + 24 * s as u32));
        }
    }
    let _ = writeln!(
        w,
        "  (func {} (result i32) (call $malloc (i32.const {frame})))",
        ex("alloc")
    );
    if prog.ranks != 0 {
        // Room for the rank table of `n` string ids; the runtime fills it.
        let _ = writeln!(
            w,
            "  (func {} (result i32) (i32.const {}))",
            ex("rank_kinds"),
            prog.ranks
        );
        let _ = write!(w, "  (func {} (param $n i32)", ex("rank_table"));
        w.push_str(
            " (result i32)\n    (if (i32.gt_u (local.get $n) (global.get $rkcap)) (then\n      (if (global.get $rkcap) (then (call $mfree (global.get $rk) (i32.shl (global.get $rkcap) (i32.const 3)))))\n      (global.set $rkcap (i32.add (i32.shl (local.get $n) (i32.const 1)) (i32.const 64)))\n      (global.set $rk (call $malloc (i32.shl (global.get $rkcap) (i32.const 3))))))\n    (global.get $rk))\n",
        );
    }
    let mut free_body = String::new();
    for k in &prog.array_slots {
        let _ = write!(
            free_body,
            "(if {h} (then (call $arr_free {h})))",
            h = handle(*k)
        );
    }
    for s in 0..prog.eachs.len() as u32 {
        let so = each_at + 24 * s;
        let _ = write!(
            free_body,
            "(if (i32.load offset={so} (local.get $p)) (then (call $mfree (i32.load offset={so} (local.get $p)) (i32.mul (i32.load offset={} (local.get $p)) (i32.const {ENTRY}))))) (if (i32.load offset={} (local.get $p)) (then (call $mfree (i32.load offset={} (local.get $p)) (i32.add (i32.const 12) (i32.shl (i32.load (i32.load offset={} (local.get $p))) (i32.const 2))))))",
            so + 4, so + 8, so + 8, so + 8
        );
    }
    let _ = writeln!(
        w,
        "  (func {} (param $p i32) {free_body} (call $mfree (local.get $p) (i32.const {frame})))",
        ex("free")
    );

    // Loop functions.
    for (id, l) in prog.loops.iter().enumerate() {
        let mut params: String = (0..l.nargs)
            .map(|i| format!("(param $l{i} f64)"))
            .collect::<Vec<_>>()
            .join(" ");
        for j in 1..=l.outers {
            params.push_str(&format!(" (param $e{j} i32)"));
        }
        let header = format!("$L{id} (param $p i32) {params} (result f64)");
        let mut extra = "(local $h i32) (local $o i32) (local $end i32) (local $rec i32) (local $r f64) (local $j f64) (local $w i32) (local $d i32) (local $nh i32) (local $q i32)".to_string();
        if matches!(l.kind, LoopKind::SortNew(_) | LoopKind::SortInPlace(_)) {
            extra.push_str(SORT_LOCALS);
        }
        let extra = extra.as_str();
        w.push_str(&func(n, prog, &header, extra, |fx| {
            let mut b = format!(
                "    (local.set $h {})\n    (local.set $rec (i32.load offset=12 (local.get $h)))\n    (local.set $o (i32.load offset=8 (local.get $h)))\n    (local.set $d (local.get $o))\n    (local.set $end (i32.add (local.get $o) (i32.mul (i32.load (local.get $h)) (local.get $rec))))\n",
                handle(l.slot)
            );
            let preds = if l.preds.is_empty() {
                "(i32.const 1)".to_string()
            } else {
                let ps: Vec<String> = l.preds.iter().map(|p| format!("(f64.ne {} (f64.const 0))", fx.e(p))).collect();
                ps.into_iter().reduce(|a, c| format!("(i32.and {a} {c})")).unwrap()
            };
            let (init, body, finish) = match &l.kind {
                LoopKind::Count => ("(local.set $r (f64.const 0))".to_string(), "(local.set $r (f64.add (local.get $r) (f64.const 1)))".to_string(), String::new()),
                LoopKind::Some(q) => (
                    "(local.set $r (f64.const 0))".into(),
                    format!("(if (f64.ne {} (f64.const 0)) (then (local.set $r (f64.const 1)) (br $done)))", fx.e(q)),
                    String::new(),
                ),
                LoopKind::Every(q) => (
                    "(local.set $r (f64.const 1))".into(),
                    format!("(if (f64.eq {} (f64.const 0)) (then (local.set $r (f64.const 0)) (br $done)))", fx.e(q)),
                    String::new(),
                ),
                LoopKind::FindIndex(q) => (
                    "(local.set $r (f64.const -1)) (local.set $j (f64.const 0))".into(),
                    format!(
                        "(if (f64.ne {} (f64.const 0)) (then (local.set $r (local.get $j)) (br $done))) (local.set $j (f64.add (local.get $j) (f64.const 1)))",
                        fx.e(q)
                    ),
                    String::new(),
                ),
                LoopKind::Reduce { init, body } => (format!("(local.set $r {})", fx.e(init)), format!("(local.set $r {})", fx.e(body)), String::new()),
                LoopKind::FilterNew => (
                    format!("(local.set $nh (call $arr_new (i32.const {}) (i32.const 0)))", l.nf),
                    "(local.set $q (call $arr_push (local.get $nh))) (memory.copy (local.get $q) (local.get $o) (local.get $rec))".into(),
                    "(local.set $r (f64.convert_i32_u (local.get $nh)))".into(),
                ),
                LoopKind::MapNew { fields, out_nf } => {
                    let mut body = "(local.set $q (call $arr_push (local.get $nh)))".to_string();
                    for (i, f) in fields.iter().enumerate() {
                        let v = fx.e(f);
                        let _ = write!(body, " (f64.store offset={} (local.get $q) {v})", i * 8);
                    }
                    (
                        format!("(local.set $nh (call $arr_new (i32.const {out_nf}) (i32.const 0)))"),
                        body,
                        "(local.set $r (f64.convert_i32_u (local.get $nh)))".into(),
                    )
                }
                LoopKind::SortNew(cmp) => (
                    format!("(local.set $nh (call $arr_new (i32.const {}) (i32.const 0)))", l.nf),
                    "(local.set $q (call $arr_push (local.get $nh))) (memory.copy (local.get $q) (local.get $o) (local.get $rec))".into(),
                    format!("{} (local.set $r (f64.convert_i32_u (local.get $nh)))", fx.sort(cmp, "$nh")),
                ),
                LoopKind::SortInPlace(cmp) => (String::new(), String::new(), format!("{} {}", fx.sort(cmp, "$h"), reshaped(l.slot))),
                LoopKind::Compact => (
                    "(local.set $w (local.get $d)) (local.set $r (f64.const 0))".into(),
                    "(if (i32.ne (local.get $w) (local.get $o)) (then (memory.copy (local.get $w) (local.get $o) (local.get $rec)))) (local.set $w (i32.add (local.get $w) (local.get $rec)))".into(),
                    format!(
                        "(i32.store (local.get $h) (i32.div_u (i32.sub (local.get $w) (local.get $d)) (local.get $rec))) {}",
                        reshaped(l.slot)
                    ),
                ),
            };
            let _ = write!(
                b,
                "    {init}\n    (block $done (loop $next\n      (br_if $done (i32.ge_u (local.get $o) (local.get $end)))\n      (if {preds} (then {body}))\n      (local.set $o (i32.add (local.get $o) (local.get $rec)))\n      (br $next)))\n    {finish}\n    (local.get $r)\n"
            );
            b
        }));
    }

    w.push_str(&func(n, prog, "$propagate (param $p i32)", "", |fx| {
        let mut b = String::new();
        for (k, e, deps, arr) in &prog.deriveds {
            if !deps.is_empty() {
                // Delta-maintained: only a reshaped source needs a full pass.
                let test = match prog.incr.iter().find(|x| x.d == *k) {
                    Some(x) => format!("(i32.load8_u offset={} (local.get $p))", n * 9 + x.src),
                    None => fx.changed_any(deps),
                };
                let v = fx.e(e);
                let _ = writeln!(b, "    (if {test} (then {}))", write_value(*k, *arr, &v));
            }
        }
        b
    }));
    let ifs_locals = if prog.ifs.is_empty() {
        ""
    } else {
        "(local $bi i32) (local $cur i32) (local $bb i32)"
    };
    w.push_str(&func(n, prog, "$bindings (param $p i32) (param $all i32)", ifs_locals, |fx| {
        let mut b = String::new();
        for (node, op, name, e, deps) in &prog.bindings {
            let test = fx.changed_any(deps);
            let cmd = bind_cmd(fx, *op, &format!("(i32.const {node})"), *name, e);
            let _ = writeln!(b, "    (if (i32.or (local.get $all) {test}) (then {cmd}))");
        }
        for (s, site) in prog.ifs.iter().enumerate() {
            if_site(fx, site, n * 11 + 8 * s as u32, &mut b);
        }
        for (s, site) in prog.eachs.iter().enumerate() {
            let mut deps = site.reads.clone();
            deps.push(site.slot);
            let _ = writeln!(b, "    (if (i32.or (local.get $all) {}) (then (call $E{s} (local.get $p) (local.get $all))))", fx.changed_any(&deps));
        }
        b
    }));
    w.push_str(&func(n, prog, "$commit (param $p i32)", "(local $k i32)", |_| {
        let mut b = String::from("    (call $propagate (local.get $p))\n    (call $bindings (local.get $p) (i32.const 0))\n");
        // NOTIFY each changed slot (a loop: smaller than one test per slot, as fast).
        if n > 0 {
            let _ = writeln!(
                b,
                "    (loop $nk (if (i32.load8_u offset={} (i32.add (local.get $p) (local.get $k))) (then (call $c1 (i32.const {}) (local.get $k)))) (br_if $nk (i32.lt_u (local.tee $k (i32.add (local.get $k) (i32.const 1))) (i32.const {n}))))",
                n * 8,
                op::NOTIFY
            );
        }
        let _ = writeln!(b, "    (memory.fill (i32.add (local.get $p) (i32.const {})) (i32.const 0) (i32.const {}))", n * 8, n * 3);
        b
    }));
    w.push_str(&func(n, prog, &format!("{} (param $p i32)", ex("init")), "(local $h i32) (local $q i32)", |fx| {
        let mut b = String::new();
        // No branch built yet (-1 is "no branch"), region 0.
        for s in 0..prog.ifs.len() as u32 {
            let _ = writeln!(b, "    (i64.store offset={} (local.get $p) (i64.const 4294967294))", n * 11 + 8 * s);
        }
        if !prog.eachs.is_empty() {
            let _ = writeln!(b, "    (i32.store offset={idn} (local.get $p) (i32.const {}))", prog.first_row_id);
            for s in 0..prog.eachs.len() as u32 {
                // No rows written since the last batch (an empty range).
                let _ = writeln!(b, "    (i32.store offset={} (local.get $p) (i32.const -1))", each_at + 24 * s + 12);
            }
        }
        for init in &prog.inits {
            match init {
                Init::Scalar(k, e) => {
                    let _ = writeln!(b, "    (f64.store offset={} (local.get $p) {})", k * 8, fx.e(e));
                }
                Init::Array(k, nf, rows) => {
                    let _ = writeln!(b, "    (local.set $h (call $arr_new (i32.const {nf}) (i32.const 0)))");
                    let _ = writeln!(b, "    (f64.store offset={} (local.get $p) (f64.convert_i32_u (local.get $h)))", k * 8);
                    for row in rows {
                        let _ = write!(b, "    (local.set $q (call $arr_push (local.get $h)))");
                        for (i, v) in row.iter().enumerate() {
                            let _ = write!(b, " (f64.store offset={} (local.get $q) {})", i * 8, fx.e(v));
                        }
                        b.push('\n');
                    }
                }
            }
        }
        for (k, e, _, _) in &prog.deriveds {
            let _ = writeln!(b, "    (f64.store offset={} (local.get $p) {})", k * 8, fx.e(e));
        }
        b
    }));
    let _ = writeln!(
        w,
        "  (func {} (param $p i32) (call $bindings (local.get $p) (i32.const 1)))",
        ex("render")
    );
    let _ = writeln!(
        w,
        "  (func {} (param $p i32) (param $k i32) (param $v f64) (call $write (local.get $p) (local.get $k) (local.get $v)) (call $commit (local.get $p)))",
        ex("set")
    );
    for name in ["get", "cmd_len", "clear"] {
        let _ = writeln!(w, "  (export \"{}\" (func ${name}))", export_name(name));
    }
    // Arrays cross to and from JS only in modules that have array slots.
    if !prog.array_slots.is_empty() {
        let _ = writeln!(
            w,
            "  (func {} (param $p i32) (param $k i32) (param $h i32) (call $write_arr (local.get $p) (local.get $k) (f64.convert_i32_u (local.get $h))) (call $commit (local.get $p)))",
            ex("set_arr")
        );
        for name in ["arr_new", "arr_len", "arr_data"] {
            let _ = writeln!(w, "  (export \"{}\" (func ${name}))", export_name(name));
        }
    }
    for (i, h) in prog.handlers.iter().enumerate() {
        let params: String = (0..h.nparams)
            .map(|j| format!("(param $l{j} f64)"))
            .collect::<Vec<_>>()
            .join(" ");
        let locals: String = (h.nparams..h.nlocals)
            .map(|j| format!("(local $l{j} f64)"))
            .collect::<Vec<_>>()
            .join(" ");
        w.push_str(&func(
            n,
            prog,
            &format!("{} (param $p i32) {params}", ex(&format!("h{i}"))),
            &format!("{locals} (local $q i32) (local $o i32)"),
            |fx| {
                let mut b = String::from("    ");
                h.body.iter().for_each(|s| fx.s(s, &mut b));
                b.push_str("\n    (call $commit (local.get $p))\n");
                b
            },
        ));
    }
    w.push_str(&writers());
    w.push_str(")\n");
    shake(&w)
}

/// Keeps only the functions and globals the module can reach: everything is
/// reached from the exports, the memory and the data, through `call`,
/// `global.get` / `global.set` and `(func $x)` in export entries. A module that
/// uses no arrays then carries none of the array code, and so on.
fn shake(module: &str) -> String {
    use std::collections::{HashMap, HashSet};

    /// Top-level fields of `(module …)`, as text.
    fn fields(m: &str) -> Vec<&str> {
        let b = m.as_bytes();
        let (mut out, mut depth, mut start, mut i) = (Vec::new(), 0usize, 0usize, 0usize);
        while i < b.len() {
            match b[i] {
                b'"' => {
                    i += 1;
                    while b[i] != b'"' {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                }
                b';' if b.get(i + 1) == Some(&b';') => {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                }
                b'(' => {
                    depth += 1;
                    if depth == 2 {
                        start = i;
                    }
                }
                b')' => {
                    if depth == 2 {
                        out.push(&m[start..=i]);
                    }
                    depth -= 1;
                }
                _ => {}
            }
            i += 1;
        }
        out
    }
    fn ident(s: &str) -> &str {
        let end = s
            .find(|c: char| !(c.is_ascii_alphanumeric() || "$_.".contains(c)))
            .unwrap_or(s.len());
        &s[..end]
    }
    /// The function or global a field declares under a name, if it is not exported there.
    fn removable(f: &str) -> Option<&str> {
        let rest = f
            .strip_prefix("(func ")
            .or_else(|| f.strip_prefix("(global "))?;
        if !rest.starts_with('$') {
            return None;
        }
        let name = ident(rest);
        (!rest[name.len()..].trim_start().starts_with("(export")).then_some(name)
    }
    fn refs(f: &str) -> impl Iterator<Item = &str> {
        ["(call $", "global.get $", "global.set $", "(func $"]
            .into_iter()
            .flat_map(move |pat| {
                f.match_indices(pat)
                    .map(move |(at, _)| ident(&f[at + pat.len() - 1..]))
            })
    }

    let all = fields(module);
    let named: HashMap<&str, &str> = all
        .iter()
        .filter_map(|f| removable(f).map(|n| (n, *f)))
        .collect();
    let mut live: HashSet<&str> = HashSet::new();
    let mut todo: Vec<&str> = all
        .iter()
        .filter(|f| removable(f).is_none())
        .copied()
        .collect();
    while let Some(f) = todo.pop() {
        for r in refs(f) {
            if let Some(g) = named.get(r) {
                if live.insert(r) {
                    todo.push(g);
                }
            }
        }
    }
    let mut out = String::from("(module\n");
    for f in all {
        if removable(f).is_none_or(|n| live.contains(n)) {
            out.push_str("  ");
            out.push_str(f);
            out.push('\n');
        }
    }
    out.push_str(")\n");
    out
}

pub fn parse(wat: &str) -> Vec<u8> {
    let bytes = ::wat::parse_str(wat)
        .unwrap_or_else(|e| panic!("internal error: generated WAT is invalid: {e}\n{wat}"));
    strip_custom_sections(&bytes)
}

/// Drops custom sections (the `name` section the text format generates):
/// nothing reads them, and they are a fifth of a small module.
fn strip_custom_sections(bytes: &[u8]) -> Vec<u8> {
    fn leb(b: &[u8], mut i: usize) -> (usize, usize) {
        let (mut v, mut shift) = (0usize, 0);
        loop {
            let x = b[i];
            i += 1;
            v |= ((x & 0x7f) as usize) << shift;
            shift += 7;
            if x < 0x80 {
                return (v, i);
            }
        }
    }
    let mut out = bytes[..8].to_vec();
    let mut i = 8;
    while i < bytes.len() {
        let (len, body) = leb(bytes, i + 1);
        let end = body + len;
        if bytes[i] != 0 {
            out.extend_from_slice(&bytes[i..end]);
        }
        i = end;
    }
    out
}
