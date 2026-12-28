//! WASM backend (v0).
//!
//! Compiles the part of a component that is numeric — `i32` / `f64` /
//! `boolean` states, the `$derived` values computed from them, event
//! handlers that only update them, and root-level text and attributes that
//! display them — into one WebAssembly module per component type.
//!
//! Everything else keeps running in the JS backend and reads WASM values
//! through proxy signals, so the two halves form one dependency graph.
//!
//! ```text
//! linear memory
//!   [0, 64 KiB)      command lane (u32): header {magic, version, —}, then
//!                    commands in the ByteMod command format (the `bytemod-proto`
//!                    crate, github.com/me-you/bytemod); `cmd_len()` gives the
//!                    number of command words
//!   [64 KiB, 96 KiB) number lane (f64): numbers the commands refer to
//!   [96 KiB, …)      one frame per component instance:
//!                      slot k  : f64 at frame + 8k
//!                      changed : u8  at frame + 8N + k
//!                    freed frames are reused through a free list
//!
//! array records: one f64 per field, then a revision number that changes
//! whenever the record is written; `{#each}` redraws only rows whose
//! revision changed
//!
//! one transaction (an event handler, or a write from JS)
//!   statements → $write(slot, v)          stores only if the value changed
//!   $propagate  deriveds in static topological order, recomputed only if a
//!               dependency changed, and marked changed only if their value did
//!   $bindings   commands for root text / attributes whose inputs changed
//!   $notify     NOTIFY(slot) for each changed slot, so JS-side readers update
//! ```

mod js;
mod tpl;
mod tree;
mod wat;

use std::collections::HashMap;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::SourceType;
use wingfold_ir::*;
use wingfold_syntax::Script;

use tree::{
    coerce, compile_arrow, compile_body, compile_expr, Arith, Cmp, Cx, LoopFn, LoopKind, Strings,
    StructDef, E, S,
};

/// The command head words Wingfold writes, from the ByteMod format (`bytemod-proto`).
/// `packages/runtime/src/ops.ts` has the same values for the JS side (`e2e/bytemod.test.mjs`
/// checks them against `@bytemod/applier`).
///
/// One command is a head word followed by its arguments, all `u32`. Core
/// commands have the opcode alone in the head; user-defined commands (Wingfold's
/// own, 0xC0–0xEF) also carry their argument count in bits 8–31, so the head word
/// of each of them is a constant.
pub mod op {
    use bytemod_proto::op as bm;

    /// `node, text:str` — text from string-table entry `text`.
    pub const SET_TEXT: u32 = bm::SET_TEXT as u32;
    /// `node, value:num` — text from number-lane entry `value`.
    pub const SET_TEXT_NUM: u32 = bm::SET_TEXT_NUM as u32;
    /// `node, name:str, value:str`
    pub const SET_ATTR: u32 = bm::SET_ATTR as u32;
    /// `node, value` — text "true" / "false".
    pub const SET_TEXT_BOOL: u32 = bm::SET_TEXT_BOOL as u32;
    /// `node, name:str, value:num`
    pub const SET_ATTR_NUM: u32 = bm::SET_ATTR_NUM as u32;
    /// `node, name:str, value` — add (≠ 0, empty value) or remove the attribute.
    pub const SET_ATTR_BOOL: u32 = bm::SET_ATTR_BOOL as u32;
    /// Head word of a user-defined command: its code, and the argument count in bits 8–31.
    const fn host(n: u8, args: u32) -> u32 {
        (bm::HOST_FIRST + n) as u32 | (args << 8)
    }
    /// `slot` changed: refresh its JS proxy and wake JS readers.
    pub const NOTIFY: u32 = host(0, 1);
    /// `slot, row:num` — record `row` of array slot `slot` was written in place.
    pub const ROW_CHANGED: u32 = host(1, 2);
    /// `slot` — the array gained, lost or reordered records, or was replaced.
    pub const ARRAY_RESHAPED: u32 = host(2, 1);
    /// `node, ref` — put `node` (a fragment: its contents) in front of `ref`,
    /// in `ref`'s parent at that moment (a block's parent changes: first the
    /// fragment it is built in, then the page).
    pub const PLACE: u32 = host(3, 2);
    /// `node, type:str, handler` — on `type` events at `node`, run the handler.
    pub const EVENT: u32 = host(4, 3);
    /// `node, type:str, handler, key:num` — on `type` events at `node`, run
    /// the handler with the row's key.
    pub const EVENT_KEY: u32 = host(6, 4);
    /// `node, ids, roots` — a list row goes: take out its top-level nodes
    /// (IDs `node + 1` …, `roots` of them) and release IDs `node` … `node +
    /// ids - 1` (one command instead of REMOVE / FREE_TREE per node).
    pub const DROP: u32 = host(5, 3);
    /// Structure, from the core operations.
    pub const CLONE_TEMPLATE: u32 = bm::CLONE_TEMPLATE as u32;
    pub const REMOVE: u32 = bm::REMOVE as u32;
    pub const FREE: u32 = bm::FREE as u32;
    pub const FREE_TREE: u32 = bm::FREE_TREE as u32;
}

/// What a module exports, in the order of their export names: export `i` of
/// this list is the letter `'a' + i` ("a" for `memory`, "b" for `alloc`, …),
/// and handler `h<i>` is exported as the decimal `i`. Short names keep the
/// export section small. The runtime calls them by these names (`WasmExports`
/// in `packages/runtime/src/index.ts`), and the JS engine (`js.rs`) has the same.
///
/// `set_arr`, `arr_new`, `arr_len` and `arr_data` exist only in modules with
/// array slots, `rank_kinds` and `rank_table` only in modules that rank strings.
pub const EXPORTS: [&str; 15] = [
    "memory",
    "alloc",
    "free",
    "init",
    "render",
    "set",
    "get",
    "cmd_len",
    "clear",
    "set_arr",
    "arr_new",
    "arr_len",
    "arr_data",
    "rank_kinds",
    "rank_table",
];

/// The name a module exports `name` under (see [`EXPORTS`]).
pub fn export_name(name: &str) -> String {
    if let Some(i) = name.strip_prefix('h').and_then(|i| i.parse::<u32>().ok()) {
        return i.to_string();
    }
    let i = EXPORTS
        .iter()
        .position(|e| *e == name)
        .unwrap_or_else(|| panic!("internal error: unknown export {name}"));
    char::from(b'a' + i as u8).to_string()
}

/// Bytes of the command lane (header included).
const CMD_AREA: u32 = 65536;
/// Bytes of the number lane, right after the command lane.
const NUM_AREA: u32 = 32768;
/// Command-lane header: magic ("BMOD"), format version, and a word left
/// unused in memory (the runtime asks `cmd_len()` for the command words).
const MAGIC: u32 = bytemod_proto::MAGIC;
const FORMAT_VERSION: u32 = bytemod_proto::VERSION;
const HEADER: u32 = (bytemod_proto::HEADER_WORDS * 4) as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumTy {
    F64,
    I32,
    Bool,
    /// A string-table id.
    Str,
    /// An array handle; elements are records of struct `n`.
    Arr(u16),
}

