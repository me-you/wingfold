//! Rust backend: a `.wf` component as a Rust function that writes its
//! server-rendered HTML, the same HTML as `wingfold_js`'s SSR (markers included),
//! so the browser hydrates it in place.
//!
//! On the server a component runs once: props in, HTML out. So only what the
//! first render needs is translated: props, `$state` initial values,
//! `$derived`, the template's expressions and the functions they call.
//! Event handlers, `$effect` and `<script host>` stay in the browser.
//!
//! ```rust,ignore
//! pub struct Props<'a> { pub data: &'a crate::routes::r0::Data, pub start: Option<f64>, … }
//! pub fn render<'a>(p: &Props<'a>, r: &mut R) {
//!     let data = p.data;
//!     let total: f64 = …;
//!     r.push("<h1>");
//!     r.text(&…);
//!     …
//! }
//! ```
//!
//! Values in the generated code ("value forms"): `number` → `f64`, `i32` →
//! `i32`, `boolean` → `bool`, `string` → `Cow<'_, str>`, arrays → `Vec<V>`,
//! `T | null` → `Option<V>`, structs (Rust's, through `$types`, or the
//! component's own interfaces) → `&S`. A struct's fields are kept as they are
//! stored (`String`, `Vec<Post>`, `i64`) and turned into value forms where read.
//!
//! What cannot be translated (an npm package's function, `Date`, `Intl`,
//! regular expressions, classes …) where the server needs it is an error
//! (WF601) that says what and why.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};
use wingfold_ir::Diagnostic;
use wingfold_syntax::ast::{Attr, Element, ElementKind, Fragment, Node, ValuePart};
use wingfold_syntax::Span;

// ------------------------------------------------------------------ types

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    /// `number`, `f64`: f64
    Num,
    /// `i32`: i32
    Int,
    Bool,
    /// Cow<'_, str>
    Str,
    Arr(Box<Ty>),
    Opt(Box<Ty>),
    /// A struct: its key in the environment.
    Struct(String),
    /// `Record<string, T>`: a `HashMap<String, T>` (read through a reference).
    Map(Box<Ty>),
    /// `Promise<T>`: a value the server streams after the page (`wingfold_server::Defer<T>`);
    /// always pending while the page renders.
    Prom(Box<Ty>),
    /// `Snippet<[A, B]>`: `&dyn Fn(&mut R, A, B)`.
    Snip(Vec<Ty>),
    /// `null` / `undefined` before it meets a type.
    Null,
    /// `Date`: `rt::JsDate` (milliseconds since 1970, in the server's time zone when read).
    Date,
}

impl Ty {
    fn opt(t: Ty) -> Ty {
        match t {
            Ty::Opt(_) | Ty::Null => t,
            t => Ty::Opt(Box::new(t)),
        }
    }
    fn copy(&self) -> bool {
        matches!(
            self,
            Ty::Num
                | Ty::Int
                | Ty::Bool
                | Ty::Struct(_)
                | Ty::Snip(_)
                | Ty::Map(_)
                | Ty::Prom(_)
                | Ty::Date
        )
    }
}

/// How a struct field is stored (Rust's type), for reading it as a value.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The name in TypeScript (after serde's `rename` / `rename_all`).
    pub ts: String,
    /// The Rust field.
    pub rust: String,
    pub ty: Ty,
    /// A number stored as another Rust type (`i64`, `u32` …): read with `as f64`.
    pub num_cast: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDef {
    /// Path of the type in the generated crate (`crate::routes::r3::Data`).
    pub rust_path: String,
    pub fields: Vec<Field>,
}

/// A component's props, as its parents see them.
#[derive(Clone, Debug, Default)]
pub struct Signature {
    pub props: Vec<Prop>,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    /// The type as declared (`Opt` when it admits null).
    pub ty: Ty,
    /// The parent may leave it out (`a?: T`, or a default).
    pub optional: bool,
}

impl Prop {
    /// In `Props`, an optional prop of a non-null type is `Option<V>` (a nullable one already is).
    pub fn wrapped(&self) -> bool {
        self.optional && !matches!(self.ty, Ty::Opt(_) | Ty::Null)
    }
}

/// What the compiler asks the build about the world outside the component.
pub trait World {
    /// A struct by its key (`Ty::Struct`).
    fn struct_def(&self, key: &str) -> Option<&StructDef>;
    /// `import type { Data } from "./$types"` in this component: the struct's key.
    fn import_type(&self, spec: &str, name: &str) -> Option<String>;
    /// `import Card from "./Card.wf"`: the Rust module of that component and its props.
    fn import_component(&self, spec: &str) -> Option<(String, Signature)>;
}

fn err(code: &'static str, msg: impl Into<String>, span: Span) -> Diagnostic {
    let mut d = Diagnostic::error(code, msg.into(), span);
    if code == "WF601" {
        d.help = Some("For server rendering with Rust, the expressions the server needs (props, the initial values of $state, $derived, the template and the functions they call) are translated to Rust. Write them in a form that can be translated, or, to render only this component in the browser, write <script lang=\"ts\" ssr=\"client\">".into());
    }
    d
}

/// TypeScript type as written → Ty.
fn ty_from_ts(
    ts: &str,
    local: &HashMap<String, String>,
    world: &dyn World,
    imports: &HashMap<String, String>,
) -> Result<Ty, String> {
    let t = ts.trim();
    if let Some(inner) = t.strip_suffix("[]") {
        return Ok(Ty::Arr(Box::new(ty_from_ts(inner, local, world, imports)?)));
    }
    if let Some(inner) = t.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')) {
        return Ok(Ty::Arr(Box::new(ty_from_ts(inner, local, world, imports)?)));
    }
    if let Some(inner) = t.strip_prefix("Promise<").and_then(|r| r.strip_suffix('>')) {
        return Ok(Ty::Prom(Box::new(ty_from_ts(
            inner, local, world, imports,
        )?)));
    }
    if let Some(inner) = t.strip_prefix("Record<").and_then(|r| r.strip_suffix('>')) {
        let parts = split_top(inner, ',');
        if parts.len() == 2 && parts[0].trim() == "string" {
            return Ok(Ty::Map(Box::new(ty_from_ts(
                parts[1], local, world, imports,
            )?)));
        }
    }
    if let Some(inner) = t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        return ty_from_ts(inner, local, world, imports);
    }
    let parts: Vec<&str> = split_top(t, '|');
    if parts.len() > 1 {
        let nulls = parts
            .iter()
            .filter(|p| matches!(p.trim(), "null" | "undefined"))
            .count();
        let rest: Vec<&str> = parts
            .iter()
            .copied()
            .filter(|p| !matches!(p.trim(), "null" | "undefined"))
            .collect();
        if rest.iter().all(|p| {
            let p = p.trim();
            (p.starts_with('"') && p.ends_with('"')) || (p.starts_with('\'') && p.ends_with('\''))
        }) {
            return Ok(if nulls > 0 { Ty::opt(Ty::Str) } else { Ty::Str });
        }
        if rest.len() == 1 && nulls > 0 {
            return Ok(Ty::opt(ty_from_ts(rest[0], local, world, imports)?));
        }
        return Err(format!("the type `{t}` (a union)"));
    }
    match t {
        "number" | "f64" => return Ok(Ty::Num),
        "i32" => return Ok(Ty::Int),
        "boolean" => return Ok(Ty::Bool),
        "string" => return Ok(Ty::Str),
        "Date" if !local.contains_key("Date") => return Ok(Ty::Date),
        "Snippet" => return Ok(Ty::Snip(Vec::new())),
        _ => {}
    }
    if let Some(args) = t
        .strip_prefix("Snippet<[")
        .and_then(|r| r.strip_suffix("]>"))
    {
        let mut ts = Vec::new();
        for a in split_top(args, ',') {
            if !a.trim().is_empty() {
                ts.push(ty_from_ts(a, local, world, imports)?);
            }
        }
        return Ok(Ty::Snip(ts));
    }
    // An element (bind:this): there is none on the server, so always null.
    if t == "Element" || (t.ends_with("Element") && (t.starts_with("HTML") || t.starts_with("SVG")))
    {
        return Ok(Ty::Null);
    }
    if let Some(k) = local.get(t) {
        return Ok(Ty::Struct(k.clone()));
    }
    if let Some(k) = imports.get(t) {
        return Ok(Ty::Struct(k.clone()));
    }
    let _ = world;
    Err(format!("the type `{t}`"))
}

/// Splits at `sep` outside brackets and quotes.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut quote) = (0i32, 0, None);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '<' | '[' | '(' | '{') => depth += 1,
            (None, '>' | ']' | ')' | '}') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// The value type's Rust spelling (`'a` for borrows).
fn rs_ty(t: &Ty, world: &dyn World, locals: &BTreeMap<String, LocalStruct>) -> String {
    rs_ty_lt(t, world, locals, "'_")
}

/// With the props' lifetime (`'a`), for the fields of `Props`.
fn rs_ty_props(t: &Ty, world: &dyn World, locals: &BTreeMap<String, LocalStruct>) -> String {
    rs_ty_lt(t, world, locals, "'a")
}

fn rs_ty_lt(t: &Ty, world: &dyn World, locals: &BTreeMap<String, LocalStruct>, lt: &str) -> String {
    match t {
        Ty::Num => "f64".into(),
        Ty::Int => "i32".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => format!("Cow<{lt}, str>"),
        Ty::Arr(e) => format!("Vec<{}>", rs_ty_lt(e, world, locals, lt)),
        Ty::Map(e) => format!(
            "&{lt} std::collections::HashMap<String, {}>",
            stored_ty(e, world, locals)
        ),
        Ty::Prom(_) => format!("&{lt} dyn rt::Thenable"),
        Ty::Opt(e) => format!("Option<{}>", rs_ty_lt(e, world, locals, lt)),
        Ty::Struct(k) => format!("&{lt} {}", struct_path(k, world, locals)),
        Ty::Snip(args) => format!(
            "&{lt} dyn Fn(&mut R{})",
            args.iter()
                .map(|a| format!(", {}", rs_ty_lt(a, world, locals, lt)))
                .collect::<String>()
        ),
        Ty::Null => "Option<()>".into(),
        Ty::Date => "rt::JsDate".into(),
    }
}

/// How a value is kept in a struct the component itself declares (owned).
fn stored_ty(t: &Ty, world: &dyn World, locals: &BTreeMap<String, LocalStruct>) -> String {
    match t {
        Ty::Num => "f64".into(),
        Ty::Int => "i32".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "String".into(),
        Ty::Arr(e) => format!("Vec<{}>", stored_ty(e, world, locals)),
        Ty::Map(e) => format!(
            "std::collections::HashMap<String, {}>",
            stored_ty(e, world, locals)
        ),
        Ty::Prom(_) => "rt::Pending".into(),
        Ty::Opt(e) => format!("Option<{}>", stored_ty(e, world, locals)),
        Ty::Struct(k) => struct_path(k, world, locals),
        Ty::Snip(_) | Ty::Null => "()".into(),
        Ty::Date => "rt::JsDate".into(),
    }
}

fn struct_path(k: &str, world: &dyn World, locals: &BTreeMap<String, LocalStruct>) -> String {
    if let Some(d) = table_def(k) {
        return d.rust_path;
    }
    if let Some(l) = locals.get(k) {
        return l.rust.clone();
    }
    world
        .struct_def(k)
        .map(|d| d.rust_path.clone())
        .unwrap_or_else(|| k.to_string())
}

/// An interface of the component's own: a struct in its module.
#[derive(Clone, Debug)]
struct LocalStruct {
    rust: String,
    def: StructDef,
}

// ------------------------------------------------------------ expressions

/// A translated expression: Rust code and its type. `place`: the code names
/// a stored field (`s.posts`, a String / Vec<Post> / i64), read through `value`.
#[derive(Clone, Debug)]
struct Ex {
    code: String,
    ty: Ty,
    place: bool,
    num_cast: bool,
}

impl Ex {
    fn val(code: impl Into<String>, ty: Ty) -> Ex {
        Ex {
            code: code.into(),
            ty,
            place: false,
            num_cast: false,
        }
    }
}

#[derive(Clone, Debug)]
struct Binding {
    code: String,
    ty: Ty,
    place: bool,
}

struct Cx<'w> {
    world: &'w dyn World,
    locals: BTreeMap<String, LocalStruct>,
    scopes: Vec<HashMap<String, Binding>>,
    /// Local functions: name → (param types, return type).
    fns: HashMap<String, (Vec<Ty>, Ty)>,
    /// Components imported: name → (module, signature).
    comps: HashMap<String, (String, Signature)>,
    /// Imported names the server cannot run (npm packages …).
    foreign: HashSet<String>,
    /// From app/$i18n.ts: local name → `t` / `href` / `n` / `locale`.
    i18n: HashMap<String, String>,
    /// `const table = createTable(…)` of @wingfold/runtime/table: by name.
    tables: HashMap<String, TableInfo>,
    /// Names imported from @wingfold/runtime/table.
    table_fns: HashSet<String>,
    span: Span,
    tmp: usize,
}

type R<T> = Result<T, String>;

fn str_lit(s: &str) -> String {
    format!("{s:?}")
}

