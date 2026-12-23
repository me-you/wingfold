//! The program as a tree, compiled from TypeScript with oxc.
//! Both the WAT and the JS engine are emitted from this tree, so the two
//! run exactly the same algorithm.

use std::collections::{BTreeSet, HashMap};

use oxc_ast::ast::*;
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

use crate::{NumTy, Slot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    /// JS `%` (truncated remainder)
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Math1 {
    Abs,
    Floor,
    Ceil,
    Trunc,
    Sqrt,
    Round,
}

/// The string table. Every string the program can hold has exactly one id,
/// so string equality is id equality. Id 0 is always the empty string.
#[derive(Debug, Clone)]
pub struct Strings {
    pub list: Vec<String>,
    map: HashMap<String, u32>,
    /// Orders the program compares strings by (bit 0: `<` code-unit order,
    /// bit 1: `localeCompare`). The runtime keeps a rank table for each.
    pub ranks: u8,
}

impl Strings {
    pub fn new() -> Self {
        let mut s = Self {
            list: Vec::new(),
            map: HashMap::new(),
            ranks: 0,
        };
        s.intern("");
        s
    }
    pub fn intern(&mut self, v: &str) -> u32 {
        if let Some(&id) = self.map.get(v) {
            return id;
        }
        let id = self.list.len() as u32;
        self.list.push(v.to_string());
        self.map.insert(v.to_string(), id);
        id
    }
}

/// An `interface` usable as an array element: every field is a scalar,
/// stored as one f64 (strings as string-table ids).
#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, NumTy)>,
}

/// JS `String(n)` for the numbers that appear as literals.
fn js_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e21 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// A value expression. Booleans are 0 / 1, strings are string-table ids,
/// arrays are array handles.
#[derive(Debug, Clone)]
pub enum E {
    Num(f64),
    /// A string constant (string-table id).
    Str(u32),
    Load(u32),
    /// A handler parameter or `const` (index in the handler's locals).
    Local(u32),
    /// Field of an element being visited: depth 0 is the innermost loop's
    /// element, depth 1 the element of the loop around it, and so on.
    Field(u32, u32),
    /// The accumulator inside `reduce`.
    Acc,
    /// Call loop function `id` with the handler locals in scope.
    Loop(u32, Vec<E>),
    /// `arr.length` (no filter)
    Len(u32),
    /// `arr[i].field`
    IndexField(u32, Box<E>, u32),
    Neg(Box<E>),
    Not(Box<E>),
    Arith(Arith, Box<E>, Box<E>),
    Cmp(Cmp, Box<E>, Box<E>),
    /// JS `a && b`: `b` if `a` is truthy, else `a`
    And(Box<E>, Box<E>),
    /// JS `a || b`
    Or(Box<E>, Box<E>),
    Cond(Box<E>, Box<E>, Box<E>),
    Math(Math1, Box<E>),
    Min(Vec<E>),
    Max(Vec<E>),
    /// Coerce to i32 semantics (truncate).
    ToInt(Box<E>),
    /// Coerce to 0 / 1.
    ToBool(Box<E>),
    /// Position of a string in the order `kind` (0: code units as JS `<`,
    /// 1: `localeCompare`); equal positions compare equal. i32.
    Rank(u8, Box<E>),
}

/// One pass over an array slot. `preds` are the conditions of chained
/// `.filter()` calls; elements failing any of them are skipped.
#[derive(Debug, Clone)]
pub enum LoopKind {
    /// `.length` after filters → i32
    Count,
    Some(E),
    Every(E),
    /// Index among the elements passing `preds`, or -1.
    FindIndex(E),
    Reduce {
        init: E,
        body: E,
    },
    /// `.filter(...)` as a value: a new array (derived slots only).
    FilterNew,
    /// `arr = arr.filter(...)`: drop failing elements in place.
    Compact,
    /// `.map(t => ({...}))` into a new array of another struct (field values, stride).
    MapNew {
        fields: Vec<E>,
        out_nf: u32,
    },
    /// `arr.toSorted(cmp)` / `[...arr].sort(cmp)`: filtered copy, then stable sort.
    /// The comparator sees `a` at depth 1 and `b` at depth 0.
    SortNew(E),
    /// `arr.sort(cmp)` in a handler.
    SortInPlace(E),
}

#[derive(Debug, Clone)]
pub struct LoopFn {
    pub kind: LoopKind,
    pub slot: u32,
    pub preds: Vec<E>,
    /// Number of handler locals passed in.
    pub nargs: u32,
    /// Elements of enclosing loops passed in (nested array operations).
    pub outers: u32,
    /// Record stride in f64s: the fields, then the record's revision.
    pub nf: u32,
}

/// A statement in a handler.
#[derive(Debug, Clone)]
pub enum S {
    /// Store if changed, and flag the slot.
    Write(u32, E),
    If(E, Vec<S>, Vec<S>),
    /// Bring deriveds up to date before a statement that reads them.
    Propagate,
    /// `const name = e` (local index, value)
    Local(u32, E),
    /// `arr.push({...})`: field values in declaration order
    Push(u32, Vec<E>),
    /// `arr[i].f = v`
    SetField(u32, E, u32, E),
    /// `arr.splice(i, n)`
    Splice(u32, E, E),
    /// `arr = []`
    Clear(u32),
    /// Run a loop function for its effect (Compact).
    Run(u32, Vec<E>),
    /// Mark an array slot changed. `true`: its records were added, removed
    /// or replaced in a way that needs aggregates over it fully recomputed.
    Touch(u32, bool),
}