impl NumTy {
    /// Encoding used by the runtime: 0 f64, 1 i32, 2 bool, 3 string, 4 array.
    pub fn code(self) -> u8 {
        match self {
            NumTy::F64 => 0,
            NumTy::I32 => 1,
            NumTy::Bool => 2,
            NumTy::Str => 3,
            NumTy::Arr(_) => 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Slot {
    pub name: String,
    pub ty: NumTy,
    pub derived: bool,
}

#[derive(Debug, Clone)]
pub struct RootBinding {
    /// Node table index used in commands.
    pub node: u32,
    /// Attribute name for attribute bindings.
    pub attr: Option<String>,
}

/// The skeleton of a block the module builds itself (see [`WasmPlan::owned`]).
#[derive(Debug, Clone)]
pub struct BlockTemplate {
    /// The template in ByteMod's format (SPEC.md 4.1), for `CLONE_TEMPLATE`.
    pub words: Vec<u32>,
    /// The block's HTML, for hydration: the server's nodes are taken over
    /// through it, as for blocks built by JS.
    pub html: String,
    /// Per marked place (ID `node + 1 + k`): 0 for the node at the path in
    /// the HTML, 1 for the text node of the text slot whose anchor is there.
    pub marks: Vec<(u8, Vec<u32>)>,
}

#[derive(Debug, Default)]
pub struct WasmPlan {
    pub slots: Vec<Slot>,
    pub slot_of: HashMap<String, u32>,
    /// `<script>` function name → handler export index.
    pub fn_handlers: HashMap<String, u32>,
    /// (block, binding index) of an inline `on…={() => …}` → handler index.
    pub inline_handlers: HashMap<(BlockId, usize), u32>,
    /// Inline handlers of list rows that take the row's key as their argument.
    pub row_handlers: std::collections::HashSet<(BlockId, usize)>,
    /// Root-block binding index → WASM-rendered binding.
    pub root_bindings: HashMap<usize, RootBinding>,
    /// Root-block `{#if}` and `{#each}` the module builds itself (binding
    /// index → node of its anchor). JS registers the anchor; the module
    /// creates, inserts and removes the blocks with ByteMod commands.
    pub owned: HashMap<usize, u32>,
    /// The `owned` bindings that are lists (their rows are regions inside
    /// one region in server HTML).
    pub owned_lists: Vec<usize>,
    /// Templates of the blocks the module builds (`CLONE_TEMPLATE` indexes).
    pub templates: Vec<BlockTemplate>,
    pub handler_count: u32,
    /// What stayed in JS, and why.
    pub fallbacks: Vec<(String, String)>,
    pub wat: String,
    pub bytes: Vec<u8>,
    /// The same program as a JS engine (same exports, same commands).
    pub js_engine: String,
    /// String constants by id (id 0 is ""). The runtime extends this table
    /// with strings written from JS.
    pub strings: Vec<String>,
    /// Array slots and their element layout: (slot, [(field, type code)]).
    pub arrays: Vec<(u32, Vec<(String, u8)>)>,
    /// `<script>` function name → parameter type codes (for the JS wrapper).
    pub fn_params: HashMap<String, Vec<u8>>,
    /// Deriveds updated by deltas rather than full passes.
    pub incremental: Vec<String>,
    /// Why WebAssembly pays off for this component (`Engine::Auto` picks it
    /// then): work that grows with the data on every update, or a long chain.
    pub heavy: Option<String>,
    /// `heavy` grows with the number of items (not a chain): with few of them,
    /// WebAssembly saves nothing (development builds say so).
    pub heavy_by_items: bool,
}

pub(crate) enum Init {
    Scalar(u32, E),
    /// Array slot: fields per element, initial rows.
    Array(u32, u32, Vec<Vec<E>>),
}

pub(crate) struct Handler {
    pub nparams: u32,
    /// Params + consts.
    pub nlocals: u32,
    pub body: Vec<S>,
}

/// How a delta-maintained derived combines the records' contributions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Agg {
    /// Counts and integer sums: add the difference.
    Sum,
    /// Keep the largest / smallest. A write that lowers the current maximum
    /// (raises the minimum) can't be undone locally: it asks for a full pass.
    Max,
    Min,
}

#[derive(Debug, Clone)]
pub(crate) struct Incr {
    /// The derived slot (a user's derived, or a hidden counter).
    pub d: u32,
    /// The state array it aggregates.
    pub src: u32,
    /// One record's contribution (`Field(0, _)` reads the record).
    pub c: E,
    pub agg: Agg,
}

/// A block the module builds itself from a template.
pub(crate) struct OwnedBlock {
    pub tpl: u32,
    pub marks: u32,
    /// Marks of the top-level nodes.
    pub roots: Vec<u32>,
    /// Text and attributes: mark, opcode, attribute name (string id, 0 for
    /// text), value, slots it reads.
    pub binds: Vec<(u32, u32, u32, E, Vec<u32>)>,
    /// Events: mark, event type (string id), handler, and whether the
    /// handler takes the row's key (a row's `() => f(item.key)`).
    pub events: Vec<(u32, u32, u32, bool)>,
}

/// A root-block `{#if}` the module builds itself.
pub(crate) struct IfSite {
    /// Node of the anchor the branches go in front of (registered by JS).
    pub anchor: u32,
    /// First node ID of the site's two regions (the next branch takes the
    /// other region: IDs freed in a batch can't be reused in the same batch).
    pub base: u32,
    /// IDs per region: the fragment and the marks of the largest branch.
    pub size: u32,
    /// Tests (`None` for `{:else}`) and their branches.
    pub branches: Vec<(Option<E>, OwnedBlock)>,
    /// Slots the tests read.
    pub reads: Vec<u32>,
}

/// A root-block keyed `{#each}` over a state array that the module builds
/// itself: it compares the keys, creates, moves and removes the rows, and
/// writes the values of the rows that changed.
pub(crate) struct EachSite {
    /// Node of the anchor the rows go in front of (registered by JS).
    pub anchor: u32,
    /// The array slot.
    pub slot: u32,
    /// Key field, or -1 for the position.
    pub key: i32,
    /// The row (its values read the record through `Field(0, _)`).
    pub row: OwnedBlock,
    /// Component slots the row's values read.
    pub reads: Vec<u32>,
}

/// The program both engines are generated from.
pub(crate) struct Program {
    pub n: u32,
    pub inits: Vec<Init>,
    /// Derived slots in topological order: expression, the slots it reads,
    /// and whether it holds an array.
    pub deriveds: Vec<(u32, E, Vec<u32>, bool)>,
    /// Root bindings: node index, opcode, attribute name (string id, 0 for
    /// text), value, slots it reads.
    pub bindings: Vec<(u32, u32, u32, E, Vec<u32>)>,
    pub handlers: Vec<Handler>,
    pub loops: Vec<LoopFn>,
    /// Array slots (freed with the instance).
    pub array_slots: Vec<u32>,
    /// Deriveds kept up to date by deltas. Recomputed in full only when the
    /// source is reshaped (or, for max / min, when the extreme row shrinks).
    pub incr: Vec<Incr>,
    /// String orders used (see `Strings::ranks`).
    pub ranks: u8,
    /// Root-block `{#if}` built by the module (the WASM engine only: the JS
    /// engine leaves blocks to the runtime).
    pub ifs: Vec<IfSite>,
    /// Root-block `{#each}` built by the module (the WASM engine only).
    pub eachs: Vec<EachSite>,
    /// The first node ID rows may take.
    pub first_row_id: u32,
}

impl WasmPlan {
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

fn parse_expr<'a>(alloc: &'a Allocator, code: &'a str) -> Option<Expression<'a>> {
    Parser::new(alloc, code, SourceType::ts())
        .parse_expression()
        .ok()
}

fn scalar_type(ts: &str) -> Option<NumTy> {
    match val_type_from_ts(ts) {
        ValType::I32 => Some(NumTy::I32),
        ValType::F64 => Some(NumTy::F64),
        ValType::Bool => Some(NumTy::Bool),
        ValType::Str => Some(NumTy::Str),
        _ => None,
    }
}

use wingfold_ir::script::val_type_from_ts;

/// `interface X { a: i32; b: string }` declarations whose fields are all scalars.
fn parse_structs(
    program: &Program_<'_>,
    src: &str,
    fallbacks: &mut Vec<(String, String)>,
) -> Vec<StructDef> {
    let mut out = Vec::new();
    for stmt in &program.body {
        let decl = match stmt {
            Statement::TSInterfaceDeclaration(d) => d,
            Statement::ExportNamedDeclaration(_) => continue,
            _ => match stmt.as_declaration() {
                Some(Declaration::TSInterfaceDeclaration(d)) => d,
                _ => continue,
            },
        };
        let mut fields = Vec::new();
        let mut ok = true;
        for sig in &decl.body.body {
            let TSSignature::TSPropertySignature(p) = sig else {
                ok = false;
                break;
            };
            let Some(name) = p
                .key
                .static_name()
                .and_then(|n| n.as_str().map(str::to_string))
            else {
                ok = false;
                break;
            };
            let Some(t) = p.type_annotation.as_ref().map(|t| {
                &src[t.type_annotation.span().start as usize..t.type_annotation.span().end as usize]
            }) else {
                ok = false;
                break;
            };
            match scalar_type(t) {
                Some(ty) => fields.push((name, ty)),
                None => {
                    fallbacks.push((
                        format!("interface {}", decl.id.name),
                        format!("the field `{name}: {t}` is not a number, boolean or string"),
                    ));
                    ok = false;
                    break;
                }
            }
        }
        if ok && !fields.is_empty() {
            out.push(StructDef {
                name: decl.id.name.to_string(),
                fields,
            });
        }
    }
    out
}

type Program_<'a> = oxc_ast::ast::Program<'a>;

/// Does `e` only read fields of the current record (and constants)?
fn row_only(e: &E) -> bool {
    match e {
        E::Num(_) | E::Str(_) | E::Field(0, _) => true,
        E::Neg(x) | E::Not(x) | E::Math(_, x) | E::ToInt(x) | E::ToBool(x) | E::Rank(_, x) => {
            row_only(x)
        }
        E::Arith(_, a, c) | E::Cmp(_, a, c) | E::And(a, c) | E::Or(a, c) => {
            row_only(a) && row_only(c)
        }
        E::Cond(t, a, c) => row_only(t) && row_only(a) && row_only(c),
        E::Min(xs) | E::Max(xs) => xs.iter().all(row_only),
        _ => false,
    }
}

/// `e` with every field of the record at depth `from` read at depth `to`
/// instead; `None` if it reads the record at `to` already, or runs a loop.
fn moved(e: &E, from: u32, to: u32) -> Option<E> {
    let m = |x: &E| moved(x, from, to).map(Box::new);
    Some(match e {
        E::Field(d, fi) if *d == from => E::Field(to, *fi),
        E::Field(d, _) if *d == to => return None,
        E::Loop(..) | E::Acc => return None,
        E::Num(_) | E::Str(_) | E::Load(_) | E::Local(_) | E::Len(_) | E::Field(..) => e.clone(),
        E::IndexField(k, i, fi) => E::IndexField(*k, m(i)?, *fi),
        E::Neg(x) => E::Neg(m(x)?),
        E::Not(x) => E::Not(m(x)?),
        E::Math(f, x) => E::Math(*f, m(x)?),
        E::ToInt(x) => E::ToInt(m(x)?),
        E::ToBool(x) => E::ToBool(m(x)?),
        E::Rank(k, x) => E::Rank(*k, m(x)?),
        E::Arith(op, a, c) => E::Arith(*op, m(a)?, m(c)?),
        E::Cmp(op, a, c) => E::Cmp(*op, m(a)?, m(c)?),
        E::And(a, c) => E::And(m(a)?, m(c)?),
        E::Or(a, c) => E::Or(m(a)?, m(c)?),
        E::Cond(t, a, c) => E::Cond(m(t)?, m(a)?, m(c)?),
        E::Min(xs) => E::Min(
            xs.iter()
                .map(|x| moved(x, from, to))
                .collect::<Option<_>>()?,
        ),
        E::Max(xs) => E::Max(
            xs.iter()
                .map(|x| moved(x, from, to))
                .collect::<Option<_>>()?,
        ),
    })
}

/// `x` (over `a`, depth 1) and `y` (over `b`, depth 0) are the same value of
/// their record → that value as a key over the record at depth 0.
fn same_key(x: &E, y: &E) -> Option<E> {
    let k = moved(x, 1, 0)?;
    // `y` must not read `a`, and must be `x` with `b` in place of `a`.
    moved(y, 0, 1)?;
    (format!("{k:?}") == format!("{y:?}")).then_some(k)
}

/// A comparator that orders by keys: `cmp(a, b) > 0` exactly when the keys of
/// `a` come after those of `b` (lexicographically, `true` = descending).
/// Recognized: `ka - kb`, `kb - ka`, `-(…)`, `a.s.localeCompare(b.s)` (and
/// `(ka > kb) - (ka < kb)`), and chains of these with `||`. Each key is read
/// once per record before sorting instead of twice per comparison.
pub(crate) fn sort_keys(cmp: &E) -> Option<Vec<(E, bool)>> {
    fn go(e: &E, desc: bool, out: &mut Vec<(E, bool)>) -> Option<()> {
        match e {
            E::Or(x, y) => {
                go(x, desc, out)?;
                go(y, desc, out)
            }
            E::Neg(x) => go(x, !desc, out),
            // `ka < kb ? -1 : ka > kb ? 1 : rest` (either test first, either side).
            E::Cond(t1, c1, r1) => {
                let E::Cond(t2, c2, rest) = &**r1 else {
                    return None;
                };
                // (key, whether the test means `a` after `b`, whether its value says descending)
                let side = |t: &E, c: &E| -> Option<(E, bool, bool)> {
                    let (E::Cmp(op @ (Cmp::Lt | Cmp::Gt), p, q), Some(v)) = (t, const_num(c))
                    else {
                        return None;
                    };
                    if v == 0.0 || v.is_nan() {
                        return None;
                    }
                    let (k, after) = match same_key(p, q) {
                        Some(k) => (k, *op == Cmp::Gt),
                        None => (same_key(q, p)?, *op == Cmp::Lt),
                    };
                    Some((k, after, (v > 0.0) != after))
                };
                let (k1, a1, d1) = side(t1, c1)?;
                let (k2, a2, d2) = side(t2, c2)?;
                if a1 == a2 || d1 != d2 || format!("{k1:?}") != format!("{k2:?}") {
                    return None;
                }
                out.push((k1, desc != d1));
                if const_num(rest) == Some(0.0) {
                    Some(())
                } else {
                    go(rest, desc, out)
                }
            }
            E::Arith(Arith::Sub, x, y) => {
                if let (E::Cmp(Cmp::Gt, p, q), E::Cmp(Cmp::Lt, p2, q2)) = (&**x, &**y) {
                    if format!("{p:?}") == format!("{p2:?}")
                        && format!("{q:?}") == format!("{q2:?}")
                    {
                        return go(&E::Arith(Arith::Sub, p.clone(), q.clone()), desc, out);
                    }
                }
                if let Some(k) = same_key(x, y) {
                    out.push((k, desc));
                } else {
                    out.push((same_key(y, x)?, !desc));
                }
                Some(())
            }
            _ => None,
        }
    }
    let mut out = Vec::new();
    go(cmp, false, &mut out)?;
    (out.len() <= 4).then_some(out)
}

fn has_loop(e: &E) -> bool {
    match e {
        E::Loop(..) => true,
        E::Neg(x)
        | E::Not(x)
        | E::Math(_, x)
        | E::ToInt(x)
        | E::ToBool(x)
        | E::Rank(_, x)
        | E::IndexField(_, x, _) => has_loop(x),
        E::Arith(_, a, c) | E::Cmp(_, a, c) | E::And(a, c) | E::Or(a, c) => {
            has_loop(a) || has_loop(c)
        }
        E::Cond(t, a, c) => has_loop(t) || has_loop(a) || has_loop(c),
        E::Min(xs) | E::Max(xs) => xs.iter().any(has_loop),
        _ => false,
    }
}

/// Derived chains at least this long go to WebAssembly under `Engine::Auto`.
const LONG_CHAIN: u32 = 32;

/// Where WebAssembly is measurably faster than the JS engine: sorting,
/// deriveds that walk an array on every change (not kept by deltas), and long
/// chains of deriveds. Small updates are as fast in both, and the JS engine
/// needs no extra download, so everything else stays in JS.
/// → why, and whether the work grows with the number of items.
fn heavy(prog: &Program, slots: &[Slot]) -> Option<(String, bool)> {
    if prog
        .loops
        .iter()
        .any(|l| matches!(l.kind, LoopKind::SortNew(_) | LoopKind::SortInPlace(_)))
    {
        return Some(("sorts an array".into(), true));
    }
    let by_delta: std::collections::HashSet<u32> = prog.incr.iter().map(|x| x.d).collect();
    if let Some((d, ..)) = prog
        .deriveds
        .iter()
        .find(|(d, e, ..)| !by_delta.contains(d) && (*d as usize) < slots.len() && has_loop(e))
    {
        let name = &slots[*d as usize].name;
        return Some((
            format!("the derived value `{name}` walks an array every time"),
            true,
        ));
    }
    let mut depth: HashMap<u32, u32> = HashMap::new();
    let mut deepest = 0;
    for (d, _, deps, _) in &prog.deriveds {
        let n = 1 + deps
            .iter()
            .filter_map(|k| depth.get(k))
            .max()
            .copied()
            .unwrap_or(0);
        depth.insert(*d, n);
        deepest = deepest.max(n);
    }
    (deepest >= LONG_CHAIN).then(|| (format!("a chain of {deepest} derived values"), false))
}

fn state_array(k: u32, slots: &[Slot]) -> bool {
    matches!(slots[k as usize].ty, NumTy::Arr(_)) && !slots[k as usize].derived
}

/// A loop over a state array whose conditions read only the record.
fn row_loop<'l>(e: &E, loops: &'l [LoopFn], slots: &[Slot]) -> Option<&'l LoopFn> {
    let E::Loop(id, args) = e else { return None };
    let l = &loops[*id as usize];
    (args.is_empty() && l.outers == 0 && state_array(l.slot, slots) && l.preds.iter().all(row_only))
        .then_some(l)
}

fn const_num(e: &E) -> Option<f64> {
    match e {
        E::Num(v) => Some(*v),
        E::Neg(x) => const_num(x).map(|v| -v),
        _ => None,
    }
}

/// `x` for records passing `preds`, else `other`.
fn when(preds: &[E], x: E, other: E) -> E {
    match preds
        .iter()
        .cloned()
        .reduce(|a, c| E::And(Box::new(a), Box::new(c)))
    {
        Some(p) => E::Cond(Box::new(p), Box::new(x), Box::new(other)),
        None => x,
    }
}

/// `arr.length`, `arr.filter(p).length`, `arr.reduce((s, x) => s + f(x), init)`,
/// `arr.reduce((m, x) => Math.max(m, f(x)), c)` (and `min`) over a state array
/// with conditions and values that read only the record
/// → (source slot, the contribution of one record, how they combine).
fn incremental(e: &E, loops: &[LoopFn], slots: &[Slot]) -> Option<(u32, E, Agg)> {
    if let E::Len(k) = e {
        return state_array(*k, slots).then_some((*k, E::Num(1.0), Agg::Sum));
    }
    let l = row_loop(e, loops, slots)?;
    match &l.kind {
        LoopKind::Count => Some((l.slot, when(&l.preds, E::Num(1.0), E::Num(0.0)), Agg::Sum)),
        LoopKind::Reduce {
            body: E::Arith(tree::Arith::Add, a, c),
            ..
        } => {
            let x = match (a.as_ref(), c.as_ref()) {
                (E::Acc, x) | (x, E::Acc) if row_only(x) => x.clone(),
                _ => return None,
            };
            Some((l.slot, when(&l.preds, x, E::Num(0.0)), Agg::Sum))
        }
        // The initial value must be a constant: it is also what a skipped record contributes.
        LoopKind::Reduce {
            init,
            body: body @ (E::Max(xs) | E::Min(xs)),
        } if xs.len() == 2 => {
            let init = const_num(init)?;
            let x = match (&xs[0], &xs[1]) {
                (E::Acc, x) | (x, E::Acc) if row_only(x) => x.clone(),
                _ => return None,
            };
            let agg = if matches!(body, E::Max(_)) {
                Agg::Max
            } else {
                Agg::Min
            };
            Some((l.slot, when(&l.preds, x, E::Num(init)), agg))
        }
        _ => None,
    }
}

/// Counts hidden in a derived's expression (`arr.some(p)`, `arr.every(p)`,
/// `arr.filter(p).length` inside a larger expression) become hidden counter
/// slots kept by deltas; the expression then reads the counter.
fn lift_counts(
    e: &mut E,
    loops: &mut Vec<LoopFn>,
    slots: &[Slot],
    next: &mut u32,
    out: &mut Vec<(u32, E, u32, Incr)>,
) {
    let lifted = row_loop(e, loops, slots).and_then(|l| {
        let (cond, read): (Option<E>, fn(u32) -> E) = match &l.kind {
            LoopKind::Count => (None, E::Load),
            LoopKind::Some(p) if row_only(p) => (Some(p.clone()), |h| {
                E::Cmp(Cmp::Ne, Box::new(E::Load(h)), Box::new(E::Num(0.0)))
            }),
            // every(p): no record fails p.
            LoopKind::Every(p) if row_only(p) => (Some(E::Not(Box::new(p.clone()))), |h| {
                E::Cmp(Cmp::Eq, Box::new(E::Load(h)), Box::new(E::Num(0.0)))
            }),
            _ => return None,
        };
        let mut preds = l.preds.clone();
        preds.extend(cond);
        Some((
            LoopFn {
                kind: LoopKind::Count,
                slot: l.slot,
                preds,
                nargs: 0,
                outers: 0,
                nf: l.nf,
            },
            read,
        ))
    });
    if let Some((count, read)) = lifted {
        let h = *next;
        *next += 1;
        let c = when(&count.preds, E::Num(1.0), E::Num(0.0));
        let src = count.slot;
        loops.push(count);
        out.push((
            h,
            E::Loop(loops.len() as u32 - 1, Vec::new()),
            src,
            Incr {
                d: h,
                src,
                c,
                agg: Agg::Sum,
            },
        ));
        *e = read(h);
        return;
    }
    match e {
        E::Neg(x)
        | E::Not(x)
        | E::Math(_, x)
        | E::ToInt(x)
        | E::ToBool(x)
        | E::Rank(_, x)
        | E::IndexField(_, x, _) => lift_counts(x, loops, slots, next, out),
        E::Arith(_, a, c) | E::Cmp(_, a, c) | E::And(a, c) | E::Or(a, c) => {
            lift_counts(a, loops, slots, next, out);
            lift_counts(c, loops, slots, next, out);
        }
        E::Cond(t, a, c) => {
            lift_counts(t, loops, slots, next, out);
            lift_counts(a, loops, slots, next, out);
            lift_counts(c, loops, slots, next, out);
        }
        E::Min(xs) | E::Max(xs) => xs
            .iter_mut()
            .for_each(|x| lift_counts(x, loops, slots, next, out)),
        E::Loop(_, args) => args
            .iter_mut()
            .for_each(|x| lift_counts(x, loops, slots, next, out)),
        _ => {}
    }
}

use oxc_span::GetSpan;

/// Decides what runs in the engine and generates both engines.
/// `structure`: the module may build root-block `{#if}` and `{#each}` itself (not for
/// `<script worker>` components, whose engine runs in a Worker).
pub fn plan(ir: &ComponentIr, script: Option<&Script>, structure: bool) -> WasmPlan {
    let mut p = WasmPlan::default();
    let mut prog = Program {
        n: 0,
        inits: Vec::new(),
        deriveds: Vec::new(),
        bindings: Vec::new(),
        handlers: Vec::new(),
        loops: Vec::new(),
        array_slots: Vec::new(),
        incr: Vec::new(),
        ranks: 0,
        ifs: Vec::new(),
        eachs: Vec::new(),
        first_row_id: 0,
    };
    let mut strings = Strings::new();
    let mut loops: Vec<LoopFn> = Vec::new();

    let script_alloc = Allocator::default();
    let parsed = script.map(|s| {
        Parser::new(
            &script_alloc,
            &s.content,
            SourceType::ts().with_module(true),
        )
        .parse()
    });
    let structs = match (&parsed, script) {
        (Some(r), Some(s)) => parse_structs(&r.program, &s.content, &mut p.fallbacks),
        _ => Vec::new(),
    };
    let struct_id = |name: &str| {
        structs
            .iter()
            .position(|s| s.name == name)
            .map(|i| i as u16)
    };

    // 1. Slots, in declaration order (so deps always come first).
    for s in &ir.signals {
        let array_of: Option<u16> = match &s.ty {
            ValType::Array { elem } => match elem.as_ref() {
                ValType::Struct { name } => match struct_id(name) {
                    Some(id) => Some(id),
                    None => {
                        p.fallbacks.push((s.name.clone(), format!("the element type `{name}` is not declared in this file as an interface of numbers, booleans and strings only")));
                        continue;
                    }
                },
                _ => {
                    p.fallbacks.push((
                        s.name.clone(),
                        "only arrays whose element type is declared as an interface".into(),
                    ));
                    continue;
                }
            },
            _ => None,
        };
        let reason = match (s.kind, &s.ty) {
            (SignalKind::Prop, _) => Some("props come from the parent (not supported)".to_string()),
            (SignalKind::Imported, _) => {
                Some("a value from another module (not supported)".to_string())
            }
            (SignalKind::DerivedHeavy, _) => {
                Some("an async derived value (not supported)".to_string())
            }
            _ if !s.placement.is_wasm() => Some(match &s.placement {
                Placement::Js { reasons } => reasons.join("; "),
                Placement::Wasm => unreachable!(),
            }),
            (SignalKind::State, ValType::Unknown { .. } | ValType::Struct { .. }) => {
                Some("a value of unknown type, or a lone struct (not supported)".to_string())
            }
            _ => None,
        };
        if let Some(r) = reason {
            p.fallbacks.push((s.name.clone(), r));
            continue;
        }
        let alloc = Allocator::default();
        let Some(expr) = parse_expr(&alloc, &s.expr) else {
            p.fallbacks
                .push((s.name.clone(), "the expression cannot be analyzed".into()));
            continue;
        };
        let k = p.slots.len() as u32;
        let derived = s.kind == SignalKind::Derived;

        // Array state: `[]` or a literal list of object literals.
        if let (Some(sid), false) = (array_of, derived) {
            let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
            let rows = (|| -> Result<Vec<Vec<E>>, String> {
                let Expression::ArrayExpression(arr) = expr.without_parentheses() else {
                    return Err("the initial value must be an array literal".into());
                };
                let mut rows = Vec::new();
                for el in &arr.elements {
                    let Some(Expression::ObjectExpression(obj)) =
                        el.as_expression().map(|e| e.without_parentheses())
                    else {
                        return Err(
                            "the elements of the initial value must be object literals".into()
                        );
                    };
                    let st = &structs[sid as usize];
                    let mut vals: Vec<E> = st.fields.iter().map(|_| E::Num(0.0)).collect();
                    for prop in &obj.properties {
                        let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                            return Err("spreads are not supported".into());
                        };
                        let key = prop
                            .key
                            .static_name()
                            .and_then(|n| n.as_str().map(str::to_string))
                            .ok_or("write keys as names")?;
                        let fi = st
                            .fields
                            .iter()
                            .position(|(n, _)| *n == key)
                            .ok_or_else(|| format!("`{}` has no field `{key}`", st.name))?;
                        let (v, vt) = compile_expr(&prop.value, &mut cx)?;
                        vals[fi] = coerce(v, vt, st.fields[fi].1)?;
                    }
                    rows.push(vals);
                }
                Ok(rows)
            })();
            match rows {
                Ok(rows) => {
                    prog.inits.push(Init::Array(
                        k,
                        structs[sid as usize].fields.len() as u32 + 1,
                        rows,
                    ));
                    prog.array_slots.push(k);
                    p.slot_of.insert(s.name.clone(), k);
                    p.slots.push(Slot {
                        name: s.name.clone(),
                        ty: NumTy::Arr(sid),
                        derived: false,
                    });
                }
                Err(r) => p.fallbacks.push((s.name.clone(), r)),
            }
            continue;
        }

        let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
        // `$derived<Row[]>(xs.map(...))`: map needs to know the struct it builds.
        cx.expect = array_of;
        match compile_expr(&expr, &mut cx) {
            Ok((e, ty)) => {
                let slot_ty = match (&s.ty, derived) {
                    (ValType::I32, _) => NumTy::I32,
                    (ValType::Bool, _) => NumTy::Bool,
                    (ValType::Str, _) => NumTy::Str,
                    (_, true) => ty,
                    _ => NumTy::F64,
                };
                let reads: Vec<u32> = cx.reads.iter().copied().collect();
                let e = match coerce(e, ty, slot_ty) {
                    Ok(e) => e,
                    Err(r) => {
                        p.fallbacks.push((s.name.clone(), r));
                        continue;
                    }
                };
                let is_arr = matches!(slot_ty, NumTy::Arr(_));
                if derived {
                    prog.deriveds.push((k, e, reads, is_arr));
                } else {
                    prog.inits.push(Init::Scalar(k, e));
                }
                if is_arr {
                    prog.array_slots.push(k);
                }
                p.slot_of.insert(s.name.clone(), k);
                p.slots.push(Slot {
                    name: s.name.clone(),
                    ty: slot_ty,
                    derived,
                });
            }
            Err(r) => p.fallbacks.push((s.name.clone(), r)),
        }
    }
    if p.slots.is_empty() {
        return p;
    }
    prog.n = p.slots.len() as u32;

