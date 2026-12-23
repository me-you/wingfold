//! TypeScript expression analysis on top of oxc: which names an expression
//! reads and writes, and whether anything in it forces it to run as JS.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// Globals that only exist on the JS side.
pub const JS_ONLY_GLOBALS: &[&str] = &[
    "fetch",
    "window",
    "document",
    "navigator",
    "location",
    "history",
    "localStorage",
    "sessionStorage",
    "indexedDB",
    "Date",
    "Intl",
    "JSON",
    "console",
    "alert",
    "confirm",
    "prompt",
    "setTimeout",
    "setInterval",
    "clearTimeout",
    "clearInterval",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "queueMicrotask",
    "structuredClone",
    "crypto",
    "performance",
    "Promise",
    "WebSocket",
    "Worker",
    "URL",
    "URLSearchParams",
    "Blob",
    "File",
    "FormData",
    "Headers",
    "Request",
    "Response",
    "globalThis",
    "eval",
    "Function",
    "Reflect",
    "Proxy",
    "Symbol",
    "WeakMap",
    "WeakSet",
    "WeakRef",
    "Map",
    "Set",
];

/// Array/collection methods that mutate their receiver.
const MUTATING_METHODS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "set",
    "delete",
    "clear",
    "add",
];

#[derive(Debug, Default, Clone)]
pub struct Refs {
    /// Free identifiers read (bindings declared inside the expression removed).
    pub reads: BTreeSet<String>,
    /// Root identifiers assigned or mutated.
    pub writes: BTreeSet<String>,
    pub has_await: bool,
    pub has_regex: bool,
}

impl Refs {
    /// Reasons this code cannot run in WASM, judged from syntax and globals.
    /// `is_js_name` answers for names from the surrounding file (host exports,
    /// npm imports) and returns a reason when the name is JS-only.
    pub fn js_reasons(&self, is_js_name: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut reasons = Vec::new();
        if self.has_await {
            reasons.push("it uses await".to_string());
        }
        if self.has_regex {
            reasons.push("it uses a regular expression".to_string());
        }
        for name in &self.reads {
            if let Some(r) = is_js_name(name) {
                reasons.push(r);
            } else if JS_ONLY_GLOBALS.contains(&name.as_str()) {
                reasons.push(format!("it uses the JS API `{name}`"));
            }
        }
        reasons
    }
}

#[derive(Default)]
struct Collector {
    reads: BTreeSet<String>,
    writes: BTreeSet<String>,
    declared: BTreeSet<String>,
    has_await: bool,
    has_regex: bool,
    /// Names that hold elements of a list (see [`Aliases`]): writes through them write the list.
    aliases: Aliases,
}

/// Names bound to elements of a list, so a write through them is a write of the list:
/// `list.forEach(t => { t.done = true })`, `for (const t of list) t.done = true`,
/// `const t = list.find(…); t.done = true`.
#[derive(Default, Clone)]
pub struct Aliases(pub std::collections::HashMap<String, String>);

/// Methods whose callback's first parameter is an element of the receiver.
pub const ELEMENT_CALLBACK_METHODS: &[&str] = &[
    "forEach",
    "map",
    "filter",
    "find",
    "findLast",
    "findIndex",
    "findLastIndex",
    "some",
    "every",
    "flatMap",
];
/// Methods whose callback's second parameter is an element (the first is the accumulator).
pub const ELEMENT_CALLBACK_METHODS_2: &[&str] = &["reduce", "reduceRight"];
/// Methods that return an element of the receiver, or a new array of its elements.
pub const ELEMENT_RETURNING_METHODS: &[&str] = &[
    "find",
    "findLast",
    "at",
    "filter",
    "slice",
    "toSorted",
    "toReversed",
];

impl Aliases {
    /// The list a root name stands for (itself when not an alias).
    pub fn resolve(&self, name: &str) -> String {
        let mut n = name.to_string();
        for _ in 0..16 {
            match self.0.get(&n) {
                Some(r) if *r != n => n = r.clone(),
                _ => break,
            }
        }
        n
    }

    /// The list `e` takes elements from: `list[i]`, `list.find(…)`, `list.filter(…)`, `alias.x`, …
    pub fn source(&self, e: &Expression) -> Option<String> {
        let e = e.get_inner_expression();
        if let Expression::CallExpression(c) = e {
            let m = c.callee.as_member_expression()?;
            let name = m.static_property_name()?;
            if ELEMENT_RETURNING_METHODS.contains(&name.as_str()?) {
                return root_ident(m.object()).map(|r| self.resolve(&r));
            }
            return None;
        }
        // Only through a member (`list[i]`, `obj.items`): `const n = count` copies a value.
        e.as_member_expression()?;
        root_ident(e).map(|r| self.resolve(&r))
    }
}

/// The name of parameter `nth` of an arrow or function expression (a plain identifier only).
pub fn param_name(f: &Expression, nth: usize) -> Option<String> {
    let params = match f.get_inner_expression() {
        Expression::ArrowFunctionExpression(a) => &a.params,
        Expression::FunctionExpression(f) => &f.params,
        _ => return None,
    };
    match &params.items.get(nth)?.pattern {
        BindingPattern::BindingIdentifier(id) => Some(id.name.to_string()),
        _ => None,
    }
}