pub struct Cx<'p> {
    pub slot_of: &'p HashMap<String, u32>,
    pub slots: &'p [Slot],
    pub strings: &'p mut Strings,
    pub structs: &'p [StructDef],
    pub loops: &'p mut Vec<LoopFn>,
    /// Slots read by the expression being compiled.
    pub reads: BTreeSet<u32>,
    /// Handler parameters and `const`s, in declaration order.
    pub locals: Vec<(String, NumTy)>,
    /// Element parameters of the callbacks being compiled, innermost last.
    pub(crate) elems: Vec<(String, u16)>,
    acc: Option<(String, NumTy)>,
    /// Struct the value being compiled should produce, for `.map(...)`.
    pub expect: Option<u16>,
}

impl<'p> Cx<'p> {
    pub fn new(
        slot_of: &'p HashMap<String, u32>,
        slots: &'p [Slot],
        strings: &'p mut Strings,
        structs: &'p [StructDef],
        loops: &'p mut Vec<LoopFn>,
    ) -> Self {
        Self {
            slot_of,
            slots,
            strings,
            structs,
            loops,
            reads: BTreeSet::new(),
            locals: Vec::new(),
            elems: Vec::new(),
            acc: None,
            expect: None,
        }
    }
    fn reads_derived(&self) -> bool {
        self.reads.iter().any(|k| self.slots[*k as usize].derived)
    }
    fn array_slot(&mut self, name: &str) -> Option<(u32, u16)> {
        let &k = self.slot_of.get(name)?;
        match self.slots[k as usize].ty {
            NumTy::Arr(sid) => {
                self.reads.insert(k);
                Some((k, sid))
            }
            _ => None,
        }
    }
    fn field(&self, sid: u16, name: &str) -> Result<(u32, NumTy), String> {
        let st = &self.structs[sid as usize];
        st.fields
            .iter()
            .position(|(n, _)| n == name)
            .map(|i| (i as u32, st.fields[i].1))
            .ok_or_else(|| format!("`{}` has no field `{name}`", st.name))
    }
    fn make_loop(&mut self, kind: LoopKind, slot: u32, preds: Vec<E>, sid: u16) -> E {
        let id = self.loops.len() as u32;
        let nargs = self.locals.len() as u32;
        let nf = self.structs[sid as usize].fields.len() as u32 + 1;
        let outers = self.elems.len() as u32;
        self.loops.push(LoopFn {
            kind,
            slot,
            preds,
            nargs,
            outers,
            nf,
        });
        E::Loop(id, (0..nargs).map(E::Local).collect())
    }
}

type CResult = Result<(E, NumTy), String>;

fn b(e: E) -> Box<E> {
    Box::new(e)
}

fn scalar(t: NumTy) -> bool {
    !matches!(t, NumTy::Arr(_))
}

/// `a + b` where a string is involved: only constants (and choices between
/// constants) can be joined, and that happens here, at compile time.
///
/// `(big ? "big" : "") + " wf-1a2b"` → `big ? "big wf-1a2b" : " wf-1a2b"`
fn fold(a: (E, NumTy), c: (E, NumTy), st: &mut Strings) -> Result<E, String> {
    const MSG: &str = "strings can be concatenated only when both are constants (concatenating changing strings is not supported)";
    let lit = |x: &(E, NumTy), st: &Strings| -> Option<String> {
        match x {
            (E::Str(id), _) => Some(st.list[*id as usize].clone()),
            (E::Num(v), NumTy::I32 | NumTy::F64) => Some(js_num(*v)),
            _ => None,
        }
    };
    if let (Some(x), Some(y)) = (lit(&a, st), lit(&c, st)) {
        return Ok(E::Str(st.intern(&(x + &y))));
    }
    match (a, c) {
        ((E::Cond(t, a1, a2), ty), c) => Ok(E::Cond(
            t,
            b(fold((*a1, ty), c.clone(), st)?),
            b(fold((*a2, ty), c, st)?),
        )),
        (a, (E::Cond(t, c1, c2), ty)) => Ok(E::Cond(
            t,
            b(fold(a.clone(), (*c1, ty), st)?),
            b(fold(a, (*c2, ty), st)?),
        )),
        _ => Err(MSG.into()),
    }
}

/// The body of `x => expr` or `x => { return expr }`.
fn arrow_expr<'b, 'a>(a: &'b ArrowFunctionExpression<'a>) -> Result<&'b Expression<'a>, String> {
    match &a.body {
        ArrowFunctionBody::FunctionBody(body) => match body.statements.as_slice() {
            [Statement::ReturnStatement(r)] => r
                .argument
                .as_ref()
                .ok_or_else(|| "a callback that returns no value".to_string()),
            _ => Err("a callback must be one expression or a single return".into()),
        },
        body => body
            .as_expression()
            .ok_or_else(|| "a callback of this shape is not supported".to_string()),
    }
}

fn param_name(a: &ArrowFunctionExpression, i: usize) -> Result<String, String> {
    match a.params.items.get(i).map(|p| &p.pattern) {
        Some(BindingPattern::BindingIdentifier(id)) => Ok(id.name.to_string()),
        _ => Err("callback parameters must be plain names (destructuring is not supported)".into()),
    }
}

/// Compiles the body of a callback with its element parameters in scope
/// (`names` outermost first; the last one is depth 0).
fn with_elems<T>(
    cx: &mut Cx,
    names: Vec<(String, u16)>,
    f: impl FnOnce(&mut Cx) -> Result<T, String>,
) -> Result<T, String> {
    let n = names.len();
    // An accumulator belongs to its own loop; inner callbacks cannot see it.
    let acc = cx.acc.take();
    cx.elems.extend(names);
    let r = f(cx);
    cx.elems.truncate(cx.elems.len() - n);
    cx.acc = acc;
    r
}