    // 2. Handlers: <script> functions (typed parameters allowed), then inline event handlers.
    if let (Some(ret), Some(script)) = (&parsed, script) {
        for stmt in &ret.program.body {
            let (name, compiled) = match stmt {
                Statement::FunctionDeclaration(f) => {
                    let (Some(id), Some(body)) = (&f.id, &f.body) else {
                        continue;
                    };
                    if f.r#async {
                        p.fallbacks.push((
                            format!("{}()", id.name),
                            "async functions are not supported".into(),
                        ));
                        continue;
                    }
                    let mut params = Vec::new();
                    let mut bad = None;
                    for prm in &f.params.items {
                        let BindingPattern::BindingIdentifier(pid) = &prm.pattern else {
                            bad = Some("destructuring parameters is not supported".to_string());
                            break;
                        };
                        let ty = prm
                            .type_annotation
                            .as_ref()
                            .map(|t| {
                                &script.content[t.type_annotation.span().start as usize
                                    ..t.type_annotation.span().end as usize]
                            })
                            .and_then(scalar_type);
                        match ty {
                            Some(t) => params.push((pid.name.to_string(), t)),
                            None => {
                                bad = Some(format!(
                                    "the parameter `{}` needs a type annotation of i32 / number / boolean / string",
                                    pid.name
                                ));
                                break;
                            }
                        }
                    }
                    if let Some(r) = bad {
                        p.fallbacks.push((format!("{}()", id.name), r));
                        continue;
                    }
                    let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
                    cx.locals = params.clone();
                    let r = compile_body(&body.statements, &mut cx).map(|b| Handler {
                        nparams: params.len() as u32,
                        nlocals: cx.locals.len() as u32,
                        body: b,
                    });
                    if r.is_ok() {
                        p.fn_params.insert(
                            id.name.to_string(),
                            params.iter().map(|(_, t)| t.code()).collect(),
                        );
                    }
                    (id.name.to_string(), r)
                }
                Statement::VariableDeclaration(v) if v.declarations.len() == 1 => {
                    let d = &v.declarations[0];
                    let (
                        BindingPattern::BindingIdentifier(id),
                        Some(Expression::ArrowFunctionExpression(a)),
                    ) = (&d.id, &d.init)
                    else {
                        continue;
                    };
                    let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
                    let r = compile_arrow(a, &mut cx).map(|b| Handler {
                        nparams: 0,
                        nlocals: cx.locals.len() as u32,
                        body: b,
                    });
                    if r.is_ok() {
                        p.fn_params.insert(id.name.to_string(), Vec::new());
                    }
                    (id.name.to_string(), r)
                }
                _ => continue,
            };
            match compiled {
                Ok(h) => {
                    p.fn_handlers.insert(name, prog.handlers.len() as u32);
                    prog.handlers.push(h);
                }
                Err(r) => p.fallbacks.push((format!("{name}()"), r)),
            }
        }
    }
    for b in &ir.template.blocks {
        for (i, bind) in b.bindings.iter().enumerate() {
            let BindingKind::Event { handler, .. } = &bind.kind else {
                continue;
            };
            if p.fn_handlers.contains_key(handler.code.trim()) {
                continue; // `onclick={add}` reuses the function's handler
            }
            let alloc = Allocator::default();
            let Some(Expression::ArrowFunctionExpression(a)) = parse_expr(&alloc, &handler.code)
            else {
                continue;
            };
            let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
            if let Ok(body) = compile_arrow(&a, &mut cx) {
                p.inline_handlers
                    .insert((b.id, i), prog.handlers.len() as u32);
                prog.handlers.push(Handler {
                    nparams: 0,
                    nlocals: cx.locals.len() as u32,
                    body,
                });
            }
        }
    }
    p.handler_count = prog.handlers.len() as u32;

    // 3. Root-block text and attributes.
    let root = &ir.template.blocks[ir.template.root as usize];
    for (i, bind) in root.bindings.iter().enumerate() {
        let (value, attr) = match &bind.kind {
            BindingKind::Text { value } | BindingKind::ElementText { value } => (value, None),
            BindingKind::Attr { name, value } if !matches!(name.as_str(), "value" | "checked") => {
                (value, Some(name.clone()))
            }
            _ => continue,
        };
        let alloc = Allocator::default();
        let Some(expr) = parse_expr(&alloc, &value.code) else {
            continue;
        };
        let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
        let Ok((e, ty)) = compile_expr(&expr, &mut cx) else {
            continue;
        };
        if matches!(ty, NumTy::Arr(_)) {
            continue;
        }
        let reads: Vec<u32> = cx.reads.iter().copied().collect();
        // Node 0 is the mount root in the command format, so bindings start at 1.
        let node = prog.bindings.len() as u32 + 1;
        let op = match (attr.is_some(), ty) {
            (false, NumTy::Bool) => op::SET_TEXT_BOOL,
            (false, NumTy::Str) => op::SET_TEXT,
            (false, _) => op::SET_TEXT_NUM,
            (true, NumTy::Bool) => op::SET_ATTR_BOOL,
            (true, NumTy::Str) => op::SET_ATTR,
            (true, _) => op::SET_ATTR_NUM,
        };
        // Attribute names are compiler constants, so they are never swept.
        let name = attr.as_deref().map_or(0, |a| strings.intern(a));
        prog.bindings.push((node, op, name, e, reads));
        p.root_bindings.insert(i, RootBinding { node, attr });
    }

    // 3b. Root-block `{#if}` whose tests and branches the module can handle:
    //     it builds the branches itself (ByteMod templates and commands).
    if structure {
        let mut sites: Vec<(usize, IfSite)> = Vec::new();
        'sites: for (i, bind) in root.bindings.iter().enumerate() {
            let BindingKind::If {
                branches,
                alternate,
            } = &bind.kind
            else {
                continue;
            };
            let mut reads = std::collections::BTreeSet::new();
            let mut out = Vec::new();
            let mut tpls = Vec::new();
            let first = p.templates.len() as u32;
            for br in branches {
                let alloc = Allocator::default();
                let Some(expr) = parse_expr(&alloc, &br.test.code) else {
                    continue 'sites;
                };
                let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
                let Ok((e, ty)) = compile_expr(&expr, &mut cx) else {
                    continue 'sites;
                };
                if matches!(ty, NumTy::Arr(_)) {
                    continue 'sites;
                }
                reads.extend(cx.reads.iter().copied());
                let tpl = first + tpls.len() as u32;
                let Some(b) = owned_block(
                    ir,
                    br.block,
                    tpl,
                    &p,
                    &mut strings,
                    &structs,
                    &mut loops,
                    &mut tpls,
                    None,
                ) else {
                    continue 'sites;
                };
                out.push((Some(e), b));
            }
            if let Some(a) = alternate {
                let tpl = first + tpls.len() as u32;
                let Some(b) = owned_block(
                    ir,
                    *a,
                    tpl,
                    &p,
                    &mut strings,
                    &structs,
                    &mut loops,
                    &mut tpls,
                    None,
                ) else {
                    continue 'sites;
                };
                out.push((None, b));
            }
            p.templates.extend(tpls);
            let size = 1 + out.iter().map(|(_, b)| b.marks).max().unwrap_or(0);
            sites.push((
                i,
                IfSite {
                    anchor: 0,
                    base: 0,
                    size,
                    branches: out,
                    reads: reads.into_iter().collect(),
                },
            ));
        }
        // 3c. Root-block keyed `{#each}` over a state array whose rows the
        //     module can build (no index, no `{:else}`).
        let mut lists: Vec<(usize, EachSite)> = Vec::new();
        let mut owned_rows = std::collections::HashSet::new();
        for (i, bind) in root.bindings.iter().enumerate() {
            let BindingKind::Each {
                list,
                item,
                index,
                key,
                block,
                fallback,
            } = &bind.kind
            else {
                continue;
            };
            if index.is_some() || fallback.is_some() {
                continue;
            }
            let item = item.trim();
            let Some(&k) = p.slot_of.get(list.code.trim()) else {
                continue;
            };
            let NumTy::Arr(sid) = p.slots[k as usize].ty else {
                continue;
            };
            if !item
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
            {
                continue;
            }
            let fields = &structs[sid as usize].fields;
            let key = match key {
                None => -1,
                Some(kx) => {
                    let Some(field) = kx.code.trim().strip_prefix(&format!("{item}.")) else {
                        continue;
                    };
                    let Some(fi) = fields.iter().position(|(n, _)| n == field) else {
                        continue;
                    };
                    fi as i32
                }
            };
            // A row's inline handlers that use the row only through its key
            // (`() => bump(s.id)`): handlers taking the key as their argument.
            if key >= 0 {
                let rb = &ir.template.blocks[*block as usize];
                let key_ty = fields[key as usize].1;
                let pat = key_rewriter(item, &fields[key as usize].0);
                for (bi, bind) in rb.bindings.iter().enumerate() {
                    let BindingKind::Event { handler, .. } = &bind.kind else {
                        continue;
                    };
                    if p.inline_handlers.contains_key(&(rb.id, bi)) {
                        continue;
                    }
                    // `() => f(item.key)` with `f` a function of the module taking one argument.
                    if let Some(f) = key_call(&handler.code, item, &fields[key as usize].0) {
                        if let (Some(&h), Some(ps)) = (p.fn_handlers.get(&f), p.fn_params.get(&f)) {
                            if ps.len() == 1 {
                                p.inline_handlers.insert((rb.id, bi), h);
                                p.row_handlers.insert((rb.id, bi));
                                continue;
                            }
                        }
                    }
                    let Some(code) = pat(&handler.code) else {
                        continue;
                    };
                    let alloc = Allocator::default();
                    let Some(Expression::ArrowFunctionExpression(a)) = parse_expr(&alloc, &code)
                    else {
                        continue;
                    };
                    let mut cx = Cx::new(&p.slot_of, &p.slots, &mut strings, &structs, &mut loops);
                    cx.locals = vec![(ROW_KEY.to_string(), key_ty)];
                    if let Ok(body) = compile_arrow(&a, &mut cx) {
                        p.inline_handlers
                            .insert((rb.id, bi), prog.handlers.len() as u32);
                        p.row_handlers.insert((rb.id, bi));
                        prog.handlers.push(Handler {
                            nparams: 1,
                            nlocals: cx.locals.len() as u32,
                            body,
                        });
                    }
                }
                p.handler_count = prog.handlers.len() as u32;
            }
            let tpl = p.templates.len() as u32;
            let mut tpls = Vec::new();
            let Some(row) = owned_block(
                ir,
                *block,
                tpl,
                &p,
                &mut strings,
                &structs,
                &mut loops,
                &mut tpls,
                Some((item, sid)),
            ) else {
                continue;
            };
            p.templates.extend(tpls);
            owned_rows.insert(*block);
            let reads: std::collections::BTreeSet<u32> =
                row.binds.iter().flat_map(|b| b.4.iter().copied()).collect();
            lists.push((
                i,
                EachSite {
                    anchor: 0,
                    slot: k,
                    key,
                    row,
                    reads: reads.into_iter().collect(),
                },
            ));
        }
        // Key-taking handlers only where the module builds the row (JS rows call handlers without it).
        let dropped: Vec<(BlockId, usize)> = p
            .row_handlers
            .iter()
            .filter(|(b, _)| !owned_rows.contains(b))
            .copied()
            .collect();
        for k in &dropped {
            p.row_handlers.remove(k);
            p.inline_handlers.remove(k);
        }
        // Node IDs: root bindings from 1, then the anchors, then the regions.
        // Rows take IDs from the instance's counter after these.
        let mut next_node = prog.bindings.len() as u32 + 1;
        for (i, site) in &mut sites {
            site.anchor = next_node;
            p.owned.insert(*i, next_node);
            next_node += 1;
        }
        for (i, site) in &mut lists {
            site.anchor = next_node;
            p.owned.insert(*i, next_node);
            p.owned_lists.push(*i);
            next_node += 1;
        }
        for (_, site) in &mut sites {
            site.base = next_node;
            next_node += 2 * site.size;
        }
        prog.first_row_id = next_node;
        prog.ifs = sites.into_iter().map(|(_, s)| s).collect();
        prog.eachs = lists.into_iter().map(|(_, s)| s).collect();
    }

    // 4. Aggregates over state arrays that depend only on the record are
    //    maintained by deltas instead of full passes: counts and integer sums,
    //    max / min, and (through hidden counter slots) some / every / counts
    //    inside larger expressions.
    let mut next = prog.n;
    let mut deriveds = Vec::new();
    for (d, mut e, mut deps, arr) in std::mem::take(&mut prog.deriveds) {
        let ty = p.slots[d as usize].ty;
        if let Some((src, c, agg)) = incremental(&e, &loops, &p.slots) {
            // Float sums would drift; max / min are exact.
            if ty == NumTy::I32 || (agg != Agg::Sum && ty == NumTy::F64) {
                prog.incr.push(Incr { d, src, c, agg });
                p.incremental.push(p.slots[d as usize].name.clone());
                deriveds.push((d, e, deps, arr));
                continue;
            }
        }
        let mut hidden = Vec::new();
        if !arr {
            lift_counts(&mut e, &mut loops, &p.slots, &mut next, &mut hidden);
        }
        if !hidden.is_empty() {
            p.incremental.push(p.slots[d as usize].name.clone());
        }
        for (h, full, src, inc) in hidden {
            deriveds.push((h, full, vec![src], false));
            prog.incr.push(inc);
            deps.push(h);
        }
        deriveds.push((d, e, deps, arr));
    }
    prog.deriveds = deriveds;
    prog.n = next;

    // 5. Both engines from the same program.
    prog.loops = loops;
    p.arrays = prog
        .array_slots
        .iter()
        .map(|&k| {
            let NumTy::Arr(sid) = p.slots[k as usize].ty else {
                unreachable!()
            };
            (
                k,
                structs[sid as usize]
                    .fields
                    .iter()
                    .map(|(n, t)| (n.clone(), t.code()))
                    .collect(),
            )
        })
        .collect();
    prog.ranks = strings.ranks;
    if let Some((why, by_items)) = heavy(&prog, &p.slots) {
        p.heavy = Some(why);
        p.heavy_by_items = by_items;
    }
    p.wat = wat::emit(&prog);
    p.bytes = wat::parse(&p.wat);
    p.js_engine = js::emit(&prog);
    p.strings = strings.list;
    p
}

