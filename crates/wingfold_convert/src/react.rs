//! React function components (.jsx / .tsx) → Wingfold components (.wf).
//!
//! What is converted (a subset; the rest is reported):
//!   function Card({ title, children }: Props) / const Card = (props) => …
//!                                   → let { … }: Props = $props()  (props.x → x)
//!   const [x, setX] = useState(v)   → let x = $state(v); setX(v) → x = v,
//!                                     setX(p => p + 1) → x = x + 1
//!   useReducer(reducer, init)       → $state and a dispatch function
//!   useMemo(() => e, deps)          → $derived(e); useCallback(fn) → the function
//!   useRef: on an element (ref={r}) → $state + bind:this, r.current → r;
//!           otherwise a plain { current } box
//!   useEffect / useLayoutEffect     → $effect (WF701 when the deps differ)
//!   useContext(C) / <C.Provider>    → $context.get("C") / $context.set("C", v)
//!   const total = expr of state     → let total = $derived(expr)
//!   if (c) return <A/>; return <B/> → {#if c}A{:else}B{/if}
//! JSX:
//!   cond && <X/>, c ? <A/> : <B/>   → {#if}
//!   list.map((x, i) => <li key={k}>) → {#each list as x, i (k)}
//!   className / htmlFor / onClick / style={{…}} / ref → class / for / onclick / style="…" / bind:this
//!   value + onChange={e => setX(e.target.value)} → bind:value
//!   {children}, a ReactNode prop    → {@render children?.()}
//!   a JSX prop (icon={<I/>}), a render prop → a top-level {#snippet} passed as a prop
//! Not converted (WF702): class components, custom hooks, HOCs, cloneElement,
//! Children, portals, dangerouslySetInnerHTML, JSX kept in variables, …

use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use regex::Regex;

use crate::js::{
    self, attr_value, dedent, kebab, react_types, sp, text, unparen, Rewrite, Rewriter,
};
use crate::{issue, Code, Converted, Issue};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
const ATTRS: &[(&str, &str)] = &[
    ("className", "class"),
    ("htmlFor", "for"),
    ("defaultValue", "value"),
    ("defaultChecked", "checked"),
    ("tabIndex", "tabindex"),
    ("readOnly", "readonly"),
    ("autoFocus", "autofocus"),
    ("autoComplete", "autocomplete"),
    ("maxLength", "maxlength"),
    ("minLength", "minlength"),
    ("colSpan", "colspan"),
    ("rowSpan", "rowspan"),
    ("crossOrigin", "crossorigin"),
    ("srcSet", "srcset"),
    ("encType", "enctype"),
    ("spellCheck", "spellcheck"),
    ("contentEditable", "contenteditable"),
    ("strokeWidth", "stroke-width"),
    ("strokeLinecap", "stroke-linecap"),
    ("strokeLinejoin", "stroke-linejoin"),
    ("strokeDasharray", "stroke-dasharray"),
    ("fillRule", "fill-rule"),
    ("clipRule", "clip-rule"),
    ("fillOpacity", "fill-opacity"),
    ("strokeOpacity", "stroke-opacity"),
    ("stopColor", "stop-color"),
    ("xlinkHref", "href"),
];
const KEEP_CASE: &[&str] = &[
    "viewBox",
    "preserveAspectRatio",
    "gradientUnits",
    "gradientTransform",
    "patternUnits",
];
/// CSS properties whose numbers have no unit (React adds px to the rest).
const UNITLESS: &[&str] = &[
    "opacity",
    "zIndex",
    "fontWeight",
    "flex",
    "flexGrow",
    "flexShrink",
    "lineHeight",
    "order",
    "zoom",
    "gridRow",
    "gridColumn",
    "tabSize",
    "orphans",
    "widows",
    "columnCount",
    "fillOpacity",
    "strokeOpacity",
];
const HOOKS_TODO: &[&str] = &[
    "useTransition",
    "useDeferredValue",
    "useSyncExternalStore",
    "useImperativeHandle",
    "useInsertionEffect",
    "useOptimistic",
    "useActionState",
    "useFormStatus",
];

/// A component's function: declared or an arrow.
#[derive(Clone, Copy)]
enum Func<'b, 'a> {
    F(&'b Function<'a>),
    A(&'b ArrowFunctionExpression<'a>),
}

impl<'b, 'a> Func<'b, 'a> {
    fn params(&self) -> &'b FormalParameters<'a> {
        match self {
            Func::F(f) => &f.params,
            Func::A(f) => &f.params,
        }
    }
    fn span(&self) -> Span {
        match self {
            Func::F(f) => f.span,
            Func::A(f) => f.span,
        }
    }
    /// Its statements, or the expression it returns (`() => <div/>`).
    fn body(&self) -> Result<&'b FunctionBody<'a>, &'b Expression<'a>> {
        match self {
            Func::F(f) => Ok(f.body.as_ref().expect("a function with a body")),
            Func::A(f) => match js::arrow_expr(f) {
                Some(e) => Err(e),
                None => Ok(js::arrow_block(f).unwrap()),
            },
        }
    }
}

struct Component<'b, 'a> {
    name: String,
    func: Func<'b, 'a>,
}

fn is_jsx(e: &Expression) -> bool {
    matches!(
        unparen(e),
        Expression::JSXElement(_) | Expression::JSXFragment(_)
    )
}

fn upper(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

fn pascal_base(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in s.chars() {
        if c == '-' || c == '_' || c == '.' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn component_fn<'b, 'a>(
    e: &'b Expression<'a>,
    issues: &mut Vec<Issue>,
    src: &str,
) -> Option<Func<'b, 'a>> {
    match unparen(e) {
        Expression::ArrowFunctionExpression(f) => Some(Func::A(f)),
        Expression::FunctionExpression(f) if f.body.is_some() => Some(Func::F(f)),
        // memo(…) / forwardRef(…) / React.memo(…)
        Expression::CallExpression(c) => {
            let callee = match &c.callee {
                Expression::Identifier(i) => i.name.to_string(),
                Expression::StaticMemberExpression(m) => m.property.name.to_string(),
                _ => return None,
            };
            if callee != "memo" && callee != "forwardRef" {
                return None;
            }
            if callee == "forwardRef" {
                let (s, e) = sp(c.span);
                issues.push(issue(Code::WF702, "forwardRef cannot be converted (the ref is not taken)", Some("components cannot take bind:this in Wingfold; if the parent needs the element, pass it with a callback"), s, e));
            }
            let _ = src;
            component_fn(c.arguments.first()?.as_expression()?, issues, src)
        }
        _ => None,
    }
}

pub fn convert(src: &str, file: &str) -> Vec<Converted> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx()).parse();
    let prog = &ret.program;
    let base = crate::re(r"\.(jsx|tsx|js|ts)$")
        .replace(file.rsplit(['/', '\\']).next().unwrap_or(file), "")
        .into_owned();
    let mut file_issues: Vec<Issue> = Vec::new();
    let mut comps: Vec<Component> = Vec::new();
    let mut contexts: HashMap<String, Option<String>> = HashMap::new();
    let mut shared: Vec<&Statement> = Vec::new();

    for st in &prog.body {
        // What the statement declares (an export's declaration).
        let (decl_fn, decl_class, decl_var): (
            Option<&Function>,
            Option<&Class>,
            Option<&VariableDeclaration>,
        ) = match st {
            Statement::FunctionDeclaration(f) => (Some(f), None, None),
            Statement::ClassDeclaration(c) => (None, Some(c), None),
            Statement::VariableDeclaration(v) => (None, None, Some(v)),
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::FunctionDeclaration(f) => (Some(&**f), None, None),
                Declaration::ClassDeclaration(c) => (None, Some(&**c), None),
                Declaration::VariableDeclaration(v) => (None, None, Some(&**v)),
                _ => (None, None, None),
            },
            Statement::ExportDefaultDeclaration(e) => match &e.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) => (Some(f), None, None),
                ExportDefaultDeclarationKind::ClassDeclaration(c) => (None, Some(c), None),
                _ => (None, None, None),
            },
            _ => (None, None, None),
        };
        let is_default = matches!(st, Statement::ExportDefaultDeclaration(_));
        if let Some(c) = decl_class {
            if c.heritage.is_some() {
                let (s, e) = sp(c.span);
                file_issues.push(issue(
                    Code::WF702,
                    format!(
                        "a class component ({}) cannot be converted",
                        c.id.as_ref()
                            .map(|i| i.name.to_string())
                            .unwrap_or_else(|| "default".into())
                    ),
                    Some("turn it into a function component, then convert"),
                    s,
                    e,
                ));
                continue;
            }
        }
        if let Some(f) = decl_fn {
            let name = f.id.as_ref().map(|i| i.name.to_string());
            if f.body.is_some()
                && (name.as_deref().is_some_and(upper) || (is_default && name.is_none()))
            {
                comps.push(Component {
                    name: name.unwrap_or_else(|| pascal_base(&base)),
                    func: Func::F(f),
                });
                continue;
            }
        }
        if let Statement::ExportDefaultDeclaration(e) = st {
            if let Some(ex) = e.declaration.as_expression() {
                if let Some(func) = component_fn(ex, &mut file_issues, src) {
                    comps.push(Component {
                        name: pascal_base(&base),
                        func,
                    });
                    continue;
                }
                // export default Card (declared above): nothing to keep.
                if matches!(ex, Expression::Identifier(_)) {
                    continue;
                }
            }
        }
        if let Some(v) = decl_var.filter(|v| v.declarations.len() == 1) {
            let d = &v.declarations[0];
            let name = match &d.id {
                BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                _ => None,
            };
            if let (Some(n), Some(init)) = (&name, &d.init) {
                if upper(n) {
                    if let Some(func) = component_fn(init, &mut file_issues, src) {
                        comps.push(Component {
                            name: n.clone(),
                            func,
                        });
                        continue;
                    }
                }
                // const ThemeContext = createContext("light")
                if let Expression::CallExpression(c) = unparen(init) {
                    let callee = text(src, c.callee.span());
                    if callee == "createContext" || callee.ends_with(".createContext") {
                        contexts.insert(
                            n.clone(),
                            c.arguments.first().map(|a| text(src, a.span()).to_string()),
                        );
                        continue;
                    }
                }
            }
        }
        shared.push(st);
    }
    if comps.is_empty() {
        file_issues.push(issue(
            Code::WF702,
            "no function component found",
            Some("only functions that start with a capital letter and return JSX are converted"),
            0,
            0,
        ));
        return vec![Converted {
            name: base,
            code: String::new(),
            issues: file_issues,
        }];
    }
    let single = comps.len() == 1;
    let names: HashSet<String> = comps.iter().map(|c| c.name.clone()).collect();
    let mut out = Vec::new();
    for (i, c) in comps.iter().enumerate() {
        let mut issues = if i == 0 {
            std::mem::take(&mut file_issues)
        } else {
            Vec::new()
        };
        let code = ComponentOut::new(src, c, &shared, &contexts, &names, &mut issues).convert();
        out.push(Converted {
            name: if single { base.clone() } else { c.name.clone() },
            code,
            issues,
        });
    }
    out
}