impl<'w> Cx<'w> {
    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }
    fn bind(&mut self, name: &str, b: Binding) {
        self.scopes.last_mut().unwrap().insert(name.to_string(), b);
    }
    fn fresh(&mut self) -> String {
        self.tmp += 1;
        format!("__t{}", self.tmp)
    }
    fn def(&self, k: &str) -> Option<StructDef> {
        if k.starts_with("rt.table.") {
            return table_def(k);
        }
        self.locals
            .get(k)
            .map(|l| l.def.clone())
            .or_else(|| self.world.struct_def(k).cloned())
    }

    /// A stored field (place) as a value.
    fn value(&self, e: Ex) -> Ex {
        if !e.place {
            return e;
        }
        let code = self.view_place(&e.code, &e.ty, e.num_cast);
        Ex::val(code, e.ty)
    }

    /// `place` holds the stored form of `ty`: the value form.
    fn view_place(&self, place: &str, ty: &Ty, num_cast: bool) -> String {
        match ty {
            Ty::Num if num_cast => format!("(({place}) as f64)"),
            Ty::Num | Ty::Int | Ty::Bool | Ty::Date => place.to_string(),
            Ty::Str => format!("Cow::Borrowed(&*{place})"),
            Ty::Struct(_) | Ty::Map(_) => format!("(&{place})"),
            Ty::Prom(_) => format!("(&{place} as &dyn rt::Thenable)"),
            Ty::Arr(e) => format!(
                "{place}.iter().map(|__e| {}).collect::<Vec<_>>()",
                self.view_ref("__e", e, num_cast)
            ),
            Ty::Opt(e) => format!(
                "{place}.as_ref().map(|__e| {})",
                self.view_ref("__e", e, num_cast)
            ),
            Ty::Snip(_) | Ty::Null => place.to_string(),
        }
    }

    /// `r` is a reference to the stored form.
    fn view_ref(&self, r: &str, ty: &Ty, num_cast: bool) -> String {
        match ty {
            Ty::Num if num_cast => format!("(*{r} as f64)"),
            Ty::Num | Ty::Int | Ty::Bool | Ty::Date => format!("*{r}"),
            Ty::Str => format!("Cow::Borrowed(&**{r})"),
            Ty::Struct(_) | Ty::Map(_) => r.to_string(),
            Ty::Prom(_) => format!("({r} as &dyn rt::Thenable)"),
            Ty::Arr(_) | Ty::Opt(_) => self.view_place(&format!("(*{r})"), ty, num_cast),
            Ty::Snip(_) | Ty::Null => r.to_string(),
        }
    }

    /// The value, usable more than once (Cow / Vec are cloned).
    fn use_val(&self, e: Ex) -> String {
        let e = self.value(e);
        if e.ty.copy() || !is_name(&e.code) {
            e.code
        } else {
            format!("{}.clone()", e.code)
        }
    }

    /// An iterator over the value forms of a list's items.
    fn iter_of(&mut self, e: Ex) -> R<(String, Ty)> {
        let (elem, nullable) = match &e.ty {
            Ty::Arr(el) => ((**el).clone(), false),
            Ty::Opt(inner) => match &**inner {
                Ty::Arr(el) => ((**el).clone(), true),
                t => return Err(format!("{t:?} is not an array")),
            },
            t => return Err(format!("{t:?} is not an array")),
        };
        if e.place && !nullable {
            let item = self.view_ref("__e", &elem, e.num_cast);
            let it = if item == "__e" {
                format!("{}.iter()", e.code)
            } else {
                format!("{}.iter().map(|__e| {item})", e.code)
            };
            return Ok((it, elem));
        }
        let v = self.use_val(e);
        Ok((
            if nullable {
                format!("{v}.into_iter().flatten()")
            } else {
                format!("{v}.into_iter()")
            },
            elem,
        ))
    }

    fn num(&self, e: Ex) -> R<String> {
        let e = self.value(e);
        match e.ty {
            Ty::Num => Ok(e.code),
            Ty::Int => Ok(format!("({} as f64)", e.code)),
            t => Err(format!("a value that is not a number ({t:?})")),
        }
    }

    fn truthy(&self, e: Ex) -> String {
        let e = self.value(e);
        match e.ty {
            Ty::Bool => e.code,
            Ty::Snip(_) => "true".into(),
            Ty::Opt(ref inner) if matches!(**inner, Ty::Snip(_)) => format!("{}.is_some()", e.code),
            _ => format!("rt::truthy(&{})", e.code),
        }
    }

    /// Converts `e` to type `want` (numbers widen, a value becomes Some, null None).
    fn coerce(&self, e: Ex, want: &Ty) -> R<String> {
        let e = self.value(e);
        if &e.ty == want {
            return Ok(if e.ty.copy() || !is_name(&e.code) {
                e.code
            } else {
                format!("{}.clone()", e.code)
            });
        }
        match (&e.ty, want) {
            (Ty::Int, Ty::Num) => Ok(format!("({} as f64)", e.code)),
            (Ty::Num, Ty::Int) => Ok(format!("({} as i32)", e.code)),
            (Ty::Null, Ty::Opt(_)) => Ok("None".into()),
            (t, Ty::Opt(inner)) if t == &**inner || matches!((t, &**inner), (Ty::Int, Ty::Num)) => {
                let inner_code = self.coerce(Ex::val(e.code, e.ty.clone()), inner)?;
                Ok(format!("Some({inner_code})"))
            }
            (Ty::Arr(a), Ty::Arr(b)) if matches!((&**a, &**b), (Ty::Int, Ty::Num)) => Ok(format!(
                "{}.into_iter().map(|__x| __x as f64).collect::<Vec<_>>()",
                e.code
            )),
            (Ty::Arr(a), Ty::Arr(_)) if **a == Ty::Null => Ok("Vec::new()".into()),
            (got, want) => Err(format!("mismatched types ({got:?} used as {want:?})")),
        }
    }

    // -------------------------------------------------------------- exprs

    fn expr(&mut self, e: &Expression) -> R<Ex> {
        match e {
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression),
            Expression::TSAsExpression(a) => self.expr(&a.expression),
            Expression::TSSatisfiesExpression(a) => self.expr(&a.expression),
            Expression::TSNonNullExpression(a) => {
                let x = self.expr(&a.expression)?;
                let x = self.value(x);
                match x.ty.clone() {
                    Ty::Opt(inner) => Ok(Ex::val(format!("{}.unwrap()", self.use_val(x)), *inner)),
                    _ => Ok(x),
                }
            }
            Expression::NumericLiteral(n) => Ok(Ex::val(num_lit(n.value), Ty::Num)),
            Expression::StringLiteral(s) => Ok(Ex::val(
                format!(
                    "Cow::Borrowed({})",
                    str_lit(s.value.as_str().unwrap_or_default())
                ),
                Ty::Str,
            )),
            Expression::BooleanLiteral(b) => Ok(Ex::val(b.value.to_string(), Ty::Bool)),
            Expression::NullLiteral(_) => Ok(Ex::val("None", Ty::Null)),
            Expression::Identifier(id) => self.ident(id.name.as_str()),
            Expression::TemplateLiteral(t) => {
                let mut code = String::from("{ let mut __s = String::new(); ");
                for (i, q) in t.quasis.iter().enumerate() {
                    let text = q
                        .value
                        .cooked
                        .as_ref()
                        .and_then(|c| c.as_str())
                        .or(Some(q.value.raw.as_str()))
                        .unwrap_or_default();
                    if !text.is_empty() {
                        let _ = write!(code, "__s.push_str({}); ", str_lit(text));
                    }
                    if let Some(x) = t.expressions.get(i) {
                        let v = self.expr(x)?;
                        let v = self.value(v);
                        let _ = write!(code, "rt::push_js(&mut __s, &{}); ", v.code);
                    }
                }
                code.push_str("Cow::<str>::Owned(__s) }");
                Ok(Ex::val(code, Ty::Str))
            }
            Expression::ArrayExpression(a) => {
                let mut items = Vec::new();
                let mut ty: Option<Ty> = None;
                for el in &a.elements {
                    let Some(x) = el.as_expression() else {
                        return Err("... or holes in an array".into());
                    };
                    let v = self.expr(x)?;
                    let v = self.value(v);
                    match &ty {
                        None => ty = Some(v.ty.clone()),
                        Some(t) if *t == v.ty => {}
                        Some(Ty::Num) if v.ty == Ty::Int => {}
                        Some(t) => {
                            return Err(format!(
                                "array elements of different types ({t:?} and {:?})",
                                v.ty
                            ))
                        }
                    }
                    items.push(v);
                }
                let ty = ty.unwrap_or(Ty::Null);
                let codes: R<Vec<String>> =
                    items.into_iter().map(|v| self.coerce(v, &ty)).collect();
                Ok(Ex::val(
                    format!("vec![{}]", codes?.join(", ")),
                    Ty::Arr(Box::new(ty)),
                ))
            }
            Expression::StaticMemberExpression(m) => {
                let obj = self.expr(&m.object)?;
                self.member(obj, m.property.name.as_str(), m.optional)
            }
            Expression::ComputedMemberExpression(m) => {
                let obj = self.expr(&m.object)?;
                let idx = self.expr(&m.expression)?;
                let obj = self.value(obj);
                // o?.[k] / o[k] on a nullable o: undefined when o is.
                if let Ty::Opt(inner) = obj.ty.clone() {
                    if let Ty::Map(el) = *inner {
                        let k = self.value(idx);
                        if k.ty != Ty::Str {
                            return Err("Record keys must be strings".into());
                        }
                        let item = self.view_ref("__e", &el, false);
                        let oc = self.use_val(obj);
                        let kc = self.use_val(k);
                        return Ok(Ex::val(
                            format!("{oc}.and_then(|__o| __o.get(&*{kc}).map(|__e| {item}))"),
                            Ty::opt(*el),
                        ));
                    }
                }
                match obj.ty.clone() {
                    Ty::Arr(el) => {
                        let i = self.num(idx)?;
                        Ok(Ex::val(format!("rt::at(&{}, {i})", obj.code), Ty::opt(*el)))
                    }
                    // m[key]: the value, or undefined.
                    Ty::Map(el) => {
                        let k = self.value(idx);
                        if k.ty != Ty::Str {
                            return Err("Record keys must be strings".into());
                        }
                        let item = self.view_ref("__e", &el, false);
                        Ok(Ex::val(
                            format!("{}.get(&*{}).map(|__e| {item})", obj.code, k.code),
                            Ty::opt(*el),
                        ))
                    }
                    t => Err(format!("[ ] on {t:?} is not supported")),
                }
            }
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) => {
                    let obj = self.expr(&m.object)?;
                    self.member(obj, m.property.name.as_str(), m.optional)
                }
                ChainElement::CallExpression(call) => self.call(call),
                _ => Err("this form of ?. is not supported".into()),
            },
            Expression::CallExpression(c) => self.call(c),
            Expression::UnaryExpression(u) => {
                let x = self.expr(&u.argument)?;
                match u.operator {
                    UnaryOperator::LogicalNot => {
                        let _ = x;
                        Ok(Ex::val(format!("!{}", self.test(&u.argument)?), Ty::Bool))
                    }
                    UnaryOperator::UnaryNegation => {
                        Ok(Ex::val(format!("(-{})", self.num(x)?), Ty::Num))
                    }
                    UnaryOperator::UnaryPlus => {
                        let x = self.value(x);
                        match x.ty {
                            Ty::Str => Ok(Ex::val(format!("rt::to_number(&{})", x.code), Ty::Num)),
                            _ => Ok(Ex::val(self.num(x)?, Ty::Num)),
                        }
                    }
                    op => Err(format!("the operator {}", op.as_str())),
                }
            }
            Expression::BinaryExpression(b) => self.binary(b),
            Expression::LogicalExpression(l) => self.logical(l),
            Expression::ConditionalExpression(c) => {
                let test = self.test(&c.test)?;
                let a = self.expr(&c.consequent)?;
                let b = self.expr(&c.alternate)?;
                let (a, b) = (self.value(a), self.value(b));
                let ty = unify(&a.ty, &b.ty).ok_or_else(|| format!("the two sides of a conditional expression have different types ({:?} and {:?})", a.ty, b.ty))?;
                let (ac, bc) = (self.coerce(a, &ty)?, self.coerce(b, &ty)?);
                Ok(Ex::val(
                    format!("(if {test} {{ {ac} }} else {{ {bc} }})"),
                    ty,
                ))
            }
            Expression::ObjectExpression(_) => Err(
                "an object literal (allowed only as the value of a component's interface)".into(),
            ),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                Err("a function value (allowed only as a callback)".into())
            }
            Expression::NewExpression(n) => {
                let is_date = matches!(&n.callee, Expression::Identifier(i) if i.name == "Date")
                    && self.lookup("Date").is_none();
                if !is_date {
                    return Err("new … (classes other than Date)".into());
                }
                let Some(a) = n.arguments.first() else {
                    return Ok(Ex::val("rt::JsDate::now()", Ty::Date));
                };
                if n.arguments.len() > 1 {
                    return Err(
                        "new Date(year, month, …) (give a date string or milliseconds)".into(),
                    );
                }
                let a = a.as_expression().ok_or("new Date(...x)")?;
                let x = self.expr(a)?;
                let x = self.value(x);
                Ok(match x.ty {
                    Ty::Str => Ex::val(format!("rt::JsDate::parse(&{})", x.code), Ty::Date),
                    Ty::Date => x,
                    Ty::Num | Ty::Int => {
                        Ex::val(format!("rt::JsDate::from_ms({})", self.num(x)?), Ty::Date)
                    }
                    t => return Err(format!("new Date() of {t:?}")),
                })
            }
            Expression::RegExpLiteral(_) => Err("a regular expression".into()),
            Expression::AwaitExpression(_) => Err("await".into()),
            _ => Err("an expression of this form".into()),
        }
    }

    /// An expression as a condition: `a && b` / `a || b` / `!a` by the truthiness of each side
    /// (so `form && form.errors ? … : …` works whatever the sides' types).
    fn test(&mut self, e: &Expression) -> R<String> {
        match e.without_parentheses() {
            Expression::LogicalExpression(l) if l.operator != LogicalOperator::Coalesce => {
                let a = self.test(&l.left)?;
                let b = self.test(&l.right)?;
                Ok(format!(
                    "({a} {} {b})",
                    if l.operator == LogicalOperator::And {
                        "&&"
                    } else {
                        "||"
                    }
                ))
            }
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
                Ok(format!("!{}", self.test(&u.argument)?))
            }
            e => {
                let x = self.expr(e)?;
                Ok(self.truthy(x))
            }
        }
    }

    fn ident(&mut self, name: &str) -> R<Ex> {
        if let Some(b) = self.lookup(name) {
            return Ok(Ex {
                code: b.code.clone(),
                ty: b.ty.clone(),
                place: b.place,
                num_cast: false,
            });
        }
        match name {
            "undefined" => return Ok(Ex::val("None", Ty::Null)),
            "NaN" => return Ok(Ex::val("f64::NAN", Ty::Num)),
            "Infinity" => return Ok(Ex::val("f64::INFINITY", Ty::Num)),
            _ => {}
        }
        if self.foreign.contains(name) {
            return Err(format!(
                "`{name}` (an import; it cannot run in the server's Rust)"
            ));
        }
        Err(format!("`{name}`"))
    }

    fn member(&mut self, obj: Ex, prop: &str, optional: bool) -> R<Ex> {
        // obj?.x: Option<struct> → Option<field>
        if let Ty::Opt(inner) = obj.ty.clone() {
            if *inner == Ty::Null {
                return Ok(Ex::val("None", Ty::Null));
            }
            let objc = self.use_val(obj);
            let v = self.fresh();
            let inner_ex = Ex::val(v.clone(), (*inner).clone());
            let f = self.member(inner_ex, prop, false)?;
            let f = self.value(f);
            let (code, ty) = match f.ty {
                Ty::Opt(t) => (format!("{objc}.and_then(|{v}| {})", f.code), Ty::Opt(t)),
                t => (format!("{objc}.map(|{v}| {})", f.code), Ty::opt(t)),
            };
            let _ = optional;
            return Ok(Ex::val(code, ty));
        }
        if let Ty::Struct(k) = obj.ty.clone() {
            if k.starts_with("rt.table.") {
                if let Some(x) = self.table_member(&obj, &k, prop)? {
                    return Ok(x);
                }
            }
        }
        match (&obj.ty, prop) {
            // null.x on the server (an element that does not exist yet): null.
            (Ty::Null, _) => return Ok(Ex::val("None", Ty::Null)),
            (Ty::Str, "length") => {
                let o = self.value(obj);
                return Ok(Ex::val(format!("rt::str_len(&{})", o.code), Ty::Num));
            }
            (Ty::Arr(_), "length") => {
                let code = if obj.place {
                    format!("({}.len() as f64)", obj.code)
                } else {
                    format!("({}.len() as f64)", self.value(obj).code)
                };
                return Ok(Ex::val(code, Ty::Num));
            }
            (Ty::Struct(k), _) => {
                let def = self.def(k).ok_or_else(|| format!("the struct {k}"))?;
                let f = def
                    .fields
                    .iter()
                    .find(|f| f.ts == prop)
                    .ok_or_else(|| format!("the field `{prop}`"))?;
                // obj is a value (&S) or a place (S): either way `.field` reaches the stored field.
                let base = if obj.place {
                    obj.code.clone()
                } else {
                    format!("({})", obj.code)
                };
                return Ok(Ex {
                    code: format!("{base}.{}", f.rust),
                    ty: f.ty.clone(),
                    place: true,
                    num_cast: f.num_cast,
                });
            }
            _ => {}
        }
        Err(format!(".{prop} of {:?}", obj.ty))
    }

    fn binary(&mut self, b: &BinaryExpression) -> R<Ex> {
        use BinaryOperator as B;
        let l = self.expr(&b.left)?;
        let r = self.expr(&b.right)?;
        let (l, r) = (self.value(l), self.value(r));
        match b.operator {
            B::Addition => {
                if l.ty == Ty::Str || r.ty == Ty::Str {
                    let lc = l.code;
                    let rc = r.code;
                    return Ok(Ex::val(format!("{{ let mut __s = String::new(); rt::push_js(&mut __s, &{lc}); rt::push_js(&mut __s, &{rc}); Cow::<str>::Owned(__s) }}"), Ty::Str));
                }
                Ok(Ex::val(
                    format!("({} + {})", self.num(l)?, self.num(r)?),
                    Ty::Num,
                ))
            }
            B::Subtraction | B::Multiplication | B::Division | B::Remainder => {
                let op = match b.operator {
                    B::Subtraction => "-",
                    B::Multiplication => "*",
                    B::Division => "/",
                    _ => "%",
                };
                Ok(Ex::val(
                    format!("({} {op} {})", self.num(l)?, self.num(r)?),
                    Ty::Num,
                ))
            }
            B::Exponential => Ok(Ex::val(
                format!("{}.powf({})", self.num(l)?, self.num(r)?),
                Ty::Num,
            )),
            B::StrictEquality | B::Equality | B::StrictInequality | B::Inequality => {
                let not = matches!(b.operator, B::StrictInequality | B::Inequality);
                let eq = self.equal(l, r)?;
                Ok(Ex::val(if not { format!("!({eq})") } else { eq }, Ty::Bool))
            }
            B::LessThan | B::LessEqualThan | B::GreaterThan | B::GreaterEqualThan => {
                let op = match b.operator {
                    B::LessThan => "<",
                    B::LessEqualThan => "<=",
                    B::GreaterThan => ">",
                    _ => ">=",
                };
                if l.ty == Ty::Str && r.ty == Ty::Str {
                    return Ok(Ex::val(format!("(*{} {op} *{})", l.code, r.code), Ty::Bool));
                }
                if l.ty == Ty::Int && r.ty == Ty::Int {
                    return Ok(Ex::val(format!("({} {op} {})", l.code, r.code), Ty::Bool));
                }
                Ok(Ex::val(
                    format!("({} {op} {})", self.num(l)?, self.num(r)?),
                    Ty::Bool,
                ))
            }
            op => Err(format!("the operator {}", op.as_str())),
        }
    }

    fn equal(&mut self, l: Ex, r: Ex) -> R<String> {
        match (&l.ty, &r.ty) {
            (Ty::Null, Ty::Null) => Ok("true".into()),
            (Ty::Null, Ty::Opt(_)) => Ok(format!("{}.is_none()", r.code)),
            (Ty::Opt(_), Ty::Null) => Ok(format!("{}.is_none()", l.code)),
            (Ty::Null, _) | (_, Ty::Null) => Ok("false".into()),
            (Ty::Int, Ty::Int) | (Ty::Bool, Ty::Bool) | (Ty::Num, Ty::Num) => {
                Ok(format!("({} == {})", l.code, r.code))
            }
            (Ty::Int | Ty::Num, Ty::Int | Ty::Num) => {
                Ok(format!("({} == {})", self.num(l)?, self.num(r)?))
            }
            (Ty::Str, Ty::Str) => Ok(format!("(*{} == *{})", l.code, r.code)),
            (Ty::Struct(_), Ty::Struct(_)) => Ok(format!("std::ptr::eq({}, {})", l.code, r.code)),
            (Ty::Opt(a), Ty::Str) if **a == Ty::Str => {
                Ok(format!("({}.as_deref() == Some(&*{}))", l.code, r.code))
            }
            (Ty::Str, Ty::Opt(b)) if **b == Ty::Str => {
                Ok(format!("(Some(&*{}) == {}.as_deref())", l.code, r.code))
            }
            (Ty::Opt(a), b) if **a == *b && b.copy() => {
                Ok(format!("({} == Some({}))", l.code, r.code))
            }
            (a, Ty::Opt(b)) if **b == *a && a.copy() => {
                Ok(format!("(Some({}) == {})", l.code, r.code))
            }
            (a, b) => Err(format!("comparing {a:?} and {b:?}")),
        }
    }

    fn logical(&mut self, l: &LogicalExpression) -> R<Ex> {
        let a = self.expr(&l.left)?;
        let b = self.expr(&l.right)?;
        let (a, b) = (self.value(a), self.value(b));
        match l.operator {
            LogicalOperator::Coalesce => match a.ty.clone() {
                Ty::Opt(inner) => {
                    let ac = self.use_val(a);
                    if let Ty::Opt(_) | Ty::Null = b.ty {
                        let bc = self.coerce(b, &Ty::Opt(inner.clone()))?;
                        return Ok(Ex::val(format!("{ac}.or_else(|| {bc})"), Ty::Opt(inner)));
                    }
                    let bc = self.coerce(b, &inner)?;
                    Ok(Ex::val(format!("{ac}.unwrap_or_else(|| {bc})"), *inner))
                }
                Ty::Null => Ok(b),
                _ => Ok(a),
            },
            LogicalOperator::And | LogicalOperator::Or => {
                let and = l.operator == LogicalOperator::And;
                if a.ty == Ty::Bool && b.ty == Ty::Bool {
                    return Ok(Ex::val(
                        format!("({} {} {})", a.code, if and { "&&" } else { "||" }, b.code),
                        Ty::Bool,
                    ));
                }
                let ty = unify(&a.ty, &b.ty).ok_or_else(|| format!("the two sides of {} have different types ({:?} and {:?}); write a conditional expression", if and { "&&" } else { "||" }, a.ty, b.ty))?;
                let ac = self.coerce(a, &ty)?;
                let bc = self.coerce(b, &ty)?;
                let t = self.fresh();
                Ok(Ex::val(
                    if and {
                        format!(
                            "{{ let {t} = {ac}; if rt::truthy(&{t}) {{ {bc} }} else {{ {t} }} }}"
                        )
                    } else {
                        format!(
                            "{{ let {t} = {ac}; if rt::truthy(&{t}) {{ {t} }} else {{ {bc} }} }}"
                        )
                    },
                    ty,
                ))
            }
        }
    }

    /// A callback `x => body` / `(a, b) => body` with the params bound to `tys`.
    fn callback(&mut self, e: &Expression, names_tys: &[Ty]) -> R<(Vec<String>, Ex)> {
        let Expression::ArrowFunctionExpression(a) = e.without_parentheses() else {
            return Err("write the callback as an arrow function".into());
        };
        let body = arrow_body(a)?;
        self.scopes.push(HashMap::new());
        let mut names = Vec::new();
        for (i, p) in a.params.items.iter().enumerate() {
            let BindingPattern::BindingIdentifier(id) = &p.pattern else {
                self.scopes.pop();
                return Err("callback parameters must be single names".into());
            };
            let n = format!("{}_", id.name);
            let ty = names_tys.get(i).cloned().unwrap_or(Ty::Null);
            self.bind(
                id.name.as_str(),
                Binding {
                    code: n.clone(),
                    ty,
                    place: false,
                },
            );
            names.push(n);
        }
        let r = self.expr(body);
        self.scopes.pop();
        Ok((names, self.value(r?)))
    }

    /// `t(key, { name })`, `href(path)`, `n(value)`, `locale()` of app/$i18n.ts: the page's locale on the server.
    fn i18n_call(&mut self, which: &str, c: &CallExpression) -> R<Ex> {
        match which {
            "t" => {
                let key = self.arg(c, 0)?;
                if key.ty != Ty::Str {
                    return Err("the key of t() must be a string".into());
                }
                let mut params = Vec::new();
                if let Some(a) = c.arguments.get(1) {
                    let Some(Expression::ObjectExpression(o)) =
                        a.as_expression().map(|e| e.without_parentheses())
                    else {
                        return Err(
                            "the second argument of t() must be an object { name: … }".into()
                        );
                    };
                    for p in &o.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = p else {
                            return Err("... cannot be used in the arguments of t()".into());
                        };
                        let k = sname(&p.key)
                            .ok_or("the name of an argument of t()")?
                            .to_string();
                        let v = self.expr(&p.value)?;
                        let v = self.value(v);
                        let arg = match v.ty {
                            Ty::Num | Ty::Int => format!("rt::I18nArg::Num({} as f64)", v.code),
                            _ => format!("rt::I18nArg::Text(rt::js_string(&{}))", v.code),
                        };
                        params.push(format!("({}, {arg})", str_lit(&k)));
                    }
                }
                Ok(Ex::val(
                    format!(
                        "Cow::<str>::Owned(rt::t(&{}, &[{}]))",
                        key.code,
                        params.join(", ")
                    ),
                    Ty::Str,
                ))
            }
            "href" => {
                let p = self.arg(c, 0)?;
                let to = match c.arguments.get(1) {
                    Some(_) => {
                        let l = self.arg(c, 1)?;
                        format!("Some(&*{})", l.code)
                    }
                    None => "None".into(),
                };
                Ok(Ex::val(
                    format!("Cow::<str>::Owned(rt::href(&{}, {to}))", p.code),
                    Ty::Str,
                ))
            }
            "n" => {
                let v = self.arg(c, 0)?;
                let v = self.num(v)?;
                Ok(Ex::val(format!("Cow::<str>::Owned(rt::n({v}))"), Ty::Str))
            }
            "locale" => Ok(Ex::val(
                "Cow::<str>::Owned(rt::locale())".to_string(),
                Ty::Str,
            )),
            other => Err(format!(
                "{other}() of $i18n cannot be translated for the server"
            )),
        }
    }

    fn call(&mut self, c: &CallExpression) -> R<Ex> {
        // Globals: Math.x, String(x), Number(x), JSON …
        if let Expression::StaticMemberExpression(m) = &c.callee {
            if let Expression::Identifier(o) = &m.object {
                if o.name == "Math" && self.lookup("Math").is_none() {
                    return self.math(m.property.name.as_str(), c);
                }
                if o.name == "Date" && self.lookup("Date").is_none() {
                    return match m.property.name.as_str() {
                        "now" => Ok(Ex::val("rt::JsDate::now().ms", Ty::Num)),
                        p => Err(format!("Date.{p}")),
                    };
                }
            }
        }
        if let Expression::Identifier(f) = &c.callee {
            let name = f.name.as_str();
            if let Some(which) = self
                .i18n
                .get(name)
                .cloned()
                .filter(|_| self.lookup(name).is_none())
            {
                return self.i18n_call(&which, c);
            }
            if name == "flexRender" && self.table_fns.contains(name) && self.lookup(name).is_none()
            {
                return self.flex_render(c);
            }
            if self.lookup(name).is_none() {
                match name {
                    "String" => {
                        let x = self.arg(c, 0)?;
                        return Ok(Ex::val(
                            format!("Cow::<str>::Owned(rt::js_string(&{}))", x.code),
                            Ty::Str,
                        ));
                    }
                    "Number" | "parseFloat" => {
                        let x = self.arg(c, 0)?;
                        return Ok(match x.ty {
                            Ty::Str => Ex::val(format!("rt::to_number(&{})", x.code), Ty::Num),
                            _ => Ex::val(self.num(x)?, Ty::Num),
                        });
                    }
                    "Boolean" => {
                        let x = self.arg(c, 0)?;
                        return Ok(Ex::val(self.truthy(x), Ty::Bool));
                    }
                    _ => {}
                }
                if let Some((params, ret)) = self.fns.get(name).cloned() {
                    let mut args = Vec::new();
                    for (i, p) in params.iter().enumerate() {
                        let a = match c.arguments.get(i).and_then(|a| a.as_expression()) {
                            Some(a) => self.expr(a)?,
                            None => Ex::val("None", Ty::Null),
                        };
                        args.push(self.coerce(a, p)?);
                    }
                    return Ok(Ex::val(format!("{name}({})", args.join(", ")), ret));
                }
                if self.foreign.contains(name) {
                    return Err(format!(
                        "`{name}()` (an imported function; it cannot run in the server's Rust)"
                    ));
                }
                return Err(format!("the function `{name}`"));
            }
        }
        let (obj_e, method) = match &c.callee {
            Expression::StaticMemberExpression(m) => (&m.object, m.property.name.as_str()),
            _ => return Err("a call of this form".into()),
        };
        let obj = self.expr(obj_e)?;
        if let Ty::Struct(k) = obj.ty.clone() {
            if k.starts_with("rt.table.") {
                return self.table_method(obj, &k, method, c);
            }
        }
        match obj.ty.clone() {
            Ty::Arr(_) | Ty::Opt(_)
                if matches!(&obj.ty, Ty::Arr(_))
                    || matches!(&obj.ty, Ty::Opt(t) if matches!(**t, Ty::Arr(_))) =>
            {
                self.array_method(obj, method, c)
            }
            Ty::Str => self.string_method(obj, method, c),
            Ty::Date => self.date_method(obj, method, c),
            Ty::Num | Ty::Int => {
                let n = self.num(obj)?;
                match method {
                    "toFixed" => {
                        let d = match c.arguments.first() {
                            Some(_) => {
                                let a = self.arg(c, 0)?;
                                self.num(a)?
                            }
                            None => "0.0".into(),
                        };
                        Ok(Ex::val(
                            format!("Cow::<str>::Owned(rt::to_fixed({n}, {d}))"),
                            Ty::Str,
                        ))
                    }
                    "toString" => Ok(Ex::val(
                        format!("Cow::<str>::Owned(rt::js_string(&{n}))"),
                        Ty::Str,
                    )),
                    m => Err(format!(".{m}() of a number")),
                }
            }
            Ty::Bool if method == "toString" => {
                let v = self.value(obj);
                Ok(Ex::val(
                    format!("Cow::<str>::Owned(rt::js_string(&{}))", v.code),
                    Ty::Str,
                ))
            }
            t => Err(format!(".{method}() of {t:?}")),
        }
    }

    fn arg(&mut self, c: &CallExpression, i: usize) -> R<Ex> {
        let a = c
            .arguments
            .get(i)
            .and_then(|a| a.as_expression())
            .ok_or("too few arguments")?;
        let x = self.expr(a)?;
        Ok(self.value(x))
    }

    fn math(&mut self, f: &str, c: &CallExpression) -> R<Ex> {
        let mut args = Vec::new();
        for i in 0..c.arguments.len() {
            let a = self.arg(c, i)?;
            args.push(self.num(a)?);
        }
        let one = || args.first().cloned().unwrap_or_else(|| "f64::NAN".into());
        let code = match f {
            "round" => format!("rt::round({})", one()),
            "floor" | "ceil" | "abs" | "trunc" | "sqrt" | "sign" => {
                let m = if f == "sign" { "signum" } else { f };
                format!("{}.{m}()", one())
            }
            "max" | "min" => {
                if args.is_empty() {
                    return Ok(Ex::val(
                        if f == "max" {
                            "f64::NEG_INFINITY"
                        } else {
                            "f64::INFINITY"
                        },
                        Ty::Num,
                    ));
                }
                format!("rt::{f}(&[{}])", args.join(", "))
            }
            "pow" => format!(
                "{}.powf({})",
                one(),
                args.get(1).cloned().unwrap_or_default()
            ),
            m => return Err(format!("Math.{m}")),
        };
        Ok(Ex::val(code, Ty::Num))
    }

    /// A locale written in place (`"ja-JP"`), or none (en-US; Node takes the language of the computer it runs on).
    /// The locale argument as Rust code of a `&str`. A literal is checked against the locales the
    /// server formats; a value computed at render time is passed through (it should be one of them).
    fn locale_arg(&mut self, c: &CallExpression, i: usize, what: &str, default: &str) -> R<String> {
        match c
            .arguments
            .get(i)
            .and_then(|a| a.as_expression())
            .map(|a| a.without_parentheses())
        {
            None => Ok(str_lit(default)),
            Some(Expression::StringLiteral(l)) => {
                let l = l.value.as_str().unwrap_or_default().to_string();
                if !rt_locales().contains(&l.as_str()) {
                    return Err(format!(
                        "{what}({l:?}): the server formats {} (or none: en-US)",
                        rt_locales().join(", ")
                    ));
                }
                Ok(str_lit(&l))
            }
            Some(Expression::Identifier(u)) if u.name == "undefined" => Ok(str_lit(default)),
            Some(_) => {
                let v = self.arg(c, i)?;
                let v = self.coerce(v, &Ty::Str)?;
                Ok(format!("&*{v}"))
            }
        }
    }

    fn date_method(&mut self, obj: Ex, m: &str, c: &CallExpression) -> R<Ex> {
        let d = self.value(obj).code;
        let num = |code: String| Ok(Ex::val(code, Ty::Num));
        let s = |code: String| Ok(Ex::val(format!("Cow::<str>::Owned({code})"), Ty::Str));
        match m {
            "getTime" | "valueOf" => num(format!("{d}.ms")),
            "toISOString" | "toJSON" => s(format!("{d}.to_iso_string()")),
            "getFullYear" | "getMonth" | "getDate" | "getDay" | "getHours" | "getMinutes"
            | "getSeconds" | "getMilliseconds" => num(format!("{d}.part({:?}, false)", &m[3..])),
            "getUTCFullYear" | "getUTCMonth" | "getUTCDate" | "getUTCDay" | "getUTCHours"
            | "getUTCMinutes" | "getUTCSeconds" | "getUTCMilliseconds" => {
                num(format!("{d}.part({:?}, true)", &m[6..]))
            }
            "toLocaleDateString" | "toLocaleTimeString" | "toLocaleString" => {
                if c.arguments.len() > 1 {
                    return Err(format!(".{m}(locale, options): options are not supported on the server (format the parts with getFullYear() and the like)"));
                }
                let loc = self.locale_arg(c, 0, &format!(".{m}"), "en-US")?;
                let which = match m {
                    "toLocaleDateString" => "date",
                    "toLocaleTimeString" => "time",
                    _ => "both",
                };
                s(format!("{d}.to_locale({}, {loc})", str_lit(which)))
            }
            m => Err(format!(".{m}() of a Date")),
        }
    }

    fn string_method(&mut self, obj: Ex, m: &str, c: &CallExpression) -> R<Ex> {
        let s = self.value(obj);
        let s = s.code;
        let owned = |code: String| Ex::val(format!("Cow::<str>::Owned({code})"), Ty::Str);
        match m {
            "localeCompare" => {
                let b = self.arg(c, 0)?;
                let b = self.coerce(b, &Ty::Str)?;
                if c.arguments.len() > 2 {
                    return Err(".localeCompare(b, locale, options): options are not supported on the server".into());
                }
                let loc = self.locale_arg(c, 1, ".localeCompare(b, locale)", "")?;
                Ok(Ex::val(
                    format!("rt::locale_compare(&{s}, &{b}, {loc})"),
                    Ty::Num,
                ))
            }
            "toUpperCase" | "toLocaleUpperCase" => Ok(owned(format!("{s}.to_uppercase()"))),
            "toLowerCase" | "toLocaleLowerCase" => Ok(owned(format!("{s}.to_lowercase()"))),
            "trim" => Ok(owned(format!("rt::trim(&{s}).to_string()"))),
            "trimStart" => Ok(owned(format!("rt::trim_start(&{s}).to_string()"))),
            "trimEnd" => Ok(owned(format!("rt::trim_end(&{s}).to_string()"))),
            "toString" => Ok(Ex::val(s, Ty::Str)),
            "includes" | "startsWith" | "endsWith" => {
                let a = self.arg(c, 0)?;
                let f = match m {
                    "includes" => "contains",
                    "startsWith" => "starts_with",
                    _ => "ends_with",
                };
                Ok(Ex::val(format!("{s}.{f}(&*{})", a.code), Ty::Bool))
            }
            "indexOf" => {
                let a = self.arg(c, 0)?;
                Ok(Ex::val(
                    format!("rt::str_index_of(&{s}, &{})", a.code),
                    Ty::Num,
                ))
            }
            "slice" | "substring" => {
                let a = self.arg(c, 0)?;
                let a = self.num(a)?;
                let b = match c.arguments.get(1) {
                    Some(_) => {
                        let b = self.arg(c, 1)?;
                        format!("Some({})", self.num(b)?)
                    }
                    None => "None".into(),
                };
                Ok(owned(format!(
                    "rt::{}(&{s}, {a}, {b})",
                    if m == "slice" {
                        "str_slice"
                    } else {
                        "str_substring"
                    }
                )))
            }
            "padStart" | "padEnd" => {
                let n = self.arg(c, 0)?;
                let n = self.num(n)?;
                let fill = match c.arguments.get(1) {
                    Some(_) => self.arg(c, 1)?.code,
                    None => "Cow::Borrowed(\" \")".into(),
                };
                Ok(owned(format!(
                    "rt::{}(&{s}, {n}, &{fill})",
                    if m == "padStart" {
                        "pad_start"
                    } else {
                        "pad_end"
                    }
                )))
            }
            "repeat" => {
                let n = self.arg(c, 0)?;
                Ok(owned(format!("{s}.repeat({} as usize)", self.num(n)?)))
            }
            "replace" | "replaceAll" => {
                let a = self.arg(c, 0)?;
                let b = self.arg(c, 1)?;
                if a.ty != Ty::Str || b.ty != Ty::Str {
                    return Err(format!(".{m}() takes two strings (regular expressions and functions are not supported)"));
                }
                Ok(owned(if m == "replace" {
                    format!("{s}.replacen(&*{}, &*{}, 1)", a.code, b.code)
                } else {
                    format!("{s}.replace(&*{}, &*{})", a.code, b.code)
                }))
            }
            "split" => {
                let a = self.arg(c, 0)?;
                Ok(Ex::val(
                    format!("rt::split(&{s}, &{})", a.code),
                    Ty::Arr(Box::new(Ty::Str)),
                ))
            }
            "at" | "charAt" => {
                let i = self.arg(c, 0)?;
                let i = self.num(i)?;
                Ok(owned(format!("rt::str_slice(&{s}, {i}, Some({i} + 1.0))")))
            }
            m => Err(format!(".{m}() of a string")),
        }
    }

    fn array_method(&mut self, obj: Ex, m: &str, c: &CallExpression) -> R<Ex> {
        let cb_arg = |i: usize| c.arguments.get(i).and_then(|a| a.as_expression());
        let (it, elem) = self.iter_of(obj.clone())?;
        match m {
            "map" => {
                let f = cb_arg(0).ok_or("the argument of map")?;
                let (names, body) = self.callback(f, &[elem.clone(), Ty::Num])?;
                let code = if names.len() > 1 {
                    format!("{it}.enumerate().map(|(__i, {})| {{ let {} = __i as f64; {} }}).collect::<Vec<_>>()", names[0], names[1], body.code)
                } else {
                    format!(
                        "{it}.map(|{}| {}).collect::<Vec<_>>()",
                        names.first().cloned().unwrap_or("_".into()),
                        body.code
                    )
                };
                Ok(Ex::val(code, Ty::Arr(Box::new(body.ty))))
            }
            "filter" | "find" | "some" | "every" | "findIndex" => {
                let f = cb_arg(0).ok_or("no callback")?;
                let (names, body) = self.callback(f, std::slice::from_ref(&elem))?;
                let n = names.first().cloned().unwrap_or("_".into());
                let test = self.truthy(body);
                let pre = if elem.copy() {
                    format!("let {n} = *{n};")
                } else {
                    format!("let {n} = {n}.clone();")
                };
                Ok(match m {
                    "filter" => Ex::val(
                        format!("{it}.filter(|{n}| {{ {pre} {test} }}).collect::<Vec<_>>()"),
                        Ty::Arr(Box::new(elem)),
                    ),
                    "find" => Ex::val(
                        format!("{it}.find(|{n}| {{ {pre} {test} }})"),
                        Ty::opt(elem),
                    ),
                    "findIndex" => Ex::val(
                        format!(
                            "{it}.position(|{n}| {test}).map(|__i| __i as f64).unwrap_or(-1.0)"
                        ),
                        Ty::Num,
                    ),
                    "some" => Ex::val(
                        format!("{{ let mut __it = {it}; __it.any(|{n}| {test}) }}"),
                        Ty::Bool,
                    ),
                    _ => Ex::val(
                        format!("{{ let mut __it = {it}; __it.all(|{n}| {test}) }}"),
                        Ty::Bool,
                    ),
                })
            }
            "reduce" => {
                let f = cb_arg(0).ok_or("the argument of reduce")?;
                let init_e = cb_arg(1).ok_or("reduce needs an initial value")?;
                let init = self.expr(init_e)?;
                let init = self.value(init);
                let acc_ty = if init.ty == Ty::Int {
                    Ty::Num
                } else {
                    init.ty.clone()
                };
                let init_code = self.coerce(init, &acc_ty)?;
                let (names, body) = self.callback(f, &[acc_ty.clone(), elem])?;
                let body = self.coerce(body, &acc_ty)?;
                let (a, x) = (
                    names.first().cloned().unwrap_or("_".into()),
                    names.get(1).cloned().unwrap_or("_".into()),
                );
                Ok(Ex::val(
                    format!("{it}.fold({init_code}, |{a}, {x}| {body})"),
                    acc_ty,
                ))
            }
            "includes" | "indexOf" => {
                let v = self.arg(c, 0)?;
                let v = self.coerce(v, &elem)?;
                Ok(if m == "includes" {
                    Ex::val(
                        format!(
                            "{{ let __v = {v}; let mut __it = {it}; __it.any(|__x| __x == __v) }}"
                        ),
                        Ty::Bool,
                    )
                } else {
                    Ex::val(format!("{{ let __v = {v}; {it}.position(|__x| __x == __v).map(|__i| __i as f64).unwrap_or(-1.0) }}"), Ty::Num)
                })
            }
            "join" => {
                let sep = match c.arguments.first() {
                    Some(_) => self.arg(c, 0)?.code,
                    None => "Cow::Borrowed(\",\")".into(),
                };
                Ok(Ex::val(
                    format!("Cow::<str>::Owned(rt::join({it}, &{sep}))"),
                    Ty::Str,
                ))
            }
            "slice" => {
                let a = match c.arguments.first() {
                    Some(_) => {
                        let a = self.arg(c, 0)?;
                        self.num(a)?
                    }
                    None => "0.0".into(),
                };
                let b = match c.arguments.get(1) {
                    Some(_) => {
                        let b = self.arg(c, 1)?;
                        format!("Some({})", self.num(b)?)
                    }
                    None => "None".into(),
                };
                Ok(Ex::val(
                    format!("rt::slice({it}.collect::<Vec<_>>(), {a}, {b})"),
                    Ty::Arr(Box::new(elem)),
                ))
            }
            "toSorted" | "toReversed" => {
                if m == "toReversed" {
                    return Ok(Ex::val(
                        format!("{{ let mut __v = {it}.collect::<Vec<_>>(); __v.reverse(); __v }}"),
                        Ty::Arr(Box::new(elem)),
                    ));
                }
                let Some(f) = cb_arg(0) else {
                    return Ok(Ex::val(
                        format!("rt::sort_default({it}.collect::<Vec<_>>())"),
                        Ty::Arr(Box::new(elem)),
                    ));
                };
                let (names, body) = self.callback(f, &[elem.clone(), elem.clone()])?;
                let body = self.num(body)?;
                let (a, b) = (
                    names.first().cloned().unwrap_or("_".into()),
                    names.get(1).cloned().unwrap_or("_".into()),
                );
                let pre = if elem.copy() {
                    format!("let ({a}, {b}) = (*{a}, *{b});")
                } else {
                    format!("let ({a}, {b}) = ({a}.clone(), {b}.clone());")
                };
                Ok(Ex::val(format!("{{ let mut __v = {it}.collect::<Vec<_>>(); __v.sort_by(|{a}, {b}| {{ {pre} rt::order({body}) }}); __v }}"), Ty::Arr(Box::new(elem))))
            }
            "at" => {
                let i = self.arg(c, 0)?;
                let i = self.num(i)?;
                Ok(Ex::val(
                    format!("rt::at(&{it}.collect::<Vec<_>>(), {i})"),
                    Ty::opt(elem),
                ))
            }
            "concat" => {
                let other = self.arg(c, 0)?;
                let (it2, _) = self.iter_of(other)?;
                Ok(Ex::val(
                    format!("{it}.chain({it2}).collect::<Vec<_>>()"),
                    Ty::Arr(Box::new(elem)),
                ))
            }
            m => Err(format!(".{m}() of an array")),
        }
    }
}

