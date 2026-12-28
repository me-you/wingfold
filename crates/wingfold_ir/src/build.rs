//! Builds a `ComponentIr` from a parsed `.wf` document.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wingfold_syntax::*;

use crate::expr::{analyze_expr_code, Refs};
use crate::ir::*;
use crate::namespace::{self, Namespace};
use crate::script::{analyze_host, analyze_main, HostScript, MainScript, PendingSignal};

pub struct BuildOutput {
    pub ir: Option<ComponentIr>,
    pub diagnostics: Vec<Diagnostic>,
}

impl BuildOutput {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }
}

/// Parses and analyses one `.wf` file. `name` is the component name,
/// usually the file name without extension.
pub fn build(source: &str, name: &str) -> BuildOutput {
    let doc = match wingfold_syntax::parse(source) {
        Ok(d) => d,
        Err(e) => {
            return BuildOutput {
                ir: None,
                diagnostics: vec![Diagnostic::error("WF001", e.message, e.span)],
            };
        }
    };
    // Svelte's ways Wingfold does not have: an error each, with what to write instead.
    let mut diags = crate::compat::check(&doc);
    let mut main = doc
        .script
        .as_ref()
        .map(|s| analyze_main(s, &mut diags))
        .unwrap_or_default();
    if let Some(s) = &doc.script {
        crate::script::check_component_exports(s, &mut diags);
    }
    // Values imported from `.wf.ts` modules are signals owned by that module.
    let import_span = doc
        .script
        .as_ref()
        .map(|s| s.content_span)
        .unwrap_or_default();
    for (local, src) in &main.imports {
        if src.ends_with(".wf.ts")
            || src.ends_with(".wf") && local.starts_with(|c: char| c.is_lowercase())
        {
            main.signals.push(PendingSignal {
                name: local.clone(),
                kind: SignalKind::Imported,
                ty: ValType::Unknown { ts: "?".into() },
                expr: src.clone(),
                refs: Refs::default(),
                span: import_span,
            });
        }
    }
    let host = doc
        .host_script
        .as_ref()
        .map(|s| analyze_host(s, &mut diags))
        .unwrap_or_default();
    let ctx = Ctx::new(&main, &host);

    let signals = ctx.resolve_signals(&main, &mut diags);
    let functions = ctx.functions.clone();
    for f in &functions {
        if let Placement::Js { reasons } = &f.placement {
            diags.push(
                Diagnostic::warning(
                    "WF202",
                    format!(
                        "the function `{}` runs in JS ({})",
                        f.name,
                        reasons.join("; ")
                    ),
                    f.span,
                )
                .with_help(
                    "if this is intended, move it to <script host> and this warning goes away",
                ),
            );
        }
    }
    check_host_functions(&host, &ctx, &mut diags);

    let scope_class = doc
        .style
        .as_ref()
        .map(|_| format!("wf-{:06x}", fnv1a(source.as_bytes()) & 0xff_ffff));
    let mut lowerer = Lowerer {
        ctx: &ctx,
        blocks: Vec::new(),
        snippets: Vec::new(),
        scope_class: scope_class.clone(),
        namespace: None,
        diags: &mut diags,
    };
    let root = lowerer.lower_fragment(&doc.fragment, &[]);
    let template = TemplateIr {
        root,
        blocks: lowerer.blocks,
        snippets: lowerer.snippets,
    };

    let effects = main
        .effects
        .iter()
        .map(|e| EffectIr {
            reads: ctx.ids(&e.refs.reads, &[]),
            writes: ctx.ids(&e.refs.writes, &[]),
            span: e.span,
        })
        .collect();
    let ir = ComponentIr {
        name: name.to_string(),
        signals,
        functions,
        effects,
        host_exports: host.exports.clone(),
        template,
        style: doc.style.as_ref().zip(scope_class).map(|(s, c)| StyleIr {
            scope_class: c,
            css: s.content.clone(),
        }),
    };
    BuildOutput {
        ir: Some(ir),
        diagnostics: diags,
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in bytes {
        h ^= *b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

// ----------------------------------------------------------------- context

struct Ctx {
    signal_ids: HashMap<String, SignalId>,
    signal_kinds: HashMap<String, SignalKind>,
    functions: Vec<FunctionIr>,
    function_reads: HashMap<String, Vec<SignalId>>,
    host_exports: BTreeSet<String>,
    imports: BTreeMap<String, String>,
}

impl Ctx {
    fn new(main: &MainScript, host: &HostScript) -> Self {
        let mut ctx = Ctx {
            signal_ids: HashMap::new(),
            signal_kinds: HashMap::new(),
            functions: Vec::new(),
            function_reads: HashMap::new(),
            host_exports: host.exports.iter().cloned().collect(),
            imports: main.imports.clone(),
        };
        for (i, s) in main.signals.iter().enumerate() {
            ctx.signal_ids.insert(s.name.clone(), i as SignalId);
            ctx.signal_kinds.insert(s.name.clone(), s.kind);
        }
        // Functions first: their reads feed into the deps of template expressions.
        for f in &main.functions {
            let reads = ctx.ids(&f.refs.reads, &[]);
            let writes = ctx.ids(&f.refs.writes, &[]);
            let mut reasons = f.refs.js_reasons(|n| ctx.js_name_reason(n));
            if f.is_async && !f.refs.has_await {
                reasons.push("it is an async function".into());
            }
            ctx.function_reads.insert(f.name.clone(), reads.clone());
            ctx.functions.push(FunctionIr {
                name: f.name.clone(),
                reads,
                writes,
                is_async: f.is_async,
                placement: Placement::from_reasons(reasons),
                span: f.span,
            });
        }
        ctx
    }

    fn ids(&self, names: &BTreeSet<String>, locals: &[String]) -> Vec<SignalId> {
        let mut out: BTreeSet<SignalId> = BTreeSet::new();
        for n in names {
            if locals.contains(n) {
                continue;
            }
            if let Some(id) = self.signal_ids.get(n) {
                out.insert(*id);
            } else if let Some(reads) = self.function_reads.get(n) {
                out.extend(reads.iter().copied());
            }
        }
        out.into_iter().collect()
    }

    /// Reason a name from this file forces JS, if any.
    fn js_name_reason(&self, name: &str) -> Option<String> {
        if self.host_exports.contains(name) {
            return Some(format!("it calls `{name}` of <script host>"));
        }
        if let Some(src) = self.imports.get(name) {
            if !(src.ends_with(".wf") || src.ends_with(".wf.ts")) {
                return Some(format!("it uses `{name}` from the external module `{src}`"));
            }
        }
        if let Some(f) = self.functions.iter().find(|f| f.name == name) {
            if !f.placement.is_wasm() {
                return Some(format!("it calls `{name}`, a function that runs in JS"));
            }
        }
        None
    }

    fn expr_ir(&self, expr: &Expr, locals: &[String], diags: &mut Vec<Diagnostic>) -> ExprIr {
        let refs = match analyze_expr_code(&expr.code) {
            Ok(r) => r,
            Err(msg) => {
                diags.push(Diagnostic::error(
                    "WF003",
                    format!("syntax error in an expression: {msg}"),
                    expr.span,
                ));
                Refs::default()
            }
        };
        self.expr_from_refs(&expr.code, &refs, locals)
    }

    fn expr_from_refs(&self, code: &str, refs: &Refs, locals: &[String]) -> ExprIr {
        let mut refs = refs.clone();
        refs.reads.retain(|n| !locals.contains(n));
        ExprIr {
            code: code.to_string(),
            deps: self.ids(&refs.reads, locals),
            placement: Placement::from_reasons(refs.js_reasons(|n| self.js_name_reason(n))),
        }
    }

    fn resolve_signals(&self, main: &MainScript, diags: &mut Vec<Diagnostic>) -> Vec<SignalIr> {
        main.signals
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut reasons = s.refs.js_reasons(|n| self.js_name_reason(n));
                let derived = matches!(s.kind, SignalKind::Derived | SignalKind::DerivedHeavy);
                if !s.ty.wasm_representable() && s.kind != SignalKind::Imported {
                    match &s.ty {
                        ValType::Unknown { ts } if ts == "?" && !derived => {
                            reasons.push("no type is written and none can be inferred from the initial value".into())
                        }
                        ValType::Unknown { ts } if ts != "?" => reasons.push(format!("the type `{ts}` cannot be represented in WASM")),
                        _ => {}
                    }
                }
                let placement = Placement::from_reasons(reasons);
                if let Placement::Js { reasons } = &placement {
                    let (code, what, help) = if derived {
                        (
                            "WF201",
                            "the derived value",
                            "the propagation of dependencies is broken by JS. Move what needs JS into a function in <script host> and put the result in a $state",
                        )
                    } else {
                        ("WF204", "the value", "with a type WASM can handle (i32 / f64 / boolean / string / a struct / an array of them), it is managed on the WASM side")
                    };
                    diags.push(
                        Diagnostic::warning(code, format!("{what} `{}` is computed in JS ({})", s.name, reasons.join("; ")), s.span)
                            .with_help(help),
                    );
                }
                let mut deps = self.ids(&s.refs.reads, &[]);
                deps.retain(|d| *d != i as SignalId);
                SignalIr {
                    id: i as SignalId,
                    name: s.name.clone(),
                    kind: s.kind,
                    ty: s.ty.clone(),
                    expr: s.expr.clone(),
                    deps,
                    placement,
                    span: s.span,
                }
            })
            .collect()
    }
}

/// WF203: host code that could run in WASM.
fn check_host_functions(host: &HostScript, ctx: &Ctx, diags: &mut Vec<Diagnostic>) {
    for f in &host.functions {
        let reasons = f.refs.js_reasons(|n| ctx.js_name_reason(n));
        if reasons.is_empty() && !f.is_async {
            diags.push(
                Diagnostic::warning(
                    "WF203",
                    format!("the function `{}` in <script host> can run in WASM", f.name),
                    f.span,
                )
                .with_help("moved to <script>, it runs in WASM without crossing the boundary"),
            );
        }
    }
}

// ---------------------------------------------------------------- template

struct Lowerer<'c, 'd> {
    ctx: &'c Ctx,
    blocks: Vec<BlockIr>,
    snippets: Vec<SnippetIr>,
    scope_class: Option<String>,
    /// Of the elements being lowered. None where the file does not say (outside every element).
    namespace: Option<Namespace>,
    diags: &'d mut Vec<Diagnostic>,
}

/// Whitespace-only text containing a newline is formatting, not content.
pub fn significant(nodes: &[Node]) -> Vec<&Node> {
    nodes
        .iter()
        .filter(|n| !matches!(n, Node::Text { data, .. } if data.trim().is_empty() && data.contains('\n')))
        .collect()
}

pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}