/// `f` of a handler `() => f(item.key)` (or `() => { f(item.key) }`).
fn key_call(code: &str, item: &str, key: &str) -> Option<String> {
    let alloc = Allocator::default();
    let Some(Expression::ArrowFunctionExpression(a)) = parse_expr(&alloc, code) else {
        return None;
    };
    if !a.params.items.is_empty() || a.r#async {
        return None;
    }
    let e = match &a.body {
        ArrowFunctionBody::FunctionBody(b) => match b.statements.as_slice() {
            [Statement::ExpressionStatement(st)] => &st.expression,
            _ => return None,
        },
        body => body.as_expression()?,
    };
    let Expression::CallExpression(call) = e.without_parentheses() else {
        return None;
    };
    let Expression::Identifier(f) = &call.callee else {
        return None;
    };
    let [arg] = call.arguments.as_slice() else {
        return None;
    };
    let Expression::StaticMemberExpression(m) = arg.as_expression()?.without_parentheses() else {
        return None;
    };
    let Expression::Identifier(o) = &m.object else {
        return None;
    };
    (o.name == item && m.property.name == key).then(|| f.name.to_string())
}

/// The name a row handler's key argument goes by.
const ROW_KEY: &str = "__wf_row_key";

/// Rewrites `item.key` in a handler's code to the key argument; `None` if the
/// code still uses `item` otherwise (the handler then stays in JS).
fn key_rewriter(item: &str, key: &str) -> impl Fn(&str) -> Option<String> {
    let item = item.to_string();
    let key = key.to_string();
    move |code: &str| {
        let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let mut out = String::new();
        let mut rest = code;
        let mut used = false;
        while let Some(at) = rest.find(item.as_str()) {
            let before = rest[..at].chars().next_back();
            let after = &rest[at + item.len()..];
            let word = !before.is_some_and(|c| ident(c) || c == '.') && !after.starts_with(ident);
            if !word {
                out.push_str(&rest[..at + item.len()]);
                rest = after;
                continue;
            }
            let member = after
                .strip_prefix('.')
                .and_then(|a| a.strip_prefix(key.as_str()))
                .filter(|a| !a.starts_with(ident))?;
            out.push_str(&rest[..at]);
            out.push_str(ROW_KEY);
            rest = member;
            used = true;
        }
        out.push_str(rest);
        used.then_some(out)
    }
}