fn is_name(code: &str) -> bool {
    !code.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn num_lit(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v:?}")
    }
}

fn unify(a: &Ty, b: &Ty) -> Option<Ty> {
    match (a, b) {
        (a, b) if a == b => Some(a.clone()),
        (Ty::Int, Ty::Num) | (Ty::Num, Ty::Int) => Some(Ty::Num),
        (Ty::Null, t) | (t, Ty::Null) => Some(Ty::opt(t.clone())),
        (Ty::Opt(x), y) | (y, Ty::Opt(x)) if **x == *y => Some(Ty::Opt(x.clone())),
        (Ty::Arr(x), Ty::Arr(y)) if **y == Ty::Null => Some(Ty::Arr(x.clone())),
        (Ty::Arr(y), Ty::Arr(x)) if **y == Ty::Null => Some(Ty::Arr(x.clone())),
        _ => None,
    }
}

fn arrow_body<'b, 'a>(a: &'b ArrowFunctionExpression<'a>) -> R<&'b Expression<'a>> {
    match &a.body {
        ArrowFunctionBody::FunctionBody(body) => match body.statements.as_slice() {
            [Statement::ReturnStatement(r)] => r
                .argument
                .as_ref()
                .ok_or_else(|| "a function that returns no value".to_string()),
            _ => Err("a function body must be one expression or a single return".into()),
        },
        body => body
            .as_expression()
            .ok_or_else(|| "a function of this form".to_string()),
    }
}

fn sname(k: &PropertyKey) -> Option<String> {
    k.static_name().and_then(|n| n.as_str().map(str::to_string))
}

/// Parses one expression of the template.
fn with_expr<T>(code: &str, f: impl FnOnce(&Expression) -> R<T>) -> R<T> {
    let alloc = Allocator::default();
    let e = Parser::new(&alloc, code, SourceType::ts())
        .parse_expression()
        .map_err(|_| format!("cannot read the expression `{code}`"))?;
    f(&e)
}

// ------------------------------------------------------------ tables (TanStack)

/// A column's `header` / `cell` / `footer`.
#[derive(Clone, Debug)]
enum TRender {
    None,
    Lit(String),
    /// An arrow function, as written.
    Arrow(String),
}

#[derive(Clone, Debug)]
enum TAcc {
    None,
    Key(String),
    Fn(String),
}

#[derive(Clone, Debug)]
struct TCol {
    id: String,
    acc: TAcc,
    header: TRender,
    cell: TRender,
    footer: TRender,
    enable_sorting: Option<bool>,
    sorting_fn: String,
    invert: bool,
}

/// `const table = createTable(…)`: the rows' type, the local holding them, and the columns.
#[derive(Clone, Debug)]
struct TableInfo {
    elem: Ty,
    data: String,
    cols: Vec<TCol>,
}

/// `rt.table.<Base>@<table>[#<column>]` → (base, table, column).
fn table_key(k: &str) -> (&str, &str, Option<usize>) {
    let rest = k.strip_prefix("rt.table.").unwrap_or(k);
    let (base, tail) = rest.split_once('@').unwrap_or((rest, ""));
    match tail.split_once('#') {
        Some((t, j)) => (base, t, j.parse().ok()),
        None => (base, tail, None),
    }
}