fn escape_attr(s: &str) -> String {
    s.replace('"', "&quot;")
}

/// Identifiers introduced by an `{#each}` item pattern or snippet parameters.
pub fn pattern_names(pattern: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth_angle = 0;
    let mut after_colon_type = false;
    let mut cur = String::new();
    let flush = |cur: &mut String, names: &mut Vec<String>, skip: bool| {
        if !cur.is_empty() && !skip && !cur.as_bytes()[0].is_ascii_digit() {
            names.push(std::mem::take(cur));
        }
        cur.clear();
    };
    for c in pattern.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            cur.push(c);
            continue;
        }
        flush(&mut cur, &mut names, after_colon_type || depth_angle > 0);
        match c {
            '<' => depth_angle += 1,
            '>' => depth_angle -= 1,
            // In snippet params `a: Type` the part after ':' is a type until ',' or ')'.
            ':' if !pattern.trim_start().starts_with('{') => after_colon_type = true,
            ',' | ')' => after_colon_type = false,
            _ => {}
        }
    }
    flush(&mut cur, &mut names, after_colon_type || depth_angle > 0);
    names
}

struct BlockBuilder {
    html: String,
    bindings: Vec<BindingIr>,
}

impl<'c, 'd> Lowerer<'c, 'd> {
    /// A block that is drawn where it is written.
    fn lower_fragment(&mut self, frag: &Fragment, locals: &[String]) -> BlockId {
        let namespace = self.namespace.or_else(|| namespace::of_tags(frag));
        self.lower_fragment_in(namespace, frag, locals)
    }