/// A block the module can build itself from a template: static markup, text
/// and attributes computed from component values, and events whose handlers
/// the module runs. Anything else (components, nested blocks, `bind:`, JS
/// handlers or values, …) keeps the block on the JS path.
#[allow(clippy::too_many_arguments)]
fn owned_block(
    ir: &ComponentIr,
    id: BlockId,
    tpl: u32,
    p: &WasmPlan,
    strings: &mut Strings,
    structs: &[StructDef],
    loops: &mut Vec<LoopFn>,
    templates: &mut Vec<BlockTemplate>,
    elem: Option<(&str, u16)>,
) -> Option<OwnedBlock> {
    let b = &ir.template.blocks[id as usize];
    // A row's only local is its record (no index).
    let locals_ok = match elem {
        None => b.locals.is_empty(),
        Some((name, _)) => b.locals.len() == 1 && b.locals[0].trim() == name,
    };
    if !locals_ok {
        return None;
    }
    // (target node, text slot), then what each binding does.
    enum Do {
        Value(Option<String>, E, NumTy, Vec<u32>),
        Event(String, u32, bool),
    }
    let mut targets: Vec<(&[u32], bool)> = Vec::new();
    let mut dos: Vec<Do> = Vec::new();
    for (i, bind) in b.bindings.iter().enumerate() {
        let (value, attr, slot) = match &bind.kind {
            BindingKind::Text { value } => (value, None, true),
            BindingKind::ElementText { value } => (value, None, false),
            BindingKind::Attr { name, value } if !matches!(name.as_str(), "value" | "checked") => {
                (value, Some(name.clone()), false)
            }
            BindingKind::Event { event, handler } => {
                let h = match p.inline_handlers.get(&(b.id, i)) {
                    Some(&h) => h,
                    None => {
                        let name = handler.code.trim();
                        // Only handlers called without arguments.
                        if !p.fn_params.get(name).is_some_and(|ps| ps.is_empty()) {
                            return None;
                        }
                        *p.fn_handlers.get(name)?
                    }
                };
                targets.push((&bind.path, false));
                dos.push(Do::Event(
                    event.clone(),
                    h,
                    p.row_handlers.contains(&(b.id, i)),
                ));
                continue;
            }
            _ => return None,
        };
        let alloc = Allocator::default();
        let expr = parse_expr(&alloc, &value.code)?;
        let mut cx = Cx::new(&p.slot_of, &p.slots, strings, structs, loops);
        if let Some((name, sid)) = elem {
            cx.elems.push((name.to_string(), sid));
        }
        let (e, ty) = compile_expr(&expr, &mut cx).ok()?;
        if matches!(ty, NumTy::Arr(_)) {
            return None;
        }
        let reads = cx.reads.iter().copied().collect();
        targets.push((&bind.path, slot));
        dos.push(Do::Value(attr, e, ty, reads));
    }
    let ts: Vec<tpl::Target> = targets
        .iter()
        .map(|(path, text_slot)| tpl::Target {
            path,
            text_slot: *text_slot,
        })
        .collect();
    // ByteMod's templates make SVG elements only inside an `<svg>` of their own.
    if b.namespace != Namespace::Html {
        return None;
    }
    let t = tpl::build(&b.html, &ts, strings)?;
    let mut out = OwnedBlock {
        tpl,
        marks: t.marks.len() as u32,
        roots: t.roots.clone(),
        binds: Vec::new(),
        events: Vec::new(),
    };
    for (d, &mark) in dos.into_iter().zip(&t.targets) {
        match d {
            Do::Value(attr, e, ty, reads) => {
                let op = match (attr.is_some(), ty) {
                    (false, NumTy::Bool) => op::SET_TEXT_BOOL,
                    (false, NumTy::Str) => op::SET_TEXT,
                    (false, _) => op::SET_TEXT_NUM,
                    (true, NumTy::Bool) => op::SET_ATTR_BOOL,
                    (true, NumTy::Str) => op::SET_ATTR,
                    (true, _) => op::SET_ATTR_NUM,
                };
                let name = attr.as_deref().map_or(0, |a| strings.intern(a));
                out.binds.push((mark, op, name, e, reads));
            }
            Do::Event(event, h, keyed) => out.events.push((mark, strings.intern(&event), h, keyed)),
        }
    }
    templates.push(BlockTemplate {
        words: t.words,
        html: b.html.clone(),
        marks: t.marks.into_iter().map(|m| (m.kind, m.path)).collect(),
    });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_of(src: &str) -> (ComponentIr, WasmPlan) {
        let out = build(src, "T");
        let ir = out.ir.unwrap();
        let doc = wingfold_syntax::parse(src).unwrap();
        let p = plan(&ir, doc.script.as_ref(), true);
        (ir, p)
    }

    #[test]
    fn comparators_as_keys() {
        let f = |d, fi| E::Field(d, fi);
        let sub = |x: E, y: E| E::Arith(Arith::Sub, Box::new(x), Box::new(y));
        let cmp = |op, x: E, y: E| E::Cmp(op, Box::new(x), Box::new(y));
        let keys = |e: &E| {
            sort_keys(e).map(|ks| {
                ks.iter()
                    .map(|(k, d)| format!("{k:?} {d}"))
                    .collect::<Vec<_>>()
            })
        };
        // a.x - b.x || b.y - a.y
        let e = E::Or(
            Box::new(sub(f(1, 0), f(0, 0))),
            Box::new(sub(f(0, 1), f(1, 1))),
        );
        assert_eq!(keys(&e).unwrap(), ["Field(0, 0) false", "Field(0, 1) true"]);
        // -(a.x - b.x)
        assert_eq!(
            keys(&E::Neg(Box::new(sub(f(1, 0), f(0, 0))))).unwrap(),
            ["Field(0, 0) true"]
        );
        // b.s.localeCompare(a.s)
        let (ra, rb) = (E::Rank(1, Box::new(f(1, 2))), E::Rank(1, Box::new(f(0, 2))));
        let lc = sub(
            cmp(Cmp::Gt, rb.clone(), ra.clone()),
            cmp(Cmp::Lt, rb.clone(), ra.clone()),
        );
        assert_eq!(keys(&lc).unwrap(), ["Rank(1, Field(0, 2)) true"]);
        // a.x < b.x ? -1 : a.x > b.x ? 1 : 0, and with the tests the other way round
        let tern = |t1, c1: f64, t2, c2: f64, rest: E| {
            E::Cond(
                Box::new(t1),
                Box::new(E::Num(c1)),
                Box::new(E::Cond(Box::new(t2), Box::new(E::Num(c2)), Box::new(rest))),
            )
        };
        let lt = cmp(Cmp::Lt, f(1, 0), f(0, 0));
        let gt = cmp(Cmp::Gt, f(1, 0), f(0, 0));
        assert_eq!(
            keys(&tern(lt.clone(), -1.0, gt.clone(), 1.0, E::Num(0.0))).unwrap(),
            ["Field(0, 0) false"]
        );
        assert_eq!(
            keys(&tern(
                gt.clone(),
                -1.0,
                lt.clone(),
                1.0,
                sub(f(1, 1), f(0, 1))
            ))
            .unwrap(),
            ["Field(0, 0) true", "Field(0, 1) false"]
        );
        // Not key orders: mixed sides, inconsistent ternary, a test on equality.
        assert!(keys(&sub(f(1, 0), f(0, 1))).is_none());
        assert!(keys(&E::Arith(Arith::Mul, Box::new(f(1, 0)), Box::new(f(0, 0)))).is_none());
        assert!(keys(&tern(lt.clone(), -1.0, gt, -1.0, E::Num(0.0))).is_none());
        assert!(keys(&E::Cond(
            Box::new(cmp(Cmp::Eq, f(1, 0), f(0, 0))),
            Box::new(E::Num(0.0)),
            Box::new(sub(f(1, 0), f(0, 0)))
        ))
        .is_none());
        assert!(keys(&tern(
            lt,
            -1.0,
            cmp(Cmp::Gt, f(1, 1), f(0, 1)),
            1.0,
            E::Num(0.0)
        ))
        .is_none());
    }

    #[test]
    fn counter_plan() {
        let (_, p) = plan_of(
            r#"<script>
let count = $state<i32>(0)
let label = $state("x")
let double = $derived(count * 2)
let big = $derived(double > 10)
function inc() { count++ }
</script>
<button onclick={() => count += 5}>{label}{count}</button><p>{double} {big}</p>"#,
        );
        let names: Vec<_> = p
            .slots
            .iter()
            .map(|s| (s.name.as_str(), s.ty, s.derived))
            .collect();
        assert_eq!(
            names,
            [
                ("count", NumTy::I32, false),
                ("label", NumTy::Str, false),
                ("double", NumTy::I32, true),
                ("big", NumTy::Bool, true)
            ]
        );
        assert!(p.fallbacks.is_empty(), "{:?}", p.fallbacks);
        assert_eq!(p.fn_handlers["inc"], 0);
        assert_eq!(p.inline_handlers.len(), 1);
        assert_eq!(p.root_bindings.len(), 4, "label, count, double, big");
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn unsupported_things_fall_back() {
        let (_, p) = plan_of(
            r#"<script>
let n = $state(1)
let s = $derived(String(n))
async function load() { n = await fetch("/") }
function sum() { n = Math.max(n, 3) % 2 }
</script>"#,
        );
        assert!(p.fallbacks.iter().any(|(n, _)| n == "s"));
        assert!(p.fallbacks.iter().any(|(n, _)| n == "load()"));
        assert!(p.fn_handlers.contains_key("sum"));
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn strings() {
        let (_, p) = plan_of(
            r#"<script>
let filter = $state<"all" | "done">("all")
let n = $state<i32>(0)
let cls = $derived(filter === "done" ? "on" : "")
let label = $derived(`count: ${3}`)
let joined = $derived(filter + "!")
function toggle() { filter = filter === "all" ? "done" : "all" }
</script>
<p class={(n > 2 ? "big" : "") + " wf-123"}>{cls}{label}</p><button onclick={toggle}>x</button><style>p{}</style>"#,
        );
        let names: Vec<_> = p.slots.iter().map(|s| (s.name.as_str(), s.ty)).collect();
        assert_eq!(
            names,
            [
                ("filter", NumTy::Str),
                ("n", NumTy::I32),
                ("cls", NumTy::Str),
                ("label", NumTy::Str)
            ]
        );
        assert!(
            p.fallbacks
                .iter()
                .any(|(n, r)| n == "joined" && r.contains("concatenat")),
            "{:?}",
            p.fallbacks
        );
        assert!(p.fn_handlers.contains_key("toggle"));
        assert_eq!(p.strings[0], "");
        for s in ["all", "done", "on", "count: 3", "big wf-123", " wf-123"] {
            assert!(
                p.strings.iter().any(|x| x == s),
                "missing {s:?} in {:?}",
                p.strings
            );
        }
        assert!(p.root_bindings.len() >= 3, "class attr + two texts");
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn arrays_of_structs() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/Tasks.wf"
        ))
        .unwrap();
        let (_, p) = plan_of(&src);
        let names: Vec<_> = p.slots.iter().map(|s| (s.name.as_str(), s.ty)).collect();
        assert_eq!(
            names,
            [
                ("tasks", NumTy::Arr(0)),
                ("nextId", NumTy::I32),
                ("draft", NumTy::Str),
                ("showDone", NumTy::Bool),
                ("visible", NumTy::Arr(0)),
                ("doneCount", NumTy::I32),
                ("total", NumTy::I32),
                ("allDone", NumTy::Bool)
            ]
        );
        // Only the async loader stays in JS.
        assert_eq!(
            p.fallbacks
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            ["reload()"],
            "{:?}",
            p.fallbacks
        );
        for f in ["add", "toggle", "clearDone"] {
            assert!(
                p.fn_handlers.contains_key(f),
                "{f} should compile: {:?}",
                p.fallbacks
            );
        }
        assert_eq!(p.fn_params["toggle"], [1]);
        assert_eq!(
            p.incremental,
            ["doneCount", "total", "allDone"],
            "counts, integer sums, and `every` through a hidden counter; visible is not"
        );
        assert_eq!(p.arrays.len(), 2);
        assert_eq!(
            p.arrays[0]
                .1
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            ["id", "title", "done", "points"]
        );
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn delta_aggregates() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/Ledger.wf"
        ))
        .unwrap();
        let (_, p) = plan_of(&src);
        assert!(p.fallbacks.is_empty(), "{:?}", p.fallbacks);
        assert_eq!(
            p.incremental,
            ["cnt", "sum", "len", "hi", "lo", "anyBig", "allOn", "mixed"],
            "the *Full twins read `seed` and stay full passes"
        );
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    fn exports_of(bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(bytes) {
            if let wasmparser::Payload::ExportSection(s) = payload.unwrap() {
                out.extend(s.into_iter().map(|e| e.unwrap().name.to_string()));
            }
        }
        out
    }

    fn example(name: &str) -> WasmPlan {
        let path = format!("{}/../../examples/{name}.wf", env!("CARGO_MANIFEST_DIR"));
        plan_of(&std::fs::read_to_string(path).unwrap()).1
    }

    #[test]
    fn unused_runtime_code_is_left_out() {
        // Counter has no arrays: no array code, no array exports, no revision counter.
        let p = example("Counter");
        wasmparser::validate(&p.bytes).expect("valid wasm");
        for gone in [
            "$arr_new",
            "$arr_push",
            "$arr_free",
            "$arr_splice",
            "$rowptr",
            "$ix",
            "$sx",
            "$bump_rev",
            "$write_arr",
            "$rev",
            "$rk",
        ] {
            assert!(
                !p.wat.contains(&format!("{gone} ")),
                "{gone} left in:\n{}",
                p.wat
            );
        }
        let mut names = exports_of(&p.bytes);
        names.sort();
        let mut want: Vec<String> = [
            "memory", "alloc", "free", "init", "render", "set", "get", "cmd_len", "clear",
        ]
        .iter()
        .map(|n| export_name(n))
        .collect();
        want.extend((0..p.handler_count).map(|i| i.to_string()));
        want.sort();
        assert_eq!(names, want);

        // Rows has arrays: the array exports and the code they reach stay.
        let p = example("Rows");
        wasmparser::validate(&p.bytes).expect("valid wasm");
        let names = exports_of(&p.bytes);
        for n in ["set_arr", "arr_new", "arr_len", "arr_data"] {
            assert!(names.contains(&export_name(n)), "{n} in {names:?}");
        }
        assert!(p.wat.contains("(func $arr_new ") && p.wat.contains("(func $arr_free "));
    }

    #[test]
    fn export_names_are_short() {
        assert_eq!(export_name("memory"), "a");
        assert_eq!(export_name("rank_table"), "o");
        assert_eq!(export_name("h0"), "0");
        assert_eq!(export_name("h12"), "12");
        // Every export of every example is one of the short names.
        for name in ["Counter", "Rows", "Ledger", "Board", "Sorter", "Roster"] {
            for e in exports_of(&example(name).bytes) {
                assert!(e.len() <= 2, "{name}: {e}");
            }
        }
    }

    #[test]
    fn exports_match_the_runtime() {
        // The runtime calls the exports by these names: its `WasmExports` documents
        // each member as `/** <name>… */` followed by the member.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/runtime/src/engine.ts"
        );
        let Ok(rt) = std::fs::read_to_string(path) else {
            return; // the published crate has no runtime next to it
        };
        let body = rt
            .split("interface WasmExports {")
            .nth(1)
            .expect("WasmExports in engine.ts");
        let body = &body[..body.find("\n}").unwrap()];
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        for name in EXPORTS {
            let at = lines
                .iter()
                .position(|l| {
                    l.strip_prefix("/** ")
                        .is_some_and(|d| d.split(['(', ':', ' ']).next() == Some(name))
                })
                .unwrap_or_else(|| panic!("{name} is not in WasmExports"));
            let member = lines[at + 1];
            assert!(
                member.starts_with(&export_name(name))
                    && !member[1..2].chars().all(char::is_alphanumeric),
                "{name}: {member}"
            );
        }
    }

    #[test]
    fn string_order() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/Roster.wf"
        ))
        .unwrap();
        let rank_table = format!("(export \"{}\")", export_name("rank_table"));
        let (_, p) = plan_of(&src);
        assert!(p.fallbacks.is_empty(), "{:?}", p.fallbacks);
        assert_eq!(
            p.incremental,
            ["early"],
            "a string comparison against a constant stays row-only"
        );
        assert!(
            p.wat.contains(&rank_table) && p.wat.contains("(i32.const 3))"),
            "both orders used"
        );
        assert!(p
            .js_engine
            .contains(&format!("{}() {{ return 3; }}", export_name("rank_kinds"))));
        wasmparser::validate(&p.bytes).expect("valid wasm");

        let (_, p) = plan_of(
            r#"<script>
let a = $state("x")
let b = $derived(a + "!")
let lc = $derived(a.localeCompare("y", "ja"))
</script><p>{b}</p>"#,
        );
        assert!(
            !p.wat.contains(&rank_table),
            "no ordered comparison compiled, no rank table"
        );
        assert!(
            p.fallbacks
                .iter()
                .any(|(n, why)| n == "lc" && why.contains("localeCompare")),
            "{:?}",
            p.fallbacks
        );
    }

    #[test]
    fn array_fallbacks() {
        let (_, p) = plan_of(
            r#"<script>
interface P { x: f64; tags: string[] }
interface Q { x: f64 }
let ps = $state<P[]>([])
let qs = $state<Q[]>([])
let nested = $derived(qs.filter(a => qs.some(b => b.x > a.x)).length)
function f() { qs.push({ x: qs.length }); qs.sort() }
</script>"#,
        );
        assert!(
            p.fallbacks.iter().any(|(n, _)| n == "interface P"),
            "{:?}",
            p.fallbacks
        );
        assert!(p.fallbacks.iter().any(|(n, _)| n == "ps"));
        assert!(
            !p.fallbacks.iter().any(|(n, _)| n == "nested"),
            "nested loops compile: {:?}",
            p.fallbacks
        );
        assert!(
            p.fallbacks
                .iter()
                .any(|(n, r)| n == "f()" && r.contains("comparison function")),
            "{:?}",
            p.fallbacks
        );
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn sort_map_nested() {
        let src = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/Board.wf"
        ))
        .unwrap();
        let (_, p) = plan_of(&src);
        assert!(p.fallbacks.is_empty(), "{:?}", p.fallbacks);
        let names: Vec<_> = p.slots.iter().map(|s| (s.name.as_str(), s.ty)).collect();
        assert_eq!(
            names,
            [
                ("players", NumTy::Arr(0)),
                ("ranked", NumTy::Arr(0)),
                ("rows", NumTy::Arr(1)),
                ("leaders", NumTy::I32),
                ("teamOfBest", NumTy::F64)
            ]
        );
        for f in ["boost", "byId", "byScore"] {
            assert!(p.fn_handlers.contains_key(f));
        }
        wasmparser::validate(&p.bytes).expect("valid wasm");
    }

    #[test]
    fn map_needs_a_declared_type() {
        let (_, p) = plan_of("<script>interface A { x: i32 } let xs = $state<A[]>([]); let ys = $derived(xs.map(a => ({ x: a.x })))</script>");
        assert!(
            p.fallbacks
                .iter()
                .any(|(n, r)| n == "ys" && r.contains("declare")),
            "{:?}",
            p.fallbacks
        );
    }

    #[test]
    fn nothing_eligible_means_empty_plan() {
        let (_, p) =
            plan_of("<script>let s = $state<Map<string, i32>>(new Map())</script><p>{s}</p>");
        assert!(p.is_empty());
    }
}

