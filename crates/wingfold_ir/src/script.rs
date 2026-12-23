//! Analysis of `<script>` and `<script host>`.

use std::collections::BTreeMap;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use wingfold_syntax::{Script, Span};

use crate::expr::{refs_of_expression, refs_of_function, Refs};
use crate::ir::*;

/// A declaration found in `<script>`, before names are resolved to ids.
pub struct PendingSignal {
    pub name: String,
    pub kind: SignalKind,
    pub ty: ValType,
    pub expr: String,
    pub refs: Refs,
    pub span: Span,
}

pub struct PendingFunction {
    pub name: String,
    pub refs: Refs,
    pub is_async: bool,
    pub span: Span,
}

/// A top-level statement (`$effect(() => …)`, `$context.set(…)`, …): always JS.
pub struct PendingEffect {
    pub refs: Refs,
    pub span: Span,
}

#[derive(Default)]
pub struct MainScript {
    pub signals: Vec<PendingSignal>,
    pub functions: Vec<PendingFunction>,
    pub effects: Vec<PendingEffect>,
    /// local name → module specifier
    pub imports: BTreeMap<String, String>,
}

/// WF106 (a component's `<script>` only: a `.wf.ts` module exports).
pub fn check_component_exports(script: &Script, diags: &mut Vec<Diagnostic>) {
    if script.content.contains("export") {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, &script.content, SourceType::ts().with_module(true)).parse();
        crate::names::check_exports(&ret.program, script.content_span.start, diags);
    }
}

pub struct HostFunction {
    pub name: String,
    pub refs: Refs,
    pub is_async: bool,
    pub span: Span,
}

#[derive(Default)]
pub struct HostScript {
    pub exports: Vec<String>,
    pub functions: Vec<HostFunction>,
}

fn abs(script: &Script, s: oxc_span::Span) -> Span {
    let base = script.content_span.start;
    Span {
        start: base + s.start,
        end: base + s.end,
    }
}

fn text(script: &Script, s: oxc_span::Span) -> &str {
    &script.content[s.start as usize..s.end as usize]
}

fn parse_program<'a>(
    alloc: &'a Allocator,
    script: &'a Script,
    diags: &mut Vec<Diagnostic>,
) -> Option<Program<'a>> {
    let ret = Parser::new(alloc, &script.content, SourceType::ts().with_module(true)).parse();
    if ret.diagnostics.has_errors() {
        for d in ret.diagnostics.errors() {
            let span = d
                .labels
                .first()
                .map(|l| Span {
                    start: script.content_span.start + l.offset(),
                    end: script.content_span.start + (l.offset() + l.len()),
                })
                .unwrap_or(script.content_span);
            diags.push(Diagnostic::error(
                "WF002",
                format!("syntax error in the script: {d}"),
                span,
            ));
        }
    }
    if ret.fatal_error {
        None
    } else {
        Some(ret.program)
    }
}

/// Maps a TypeScript type, as written, to a WASM value type.
pub fn val_type_from_ts(ts: &str) -> ValType {
    let t = ts.trim();
    if let Some(inner) = t.strip_suffix("[]") {
        return ValType::Array {
            elem: Box::new(val_type_from_ts(inner)),
        };
    }
    if let Some(inner) = t.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')) {
        return ValType::Array {
            elem: Box::new(val_type_from_ts(inner)),
        };
    }
    match t {
        "i32" => return ValType::I32,
        "f64" | "number" => return ValType::F64,
        "boolean" => return ValType::Bool,
        "string" => return ValType::Str,
        _ => {}
    }
    // A union of string literals: `"all" | "done"`.
    let parts: Vec<&str> = t.split('|').map(str::trim).collect();
    if parts.iter().all(|p| {
        (p.starts_with('"') && p.ends_with('"')) || (p.starts_with('\'') && p.ends_with('\''))
    }) {
        return ValType::Str;
    }
    const JS_TYPES: &[&str] = &[
        "Map",
        "Set",
        "Promise",
        "Date",
        "RegExp",
        "Function",
        "Element",
        "HTMLElement",
        "Node",
        "Event",
        "Response",
    ];
    let head = t.split('<').next().unwrap_or(t);
    let is_ident = !head.is_empty()
        && head
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.');
    if is_ident
        && head.as_bytes()[0].is_ascii_uppercase()
        && !JS_TYPES.contains(&head)
        && !t.contains('<')
    {
        return ValType::Struct {
            name: head.to_string(),
        };
    }
    ValType::Unknown { ts: t.to_string() }
}

fn infer_type(e: Option<&Expression>) -> ValType {
    match e {
        Some(Expression::NumericLiteral(_)) => ValType::F64,
        Some(Expression::StringLiteral(_)) | Some(Expression::TemplateLiteral(_)) => ValType::Str,
        Some(Expression::BooleanLiteral(_)) => ValType::Bool,
        Some(Expression::ArrayExpression(_)) => ValType::Array {
            elem: Box::new(ValType::Unknown { ts: "?".into() }),
        },
        _ => ValType::Unknown { ts: "?".into() },
    }
}

