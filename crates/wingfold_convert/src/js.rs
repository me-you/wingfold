//! Rewriting JavaScript / TypeScript the converters share: an expression or
//! statements of the source, edited in place over oxc's AST (`Edits`), so what
//! is not rewritten stays exactly as it was written.

use std::collections::HashMap;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

use crate::edit::Edits;

pub fn sp(s: Span) -> (usize, usize) {
    (s.start as usize, s.end as usize)
}

pub fn text(src: &str, s: Span) -> &str {
    &src[s.start as usize..s.end as usize]
}

/// What to do with a program or an expression.
#[derive(Default, Clone)]
pub struct Rewrite {
    /// `count.value` → `count` (Vue refs), `box.current` → `box` (React refs).
    pub unwrap: HashMap<String, String>,
    /// `props.title` → `title`.
    pub props_object: Option<String>,
    /// Identifier renames.
    pub rename: HashMap<String, String>,
    /// `setCount(v)` → `count = v`; `setCount(c => c + 1)` → `count = count + 1`.
    pub setters: HashMap<String, String>,
    /// `emit("change", v)` → `onchange?.(v)` (the emit function's name).
    pub emit: Option<String>,
    /// `this.x` → `x` (the Options API).
    pub drop_this: bool,
    /// defineModel: `model.value` → `read`, `model.value = v` → `write?.(v)`.
    pub model: Option<Model>,
}

#[derive(Clone)]
pub struct Model {
    pub name: String,
    pub read: String,
    pub write: String,
}

/// The prop a Vue event becomes: `change` → `onchange`, `update:modelValue` → `onupdatemodelvalue`.
pub fn event_prop(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("on{}", s.to_lowercase())
}

/// The rewriting visitor: collects replacements into `edits`.
pub struct Rewriter<'r, 's> {
    pub r: &'r Rewrite,
    #[allow(dead_code)]
    pub src: &'s str,
    pub edits: Edits,
    /// While a setter's callback body is visited: its parameter → the state.
    subst: Option<(String, String)>,
}

impl<'r, 's> Rewriter<'r, 's> {
    pub fn new(r: &'r Rewrite, src: &'s str) -> Self {
        Rewriter {
            r,
            src,
            edits: Edits::default(),
            subst: None,
        }
    }

    fn setter(&mut self, it: &CallExpression<'_>, parens: bool) -> bool {
        let Expression::Identifier(callee) = &it.callee else {
            return false;
        };
        let Some(name) = self.r.setters.get(callee.name.as_str()).cloned() else {
            return false;
        };
        if it.arguments.len() != 1 {
            return false;
        }
        let Some(arg) = it.arguments[0].as_expression() else {
            return false;
        };
        let (o, c) = if parens { ("(", ")") } else { ("", "") };
        let (s, e) = sp(it.span);
        match arg {
            Expression::ArrowFunctionExpression(f)
                if f.params.items.len() <= 1 && f.body.is_expression() =>
            {
                // setCount(c => c + 1) → count = count + 1
                let body = arrow_expr(f).unwrap();
                let param = f.params.items.first().and_then(|p| match &p.pattern {
                    BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
                    _ => None,
                });
                let prev = self.subst.take();
                self.subst = param.map(|p| (p, name.clone()));
                self.visit_expression(body);
                self.subst = prev;
                let (bs, be) = sp(body.span());
                self.edits.replace(s, bs, format!("{o}{name} = "));
                self.edits.replace(be, e, c);
                true
            }
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                self.visit_expression(arg);
                let (a, b) = sp(arg.span());
                self.edits.replace(s, a, format!("{o}{name} = ("));
                self.edits.replace(b, e, format!(")({name}){c}"));
                true
            }
            _ => {
                self.visit_expression(arg);
                let (a, b) = sp(arg.span());
                self.edits.replace(s, a, format!("{o}{name} = "));
                self.edits.replace(b, e, c);
                true
            }
        }
    }
}

