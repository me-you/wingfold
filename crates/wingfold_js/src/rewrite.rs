//! Source-to-source rewriting of TypeScript that touches signals.
//!
//! ```text
//! count            → $.get(count)
//! count = v        → $.set(count, v)
//! count += v       → $.set(count, $.get(count) + (v))
//! count++          → $.update(count, 1)
//! todos.push(x)    → $.mutate(todos, ($v) => $v.push(x))
//! $state(0)        → $.state(0)
//! $derived(e)      → $.derived(() => (e))
//! let { a } = $props()  → const a = $.prop($$props, "a")
//! ```
//!
//! Edits are collected with oxc and applied to the original text, so the
//! user's formatting and types survive; types are stripped afterwards.

use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::operator::{AssignmentOperator, UpdateOperator};

use crate::heavy::{job_of, HeavyJob};
use crate::map;

/// Each `$derived.heavy(…)`: its job, or why a worker cannot run it.
pub type HeavyJobs = Vec<Result<HeavyJob, String>>;
/// The code, the imports, the errors and the jobs.
type Applied = (String, Vec<String>, Vec<String>, HeavyJobs);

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

#[derive(Debug)]
struct Edit {
    pos: u32,
    end: u32,
    text: String,
    /// 0 = suffix (closes the expression ending here), 1 = prefix, 2 = replace
    class: u8,
    seq: u32,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A template expression.
    #[default]
    Expr,
    /// A component `<script>`: runes are lowered, imports are lifted out.
    ComponentScript,
    /// A `.wf.ts` module or `<script host>`: runes lowered (module only), imports kept in place.
    Module,
}

/// Names the WASM backend took over (component script only).
#[derive(Default)]
pub struct WasmHooks {
    /// signal name → slot index: the declaration becomes `$engine.wasm_slot($i, k)`.
    pub slots: HashMap<String, u32>,
    /// function name → (handler index, parameter type codes): the body
    /// becomes `$engine.wasm_call($i, h, …args)`.
    pub fns: HashMap<String, (u32, Vec<u8>)>,
    /// Slots only WASM touches: declared without a JS proxy.
    pub unread: HashSet<String>,
}

pub struct Rewriter<'n> {
    names: &'n HashSet<String>,
    wasm: Option<&'n WasmHooks>,
    mode: Mode,
    edits: Vec<Edit>,
    skip: HashSet<u32>,
    seq: u32,
    /// Lifted import statements (ComponentScript mode).
    pub imports: Vec<String>,
    src: &'n str,
    pub errors: Vec<String>,
    /// Names holding elements of a tracked list (`t` in `list.forEach(t => …)`).
    aliases: wingfold_ir::expr::Aliases,
    /// Each `$derived.heavy(…)` in order: what a worker would run (see `heavy.rs`), or why it can't.
    pub heavy: HeavyJobs,
    /// The variable being declared (names the `$derived.heavy` in messages).
    decl: Option<String>,
    /// Record `$derived.heavy` jobs (component scripts and `.wf.ts` modules, not `<script host>`).
    heavy_on: bool,
    opts: RewriteOpts,
    /// Names declared inside functions and blocks, innermost last: whether each holds a signal.
    scopes: Vec<HashMap<String, bool>>,
}

#[derive(Default, Clone, Copy)]
pub struct RewriteOpts {
    /// Mark where each piece comes from (`map.rs`): the code starts at this byte of the source.
    pub base: Option<u32>,
    /// Imports stay as written (`./Card.wf`), for bundlers that compile `.wf` files themselves.
    pub keep_imports: bool,
}

pub fn rewrite_import_source(spec: &str) -> Option<String> {
    if let Some(base) = spec.strip_suffix(".wf.ts") {
        Some(format!("{base}.js"))
    } else if let Some(base) = spec.strip_suffix(".wf") {
        Some(format!("{base}.js"))
    } else if spec.starts_with('.') && (spec.ends_with(".tsx") || spec.ends_with(".jsx")) {
        // React components of the app (islands): built next to it as .js.
        Some(format!("{}.js", &spec[..spec.len() - 4]))
    } else if spec.starts_with('.') {
        // Relative TypeScript files are built next to it as .js.
        spec.strip_suffix(".ts")
            .filter(|b| !b.ends_with(".d"))
            .map(|base| format!("{base}.js"))
    } else {
        None
    }
}

impl<'n> Rewriter<'n> {
    fn new(src: &'n str, names: &'n HashSet<String>, mode: Mode) -> Self {
        Self {
            names,
            wasm: None,
            mode,
            edits: Vec::new(),
            skip: HashSet::new(),
            seq: 0,
            imports: Vec::new(),
            src,
            errors: Vec::new(),
            aliases: Default::default(),
            heavy: Vec::new(),
            scopes: Vec::new(),
            decl: None,
            heavy_on: false,
            opts: RewriteOpts::default(),
        }
    }