enum Rune {
    State,
    Derived,
    DerivedHeavy,
    Props,
}

fn rune_of(call: &CallExpression) -> Option<Rune> {
    match &call.callee {
        Expression::Identifier(id) => match id.name.as_str() {
            "$state" => Some(Rune::State),
            "$derived" => Some(Rune::Derived),
            "$props" => Some(Rune::Props),
            _ => None,
        },
        Expression::StaticMemberExpression(m) => match (&m.object, m.property.name.as_str()) {
            (Expression::Identifier(id), "heavy") if id.name == "$derived" => {
                Some(Rune::DerivedHeavy)
            }
            _ => None,
        },
        _ => None,
    }
}

pub fn analyze_main(script: &Script, diags: &mut Vec<Diagnostic>) -> MainScript {
    let alloc = Allocator::default();
    let mut out = MainScript::default();
    let Some(program) = parse_program(&alloc, script, diags) else {
        return out;
    };

    crate::names::check_program(&program, script.content_span.start, diags);
    let mut places = RunePlaces::default();
    places.visit_program(&program);
    for (name, span) in places.bad {
        diags.push(
            Diagnostic::error("WF104", format!("take {name} in a single variable"), abs(script, span)).with_help(
                format!("write `let x = {name}(…)`; to hand the value out of a function, use a getter: `{{ get x() {{ return x }} }}`"),
            ),
        );
    }

    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(d) => {
                for spec in d.specifiers.iter().flatten() {
                    out.imports.insert(
                        spec.local().name.to_string(),
                        d.source.value.as_str().unwrap_or_default().to_string(),
                    );
                }
            }
            Statement::VariableDeclaration(v) => main_var(script, v, &mut out, diags),
            Statement::FunctionDeclaration(f) => main_fn(script, f, &mut out),
            // `$effect(…)`, `$context.set(…)` and any other statement: JS that may read state.
            Statement::ExpressionStatement(e) => out.effects.push(PendingEffect {
                refs: refs_of_expression(&e.expression),
                span: abs(script, e.span),
            }),
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(v) => main_var(script, v, &mut out, diags),
                Declaration::FunctionDeclaration(f) => main_fn(script, f, &mut out),
                _ => {}
            },
            _ => {}
        }
    }
    out
}

fn main_fn(script: &Script, f: &Function, out: &mut MainScript) {
    if let Some(id) = &f.id {
        out.functions.push(PendingFunction {
            name: id.name.to_string(),
            refs: refs_of_function(f),
            is_async: f.r#async,
            span: abs(script, f.span),
        });
    }
}

fn main_var(
    script: &Script,
    v: &VariableDeclaration,
    out: &mut MainScript,
    diags: &mut Vec<Diagnostic>,
) {
    for d in &v.declarations {
        let declared_ty = d
            .type_annotation
            .as_ref()
            .map(|t| text(script, t.type_annotation.span()).to_string());
        let Some(init) = &d.init else { continue };
        let init = init.without_parentheses();

        // Plain functions: `const f = () => …` / `const f = function () {…}`
        if let BindingPattern::BindingIdentifier(id) = &d.id {
            match init {
                Expression::ArrowFunctionExpression(a) => {
                    out.functions.push(PendingFunction {
                        name: id.name.to_string(),
                        refs: refs_of_expression(init),
                        is_async: a.r#async,
                        span: abs(script, d.span),
                    });
                    continue;
                }
                Expression::FunctionExpression(f) => {
                    out.functions.push(PendingFunction {
                        name: id.name.to_string(),
                        refs: refs_of_function(f),
                        is_async: f.r#async,
                        span: abs(script, d.span),
                    });
                    continue;
                }
                _ => {}
            }
        }

        let Expression::CallExpression(call) = init else {
            continue;
        };
        let Some(rune) = rune_of(call) else { continue };
        let arg = call.arguments.first().and_then(|a| a.as_expression());
        let type_arg = call
            .type_arguments
            .as_ref()
            .and_then(|t| t.params.first())
            .map(|t| text(script, t.span()).to_string());

        match rune {
            Rune::Props => {
                let BindingPattern::ObjectPattern(obj) = &d.id else {
                    diags.push(Diagnostic::error(
                        "WF103",
                        "take $props() by destructuring, like `let { a, b } = $props()`",
                        abs(script, d.span),
                    ));
                    continue;
                };
                let prop_types = declared_ty
                    .as_deref()
                    .map(prop_types_from_literal)
                    .unwrap_or_default();
                for p in &obj.properties {
                    let Some(name) = p
                        .key
                        .static_name()
                        .and_then(|n| n.as_str().map(str::to_string))
                    else {
                        continue;
                    };
                    let ty = prop_types
                        .get(name.as_str())
                        .map(|t| val_type_from_ts(t))
                        .unwrap_or(ValType::Unknown { ts: "?".into() });
                    out.signals.push(PendingSignal {
                        name,
                        kind: SignalKind::Prop,
                        ty,
                        expr: String::new(),
                        refs: Refs::default(),
                        span: abs(script, p.span),
                    });
                }
            }
            Rune::State | Rune::Derived | Rune::DerivedHeavy => {
                // Anything else was reported above (`RunePlaces`).
                let BindingPattern::BindingIdentifier(id) = &d.id else {
                    continue;
                };
                let kind = match rune {
                    Rune::State => SignalKind::State,
                    Rune::Derived => SignalKind::Derived,
                    _ => SignalKind::DerivedHeavy,
                };
                let ty = match (type_arg.or(declared_ty), &kind) {
                    (Some(ts), _) => val_type_from_ts(&ts),
                    (None, SignalKind::State) => infer_type(arg),
                    // Derived types come from TS inference; the type checker backend fills these in.
                    (None, _) => ValType::Unknown { ts: "?".into() },
                };
                let ty = if matches!(ty, ValType::Unknown { ref ts } if ts == "number") {
                    ValType::F64
                } else {
                    ty
                };
                out.signals.push(PendingSignal {
                    name: id.name.to_string(),
                    kind,
                    ty,
                    expr: arg
                        .map(|a| text(script, a.span()).to_string())
                        .unwrap_or_else(|| "undefined".into()),
                    refs: arg.map(refs_of_expression).unwrap_or_default(),
                    span: abs(script, d.span),
                });
            }
        }
    }
}