/// The expression body of an arrow function (`x => x + 1`).
pub fn arrow_expr<'a, 'b>(f: &'b ArrowFunctionExpression<'a>) -> Option<&'b Expression<'a>> {
    f.body.as_expression().map(unparen)
}

/// Without parentheses, type assertions and `!` (as Babel's nodes are).
pub fn unparen<'a, 'b>(e: &'b Expression<'a>) -> &'b Expression<'a> {
    match e {
        Expression::ParenthesizedExpression(p) => unparen(&p.expression),
        Expression::TSAsExpression(a) => unparen(&a.expression),
        Expression::TSNonNullExpression(a) => unparen(&a.expression),
        Expression::TSSatisfiesExpression(a) => unparen(&a.expression),
        e => e,
    }
}

impl<'a> Visit<'a> for Rewriter<'_, '_> {
    fn visit_expression_statement(&mut self, it: &ExpressionStatement<'a>) {
        // A setter call as a statement of its own: no parentheses.
        if let Expression::CallExpression(c) = &it.expression {
            if self.setter(c, false) {
                return;
            }
        }
        walk::walk_expression_statement(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // emit("change", a) → onchange?.(a)
        if let (Some(emit), Expression::Identifier(callee)) = (&self.r.emit, &it.callee) {
            if callee.name == emit.as_str() {
                if let Some(Expression::StringLiteral(ev)) =
                    it.arguments.first().and_then(|a| a.as_expression())
                {
                    let ev = event_prop(ev.value.as_str().unwrap_or(""));
                    let (s, e) = sp(it.span);
                    if it.arguments.len() > 1 {
                        let rest = it.arguments[1].span().start as usize;
                        self.edits.replace(s, rest, format!("{ev}?.("));
                        for a in it.arguments.iter().skip(1) {
                            self.visit_argument(a);
                        }
                    } else {
                        self.edits.replace(s, e, format!("{ev}?.()"));
                    }
                    return;
                }
            }
        }
        if self.setter(it, true) {
            return;
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        let prop = it.property.name.as_str();
        let (s, e) = sp(it.span);
        if let Expression::Identifier(obj) = &it.object {
            let o = obj.name.as_str();
            // count.value → count
            if self.r.unwrap.get(o).map(String::as_str) == Some(prop) {
                let to = self
                    .r
                    .rename
                    .get(o)
                    .cloned()
                    .unwrap_or_else(|| o.to_string());
                self.edits.replace(s, e, to);
                return;
            }
            // defineModel: model.value → modelValue
            if let Some(m) = &self.r.model {
                if o == m.name && prop == "value" {
                    self.edits.replace(s, e, m.read.clone());
                    return;
                }
            }
            // props.title → title
            if self.r.props_object.as_deref() == Some(o) {
                let to = self
                    .r
                    .rename
                    .get(prop)
                    .cloned()
                    .unwrap_or_else(|| prop.to_string());
                self.edits.replace(s, e, to);
                return;
            }
        }
        // this.x → x
        if self.r.drop_this && matches!(it.object, Expression::ThisExpression(_)) {
            let to = self
                .r
                .rename
                .get(prop)
                .cloned()
                .unwrap_or_else(|| prop.to_string());
            self.edits.replace(s, e, to);
            return;
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        // model.value = v → onupdatemodelvalue?.(v)
        if let (Some(m), AssignmentTarget::StaticMemberExpression(left)) = (&self.r.model, &it.left)
        {
            if let Expression::Identifier(o) = &left.object {
                if o.name == m.name.as_str()
                    && it.operator == oxc_syntax::operator::AssignmentOperator::Assign
                {
                    self.visit_expression(&it.right);
                    let (rs, re) = sp(it.right.span());
                    self.edits
                        .replace(it.span.start as usize, rs, format!("{}?.(", m.write));
                    self.edits.insert(re, ")");
                    return;
                }
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        // { count } with count renamed → { count: n }
        if it.shorthand {
            if let Expression::Identifier(id) = &it.value {
                if let Some(to) = self.r.rename.get(id.name.as_str()) {
                    let (s, e) = sp(id.span);
                    self.edits.replace(s, e, format!("{}: {to}", id.name));
                    return;
                }
                if let Some((from, to)) = &self.subst {
                    if id.name == from.as_str() {
                        let (s, e) = sp(id.span);
                        self.edits.replace(s, e, format!("{from}: {to}"));
                        return;
                    }
                }
            }
        }
        walk::walk_object_property(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let (s, e) = sp(it.span);
        if let Some((from, to)) = &self.subst {
            if it.name == from.as_str() {
                self.edits.replace(s, e, to.clone());
                return;
            }
        }
        if let Some(to) = self.r.rename.get(it.name.as_str()) {
            self.edits.replace(s, e, to.clone());
        }
    }
}

/// An expression's code (a piece of source, parsed again) with `r` applied.
pub fn rewrite_expr(code: &str, r: &Rewrite) -> String {
    let alloc = Allocator::default();
    let Ok(e) = Parser::new(&alloc, code, SourceType::tsx()).parse_expression() else {
        return code.to_string();
    };
    let mut v = Rewriter::new(r, code);
    v.visit_expression(&e);
    v.edits.render(code, 0, code.len())
}

/// Statements' code with `r` applied.
pub fn rewrite_code(code: &str, r: &Rewrite) -> String {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, code, SourceType::tsx()).parse();
    let mut v = Rewriter::new(r, code);
    v.visit_program(&ret.program);
    v.edits.render(code, 0, code.len())
}

/// `{` and `}` in text of the markup: written as expressions.
pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '{' => out.push_str("{\"{\"}"),
            '}' => out.push_str("{\"}\"}"),
            _ => out.push(c),
        }
    }
    out
}

/// An attribute value in quotes, with braces escaped.
pub fn attr_value(s: &str) -> String {
    format!("\"{}\"", escape_text(&s.replace('"', "&quot;")))
}

/// `my-card` → `MyCard`.
pub fn pascal(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in s.chars() {
        if c == '-' || c == '_' {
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

/// `fontSize` → `font-size`.
pub fn kebab(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `my-prop` → `myProp`.
pub fn camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '-' {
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

/// Lines without the indentation they all share after the first.
pub fn dedent(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    let ind = lines
        .iter()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches(' ').len())
        .min();
    let Some(ind) = ind.filter(|i| *i > 0) else {
        return s.to_string();
    };
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                l.to_string()
            } else {
                l[ind.min(l.len() - l.trim_start_matches(' ').len())..].to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every line but blank ones indented by two spaces.
pub fn indent(s: &str) -> String {
    s.split('\n')
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("  {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// React's types in TypeScript → the DOM's and Wingfold's (`React.ReactNode` → `Snippet`).
pub fn react_types(code: &str) -> String {
    let a = crate::re(r"\b(React\.)?(ReactNode|ReactElement|JSX\.Element)\b(<[^>]*>)?");
    let b = crate::re(r"\bReact\.(Form|Change|Synthetic)Event(<[^>]*>)?");
    let c = crate::re(
        r"\bReact\.(Mouse|Keyboard|Focus|Pointer|Drag|Touch|Wheel|Clipboard|Input|Animation|Transition|Composition|UI)Event(<[^>]*>)?",
    );
    let d = crate::re(r"\bReact\.CSSProperties\b");
    let e = crate::re(r"\bReact\.(FC|FunctionComponent)<([^>]*)>");
    let s = a.replace_all(code, "Snippet");
    let s = b.replace_all(&s, "Event");
    let s = c.replace_all(&s, "${1}Event");
    let s = d.replace_all(&s, "Record<string, string | number>");
    e.replace_all(&s, "(props: $2) => unknown").into_owned()
}

/// The block body of an arrow function (`() => { … }`).
pub fn arrow_block<'a, 'b>(f: &'b ArrowFunctionExpression<'a>) -> Option<&'b FunctionBody<'a>> {
    match &f.body {
        ArrowFunctionBody::FunctionBody(b) => Some(b),
        _ => None,
    }
}