    fn push(&mut self, pos: u32, end: u32, text: String, class: u8) {
        self.seq += 1;
        self.edits.push(Edit {
            pos,
            end,
            text,
            class,
            seq: self.seq,
        });
    }
    fn replace(&mut self, start: u32, end: u32, text: impl Into<String>) {
        self.push(start, end, text.into(), 2);
    }
    fn prefix(&mut self, pos: u32, text: impl Into<String>) {
        self.push(pos, pos, text.into(), 1);
    }
    fn suffix(&mut self, pos: u32, text: impl Into<String>) {
        self.push(pos, pos, text.into(), 0);
    }

    fn text(&self, s: oxc_span::Span) -> &'n str {
        &self.src[s.start as usize..s.end as usize]
    }

    fn apply(mut self) -> Applied {
        self.edits.sort_by_key(|e| {
            (
                e.pos,
                e.class,
                if e.class == 0 {
                    -(e.seq as i64)
                } else {
                    e.seq as i64
                },
            )
        });
        let mut out = String::with_capacity(self.src.len() + 64);
        let mut cursor = 0usize;
        let base = self.opts.base;
        let copied = |at: usize| base.map(|b| map::copied(b + at as u32)).unwrap_or_default();
        let written = |at: usize| {
            base.map(|b| map::written(b + at as u32))
                .unwrap_or_default()
        };
        out.push_str(&copied(0));
        for e in &self.edits {
            let pos = e.pos as usize;
            if pos < cursor {
                continue; // inside an already replaced range
            }
            out.push_str(&self.src[cursor..pos]);
            if !e.text.is_empty() {
                out.push_str(&written(pos));
                out.push_str(&e.text);
            }
            cursor = e.end as usize;
            out.push_str(&copied(cursor));
        }
        out.push_str(&self.src[cursor..]);
        if base.is_some() {
            out.push_str(&map::none());
        }
        (out, self.imports, self.errors, self.heavy)
    }

    /// Whether `name` is a signal here: the innermost declaration of the name decides.
    fn tracked(&self, name: &str) -> bool {
        match self.scopes.iter().rev().find_map(|s| s.get(name)) {
            Some(signal) => *signal,
            None => self.names.contains(name),
        }
    }

    /// The signals in scope.
    fn visible(&self) -> HashSet<String> {
        let mut out = self.names.clone();
        for (n, signal) in self.scopes.iter().flatten() {
            if *signal {
                out.insert(n.clone());
            } else {
                out.remove(n);
            }
        }
        out
    }

    /// Plain names of the enclosing functions and blocks.
    fn plain_locals(&self) -> HashSet<String> {
        self.scopes
            .iter()
            .flatten()
            .map(|(n, _)| n.clone())
            .filter(|n| !self.tracked(n))
            .collect()
    }

    fn scoped(&mut self, scope: HashMap<String, bool>, visit: impl FnOnce(&mut Self)) {
        self.scopes.push(scope);
        visit(self);
        self.scopes.pop();
    }

    /// A tracked list a write through `root` (`t.done = …`) changes, when `root` is an alias of one.
    fn alias_list(&self, root: &str) -> Option<String> {
        if self.tracked(root) {
            return None;
        }
        let list = self.aliases.resolve(root);
        (list != root && self.tracked(&list)).then_some(list)
    }

    /// `t.done = true` where `t` is an element of `todos` → `$.mutate(todos, () => (t.done = true))`:
    /// which element is unknown, so every row of an `{#each}` over it is told.
    fn alias_wrap(&mut self, whole: oxc_span::Span, list: &str) {
        self.prefix(whole.start, format!("$.mutate({list}, () => ("));
        self.suffix(whole.end, "))");
    }

    /// `todos.push(x)` / `todos[0].done = true` → `$.mutate(todos, ($v) => …)`.
    /// With what changed, when the shape says it (an `{#each}` then updates only those rows):
    /// `todos[i]…` → `$.mutate_at(todos, i, …)`, `todos.splice(…)` → `$.mutate_list(todos, …)`.
    fn mutate_wrap(&mut self, whole: oxc_span::Span, root: &IdentifierReference, kind: Change) {
        let name = root.name.to_string();
        let head = match kind {
            Change::Any => format!("$.mutate({name}, ($v) => "),
            Change::List => format!("$.mutate_list({name}, ($v) => "),
            Change::At(i) => format!("$.mutate_at({name}, {i}, ($v) => "),
        };
        self.prefix(whole.start, head);
        self.replace(root.span.start, root.span.end, "$v");
        self.skip.insert(root.span.start);
        self.suffix(whole.end, ")");
    }
}