/// Compiles `t => cond` with `t` bound to the current element.
fn compile_pred(e: &Expression, sid: u16, cx: &mut Cx) -> Result<E, String> {
    let Expression::ArrowFunctionExpression(a) = e.without_parentheses() else {
        return Err("write the callback as an arrow function".into());
    };
    let name = param_name(a, 0)?;
    if a.params.items.len() > 1 {
        return Err("the callback's second parameter (the index) is not supported".into());
    }
    let (p, t) = with_elems(cx, vec![(name, sid)], |cx| compile_expr(arrow_expr(a)?, cx))?;
    if !scalar(t) {
        return Err("an array cannot be used as a condition".into());
    }
    Ok(p)
}

/// Compiles a sort comparator `(a, b) => number`.
fn compile_cmp(e: &Expression, sid: u16, cx: &mut Cx) -> Result<E, String> {
    let Expression::ArrowFunctionExpression(a) = e.without_parentheses() else {
        return Err("write the comparison function as an arrow function".into());
    };
    if !cx.elems.is_empty() {
        return Err("sorting inside a callback is not supported".into());
    }
    let (x, y) = (param_name(a, 0)?, param_name(a, 1)?);
    let (c, t) = with_elems(cx, vec![(x, sid), (y, sid)], |cx| {
        compile_expr(arrow_expr(a)?, cx)
    })?;
    if !matches!(t, NumTy::I32 | NumTy::F64 | NumTy::Bool) {
        return Err("the comparison function must return a number".into());
    }
    Ok(c)
}

/// `arr.toSorted(cmp)`, `[...arr].sort(cmp)`, `arr.slice().sort(cmp)` → (source, comparator)
fn sorted_copy<'b, 'a>(e: &'b Expression<'a>) -> Option<(&'b Expression<'a>, &'b Expression<'a>)> {
    let Expression::CallExpression(call) = e.without_parentheses() else {
        return None;
    };
    let Expression::StaticMemberExpression(m) = &call.callee else {
        return None;
    };
    let cmp = call.arguments.first()?.as_expression()?;
    match (m.property.name.as_str(), m.object.without_parentheses()) {
        ("toSorted", src) => Some((src, cmp)),
        ("sort", Expression::ArrayExpression(arr)) if arr.elements.len() == 1 => {
            match &arr.elements[0] {
                ArrayExpressionElement::SpreadElement(sp) => Some((&sp.argument, cmp)),
                _ => None,
            }
        }
        ("sort", Expression::CallExpression(sl)) => match &sl.callee {
            Expression::StaticMemberExpression(sm)
                if sm.property.name == "slice" && sl.arguments.is_empty() =>
            {
                Some((&sm.object, cmp))
            }
            _ => None,
        },
        _ => None,
    }
}

/// An array slot, optionally narrowed by chained `.filter(...)` calls.
fn array_src(e: &Expression, cx: &mut Cx) -> Result<(u32, Vec<E>, u16), String> {
    match e.without_parentheses() {
        Expression::Identifier(id) => cx
            .array_slot(&id.name)
            .map(|(k, sid)| (k, Vec::new(), sid))
            .ok_or_else(|| format!("`{}` is not a WASM array", id.name)),
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(m) = &call.callee else {
                return Err("this array expression is not supported".into());
            };
            if m.property.name != "filter" {
                return Err(format!(
                    "`{}` of an array is not supported",
                    m.property.name
                ));
            }
            let (k, mut preds, sid) = array_src(&m.object, cx)?;
            let arg = call
                .arguments
                .first()
                .and_then(|a| a.as_expression())
                .ok_or("pass one function to filter")?;
            preds.push(compile_pred(arg, sid, cx)?);
            Ok((k, preds, sid))
        }
        _ => Err("this array expression is not supported".into()),
    }
}