/// `{ a: i32; b: string }` → {a: "i32", b: "string"} (top-level members only).
fn prop_types_from_literal(ts: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let t = ts.trim();
    let Some(body) = t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        return out;
    };
    let mut depth = 0i32;
    let mut cur = String::new();
    let mut members = Vec::new();
    for c in body.chars() {
        match c {
            '{' | '(' | '[' | '<' => depth += 1,
            '}' | ')' | ']' | '>' => depth -= 1,
            ';' | ',' | '\n' if depth == 0 => {
                members.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    members.push(cur);
    for m in members {
        if let Some((k, v)) = m.split_once(':') {
            let k = k.trim().trim_end_matches('?').trim();
            if !k.is_empty() {
                out.insert(k.to_string(), v.trim().to_string());
            }
        }
    }
    out
}

// ------------------------------------------------------------------ host

/// `$state` / `$derived` anywhere but as the value of a variable: nothing could read or write it as one.
#[derive(Default)]
struct RunePlaces {
    ok: Vec<oxc_span::Span>,
    bad: Vec<(&'static str, oxc_span::Span)>,
}

impl<'a> Visit<'a> for RunePlaces {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(_), Some(Expression::CallExpression(c))) =
            (&it.id, it.init.as_ref().map(|e| e.without_parentheses()))
        {
            self.ok.push(c.span);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let name = match rune_of(it) {
            Some(Rune::State) => Some("$state"),
            Some(Rune::Derived) => Some("$derived"),
            Some(Rune::DerivedHeavy) => Some("$derived.heavy"),
            _ => None,
        };
        if let Some(name) = name.filter(|_| !self.ok.contains(&it.span)) {
            self.bad.push((name, it.span));
        }
        walk::walk_call_expression(self, it);
    }
}

struct RuneFinder {
    found: Vec<(String, oxc_span::Span)>,
}

impl<'a> Visit<'a> for RuneFinder {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(r) = rune_of(it) {
            let name = match r {
                Rune::State => "$state",
                Rune::Derived => "$derived",
                Rune::DerivedHeavy => "$derived.heavy",
                Rune::Props => "$props",
            };
            self.found.push((name.to_string(), it.span));
        }
        walk::walk_call_expression(self, it);
    }
}

pub fn analyze_host(script: &Script, diags: &mut Vec<Diagnostic>) -> HostScript {
    let alloc = Allocator::default();
    let mut out = HostScript::default();
    let Some(program) = parse_program(&alloc, script, diags) else {
        return out;
    };

    crate::names::check_program(&program, script.content_span.start, diags);

    // WF101: reactive declarations are not allowed in host code, because a
    // JS node in the middle of the dependency graph splits every update.
    let mut finder = RuneFinder { found: Vec::new() };
    finder.visit_program(&program);
    for (name, span) in finder.found {
        diags.push(
            Diagnostic::error("WF101", format!("{name} cannot be used in <script host>"), abs(script, span))
                .with_help("write reactive values in <script>; from host, you can only read them and ask for updates"),
        );
    }

    let push_fn = |name: String,
                   refs: Refs,
                   is_async: bool,
                   span: Span,
                   exported: bool,
                   out: &mut HostScript| {
        if exported {
            out.exports.push(name.clone());
        }
        out.functions.push(HostFunction {
            name,
            refs,
            is_async,
            span,
        });
    };

    for stmt in &program.body {
        if let Statement::ExportDefaultDeclaration(d) = stmt {
            diags.push(
                Diagnostic::error(
                    "WF106",
                    "the default export of a .wf file is the component",
                    abs(script, d.span),
                )
                .with_help("export it under a name"),
            );
        }
        let (decl, exported) = match stmt {
            Statement::ExportDeclaration(e) => (Some(&e.declaration), true),
            _ => (stmt.as_declaration(), false),
        };
        match decl {
            Some(Declaration::FunctionDeclaration(f)) => {
                if let Some(id) = &f.id {
                    push_fn(
                        id.name.to_string(),
                        refs_of_function(f),
                        f.r#async,
                        abs(script, f.span),
                        exported,
                        &mut out,
                    );
                }
            }
            Some(Declaration::VariableDeclaration(v)) => {
                for d in &v.declarations {
                    let BindingPattern::BindingIdentifier(id) = &d.id else {
                        continue;
                    };
                    match d.init.as_ref().map(|e| e.without_parentheses()) {
                        Some(e @ Expression::ArrowFunctionExpression(a)) => push_fn(
                            id.name.to_string(),
                            refs_of_expression(e),
                            a.r#async,
                            abs(script, d.span),
                            exported,
                            &mut out,
                        ),
                        Some(Expression::FunctionExpression(f)) => push_fn(
                            id.name.to_string(),
                            refs_of_function(f),
                            f.r#async,
                            abs(script, d.span),
                            exported,
                            &mut out,
                        ),
                        _ if exported => out.exports.push(id.name.to_string()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wingfold_syntax::ScriptKind;

    fn script(src: &str, kind: ScriptKind) -> Script {
        Script {
            kind,
            lang: "ts".into(),
            engine: None,
            ssr: None,
            worker: false,
            content: src.into(),
            content_span: Span {
                start: 0,
                end: src.len() as u32,
            },
            span: Span::default(),
        }
    }

    #[test]
    fn val_types() {
        assert_eq!(val_type_from_ts("i32"), ValType::I32);
        assert_eq!(val_type_from_ts("number"), ValType::F64);
        assert_eq!(val_type_from_ts("\"all\" | \"done\""), ValType::Str);
        assert_eq!(
            val_type_from_ts("Todo[]"),
            ValType::Array {
                elem: Box::new(ValType::Struct {
                    name: "Todo".into()
                })
            }
        );
        assert!(matches!(
            val_type_from_ts("Map<string, i32>"),
            ValType::Unknown { .. }
        ));
    }

    #[test]
    fn runes_props_and_functions() {
        let mut d = Vec::new();
        let m = analyze_main(
            &script(
                r#"import { fmt } from "date-fns";
let { items, title }: { items: Todo[]; title: string } = $props()
let count = $state<i32>(0)
let q = $state("")
let total = $derived(count * 2)
let big = $derived.heavy(items.filter(t => t.title.includes(q)))
function inc() { count++ }
const reset = () => { q = "" }"#,
                ScriptKind::Main,
            ),
            &mut d,
        );
        assert!(d.is_empty(), "{d:?}");
        let names: Vec<_> = m
            .signals
            .iter()
            .map(|s| (s.name.as_str(), s.kind))
            .collect();
        assert_eq!(
            names,
            [
                ("items", SignalKind::Prop),
                ("title", SignalKind::Prop),
                ("count", SignalKind::State),
                ("q", SignalKind::State),
                ("total", SignalKind::Derived),
                ("big", SignalKind::DerivedHeavy)
            ]
        );
        assert_eq!(
            m.signals[0].ty,
            ValType::Array {
                elem: Box::new(ValType::Struct {
                    name: "Todo".into()
                })
            }
        );
        assert_eq!(m.signals[2].ty, ValType::I32);
        assert_eq!(m.signals[3].ty, ValType::Str);
        assert!(m.signals[5].refs.reads.contains("q"));
        assert_eq!(m.functions.len(), 2);
        assert!(m.functions[0].refs.writes.contains("count"));
        assert_eq!(m.imports.get("fmt").map(String::as_str), Some("date-fns"));
    }

    #[test]
    fn host_forbids_runes() {
        let mut d = Vec::new();
        let h = analyze_host(
            &script(
                "export const x = $state(0)\nexport async function load() { return fetch('/') }",
                ScriptKind::Host,
            ),
            &mut d,
        );
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].code, "WF101");
        assert_eq!(h.exports, ["x", "load"]);
    }
}