struct ComponentOut<'c, 'b, 'a> {
    src: &'c str,
    c: &'c Component<'b, 'a>,
    shared: &'c [&'b Statement<'a>],
    contexts: &'c HashMap<String, Option<String>>,
    siblings: &'c HashSet<String>,
    issues: &'c mut Vec<Issue>,
    r: Rewrite,
    /// Names whose value changes (props, $state, $derived): an expression of them is $derived.
    reactive: HashSet<String>,
    /// Props that are JSX (ReactNode / children): rendered with {@render}.
    snippets: HashSet<String>,
    /// useRef boxes put on elements: $state + bind:this.
    dom_refs: HashSet<String>,
    script: Vec<String>,
    provides: Vec<String>,
    /// {#snippet}s for JSX props, written at the top level.
    hoisted: Vec<String>,
    /// Names a .map() brings into the JSX below it.
    scope: Vec<String>,
    markup_text: String,
}

/// Finds things under a node.
#[derive(Default)]
struct Finder {
    jsx: bool,
    idents: Vec<String>,
    refs: Vec<String>,
    /// `props.x`: the names; `props` alone: true.
    props: Option<String>,
    props_used: Vec<String>,
    props_whole: bool,
}

impl<'a> Visit<'a> for Finder {
    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        self.jsx = true;
        walk::walk_jsx_element(self, it);
    }
    fn visit_jsx_fragment(&mut self, it: &JSXFragment<'a>) {
        self.jsx = true;
        walk::walk_jsx_fragment(self, it);
    }
    fn visit_jsx_attribute(&mut self, it: &JSXAttribute<'a>) {
        if let (JSXAttributeName::Identifier(n), Some(JSXAttributeValue::ExpressionContainer(c))) =
            (&it.name, &it.value)
        {
            if n.name == "ref" {
                if let Some(Expression::Identifier(i)) = c.expression.as_expression() {
                    self.refs.push(i.name.to_string());
                }
            }
        }
        walk::walk_jsx_attribute(self, it);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.idents.push(it.name.to_string());
        if self.props.as_deref() == Some(it.name.as_str()) {
            self.props_whole = true;
        }
    }
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if let (Some(p), Expression::Identifier(o)) = (&self.props, &it.object) {
            if o.name == p.as_str() {
                let n = it.property.name.to_string();
                if !self.props_used.contains(&n) {
                    self.props_used.push(n);
                }
                return;
            }
        }
        walk::walk_static_member_expression(self, it);
    }
}

fn find_expr(e: &Expression) -> Finder {
    let mut f = Finder::default();
    f.visit_expression(e);
    f
}

fn find_stmt(s: &Statement) -> Finder {
    let mut f = Finder::default();
    f.visit_statement(s);
    f
}

fn hook_name(call: &CallExpression) -> Option<String> {
    match &call.callee {
        Expression::Identifier(i) => Some(i.name.to_string()),
        Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(o) if o.name == "React") => {
            Some(m.property.name.to_string())
        }
        _ => None,
    }
}

fn word(s: &str) -> Regex {
    crate::re(&format!(r"\b{}\b", regex::escape(s)))
}