/// The structs of `rt::table` the template reads.
fn table_def(k: &str) -> Option<StructDef> {
    if !k.starts_with("rt.table.") {
        return None;
    }
    let (base, t, _) = table_key(k);
    let s = |b: &str| Ty::Struct(format!("rt.table.{b}@{t}"));
    let arr = |b: &str| Ty::Arr(Box::new(s(b)));
    let f = |ts: &str, rust: &str, ty: Ty| Field {
        ts: ts.into(),
        rust: rust.into(),
        ty,
        num_cast: false,
    };
    let (path, fields) = match base {
        "Table" => ("Table", vec![]),
        "HeaderGroup" => (
            "HeaderGroup",
            vec![
                f("id", "id", Ty::Str),
                f("depth", "depth", Ty::Num),
                f("headers", "headers", arr("Header")),
            ],
        ),
        "Header" | "HeaderCtx" => (
            "Header",
            vec![
                f("id", "id", Ty::Str),
                f("index", "index", Ty::Num),
                f("depth", "depth", Ty::Num),
                f("colSpan", "col_span", Ty::Num),
                f("rowSpan", "row_span", Ty::Num),
                f("isPlaceholder", "is_placeholder", Ty::Bool),
                f("column", "column", s("Column")),
            ],
        ),
        "Column" => ("Column", vec![f("id", "id", Ty::Str)]),
        "Row" => (
            "Row",
            vec![
                f("id", "id", Ty::Str),
                f("index", "index", Ty::Num),
                f("depth", "depth", Ty::Num),
            ],
        ),
        "RowRef" => (
            "RowRef",
            vec![f("id", "id", Ty::Str), f("index", "index", Ty::Num)],
        ),
        "Cell" | "CellCtx" => (
            "Cell",
            vec![
                f("id", "id", Ty::Str),
                f("column", "column", s("Column")),
                f("row", "row", s("RowRef")),
            ],
        ),
        "RowModel" => (
            "RowModel",
            vec![
                f("rows", "rows", arr("Row")),
                f("flatRows", "rows", arr("Row")),
            ],
        ),
        "State" => (
            "State",
            vec![
                f("pagination", "pagination", s("Pagination")),
                f("sorting", "sorting", arr("Sort")),
            ],
        ),
        "Pagination" => (
            "Pagination",
            vec![
                f("pageIndex", "page_index", Ty::Num),
                f("pageSize", "page_size", Ty::Num),
            ],
        ),
        "Sort" => (
            "Sort",
            vec![f("id", "id", Ty::Str), f("desc", "desc", Ty::Bool)],
        ),
        _ => return None,
    };
    Some(StructDef {
        rust_path: format!("rt::table::{path}"),
        fields,
    })
}

/// `get x() { return e }` or `x: e`: e.
fn prop_expr<'b, 'a>(p: &'b ObjectProperty<'a>) -> R<&'b Expression<'a>> {
    match (&p.kind, &p.value) {
        (PropertyKind::Init, v) => Ok(v),
        (PropertyKind::Get, Expression::FunctionExpression(f)) => {
            let body = f.body.as_ref().ok_or("a getter without a body")?;
            match body.statements.as_slice() {
                [Statement::ReturnStatement(r)] => r
                    .argument
                    .as_ref()
                    .ok_or_else(|| "a getter that returns nothing".to_string()),
                _ => Err("write the getter as `get x() { return … }`".into()),
            }
        }
        _ => Err("a setter".into()),
    }
}

fn lit_str(e: &Expression) -> Option<String> {
    match e.without_parentheses() {
        Expression::StringLiteral(s) => Some(s.value.as_str().unwrap_or_default().to_string()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
            t.quasis.first().map(|q| q.value.raw.as_str().to_string())
        }
        _ => None,
    }
}
fn lit_bool(e: &Expression) -> Option<bool> {
    match e.without_parentheses() {
        Expression::BooleanLiteral(b) => Some(b.value),
        _ => None,
    }
}
fn lit_num(e: &Expression) -> Option<f64> {
    match e.without_parentheses() {
        Expression::NumericLiteral(n) => Some(n.value),
        _ => None,
    }
}

/// The initial state the server draws: sorting, the page and the hidden columns.
#[derive(Default, Debug)]
struct TState {
    sorting: Option<Vec<(String, bool)>>,
    page: Option<(f64, f64)>,
    hidden: Option<Vec<String>>,
}

fn parse_table_state(code: &str, st: &mut TState) -> R<()> {
    with_expr(code, |e| {
        let Expression::ObjectExpression(o) = e.without_parentheses() else {
            return Err(
                "the table's state: write it as an object (`$state({ sorting: [] })`)".into(),
            );
        };
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return Err("the table's state: ... in the object".into());
            };
            let n = sname(&p.key).ok_or("the table's state: a computed key")?;
            let v = p.value.without_parentheses();
            let empty_arr = matches!(v, Expression::ArrayExpression(a) if a.elements.is_empty());
            let empty_obj = matches!(v, Expression::ObjectExpression(o) if o.properties.is_empty());
            match n.as_str() {
                "sorting" => {
                    let Expression::ArrayExpression(a) = v else {
                        return Err("the table's state: write `sorting` as a list ([{ id: \"name\", desc: false }])".into());
                    };
                    let mut out = Vec::new();
                    for el in &a.elements {
                        let Some(Expression::ObjectExpression(s)) =
                            el.as_expression().map(|x| x.without_parentheses())
                        else {
                            return Err("the table's state: each sorting is { id: \"…\", desc: true/false }".into());
                        };
                        let (mut id, mut desc) = (None, false);
                        for q in &s.properties {
                            let ObjectPropertyKind::ObjectProperty(q) = q else {
                                continue;
                            };
                            match sname(&q.key).as_deref() {
                                Some("id") => id = lit_str(&q.value),
                                Some("desc") => {
                                    desc = lit_bool(&q.value)
                                        .ok_or("the table's state: write `desc` as true or false")?
                                }
                                _ => {}
                            }
                        }
                        out.push((
                            id.ok_or("the table's state: write the sorting's `id` as a string")?,
                            desc,
                        ));
                    }
                    st.sorting = Some(out);
                }
                "pagination" => {
                    let Expression::ObjectExpression(s) = v else {
                        return Err("the table's state: write `pagination` as { pageIndex: 0, pageSize: 10 }".into());
                    };
                    let (mut i, mut size) = (0.0, 10.0);
                    for q in &s.properties {
                        let ObjectPropertyKind::ObjectProperty(q) = q else {
                            continue;
                        };
                        match sname(&q.key).as_deref() {
                            Some("pageIndex") => {
                                i = lit_num(&q.value)
                                    .ok_or("the table's state: write `pageIndex` as a number")?
                            }
                            Some("pageSize") => {
                                size = lit_num(&q.value)
                                    .ok_or("the table's state: write `pageSize` as a number")?
                            }
                            _ => {}
                        }
                    }
                    st.page = Some((i, size));
                }
                "columnVisibility" => {
                    let Expression::ObjectExpression(s) = v else {
                        return Err(
                            "the table's state: write `columnVisibility` as { column: false }"
                                .into(),
                        );
                    };
                    let mut hidden = Vec::new();
                    for q in &s.properties {
                        let ObjectPropertyKind::ObjectProperty(q) = q else {
                            continue;
                        };
                        let k = sname(&q.key)
                            .ok_or("the table's state: a computed key in `columnVisibility`")?;
                        if !lit_bool(&q.value).ok_or(
                            "the table's state: write `columnVisibility` values as true or false",
                        )? {
                            hidden.push(k);
                        }
                    }
                    st.hidden = Some(hidden);
                }
                "columnFilters" | "grouping" | "columnOrder" if !empty_arr => {
                    return Err(format!("the table's state `{n}`: the Rust server draws tables whose first state has no {n} (leave it empty)"));
                }
                "rowSelection" | "expanded" | "columnPinning" | "rowPinning" | "columnSizing"
                    if !(empty_obj || lit_bool(v) == Some(false)) =>
                {
                    return Err(format!("the table's state `{n}`: the Rust server draws tables whose first state has no {n} (leave it empty)"));
                }
                "globalFilter"
                    if !(lit_str(v).is_some_and(|s| s.is_empty())
                        || matches!(v, Expression::NullLiteral(_))
                        || matches!(v, Expression::Identifier(i) if i.name == "undefined")) =>
                {
                    return Err("the table's state `globalFilter`: the Rust server draws tables with no filter at first".into());
                }
                _ => {}
            }
        }
        Ok(())
    })
}

fn parse_table_cols(code: &str) -> R<Vec<TCol>> {
    with_expr(code, |e| {
        let Expression::ArrayExpression(a) = e.without_parentheses() else {
            return Err("write the columns as a list of objects ([{ accessorKey: \"name\", header: \"Name\" }])".into());
        };
        let mut cols = Vec::new();
        for el in &a.elements {
            let Some(Expression::ObjectExpression(o)) =
                el.as_expression().map(|x| x.without_parentheses())
            else {
                return Err(
                    "write each column as an object ({ accessorKey: \"name\", header: \"Name\" })"
                        .into(),
                );
            };
            let mut c = TCol {
                id: String::new(),
                acc: TAcc::None,
                header: TRender::None,
                cell: TRender::None,
                footer: TRender::None,
                enable_sorting: None,
                sorting_fn: "auto".into(),
                invert: false,
            };
            let mut id = None;
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return Err("... in a column".into());
                };
                let n = sname(&p.key).ok_or("a computed key in a column")?;
                let v = p.value.without_parentheses();
                let text = |e: &Expression| {
                    code[e.span().start as usize..e.span().end as usize].to_string()
                };
                let render = |what: &str| -> R<TRender> {
                    if let Some(s) = lit_str(v) {
                        return Ok(TRender::Lit(s));
                    }
                    match v {
                        Expression::ArrowFunctionExpression(_) => Ok(TRender::Arrow(text(v))),
                        _ => Err(format!(
                            "a column's `{what}`: write a string or an arrow function (`(c) => …`)"
                        )),
                    }
                };
                match n.as_str() {
                    "accessorKey" => {
                        let k = lit_str(v).ok_or("write `accessorKey` as a string")?;
                        if k.contains('.') {
                            return Err(format!("accessorKey {k:?}: a nested key (write `accessorFn: (row) => row.a.b` with an `id`)"));
                        }
                        c.acc = TAcc::Key(k);
                    }
                    "accessorFn" => {
                        if !matches!(v, Expression::ArrowFunctionExpression(_)) {
                            return Err("write `accessorFn` as an arrow function (`(row) => row.name`)".into());
                        }
                        c.acc = TAcc::Fn(text(v));
                    }
                    "id" => id = Some(lit_str(v).ok_or("write a column's `id` as a string")?),
                    "header" => c.header = render("header")?,
                    "cell" => c.cell = render("cell")?,
                    "footer" => c.footer = render("footer")?,
                    "enableSorting" => c.enable_sorting = Some(lit_bool(v).ok_or("write `enableSorting` as true or false")?),
                    "invertSorting" => c.invert = lit_bool(v).ok_or("write `invertSorting` as true or false")?,
                    "sortingFn" => {
                        let f = lit_str(v).ok_or("a column's `sortingFn`: the Rust server takes the built-in ones by name (\"alphanumeric\", \"text\", \"datetime\", \"basic\" …)")?;
                        if !["auto", "alphanumeric", "alphanumericCaseSensitive", "text", "textCaseSensitive", "datetime", "basic"].contains(&f.as_str()) {
                            return Err(format!("sortingFn {f:?}: the Rust server takes alphanumeric, alphanumericCaseSensitive, text, textCaseSensitive, datetime and basic"));
                        }
                        c.sorting_fn = f;
                    }
                    "sortUndefined" if lit_num(v) != Some(1.0) => return Err("a column's `sortUndefined` (the Rust server sorts with the default)".into()),
                    "columns" => return Err("column groups (`columns` inside a column): the Rust server draws flat columns".into()),
                    "aggregationFn" | "aggregatedCell" => return Err(format!("a column's `{n}` (grouping is not drawn by the Rust server)")),
                    _ => {}
                }
            }
            c.id = match (id, &c.acc, &c.header) {
                (Some(i), _, _) => i,
                (None, TAcc::Key(k), _) => k.clone(),
                (None, TAcc::Fn(_), _) => {
                    return Err("a column with `accessorFn` needs an `id`".into())
                }
                (None, TAcc::None, TRender::Lit(h)) => h.clone(),
                _ => {
                    return Err(
                        "a column needs an `id`, an `accessorKey` or a string `header`".into(),
                    )
                }
            };
            cols.push(c);
        }
        Ok(cols)
    })
}

fn is_create_table(expr: &str, fns: &HashSet<String>) -> bool {
    fns.contains("createTable") && expr.trim_start().starts_with("createTable(")
}

/// What `createTable({ columns, state, initialState })` names: those declarations belong to the table.
fn table_consumes(expr: &str) -> Vec<String> {
    with_expr(expr, |e| {
        let mut out = Vec::new();
        if let Expression::CallExpression(c) = e.without_parentheses() {
            if let Some(Expression::ObjectExpression(o)) = c
                .arguments
                .first()
                .and_then(|a| a.as_expression())
                .map(|a| a.without_parentheses())
            {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        continue;
                    };
                    if matches!(
                        sname(&p.key).as_deref(),
                        Some("columns" | "state" | "initialState")
                    ) {
                        if let Ok(Expression::Identifier(i)) =
                            prop_expr(p).map(|x| x.without_parentheses())
                        {
                            out.push(i.name.to_string());
                        }
                    }
                }
            }
        }
        Ok(out)
    })
    .unwrap_or_default()
}

/// `const table = createTable({ … })`: builds the table where the component renders.
fn table_decl(cx: &mut Cx, name: &str, expr: &str, decls: &[Decl], body: &mut String) -> R<()> {
    struct Parsed {
        data: String,
        cols: Vec<TCol>,
        states: Vec<String>,
        get_row_id: Option<String>,
        flags: HashMap<String, bool>,
        nums: HashMap<String, f64>,
    }
    let find = |n: &str| {
        decls.iter().find_map(|d| match d {
            Decl::Const { name, expr, .. } if name == n => Some(expr.clone()),
            Decl::State { name, init, .. } if name == n => {
                Some(init.clone().unwrap_or_else(|| "{}".into()))
            }
            _ => None,
        })
    };
    let parsed = with_expr(expr, |e| {
        let text =
            |e: &Expression| expr[e.span().start as usize..e.span().end as usize].to_string();
        let Expression::CallExpression(c) = e.without_parentheses() else {
            return Err("createTable(…)".to_string());
        };
        let Some(Expression::ObjectExpression(o)) = c
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .map(|a| a.without_parentheses())
        else {
            return Err("createTable: write the options as an object".into());
        };
        let mut p = Parsed {
            data: String::new(),
            cols: Vec::new(),
            states: Vec::new(),
            get_row_id: None,
            flags: HashMap::new(),
            nums: HashMap::new(),
        };
        let (mut init_state, mut state) = (None, None);
        for prop in &o.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return Err("createTable: ... in the options".into());
            };
            let n = sname(&prop.key).ok_or("createTable: a computed key")?;
            let v = prop_expr(prop)?.without_parentheses();
            let named_or_text = |v: &Expression, what: &str| -> R<String> {
                match v {
                    Expression::Identifier(i) => find(i.name.as_str()).ok_or_else(|| {
                        format!(
                            "createTable: `{}` ({what}) must be declared in this component",
                            i.name
                        )
                    }),
                    _ => Ok(text(v)),
                }
            };
            match n.as_str() {
                "data" => p.data = text(v),
                "columns" => p.cols = parse_table_cols(&named_or_text(v, "the columns")?)?,
                "state" => state = Some(named_or_text(v, "the state")?),
                "initialState" => init_state = Some(named_or_text(v, "the initial state")?),
                "getRowId" => {
                    if !matches!(v, Expression::ArrowFunctionExpression(_)) {
                        return Err("createTable: write `getRowId` as an arrow function (`(row) => row.id`)".into());
                    }
                    p.get_row_id = Some(text(v));
                }
                "getSortedRowModel"
                | "getPaginationRowModel"
                | "getFilteredRowModel"
                | "getExpandedRowModel"
                | "getCoreRowModel" => {
                    p.flags.insert(n.clone(), true);
                }
                "getGroupedRowModel" => return Err(
                    "createTable: grouping (`getGroupedRowModel`) is not drawn by the Rust server"
                        .into(),
                ),
                "enableSorting" | "manualSorting" | "manualPagination" => {
                    p.flags.insert(
                        n.clone(),
                        lit_bool(v)
                            .ok_or_else(|| format!("createTable: write `{n}` as true or false"))?,
                    );
                }
                "pageCount" | "rowCount" => {
                    p.nums.insert(
                        n.clone(),
                        lit_num(v)
                            .ok_or_else(|| format!("createTable: write `{n}` as a number"))?,
                    );
                }
                "defaultColumn" => {
                    return Err(
                        "createTable: `defaultColumn` (write the settings on each column)".into(),
                    )
                }
                "getSubRows" => {
                    return Err(
                        "createTable: sub-rows (`getSubRows`) are not drawn by the Rust server"
                            .into(),
                    )
                }
                _ => {}
            }
        }
        p.states.extend(init_state);
        p.states.extend(state);
        Ok(p)
    })?;
    if parsed.data.is_empty() {
        return Err("createTable: give the rows (`get data() { return rows }`)".into());
    }
    let mut st = TState::default();
    for s in &parsed.states {
        let mut one = TState::default();
        parse_table_state(s, &mut one)?;
        // The app's own state wins over the initial one, key by key.
        if one.sorting.is_some() {
            st.sorting = one.sorting;
        }
        if one.page.is_some() {
            st.page = one.page;
        }
        if one.hidden.is_some() {
            st.hidden = one.hidden;
        }
    }
    // The rows.
    let data = with_expr(&parsed.data, |e| cx.expr(e))?;
    let (it, elem) = cx.iter_of(data)?;
    if !matches!(elem, Ty::Struct(_)) {
        return Err(
            "createTable: the rows must be objects of a declared type (an interface)".into(),
        );
    }
    let d = format!("{name}__d");
    let _ = writeln!(body, "    let {d} = {it}.collect::<Vec<_>>();");
    cx.tables.insert(
        name.to_string(),
        TableInfo {
            elem: elem.clone(),
            data: d.clone(),
            cols: parsed.cols.clone(),
        },
    );

    let flag = |k: &str| parsed.flags.get(k).copied();
    let sorting = st.sorting.unwrap_or_default();
    let (page_index, page_size) = st.page.unwrap_or((0.0, 10.0));
    let sorted_model = flag("getSortedRowModel").unwrap_or(false);
    // Values of the columns the rows are sorted by.
    let mut arms = String::new();
    if sorted_model
        && !flag("manualSorting").unwrap_or(false)
        && flag("enableSorting") != Some(false)
    {
        for (id, _) in &sorting {
            let Some(j) = parsed.cols.iter().position(|c| &c.id == id) else {
                continue;
            };
            let col = &parsed.cols[j];
            if matches!(col.acc, TAcc::None) || col.enable_sorting == Some(false) {
                continue;
            }
            let v = cx.table_value(name, j, "__row")?;
            let code = match &v.ty {
                Ty::Str => format!("rt::table::Val::Str({}.to_string())", v.code),
                Ty::Num => format!("rt::table::Val::Num({})", v.code),
                Ty::Int => format!("rt::table::Val::Num({} as f64)", v.code),
                Ty::Bool => format!("rt::table::Val::Bool({})", v.code),
                Ty::Date => format!("rt::table::Val::Date({}.ms)", v.code),
                t => return Err(format!("sorting by the column `{id}`: the Rust server sorts strings, numbers, booleans and dates (its values are {t:?})")),
            };
            let _ = write!(arms, "{j} => {code}, ");
        }
    }
    let row_id = match &parsed.get_row_id {
        Some(src) => {
            let (names, v) = with_expr(src, |e| cx.callback(e, &[elem.clone(), Ty::Num]))?;
            let mut pre = String::new();
            if let Some(n) = names.first() {
                let _ = write!(pre, "let {n} = {d}[__i]; ");
            }
            if let Some(n) = names.get(1) {
                let _ = write!(pre, "let {n} = __i as f64; ");
            }
            format!("{{ {pre}rt::js_string(&{}) }}", v.code)
        }
        None => "__i.to_string()".into(),
    };
    let specs: Vec<String> = parsed
        .cols
        .iter()
        .map(|c| {
            format!(
                "rt::table::ColSpec {{ id: {}.to_string(), has_accessor: {}, enable_sorting: {:?}, sorting_fn: {}.to_string(), invert_sorting: {} }}",
                str_lit(&c.id),
                !matches!(c.acc, TAcc::None),
                c.enable_sorting,
                str_lit(&c.sorting_fn),
                c.invert
            )
        })
        .collect();
    let opt_num = |k: &str| match parsed.nums.get(k) {
        Some(n) => format!("Some({})", num_lit(*n)),
        None => "None".into(),
    };
    let _ = writeln!(
        body,
        "    let {name}_ = rt::table::build({d}.len(), vec![{}], rt::table::Options {{ enable_sorting: {:?}, sorted_model: {sorted_model}, manual_sorting: {}, paginated: {}, manual_pagination: {}, page_count: {}, row_count: {}, sorting: vec![{}], page_index: {}, page_size: {}, hidden: vec![{}] }}, |__i: usize, __c: usize| -> rt::table::Val {{ let __row = {d}[__i]; let _ = &__row; match __c {{ {arms}_ => rt::table::Val::Num(0.0) }} }}, |__i: usize| -> String {{ {row_id} }});",
        specs.join(", "),
        flag("enableSorting"),
        flag("manualSorting").unwrap_or(false),
        flag("getPaginationRowModel").unwrap_or(false),
        flag("manualPagination").unwrap_or(false),
        opt_num("pageCount"),
        opt_num("rowCount"),
        sorting.iter().map(|(id, desc)| format!("({}.to_string(), {desc})", str_lit(id))).collect::<Vec<_>>().join(", "),
        num_lit(page_index),
        num_lit(page_size),
        st.hidden.unwrap_or_default().iter().map(|h| format!("{}.to_string()", str_lit(h))).collect::<Vec<_>>().join(", "),
    );
    cx.bind(
        name,
        Binding {
            code: format!("{name}_"),
            ty: Ty::Struct(format!("rt.table.Table@{name}")),
            place: true,
        },
    );
    Ok(())
}