#[cfg(test)]
mod bytemod_format {
    use super::op;

    #[test]
    fn head_words_match_the_bytemod_spec() {
        // SPEC.md 3.1 and 3.2.1 (user-defined operations of Wingfold).
        assert_eq!(
            [
                op::SET_TEXT,
                op::SET_TEXT_NUM,
                op::SET_ATTR,
                op::SET_TEXT_BOOL,
                op::SET_ATTR_NUM,
                op::SET_ATTR_BOOL
            ],
            [0x20, 0x21, 0x22, 0x2B, 0x2C, 0x2D]
        );
        assert_eq!(
            [op::NOTIFY, op::ROW_CHANGED, op::ARRAY_RESHAPED],
            [0x1C0, 0x2C1, 0x1C2]
        );
        for core in [
            op::SET_TEXT,
            op::SET_TEXT_NUM,
            op::SET_ATTR,
            op::SET_TEXT_BOOL,
            op::SET_ATTR_NUM,
            op::SET_ATTR_BOOL,
        ] {
            assert!(
                bytemod_proto::op::arg_count(core as u8).is_some(),
                "0x{core:x} is a core operation"
            );
        }
        assert_eq!(super::MAGIC, 0x444F_4D42);
        assert_eq!(super::HEADER, 12);
    }
}