/// Which parameter of a `method` callback is the element: 0, 1 (reduce), or none.
pub fn element_param_index(method: &str) -> Option<usize> {
    if ELEMENT_CALLBACK_METHODS.contains(&method) {
        Some(0)
    } else if ELEMENT_CALLBACK_METHODS_2.contains(&method) {
        Some(1)
    } else {
        None
    }
}

impl Collector {
    /// A write to `root`; through an alias (`t.done = …`, not `t = …`) it writes the list.
    fn write(&mut self, root: String, through_member: bool) {
        if through_member {
            let list = self.aliases.resolve(&root);
            if list != root {
                self.writes.insert(list);
            }
        }
        self.writes.insert(root);
    }

    fn finish(mut self) -> Refs {
        for d in &self.declared {
            self.reads.remove(d);
        }
        Refs {
            reads: self.reads,
            writes: self.writes,
            has_await: self.has_await,
            has_regex: self.has_regex,
        }
    }
}

/// Root identifier of `a`, `a.b`, `a[0].c`, …
pub fn root_ident(mut e: &Expression) -> Option<String> {
    loop {
        if let Expression::Identifier(id) = e {
            return Some(id.name.to_string());
        }
        {
            let m = e.as_member_expression()?;
            e = m.object()
        }
    }
}

fn simple_target_root(t: &SimpleAssignmentTarget) -> Option<String> {
    match t {
        SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
        _ => t
            .as_member_expression()
            .and_then(|m| root_ident(m.object())),
    }
}

impl<'a> Visit<'a> for Collector {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.reads.insert(it.name.to_string());
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.declared.insert(it.name.to_string());
    }

    fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
        self.has_await = true;
        walk::walk_await_expression(self, it);
    }

    fn visit_reg_exp_literal(&mut self, _it: &RegExpLiteral<'a>) {
        self.has_regex = true;
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if let Some(n) = simple_target_root(&it.argument) {
            self.write(
                n,
                !matches!(
                    it.argument,
                    SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
                ),
            );
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let Some(t) = it.left.as_simple_assignment_target() {
            if let Some(n) = simple_target_root(t) {
                self.write(
                    n,
                    !matches!(t, SimpleAssignmentTarget::AssignmentTargetIdentifier(_)),
                );
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init) {
            if let Some(list) = self.aliases.source(init) {
                self.aliases.0.insert(id.name.to_string(), list);
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(d) = &it.left {
            if let Some(BindingPattern::BindingIdentifier(id)) =
                d.declarations.first().map(|d| &d.id)
            {
                if let Some(list) = root_ident(&it.right).map(|r| self.aliases.resolve(&r)) {
                    self.aliases.0.insert(id.name.to_string(), list);
                }
            }
        }
        walk::walk_for_of_statement(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(m) = it.callee.as_member_expression() {
            if let Some(prop) = m.static_property_name() {
                let p = prop.as_str().unwrap_or("");
                if MUTATING_METHODS.contains(&p) {
                    if let Some(root) = root_ident(m.object()) {
                        self.write(root, true);
                    }
                }
                // The callback's element parameter stands for the list's elements.
                if let (Some(nth), Some(root)) = (element_param_index(p), root_ident(m.object())) {
                    let list = self.aliases.resolve(&root);
                    if let Some(name) = it
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .and_then(|f| param_name(f, nth))
                    {
                        self.aliases.0.insert(name, list);
                    }
                }
            }
        }
        walk::walk_call_expression(self, it);
    }
}

/// Collects references from an already-parsed expression.
pub fn refs_of_expression(e: &Expression) -> Refs {
    let mut c = Collector::default();
    c.visit_expression(e);
    c.finish()
}

/// Collects references from a function body (parameters count as declared).
pub fn refs_of_function(f: &Function) -> Refs {
    let mut c = Collector::default();
    c.visit_function(f, oxc_syntax::scope::ScopeFlags::Function);
    c.finish()
}

/// Parses `code` as a standalone TS expression and collects references.
pub fn analyze_expr_code(code: &str) -> Result<Refs, String> {
    let alloc = Allocator::default();
    match Parser::new(&alloc, code, SourceType::ts()).parse_expression() {
        Ok(e) => Ok(refs_of_expression(&e)),
        Err(diags) => Err(diags
            .errors()
            .next()
            .map(|d| d.to_string())
            .unwrap_or_else(|| "the expression cannot be analyzed".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_writes_and_locals() {
        let r = analyze_expr_code("() => { count++; todos.push(x); total = a + b }").unwrap();
        assert!(
            r.writes.contains("count") && r.writes.contains("todos") && r.writes.contains("total")
        );
        assert!(r.reads.contains("a") && r.reads.contains("x"));

        let r = analyze_expr_code("items.filter(t => t.done)").unwrap();
        assert!(r.reads.contains("items"));
        assert!(!r.reads.contains("t"), "arrow parameter is local");
    }

    #[test]
    fn js_only_detection() {
        let r = analyze_expr_code("Date.now() + n").unwrap();
        assert_eq!(r.js_reasons(|_| None).len(), 1);
        let r = analyze_expr_code("async () => await load()").unwrap();
        assert!(r.has_await);
        let r = analyze_expr_code("s.replace(/a/g, '')").unwrap();
        assert!(r.has_regex);
        let r = analyze_expr_code("a * b + Math.max(c, 1)").unwrap();
        assert!(r.js_reasons(|_| None).is_empty());
    }
}