impl Cx<'_> {
    /// Column `j`'s value for the row `row` (a `&T`).
    fn table_value(&mut self, t: &str, j: usize, row: &str) -> R<Ex> {
        let info = self.tables.get(t).cloned().ok_or("the table")?;
        let col = info.cols.get(j).ok_or("the column")?;
        match &col.acc {
            TAcc::None => Ok(Ex::val("None", Ty::Null)),
            TAcc::Key(f) => {
                let m = self.member(Ex::val(row.to_string(), info.elem.clone()), f, false)?;
                Ok(self.value(m))
            }
            TAcc::Fn(src) => {
                let (names, v) =
                    with_expr(src, |e| self.callback(e, &[info.elem.clone(), Ty::Num]))?;
                let pre = names
                    .first()
                    .map(|n| format!("let {n} = {row}; "))
                    .unwrap_or_default();
                if names.len() > 1 {
                    return Err(
                        "accessorFn: the Rust server passes the row only (`(row) => …`)".into(),
                    );
                }
                Ok(Ex::val(format!("{{ {pre}{} }}", v.code), v.ty))
            }
        }
    }

    /// A cell's value as text, whatever its column (`cell.getValue()` outside a column).
    fn table_cell_text(&mut self, t: &str, cell: &str) -> R<Ex> {
        let info = self.tables.get(t).cloned().ok_or("the table")?;
        let (v, s) = (self.fresh(), self.fresh());
        let mut arms = String::new();
        for j in 0..info.cols.len() {
            let x = self.table_value(t, j, &format!("{}[{v}.row.at]", info.data))?;
            let _ = write!(arms, "{j} => rt::push_text(&mut {s}, &({})), ", x.code);
        }
        Ok(Ex::val(format!("{{ let {v} = {cell}; let mut {s} = String::new(); match {v}.column.idx {{ {arms}_ => {{}} }} Cow::<str>::Owned({s}) }}"), Ty::Str))
    }

    fn table_member(&mut self, obj: &Ex, k: &str, prop: &str) -> R<Option<Ex>> {
        let (base, t, _) = table_key(k);
        let b = if obj.place {
            obj.code.clone()
        } else {
            format!("({})", obj.code)
        };
        let t = t.to_string();
        Ok(match (base, prop) {
            ("Row" | "RowRef", "original") => {
                let info = self.tables.get(&t).cloned().ok_or("the table")?;
                Some(Ex::val(format!("{}[{b}.at]", info.data), info.elem))
            }
            ("HeaderCtx", "header") => Some(Ex {
                ty: Ty::Struct(format!("rt.table.Header@{t}")),
                ..obj.clone()
            }),
            ("CellCtx", "cell") => Some(Ex {
                ty: Ty::Struct(format!("rt.table.Cell@{t}")),
                ..obj.clone()
            }),
            ("HeaderCtx" | "CellCtx", "table") => Some(Ex {
                code: format!("{t}_"),
                ty: Ty::Struct(format!("rt.table.Table@{t}")),
                place: true,
                num_cast: false,
            }),
            _ => None,
        })
    }

    fn table_method(&mut self, obj: Ex, k: &str, m: &str, c: &CallExpression) -> R<Ex> {
        let (base, t, col) = table_key(k);
        let (base, t) = (base.to_string(), t.to_string());
        let b = if obj.place {
            obj.code.clone()
        } else {
            format!("({})", obj.code)
        };
        let s = |x: &str| Ty::Struct(format!("rt.table.{x}@{t}"));
        let arr = |x: &str| Ty::Arr(Box::new(s(x)));
        let place = |code: String, ty: Ty| {
            Ok(Ex {
                code,
                ty,
                place: true,
                num_cast: false,
            })
        };
        let lit_col = |me: &mut Self| -> R<usize> {
            let id = c
                .arguments
                .first()
                .and_then(|a| a.as_expression())
                .and_then(lit_str)
                .ok_or_else(|| format!(".{m}(\"column\"): write the column's id as a string"))?;
            let info = me.tables.get(&t).ok_or("the table")?;
            info.cols
                .iter()
                .position(|c| c.id == id)
                .ok_or_else(|| format!(".{m}({id:?}): no such column"))
        };
        match (base.as_str(), m) {
            ("Table", "getHeaderGroups") => place(format!("{b}.header_groups"), arr("HeaderGroup")),
            ("Table", "getFooterGroups") => place(format!("{b}.footer_groups"), arr("HeaderGroup")),
            ("Table", "getRowModel" | "getPaginationRowModel") => place(format!("{b}.row_model"), s("RowModel")),
            ("Table", "getCoreRowModel" | "getPreFilteredRowModel" | "getFilteredRowModel" | "getPreSortedRowModel") => place(format!("{b}.core"), s("RowModel")),
            ("Table", "getSortedRowModel" | "getPrePaginationRowModel" | "getExpandedRowModel" | "getPreExpandedRowModel") => place(format!("{b}.sorted"), s("RowModel")),
            ("Table", "getState") => place(format!("{b}.state"), s("State")),
            ("Table", "getPageCount") => place(format!("{b}.page_count"), Ty::Num),
            ("Table", "getRowCount") => place(format!("{b}.row_count"), Ty::Num),
            ("Table", "getCanPreviousPage") => place(format!("{b}.can_prev"), Ty::Bool),
            ("Table", "getCanNextPage") => place(format!("{b}.can_next"), Ty::Bool),
            ("Table", "getAllColumns" | "getAllLeafColumns" | "getAllFlatColumns") => place(format!("{b}.all_columns"), arr("Column")),
            ("Table", "getVisibleLeafColumns" | "getVisibleFlatColumns") => place(format!("{b}.columns"), arr("Column")),
            ("Table", "getFlatHeaders" | "getLeafHeaders") => place(format!("{b}.header_groups[0].headers"), arr("Header")),
            ("Table", "getColumn") => {
                let id = self.arg(c, 0)?;
                let id = self.coerce(id, &Ty::Str)?;
                Ok(Ex::val(format!("{b}.all_columns.iter().find(|__c| *__c.id == *{id})"), Ty::opt(s("Column"))))
            }
            ("Table", "getIsAllRowsSelected" | "getIsSomeRowsSelected" | "getIsAllPageRowsSelected" | "getIsSomePageRowsSelected") => Ok(Ex::val("false", Ty::Bool)),
            ("Table", "getTotalSize") => Ok(Ex::val(format!("({b}.columns.len() as f64 * 150.0)"), Ty::Num)),
            ("Column", "getIsSorted") => place(format!("{b}.sorted"), Ty::opt(Ty::Str)),
            ("Column", "getCanSort") => place(format!("{b}.can_sort"), Ty::Bool),
            ("Column", "getSortIndex") => place(format!("{b}.sort_index"), Ty::Num),
            ("Column", "getIsVisible") => place(format!("{b}.visible"), Ty::Bool),
            ("Column", "getCanHide") => Ok(Ex::val("true", Ty::Bool)),
            ("Column" | "Header" | "HeaderCtx", "getSize") => Ok(Ex::val("150.0", Ty::Num)),
            ("Header" | "HeaderCtx", "getStart") => Ok(Ex::val(format!("({b}.index * 150.0)"), Ty::Num)),
            ("Header" | "HeaderCtx", "getContext") => Ok(Ex { ty: s("HeaderCtx"), ..obj }),
            ("Row", "getVisibleCells") => place(format!("{b}.cells"), arr("Cell")),
            ("Row", "getAllCells") => place(format!("{b}.all_cells"), arr("Cell")),
            ("Row" | "RowRef", "getValue" | "renderValue") => {
                let j = lit_col(self)?;
                let data = self.tables.get(&t).ok_or("the table")?.data.clone();
                self.table_value(&t, j, &format!("{data}[{b}.at]"))
            }
            ("Row", "getIsSelected" | "getIsSomeSelected" | "getIsAllSubRowsSelected" | "getCanExpand" | "getIsExpanded" | "getIsGrouped") => Ok(Ex::val("false", Ty::Bool)),
            ("Row", "getCanSelect" | "getCanMultiSelect") => Ok(Ex::val("true", Ty::Bool)),
            ("Cell", "getContext") => Ok(Ex { ty: s("CellCtx"), ..obj }),
            ("Cell", "getIsGrouped" | "getIsPlaceholder" | "getIsAggregated") => Ok(Ex::val("false", Ty::Bool)),
            ("Cell" | "CellCtx", "getValue" | "renderValue") => match col {
                Some(j) => {
                    let data = self.tables.get(&t).ok_or("the table")?.data.clone();
                    self.table_value(&t, j, &format!("{data}[{b}.row.at]"))
                }
                None => {
                    let v = self.value(obj);
                    self.table_cell_text(&t, &v.code)
                }
            },
            (_, m) => Err(format!(".{m}() of the table: the Rust server draws headers, rows, cells, sorting and pages (an event handler runs in the browser)")),
        }
    }

    /// `flexRender(h.column.columnDef.header, h.getContext())` /
    /// `flexRender(cell.column.columnDef.cell, cell.getContext())`.
    fn flex_render(&mut self, c: &CallExpression) -> R<Ex> {
        let usage = "write flexRender(header.column.columnDef.header, header.getContext()) or flexRender(cell.column.columnDef.cell, cell.getContext())";
        let a0 = c
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .map(|a| a.without_parentheses())
            .ok_or(usage)?;
        let a1 = c
            .arguments
            .get(1)
            .and_then(|a| a.as_expression())
            .map(|a| a.without_parentheses())
            .ok_or(usage)?;
        let Expression::StaticMemberExpression(m0) = a0 else {
            return Err(usage.into());
        };
        let kind = m0.property.name.as_str().to_string();
        if !matches!(kind.as_str(), "header" | "cell" | "footer") {
            return Err(usage.into());
        }
        let Expression::StaticMemberExpression(def) = m0.object.without_parentheses() else {
            return Err(usage.into());
        };
        if def.property.name != "columnDef" {
            return Err(usage.into());
        }
        let Expression::CallExpression(ctx) = a1 else {
            return Err(usage.into());
        };
        let Expression::StaticMemberExpression(gc) = ctx.callee.without_parentheses() else {
            return Err(usage.into());
        };
        if gc.property.name != "getContext" {
            return Err(usage.into());
        }
        let y = self.expr(&gc.object)?;
        let y = self.value(y);
        let Ty::Struct(k) = y.ty.clone() else {
            return Err(usage.into());
        };
        let (base, t, _) = table_key(&k);
        let t = t.to_string();
        let is_cell = matches!(base, "Cell" | "CellCtx");
        if !k.starts_with("rt.table.") || is_cell != (kind == "cell") {
            return Err(usage.into());
        }
        let info = self.tables.get(&t).cloned().ok_or("the table")?;
        let (v, s) = (self.fresh(), self.fresh());
        let mut arms = String::new();
        for (j, col) in info.cols.iter().enumerate() {
            let render = match kind.as_str() {
                "header" => &col.header,
                "cell" => &col.cell,
                _ => &col.footer,
            };
            let push = |code: &str| format!("rt::push_text(&mut {s}, &({code}));");
            let arm = match render {
                TRender::Lit(text) => push(&format!("*{}", str_lit(text))),
                TRender::Arrow(src) => {
                    let ctx_ty = if is_cell {
                        Ty::Struct(format!("rt.table.CellCtx@{t}#{j}"))
                    } else {
                        Ty::Struct(format!("rt.table.HeaderCtx@{t}"))
                    };
                    let (names, x) = with_expr(src, |e| self.callback(e, &[ctx_ty]))?;
                    let pre = names
                        .first()
                        .map(|n| format!("let {n} = {v}; "))
                        .unwrap_or_default();
                    format!("{{ {pre}{} }}", push(&x.code))
                }
                TRender::None => match (kind.as_str(), &col.acc) {
                    ("header", TAcc::Key(key)) => push(&format!("*{}", str_lit(key))),
                    ("header", TAcc::Fn(_)) => push(&format!("*{}", str_lit(&col.id))),
                    ("cell", TAcc::Key(_) | TAcc::Fn(_)) => {
                        let x = self.table_value(&t, j, &format!("{}[{v}.row.at]", info.data))?;
                        push(&x.code)
                    }
                    _ => String::new(),
                },
            };
            if !arm.is_empty() {
                let _ = write!(arms, "{j} => {{ {arm} }} ");
            }
        }
        Ok(Ex::val(format!("{{ let {v} = {}; let mut {s} = String::new(); match {v}.column.idx {{ {arms}_ => {{}} }} Cow::<str>::Owned({s}) }}", y.code), Ty::Str))
    }
}

// ------------------------------------------------------------- the script

/// What the component's `<script>` declares, in source order.
enum Decl {
    /// `const theme = $context.get<T>("theme")`: what a component above set.
    CtxGet {
        name: String,
        ty: Option<String>,
        key: String,
    },
    State {
        name: String,
        ty: Option<String>,
        init: Option<String>,
    },
    Derived {
        name: String,
        ty: Option<String>,
        expr: String,
    },
    Const {
        name: String,
        ty: Option<String>,
        expr: String,
    },
    Func {
        name: String,
        params: Vec<(String, String)>,
        ret: Option<String>,
        body: String,
    },
}

/// name, (ts type, optional), default expr
type ScriptProp = (String, Option<(String, bool)>, Option<String>);
/// name, fields (name, ts type, optional)
type Interface = (String, Vec<(String, String, bool)>);

struct Script {
    props: Vec<ScriptProp>,
    /// `let { … }: Props = $props()` with a type name: its fields.
    props_type: Option<String>,
    decls: Vec<Decl>,
    interfaces: Vec<Interface>,
    imports: Vec<(String, String, bool)>, // local name, spec, type-only
    /// From app/$i18n.ts: local name → its name there (`t`, `href`, `n`, `locale`).
    i18n: Vec<(String, String)>,
    /// `$context.set("key", value)`: (key, value), in order.
    ctx_sets: Vec<(String, String)>,
}

fn parse_script(src: &str) -> Result<Script, String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::ts().with_module(true)).parse();
    if ret.diagnostics.has_errors() {
        return Err("cannot read the <script>".into());
    }
    let text = |s: oxc_span::Span| src[s.start as usize..s.end as usize].to_string();
    let mut out = Script {
        props: Vec::new(),
        props_type: None,
        decls: Vec::new(),
        interfaces: Vec::new(),
        imports: Vec::new(),
        i18n: Vec::new(),
        ctx_sets: Vec::new(),
    };
    // `$context.set("key", …)` / `$context.get<T>("key")`: the key must be a string written in place.
    let ctx_key = |c: &CallExpression| -> Option<String> {
        match c.arguments.first()?.as_expression()?.without_parentheses() {
            Expression::StringLiteral(s) => Some(s.value.as_str().unwrap_or_default().to_string()),
            _ => None,
        }
    };
    for st in &ret.program.body {
        match st {
            Statement::ExpressionStatement(es) => {
                if let Expression::CallExpression(c) = es.expression.without_parentheses() {
                    if text(c.callee.span()) == "$context.set" {
                        let Some(key) = ctx_key(c) else {
                            return Err("$context.set: write the key as a string (\"theme\") for the server".into());
                        };
                        let value = c
                            .arguments
                            .get(1)
                            .map(|a| text(a.span()))
                            .unwrap_or_else(|| "undefined".into());
                        out.ctx_sets.push((key, value));
                    }
                }
            }
            Statement::ImportDeclaration(i) => {
                let spec = i.source.value.as_str().unwrap_or_default().to_string();
                let type_only = i.import_kind.is_type();
                for s in i.specifiers.iter().flatten() {
                    let (local, t) = match s {
                        ImportDeclarationSpecifier::ImportSpecifier(s) => {
                            let is_i18n = spec
                                .trim_end_matches(".ts")
                                .trim_end_matches(".js")
                                .ends_with("$i18n");
                            if is_i18n && !(type_only || s.import_kind.is_type()) {
                                out.i18n.push((
                                    s.local.name.to_string(),
                                    s.imported.name().to_string(),
                                ));
                            }
                            (
                                s.local.name.to_string(),
                                type_only || s.import_kind.is_type(),
                            )
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                            (s.local.name.to_string(), type_only)
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                            (s.local.name.to_string(), type_only)
                        }
                    };
                    out.imports.push((local, spec.clone(), t));
                }
            }
            Statement::TSInterfaceDeclaration(d) => {
                let mut fields = Vec::new();
                for m in &d.body.body {
                    if let TSSignature::TSPropertySignature(p) = m {
                        let Some(name) = sname(&p.key) else { continue };
                        let ty = p
                            .type_annotation
                            .as_ref()
                            .map(|t| text(t.type_annotation.span()))
                            .unwrap_or_default();
                        fields.push((name.to_string(), ty, p.optional));
                    }
                }
                out.interfaces.push((d.id.name.to_string(), fields));
            }
            Statement::TSTypeAliasDeclaration(d) => {
                if let TSType::TSTypeLiteral(lit) = &d.type_annotation {
                    let mut fields = Vec::new();
                    for m in &lit.members {
                        if let TSSignature::TSPropertySignature(p) = m {
                            let Some(name) = sname(&p.key) else { continue };
                            let ty = p
                                .type_annotation
                                .as_ref()
                                .map(|t| text(t.type_annotation.span()))
                                .unwrap_or_default();
                            fields.push((name.to_string(), ty, p.optional));
                        }
                    }
                    out.interfaces.push((d.id.name.to_string(), fields));
                }
            }
            Statement::FunctionDeclaration(f) => {
                let Some(id) = &f.id else { continue };
                let mut params = Vec::new();
                for p in &f.params.items {
                    let BindingPattern::BindingIdentifier(pid) = &p.pattern else {
                        continue;
                    };
                    let ty = p
                        .type_annotation
                        .as_ref()
                        .map(|t| text(t.type_annotation.span()))
                        .unwrap_or_default();
                    params.push((pid.name.to_string(), ty));
                }
                let ret_ty = f
                    .return_type
                    .as_ref()
                    .map(|t| text(t.type_annotation.span()));
                let body = f.body.as_ref().map(|b| text(b.span)).unwrap_or_default();
                out.decls.push(Decl::Func {
                    name: id.name.to_string(),
                    params,
                    ret: ret_ty,
                    body,
                });
            }
            Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    let declared = d
                        .type_annotation
                        .as_ref()
                        .map(|t| text(t.type_annotation.span()));
                    let Some(init) = &d.init else { continue };
                    let init = init.without_parentheses();
                    // $props()
                    if let Expression::CallExpression(c) = init {
                        let callee = text(c.callee.span());
                        let type_arg = c
                            .type_arguments
                            .as_ref()
                            .and_then(|t| t.params.first())
                            .map(|t| text(t.span()));
                        let arg = c.arguments.first().map(|a| text(a.span()));
                        match callee.as_str() {
                            "$props" => {
                                let BindingPattern::ObjectPattern(obj) = &d.id else {
                                    continue;
                                };
                                let lit = declared.clone().unwrap_or_default();
                                let types = prop_types(&lit);
                                if types.is_empty()
                                    && !lit.trim().is_empty()
                                    && !lit.trim_start().starts_with('{')
                                {
                                    out.props_type = Some(lit.trim().to_string());
                                }
                                for p in &obj.properties {
                                    let Some(name) = sname(&p.key) else { continue };
                                    let name = name.to_string();
                                    let default = match &p.value {
                                        BindingPattern::AssignmentPattern(a) => {
                                            Some(text(a.right.span()))
                                        }
                                        _ => None,
                                    };
                                    let t = types.get(&name).cloned();
                                    out.props.push((name, t, default));
                                }
                                continue;
                            }
                            "$state" => {
                                let BindingPattern::BindingIdentifier(id) = &d.id else {
                                    continue;
                                };
                                out.decls.push(Decl::State {
                                    name: id.name.to_string(),
                                    ty: type_arg.or(declared),
                                    init: arg,
                                });
                                continue;
                            }
                            "$context.get" => {
                                let BindingPattern::BindingIdentifier(id) = &d.id else {
                                    continue;
                                };
                                let Some(key) = ctx_key(c) else {
                                    return Err("$context.get: write the key as a string (\"theme\") for the server".into());
                                };
                                out.decls.push(Decl::CtxGet {
                                    name: id.name.to_string(),
                                    ty: type_arg.or(declared),
                                    key,
                                });
                                continue;
                            }
                            "$derived" | "$derived.heavy" => {
                                let BindingPattern::BindingIdentifier(id) = &d.id else {
                                    continue;
                                };
                                out.decls.push(Decl::Derived {
                                    name: id.name.to_string(),
                                    ty: type_arg.or(declared),
                                    expr: arg.unwrap_or_default(),
                                });
                                continue;
                            }
                            _ => {}
                        }
                    }
                    let BindingPattern::BindingIdentifier(id) = &d.id else {
                        continue;
                    };
                    if let Expression::ArrowFunctionExpression(a) = init {
                        let mut params = Vec::new();
                        for p in &a.params.items {
                            let BindingPattern::BindingIdentifier(pid) = &p.pattern else {
                                continue;
                            };
                            let ty = p
                                .type_annotation
                                .as_ref()
                                .map(|t| text(t.type_annotation.span()))
                                .unwrap_or_default();
                            params.push((pid.name.to_string(), ty));
                        }
                        let ret_ty = a
                            .return_type
                            .as_ref()
                            .map(|t| text(t.type_annotation.span()));
                        let body = match &a.body {
                            ArrowFunctionBody::FunctionBody(b) => text(b.span),
                            e => format!("{{ return {}; }}", text(e.span())),
                        };
                        out.decls.push(Decl::Func {
                            name: id.name.to_string(),
                            params,
                            ret: ret_ty,
                            body,
                        });
                        continue;
                    }
                    out.decls.push(Decl::Const {
                        name: id.name.to_string(),
                        ty: declared,
                        expr: text(init.span()),
                    });
                }
            }
            _ => {}
        }
    }
    // Object types written in place (`error: { status: number; message: string }`): interfaces of their own.
    let mut lits = Vec::new();
    for (name, t, _) in &mut out.props {
        if let Some((ts, _)) = t {
            *ts = hoist(ts, name, &mut lits);
        }
    }
    for (_, fields) in &mut out.interfaces {
        for (f, ts, _) in fields.iter_mut() {
            *ts = hoist(ts, f, &mut lits);
        }
    }
    for d in &mut out.decls {
        if let Decl::CtxGet {
            name, ty: Some(ts), ..
        } = d
        {
            *ts = hoist(ts, name, &mut lits);
        }
    }
    out.interfaces.extend(lits);
    Ok(out)
}