pub fn compile_expr(e: &Expression, cx: &mut Cx) -> CResult {
    match e {
        Expression::NumericLiteral(n) => {
            let ty = if n.value.fract() == 0.0 && n.value.abs() < 2f64.powi(31) {
                NumTy::I32
            } else {
                NumTy::F64
            };
            Ok((E::Num(n.value), ty))
        }
        Expression::BooleanLiteral(l) => Ok((E::Num(if l.value { 1.0 } else { 0.0 }), NumTy::Bool)),
        Expression::StringLiteral(l) => Ok((
            E::Str(cx.strings.intern(l.value.as_str().unwrap_or_default())),
            NumTy::Str,
        )),
        Expression::TemplateLiteral(t) => {
            let quasi = |i: usize, cx: &mut Cx| -> Result<(E, NumTy), String> {
                let q = t.quasis[i]
                    .value
                    .cooked
                    .and_then(|c| c.as_str())
                    .ok_or("an invalid escape in a template string")?;
                Ok((E::Str(cx.strings.intern(q)), NumTy::Str))
            };
            let mut acc = quasi(0, cx)?;
            for (i, e) in t.expressions.iter().enumerate() {
                let x = compile_expr(e, cx)?;
                acc = (fold(acc, x, cx.strings)?, NumTy::Str);
                let q = quasi(i + 1, cx)?;
                acc = (fold(acc, q, cx.strings)?, NumTy::Str);
            }
            Ok(acc)
        }
        Expression::Identifier(id) => {
            let name = id.name.as_str();
            if let Some((a, t)) = &cx.acc {
                if a == name {
                    return Ok((E::Acc, *t));
                }
            }
            if cx.elems.iter().any(|(n, _)| n == name) {
                return Err("an element itself cannot be used as a value (name a field)".into());
            }
            if let Some(i) = cx.locals.iter().rposition(|(n, _)| n == name) {
                return Ok((E::Local(i as u32), cx.locals[i].1));
            }
            match cx.slot_of.get(name) {
                Some(&k) => {
                    cx.reads.insert(k);
                    Ok((E::Load(k), cx.slots[k as usize].ty))
                }
                None => Err(format!("`{name}` is not a WASM value")),
            }
        }
        Expression::ParenthesizedExpression(p) => compile_expr(&p.expression, cx),
        Expression::TSAsExpression(a) => compile_expr(&a.expression, cx),
        Expression::TSNonNullExpression(a) => compile_expr(&a.expression, cx),
        Expression::StaticMemberExpression(m) => {
            if m.property.name == "length" {
                let (k, preds, sid) = array_src(&m.object, cx)?;
                return Ok((
                    if preds.is_empty() {
                        E::Len(k)
                    } else {
                        cx.make_loop(LoopKind::Count, k, preds, sid)
                    },
                    NumTy::I32,
                ));
            }
            match m.object.without_parentheses() {
                Expression::Identifier(o)
                    if cx.elems.iter().any(|(n, _)| n.as_str() == o.name.as_str()) =>
                {
                    let pos = cx
                        .elems
                        .iter()
                        .rposition(|(n, _)| n.as_str() == o.name.as_str())
                        .unwrap();
                    let depth = (cx.elems.len() - 1 - pos) as u32;
                    let sid = cx.elems[pos].1;
                    let (fi, ty) = cx.field(sid, &m.property.name)?;
                    Ok((E::Field(depth, fi), ty))
                }
                Expression::ComputedMemberExpression(c) => {
                    let Expression::Identifier(arr) = c.object.without_parentheses() else {
                        return Err("this element reference is not supported".into());
                    };
                    let (k, sid) = cx
                        .array_slot(&arr.name)
                        .ok_or_else(|| format!("`{}` is not a WASM array", arr.name))?;
                    let (fi, ty) = cx.field(sid, &m.property.name)?;
                    let (idx, it) = compile_expr(&c.expression, cx)?;
                    if !scalar(it) || it == NumTy::Str {
                        return Err("an index must be a number".into());
                    }
                    Ok((E::IndexField(k, b(idx), fi), ty))
                }
                _ => Err(format!("reading `.{}` is not supported", m.property.name)),
            }
        }
        Expression::UnaryExpression(u) => {
            let (x, ty) = compile_expr(&u.argument, cx)?;
            if !scalar(ty) {
                return Err("operators cannot be used on arrays".into());
            }
            let num = if ty == NumTy::Bool { NumTy::I32 } else { ty };
            if ty == NumTy::Str && u.operator != UnaryOperator::LogicalNot {
                return Err("operations that turn a string into a number are not supported".into());
            }
            match u.operator {
                UnaryOperator::UnaryNegation => Ok((E::Neg(b(x)), num)),
                UnaryOperator::UnaryPlus => Ok((x, num)),
                UnaryOperator::LogicalNot => Ok((E::Not(b(x)), NumTy::Bool)),
                _ => Err(format!(
                    "the operator `{}` is not supported",
                    u.operator.as_str()
                )),
            }
        }
        Expression::BinaryExpression(be) => {
            let (l, lt) = compile_expr(&be.left, cx)?;
            let (r, rt) = compile_expr(&be.right, cx)?;
            if !scalar(lt) || !scalar(rt) {
                return Err("operators cannot be used on arrays".into());
            }
            if lt == NumTy::Str || rt == NumTy::Str {
                return match be.operator {
                    BinaryOperator::Addition => {
                        Ok((fold((l, lt), (r, rt), cx.strings)?, NumTy::Str))
                    }
                    // Interned: equal strings have equal ids.
                    BinaryOperator::Equality | BinaryOperator::StrictEquality if lt == rt => {
                        Ok((E::Cmp(Cmp::Eq, b(l), b(r)), NumTy::Bool))
                    }
                    BinaryOperator::Inequality | BinaryOperator::StrictInequality if lt == rt => {
                        Ok((E::Cmp(Cmp::Ne, b(l), b(r)), NumTy::Bool))
                    }
                    // Ordered: compare positions in the runtime's rank table.
                    BinaryOperator::LessThan
                    | BinaryOperator::LessEqualThan
                    | BinaryOperator::GreaterThan
                    | BinaryOperator::GreaterEqualThan
                        if lt == rt =>
                    {
                        let op = match be.operator {
                            BinaryOperator::LessThan => Cmp::Lt,
                            BinaryOperator::LessEqualThan => Cmp::Le,
                            BinaryOperator::GreaterThan => Cmp::Gt,
                            _ => Cmp::Ge,
                        };
                        cx.strings.ranks |= 1;
                        Ok((
                            E::Cmp(op, b(E::Rank(0, b(l))), b(E::Rank(0, b(r)))),
                            NumTy::Bool,
                        ))
                    }
                    op => Err(format!("`{}` on strings is not supported", op.as_str())),
                };
            }
            let int = lt != NumTy::F64 && rt != NumTy::F64;
            let arith = |op: Arith, keep_int: bool| {
                Ok((
                    E::Arith(op, b(l.clone()), b(r.clone())),
                    if keep_int && int {
                        NumTy::I32
                    } else {
                        NumTy::F64
                    },
                ))
            };
            let cmp = |op: Cmp| Ok((E::Cmp(op, b(l.clone()), b(r.clone())), NumTy::Bool));
            match be.operator {
                BinaryOperator::Addition => arith(Arith::Add, true),
                BinaryOperator::Subtraction => arith(Arith::Sub, true),
                BinaryOperator::Multiplication => arith(Arith::Mul, true),
                BinaryOperator::Division => arith(Arith::Div, false),
                BinaryOperator::Remainder => arith(Arith::Rem, true),
                BinaryOperator::Equality | BinaryOperator::StrictEquality => cmp(Cmp::Eq),
                BinaryOperator::Inequality | BinaryOperator::StrictInequality => cmp(Cmp::Ne),
                BinaryOperator::LessThan => cmp(Cmp::Lt),
                BinaryOperator::LessEqualThan => cmp(Cmp::Le),
                BinaryOperator::GreaterThan => cmp(Cmp::Gt),
                BinaryOperator::GreaterEqualThan => cmp(Cmp::Ge),
                op => Err(format!("the operator `{}` is not supported", op.as_str())),
            }
        }
        Expression::LogicalExpression(l) => {
            let (a, at) = compile_expr(&l.left, cx)?;
            let (c, ct) = compile_expr(&l.right, cx)?;
            if !scalar(at) || !scalar(ct) {
                return Err("operators cannot be used on arrays".into());
            }
            if (at == NumTy::Str) != (ct == NumTy::Str) {
                return Err("expressions that mix strings and numbers are not supported".into());
            }
            let ty = if at == ct { at } else { NumTy::F64 };
            match l.operator {
                LogicalOperator::And => Ok((E::And(b(a), b(c)), ty)),
                LogicalOperator::Or => Ok((E::Or(b(a), b(c)), ty)),
                LogicalOperator::Coalesce => Err("`??` is not supported".into()),
            }
        }
        Expression::ConditionalExpression(c) => {
            let (t, _) = compile_expr(&c.test, cx)?;
            let (a, at) = compile_expr(&c.consequent, cx)?;
            let (e2, et) = compile_expr(&c.alternate, cx)?;
            if !scalar(at) || !scalar(et) {
                return Err(
                    "a conditional expression that chooses an array is not supported".into(),
                );
            }
            if (at == NumTy::Str) != (et == NumTy::Str) {
                return Err("expressions that mix strings and numbers are not supported".into());
            }
            Ok((
                E::Cond(b(t), b(a), b(e2)),
                if at == et { at } else { NumTy::F64 },
            ))
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(m) = &call.callee else {
                return Err("function calls are not supported".into());
            };
            if matches!(&m.object, Expression::Identifier(o) if o.name == "Math") {
                return compile_math(call, m, cx);
            }
            let method = m.property.name.as_str();
            let arg = |i: usize| call.arguments.get(i).and_then(|a| a.as_expression());
            if method == "localeCompare" {
                // Only the no-options form: its order is `Intl.Collator()`'s.
                if call.arguments.len() != 1 {
                    return Err(
                        "localeCompare takes one argument (locales and options are not supported)"
                            .into(),
                    );
                }
                let (a, at) = compile_expr(&m.object, cx)?;
                let (c, ct) =
                    compile_expr(arg(0).ok_or("spread arguments are not supported")?, cx)?;
                if at != NumTy::Str || ct != NumTy::Str {
                    return Err("localeCompare compares two strings".into());
                }
                cx.strings.ranks |= 2;
                let (ra, rc) = (E::Rank(1, b(a)), E::Rank(1, b(c)));
                // -1 / 0 / 1, as engines return it.
                let gt = E::Cmp(Cmp::Gt, b(ra.clone()), b(rc.clone()));
                let lt = E::Cmp(Cmp::Lt, b(ra), b(rc));
                return Ok((E::Arith(Arith::Sub, b(gt), b(lt)), NumTy::I32));
            }
            if let Some((src, cmp)) = sorted_copy(e) {
                let (k, preds, sid) = array_src(src, cx)?;
                let c = compile_cmp(cmp, sid, cx)?;
                return Ok((
                    cx.make_loop(LoopKind::SortNew(c), k, preds, sid),
                    NumTy::Arr(sid),
                ));
            }
            match method {
                "map" => {
                    let (k, preds, sid) = array_src(&m.object, cx)?;
                    let out = cx.expect.ok_or("declare the result of map as an array of an interface, like `$derived<Type[]>(...)`")?;
                    let Some(Expression::ArrowFunctionExpression(a)) =
                        arg(0).map(|e| e.without_parentheses())
                    else {
                        return Err("pass an arrow function to map".into());
                    };
                    let name = param_name(a, 0)?;
                    let Expression::ObjectExpression(obj) = arrow_expr(a)?.without_parentheses()
                    else {
                        return Err(
                            "write the result of map as an object literal `({ ... })`".into()
                        );
                    };
                    let st = cx.structs[out as usize].clone();
                    let fields = with_elems(cx, vec![(name, sid)], |cx| {
                        let mut vals: Vec<E> = st.fields.iter().map(|_| E::Num(0.0)).collect();
                        for p in &obj.properties {
                            let ObjectPropertyKind::ObjectProperty(p) = p else {
                                return Err("spreads are not supported".into());
                            };
                            let key = p
                                .key
                                .static_name()
                                .and_then(|n| n.as_str().map(str::to_string))
                                .ok_or("write keys as names")?;
                            let fi = st
                                .fields
                                .iter()
                                .position(|(n, _)| *n == key)
                                .ok_or_else(|| format!("`{}` has no field `{key}`", st.name))?;
                            let (v, vt) = compile_expr(&p.value, cx)?;
                            vals[fi] = coerce(v, vt, st.fields[fi].1)?;
                        }
                        Ok(vals)
                    })?;
                    let out_nf = st.fields.len() as u32 + 1;
                    Ok((
                        cx.make_loop(LoopKind::MapNew { fields, out_nf }, k, preds, sid),
                        NumTy::Arr(out),
                    ))
                }
                "filter" => {
                    let (k, preds, sid) = array_src(e, cx)?;
                    Ok((
                        cx.make_loop(LoopKind::FilterNew, k, preds, sid),
                        NumTy::Arr(sid),
                    ))
                }
                "some" | "every" | "findIndex" => {
                    let (k, preds, sid) = array_src(&m.object, cx)?;
                    let p = compile_pred(arg(0).ok_or("pass one function")?, sid, cx)?;
                    let (kind, ty) = match method {
                        "some" => (LoopKind::Some(p), NumTy::Bool),
                        "every" => (LoopKind::Every(p), NumTy::Bool),
                        _ => (LoopKind::FindIndex(p), NumTy::I32),
                    };
                    Ok((cx.make_loop(kind, k, preds, sid), ty))
                }
                "reduce" => {
                    let (k, preds, sid) = array_src(&m.object, cx)?;
                    let (init, it) =
                        compile_expr(arg(1).ok_or("pass an initial value to reduce")?, cx)?;
                    if !matches!(it, NumTy::I32 | NumTy::F64) {
                        return Err("the initial value of reduce must be a number".into());
                    }
                    let Some(Expression::ArrowFunctionExpression(a)) =
                        arg(0).map(|e| e.without_parentheses())
                    else {
                        return Err("pass an arrow function to reduce".into());
                    };
                    let (acc, el) = (param_name(a, 0)?, param_name(a, 1)?);
                    let (body, bt) = with_elems(cx, vec![(el, sid)], |cx| {
                        cx.acc = Some((acc, it));
                        let r = compile_expr(arrow_expr(a)?, cx);
                        cx.acc = None;
                        r
                    })?;
                    if !matches!(bt, NumTy::I32 | NumTy::F64) {
                        return Err("the result of reduce must be a number".into());
                    }
                    let ty = if it == NumTy::I32 && bt == NumTy::I32 {
                        NumTy::I32
                    } else {
                        NumTy::F64
                    };
                    Ok((
                        cx.make_loop(LoopKind::Reduce { init, body }, k, preds, sid),
                        ty,
                    ))
                }
                _ => Err(format!("`.{method}()` is not supported")),
            }
        }
        _ => Err("the WASM output cannot handle this expression yet".into()),
    }
}