fn idents(s: &str) -> Vec<String> {
    crate::re(r"[A-Za-z_$][\w$]*")
        .find_iter(s)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// A binding's text without its type annotation.
fn untyped(src: &str, p: &FormalParameter) -> String {
    text(src, p.pattern.span()).to_string()
}

impl<'c, 'b, 'a> ComponentOut<'c, 'b, 'a> {
    fn new(
        src: &'c str,
        c: &'c Component<'b, 'a>,
        shared: &'c [&'b Statement<'a>],
        contexts: &'c HashMap<String, Option<String>>,
        siblings: &'c HashSet<String>,
        issues: &'c mut Vec<Issue>,
    ) -> Self {
        ComponentOut {
            src,
            c,
            shared,
            contexts,
            siblings,
            issues,
            r: Rewrite::default(),
            reactive: HashSet::new(),
            snippets: ["children".to_string()].into_iter().collect(),
            dom_refs: HashSet::new(),
            script: Vec::new(),
            provides: Vec::new(),
            hoisted: Vec::new(),
            scope: Vec::new(),
            markup_text: String::new(),
        }
    }

    fn s(&self, sp: Span) -> &'c str {
        text(self.src, sp)
    }

    fn warn(&mut self, code: Code, message: impl Into<String>, help: Option<&str>, at: Span) {
        let (s, e) = sp(at);
        self.issues.push(issue(code, message, help, s, e));
    }

    /// An expression with the component's rewrites.
    fn x(&self, e: &Expression) -> String {
        let mut v = Rewriter::new(&self.r, self.src);
        v.visit_expression(e);
        let (a, b) = sp(e.span());
        v.edits.render(self.src, a, b)
    }

    fn x_stmt(&self, s: &Statement) -> String {
        let mut v = Rewriter::new(&self.r, self.src);
        v.visit_statement(s);
        let (a, b) = sp(s.span());
        v.edits.render(self.src, a, b)
    }

    fn x_body(&self, b: &FunctionBody) -> String {
        let mut v = Rewriter::new(&self.r, self.src);
        v.visit_function_body(b);
        let (a, e) = sp(b.span);
        v.edits.render(self.src, a, e)
    }

    fn convert(mut self) -> String {
        let func = self.c.func;
        if let Some(p) = func.params().items.first() {
            self.props(p);
        }
        if let Some(p) = func.params().items.get(1) {
            self.warn(
                Code::WF702,
                "the second parameter (forwardRef's ref) cannot be converted",
                None,
                p.span,
            );
        }
        // Before the statements: which useRef boxes go on elements.
        let mut f = Finder::default();
        match func.body() {
            Ok(b) => f.visit_function_body(b),
            Err(e) => f.visit_expression(e),
        }
        self.dom_refs.extend(f.refs);
        let mut markup = match func.body() {
            Err(e) => {
                let m = self.jsx_or_expr(e);
                self.markup_text = m.clone();
                m
            }
            Ok(b) => self.statements(b),
        };
        if !self.hoisted.is_empty() {
            markup = format!("{}\n\n{}", self.hoisted.join("\n\n"), dedent(markup.trim()));
        }
        self.markup_text = markup.clone();
        let head = self.imports();
        let mut body: Vec<String> = self.script.iter().map(|s| dedent(s)).collect();
        body.extend(self.provides.iter().cloned());
        let parts: Vec<String> = [head, body.join("\n")]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect();
        let code = react_types(&parts.join("\n\n"));
        format!(
            "<script lang=\"ts\">\n{}\n</script>\n\n{}\n",
            js::indent(&code),
            dedent(markup.trim())
        )
    }

    /// The imports and the module's other code this component uses.
    fn imports(&mut self) -> String {
        // The module's own code is kept when this component (or code kept for it) uses it.
        let mut all = format!("{}\n{}", self.script.join("\n"), self.markup_text);
        let mut kept: HashSet<usize> = HashSet::new();
        loop {
            let mut more = false;
            for (i, st) in self.shared.iter().enumerate() {
                if kept.contains(&i) || matches!(st, Statement::ImportDeclaration(_)) {
                    continue;
                }
                let (declared, span) = match st {
                    Statement::ExportDeclaration(e) => {
                        (declared_names_decl(&e.declaration), e.declaration.span())
                    }
                    s => (declared_names_stmt(s), s.span()),
                };
                if declared.is_empty()
                    || declared.iter().any(|n| {
                        crate::re(&format!(r"(^|[^\w$.]){}([^\w$]|$)", regex::escape(n)))
                            .is_match(&all)
                    })
                {
                    kept.insert(i);
                    all.push('\n');
                    all.push_str(self.s(span));
                    more = true;
                }
            }
            if !more {
                break;
            }
        }
        let used = |name: &str| {
            crate::re(&format!(r"(^|[^\w$.]){}([^\w$]|$)", regex::escape(name))).is_match(&all)
        };
        let mut out: Vec<String> = Vec::new();
        let lib = crate::re(
            r"^(react-router|next/|@tanstack/react-|react-hook-form|@mui/|styled-components|@emotion/)",
        );
        for st in self.shared.iter().copied() {
            if let Statement::ImportDeclaration(imp) = st {
                let from = imp.source.value.as_str().unwrap_or("").to_string();
                if from == "react"
                    || from == "react-dom"
                    || from.starts_with("react/")
                    || from.starts_with("react-dom/")
                {
                    continue;
                }
                if crate::re(r"\.(css|scss|sass|less)$").is_match(&from) {
                    self.warn(
                        Code::WF703,
                        format!("the CSS import ({from}) is not converted"),
                        Some("move it into the component's <style>, or import it from app/app.css"),
                        imp.span,
                    );
                    continue;
                }
                let all_specs: Vec<&ImportDeclarationSpecifier> =
                    imp.specifiers.iter().flatten().collect();
                let specs: Vec<&ImportDeclarationSpecifier> = all_specs
                    .iter()
                    .copied()
                    .filter(|s| used(s.local().name.as_str()))
                    .collect();
                if specs.is_empty() && !all_specs.is_empty() {
                    continue;
                }
                // Types (`import type { Item }`): kept as they are.
                if from.starts_with('.') && !imp.import_kind.is_type() {
                    // Components of the app: their .wf files (one per component).
                    let dir = match from.rfind('/') {
                        Some(i) if i > 0 => from[..i].to_string(),
                        _ => ".".to_string(),
                    };
                    let def = specs.iter().copied().find(|s| {
                        matches!(s, ImportDeclarationSpecifier::ImportDefaultSpecifier(_))
                    });
                    let named: Vec<&ImportDeclarationSpecifier> = specs.iter().copied().filter(|s| matches!(s, ImportDeclarationSpecifier::ImportSpecifier(i) if !i.import_kind.is_type()) && upper(s.local().name.as_str())).collect();
                    let rest: Vec<&&ImportDeclarationSpecifier> = specs
                        .iter()
                        .filter(|s| {
                            !def.is_some_and(|d| std::ptr::eq(d, **s))
                                && !named.iter().any(|n| std::ptr::eq(*n, **s))
                        })
                        .collect();
                    if let Some(d) = def.filter(|d| upper(d.local().name.as_str())) {
                        out.push(format!(
                            "import {} from \"{}.wf\"",
                            d.local().name,
                            crate::re(r"\.(jsx|tsx|js)$").replace(&from, "")
                        ));
                    }
                    for n in &named {
                        if let ImportDeclarationSpecifier::ImportSpecifier(s) = n {
                            out.push(format!(
                                "import {} from \"{dir}/{}.wf\"",
                                s.local.name,
                                s.imported.name()
                            ));
                        }
                    }
                    if !rest.is_empty() || def.is_some_and(|d| !upper(d.local().name.as_str())) {
                        out.push(self.s(imp.span).to_string());
                    }
                    continue;
                }
                if lib.is_match(&from) {
                    let help = if from == "@tanstack/react-table" {
                        "replace it with @wingfold/runtime/table (@tanstack/table-core running on Wingfold's $state)"
                    } else if from.starts_with("@mui/") {
                        "rewrite it as Wingfold components, or keep it as it is in an island of @wingfold/runtime/react (which also loads React)"
                    } else {
                        "replace it the Wingfold way, or with a headless version (@tanstack/table-core and the like)"
                    };
                    self.warn(
                        Code::WF704,
                        format!("{from} is a library for React"),
                        Some(help),
                        imp.span,
                    );
                }
                if specs.len() == all_specs.len() {
                    out.push(self.s(imp.span).to_string());
                } else {
                    let list: Vec<&str> = specs.iter().map(|s| text(self.src, s.span())).collect();
                    out.push(format!("import {{ {} }} from {:?}", list.join(", "), from));
                }
                continue;
            }
            // Types, helpers, constants: kept when used (above).
            let i = self
                .shared
                .iter()
                .position(|x| std::ptr::eq(*x, st))
                .unwrap();
            if kept.contains(&i) {
                let span = match st {
                    Statement::ExportDeclaration(e) => e.declaration.span(),
                    s => s.span(),
                };
                out.push(self.s(span).to_string());
            }
        }
        out.join("\n")
    }

    /// The first parameter → let { … } = $props().
    fn props(&mut self, p: &'b FormalParameter<'a>) {
        let ty = p
            .type_annotation
            .as_ref()
            .map(|t| self.s(t.type_annotation.span()).to_string())
            .unwrap_or_default();
        // Props typed ReactNode: snippets.
        let members: Vec<&TSSignature> =
            match p.type_annotation.as_ref().map(|t| &t.type_annotation) {
                Some(TSType::TSTypeLiteral(l)) => l.members.iter().collect(),
                Some(TSType::TSTypeReference(r)) => match &r.type_name {
                    TSTypeName::IdentifierReference(i) => self.type_members(&i.name),
                    _ => vec![],
                },
                _ => vec![],
            };
        let node = crate::re(r"ReactNode|ReactElement|JSX\.Element");
        for m in members {
            if let TSSignature::TSPropertySignature(ps) = m {
                if let PropertyKey::StaticIdentifier(k) = &ps.key {
                    let t = ps
                        .type_annotation
                        .as_ref()
                        .map(|t| self.s(t.type_annotation.span()))
                        .unwrap_or("");
                    if node.is_match(t) {
                        self.snippets.insert(k.name.to_string());
                    }
                }
            }
        }
        let typed = if ty.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                crate::re(r"(React\.)?ReactNode|(React\.)?ReactElement|JSX\.Element")
                    .replace_all(&ty, "Snippet")
            )
        };
        let pat = match &p.pattern {
            BindingPattern::AssignmentPattern(a) => &a.left,
            p => p,
        };
        match pat {
            BindingPattern::ObjectPattern(op) => {
                for q in &op.properties {
                    let n = match &q.value {
                        BindingPattern::AssignmentPattern(a) => match &a.left {
                            BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                            _ => None,
                        },
                        BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                        _ => None,
                    };
                    if let Some(n) = n {
                        self.reactive.insert(n);
                    }
                }
                if let Some(r) = &op.rest {
                    if let BindingPattern::BindingIdentifier(b) = &r.argument {
                        self.reactive.insert(b.name.to_string());
                    }
                }
                self.script
                    .push(format!("let {}{typed} = $props()", self.s(op.span).trim()));
            }
            BindingPattern::BindingIdentifier(id) => {
                // props.title → title: the names used.
                let mut f = Finder {
                    props: Some(id.name.to_string()),
                    ..Default::default()
                };
                match self.c.func.body() {
                    Ok(b) => f.visit_function_body(b),
                    Err(e) => f.visit_expression(e),
                }
                for u in &f.props_used {
                    self.reactive.insert(u.clone());
                }
                let used = f.props_used.join(", ");
                if f.props_whole {
                    self.warn(
                        Code::WF701,
                        format!("props ({}) are passed on as a whole", id.name),
                        Some("take the names you use one by one, and pass the rest with {...rest}"),
                        p.span,
                    );
                    self.script.push(format!(
                        "let {{ {used}{}...{} }}{typed} = $props()",
                        if f.props_used.is_empty() { "" } else { ", " },
                        id.name
                    ));
                    self.reactive.insert(id.name.to_string());
                    return;
                }
                self.r.props_object = Some(id.name.to_string());
                self.script
                    .push(format!("let {{ {used} }}{typed} = $props()"));
            }
            _ => self.warn(
                Code::WF702,
                "cannot read the form of the component's parameters",
                None,
                p.span,
            ),
        }
    }

    /// Members of `interface Props { … }` / `type Props = { … }` in this file.
    fn type_members(&self, name: &str) -> Vec<&'b TSSignature<'a>> {
        for st in self.shared {
            let (iface, alias): (
                Option<&TSInterfaceDeclaration>,
                Option<&TSTypeAliasDeclaration>,
            ) = match st {
                Statement::ExportDeclaration(e) => match &e.declaration {
                    Declaration::TSInterfaceDeclaration(i) => (Some(&**i), None),
                    Declaration::TSTypeAliasDeclaration(a) => (None, Some(&**a)),
                    _ => (None, None),
                },
                Statement::TSInterfaceDeclaration(i) => (Some(&**i), None),
                Statement::TSTypeAliasDeclaration(a) => (None, Some(&**a)),
                _ => (None, None),
            };
            if let Some(i) = iface.filter(|i| i.id.name == name) {
                return i.body.body.iter().collect();
            }
            if let Some(a) = alias.filter(|a| a.id.name == name) {
                if let TSType::TSTypeLiteral(l) = &a.type_annotation {
                    return l.members.iter().collect();
                }
            }
        }
        vec![]
    }

    /// The body: declarations → script; returns → markup.
    fn statements(&mut self, body: &'b FunctionBody<'a>) -> String {
        // Pass 1: names of state (setters are rewritten everywhere).
        for st in &body.statements {
            let Statement::VariableDeclaration(v) = st else {
                continue;
            };
            if v.declarations.len() != 1 {
                continue;
            }
            let d = &v.declarations[0];
            let Some(Expression::CallExpression(call)) = d.init.as_ref().map(unparen) else {
                continue;
            };
            let hook = hook_name(call);
            match (hook.as_deref(), &d.id) {
                (Some("useState"), BindingPattern::ArrayPattern(a)) => {
                    let v = a
                        .elements
                        .first()
                        .and_then(|e| e.as_ref())
                        .and_then(|e| match e {
                            BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                            _ => None,
                        });
                    let set = a
                        .elements
                        .get(1)
                        .and_then(|e| e.as_ref())
                        .and_then(|e| match e {
                            BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                            _ => None,
                        });
                    if let Some(v) = v {
                        self.reactive.insert(v.clone());
                        if let Some(s) = set {
                            self.r.setters.insert(s, v);
                        }
                    }
                }
                (Some("useReducer"), BindingPattern::ArrayPattern(a)) => {
                    if let Some(Some(BindingPattern::BindingIdentifier(b))) = a.elements.first() {
                        self.reactive.insert(b.name.to_string());
                    }
                }
                (Some("useRef"), BindingPattern::BindingIdentifier(b))
                    if self.dom_refs.contains(b.name.as_str()) =>
                {
                    self.r.unwrap.insert(b.name.to_string(), "current".into());
                }
                _ => {}
            }
        }
        let mut branches: Vec<(Option<&'b Expression<'a>>, &'b Expression<'a>)> = Vec::new();
        for st in &body.statements {
            if let Statement::ReturnStatement(r) = st {
                if let Some(a) = &r.argument {
                    branches.push((None, a));
                }
                break;
            }
            if let Statement::IfStatement(i) = st {
                let ret = match &i.consequent {
                    Statement::ReturnStatement(r) => Some(r),
                    Statement::BlockStatement(b) => b.body.iter().find_map(|s| match s {
                        Statement::ReturnStatement(r) => Some(r),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(r) = ret.filter(|r| r.argument.is_some()) {
                    if let Statement::BlockStatement(b) = &i.consequent {
                        if b.body.len() > 1 {
                            self.warn(
                                Code::WF702,
                                "statements before return cannot be converted",
                                Some(
                                    "move them out of the condition, or make the value a $derived",
                                ),
                                b.span,
                            );
                        }
                    }
                    branches.push((Some(&i.test), r.argument.as_ref().unwrap()));
                    if let Some(alt) = &i.alternate {
                        self.warn(
                            Code::WF702,
                            "an early return with else cannot be converted",
                            Some("write it as if (…) return …; return …;"),
                            alt.span(),
                        );
                    }
                    continue;
                }
            }
            self.statement(st);
        }
        if branches.is_empty() {
            self.warn(
                Code::WF702,
                "no return of JSX found",
                None,
                self.c.func.span(),
            );
            return String::new();
        }
        if branches.len() == 1 {
            let m = dedent(&self.jsx_or_expr(branches[0].1));
            self.markup_text = m.clone();
            return m;
        }
        let mut out = String::new();
        for (i, (cond, jsx)) in branches.iter().enumerate() {
            match cond {
                Some(c) => {
                    out += &format!(
                        "{} {}}}\n{}\n",
                        if i == 0 { "{#if" } else { "{:else if" },
                        self.x(c),
                        dedent(&self.jsx_or_expr(jsx))
                    )
                }
                None => out += &format!("{{:else}}\n{}\n", dedent(&self.jsx_or_expr(jsx))),
            }
        }
        out += "{/if}";
        self.markup_text = out.clone();
        out
    }

    fn reads_reactive(&self, e: &Expression) -> bool {
        let f = find_expr(e);
        f.idents.iter().any(|n| {
            self.reactive.contains(n) || self.r.props_object.as_deref() == Some(n.as_str())
        })
    }

    fn statement(&mut self, st: &'b Statement<'a>) {
        let decl = match st {
            Statement::VariableDeclaration(v) if v.declarations.len() == 1 => {
                Some((v, &v.declarations[0]))
            }
            _ => None,
        };
        let init = decl.and_then(|(_, d)| d.init.as_ref()).map(unparen);
        let call = match (init, st) {
            (Some(Expression::CallExpression(c)), _) => Some(&**c),
            (None, Statement::ExpressionStatement(e)) => match &e.expression {
                Expression::CallExpression(c) => Some(&**c),
                _ => None,
            },
            _ => None,
        };
        let hook = call.and_then(hook_name);
        let args: Vec<&Expression> = call
            .map(|c| {
                c.arguments
                    .iter()
                    .filter_map(|a| a.as_expression())
                    .collect()
            })
            .unwrap_or_default();
        let tp = call
            .and_then(|c| c.type_arguments.as_ref())
            .map(|t| self.s(t.span).to_string())
            .unwrap_or_default();
        let id_src = decl
            .map(|(_, d)| self.s(d.id.span()).to_string())
            .unwrap_or_default();
        match (decl, hook.as_deref()) {
            (Some((_, d)), Some("useState")) if matches!(d.id, BindingPattern::ArrayPattern(_)) => {
                let BindingPattern::ArrayPattern(a) = &d.id else {
                    unreachable!()
                };
                let v = a
                    .elements
                    .first()
                    .and_then(|e| e.as_ref())
                    .map(|e| self.s(e.span()))
                    .unwrap_or("_");
                let value = match args.first().map(|a| unparen(a)) {
                    None => "undefined".to_string(),
                    Some(Expression::ArrowFunctionExpression(f)) if f.params.items.is_empty() => {
                        match js::arrow_expr(f) {
                            Some(e) => self.x(e),
                            None => format!("({})()", self.x(args[0])),
                        }
                    }
                    Some(_) => self.x(args[0]),
                };
                self.script.push(format!("let {v} = $state{tp}({value})"));
                return;
            }
            (Some((_, d)), Some("useReducer"))
                if matches!(d.id, BindingPattern::ArrayPattern(_)) =>
            {
                let BindingPattern::ArrayPattern(a) = &d.id else {
                    unreachable!()
                };
                let v = a
                    .elements
                    .first()
                    .and_then(|e| e.as_ref())
                    .map(|e| self.s(e.span()).to_string())
                    .unwrap_or_default();
                let init = match args.get(2) {
                    Some(f) => format!(
                        "{}({})",
                        self.x(f),
                        args.get(1).map(|a| self.x(a)).unwrap_or_default()
                    ),
                    None => args.get(1).map(|a| self.x(a)).unwrap_or_default(),
                };
                self.script.push(format!("let {v} = $state({init})"));
                if let Some(Some(dp)) = a.elements.get(1) {
                    let red = args.first().map(|a| self.x(a)).unwrap_or_default();
                    self.script.push(format!("const {} = (action: Parameters<typeof {red}>[1]) => ({v} = {red}({v}, action))", self.s(dp.span())));
                }
                return;
            }
            (Some((_, d)), Some("useMemo")) => {
                let body = match args.first().map(|a| unparen(a)) {
                    Some(Expression::ArrowFunctionExpression(f)) => match js::arrow_expr(f) {
                        Some(e) => self.x(e),
                        None => format!("(() => {})()", self.x_body(js::arrow_block(f).unwrap())),
                    },
                    Some(e) => format!("({})()", self.x(e)),
                    None => "undefined".into(),
                };
                self.script.push(format!("let {id_src} = $derived({body})"));
                if let BindingPattern::BindingIdentifier(b) = &d.id {
                    self.reactive.insert(b.name.to_string());
                }
                return;
            }
            (Some(_), Some("useCallback")) => {
                self.script.push(format!(
                    "const {id_src} = {}",
                    args.first().map(|a| self.x(a)).unwrap_or_default()
                ));
                return;
            }
            (Some((_, d)), Some("useRef")) => {
                let name = self.s(d.id.span()).to_string();
                if self.dom_refs.contains(&name) {
                    // useRef<HTMLInputElement>(null) → $state<HTMLInputElement | null>(null)
                    let t = crate::re(r"\s*\|\s*null|\bnull\b")
                        .replace_all(&tp, "")
                        .replace("<>", "");
                    let t = if t.is_empty() {
                        String::new()
                    } else {
                        tp.trim_end_matches('>').to_string() + " | null>"
                    };
                    self.script.push(format!(
                        "let {name} = $state{}(null)",
                        t.replace("| null | null", "| null")
                    ));
                } else {
                    self.script.push(format!(
                        "const {name} = {{ current: {} }}",
                        args.first()
                            .map(|a| self.x(a))
                            .unwrap_or_else(|| "undefined".into())
                    ));
                }
                return;
            }
            (Some(_), Some("useContext")) => {
                let ctx = args
                    .first()
                    .map(|a| self.s(a.span()).to_string())
                    .unwrap_or_default();
                let def = self.contexts.get(&ctx).cloned().flatten();
                self.script.push(format!(
                    "const {id_src} = $context.get({ctx:?}){}",
                    def.map(|d| format!(" ?? {d}")).unwrap_or_default()
                ));
                return;
            }
            (Some(_), Some("useId")) => {
                self.script.push(format!(
                    "const {id_src} = \"id-\" + Math.random().toString(36).slice(2)"
                ));
                self.warn(Code::WF701, "turned useId into a random id", Some("the value differs between server rendering and the browser; pass an id in props or use a fixed string"), st.span());
                return;
            }
            (None, Some(h @ ("useEffect" | "useLayoutEffect"))) => {
                let h = h.to_string();
                let f = args.first();
                self.script.push(format!(
                    "$effect({})",
                    f.map(|f| self.x(f)).unwrap_or_default()
                ));
                match args.get(1) {
                    None => self.warn(Code::WF701, format!("converted {h} (no dependencies) to $effect"), Some("in React it runs after every render; in Wingfold it runs only when a value read inside changes"), st.span()),
                    Some(Expression::ArrayExpression(a)) if a.elements.is_empty() && f.is_some_and(|f| self.reads_reactive(f)) => {
                        self.warn(Code::WF701, format!("converted {h}(…, []) to $effect"), Some("in React it runs only once; in Wingfold it runs again when $state or props read inside change"), st.span())
                    }
                    _ => {}
                }
                return;
            }
            _ => {}
        }
        if let Some(h) = &hook {
            if HOOKS_TODO.contains(&h.as_str()) {
                self.warn(
                    Code::WF702,
                    format!("{h} cannot be converted"),
                    Some("rewrite it with Wingfold's $state, $derived and $effect"),
                    st.span(),
                );
                self.script.push(format!(
                    "// TODO(wingfold convert): {}",
                    self.s(st.span()).replace('\n', " ")
                ));
                return;
            }
            if h.len() > 3
                && h.starts_with("use")
                && h[3..].starts_with(|c: char| c.is_ascii_uppercase())
            {
                self.warn(
                    Code::WF702,
                    format!("the custom hook {h} cannot be converted"),
                    Some(
                        "turn it into a function in a .wf.ts (using $state inside) and import that",
                    ),
                    st.span(),
                );
                self.script.push(format!(
                    "// TODO(wingfold convert): {}",
                    self.s(st.span()).replace('\n', " ")
                ));
                return;
            }
        }
        // const total = items.reduce(…): computed again when what it reads changes.
        if let (Some((v, d)), Some(init)) = (decl, init) {
            let is_fn = matches!(
                init,
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            );
            if v.kind == VariableDeclarationKind::Const && !is_fn && self.reads_reactive(init) {
                if is_jsx(init) || find_expr(init).jsx {
                    self.warn(
                        Code::WF702,
                        "a variable holding JSX cannot be converted",
                        Some(
                            "make it {#snippet name()}…{/snippet} and render it with {@render name()}",
                        ),
                        st.span(),
                    );
                    self.script.push(format!(
                        "// TODO(wingfold convert): {}",
                        self.s(st.span()).replace('\n', " ")
                    ));
                    return;
                }
                self.script.push(format!(
                    "let {} = $derived({})",
                    self.s(d.id.span()),
                    self.x(init)
                ));
                if let BindingPattern::BindingIdentifier(b) = &d.id {
                    self.reactive.insert(b.name.to_string());
                }
                return;
            }
        }
        if find_stmt(st).jsx {
            self.warn(
                Code::WF702,
                "functions and variables that create JSX cannot be converted",
                Some(
                    "make it {#snippet name(args)}…{/snippet} and render it with {@render name(…)}",
                ),
                st.span(),
            );
            self.script.push(format!(
                "// TODO(wingfold convert): {}",
                self.s(st.span()).replace('\n', "\n// ")
            ));
            return;
        }
        if !matches!(
            st,
            Statement::FunctionDeclaration(_)
                | Statement::VariableDeclaration(_)
                | Statement::TSInterfaceDeclaration(_)
                | Statement::TSTypeAliasDeclaration(_)
        ) {
            self.warn(
                Code::WF701,
                "statements in the component body run only once",
                Some("in React they ran on every render; if you need that, put them in $effect"),
                st.span(),
            );
        }
        let s = self.x_stmt(st);
        self.script.push(s);
    }

    // ------------------------------------------------------------------- JSX

    fn jsx_or_expr(&mut self, e: &'b Expression<'a>) -> String {
        let e = unparen(e);
        match e {
            Expression::JSXElement(el) => self.jsx(el),
            Expression::JSXFragment(f) => self.kids(&f.children),
            Expression::ConditionalExpression(_) | Expression::LogicalExpression(_) => {
                self.child_expr(e)
            }
            Expression::NullLiteral(_) => String::new(),
            _ => {
                self.warn(
                    Code::WF702,
                    "returns a value that is not JSX",
                    None,
                    e.span(),
                );
                format!("{{{}}}", self.x(e))
            }
        }
    }

    fn el_name(&self, n: &JSXElementName) -> String {
        match n {
            JSXElementName::Identifier(i) => i.name.to_string(),
            JSXElementName::IdentifierReference(i) => i.name.to_string(),
            JSXElementName::NamespacedName(n) => format!("{}:{}", n.namespace.name, n.name.name),
            JSXElementName::MemberExpression(m) => self.s(m.span).to_string(),
            JSXElementName::ThisExpression(_) => "this".into(),
        }
    }

    fn jsx(&mut self, n: &'b JSXElement<'a>) -> String {
        let name = self.el_name(&n.opening_element.name);
        if name == "Fragment" || name == "React.Fragment" {
            return self.kids(&n.children);
        }
        // <ThemeContext.Provider value={v}>: $context.set in the script.
        if let Some(ctx) = name
            .strip_suffix(".Provider")
            .filter(|c| self.contexts.contains_key(*c))
        {
            let ctx = ctx.to_string();
            for a in &n.opening_element.attributes {
                if let JSXAttributeItem::Attribute(a) = a {
                    if matches!(&a.name, JSXAttributeName::Identifier(i) if i.name == "value") {
                        match &a.value {
                            Some(JSXAttributeValue::ExpressionContainer(c)) => {
                                if let Some(e) = c.expression.as_expression() {
                                    let v = self.x(e);
                                    self.provides.push(format!("$context.set({ctx:?}, {v})"));
                                }
                            }
                            Some(JSXAttributeValue::StringLiteral(l)) => self
                                .provides
                                .push(format!("$context.set({ctx:?}, {})", self.s(l.span))),
                            _ => {}
                        }
                    }
                }
            }
            self.warn(Code::WF701, format!("turned {name} into $context.set"), Some("the value reaches everything inside this component (all its children); if it changes, pass an object with getters"), n.span);
            return self.kids(&n.children);
        }
        if matches!(
            name.as_str(),
            "createPortal" | "Suspense" | "StrictMode" | "Profiler" | "ErrorBoundary"
        ) {
            self.warn(
                if name == "StrictMode" {
                    Code::WF701
                } else {
                    Code::WF702
                },
                format!("<{name}> cannot be converted (only its content is kept)"),
                None,
                n.span,
            );
            return self.kids(&n.children);
        }
        let is_comp = upper(&name) || name.contains('.');
        let mut attrs: Vec<String> = Vec::new();
        let mut snippets: Vec<String> = Vec::new();
        let mut styles: Vec<String> = Vec::new();
        let list = &n.opening_element.attributes;
        // value + onChange={e => setX(e.target.value)} → bind:value={x}
        let bound = if is_comp {
            None
        } else {
            self.binding(&name, list)
        };
        for item in list {
            let a = match item {
                JSXAttributeItem::SpreadAttribute(s) => {
                    attrs.push(format!("{{...{}}}", self.x(&s.argument)));
                    continue;
                }
                JSXAttributeItem::Attribute(a) => a,
            };
            let raw = match &a.name {
                JSXAttributeName::Identifier(i) => i.name.to_string(),
                JSXAttributeName::NamespacedName(n) => {
                    format!("{}:{}", n.namespace.name, n.name.name)
                }
            };
            if raw == "key" {
                continue;
            }
            if let Some((battr, target)) = &bound {
                if raw == *battr || raw == "onChange" {
                    if raw == *battr {
                        attrs.push(format!("bind:{battr}={{{target}}}"));
                    }
                    continue;
                }
            }
            let expr: Option<&'b Expression<'a>> = match &a.value {
                Some(JSXAttributeValue::ExpressionContainer(c)) => c.expression.as_expression(),
                _ => None,
            };
            if raw == "ref" {
                if let Some(e) = expr {
                    if is_comp {
                        self.warn(
                            Code::WF702,
                            "a ref to a component cannot be converted",
                            None,
                            a.span,
                        );
                    } else {
                        attrs.push(format!("bind:this={{{}}}", self.s(e.span())));
                    }
                    continue;
                }
            }
            if raw == "dangerouslySetInnerHTML" {
                self.warn(Code::WF702, "dangerouslySetInnerHTML cannot be converted", Some("take the element with bind:this and set innerHTML inside $effect (trusted content only)"), a.span);
                continue;
            }
            if raw == "style" && !is_comp {
                if let Some(e) = expr {
                    match unparen(e) {
                        Expression::ObjectExpression(o) if o.properties.iter().all(|p| matches!(p, ObjectPropertyKind::ObjectProperty(q) if !q.computed)) => {
                            let mut unit_warn = false;
                            for p in &o.properties {
                                let ObjectPropertyKind::ObjectProperty(q) = p else { continue };
                                let key = match &q.key {
                                    PropertyKey::StaticIdentifier(i) => i.name.to_string(),
                                    PropertyKey::StringLiteral(s) => s.value.as_str().unwrap_or("").to_string(),
                                    _ => String::new(),
                                };
                                let prop = if key.starts_with("--") { key.clone() } else { kebab(&key) };
                                match &q.value {
                                    Expression::NumericLiteral(nv) => {
                                        let num = self.s(nv.span);
                                        styles.push(format!("{prop}: {num}{}", if UNITLESS.contains(&key.as_str()) || nv.value == 0.0 { "" } else { "px" }));
                                    }
                                    Expression::StringLiteral(sv) => styles.push(format!("{prop}: {}", sv.value.as_str().unwrap_or(""))),
                                    v => {
                                        styles.push(format!("{prop}: {{{}}}", self.x(v)));
                                        if !UNITLESS.contains(&key.as_str()) {
                                            unit_warn = true;
                                        }
                                    }
                                }
                            }
                            if unit_warn {
                                self.warn(Code::WF701, "px is not added to numbers in style", Some("React adds px to numbers; write `${n}px` for values that take a number"), a.span);
                            }
                        }
                        _ => self.warn(Code::WF702, "style is not a literal object, so it cannot be converted", Some("write it as style=\"color: {c}\""), a.span),
                    }
                    continue;
                }
            }
            // JSX as a prop (icon={<I/>}) or a render prop (renderItem={(x) => <li/>}): a snippet.
            if let Some(e) = expr {
                let fn_jsx = matches!(
                    unparen(e),
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                ) && find_expr(e).jsx;
                if is_comp && (is_jsx(e) || fn_jsx) {
                    let n2 = self.hoist(&raw, e, a.span);
                    snippets.push(format!("{raw}={{{n2}}}"));
                    continue;
                }
            }
            let mut attr = raw.clone();
            if !is_comp {
                if let Some((_, to)) = ATTRS.iter().find(|(f, _)| *f == raw) {
                    attr = to.to_string();
                } else if raw.len() > 2
                    && raw.starts_with("on")
                    && raw[2..].starts_with(|c: char| c.is_ascii_uppercase())
                {
                    attr = raw.to_lowercase();
                    if raw == "onChange" && (name == "input" || name == "textarea") {
                        attr = "oninput".into();
                        self.warn(
                            Code::WF701,
                            format!("turned onChange of <{name}> into oninput"),
                            Some("React's onChange fires on every input (unlike the DOM's change)"),
                            a.span,
                        );
                    } else if raw == "onDoubleClick" {
                        attr = "ondblclick".into();
                    }
                } else if crate::re(r"^[a-z]+[A-Z]").is_match(&raw)
                    && !KEEP_CASE.contains(&raw.as_str())
                    && !raw.starts_with("aria")
                    && !raw.starts_with("data")
                {
                    attr = raw.to_lowercase();
                }
            }
            match &a.value {
                None => attrs.push(attr),
                Some(JSXAttributeValue::StringLiteral(s)) => attrs.push(format!(
                    "{attr}={}",
                    attr_value(s.value.as_str().unwrap_or(""))
                )),
                _ => {
                    if let Some(e) = expr {
                        attrs.push(format!("{attr}={{{}}}", self.x(e)));
                    }
                }
            }
        }
        if !styles.is_empty() {
            attrs.push(format!("style=\"{}\"", styles.join("; ")));
        }
        attrs.extend(snippets);
        if is_comp && name.contains('.') {
            self.warn(
                Code::WF701,
                format!("<{name}> (a namespaced component) is kept as it is"),
                Some("use each imported component under a single name"),
                n.span,
            );
        }
        if is_comp
            && !self.siblings.contains(&name)
            && !name.contains('.')
            && !self.imported_names().contains(&name)
        {
            self.warn(
                Code::WF704,
                format!("the component {name} was not found"),
                None,
                n.span,
            );
        }
        let open = format!(
            "<{name}{}",
            if attrs.is_empty() {
                String::new()
            } else {
                format!(" {}", attrs.join(" "))
            }
        );
        let inner = self.kids(&n.children);
        if !is_comp && VOID.contains(&name.as_str()) {
            return format!("{open} />");
        }
        if is_comp && inner.trim().is_empty() {
            return format!("{open} />");
        }
        format!("{open}>{inner}</{name}>")
    }

    fn imported_names(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for st in self.shared {
            if let Statement::ImportDeclaration(i) = st {
                for s in i.specifiers.iter().flatten() {
                    out.insert(s.local().name.to_string());
                }
            }
        }
        out
    }

    /// JSX given as a prop: a top-level {#snippet}; its name.
    fn hoist(&mut self, prop: &str, expr: &'b Expression<'a>, at: Span) -> String {
        let taken = |s: &Self, x: &str| {
            s.reactive.contains(x)
                || s.hoisted
                    .iter()
                    .any(|h| h.starts_with(&format!("{{#snippet {x}(")))
                || crate::re(&format!(r"\b(let|const|function)\s+{}\b", regex::escape(x)))
                    .is_match(&s.script.join("\n"))
        };
        let mut name = prop.to_string();
        let mut i = 2;
        while taken(self, &name) {
            name = format!("{prop}{i}");
            i += 1;
        }
        let outer = std::mem::take(&mut self.scope);
        let mut params = String::new();
        let body = match unparen(expr) {
            Expression::JSXElement(el) => self.jsx(el),
            Expression::JSXFragment(f) => self.kids(&f.children),
            e => {
                let (ps, ret, stmts) = match e {
                    Expression::ArrowFunctionExpression(f) => (
                        &f.params,
                        js::arrow_expr(f).or_else(|| js::arrow_block(f).and_then(ret_expr)),
                        js::arrow_block(f).map(|b| b.statements.len()).unwrap_or(0),
                    ),
                    Expression::FunctionExpression(f) => (
                        &f.params,
                        f.body.as_ref().and_then(|b| ret_expr(b)),
                        f.body.as_ref().map(|b| b.statements.len()).unwrap_or(0),
                    ),
                    _ => unreachable!(),
                };
                params = ps
                    .items
                    .iter()
                    .map(|p| untyped(self.src, p))
                    .collect::<Vec<_>>()
                    .join(", ");
                if stmts > 1 {
                    self.warn(
                        Code::WF702,
                        "statements inside render props cannot be converted",
                        None,
                        e.span(),
                    );
                }
                ret.map(|r| self.jsx_or_expr(r)).unwrap_or_default()
            }
        };
        self.scope = outer.clone();
        let own = idents(&params);
        let used: Vec<&String> = outer
            .iter()
            .filter(|v| !own.contains(v) && word(v).is_match(&body))
            .collect();
        if !used.is_empty() {
            let list = used
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            self.warn(Code::WF702, format!("JSX props use values of .map ({list})"), Some("a {#snippet} in Wingfold can only be at the top level of the file; pass those values as arguments of the snippet"), at);
        }
        self.hoisted
            .push(format!("{{#snippet {name}({params})}}{body}{{/snippet}}"));
        name
    }

    /// `value={x}` with `onChange={(e) => setX(e.target.value)}` (or checked) on an input: bind it.
    fn binding(&self, tag: &str, attrs: &[JSXAttributeItem]) -> Option<(String, String)> {
        if !matches!(tag, "input" | "textarea" | "select") {
            return None;
        }
        let get = |n: &str| {
            attrs.iter().find_map(|a| match a {
                JSXAttributeItem::Attribute(a) if matches!(&a.name, JSXAttributeName::Identifier(i) if i.name == n) => match &a.value {
                    Some(JSXAttributeValue::ExpressionContainer(c)) => c.expression.as_expression(),
                    _ => None,
                },
                _ => None,
            })
        };
        let Expression::ArrowFunctionExpression(change) = unparen(get("onChange")?) else {
            return None;
        };
        if change.params.items.len() != 1 {
            return None;
        }
        let body = match js::arrow_expr(change) {
            Some(e) => e,
            None => match js::arrow_block(change)?.statements.as_slice() {
                [Statement::ExpressionStatement(s)] => &s.expression,
                _ => return None,
            },
        };
        let Expression::CallExpression(call) = body else {
            return None;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        let state = self.r.setters.get(callee.name.as_str())?;
        let arg = call
            .arguments
            .first()
            .map(|a| self.s(a.span()))
            .unwrap_or("");
        let p = untyped(self.src, &change.params.items[0]);
        for attr in ["value", "checked"] {
            if let Some(Expression::Identifier(v)) = get(attr) {
                if v.name == state.as_str()
                    && (arg == format!("{p}.target.{attr}")
                        || arg == format!("{p}.currentTarget.{attr}"))
                {
                    return Some((attr.to_string(), state.clone()));
                }
            }
        }
        None
    }

    fn kids(&mut self, children: &'b [JSXChild<'a>]) -> String {
        let mut out = String::new();
        for c in children {
            out += &self.child(c);
        }
        out
    }

    fn child(&mut self, c: &'b JSXChild<'a>) -> String {
        match c {
            JSXChild::Text(t) => jsx_text(self.s(t.span)),
            JSXChild::Element(e) => self.jsx(e),
            JSXChild::Fragment(f) => self.kids(&f.children),
            JSXChild::Spread(s) => {
                self.warn(
                    Code::WF702,
                    "{...children} cannot be converted",
                    None,
                    s.span,
                );
                String::new()
            }
            JSXChild::ExpressionContainer(ec) => match ec.expression.as_expression() {
                None => String::new(),
                Some(e) => self.child_expr(e),
            },
        }
    }

    fn child_expr(&mut self, e: &'b Expression<'a>) -> String {
        let e = unparen(e);
        match e {
            Expression::JSXElement(el) => return self.jsx(el),
            Expression::JSXFragment(f) => return self.kids(&f.children),
            _ => {}
        }
        // Written over several lines: the blocks on lines of their own (wingfold fmt indents them).
        let nl = if self.s(e.span()).contains('\n') {
            "\n"
        } else {
            ""
        };
        // cond && <X/>
        if let Expression::LogicalExpression(l) = e {
            if l.operator == oxc_syntax::operator::LogicalOperator::And && find_expr(&l.right).jsx {
                let cond = self.x(&l.left);
                return format!(
                    "{{#if {cond}}}{nl}{}{nl}{{/if}}",
                    self.jsx_or_expr(&l.right)
                );
            }
        }
        // c ? <A/> : <B/>
        if let Expression::ConditionalExpression(c) = e {
            if find_expr(&c.consequent).jsx || find_expr(&c.alternate).jsx {
                let no = |n: &Expression| {
                    matches!(unparen(n), Expression::NullLiteral(_))
                        || matches!(unparen(n), Expression::Identifier(i) if i.name == "undefined")
                        || matches!(unparen(n), Expression::BooleanLiteral(b) if !b.value)
                };
                let yes = if no(&c.consequent) {
                    String::new()
                } else {
                    self.branch(&c.consequent)
                };
                let alt = if no(&c.alternate) {
                    String::new()
                } else {
                    self.branch(&c.alternate)
                };
                let test = self.x(&c.test);
                return format!(
                    "{{#if {test}}}{nl}{yes}{nl}{}{{/if}}",
                    if alt.is_empty() {
                        String::new()
                    } else {
                        format!("{{:else}}{nl}{alt}{nl}")
                    }
                );
            }
        }
        // list.map((x, i) => <li key={…}/>)
        if let Expression::CallExpression(call) = e {
            if let Expression::StaticMemberExpression(m) = &call.callee {
                if m.property.name == "map" {
                    if let Some(f) = call
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .filter(|f| find_expr(f).jsx)
                    {
                        return self.each(&m.object, f, nl);
                    }
                }
            }
        }
        // {children} / {props.children} / a ReactNode prop
        let name = match e {
            Expression::Identifier(i) => Some(i.name.to_string()),
            Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(o) if self.r.props_object.as_deref() == Some(o.name.as_str())) => {
                Some(m.property.name.to_string())
            }
            _ => None,
        };
        if let Some(n) = &name {
            if self.snippets.contains(n)
                && (matches!(e, Expression::StaticMemberExpression(_))
                    || self.reactive.contains(n)
                    || n == "children")
            {
                return format!("{{@render {n}?.()}}");
            }
        }
        // renderItem(x): a render prop
        if let Expression::CallExpression(call) = e {
            if let Expression::Identifier(callee) = &call.callee {
                if self.reactive.contains(callee.name.as_str()) {
                    let n = callee.name.to_string();
                    self.warn(
                        Code::WF701,
                        format!("turned {n}(…) into {{@render}} (render props)"),
                        Some(&format!(
                            "pass {{#snippet {n}(…)}} where the component is used"
                        )),
                        e.span(),
                    );
                    let args: Vec<String> = call
                        .arguments
                        .iter()
                        .filter_map(|a| a.as_expression())
                        .map(|a| self.x(a))
                        .collect();
                    return format!("{{@render {n}?.({})}}", args.join(", "));
                }
            }
        }
        if find_expr(e).jsx {
            self.warn(
                Code::WF702,
                "a JSX expression of this form cannot be converted",
                Some("write it in a form {#if} and {#each} can express"),
                e.span(),
            );
            let t: String = self
                .s(e.span())
                .replace("--", "- -")
                .chars()
                .take(200)
                .collect();
            return format!("<!-- TODO(wingfold convert): {t} -->");
        }
        format!("{{{}}}", self.x(e))
    }

    /// `list.map((x, i) => <li key={k}/>)` → `{#each list as x, i (k)}`.
    fn each(&mut self, list: &'b Expression<'a>, f: &'b Expression<'a>, nl: &str) -> String {
        let (params, body): (&FormalParameters, Option<&'b Expression<'a>>) = match unparen(f) {
            Expression::ArrowFunctionExpression(a) => {
                let body = match js::arrow_expr(a) {
                    Some(e) => Some(e),
                    None => {
                        let b = js::arrow_block(a).unwrap();
                        if b.statements.len() > 1 {
                            self.warn(
                                Code::WF702,
                                "statements before return inside .map cannot be converted",
                                Some("compute the values with $derived beforehand, or split out a component"),
                                b.span,
                            );
                        }
                        ret_expr(b)
                    }
                };
                (&a.params, body)
            }
            Expression::FunctionExpression(fe) => {
                let b = fe.body.as_ref();
                if b.is_some_and(|b| b.statements.len() > 1) {
                    self.warn(
                        Code::WF702,
                        "statements before return inside .map cannot be converted",
                        Some(
                            "compute the values with $derived beforehand, or split out a component",
                        ),
                        fe.span,
                    );
                }
                (&fe.params, b.and_then(|b| ret_expr(b)))
            }
            _ => return format!("{{{}}}", self.x(f)),
        };
        let body = body.map(unparen);
        let key = match body {
            Some(Expression::JSXElement(el)) => el.opening_element.attributes.iter().find_map(|a| match a {
                JSXAttributeItem::Attribute(a) if matches!(&a.name, JSXAttributeName::Identifier(i) if i.name == "key") => Some(match &a.value {
                    Some(JSXAttributeValue::ExpressionContainer(c)) => c.expression.as_expression().map(|e| self.x(e)),
                    Some(JSXAttributeValue::StringLiteral(s)) => Some(format!("{:?}", s.value.as_str().unwrap_or(""))),
                    _ => None,
                }),
                _ => None,
            }).flatten(),
            _ => None,
        };
        let item = params
            .items
            .first()
            .map(|p| untyped(self.src, p))
            .unwrap_or_else(|| "_".into());
        let index = params.items.get(1).map(|p| untyped(self.src, p));
        let names = idents(&format!("{item} {}", index.clone().unwrap_or_default()));
        let count = names.len();
        self.scope.extend(names);
        let inner = body.map(|b| self.jsx_or_expr(b)).unwrap_or_default();
        self.scope.truncate(self.scope.len() - count);
        let key = key
            .filter(|k| Some(k) != index.as_ref())
            .map(|k| format!(" ({k})"))
            .unwrap_or_default();
        format!(
            "{{#each {} as {item}{}{key}}}{nl}{inner}{nl}{{/each}}",
            self.x(list),
            index.map(|i| format!(", {i}")).unwrap_or_default()
        )
    }

    fn branch(&mut self, n: &'b Expression<'a>) -> String {
        let n = unparen(n);
        match n {
            Expression::JSXElement(e) => self.jsx(e),
            Expression::JSXFragment(f) => self.kids(&f.children),
            Expression::StringLiteral(s) => jsx_text(s.value.as_str().unwrap_or("")),
            e => self.child_expr(e),
        }
    }
}

fn ret_expr<'b, 'a>(b: &'b FunctionBody<'a>) -> Option<&'b Expression<'a>> {
    b.statements.iter().find_map(|s| match s {
        Statement::ReturnStatement(r) => r.argument.as_ref(),
        _ => None,
    })
}

fn declared_names_decl(d: &Declaration) -> Vec<String> {
    match d {
        Declaration::VariableDeclaration(v) => v
            .declarations
            .iter()
            .filter_map(|d| match &d.id {
                BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                _ => None,
            })
            .collect(),
        Declaration::FunctionDeclaration(f) => f.id.iter().map(|i| i.name.to_string()).collect(),
        Declaration::ClassDeclaration(c) => c.id.iter().map(|i| i.name.to_string()).collect(),
        Declaration::TSInterfaceDeclaration(i) => vec![i.id.name.to_string()],
        Declaration::TSTypeAliasDeclaration(a) => vec![a.id.name.to_string()],
        Declaration::TSEnumDeclaration(e) => vec![e.id.name.to_string()],
        _ => vec![],
    }
}

fn declared_names_stmt(s: &Statement) -> Vec<String> {
    match s {
        Statement::VariableDeclaration(v) => v
            .declarations
            .iter()
            .filter_map(|d| match &d.id {
                BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                _ => None,
            })
            .collect(),
        Statement::FunctionDeclaration(f) => f.id.iter().map(|i| i.name.to_string()).collect(),
        Statement::ClassDeclaration(c) => c.id.iter().map(|i| i.name.to_string()).collect(),
        Statement::TSInterfaceDeclaration(i) => vec![i.id.name.to_string()],
        Statement::TSTypeAliasDeclaration(a) => vec![a.id.name.to_string()],
        Statement::TSEnumDeclaration(e) => vec![e.id.name.to_string()],
        _ => vec![],
    }
}

/// JSX text as React reads it: lines trimmed, blank lines dropped, joined with
/// a space. Whitespace that is only line breaks (between tags) keeps its lines
/// (React drops it; it is layout here).
fn jsx_text(v: &str) -> String {
    if v.trim().is_empty() {
        if v.contains('\n') {
            // From the first line break on.
            return v[v.find('\n').unwrap()..].to_string();
        }
        return v.to_string();
    }
    let lines: Vec<&str> = v
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let last = lines.len() - 1;
    let parts: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut t = l.replace('\t', " ");
            if i != 0 {
                t = t.trim_start().to_string();
            }
            if i != last {
                t = t.trim_end().to_string();
            }
            t
        })
        .collect();
    let joined = parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let lead = if lines.len() > 1 && lines[0].trim().is_empty() {
        format!(
            "\n{}",
            &lines[1][..lines[1].len() - lines[1].trim_start().len()]
        )
    } else {
        String::new()
    };
    let trail = if lines.len() > 1 && lines[last].trim().is_empty() {
        format!("\n{}", lines[last])
    } else {
        String::new()
    };
    format!(
        "{lead}{}{trail}",
        js::escape_text(&joined).replace('<', "&lt;")
    )
}