/// `{ … }` in a type (`{ a: number }[]`, `{ … } | null`) → the name of a new interface with those fields.
fn hoist(ts: &str, hint: &str, lits: &mut Vec<Interface>) -> String {
    let mut out = String::new();
    let mut rest = ts;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let mut depth = 0;
        let mut end = rest.len();
        for (i, c) in rest[start..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let lit = &rest[start..end];
        let mut base: String = hint
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if let Some(c) = base.get(..1) {
            base = c.to_uppercase() + &base[1..];
        }
        let mut name = format!("{base}T");
        let mut n = 2;
        while lits.iter().any(|(x, _)| *x == name) {
            name = format!("{base}T{n}");
            n += 1;
        }
        lits.push((name.clone(), Vec::new()));
        let mut fields: Vec<(String, String, bool)> = prop_types(lit)
            .into_iter()
            .map(|(f, (t, o))| (f, t, o))
            .collect();
        fields.sort();
        for (f, t, _) in fields.iter_mut() {
            *t = hoist(t, &format!("{name}_{f}"), lits);
        }
        lits.iter_mut().find(|(x, _)| *x == name).unwrap().1 = fields;
        out.push_str(&name);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `{ a: number; b?: string }` → a → number, b → string | undefined.
fn prop_types(lit: &str) -> HashMap<String, (String, bool)> {
    let mut out = HashMap::new();
    let t = lit.trim();
    let Some(inner) = t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        return out;
    };
    for part in split_top(inner, ';')
        .into_iter()
        .flat_map(|p| split_top(p, ','))
    {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let Some((k, v)) = p.split_once(':') else {
            continue;
        };
        let k = k.trim();
        let (k, opt) = match k.strip_suffix('?') {
            Some(k) => (k.trim(), true),
            None => (k, false),
        };
        let v = v.trim().to_string();
        out.insert(k.to_string(), (v, opt));
    }
    out
}

/// Names a piece of code refers to (to order declarations and find what the server needs).
fn refs(code: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut cur = String::new();
    let mut prev_dot = false;
    let mut quote: Option<char> = None;
    for c in code.chars().chain(std::iter::once(' ')) {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == '$' {
            cur.push(c);
            continue;
        }
        if !cur.is_empty() {
            if !prev_dot && !cur.chars().next().unwrap().is_ascii_digit() {
                out.insert(std::mem::take(&mut cur));
            }
            cur.clear();
        }
        prev_dot = c == '.';
        if c == '"' || c == '\'' {
            quote = Some(c);
        }
    }
    out
}

// --------------------------------------------------------------- the output

pub struct Output {
    /// The module: `pub struct Props`, `pub fn render`.
    pub code: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// The props of a component (for its parents), without compiling the rest.
pub fn signature(source: &str, world: &dyn World) -> Result<Signature, Vec<Diagnostic>> {
    let doc = wingfold_syntax::parse(source)
        .map_err(|e| vec![err("WF001", format!("{e:?}"), Span::default())])?;
    let Some(s) = &doc.script else {
        return Ok(Signature::default());
    };
    let script = parse_script(&s.content).map_err(|e| vec![err("WF601", e, s.content_span)])?;
    let (locals, imports) = local_types(&script, world);
    props_of(&script, &locals, &imports, world).map_err(|e| vec![err("WF601", e, s.content_span)])
}

fn local_types(
    script: &Script,
    world: &dyn World,
) -> (BTreeMap<String, LocalStruct>, HashMap<String, String>) {
    let mut imports = HashMap::new();
    for (local, spec, _) in &script.imports {
        if let Some(k) = world.import_type(spec, local) {
            imports.insert(local.clone(), k);
        }
    }
    // Interfaces of the component: structs in its module (fields typed below, once all names are known).
    let names: HashMap<String, String> = script
        .interfaces
        .iter()
        .map(|(n, _)| (n.clone(), format!("local::{n}")))
        .collect();
    let mut locals = BTreeMap::new();
    for (n, fields) in &script.interfaces {
        let mut fs = Vec::new();
        for (f, t, opt) in fields {
            let mut ty = ty_from_ts(t, &names, world, &imports).unwrap_or(Ty::Null);
            if *opt {
                ty = Ty::opt(ty);
            }
            fs.push(Field {
                ts: f.clone(),
                rust: rust_ident(f),
                ty,
                num_cast: false,
            });
        }
        locals.insert(
            format!("local::{n}"),
            LocalStruct {
                rust: format!("Local{n}"),
                def: StructDef {
                    rust_path: format!("Local{n}"),
                    fields: fs,
                },
            },
        );
    }
    (locals, imports)
}

fn props_of(
    script: &Script,
    locals: &BTreeMap<String, LocalStruct>,
    imports: &HashMap<String, String>,
    world: &dyn World,
) -> Result<Signature, String> {
    let local_names: HashMap<String, String> = locals
        .keys()
        .map(|k| (k.trim_start_matches("local::").to_string(), k.clone()))
        .collect();
    // `let { a, b }: Props = $props()`: the fields of that interface.
    let named: HashMap<String, (String, bool)> = script
        .props_type
        .as_ref()
        .and_then(|t| script.interfaces.iter().find(|(n, _)| n == t))
        .map(|(_, fs)| {
            fs.iter()
                .map(|(f, t, o)| (f.clone(), (t.clone(), *o)))
                .collect()
        })
        .unwrap_or_default();
    let mut props = Vec::new();
    for (name, ts, default) in &script.props {
        let (ts, opt) = match (ts, named.get(name)) {
            (Some((t, o)), _) => (t.clone(), *o),
            (None, Some((t, o))) => (t.clone(), *o),
            (None, None) => match default {
                Some(d) => (
                    literal_ts(d).ok_or_else(|| {
                        format!("the type of the prop `{name}` (write a type annotation)")
                    })?,
                    false,
                ),
                None => {
                    return Err(format!(
                        "the type of the prop `{name}` (write a type annotation)"
                    ))
                }
            },
        };
        let ty = ty_from_ts(&ts, &local_names, world, imports)
            .map_err(|e| format!("{e} of the prop `{name}`"))?;
        // Optional: the parent may leave it out (`a?: T`, or a default).
        props.push(Prop {
            name: name.clone(),
            ty,
            optional: opt || default.is_some(),
        });
    }
    Ok(Signature { props })
}

fn literal_ts(d: &str) -> Option<String> {
    let d = d.trim();
    if d == "true" || d == "false" {
        Some("boolean".into())
    } else if d.starts_with('"') || d.starts_with('\'') || d.starts_with('`') {
        Some("string".into())
    } else if d.parse::<f64>().is_ok() || d.starts_with('-') && d[1..].parse::<f64>().is_ok() {
        Some("number".into())
    } else {
        None
    }
}

fn rust_ident(s: &str) -> String {
    const KW: &[&str] = &[
        "type", "match", "fn", "struct", "impl", "mod", "use", "ref", "move", "loop", "self",
        "super", "crate", "where", "async", "await", "dyn", "box", "trait", "enum", "static",
        "const", "let", "in", "for", "while", "if", "else", "return", "pub", "mut", "as", "break",
        "continue", "extern", "true", "false", "unsafe", "override", "priv", "macro", "abstract",
        "become", "do", "final", "typeof", "unsized", "virtual", "yield", "try", "gen",
    ];
    let snake: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if KW.contains(&snake.as_str()) {
        format!("r#{snake}")
    } else {
        snake
    }
}

/// Compiles a component to a Rust module (`Props`, `render`).
pub fn compile(source: &str, world: &dyn World) -> Output {
    let mut diags = Vec::new();
    match compile_inner(source, world, &mut diags) {
        Some(code) if diags.is_empty() => Output {
            code,
            diagnostics: diags,
        },
        _ => Output {
            code: String::new(),
            diagnostics: diags,
        },
    }
}

fn compile_inner(source: &str, world: &dyn World, diags: &mut Vec<Diagnostic>) -> Option<String> {
    let doc = match wingfold_syntax::parse(source) {
        Ok(d) => d,
        Err(e) => {
            diags.push(err("WF001", format!("{e:?}"), Span::default()));
            return None;
        }
    };
    let ir = wingfold_ir::build(source, "C");
    let scope = ir
        .ir
        .as_ref()
        .and_then(|i| i.style.as_ref())
        .map(|s| s.scope_class.clone());
    let span = doc
        .script
        .as_ref()
        .map(|s| s.content_span)
        .unwrap_or_default();
    let script = match &doc.script {
        Some(s) => match parse_script(&s.content) {
            Ok(x) => x,
            Err(e) => {
                diags.push(err("WF601", e, span));
                return None;
            }
        },
        None => Script {
            props: Vec::new(),
            props_type: None,
            decls: Vec::new(),
            interfaces: Vec::new(),
            imports: Vec::new(),
            i18n: Vec::new(),
            ctx_sets: Vec::new(),
        },
    };
    let (locals, imports) = local_types(&script, world);
    let sig = match props_of(&script, &locals, &imports, world) {
        Ok(s) => s,
        Err(e) => {
            diags.push(err("WF601", e, span));
            return None;
        }
    };
    let mut cx = Cx {
        world,
        locals,
        scopes: vec![HashMap::new()],
        fns: HashMap::new(),
        comps: HashMap::new(),
        foreign: HashSet::new(),
        i18n: script.i18n.iter().cloned().collect(),
        tables: HashMap::new(),
        table_fns: script
            .imports
            .iter()
            .filter(|(_, spec, t)| !t && spec == "@wingfold/runtime/table")
            .map(|(l, _, _)| l.clone())
            .collect(),
        span,
        tmp: 0,
    };
    for (local, spec, type_only) in &script.imports {
        if cx.i18n.contains_key(local) {
            continue;
        }
        if spec.ends_with(".wf") {
            match world.import_component(spec) {
                Some(c) => {
                    cx.comps.insert(local.clone(), c);
                }
                None => diags.push(err(
                    "WF601",
                    format!("the component {spec} was not found"),
                    span,
                )),
            }
        } else if !type_only && !imports.contains_key(local) {
            cx.foreign.insert(local.clone());
        }
    }

    let mut out = String::new();
    // Props.
    out.push_str("#[allow(dead_code)]\npub struct Props<'a> {\n");
    for p in &sig.props {
        let t = rs_ty_props(&p.ty, world, &cx.locals);
        let t = if p.wrapped() {
            format!("Option<{t}>")
        } else {
            t
        };
        let _ = writeln!(out, "    pub {}: {t},", rust_ident(&p.name));
    }
    out.push_str("    pub __p: std::marker::PhantomData<&'a ()>,\n}\n");

    // `<script ssr="client">`: nothing on the server (the browser draws it in the empty region).
    if doc
        .script
        .as_ref()
        .is_some_and(|s| s.ssr.as_deref() == Some("client"))
    {
        let mut defs = String::new();
        for l in cx.locals.values() {
            let _ = writeln!(defs, "#[allow(dead_code, non_camel_case_types)]\n#[derive(Clone, rt::Deserialize, rt::Serialize)]\n#[serde(crate = \"wingfold_server::serde\")]\npub struct {} {{", l.rust);
            for f in &l.def.fields {
                let _ = writeln!(
                    defs,
                    "    #[serde(default)]\n    pub {}: {},",
                    f.rust,
                    stored_ty(&f.ty, world, &cx.locals)
                );
            }
            let _ = writeln!(defs, "}}\nimpl rt::Struct for {} {{}}", l.rust);
        }
        out.insert_str(0, &defs);
        out.push_str(
            "#[allow(unused_variables)]\npub fn render<'a>(p: &Props<'a>, r: &mut R) {}\n",
        );
        return Some(out);
    }

    let mut body = String::new();
    // Props as locals (defaults where the parent left one out).
    for (p, (_, _, default)) in sig.props.iter().zip(&script.props) {
        let field = format!("p.{}", rust_ident(&p.name));
        let local = format!("{}_", p.name);
        let get = if p.ty.copy() && !p.wrapped() {
            field.clone()
        } else {
            format!("{field}.clone()")
        };
        let dflt = |cx: &mut Cx, want: &Ty| -> R<String> {
            let d = default.as_ref().unwrap();
            let v = with_expr(d, |e| cx.expr(e))?;
            cx.coerce(v, want)
        };
        let res: R<(String, Ty)> = (|| {
            Ok(match (&p.ty, p.wrapped(), default) {
                (t, true, Some(_)) => (
                    format!("{get}.unwrap_or_else(|| {})", dflt(&mut cx, t)?),
                    t.clone(),
                ),
                (t, true, None) => (get.clone(), Ty::opt(t.clone())),
                (Ty::Opt(_), false, Some(d)) if d.trim() != "null" && d.trim() != "undefined" => (
                    format!("{get}.or_else(|| {})", dflt(&mut cx, &p.ty)?),
                    p.ty.clone(),
                ),
                (t, _, _) => (get.clone(), t.clone()),
            })
        })();
        let (code, ty) = match res {
            Ok(x) => x,
            Err(e) => {
                diags.push(err(
                    "WF601",
                    format!("the default of the prop `{}`: {e}", p.name),
                    span,
                ));
                continue;
            }
        };
        let _ = writeln!(
            body,
            "    let {local}: {} = {code};",
            rs_ty(&ty, world, &cx.locals)
        );
        cx.bind(
            &p.name,
            Binding {
                code: local,
                ty,
                place: false,
            },
        );
    }

    // What the server needs: names the template refers to, and what they refer to.
    let mut template_refs = HashSet::new();
    collect_template_refs(&doc.fragment, &mut template_refs);
    let template_names = template_refs.clone();
    let decl_name = |d: &Decl| match d {
        Decl::State { name, .. }
        | Decl::Derived { name, .. }
        | Decl::Const { name, .. }
        | Decl::Func { name, .. }
        | Decl::CtxGet { name, .. } => name.clone(),
    };
    let decl_refs = |d: &Decl| match d {
        Decl::State { init, .. } => init.as_deref().map(refs).unwrap_or_default(),
        Decl::Derived { expr, .. } | Decl::Const { expr, .. } => refs(expr),
        Decl::Func { body, .. } => refs(body),
        Decl::CtxGet { .. } => HashSet::new(),
    };
    let by_name: HashMap<String, usize> = script
        .decls
        .iter()
        .enumerate()
        .map(|(i, d)| (decl_name(d), i))
        .collect();
    let mut needed = HashSet::new();
    let mut stack: Vec<String> = template_refs.into_iter().collect();
    // What $context.set gives the components below (it runs whether the template reads it or not).
    for (_, v) in &script.ctx_sets {
        stack.extend(refs(v));
    }
    // Props' defaults too.
    for (_, _, d) in &script.props {
        if let Some(d) = d {
            stack.extend(refs(d));
        }
    }
    while let Some(n) = stack.pop() {
        if let Some(&i) = by_name.get(&n) {
            if needed.insert(i) {
                stack.extend(decl_refs(&script.decls[i]));
            }
        }
    }
    // Declarations in an order where each comes after what it reads (source order otherwise).
    let mut order = Vec::new();
    let mut done = HashSet::new();
    fn visit(
        i: usize,
        decls: &[Decl],
        by_name: &HashMap<String, usize>,
        refs_of: &dyn Fn(&Decl) -> HashSet<String>,
        done: &mut HashSet<usize>,
        order: &mut Vec<usize>,
        needed: &HashSet<usize>,
    ) {
        if !done.insert(i) {
            return;
        }
        let mut deps: Vec<usize> = refs_of(&decls[i])
            .iter()
            .filter_map(|n| by_name.get(n))
            .copied()
            .filter(|j| *j != i && needed.contains(j))
            .collect();
        deps.sort();
        for j in deps {
            visit(j, decls, by_name, refs_of, done, order, needed);
        }
        order.push(i);
    }
    let mut needed_sorted: Vec<usize> = needed.iter().copied().collect();
    needed_sorted.sort();
    for i in needed_sorted {
        visit(
            i,
            &script.decls,
            &by_name,
            &decl_refs,
            &mut done,
            &mut order,
            &needed,
        );
    }
    let local_names: HashMap<String, String> = cx
        .locals
        .keys()
        .map(|k| (k.trim_start_matches("local::").to_string(), k.clone()))
        .collect();
    // `createTable(…)`: its columns and state are read where the table is built.
    let consumed: HashSet<String> = script
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Const { expr, .. } if is_create_table(expr, &cx.table_fns) => {
                Some(table_consumes(expr))
            }
            _ => None,
        })
        .flatten()
        .filter(|n| !template_names.contains(n))
        .collect();
    for i in order {
        let d = &script.decls[i];
        if consumed.contains(&decl_name(d)) {
            continue;
        }
        if let Decl::Const { name, expr, .. } = d {
            if is_create_table(expr, &cx.table_fns) {
                if let Err(e) = table_decl(&mut cx, name, expr, &script.decls, &mut body) {
                    diags.push(err("WF601", format!("`{name}`: {e}"), span));
                }
                continue;
            }
        }
        if let Err(e) = decl(&mut cx, d, &local_names, &imports, &mut body) {
            diags.push(err("WF601", format!("`{}`: {e}", decl_name(d)), span));
        }
    }
    // $context.set: for the components below, until this one has rendered.
    for (key, value) in &script.ctx_sets {
        match with_expr(value, |e| ctx_json(&mut cx, e)) {
            Ok(code) => {
                let _ = writeln!(body, "    r.ctx_push({}, {code});", str_lit(key));
            }
            Err(e) => diags.push(err("WF601", format!("$context.set({key:?}, …): {e}"), span)),
        }
    }
    if !diags.is_empty() {
        return None;
    }

    // The component's own interfaces (and structs for untyped object literals): owned fields.
    let mut defs = String::new();
    for l in cx.locals.values() {
        // Deserialize: the props the server gives a page (`data`, `error`) arrive as JSON for these.
        let _ = writeln!(defs, "#[allow(dead_code, non_camel_case_types)]\n#[derive(Clone, rt::Deserialize, rt::Serialize)]\n#[serde(crate = \"wingfold_server::serde\")]\npub struct {} {{", l.rust);
        for f in &l.def.fields {
            let mut attrs = Vec::new();
            if f.rust.trim_start_matches("r#") != f.ts {
                attrs.push(format!("rename = {}", str_lit(&f.ts)));
            }
            if matches!(f.ty, Ty::Opt(_) | Ty::Null | Ty::Snip(_)) {
                attrs.push("default".to_string());
            }
            if !attrs.is_empty() {
                let _ = writeln!(defs, "    #[serde({})]", attrs.join(", "));
            }
            let _ = writeln!(
                defs,
                "    pub {}: {},",
                f.rust,
                stored_ty(&f.ty, world, &cx.locals)
            );
        }
        let _ = writeln!(defs, "}}\nimpl rt::Struct for {} {{}}", l.rust);
    }
    out.insert_str(0, &defs);
    let mut g = Gen {
        cx,
        scope,
        pending: String::new(),
        out: String::new(),
        diags: Vec::new(),
        depth: 1,
    };
    g.fragment(&doc.fragment);
    g.flush();
    diags.append(&mut g.diags);
    if !diags.is_empty() {
        return None;
    }
    let _ = write!(
        out,
        "#[allow(unused_variables, unused_mut, unused_parens, unused_braces, clippy::all)]\npub fn render<'a>(p: &Props<'a>, r: &mut R) {{\n{body}{}{}}}\n",
        g.out,
        if script.ctx_sets.is_empty() { String::new() } else { format!("    r.ctx_pop({});\n", script.ctx_sets.len()) }
    );
    Some(out)
}