fn compile_math(call: &CallExpression, m: &StaticMemberExpression, cx: &mut Cx) -> CResult {
    let mut args = Vec::new();
    for a in &call.arguments {
        let e = a
            .as_expression()
            .ok_or("spread arguments are not supported")?;
        let (x, t) = compile_expr(e, cx)?;
        if !matches!(t, NumTy::I32 | NumTy::F64 | NumTy::Bool) {
            return Err("Math takes numbers only".into());
        }
        args.push(x);
    }
    let name = m.property.name.as_str();
    let one = |op: Math1, ty: NumTy, args: Vec<E>| -> CResult {
        let mut it = args.into_iter();
        match (it.next(), it.next()) {
            (Some(x), None) => Ok((E::Math(op, b(x)), ty)),
            _ => Err(format!("Math.{name} takes one argument")),
        }
    };
    match name {
        "abs" => one(Math1::Abs, NumTy::F64, args),
        "floor" => one(Math1::Floor, NumTy::I32, args),
        "ceil" => one(Math1::Ceil, NumTy::I32, args),
        "trunc" => one(Math1::Trunc, NumTy::I32, args),
        "round" => one(Math1::Round, NumTy::I32, args),
        "sqrt" => one(Math1::Sqrt, NumTy::F64, args),
        "min" if !args.is_empty() => Ok((E::Min(args), NumTy::F64)),
        "max" if !args.is_empty() => Ok((E::Max(args), NumTy::F64)),
        other => Err(format!("Math.{other} is not supported")),
    }
}