    /// A block that is drawn elsewhere (a snippet, what a component is given): its tags know
    /// better than the place it is written in.
    fn lower_loose(&mut self, frag: &Fragment, locals: &[String]) -> BlockId {
        let namespace = namespace::of_tags(frag).or(self.namespace);
        self.lower_fragment_in(namespace, frag, locals)
    }

    fn lower_fragment_in(
        &mut self,
        namespace: Option<Namespace>,
        frag: &Fragment,
        locals: &[String],
    ) -> BlockId {
        let outer = std::mem::replace(&mut self.namespace, namespace);
        let id = self.blocks.len() as BlockId;
        self.blocks.push(BlockIr {
            id,
            html: String::new(),
            namespace: namespace.unwrap_or_default(),
            locals: locals.to_vec(),
            bindings: Vec::new(),
        });
        let mut b = BlockBuilder {
            html: String::new(),
            bindings: Vec::new(),
        };
        self.emit_children(&frag.nodes, &[], &mut b, locals);
        let block = &mut self.blocks[id as usize];
        block.html = b.html;
        block.bindings = b.bindings;
        self.namespace = outer;
        id
    }

    fn expr(&mut self, e: &Expr, locals: &[String]) -> ExprIr {
        self.ctx.expr_ir(e, locals, self.diags)
    }