fn collect_template_refs(f: &Fragment, out: &mut HashSet<String>) {
    for n in &f.nodes {
        match n {
            Node::Expr { expr, .. } | Node::Render { expr, .. } => out.extend(refs(&expr.code)),
            Node::Element(el) => {
                if el.kind == ElementKind::Component {
                    out.insert(el.name.clone());
                }
                for a in &el.attrs {
                    match a {
                        Attr::Dynamic { name, expr, .. }
                            if !(name.len() > 2 && name.starts_with("on")) =>
                        {
                            out.extend(refs(&expr.code))
                        }
                        Attr::Bind { prop, expr, .. } if prop != "this" => {
                            out.extend(refs(&expr.code))
                        }
                        Attr::Spread { expr, .. } => out.extend(refs(&expr.code)),
                        Attr::Interpolated { parts, .. } => {
                            for p in parts {
                                if let ValuePart::Expr { expr } = p {
                                    out.extend(refs(&expr.code));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                collect_template_refs(&el.children, out);
            }
            Node::If(b) => {
                for br in &b.branches {
                    out.extend(refs(&br.test.code));
                    collect_template_refs(&br.body, out);
                }
                if let Some(a) = &b.alternate {
                    collect_template_refs(a, out);
                }
            }
            Node::Each(b) => {
                out.extend(refs(&b.list.code));
                collect_template_refs(&b.body, out);
                if let Some(fb) = &b.fallback {
                    collect_template_refs(fb, out);
                }
            }
            Node::Await(b) => {
                out.extend(refs(&b.promise.code));
                for f in [b.pending.as_ref(), b.then.as_ref().map(|t| &t.body)]
                    .into_iter()
                    .flatten()
                {
                    collect_template_refs(f, out);
                }
            }
            Node::Snippet(s) => collect_template_refs(&s.body, out),
            Node::Text { .. } => {}
        }
    }
}

/// One declaration of the script, as a Rust `let`.
fn decl(
    cx: &mut Cx,
    d: &Decl,
    local_names: &HashMap<String, String>,
    imports: &HashMap<String, String>,
    body: &mut String,
) -> R<()> {
    let world = cx.world;
    let declared = |t: &Option<String>| -> R<Option<Ty>> {
        t.as_ref()
            .map(|t| ty_from_ts(t, local_names, world, imports))
            .transpose()
    };
    match d {
        Decl::CtxGet { name, ty, key } => {
            let Some(t) = declared(ty)? else {
                return Err(format!("$context.get(\"{key}\"): write the type (`$context.get<{{ name: string }}>(\"{key}\")`)"));
            };
            let local = format!("{name}_");
            let k = str_lit(key);
            let (code, bound) = match &t {
                Ty::Struct(_) => {
                    let st = stored_ty(&t, world, &cx.locals);
                    let _ = writeln!(body, "    let {local}_: Option<{st}> = r.ctx_get({k});");
                    (format!("{local}_.as_ref()"), Ty::opt(t.clone()))
                }
                Ty::Str => ("r.ctx_get::<String>(K).map(std::borrow::Cow::Owned)".replace("K", &k), Ty::opt(Ty::Str)),
                Ty::Num | Ty::Int | Ty::Bool => (format!("r.ctx_get({k})"), Ty::opt(t.clone())),
                _ => return Err(format!("$context.get(\"{key}\"): the server reads an object type, a string, a number or a boolean")),
            };
            let _ = writeln!(
                body,
                "    let {local}: {} = {code};",
                rs_ty(&bound, world, &cx.locals)
            );
            cx.bind(
                name,
                Binding {
                    code: local,
                    ty: bound,
                    place: false,
                },
            );
            Ok(())
        }
        Decl::State { name, ty, .. } | Decl::Const { name, ty, .. } => {
            let src = match d {
                Decl::State { init, .. } => init.clone(),
                Decl::Const { expr, .. } => Some(expr.clone()),
                _ => unreachable!(),
            };
            let want = declared(ty)?;
            let local = format!("{name}_");
            let Some(src) = src else {
                let t = want.unwrap_or(Ty::Null);
                let _ = writeln!(
                    body,
                    "    let {local}: {} = None;",
                    rs_ty(&Ty::opt(t.clone()), world, &cx.locals)
                );
                cx.bind(
                    name,
                    Binding {
                        code: local,
                        ty: Ty::opt(t),
                        place: false,
                    },
                );
                return Ok(());
            };
            // The component's own structs (or a list of them) written out: kept as stored values.
            let own = |t: &Ty| match t {
                Ty::Struct(k) => cx.locals.contains_key(k),
                Ty::Arr(el) => matches!(&**el, Ty::Struct(k) if cx.locals.contains_key(k)),
                _ => false,
            };
            if let Some(t) = want.clone().filter(|t| own(t)) {
                let code = with_expr(&src, |e| stored_value(cx, e, &t))?;
                let _ = writeln!(
                    body,
                    "    let {local}: {} = {code};",
                    stored_ty(&t, world, &cx.locals)
                );
                cx.bind(
                    name,
                    Binding {
                        code: local,
                        ty: t,
                        place: true,
                    },
                );
                return Ok(());
            }
            if want.is_none() {
                if let Some(t) = with_expr(&src, |e| Ok(anon_struct(cx, e, name)))
                    .ok()
                    .flatten()
                {
                    let code = with_expr(&src, |e| stored_value(cx, e, &t))?;
                    let _ = writeln!(
                        body,
                        "    let {local}: {} = {code};",
                        stored_ty(&t, world, &cx.locals)
                    );
                    cx.bind(
                        name,
                        Binding {
                            code: local,
                            ty: t,
                            place: true,
                        },
                    );
                    return Ok(());
                }
            }
            let v = with_expr(&src, |e| cx.expr(e))?;
            let v = cx.value(v);
            let ty = match &want {
                Some(t) => t.clone(),
                None => match &v.ty {
                    Ty::Null => return Err("unknown type (write a type annotation)".into()),
                    t => t.clone(),
                },
            };
            let code = cx.coerce(v, &ty)?;
            let _ = writeln!(
                body,
                "    let {local}: {} = {code};",
                rs_ty(&ty, world, &cx.locals)
            );
            cx.bind(
                name,
                Binding {
                    code: local,
                    ty,
                    place: false,
                },
            );
            Ok(())
        }
        Decl::Derived { name, ty, expr } => {
            let want = declared(ty)?;
            let own = |t: &Ty| match t {
                Ty::Struct(k) => cx.locals.contains_key(k),
                Ty::Arr(el) => matches!(&**el, Ty::Struct(k) if cx.locals.contains_key(k)),
                _ => false,
            };
            if let Some(t) = want.clone().filter(|t| own(t)) {
                let code = with_expr(expr, |e| stored_value(cx, e, &t))?;
                let local = format!("{name}_");
                let _ = writeln!(
                    body,
                    "    let {local}: {} = {code};",
                    stored_ty(&t, world, &cx.locals)
                );
                cx.bind(
                    name,
                    Binding {
                        code: local,
                        ty: t,
                        place: true,
                    },
                );
                return Ok(());
            }
            let v = with_expr(expr, |e| cx.expr(e))?;
            let v = cx.value(v);
            let ty = want.unwrap_or(v.ty.clone());
            let code = cx.coerce(v, &ty)?;
            let local = format!("{name}_");
            let _ = writeln!(
                body,
                "    let {local}: {} = {code};",
                rs_ty(&ty, world, &cx.locals)
            );
            cx.bind(
                name,
                Binding {
                    code: local,
                    ty,
                    place: false,
                },
            );
            Ok(())
        }
        Decl::Func {
            name,
            params,
            ret,
            body: fbody,
        } => {
            let mut ptys = Vec::new();
            for (p, t) in params {
                if t.is_empty() {
                    return Err(format!(
                        "the type of the parameter `{p}` (write a type annotation)"
                    ));
                }
                ptys.push(ty_from_ts(t, local_names, world, imports)?);
            }
            // The body: `{ return expr; }`.
            let inner = fbody
                .trim()
                .trim_start_matches('{')
                .trim_end_matches('}')
                .trim();
            let inner = inner
                .strip_prefix("return")
                .ok_or("a function body must be a single return")?
                .trim()
                .trim_end_matches(';');
            cx.scopes.push(HashMap::new());
            let mut names = Vec::new();
            for ((p, _), t) in params.iter().zip(&ptys) {
                let n = format!("{p}_");
                cx.bind(
                    p,
                    Binding {
                        code: n.clone(),
                        ty: t.clone(),
                        place: false,
                    },
                );
                names.push(format!("{n}: {}", rs_ty(t, world, &cx.locals)));
            }
            let v = with_expr(inner, |e| cx.expr(e));
            cx.scopes.pop();
            let v = v?;
            let v = cx.value(v);
            let rty = match ret {
                Some(r) if !r.is_empty() => ty_from_ts(r, local_names, world, imports)?,
                _ => v.ty.clone(),
            };
            let code = cx.coerce(v, &rty)?;
            let _ = writeln!(
                body,
                "    let {name} = |{}| -> {} {{ {code} }};",
                names.join(", "),
                rs_ty(&rty, world, &cx.locals)
            );
            cx.fns.insert(name.clone(), (ptys, rty));
            Ok(())
        }
    }
}

/// `[{ id: 1, n: "a" }, …]` (or one object) with no type written: a struct of the
/// component's own, its fields typed from the first literal.
fn anon_struct(cx: &mut Cx, e: &Expression, name: &str) -> Option<Ty> {
    let e = e.without_parentheses();
    let (obj, list) = match e {
        Expression::ObjectExpression(o) => (o, false),
        Expression::ArrayExpression(a) => match a
            .elements
            .first()
            .and_then(|x| x.as_expression())
            .map(|x| x.without_parentheses())
        {
            Some(Expression::ObjectExpression(o)) => (o, true),
            _ => return None,
        },
        _ => return None,
    };
    let mut fields = Vec::new();
    for p in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            return None;
        };
        let n = sname(&p.key)?;
        let ty = match p.value.without_parentheses() {
            Expression::NumericLiteral(_) => Ty::Num,
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => Ty::Str,
            Expression::BooleanLiteral(_) => Ty::Bool,
            _ => return None,
        };
        fields.push(Field {
            rust: rust_ident(&n),
            ts: n,
            ty,
            num_cast: false,
        });
    }
    let rust = format!("Anon{}", rust_ident(name).trim_start_matches("r#"));
    let key = format!("local::{rust}");
    cx.locals.insert(
        key.clone(),
        LocalStruct {
            rust: rust.clone(),
            def: StructDef {
                rust_path: rust,
                fields,
            },
        },
    );
    let t = Ty::Struct(key);
    Some(if list { Ty::Arr(Box::new(t)) } else { t })
}

/// The value of `$context.set` as JSON (`rt::Value`): an object literal field by field (a getter
/// gives the value it returns now: on the server the component renders once), else the value.
fn ctx_json(cx: &mut Cx, e: &Expression) -> R<String> {
    let e = e.without_parentheses();
    if let Expression::ObjectExpression(o) = e {
        let mut out = String::from("{ let mut m = rt::JsonMap::new(); ");
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return Err("... in the object is not supported".into());
            };
            let n = sname(&p.key).ok_or("a computed key in the object")?;
            let v = match (&p.kind, &p.value) {
                (PropertyKind::Get, Expression::FunctionExpression(f)) => {
                    let body = f.body.as_ref().ok_or("a getter without a body")?;
                    match body.statements.as_slice() {
                        [Statement::ReturnStatement(r)] => {
                            let arg = r.argument.as_ref().ok_or("a getter that returns nothing")?;
                            ctx_json(cx, arg)?
                        }
                        _ => {
                            return Err(format!(
                                "the getter `{n}` (write it as `get {n}() {{ return … }}`)"
                            ))
                        }
                    }
                }
                (PropertyKind::Init, v) => ctx_json(cx, v)?,
                _ => return Err(format!("the setter of `{n}`")),
            };
            let _ = write!(out, "m.insert({}.to_string(), {v}); ", str_lit(&n));
        }
        out.push_str("rt::Json::Object(m) }");
        return Ok(out);
    }
    let v = cx.expr(e)?;
    let v = cx.value(v);
    Ok(format!("rt::to_json(&({}))", v.code))
}

/// An object literal / array of them for the component's own struct: its stored form.
fn stored_value(cx: &mut Cx, e: &Expression, ty: &Ty) -> R<String> {
    let e = e.without_parentheses();
    match (ty, e) {
        (Ty::Arr(el), Expression::ArrayExpression(a)) => {
            let mut items = Vec::new();
            for x in &a.elements {
                let x = x
                    .as_expression()
                    .ok_or("... in an array is not supported")?;
                items.push(stored_value(cx, x, el)?);
            }
            Ok(format!("vec![{}]", items.join(", ")))
        }
        // list.map(x => ({ … })) into the component's own struct.
        (Ty::Arr(el), Expression::CallExpression(c)) if matches!(&c.callee, Expression::StaticMemberExpression(m) if m.property.name == "map") =>
        {
            let Expression::StaticMemberExpression(m) = &c.callee else {
                unreachable!()
            };
            let list = cx.expr(&m.object)?;
            let (it, elem) = cx.iter_of(list)?;
            let f = c
                .arguments
                .first()
                .and_then(|a| a.as_expression())
                .ok_or("the argument of map")?;
            let Expression::ArrowFunctionExpression(a) = f.without_parentheses() else {
                return Err("pass an arrow function to map".into());
            };
            let body = arrow_body(a)?;
            let BindingPattern::BindingIdentifier(id) =
                &a.params.items.first().ok_or("the argument of map")?.pattern
            else {
                return Err("the callback parameter must be a single name".into());
            };
            let n = format!("{}_", id.name);
            cx.scopes.push(HashMap::new());
            cx.bind(
                id.name.as_str(),
                Binding {
                    code: n.clone(),
                    ty: elem,
                    place: false,
                },
            );
            let v = stored_value(cx, body, el);
            cx.scopes.pop();
            Ok(format!("{it}.map(|{n}| {}).collect::<Vec<_>>()", v?))
        }
        (Ty::Struct(k), Expression::ObjectExpression(o)) => {
            let def = cx.def(k).ok_or("a struct")?;
            let path = struct_path(k, cx.world, &cx.locals);
            let mut fields = Vec::new();
            for f in &def.fields {
                let found = o.properties.iter().find_map(|p| match p {
                    ObjectPropertyKind::ObjectProperty(p)
                        if sname(&p.key).is_some_and(|n| n == f.ts) =>
                    {
                        Some(&p.value)
                    }
                    _ => None,
                });
                let v = match found {
                    Some(v) => stored_value(cx, v, &f.ty)?,
                    None if matches!(f.ty, Ty::Opt(_)) => "None".into(),
                    None => return Err(format!("no field `{}`", f.ts)),
                };
                fields.push(format!("{}: {v}", f.rust));
            }
            Ok(format!("{path} {{ {} }}", fields.join(", ")))
        }
        (t, e) => {
            let v = cx.expr(e)?;
            let v = cx.value(v);
            let code = cx.coerce(v, t)?;
            Ok(match t {
                Ty::Str => format!("({code}).into_owned()"),
                Ty::Opt(inner) if **inner == Ty::Str => format!("({code}).map(|s| s.into_owned())"),
                _ => code,
            })
        }
    }
}

// --------------------------------------------------------------- template

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

struct Gen<'w> {
    cx: Cx<'w>,
    scope: Option<String>,
    pending: String,
    out: String,
    diags: Vec<Diagnostic>,
    depth: usize,
}