/// Coerces a value to a slot's type before storing.
pub fn coerce(x: E, from: NumTy, to: NumTy) -> Result<E, String> {
    match (from, to) {
        (NumTy::Arr(a), NumTy::Arr(c)) if a == c => return Ok(x),
        (NumTy::Arr(_), _) | (_, NumTy::Arr(_)) => {
            return Err("arrays and values cannot be converted into each other".into())
        }
        _ => {}
    }
    if (from == NumTy::Str) != (to == NumTy::Str) {
        return Err("converting between strings and numbers is not supported".into());
    }
    Ok(match (from, to) {
        (f, NumTy::I32) if f != NumTy::I32 => E::ToInt(b(x)),
        (f, NumTy::Bool) if f != NumTy::Bool => E::ToBool(b(x)),
        _ => x,
    })
}

fn write_slot(
    cx: &mut Cx,
    name: &str,
    value: impl FnOnce(&mut Cx, u32) -> CResult,
) -> Result<S, String> {
    if cx.locals.iter().any(|(n, _)| n == name) {
        return Err(format!("`{name}` is a const and cannot be assigned"));
    }
    let &k = cx
        .slot_of
        .get(name)
        .ok_or_else(|| format!("`{name}` is not a WASM value"))?;
    if cx.slots[k as usize].derived {
        return Err(format!("the derived value `{name}` cannot be assigned"));
    }
    let ty = cx.slots[k as usize].ty;
    if !scalar(ty) {
        return Err("an array can only be assigned `arr = []` or `arr = arr.filter(...)`".into());
    }
    let (v, vt) = value(cx, k)?;
    Ok(S::Write(k, coerce(v, vt, ty)?))
}