impl Rewriter<'_> {
    /// A specifier in place: the source file's built one.
    fn built_source(&mut self, source: &StringLiteral) {
        if self.opts.keep_imports {
            return;
        }
        if let Some(n) = rewrite_import_source(source.value.as_str().unwrap_or_default()) {
            self.replace(source.span.start, source.span.end, format!("{n:?}"));
        }
    }

    /// `$derived.heavy(expr)`: records what a worker would run and passes it on
    /// (`$heavy.derived_heavy(() => (…), $hj<n>, () => [$.get(a), …])`; `$hj<n>` is
    /// defined at module level, `null` when the expression stays here).
    fn heavy_job(&mut self, it: &CallExpression, edits_before: usize) {
        let Some(arg) = it.arguments.first().and_then(|a| a.as_expression()) else {
            return;
        };
        let name = self.decl.clone().unwrap_or_default();
        // Only reads were rewritten: a write (`$.set`, `$.mutate`, …) has to happen on this thread.
        let reads_only = self.edits[edits_before..]
            .iter()
            .all(|e| e.text.starts_with("$.get(") || e.text.contains(": $.get("));
        let job = if reads_only {
            let mut reads = Idents::default();
            reads.visit_expression(arg);
            let locals = self.plain_locals();
            match reads.0.iter().find(|n| locals.contains(*n)) {
                Some(n) => Err(format!(
                    "it uses `{n}`, a variable of the function around it"
                )),
                None => job_of(self.src, &name, arg, &self.visible()),
            }
        } else {
            Err("it changes a value".into())
        };
        let job = job.map_err(|why| {
            if name.is_empty() {
                why
            } else {
                format!("{name}: {why}")
            }
        });
        if let Ok(j) = &job {
            // `heavy_arg`: like `get`, but an engine array goes as its records (the worker builds the objects).
            let reads: Vec<String> = j
                .signals
                .iter()
                .map(|n| format!("$heavy.heavy_arg({n})"))
                .collect();
            let n = self.heavy.len();
            self.prefix(
                it.span.end - 1,
                format!(", $hj{n}, () => [{}]", reads.join(", ")),
            );
        }
        self.heavy.push(job);
    }
}

/// What a write to a tracked list changes (see `mutate_wrap`).
enum Change {
    Any,
    List,
    At(String),
}

impl Rewriter<'_> {
    /// `root[i]…` (the first step from the root is a plain index): that index, as code.
    fn element_index<'a>(&self, m: &MemberExpression<'a>) -> Option<String> {
        let mut m = m;
        loop {
            match m.object() {
                Expression::Identifier(_) => break,
                o => m = o.as_member_expression()?,
            }
        }
        let MemberExpression::ComputedMemberExpression(c) = m else {
            return None;
        };
        match &c.expression {
            Expression::NumericLiteral(n) if n.value >= 0.0 && n.value.fract() == 0.0 => {
                Some(format!("{}", n.value as u64))
            }
            Expression::Identifier(id) if self.tracked(&id.name) => {
                Some(format!("$.get({})", id.name))
            }
            Expression::Identifier(id) => Some(id.name.to_string()),
            _ => None,
        }
    }

    fn target_change(&self, t: &SimpleAssignmentTarget) -> Change {
        t.as_member_expression()
            .and_then(|m| self.element_index(m))
            .map_or(Change::Any, Change::At)
    }
}

fn root_ident<'b, 'a>(mut e: &'b Expression<'a>) -> Option<&'b IdentifierReference<'a>> {
    loop {
        if let Expression::Identifier(id) = e {
            return Some(id);
        }
        e = e.as_member_expression()?.object();
    }
}

fn simple_target_root<'b, 'a>(
    t: &'b SimpleAssignmentTarget<'a>,
) -> Option<&'b IdentifierReference<'a>> {
    t.as_member_expression()
        .and_then(|m| root_ident(m.object()))
}

/// Every name an expression refers to.
#[derive(Default)]
struct Idents(Vec<String>);

impl<'a> Visit<'a> for Idents {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.0.push(it.name.to_string());
    }
}

/// `$state(…)`, `$derived(…)` or `$derived.heavy(…)`.
fn is_signal_rune(e: &Expression) -> bool {
    let Expression::CallExpression(c) = e.without_parentheses() else {
        return false;
    };
    match &c.callee {
        Expression::Identifier(id) => matches!(id.name.as_str(), "$state" | "$derived"),
        Expression::StaticMemberExpression(m) => {
            matches!(&m.object, Expression::Identifier(o) if o.name == "$derived")
                && m.property.name == "heavy"
        }
        _ => false,
    }
}

fn declare(p: &BindingPattern, out: &mut HashMap<String, bool>) {
    for id in p.get_binding_identifiers() {
        out.insert(id.name.to_string(), false);
    }
}

fn declare_vars(v: &VariableDeclaration, out: &mut HashMap<String, bool>) {
    for d in &v.declarations {
        declare(&d.id, out);
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) {
            out.insert(id.name.to_string(), is_signal_rune(init));
        }
    }
}