impl Gen<'_> {
    fn ind(&self) -> String {
        "    ".repeat(self.depth)
    }
    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let s = std::mem::take(&mut self.pending);
            let _ = writeln!(self.out, "{}r.push({});", self.ind(), str_lit(&s));
        }
    }
    fn line(&mut self, s: &str) {
        self.flush();
        let _ = writeln!(self.out, "{}{s}", self.ind());
    }
    fn expr(&mut self, code: &str, span: Span) -> Option<Ex> {
        self.cx.span = span;
        match with_expr(code, |e| self.cx.expr(e)) {
            Ok(v) => Some(self.cx.value(v)),
            Err(e) => {
                self.diags.push(err(
                    "WF601",
                    format!("cannot translate `{code}` to Rust: {e}"),
                    span,
                ));
                None
            }
        }
    }

    fn fragment(&mut self, f: &Fragment) {
        for n in wingfold_ir::significant(&f.nodes) {
            self.node(n);
        }
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Text { data, .. } => self.pending.push_str(&wingfold_ir::collapse_ws(data)),
            Node::Expr { expr, .. } => {
                let Some(e) = self.expr(&expr.code, expr.span) else {
                    return;
                };
                self.pending.push_str("<!--t-->");
                self.line(&format!("r.text(&{});", e.code));
                self.pending.push_str("<!---->");
            }
            Node::Render { expr, .. } => {
                self.pending.push_str("<!--[-->");
                self.render_call(&expr.code, expr.span);
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Element(el) => self.element(el),
            Node::If(b) => {
                self.pending.push_str("<!--[-->");
                for (i, br) in b.branches.iter().enumerate() {
                    self.cx.span = br.test.span;
                    let t = match with_expr(&br.test.code, |e| self.cx.test(e)) {
                        Ok(t) => t,
                        Err(e) => {
                            self.diags.push(err(
                                "WF601",
                                format!("cannot translate `{}` to Rust: {e}", br.test.code),
                                br.test.span,
                            ));
                            return;
                        }
                    };
                    self.line(&format!("{}if {t} {{", if i == 0 { "" } else { "} else " }));
                    self.depth += 1;
                    self.fragment(&br.body);
                    self.flush();
                    self.depth -= 1;
                }
                if let Some(alt) = &b.alternate {
                    self.line("} else {");
                    self.depth += 1;
                    self.fragment(alt);
                    self.flush();
                    self.depth -= 1;
                }
                self.line("}");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Each(b) => {
                self.cx.span = b.list.span;
                let list = match with_expr(&b.list.code, |e| self.cx.expr(e)) {
                    Ok(v) => v,
                    Err(e) => {
                        self.diags.push(err(
                            "WF601",
                            format!("cannot translate `{}` to Rust: {e}", b.list.code),
                            b.list.span,
                        ));
                        return;
                    }
                };
                let (it, elem) = match self.cx.iter_of(list) {
                    Ok(x) => x,
                    Err(e) => {
                        self.diags.push(err(
                            "WF601",
                            format!("the list of {{#each}}: {e}"),
                            b.list.span,
                        ));
                        return;
                    }
                };
                let pattern = b.item.trim();
                let names = if is_ident(pattern) {
                    None
                } else {
                    match destructured(pattern) {
                        Ok(n) => Some(n),
                        Err(e) => {
                            self.diags.push(err(
                                "WF601",
                                format!("`{}` of {{#each}}: {e}", b.item),
                                b.span,
                            ));
                            return;
                        }
                    }
                };
                self.pending.push_str("<!--[-->");
                self.line("{ let mut __n = 0usize;");
                let item = if names.is_some() {
                    self.cx.fresh()
                } else {
                    format!("{pattern}_")
                };
                self.line(&format!("for {item} in {it} {{"));
                self.depth += 1;
                self.cx.scopes.push(HashMap::new());
                match &names {
                    None => self.cx.bind(
                        pattern,
                        Binding {
                            code: item,
                            ty: elem,
                            place: false,
                        },
                    ),
                    Some(names) => {
                        if let Err(e) = self.destructure(
                            names,
                            Binding {
                                code: item,
                                ty: elem,
                                place: false,
                            },
                        ) {
                            self.diags.push(err(
                                "WF601",
                                format!("`{}` of {{#each}}: {e}", b.item),
                                b.span,
                            ));
                        }
                    }
                }
                if let Some(i) = &b.index {
                    let iv = format!("{}_", i.trim());
                    self.line(&format!("let {iv} = __n as f64;"));
                    self.cx.bind(
                        i.trim(),
                        Binding {
                            code: iv,
                            ty: Ty::Num,
                            place: false,
                        },
                    );
                }
                self.line("__n += 1;");
                self.pending.push_str("<!--[-->");
                self.fragment(&b.body);
                self.pending.push_str("<!--]-->");
                self.flush();
                self.cx.scopes.pop();
                self.depth -= 1;
                self.line("}");
                if let Some(fb) = &b.fallback {
                    self.line("if __n == 0 {");
                    self.depth += 1;
                    self.pending.push_str("<!--[-->");
                    self.fragment(fb);
                    self.pending.push_str("<!--]-->");
                    self.flush();
                    self.depth -= 1;
                    self.line("}");
                }
                self.line("}");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Await(b) => {
                // A promise (a value the server streams): what shows while it is pending; the client
                // shows the rest when it arrives. Not a promise: the `then` branch now (as the JS server).
                let Some(v) = self.expr(&b.promise.code, b.promise.span) else {
                    return;
                };
                self.pending.push_str("<!--[-->");
                self.line("{");
                self.depth += 1;
                if matches!(v.ty, Ty::Prom(_)) {
                    if let Some(pend) = &b.pending {
                        self.fragment(pend);
                        self.flush();
                    }
                } else if let Some(t) = &b.then {
                    self.cx.scopes.push(HashMap::new());
                    let pattern = t.pattern.trim();
                    if is_ident(pattern) {
                        let n = format!("{pattern}_");
                        self.line(&format!("let {n} = {};", v.code));
                        self.cx.bind(
                            pattern,
                            Binding {
                                code: n,
                                ty: v.ty.clone(),
                                place: false,
                            },
                        );
                    } else if !pattern.is_empty() {
                        let n = self.cx.fresh();
                        self.line(&format!("let {n} = {};", v.code));
                        let r = destructured(pattern).and_then(|names| {
                            self.destructure(
                                &names,
                                Binding {
                                    code: n,
                                    ty: v.ty.clone(),
                                    place: false,
                                },
                            )
                        });
                        if let Err(e) = r {
                            self.diags.push(err(
                                "WF601",
                                format!("`{pattern}` of {{:then}}: {e}"),
                                b.span,
                            ));
                        }
                    }
                    self.fragment(&t.body);
                    self.flush();
                    self.cx.scopes.pop();
                }
                self.depth -= 1;
                self.line("}");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Snippet(s) => self.snippet(&s.name, &s.params, &s.body, s.span),
        }
    }

    /// The fields of a struct value, by their TypeScript names, as values.
    fn fields_of(&mut self, v: Ex) -> Result<Vec<(String, Ex)>, String> {
        let v = self.cx.value(v);
        let Ty::Struct(k) = &v.ty else {
            return Err("only an object of a known type (an interface, or data from load) can be spread on the server".into());
        };
        let def = self.cx.def(k).ok_or("unknown type")?;
        let base = self.cx.fresh();
        self.line(&format!("let {base} = {};", v.code));
        self.cx.scopes.push(HashMap::new());
        self.cx.bind(
            "__wf_obj",
            Binding {
                code: base,
                ty: v.ty.clone(),
                place: false,
            },
        );
        let mut out = Vec::new();
        for f in &def.fields {
            if !is_ident(&f.ts) {
                continue;
            }
            match with_expr(&format!("__wf_obj.{}", f.ts), |e| self.cx.expr(e)) {
                Ok(x) => out.push((f.ts.clone(), self.cx.value(x))),
                Err(e) => {
                    self.cx.scopes.pop();
                    return Err(format!("the field `{}`: {e}", f.ts));
                }
            }
        }
        self.cx.scopes.pop();
        Ok(out)
    }

    /// `{ id, title: t }`: each name bound to the field of `value`.
    fn destructure(&mut self, names: &[(String, String)], value: Binding) -> Result<(), String> {
        self.cx.scopes.push(HashMap::new());
        self.cx.bind("__wf_obj", value);
        let mut got = Vec::new();
        for (field, local) in names {
            let x = with_expr(&format!("__wf_obj.{field}"), |e| self.cx.expr(e));
            match x {
                Ok(x) => got.push((local.clone(), self.cx.value(x))),
                Err(e) => {
                    self.cx.scopes.pop();
                    return Err(format!("the field `{field}`: {e}"));
                }
            }
        }
        self.cx.scopes.pop();
        for (local, x) in got {
            let n = format!("{local}_");
            self.line(&format!("let {n} = {};", x.code));
            self.cx.bind(
                &local,
                Binding {
                    code: n,
                    ty: x.ty,
                    place: false,
                },
            );
        }
        Ok(())
    }

    /// `{#snippet row(x: Item)}…{/snippet}` → a closure `row(r, x)`.
    fn snippet(&mut self, name: &str, params: &str, body: &Fragment, span: Span) {
        let mut tys = Vec::new();
        let mut binds = Vec::new();
        let world = self.cx.world;
        let local_names: HashMap<String, String> = self
            .cx
            .locals
            .keys()
            .map(|k| (k.trim_start_matches("local::").to_string(), k.clone()))
            .collect();
        for p in split_top(params, ',') {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            let Some((n, t)) = p.split_once(':') else {
                self.diags.push(err("WF601", format!("the type of the parameter `{p}` of the snippet `{name}` (write `{p}: Type`)"), span));
                return;
            };
            match ty_from_ts(t, &local_names, world, &HashMap::new()) {
                Ok(t) => {
                    tys.push(t.clone());
                    binds.push((n.trim().to_string(), t));
                }
                Err(e) => {
                    self.diags.push(err(
                        "WF601",
                        format!("a parameter of the snippet `{name}`: {e}"),
                        span,
                    ));
                    return;
                }
            }
        }
        let args: Vec<String> = binds
            .iter()
            .map(|(n, t)| format!(", {n}_: {}", rs_ty(t, world, &self.cx.locals)))
            .collect();
        self.line(&format!("let {name} = |r: &mut R{}| {{", args.join("")));
        self.depth += 1;
        self.cx.scopes.push(HashMap::new());
        for (n, t) in &binds {
            self.cx.bind(
                n,
                Binding {
                    code: format!("{n}_"),
                    ty: t.clone(),
                    place: false,
                },
            );
        }
        self.fragment(body);
        self.flush();
        self.cx.scopes.pop();
        self.depth -= 1;
        self.line("};");
        self.cx.bind(
            name,
            Binding {
                code: name.to_string(),
                ty: Ty::Snip(tys),
                place: false,
            },
        );
    }

    /// `{@render children()}` / `{@render row(x)}`.
    fn render_call(&mut self, code: &str, span: Span) {
        let res = with_expr(code, |e| {
            let Expression::CallExpression(c) = e.without_parentheses() else {
                return Err("{@render} takes a snippet call".to_string());
            };
            let Expression::Identifier(id) = &c.callee else {
                return Err("the form of {@render}".to_string());
            };
            let b = self
                .cx
                .lookup(id.name.as_str())
                .cloned()
                .ok_or_else(|| format!("the snippet `{}`", id.name))?;
            let params = match &b.ty {
                Ty::Snip(p) => p.clone(),
                Ty::Opt(inner) => match &**inner {
                    Ty::Snip(p) => p.clone(),
                    _ => return Err(format!("`{}` is not a snippet", id.name)),
                },
                _ => unreachable!(),
            };
            let mut args = Vec::new();
            for (i, p) in params.iter().enumerate() {
                let a = c
                    .arguments
                    .get(i)
                    .and_then(|a| a.as_expression())
                    .ok_or("too few arguments")?;
                let v = self.cx.expr(a)?;
                args.push(self.cx.coerce(v, p)?);
            }
            let extra: String = args.iter().map(|a| format!(", {a}")).collect();
            Ok(match b.ty {
                Ty::Opt(_) => format!("if let Some(__s) = {} {{ __s(r{extra}); }}", b.code),
                _ => format!("{}(r{extra});", b.code),
            })
        });
        match res {
            Ok(line) => self.line(&line),
            Err(e) => self.diags.push(err(
                "WF601",
                format!("cannot translate `{code}` to Rust: {e}"),
                span,
            )),
        }
    }

    fn element(&mut self, el: &Element) {
        if el.kind == ElementKind::Component {
            return self.component(el);
        }
        self.pending.push('<');
        self.pending.push_str(&el.name);
        // `value` of a <select>: `selected` on the options instead, once they are written.
        let select = el.name == "select";
        let mut chosen: Vec<(String, bool)> = Vec::new();
        let mut class_done = false;
        let folded = wingfold_ir::fold_class_directives(&el.attrs);
        for a in folded.as_deref().unwrap_or(&el.attrs) {
            match a {
                Attr::Static { name, value, .. } => {
                    let mut value = value.clone();
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = &self.scope {
                            value = Some(
                                format!("{} {sc}", value.unwrap_or_default())
                                    .trim()
                                    .to_string(),
                            );
                        }
                    }
                    let _ = write!(self.pending, " {name}");
                    if let Some(v) = value {
                        let _ = write!(
                            self.pending,
                            "=\"{}\"",
                            v.replace('&', "&amp;").replace('"', "&quot;")
                        );
                    }
                }
                Attr::Dynamic { name, .. } if name.len() > 2 && name.starts_with("on") => {}
                Attr::Bind { prop, .. } if prop == "this" => {}
                Attr::Dynamic { name, expr, .. }
                | Attr::Bind {
                    prop: name, expr, ..
                } => {
                    let Some(v) = self.expr(&expr.code, expr.span) else {
                        continue;
                    };
                    if select && name == "value" {
                        chosen.push((v.code, false));
                        continue;
                    }
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = self.scope.clone() {
                            self.line(&format!("r.class_attr(&{}, {});", v.code, str_lit(&sc)));
                            continue;
                        }
                    }
                    self.line(&format!("r.attr({}, &{});", str_lit(name), v.code));
                }
                Attr::Interpolated { name, parts, .. } => {
                    let mut code = String::from("{ let mut __s = String::new(); ");
                    for p in parts {
                        match p {
                            ValuePart::Text { data } => {
                                let _ = write!(code, "__s.push_str({}); ", str_lit(data));
                            }
                            ValuePart::Expr { expr } => {
                                let Some(v) = self.expr(&expr.code, expr.span) else {
                                    return;
                                };
                                let _ = write!(code, "rt::push_text(&mut __s, &{}); ", v.code);
                            }
                        }
                    }
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = &self.scope {
                            let _ = write!(code, "__s.push_str({}); ", str_lit(&format!(" {sc}")));
                        }
                    }
                    code.push_str("__s }");
                    if select && name == "value" {
                        chosen.push((code, false));
                        continue;
                    }
                    self.line(&format!("r.attr({}, &{code});", str_lit(name)));
                }
                Attr::Spread { expr, span } => {
                    // An object of a known type: its fields, in order, as attributes (as $.spread).
                    let Some(v) = self.expr(&expr.code, expr.span) else {
                        continue;
                    };
                    match self.fields_of(v) {
                        Ok(fields) => {
                            for (name, f) in fields {
                                if !matches!(f.ty, Ty::Snip(_)) {
                                    if select && name == "value" {
                                        chosen.push((f.code.clone(), true));
                                    }
                                    self.line(&format!("r.attr({}, &{});", str_lit(&name), f.code));
                                }
                            }
                        }
                        Err(e) => self.diags.push(err(
                            "WF601",
                            format!("{{...{}}}: {e}", expr.code),
                            *span,
                        )),
                    }
                }
            }
        }
        if !class_done {
            if let Some(sc) = &self.scope {
                let _ = write!(self.pending, " class=\"{sc}\"");
            }
        }
        self.pending.push('>');
        if VOID.contains(&el.name.as_str()) {
            return;
        }
        if let [Node::Expr { expr, .. }] = wingfold_ir::significant(&el.children.nodes).as_slice() {
            if let Some(v) = self.expr(&expr.code, expr.span) {
                self.line(&format!("r.text(&{});", v.code));
            }
            let _ = write!(self.pending, "</{}>", el.name);
            return;
        }
        if chosen.is_empty() {
            self.fragment(&el.children);
        } else {
            let start = self.cx.fresh();
            self.line(&format!("let {start} = r.out.len();"));
            self.fragment(&el.children);
            // The last one wins.
            for (v, spread) in chosen {
                self.line(&format!("r.select({start}, &{v}, {spread});"));
            }
        }
        let _ = write!(self.pending, "</{}>", el.name);
    }

    /// `<Card title={t}>…</Card>` → `card::render(&card::Props { … }, r)`
    fn component(&mut self, el: &Element) {
        let Some((module, sig)) = self.cx.comps.get(&el.name).cloned() else {
            self.diags.push(err(
                "WF601",
                format!("the component <{}> is not imported", el.name),
                el.span,
            ));
            return;
        };
        let mut given: HashMap<String, (Ex, Span)> = HashMap::new();
        for a in &el.attrs {
            match a {
                Attr::Static { name, value, span } => {
                    let v = match value {
                        Some(v) => Ex::val(format!("Cow::Borrowed({})", str_lit(v)), Ty::Str),
                        None => Ex::val("true", Ty::Bool),
                    };
                    given.insert(name.clone(), (v, *span));
                }
                Attr::Dynamic { name, expr, span }
                | Attr::Bind {
                    prop: name,
                    expr,
                    span,
                } => {
                    if let Some(v) = self.expr(&expr.code, expr.span) {
                        given.insert(name.clone(), (v, *span));
                    }
                }
                Attr::Interpolated { name, parts, span } => {
                    let mut code = String::from("{ let mut __s = String::new(); ");
                    for p in parts {
                        match p {
                            ValuePart::Text { data } => {
                                let _ = write!(code, "__s.push_str({}); ", str_lit(data));
                            }
                            ValuePart::Expr { expr } => {
                                let Some(v) = self.expr(&expr.code, expr.span) else {
                                    return;
                                };
                                let _ = write!(code, "rt::push_text(&mut __s, &{}); ", v.code);
                            }
                        }
                    }
                    code.push_str("Cow::<str>::Owned(__s) }");
                    given.insert(name.clone(), (Ex::val(code, Ty::Str), *span));
                }
                Attr::Spread { expr, span } => {
                    // An object of a known type: its fields give the props of the same names (later
                    // attributes win, as in JavaScript).
                    let Some(v) = self.expr(&expr.code, expr.span) else {
                        continue;
                    };
                    match self.fields_of(v) {
                        Ok(fields) => {
                            for (name, f) in fields {
                                if sig.props.iter().any(|p| p.name == name) {
                                    given.insert(name, (f, *span));
                                }
                            }
                        }
                        Err(e) => self.diags.push(err(
                            "WF601",
                            format!("{{...{}}}: {e}", expr.code),
                            *span,
                        )),
                    }
                }
            }
        }
        // Children: a closure that writes them.
        let has_children = !wingfold_ir::significant(&el.children.nodes).is_empty();
        if has_children {
            self.line("let __children = |r: &mut R| {");
            self.depth += 1;
            self.fragment(&el.children);
            self.flush();
            self.depth -= 1;
            self.line("};");
        }
        let mut fields = Vec::new();
        for p in &sig.props {
            let f = rust_ident(&p.name);
            if p.name == "children" && has_children {
                fields.push(format!(
                    "{f}: {}",
                    if p.optional {
                        "Some(&__children)"
                    } else {
                        "&__children"
                    }
                ));
                let _ = p.wrapped();
                continue;
            }
            match given.remove(&p.name) {
                Some((v, span)) => match self.cx.coerce(v, &p.ty) {
                    Ok(c) => fields.push(format!(
                        "{f}: {}",
                        if p.wrapped() { format!("Some({c})") } else { c }
                    )),
                    Err(e) => self.diags.push(err(
                        "WF601",
                        format!("{} of <{}>: {e}", p.name, el.name),
                        span,
                    )),
                },
                None if p.optional => fields.push(format!("{f}: None")),
                None => self.diags.push(err(
                    "WF601",
                    format!("<{}> lacks the required prop `{}`", el.name, p.name),
                    el.span,
                )),
            }
        }
        if let Some((name, (_, span))) = given.into_iter().next() {
            self.diags.push(err(
                "WF601",
                format!("<{}> has no prop `{name}`", el.name),
                span,
            ));
        }
        self.pending.push_str("<!--[-->");
        fields.push("__p: std::marker::PhantomData".into());
        self.line(&format!(
            "{module}::render(&{module}::Props {{ {} }}, r);",
            fields.join(", ")
        ));
        self.pending.push_str("<!--]--><!---->");
    }
}

/// `{ id, title: t }` → [("id", "id"), ("title", "t")]. Nested patterns, defaults and `...rest` are not taken.
fn destructured(pattern: &str) -> Result<Vec<(String, String)>, String> {
    let inner = pattern
        .trim()
        .strip_prefix('{')
        .and_then(|p| p.strip_suffix('}'))
        .ok_or("only object destructuring ({ a, b: c }) is supported")?;
    let mut out = Vec::new();
    for part in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (field, local) = match part.split_once(':') {
            Some((f, l)) => (f.trim(), l.trim()),
            None => (part, part),
        };
        if !is_ident(field) || !is_ident(local) {
            return Err(format!(
                "`{part}` (nested patterns, defaults and ...rest are not supported)"
            ));
        }
        out.push((field.to_string(), local.to_string()));
    }
    Ok(out)
}

/// The locales `toLocaleDateString` and the like format on the server (rt::JsDate::to_locale).
fn rt_locales() -> &'static [&'static str] {
    &[
        "ja", "ja-JP", "en", "en-US", "en-GB", "de", "de-DE", "fr", "fr-FR", "es", "es-ES", "it",
        "it-IT", "pt-BR", "ko", "ko-KR", "zh", "zh-CN", "zh-TW",
    ]
}

fn is_ident(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        && !s.chars().next().unwrap().is_ascii_digit()
}

/// `Props { … }` from JSON (for tests and tools): numbers, strings, booleans, null, arrays of them.
pub fn props_literal(sig: &Signature, json: &serde_json::Value) -> Result<String, String> {
    fn lit(t: &Ty, v: &serde_json::Value) -> Result<String, String> {
        use serde_json::Value as V;
        Ok(match (t, v) {
            (Ty::Num, V::Number(n)) => num_lit(n.as_f64().unwrap_or(f64::NAN)),
            (Ty::Int, V::Number(n)) => format!("{}i32", n.as_i64().unwrap_or(0)),
            (Ty::Bool, V::Bool(b)) => b.to_string(),
            (Ty::Str, V::String(s)) => format!("Cow::Borrowed({s:?})"),
            (Ty::Opt(_), V::Null) => "None".into(),
            (Ty::Opt(inner), v) => format!("Some({})", lit(inner, v)?),
            (Ty::Arr(el), V::Array(xs)) => {
                let items: Result<Vec<String>, String> = xs.iter().map(|x| lit(el, x)).collect();
                format!("vec![{}]", items?.join(", "))
            }
            (Ty::Map(_), V::Object(_)) => format!("&wingfold_server::serde_json::from_value(wingfold_server::serde_json::json!({v})).unwrap()"),
            (t, v) => return Err(format!("{v} for {t:?}")),
        })
    }
    let mut fields = Vec::new();
    for p in &sig.props {
        let v = json.get(&p.name);
        let code = match v {
            None if p.optional => "None".into(),
            None => return Err(format!("the prop {} is missing", p.name)),
            Some(v) if p.wrapped() => format!("Some({})", lit(&p.ty, v)?),
            Some(v) => lit(&p.ty, v)?,
        };
        fields.push(format!("{}: {code}", rust_ident(&p.name)));
    }
    fields.push("__p: std::marker::PhantomData".into());
    Ok(format!("Props {{ {} }}", fields.join(", ")))
}

#[cfg(test)]
mod tests;