/// `arr[i].field` as an assignment target → (slot, index, field, field type)
fn element_target(m: &StaticMemberExpression, cx: &mut Cx) -> Result<(u32, E, u32, NumTy), String> {
    let Expression::ComputedMemberExpression(c) = m.object.without_parentheses() else {
        return Err("only `array[i].field` can be assigned".into());
    };
    let Expression::Identifier(arr) = c.object.without_parentheses() else {
        return Err("this assignment target is not supported".into());
    };
    let (k, sid) = cx
        .array_slot(&arr.name)
        .ok_or_else(|| format!("`{}` is not a WASM array", arr.name))?;
    if cx.slots[k as usize].derived {
        return Err("a derived array cannot be changed".into());
    }
    let (fi, ty) = cx.field(sid, &m.property.name)?;
    let (idx, _) = compile_expr(&c.expression, cx)?;
    Ok((k, idx, fi, ty))
}

fn compile_effect(e: &Expression, cx: &mut Cx, out: &mut Vec<S>) -> Result<(), String> {
    match e {
        Expression::ParenthesizedExpression(p) => compile_effect(&p.expression, cx, out),
        Expression::SequenceExpression(s) => s
            .expressions
            .iter()
            .try_for_each(|x| compile_effect(x, cx, out)),
        Expression::UpdateExpression(u) => {
            let d = if u.operator == UpdateOperator::Increment {
                1.0
            } else {
                -1.0
            };
            match &u.argument {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                    out.push(write_slot(cx, &id.name, |cx, k| {
                        cx.reads.insert(k);
                        Ok((
                            E::Arith(Arith::Add, b(E::Load(k)), b(E::Num(d))),
                            cx.slots[k as usize].ty,
                        ))
                    })?);
                }
                SimpleAssignmentTarget::StaticMemberExpression(m) => {
                    let (k, idx, fi, ty) = element_target(m, cx)?;
                    if !matches!(ty, NumTy::I32 | NumTy::F64) {
                        return Err("++ / -- cannot be used on a field that is not a number".into());
                    }
                    let v = E::Arith(
                        Arith::Add,
                        b(E::IndexField(k, b(idx.clone()), fi)),
                        b(E::Num(d)),
                    );
                    out.push(S::SetField(k, idx, fi, v));
                    out.push(S::Touch(k, false));
                }
                _ => return Err("this update is not supported".into()),
            }
            Ok(())
        }
        Expression::AssignmentExpression(a) => {
            let op = a.operator;
            match a.left.as_simple_assignment_target() {
                Some(SimpleAssignmentTarget::AssignmentTargetIdentifier(id)) => {
                    // Whole-array assignments.
                    if let Some((k, sid)) = cx.slot_of.get(id.name.as_str()).and_then(|&k| match cx
                        .slots[k as usize]
                        .ty
                    {
                        NumTy::Arr(sid) if !cx.slots[k as usize].derived => Some((k, sid)),
                        _ => None,
                    }) {
                        if op != AssignmentOperator::Assign {
                            return Err("compound assignment to an array is not supported".into());
                        }
                        match a.right.without_parentheses() {
                            Expression::ArrayExpression(arr) if arr.elements.is_empty() => {
                                out.push(S::Clear(k))
                            }
                            right => {
                                let (src, preds, _) = array_src(right, cx)?;
                                if src != k || preds.is_empty() {
                                    return Err(
                                        "an array can only be assigned `[]` or a filter of the same array".into(),
                                    );
                                }
                                let E::Loop(id, args) =
                                    cx.make_loop(LoopKind::Compact, k, preds, sid)
                                else {
                                    unreachable!()
                                };
                                out.push(S::Run(id, args));
                            }
                        }
                        out.push(S::Touch(k, true));
                        return Ok(());
                    }
                    out.push(write_slot(cx, &id.name, |cx, k| {
                        let (r, rt) = compile_expr(&a.right, cx)?;
                        cx.reads.insert(k);
                        if op != AssignmentOperator::Assign
                            && (rt == NumTy::Str || cx.slots[k as usize].ty == NumTy::Str)
                        {
                            return Err("compound assignment to a string is not supported".into());
                        }
                        let bin =
                            |o: Arith| Ok((E::Arith(o, b(E::Load(k)), b(r.clone())), NumTy::F64));
                        match op {
                            AssignmentOperator::Assign => Ok((r.clone(), rt)),
                            AssignmentOperator::Addition => bin(Arith::Add),
                            AssignmentOperator::Subtraction => bin(Arith::Sub),
                            AssignmentOperator::Multiplication => bin(Arith::Mul),
                            AssignmentOperator::Division => bin(Arith::Div),
                            AssignmentOperator::Remainder => bin(Arith::Rem),
                            _ => Err(format!(
                                "the assignment operator `{}` is not supported",
                                op.as_str()
                            )),
                        }
                    })?);
                    Ok(())
                }
                Some(SimpleAssignmentTarget::StaticMemberExpression(m)) => {
                    let (k, idx, fi, ty) = element_target(m, cx)?;
                    let (r, rt) = compile_expr(&a.right, cx)?;
                    let v = match op {
                        AssignmentOperator::Assign => coerce(r, rt, ty)?,
                        _ if !matches!(ty, NumTy::I32 | NumTy::F64) || rt == NumTy::Str => {
                            return Err("compound assignment cannot be used on a field that is not a number".into())
                        }
                        _ => {
                            let o = match op {
                                AssignmentOperator::Addition => Arith::Add,
                                AssignmentOperator::Subtraction => Arith::Sub,
                                AssignmentOperator::Multiplication => Arith::Mul,
                                AssignmentOperator::Division => Arith::Div,
                                AssignmentOperator::Remainder => Arith::Rem,
                                _ => return Err(format!("the assignment operator `{}` is not supported", op.as_str())),
                            };
                            coerce(
                                E::Arith(o, b(E::IndexField(k, b(idx.clone()), fi)), b(r)),
                                NumTy::F64,
                                ty,
                            )?
                        }
                    };
                    out.push(S::SetField(k, idx, fi, v));
                    out.push(S::Touch(k, false));
                    Ok(())
                }
                _ => Err("this assignment target is not supported".into()),
            }
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(m) = &call.callee else {
                return Err("function calls are not supported".into());
            };
            let Expression::Identifier(arr) = m.object.without_parentheses() else {
                return Err("this call is not supported".into());
            };
            let (k, sid) = cx
                .array_slot(&arr.name)
                .ok_or_else(|| format!("`{}` is not a WASM array", arr.name))?;
            if cx.slots[k as usize].derived {
                return Err("a derived array cannot be changed".into());
            }
            match m.property.name.as_str() {
                "push" => {
                    for a in &call.arguments {
                        let Some(Expression::ObjectExpression(obj)) =
                            a.as_expression().map(|e| e.without_parentheses())
                        else {
                            return Err("pass an object literal to push".into());
                        };
                        let st = cx.structs[sid as usize].clone();
                        let mut vals: Vec<E> = st.fields.iter().map(|_| E::Num(0.0)).collect();
                        for p in &obj.properties {
                            let ObjectPropertyKind::ObjectProperty(p) = p else {
                                return Err("spreads are not supported".into());
                            };
                            let key = p
                                .key
                                .static_name()
                                .and_then(|n| n.as_str().map(str::to_string))
                                .ok_or("write keys as names")?;
                            let (fi, fty) = cx.field(sid, &key)?;
                            let (v, vt) = compile_expr(&p.value, cx)?;
                            vals[fi as usize] = coerce(v, vt, fty)?;
                        }
                        out.push(S::Push(k, vals));
                    }
                }
                "sort" => {
                    let cmp = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .ok_or("pass a comparison function to sort")?;
                    let c = compile_cmp(cmp, sid, cx)?;
                    let E::Loop(id, args) =
                        cx.make_loop(LoopKind::SortInPlace(c), k, Vec::new(), sid)
                    else {
                        unreachable!()
                    };
                    out.push(S::Run(id, args));
                }
                "splice" => {
                    let (i, _) = compile_expr(
                        call.arguments
                            .first()
                            .and_then(|a| a.as_expression())
                            .ok_or("pass a position to splice")?,
                        cx,
                    )?;
                    let n = match call.arguments.get(1).and_then(|a| a.as_expression()) {
                        Some(e) => compile_expr(e, cx)?.0,
                        None => E::Num(f64::from(i32::MAX)),
                    };
                    if call.arguments.len() > 2 {
                        return Err("inserting elements with splice is not supported".into());
                    }
                    out.push(S::Splice(k, i, n));
                }
                other => return Err(format!("`{other}()` of an array is not supported")),
            }
            // push and sort keep counts and sums correct incrementally; splice does not.
            out.push(S::Touch(k, m.property.name == "splice"));
            Ok(())
        }
        _ => Err("the WASM output cannot handle this statement yet".into()),
    }
}