fn declare_params(p: &FormalParameters, out: &mut HashMap<String, bool>) {
    for i in &p.items {
        declare(&i.pattern, out);
    }
    if let Some(rest) = &p.rest {
        declare(&rest.rest.argument, out);
    }
}

/// What the statements of a block declare (hoisted: known from its start).
fn declare_block(body: &[Statement], out: &mut HashMap<String, bool>) {
    for st in body {
        match st {
            Statement::VariableDeclaration(v) => declare_vars(v, out),
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    out.insert(id.name.to_string(), false);
                }
            }
            Statement::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    out.insert(id.name.to_string(), false);
                }
            }
            _ => {}
        }
    }
}

impl<'a, 'n> Visit<'a> for Rewriter<'n> {
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let mut scope = HashMap::new();
        declare_params(&it.params, &mut scope);
        if let ArrowFunctionBody::FunctionBody(b) = &it.body {
            declare_block(&b.statements, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_arrow_function_expression(r, it));
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        let mut scope = HashMap::new();
        declare_block(&it.body, &mut scope);
        self.scoped(scope, |r| walk::walk_block_statement(r, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        let mut scope = HashMap::new();
        for c in &it.cases {
            declare_block(&c.consequent, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_switch_statement(r, it));
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        let mut scope = HashMap::new();
        if let Some(ForStatementInit::VariableDeclaration(v)) = &it.init {
            declare_vars(v, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_for_statement(r, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        let mut scope = HashMap::new();
        if let ForStatementLeft::VariableDeclaration(v) = &it.left {
            declare_vars(v, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_for_in_statement(r, it));
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        let mut scope = HashMap::new();
        if let Some(p) = &it.param {
            declare(&p.pattern, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_catch_clause(r, it));
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if self.tracked(&it.name) && !self.skip.contains(&it.span.start) {
            self.replace(it.span.start, it.span.end, format!("$.get({})", it.name));
        }
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if it.shorthand {
            if let Expression::Identifier(id) = &it.value {
                if self.tracked(&id.name) {
                    self.replace(
                        it.span.start,
                        it.span.end,
                        format!("{0}: $.get({0})", id.name),
                    );
                    return;
                }
            }
        }
        walk::walk_object_property(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init) {
            if let Some(list) = self.aliases.source(init) {
                self.aliases.0.insert(id.name.to_string(), list);
            }
            let prev = self.decl.replace(id.name.to_string());
            walk::walk_variable_declarator(self, it);
            self.decl = prev;
            return;
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        if let ForStatementLeft::VariableDeclaration(d) = &it.left {
            if let Some(BindingPattern::BindingIdentifier(id)) =
                d.declarations.first().map(|d| &d.id)
            {
                if let Some(root) = root_ident(&it.right) {
                    let list = self.aliases.resolve(&root.name);
                    self.aliases.0.insert(id.name.to_string(), list);
                }
            }
        }
        let mut scope = HashMap::new();
        if let ForStatementLeft::VariableDeclaration(v) = &it.left {
            declare_vars(v, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_for_of_statement(r, it));
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &it.argument {
            if self.tracked(&id.name) {
                let d = if it.operator == UpdateOperator::Increment {
                    1
                } else {
                    -1
                };
                let f = if it.prefix { "update_pre" } else { "update" };
                self.replace(
                    it.span.start,
                    it.span.end,
                    format!("$.{f}({}, {d})", id.name),
                );
                return;
            }
        } else if let Some(root) = simple_target_root(&it.argument) {
            if self.tracked(&root.name) {
                let kind = self.target_change(&it.argument);
                self.mutate_wrap(it.span, root, kind);
            } else if let Some(list) = self.alias_list(&root.name) {
                self.alias_wrap(it.span, &list);
            }
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let Some(t) = it.left.as_simple_assignment_target() {
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = t {
                if self.tracked(&id.name) {
                    let n = id.name.to_string();
                    let rs = it.right.span().start;
                    if it.operator == AssignmentOperator::Assign {
                        self.replace(it.span.start, rs, format!("$.set({n}, "));
                        self.suffix(it.span.end, ")");
                    } else {
                        let op = it.operator.as_str().trim_end_matches('=');
                        self.replace(it.span.start, rs, format!("$.set({n}, $.get({n}) {op} ("));
                        self.suffix(it.span.end, "))");
                    }
                    self.visit_expression(&it.right);
                    return;
                }
            } else if let Some(root) = simple_target_root(t) {
                if self.tracked(&root.name) {
                    let kind = self.target_change(t);
                    self.mutate_wrap(it.span, root, kind);
                } else if let Some(list) = self.alias_list(&root.name) {
                    self.alias_wrap(it.span, &list);
                }
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if self.mode != Mode::Expr {
            let rune = match &it.callee {
                Expression::Identifier(id) => match id.name.as_str() {
                    "$state" => Some("$.state"),
                    "$derived" => Some("$.derived"),
                    "$effect" => Some("$.user_effect"),
                    "$props" => {
                        self.errors
                            .push("$props() can only be used as `let { a, b } = $props()`".into());
                        None
                    }
                    _ => None,
                },
                Expression::StaticMemberExpression(m)
                    if matches!(&m.object, Expression::Identifier(o) if o.name == "$derived")
                        && m.property.name == "heavy" =>
                {
                    Some("$heavy.derived_heavy")
                }
                // `$context.set(key, value)` / `.get(key)` / `.has(key)`: values for the components below.
                Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(o) if o.name == "$context") => {
                    match m.property.name.as_str() {
                        "set" => Some("$.set_context"),
                        "get" => Some("$.get_context"),
                        "has" => Some("$.has_context"),
                        other => {
                            self.errors
                                .push(format!("there is no $context.{other} (set / get / has)"));
                            None
                        }
                    }
                }
                _ => None,
            };
            if let Some(rt) = rune {
                let cs = it.callee.span();
                // In a function: not one of the component's own (the debug panel and hot updates count those).
                let name = match rt {
                    "$.state" if !self.scopes.is_empty() => "$.local_state",
                    "$.derived" if !self.scopes.is_empty() => "$.local_derived",
                    rt => rt,
                };
                self.replace(cs.start, cs.end, name);
                // `$derived(expr)` becomes a function of it; `$state`, `$effect` and `$context` keep their arguments.
                if rt == "$.derived" || rt == "$heavy.derived_heavy" {
                    if let Some(arg) = it.arguments.first() {
                        let s = arg.span();
                        self.prefix(s.start, "() => (");
                        self.suffix(s.end, ")");
                    }
                }
                let before = self.edits.len();
                for a in &it.arguments {
                    self.visit_argument(a);
                }
                if rt == "$heavy.derived_heavy" && self.heavy_on {
                    self.heavy_job(it, before);
                }
                return;
            }
        }
        if let Some(m) = it.callee.as_member_expression() {
            // The callback's element parameter stands for the list's elements.
            if let (Some(p), Some(root)) = (
                m.static_property_name()
                    .and_then(|p| p.as_str().map(str::to_string)),
                root_ident(m.object()),
            ) {
                if let Some(nth) = wingfold_ir::expr::element_param_index(&p) {
                    let list = self.aliases.resolve(&root.name);
                    if let Some(name) = it
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .and_then(|f| wingfold_ir::expr::param_name(f, nth))
                    {
                        self.aliases.0.insert(name, list);
                    }
                }
            }
            let mutating = m
                .static_property_name()
                .and_then(|p| p.as_str().map(|s| MUTATING_METHODS.contains(&s)))
                .unwrap_or(false);
            if mutating {
                if let Some(root) = root_ident(m.object()) {
                    if let Some(list) = self.alias_list(&root.name) {
                        self.alias_wrap(it.span, &list);
                    } else if self.tracked(&root.name) {
                        // On the list itself (`todos.splice(i, 1)`): order or length; on an element (`todos[i].tags.push(x)`): that element.
                        let kind = if matches!(m.object(), Expression::Identifier(_)) {
                            Change::List
                        } else {
                            m.object()
                                .as_member_expression()
                                .and_then(|o| self.element_index(o))
                                .map_or(Change::Any, Change::At)
                        };
                        self.mutate_wrap(it.span, root, kind);
                    }
                }
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let top = self.scopes.is_empty();
        if let (Some(w), Some(id), Some(body)) = (self.wasm.filter(|_| top), &it.id, &it.body) {
            if let Some((h, types)) = w.fns.get(id.name.as_str()) {
                let mut args = String::new();
                for (p, t) in it.params.items.iter().zip(types) {
                    let BindingPattern::BindingIdentifier(pid) = &p.pattern else {
                        continue;
                    };
                    let n = pid.name.as_str();
                    args.push_str(&match t {
                        3 => format!(", $engine.wasm_str($i, {n})"),
                        2 => format!(", ({n} ? 1 : 0)"),
                        _ => format!(", +{n}"),
                    });
                }
                self.replace(
                    body.span.start,
                    body.span.end,
                    format!("{{ $engine.wasm_call($i, {h}{args}); }}"),
                );
                return;
            }
        }
        let mut scope = HashMap::new();
        if let (Some(id), true) = (&it.id, it.is_expression()) {
            scope.insert(id.name.to_string(), false);
        }
        declare_params(&it.params, &mut scope);
        if let Some(b) = &it.body {
            declare_block(&b.statements, &mut scope);
        }
        self.scoped(scope, |r| walk::walk_function(r, it, flags));
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        let top = self.scopes.is_empty();
        if let (Some(w), [d]) = (self.wasm.filter(|_| top), it.declarations.as_slice()) {
            if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) {
                let s = init.span();
                if let Some(k) = w.slots.get(id.name.as_str()) {
                    if w.unread.contains(id.name.as_str()) {
                        // Lives only in linear memory; nothing on the JS side reads it.
                        self.replace(it.span.start, it.span.end, "");
                    } else {
                        self.replace(s.start, s.end, format!("$engine.wasm_slot($i, {k})"));
                    }
                    return;
                }
                if let Some((h, _)) = w.fns.get(id.name.as_str()) {
                    self.replace(s.start, s.end, format!("() => $engine.wasm_call($i, {h})"));
                    return;
                }
            }
        }
        if top && self.mode == Mode::ComponentScript && it.declarations.len() == 1 {
            let d = &it.declarations[0];
            let is_props = matches!(&d.init, Some(Expression::CallExpression(c)) if matches!(&c.callee, Expression::Identifier(id) if id.name == "$props"));
            if is_props {
                if let BindingPattern::ObjectPattern(obj) = &d.id {
                    let mut out = String::new();
                    for p in &obj.properties {
                        let Some(key) = p
                            .key
                            .static_name()
                            .and_then(|n| n.as_str().map(str::to_string))
                        else {
                            continue;
                        };
                        let (local, default) = match &p.value {
                            BindingPattern::BindingIdentifier(b) => (b.name.to_string(), None),
                            BindingPattern::AssignmentPattern(a) => match &a.left {
                                BindingPattern::BindingIdentifier(b) => (
                                    b.name.to_string(),
                                    Some(self.text(a.right.span()).to_string()),
                                ),
                                _ => continue,
                            },
                            _ => continue,
                        };
                        let default = default.map(|d| format!(", {d}")).unwrap_or_default();
                        out.push_str(&format!(
                            "const {local} = $.prop($$props, {key:?}{default});\n"
                        ));
                    }
                    self.replace(it.span.start, it.span.end, out.trim_end().to_string());
                    return;
                }
            }
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let spec = it.source.value.as_str().unwrap_or_default().to_string();
        let new_src = if self.opts.keep_imports {
            None
        } else {
            rewrite_import_source(&spec)
        };
        if self.mode == Mode::ComponentScript {
            let mut text = self.text(it.span).to_string();
            if let Some(n) = &new_src {
                let rel = (it.source.span.start - it.span.start) as usize
                    ..(it.source.span.end - it.span.start) as usize;
                text.replace_range(rel, &format!("{n:?}"));
            }
            if let Some(b) = self.opts.base {
                text = format!("{}{text}{}", map::copied(b + it.span.start), map::none());
            }
            self.imports.push(text);
            self.replace(it.span.start, it.span.end, "");
        } else if let Some(n) = new_src {
            self.replace(it.source.span.start, it.source.span.end, format!("{n:?}"));
        }
    }

    // `export { a } from "./b.ts"`, `export * from "./b.ts"`: the built file, as an import's.
    // (`export type … from` is gone once the types are removed.)
    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        if !it.export_kind.is_type() {
            self.built_source(&it.source);
        }
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if !it.export_kind.is_type() {
            self.built_source(&it.source);
        }
    }

    // `import("./Late.wf")`, wherever it is. A computed name is the program's own.
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.source {
            self.built_source(s);
        }
        walk::walk_import_expression(self, it);
    }

    // Types never contain signal reads.
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
}

pub struct Rewritten {
    pub code: String,
    pub imports: Vec<String>,
    /// `$derived.heavy` jobs; the code refers to `$hj<n>` for each `Ok` one.
    pub heavy: HeavyJobs,
}

/// Rewrites a template expression. `names` are the signals in scope.
#[cfg(test)]
pub fn rewrite_expr(code: &str, names: &HashSet<String>) -> Result<String, String> {
    rewrite_expr_at(code, names, RewriteOpts::default())
}

/// `rewrite_expr` with options; `opts.base`: the byte of the source the code is at (marked for the source map).
pub fn rewrite_expr_at(
    code: &str,
    names: &HashSet<String>,
    opts: RewriteOpts,
) -> Result<String, String> {
    let alloc = Allocator::default();
    let expr = Parser::new(&alloc, code, SourceType::ts())
        .parse_expression()
        .map_err(|d| d.errors().next().map(|e| e.to_string()).unwrap_or_default())?;
    let mut r = Rewriter::new(code, names, Mode::Expr);
    r.opts = opts;
    r.visit_expression(&expr);
    Ok(r.apply().0)
}

/// Rewrites a whole script or module.
#[cfg(test)]
pub fn rewrite_program(
    code: &str,
    names: &HashSet<String>,
    mode: Mode,
) -> Result<Rewritten, String> {
    rewrite_program_with(code, names, mode, None)
}

#[cfg(test)]
pub fn rewrite_program_with(
    code: &str,
    names: &HashSet<String>,
    mode: Mode,
    wasm: Option<&WasmHooks>,
) -> Result<Rewritten, String> {
    rewrite_program_full(code, names, mode, wasm, false, RewriteOpts::default())
}

/// `rewrite_program_with`, also recording `$derived.heavy` jobs (`heavy`): the
/// code then refers to `$hj<n>` for each, which the caller defines.
pub fn rewrite_program_full(
    code: &str,
    names: &HashSet<String>,
    mode: Mode,
    wasm: Option<&WasmHooks>,
    heavy: bool,
    opts: RewriteOpts,
) -> Result<Rewritten, String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, code, SourceType::ts().with_module(true)).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(e.to_string());
    }
    let mut r = Rewriter::new(code, names, mode);
    r.wasm = wasm;
    r.heavy_on = heavy;
    r.opts = opts;
    r.visit_program(&ret.program);
    let (code, imports, errors, heavy) = r.apply();
    if let Some(e) = errors.into_iter().next() {
        return Err(e);
    }
    Ok(Rewritten {
        code,
        imports,
        heavy,
    })
}

/// Inside an `{#each}` row: `sel === <row expression>` (sel = component state,
/// the other side reading only the row) → `$.is($sel_sel, (<row expression>))`.
/// Changing `sel` then updates the two rows it leaves and reaches, not every row.
/// Returns the new code and the state names that need a `$.selector`.
///
/// With `key` (the rows' key expression), only comparisons with the key, as
/// `$now_sel$ === (<key>)`: the list itself finds the rows of the two keys.
pub fn selector_pass(
    code: &str,
    names: &HashSet<String>,
    locals: &[String],
    key: Option<&str>,
) -> (String, Vec<String>) {
    if locals.is_empty() || !code.contains("==") {
        return (code.to_string(), Vec::new());
    }
    let alloc = Allocator::default();
    let Ok(expr) = Parser::new(&alloc, code, SourceType::ts()).parse_expression() else {
        return (code.to_string(), Vec::new());
    };
    struct Find<'c> {
        code: &'c str,
        names: &'c HashSet<String>,
        locals: &'c [String],
        key: Option<&'c str>,
        edits: Vec<(u32, u32, String)>,
        sels: Vec<String>,
    }
    impl<'a> Visit<'a> for Find<'_> {
        fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
            use oxc_syntax::operator::BinaryOperator as B;
            let neg = match it.operator {
                B::StrictEquality => Some(""),
                B::StrictInequality => Some("!"),
                _ => None,
            };
            if let Some(neg) = neg {
                for (a, b) in [(&it.left, &it.right), (&it.right, &it.left)] {
                    let Expression::Identifier(s) = a.get_inner_expression() else {
                        continue;
                    };
                    let sel = s.name.as_str();
                    if !self.names.contains(sel) || self.locals.iter().any(|l| l == sel) {
                        continue;
                    }
                    let mut ids = Idents(Vec::new());
                    ids.visit_expression(b);
                    let reads_row = ids.0.iter().any(|n| self.locals.contains(n));
                    let reads_state = ids
                        .0
                        .iter()
                        .any(|n| self.names.contains(n) && !self.locals.contains(n));
                    if reads_row && !reads_state {
                        let bs = b.span();
                        let other = &self.code[bs.start as usize..bs.end as usize];
                        let text = match self.key {
                            Some(k) if k.trim() == other.trim() => {
                                format!(
                                    "($now_{sel}$ {}= ({other}))",
                                    if neg.is_empty() { "==" } else { "!=" }
                                )
                            }
                            Some(_) => continue,
                            None => format!("{neg}$.is($sel_{sel}, ({other}))"),
                        };
                        self.edits.push((it.span.start, it.span.end, text));
                        if !self.sels.iter().any(|x| x == sel) {
                            self.sels.push(sel.to_string());
                        }
                        return;
                    }
                }
            }
            walk::walk_binary_expression(self, it);
        }
    }
    let mut f = Find {
        code,
        names,
        locals,
        key,
        edits: Vec::new(),
        sels: Vec::new(),
    };
    f.visit_expression(&expr);
    if f.edits.is_empty() {
        return (code.to_string(), Vec::new());
    }
    f.edits.sort_by_key(|e| e.0);
    let mut out = String::new();
    let mut at = 0usize;
    for (s, e, t) in &f.edits {
        out.push_str(&code[at..*s as usize]);
        out.push_str(t);
        at = *e as usize;
    }
    out.push_str(&code[at..]);
    (out, f.sels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> HashSet<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn built_files_are_named_everywhere() {
        let n = HashSet::new();
        let src = "import A from './A.wf';\nexport { more } from './more.ts';\nexport * from \"./all.wf.ts\";\nexport * as ns from './ns.ts';\nexport type { T } from './types.ts';\nexport { x } from 'pkg';\nconst late = () => import('../lib/Late.wf').then(() => import('./b.ts'));\nconst own = (n) => import(n);\ntype L = import('./types.ts').T;\n";
        let r = rewrite_program(src, &n, Mode::Module).unwrap().code;
        for want in [
            "import A from \"./A.js\"",
            "export { more } from \"./more.js\"",
            "export * from \"./all.js\"",
            "export * as ns from \"./ns.js\"",
            "export type { T } from './types.ts'",
            "from 'pkg'",
            "import(\"../lib/Late.js\").then(() => import(\"./b.js\"))",
            "import(n)",
            "import('./types.ts').T",
        ] {
            assert!(r.contains(want), "{want}\n{r}");
        }
        let keep = RewriteOpts {
            keep_imports: true,
            ..Default::default()
        };
        let kept = rewrite_program_full(src, &n, Mode::Module, None, false, keep).unwrap();
        assert_eq!(kept.code, src);
        let e = "async () => { await import('./Late.wf') }";
        assert!(rewrite_expr(e, &n)
            .unwrap()
            .contains("import(\"./Late.js\")"));
        assert_eq!(rewrite_expr_at(e, &n, keep).unwrap(), e);
    }

    #[test]
    fn reads_writes_updates() {
        let n = names(&["count", "q", "todos"]);
        assert_eq!(rewrite_expr("count + 1", &n).unwrap(), "$.get(count) + 1");
        assert_eq!(
            rewrite_expr("() => count++", &n).unwrap(),
            "() => $.update(count, 1)"
        );
        assert_eq!(
            rewrite_expr("() => --count", &n).unwrap(),
            "() => $.update_pre(count, -1)"
        );
        assert_eq!(
            rewrite_expr("() => q = q + 'x'", &n).unwrap(),
            "() => $.set(q, $.get(q) + 'x')"
        );
        assert_eq!(
            rewrite_expr("() => count *= 2", &n).unwrap(),
            "() => $.set(count, $.get(count) * (2))"
        );
        assert_eq!(
            rewrite_expr("() => todos.push({ q })", &n).unwrap(),
            "() => $.mutate_list(todos, ($v) => $v.push({ q: $.get(q) }))"
        );
        assert_eq!(
            rewrite_expr("() => todos[0].done = !todos[0].done", &n).unwrap(),
            "() => $.mutate_at(todos, 0, ($v) => $v[0].done = !$.get(todos)[0].done)"
        );
        assert_eq!(
            rewrite_expr("todos.filter(t => t.title.includes(q))", &n).unwrap(),
            "$.get(todos).filter(t => t.title.includes($.get(q)))"
        );
        assert_eq!(
            rewrite_expr("other.count", &n).unwrap(),
            "other.count",
            "property names are not reads"
        );
    }

    #[test]
    fn local_signals_and_shadowing() {
        let n = names(&["count", "rows"]);
        let src = r#"function store(id: number) {
  let on = $state(false)
  const label = $derived(on ? "on" + count : "off")
  return { id, get on() { return on }, flip() { on = !on }, label: () => label }
}
function plain(count: number) { count++; for (const rows of [1]) count += rows; return count }
const f = ({ rows }: any) => { rows.push(count); { let count = 1; count++ } }"#;
        let r = rewrite_program(src, &n, Mode::Module).unwrap().code;
        assert!(r.contains("let on = $.local_state(false)"), "{r}");
        assert!(r.contains("const label = $.local_derived(() => ($.get(on) ? \"on\" + $.get(count) : \"off\"))"), "{r}");
        assert!(r.contains("get on() { return $.get(on) }, flip() { $.set(on, !$.get(on)) }, label: () => $.get(label)"), "{r}");
        assert!(
            r.contains("{ count++; for (const rows of [1]) count += rows; return count }"),
            "{r}"
        );
        assert!(
            r.contains("{ rows.push($.get(count)); { let count = 1; count++ } }"),
            "{r}"
        );
    }

    #[test]
    fn script_runes_props_and_imports() {
        let n = names(&["count", "total", "header", "todos"]);
        let src = r#"import X from "./X.wf"
import { todos } from "./todos.wf.ts"
let { header, size = 3 }: { header: Snippet; size?: i32 } = $props()
let count = $state<i32>(0)
let total = $derived(count * 2)
let big = $derived.heavy(todos.length)
function inc() { count++ }"#;
        let r = rewrite_program(src, &n, Mode::ComponentScript).unwrap();
        assert_eq!(
            r.imports,
            [
                "import X from \"./X.js\"",
                "import { todos } from \"./todos.js\""
            ]
        );
        assert!(r.code.contains("const header = $.prop($$props, \"header\");\nconst size = $.prop($$props, \"size\", 3);"), "{}", r.code);
        assert!(r.code.contains("let count = $.state<i32>(0)"));
        assert!(r
            .code
            .contains("let total = $.derived(() => ($.get(count) * 2))"));
        assert!(r
            .code
            .contains("let big = $heavy.derived_heavy(() => ($.get(todos).length))"));
        assert!(r.code.contains("function inc() { $.update(count, 1) }"));
    }
}