    fn emit_children(
        &mut self,
        nodes: &[Node],
        parent: &[u32],
        b: &mut BlockBuilder,
        locals: &[String],
    ) {
        let nodes = significant(nodes);
        let mut idx: u32 = 0;
        let mut last_was_text = false;
        let child_path = |idx: u32| {
            let mut p = parent.to_vec();
            p.push(idx);
            p
        };

        for node in nodes {
            match node {
                Node::Text { data, .. } => {
                    b.html.push_str(&collapse_ws(data));
                    if !last_was_text {
                        idx += 1;
                    }
                    last_was_text = true;
                    continue;
                }
                Node::Expr { expr, span } => {
                    b.html.push_str("<!>");
                    let value = self.expr(expr, locals);
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::Text { value },
                        span: *span,
                    });
                }
                Node::Element(el) if el.kind == ElementKind::Html => {
                    self.emit_element(el, &child_path(idx), b, locals);
                }
                Node::Element(el) => {
                    b.html.push_str("<!>");
                    let props = el
                        .attrs
                        .iter()
                        .filter_map(|a| self.component_prop(a, locals))
                        .collect();
                    let children = if significant(&el.children.nodes).is_empty() {
                        None
                    } else {
                        Some(self.lower_loose(&el.children, locals))
                    };
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::Component {
                            name: el.name.clone(),
                            props,
                            children,
                        },
                        span: el.span,
                    });
                }
                Node::If(block) => {
                    b.html.push_str("<!>");
                    let branches = block
                        .branches
                        .iter()
                        .map(|br| IfBranchIr {
                            test: self.expr(&br.test, locals),
                            block: self.lower_fragment(&br.body, locals),
                        })
                        .collect();
                    let alternate = block
                        .alternate
                        .as_ref()
                        .map(|f| self.lower_fragment(f, locals));
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::If {
                            branches,
                            alternate,
                        },
                        span: block.span,
                    });
                }
                Node::Each(each) => {
                    b.html.push_str("<!>");
                    let list = self.expr(&each.list, locals);
                    let mut inner = locals.to_vec();
                    inner.extend(pattern_names(&each.item));
                    if let Some(i) = &each.index {
                        inner.push(i.clone());
                    }
                    let key = each.key.as_ref().map(|k| self.expr(k, &inner));
                    if each.key.is_none() {
                        self.diags.push(
                            Diagnostic::warning("WF301", "{#each} has no key", each.span)
                                .with_help("with a key like `{#each items as item (item.id)}`, DOM nodes are reused when the list is reordered"),
                        );
                    }
                    let block = self.lower_fragment(&each.body, &inner);
                    let fallback = each
                        .fallback
                        .as_ref()
                        .map(|f| self.lower_fragment(f, locals));
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::Each {
                            list,
                            item: each.item.clone(),
                            index: each.index.clone(),
                            key,
                            block,
                            fallback,
                        },
                        span: each.span,
                    });
                }
                Node::Await(aw) => {
                    b.html.push_str("<!>");
                    let promise = self.expr(&aw.promise, locals);
                    let pending = aw
                        .pending
                        .as_ref()
                        .filter(|f| !significant(&f.nodes).is_empty())
                        .map(|f| self.lower_fragment(f, locals));
                    let branch = |br: &Option<wingfold_syntax::AwaitBranch>, this: &mut Self| {
                        br.as_ref().map(|br| {
                            let mut inner = locals.to_vec();
                            inner.extend(pattern_names(&br.pattern));
                            (br.pattern.clone(), this.lower_fragment(&br.body, &inner))
                        })
                    };
                    let then = branch(&aw.then, self);
                    let catch = branch(&aw.catch, self);
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::Await {
                            promise,
                            pending,
                            then,
                            catch,
                        },
                        span: aw.span,
                    });
                }
                Node::Snippet(s) => {
                    let mut inner = locals.to_vec();
                    inner.extend(pattern_names(&s.params));
                    let block = self.lower_loose(&s.body, &inner);
                    self.snippets.push(SnippetIr {
                        name: s.name.clone(),
                        params: s.params.clone(),
                        block,
                    });
                    // Snippets produce no DOM where they are declared.
                    continue;
                }
                Node::Render { expr, span } => {
                    b.html.push_str("<!>");
                    let call = self.expr(expr, locals);
                    b.bindings.push(BindingIr {
                        path: child_path(idx),
                        kind: BindingKind::Render { call },
                        span: *span,
                    });
                }
            }
            idx += 1;
            last_was_text = false;
        }
    }

    fn component_prop(&mut self, a: &Attr, locals: &[String]) -> Option<PropBindingIr> {
        let lit = |v: &str| ExprIr {
            code: format!("{v:?}"),
            deps: vec![],
            placement: Placement::Wasm,
        };
        Some(match a {
            Attr::Static { name, value, .. } => PropBindingIr {
                name: name.clone(),
                value: value.as_deref().map(lit).unwrap_or(ExprIr {
                    code: "true".into(),
                    deps: vec![],
                    placement: Placement::Wasm,
                }),
            },
            Attr::Dynamic { name, expr, .. } => PropBindingIr {
                name: name.clone(),
                value: self.expr(expr, locals),
            },
            Attr::Interpolated { name, parts, span } => PropBindingIr {
                name: name.clone(),
                value: self.interpolated(parts, *span, locals),
            },
            Attr::Bind { prop, expr, .. } => PropBindingIr {
                name: format!("bind:{prop}"),
                value: self.expr(expr, locals),
            },
            Attr::Spread { expr, .. } => PropBindingIr {
                name: "...".into(),
                value: self.expr(expr, locals),
            },
        })
    }

    /// `class="a {b} c"` → the template literal `` `a ${b} c` ``.
    fn interpolated(&mut self, parts: &[ValuePart], span: Span, locals: &[String]) -> ExprIr {
        let mut code = String::from("`");
        for p in parts {
            match p {
                ValuePart::Text { data } => {
                    code.push_str(&data.replace('`', "\\`").replace("${", "\\${"))
                }
                ValuePart::Expr { expr } => {
                    code.push_str("${");
                    code.push_str(&expr.code);
                    code.push('}');
                }
            }
        }
        code.push('`');
        self.expr(&Expr { code, span }, locals)
    }

    fn emit_element(
        &mut self,
        el: &Element,
        path: &[u32],
        b: &mut BlockBuilder,
        locals: &[String],
    ) {
        b.html.push('<');
        b.html.push_str(&el.name);

        let own = b.bindings.len();
        let mut class_handled = false;
        let folded = fold_class_directives(&el.attrs);
        for a in folded.as_deref().unwrap_or(&el.attrs) {
            match a {
                Attr::Static { name, value, .. } => {
                    let mut value = value.clone();
                    if name == "class" {
                        if let Some(sc) = &self.scope_class {
                            value = Some(
                                format!("{} {sc}", value.unwrap_or_default())
                                    .trim()
                                    .to_string(),
                            );
                        }
                        class_handled = true;
                    }
                    b.html.push(' ');
                    b.html.push_str(name);
                    if let Some(v) = value {
                        b.html.push_str("=\"");
                        b.html.push_str(&escape_attr(&v));
                        b.html.push('"');
                    }
                }
                Attr::Dynamic { name, expr, span } => {
                    if let Some(event) = name.strip_prefix("on").filter(|e| !e.is_empty()) {
                        let handler = self.expr(expr, locals);
                        b.bindings.push(BindingIr {
                            path: path.to_vec(),
                            kind: BindingKind::Event {
                                event: event.to_string(),
                                handler,
                            },
                            span: *span,
                        });
                    } else {
                        let mut value = self.expr(expr, locals);
                        if name == "class" {
                            class_handled = true;
                            if let Some(sc) = &self.scope_class {
                                value.code = format!("({}) + \" {sc}\"", value.code);
                            }
                        }
                        b.bindings.push(BindingIr {
                            path: path.to_vec(),
                            kind: BindingKind::Attr {
                                name: name.clone(),
                                value,
                            },
                            span: *span,
                        });
                    }
                }
                Attr::Interpolated { name, parts, span } => {
                    let mut value = self.interpolated(parts, *span, locals);
                    if name == "class" {
                        class_handled = true;
                        if let Some(sc) = &self.scope_class {
                            value.code = format!("{} + \" {sc}\"", value.code);
                        }
                    }
                    b.bindings.push(BindingIr {
                        path: path.to_vec(),
                        kind: BindingKind::Attr {
                            name: name.clone(),
                            value,
                        },
                        span: *span,
                    });
                }
                Attr::Bind { prop, expr, span } => {
                    let target = self.expr(expr, locals);
                    let root = expr.code.split(['.', '[']).next().unwrap_or("").trim();
                    let is_state = self
                        .ctx
                        .signal_kinds
                        .get(root)
                        .is_some_and(|k| *k == SignalKind::State)
                        || locals.iter().any(|l| l == root);
                    if !is_state {
                        self.diags.push(Diagnostic::error(
                            "WF102",
                            format!(
                                "bind:{prop} takes a $state variable (`{}` is not a $state)",
                                expr.code
                            ),
                            *span,
                        ));
                    }
                    b.bindings.push(BindingIr {
                        path: path.to_vec(),
                        kind: BindingKind::Bind {
                            prop: prop.clone(),
                            target,
                        },
                        span: *span,
                    });
                }
                Attr::Spread { expr, span } => {
                    let value = self.expr(expr, locals);
                    b.bindings.push(BindingIr {
                        path: path.to_vec(),
                        kind: BindingKind::Spread { value },
                        span: *span,
                    });
                }
            }
        }
        if !class_handled {
            if let Some(sc) = &self.scope_class {
                b.html.push_str(&format!(" class=\"{sc}\""));
            }
        }
        b.html.push('>');
        let select = if el.name == "select" {
            split_select(&mut b.bindings, own)
        } else {
            vec![]
        };

        if el.self_closing && !el.children.nodes.is_empty() {
            unreachable!("self-closing elements have no children");
        }
        let void = matches!(
            el.name.as_str(),
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "source"
                | "track"
                | "wbr"
        );
        if void {
            return;
        }

        let kids = significant(&el.children.nodes);
        if let [Node::Expr { expr, span }] = kids.as_slice() {
            // Sole dynamic child: write textContent, no anchor needed.
            let value = self.expr(expr, locals);
            b.bindings.push(BindingIr {
                path: path.to_vec(),
                kind: BindingKind::ElementText { value },
                span: *span,
            });
        } else {
            let inside = namespace::inside(el, self.namespace);
            let outer = self.namespace.replace(inside);
            self.emit_children(&el.children.nodes, path, b, locals);
            self.namespace = outer;
        }
        b.bindings.extend(select);
        b.html.push_str("</");
        b.html.push_str(&el.name);
        b.html.push('>');
    }
}