fn compile_stmt(s: &Statement, cx: &mut Cx, out: &mut Vec<S>) -> Result<(), String> {
    let before = std::mem::take(&mut cx.reads);
    let mut body = Vec::new();
    match s {
        Statement::EmptyStatement(_) => {}
        Statement::ExpressionStatement(e) => compile_effect(&e.expression, cx, &mut body)?,
        Statement::BlockStatement(bl) => {
            let scope = cx.locals.len();
            for x in &bl.body {
                compile_stmt(x, cx, &mut body)?;
            }
            // Block-scoped consts keep their local index; names go out of scope.
            for l in cx.locals.iter_mut().skip(scope) {
                l.0 = format!("\u{0}{}", l.0);
            }
        }
        Statement::IfStatement(i) => {
            let (t, _) = compile_expr(&i.test, cx)?;
            let mut then = Vec::new();
            compile_stmt(&i.consequent, cx, &mut then)?;
            let mut els = Vec::new();
            if let Some(a) = &i.alternate {
                compile_stmt(a, cx, &mut els)?;
            }
            body.push(S::If(t, then, els));
        }
        Statement::VariableDeclaration(v) => {
            for d in &v.declarations {
                let BindingPattern::BindingIdentifier(id) = &d.id else {
                    return Err("destructuring is not supported".into());
                };
                let init = d
                    .init
                    .as_ref()
                    .ok_or("variables without an initial value are not supported")?;
                let (e, t) = compile_expr(init, cx)?;
                if !scalar(t) {
                    return Err("putting an array in a local variable is not supported".into());
                }
                body.push(S::Local(cx.locals.len() as u32, e));
                cx.locals.push((id.name.to_string(), t));
            }
        }
        _ => return Err("the WASM output cannot handle this statement yet".into()),
    }
    if cx.reads_derived() {
        out.push(S::Propagate);
    }
    out.extend(body);
    cx.reads.extend(before);
    Ok(())
}

pub fn compile_body(stmts: &[Statement], cx: &mut Cx) -> Result<Vec<S>, String> {
    let mut out = Vec::new();
    for s in stmts {
        compile_stmt(s, cx, &mut out)?;
    }
    Ok(out)
}

pub fn compile_arrow(a: &ArrowFunctionExpression, cx: &mut Cx) -> Result<Vec<S>, String> {
    if !a.params.items.is_empty() || a.r#async {
        return Err(
            "inline handlers that take arguments, and async ones, are not supported".into(),
        );
    }
    match &a.body {
        ArrowFunctionBody::FunctionBody(body) => compile_body(&body.statements, cx),
        body => {
            let e = body
                .as_expression()
                .ok_or("a handler of this shape is not supported")?;
            let mut out = Vec::new();
            compile_effect(e, cx, &mut out)?;
            if cx.reads_derived() {
                out.insert(0, S::Propagate);
            }
            Ok(out)
        }
    }
}