/// Takes what chooses the options of a `<select>` out of its own bindings (from `own` on), to be
/// put after those of its content.
fn split_select(bindings: &mut Vec<BindingIr>, own: usize) -> Vec<BindingIr> {
    let mut select = Vec::new();
    for bind in bindings.split_off(own) {
        let (value, from) = match &bind.kind {
            BindingKind::Attr { name, value } if name == "value" => (value, SelectFrom::Value),
            BindingKind::Bind { prop, target } if prop == "value" => (target, SelectFrom::Bind),
            BindingKind::Spread { value } => (value, SelectFrom::Spread),
            _ => {
                bindings.push(bind);
                continue;
            }
        };
        select.push(BindingIr {
            path: bind.path.clone(),
            kind: BindingKind::Select {
                value: value.clone(),
                from,
            },
            span: bind.span,
        });
        if from == SelectFrom::Spread {
            bindings.push(bind); // its other attributes
        }
    }
    select
}

/// `class:done={t.done}` (and the shorthand `class:done`) folded into one
/// dynamic `class` attribute with the element's own class:
/// `class="item" class:done={d}` → `class={"item" + (d ? " done" : "")}`.
/// Client and server both use it, so they render the same classes. None: no directives.
pub fn fold_class_directives(attrs: &[Attr]) -> Option<Vec<Attr>> {
    let directive = |a: &Attr| match a {
        Attr::Static { name, .. } | Attr::Dynamic { name, .. } => name
            .strip_prefix("class:")
            .filter(|n| !n.is_empty())
            .map(str::to_string),
        _ => None,
    };
    if !attrs.iter().any(|a| directive(a).is_some()) {
        return None;
    }
    let mut base = String::from("\"\"");
    let mut toggles = String::new();
    let mut span = None;
    let mut out = Vec::new();
    for a in attrs {
        if let Some(cls) = directive(a) {
            let (cond, sp) = match a {
                Attr::Dynamic { expr, span, .. } => (expr.code.clone(), *span),
                Attr::Static { span, .. } => (cls.clone(), *span),
                _ => unreachable!(),
            };
            span.get_or_insert(sp);
            toggles.push_str(&format!(" + (({cond}) ? \" {cls}\" : \"\")"));
            continue;
        }
        match a {
            Attr::Static {
                name,
                value,
                span: sp,
            } if name == "class" => {
                let v = value.as_deref().unwrap_or("");
                base = format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""));
                span.get_or_insert(*sp);
            }
            Attr::Dynamic {
                name,
                expr,
                span: sp,
            } if name == "class" => {
                base = format!("(({}) ?? \"\")", expr.code);
                span.get_or_insert(*sp);
            }
            Attr::Interpolated {
                name,
                parts,
                span: sp,
            } if name == "class" => {
                let mut code = String::from("`");
                for p in parts {
                    match p {
                        ValuePart::Text { data } => {
                            code.push_str(&data.replace('`', "\\`").replace("${", "\\${"))
                        }
                        ValuePart::Expr { expr } => {
                            code.push_str("${");
                            code.push_str(&expr.code);
                            code.push('}');
                        }
                    }
                }
                code.push('`');
                base = code;
                span.get_or_insert(*sp);
            }
            other => out.push(other.clone()),
        }
    }
    let span = span.unwrap();
    out.push(Attr::Dynamic {
        name: "class".into(),
        expr: Expr {
            code: format!("{base}{toggles}"),
            span,
        },
        span,
    });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ok(src: &str) -> (ComponentIr, Vec<Diagnostic>) {
        let out = build(src, "Test");
        assert!(!out.has_errors(), "{:#?}", out.diagnostics);
        (out.ir.unwrap(), out.diagnostics)
    }

    fn codes(d: &[Diagnostic]) -> Vec<&'static str> {
        d.iter().map(|d| d.code).collect()
    }

    #[test]
    fn static_html_and_paths() {
        let (ir, _) = build_ok(
            r#"<script>let n = $state<i32>(0); let s = $state("x")</script>
<div class="box">
  <h1>Hello {s}!</h1>
  <p>{n}</p>
  <button onclick={() => n++}>+</button>
</div>"#,
        );
        let root = &ir.template.blocks[ir.template.root as usize];
        assert_eq!(
            root.html,
            r#"<div class="box"><h1>Hello <!>!</h1><p></p><button>+</button></div>"#
        );
        let kinds: Vec<(&Vec<u32>, &str)> = root
            .bindings
            .iter()
            .map(|b| {
                (
                    &b.path,
                    match &b.kind {
                        BindingKind::Text { .. } => "text",
                        BindingKind::ElementText { .. } => "el-text",
                        BindingKind::Event { .. } => "event",
                        _ => "other",
                    },
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                (&vec![0, 0, 1], "text"),
                (&vec![0, 1], "el-text"),
                (&vec![0, 2], "event")
            ]
        );
        let BindingKind::Text { value } = &root.bindings[0].kind else {
            panic!()
        };
        assert_eq!(value.deps, [1]);
        let BindingKind::Event { event, handler } = &root.bindings[2].kind else {
            panic!()
        };
        assert_eq!(event, "click");
        assert!(handler.placement.is_wasm());
    }

    #[test]
    fn derived_deps_and_js_warning() {
        let (ir, d) = build_ok(
            r#"<script>
let price = $state(100)
let qty = $state<i32>(1)
let total = $derived(price * qty)
let stamp = $derived(Date.now() + total)
</script>
<p>{total}</p>"#,
        );
        assert_eq!(ir.signals[2].deps, [0, 1]);
        assert!(ir.signals[2].placement.is_wasm());
        assert_eq!(ir.signals[3].deps, [2]);
        assert!(!ir.signals[3].placement.is_wasm());
        assert_eq!(codes(&d), ["WF201"]);
    }

    #[test]
    fn host_rules() {
        let out = build(
            r#"<script lang="ts" host>
export async function load() { return (await fetch("/api")).json() }
export function double(x: number) { return x * 2 }
</script>
<script>
let n = $state(0)
async function refresh() { n = await load() }
</script>
<p>{double(n)}</p>"#,
            "T",
        );
        let c = codes(&out.diagnostics);
        assert!(
            c.contains(&"WF203"),
            "pure host function should be flagged: {c:?}"
        );
        assert!(
            c.contains(&"WF202"),
            "refresh uses await and a host function: {c:?}"
        );
        let ir = out.ir.unwrap();
        let BindingKind::ElementText { value } = &ir.template.blocks[0].bindings[0].kind else {
            panic!()
        };
        assert!(!value.placement.is_wasm(), "calls a host function");
    }

    #[test]
    fn host_runes_are_errors() {
        let out = build("<script host>export const x = $state(1)</script>", "T");
        assert!(out.has_errors());
        assert_eq!(out.diagnostics[0].code, "WF101");
    }

    #[test]
    fn control_flow_blocks() {
        let (ir, d) = build_ok(
            r#"<script>
let { todos }: { todos: Todo[] } = $props()
let show = $state(true)
</script>
<ul>
  {#each todos as t, i (t.id)}
    <li class={t.done ? "done" : ""}>{i}: {t.title}</li>
  {:else}
    <li>none</li>
  {/each}
</ul>
{#if show}<p>on</p>{:else}<p>off</p>{/if}"#,
        );
        assert!(d.is_empty(), "{d:?}");
        let root = &ir.template.blocks[ir.template.root as usize];
        assert_eq!(root.html, "<ul><!></ul><!>");
        let BindingKind::Each {
            list,
            key,
            block,
            fallback,
            ..
        } = &root.bindings[0].kind
        else {
            panic!()
        };
        assert_eq!(list.deps, [0]);
        assert_eq!(
            key.as_ref().unwrap().deps,
            Vec::<u32>::new(),
            "t is a local, not a signal"
        );
        assert!(fallback.is_some());
        let body = &ir.template.blocks[*block as usize];
        assert_eq!(body.locals, ["t", "i"]);
        assert_eq!(body.html, "<li><!>: <!></li>");
        let BindingKind::If {
            branches,
            alternate,
        } = &root.bindings[1].kind
        else {
            panic!()
        };
        assert_eq!(branches[0].test.deps, [1]);
        assert!(alternate.is_some());
    }

    #[test]
    fn each_without_key_warns() {
        let (_, d) =
            build_ok("<script>let xs = $state<i32[]>([])</script>{#each xs as x}<i>{x}</i>{/each}");
        assert_eq!(codes(&d), ["WF301"]);
    }

    #[test]
    fn bind_requires_state() {
        let out = build("<script>let a = $state(''); let b = $derived(a + '!')</script><input bind:value={a} /><input bind:value={b} />", "T");
        let c = codes(&out.diagnostics);
        assert_eq!(c, ["WF102"]);
    }

    #[test]
    fn components_snippets_and_render() {
        let (ir, _) = build_ok(
            r#"<script>let { header }: { header: Snippet } = $props(); let n = $state(1)</script>
{#snippet row(label: string)}<td>{label} {n}</td>{/snippet}
{@render header()}
<Card title="x" count={n}><b>child</b></Card>"#,
        );
        assert_eq!(ir.template.snippets[0].name, "row");
        let sn = &ir.template.blocks[ir.template.snippets[0].block as usize];
        assert_eq!(sn.locals, ["label"]);
        let root = &ir.template.blocks[ir.template.root as usize];
        assert_eq!(root.html, "<!><!>");
        let BindingKind::Component {
            name,
            props,
            children,
        } = &root.bindings[1].kind
        else {
            panic!()
        };
        assert_eq!(name, "Card");
        assert_eq!(props[0].value.code, "\"x\"");
        assert_eq!(props[1].value.deps, [1]);
        assert!(children.is_some());
    }

    #[test]
    fn scoped_style_adds_class() {
        let (ir, _) = build_ok(r#"<p class="a">x</p><span>y</span><style>p{color:red}</style>"#);
        let sc = ir.style.as_ref().unwrap().scope_class.clone();
        let html = &ir.template.blocks[0].html;
        assert_eq!(
            html,
            &format!(r#"<p class="a {sc}">x</p><span class="{sc}">y</span>"#)
        );
    }

    #[test]
    fn unknown_types_go_to_js() {
        let (ir, d) = build_ok("<script>let m = $state<Map<string, i32>>(new Map())</script>");
        assert!(!ir.signals[0].placement.is_wasm());
        assert_eq!(codes(&d), ["WF204"]);
    }

    #[test]
    fn imported_wf_ts_values_are_signals() {
        let (ir, _) = build_ok(
            r#"<script>import { todos } from "./todos.wf.ts"
let n = $derived(todos.length)
function add() { todos.push({ id: 1 }) }</script><p>{n}</p>"#,
        );
        let todos = ir.signals.iter().find(|s| s.name == "todos").unwrap();
        assert_eq!(todos.kind, SignalKind::Imported);
        assert_eq!(ir.signals[0].deps, [todos.id]);
        assert_eq!(ir.functions[0].writes, [todos.id]);
    }

    #[test]
    fn pattern_names_works() {
        assert_eq!(pattern_names("t"), ["t"]);
        assert_eq!(pattern_names("{ id, title }"), ["id", "title"]);
        assert_eq!(pattern_names("item: Todo, i: i32"), ["item", "i"]);
        assert_eq!(pattern_names("m: Map<string, i32>"), ["m"]);
    }
}
