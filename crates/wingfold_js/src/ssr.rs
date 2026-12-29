//! Server rendering: a `.wf` component as a function that returns its HTML.
//!
//! No DOM and no effects: the script runs once with the server runtime
//! (`state` and `derived` are plain boxes), then the template appends to one
//! string. Runs of fixed markup are merged into string literals at compile
//! time; only expressions are escaped at run time.
//!
//! The HTML has exactly the client templates' nodes (same scope classes,
//! whitespace rules and `<!---->` anchors) plus markers around what the client
//! inserts before anchors, so the client can hydrate it in place:
//! `<!--t-->text<!---->` for a text slot, `<!--[-->…<!--]--><!---->` for an
//! `{#if}` / component / `{@render}`, and one more region per `{#each}` row.
//!
//! ```js
//! export default function Card($$props, $$r) {
//!   $$r.css("wf-1a2b3c", "…");
//!   const title = $.prop($$props, "title");
//!   let $$o = "<h2 class=\"wf-1a2b3c\">";
//!   $$o += $.esc($.get(title));
//!   $$o += "</h2>";
//!   return $$o;
//! }
//! ```

use std::collections::HashSet;
use std::fmt::Write as _;

use wingfold_ir::names::function_name;
use wingfold_ir::*;
use wingfold_syntax::ast::{Attr, Element, ElementKind, Fragment, Node, ValuePart};
use wingfold_syntax::Span;

use crate::css::scope_css;
use crate::rewrite::{rewrite_expr_at, rewrite_program_full, Mode, RewriteOpts};
use crate::{fail, runtime_imports, select_value, strip_types, Engine, JsOptions, JsOutput};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;")
}

struct Gen<'a> {
    /// Signals in scope (read through `$.get`).
    names: HashSet<String>,
    scope: Option<&'a str>,
    out: String,
    /// Fixed markup not yet written out.
    pending: String,
    errors: Vec<Diagnostic>,
    /// How imports are written (`JsOptions::keep_imports`).
    rewrite: RewriteOpts,
}

impl Gen<'_> {
    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let _ = writeln!(self.out, "$$o += {};", js_str(&self.pending));
            self.pending.clear();
        }
    }

    fn line(&mut self, s: &str) {
        self.flush();
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn expr(&mut self, code: &str, span: Span) -> String {
        match rewrite_expr_at(code, &self.names, self.rewrite) {
            Ok(c) => format!("({c})"),
            Err(e) => {
                self.errors.push(Diagnostic::error(
                    "WF403",
                    format!("cannot convert the expression: {e}"),
                    span,
                ));
                "undefined".into()
            }
        }
    }

    /// Names bound by a pattern shadow signals of the same name.
    fn without(&self, pattern: &str) -> HashSet<String> {
        let mut names = self.names.clone();
        for w in pattern.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')) {
            names.remove(w);
        }
        names
    }

    /// Same whitespace rules as the client build, so both produce the same markup.
    fn fragment(&mut self, f: &Fragment) {
        for n in wingfold_ir::significant(&f.nodes) {
            self.node(n);
        }
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Text { data, .. } => self.pending.push_str(&wingfold_ir::collapse_ws(data)),
            Node::Expr { expr, .. } => {
                let e = self.expr(&expr.code, expr.span);
                self.pending.push_str("<!--t-->");
                self.line(&format!("$$o += $.esc({e});"));
                self.pending.push_str("<!---->");
            }
            Node::Render { expr, .. } => {
                let e = self.expr(&expr.code, expr.span);
                self.pending.push_str("<!--[-->");
                self.line(&format!("$$o += {e} ?? \"\";"));
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Element(el) => self.element(el),
            Node::If(b) => {
                self.pending.push_str("<!--[-->");
                for (i, br) in b.branches.iter().enumerate() {
                    let t = self.expr(&br.test.code, br.test.span);
                    self.line(&format!(
                        "{}if ({t}) {{",
                        if i == 0 { "" } else { "} else " }
                    ));
                    self.fragment(&br.body);
                    self.flush();
                }
                if let Some(alt) = &b.alternate {
                    self.line("} else {");
                    self.fragment(alt);
                    self.flush();
                }
                self.line("}");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Each(b) => {
                let list = self.expr(&b.list.code, b.list.span);
                let outer = self.names.clone();
                self.names = self.without(&format!(
                    "{} {}",
                    b.item,
                    b.index.clone().unwrap_or_default()
                ));
                self.pending.push_str("<!--[-->");
                self.line("{ let $$n = 0;");
                self.line(&format!("for (const {} of {list} ?? []) {{", b.item));
                match &b.index {
                    Some(i) => self.line(&format!("const {i} = $$n++;")),
                    None => self.line("$$n++;"),
                }
                self.pending.push_str("<!--[-->");
                self.fragment(&b.body);
                self.pending.push_str("<!--]-->");
                self.flush();
                self.line("}");
                self.names = outer;
                if let Some(fb) = &b.fallback {
                    self.line("if ($$n === 0) {");
                    self.pending.push_str("<!--[-->");
                    self.fragment(fb);
                    self.pending.push_str("<!--]-->");
                    self.flush();
                    self.line("}");
                }
                self.line("}");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Await(b) => {
                // Not a promise: the `then` branch now. A promise: what shows while it is pending
                // (the client takes over and shows the rest when it settles).
                let p = self.expr(&b.promise.code, b.promise.span);
                self.pending.push_str("<!--[-->");
                self.line(&format!("{{ const $$a = {p};"));
                self.line("if ($.thenable($$a)) {");
                if let Some(pend) = &b.pending {
                    self.fragment(pend);
                    self.flush();
                }
                self.line("} else {");
                if let Some(t) = &b.then {
                    let outer = self.names.clone();
                    self.names = self.without(&t.pattern);
                    if !t.pattern.is_empty() {
                        self.line(&format!("const {} = $$a;", t.pattern));
                    }
                    self.fragment(&t.body);
                    self.flush();
                    self.names = outer;
                }
                self.line("} }");
                self.pending.push_str("<!--]--><!---->");
            }
            Node::Snippet(s) => {
                let outer = self.names.clone();
                self.names = self.without(&s.params);
                self.line(&format!(
                    "function {}({}) {{ let $$o = \"\";",
                    s.name, s.params
                ));
                self.fragment(&s.body);
                self.line("return $$o; }");
                self.names = outer;
            }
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
        let mut chosen = Vec::new();
        let mut class_done = false;
        let folded = wingfold_ir::fold_class_directives(&el.attrs);
        for a in folded.as_deref().unwrap_or(&el.attrs) {
            match a {
                Attr::Static { name, value, .. } => {
                    let mut value = value.clone();
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = self.scope {
                            value = Some(
                                format!("{} {sc}", value.unwrap_or_default())
                                    .trim()
                                    .to_string(),
                            );
                        }
                    }
                    let _ = write!(self.pending, " {name}");
                    if let Some(v) = value {
                        let _ = write!(self.pending, "=\"{}\"", escape_attr(&v));
                    }
                }
                Attr::Dynamic { name, .. } if name.len() > 2 && name.starts_with("on") => {}
                Attr::Bind { prop, .. } if prop == "this" => {}
                Attr::Dynamic { name, expr, .. }
                | Attr::Bind {
                    prop: name, expr, ..
                } => {
                    let mut v = self.expr(&expr.code, expr.span);
                    if select && name == "value" {
                        chosen.push(select_value(&v, false));
                        continue;
                    }
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = self.scope {
                            v = format!("$.str({v}) + \" {sc}\"");
                        }
                    }
                    self.line(&format!("$$o += $.attr({name:?}, {v});"));
                }
                Attr::Interpolated { name, parts, .. } => {
                    let mut pieces = Vec::new();
                    for p in parts {
                        match p {
                            ValuePart::Text { data } => pieces.push(js_str(data)),
                            ValuePart::Expr { expr } => {
                                let e = self.expr(&expr.code, expr.span);
                                pieces.push(format!("$.str({e})"));
                            }
                        }
                    }
                    if name == "class" {
                        class_done = true;
                        if let Some(sc) = self.scope {
                            pieces.push(js_str(&format!(" {sc}")));
                        }
                    }
                    let v = if pieces.is_empty() {
                        "\"\"".into()
                    } else {
                        pieces.join(" + ")
                    };
                    if select && name == "value" {
                        chosen.push(v);
                        continue;
                    }
                    self.line(&format!("$$o += $.attr({name:?}, {v});"));
                }
                Attr::Spread { expr, .. } => {
                    let e = self.expr(&expr.code, expr.span);
                    if select {
                        chosen.push(select_value(&e, true));
                    }
                    self.line(&format!("$$o += $.spread({e});"));
                }
            }
        }
        if !class_done {
            if let Some(sc) = self.scope {
                let _ = write!(self.pending, " class=\"{sc}\"");
            }
        }
        self.pending.push('>');
        if VOID.contains(&el.name.as_str()) {
            return;
        }
        // Sole `{expr}` child: the client sets textContent, no anchor or marker.
        if let [Node::Expr { expr, .. }] = wingfold_ir::significant(&el.children.nodes).as_slice() {
            let e = self.expr(&expr.code, expr.span);
            self.line(&format!("$$o += $.esc({e});"));
            let _ = write!(self.pending, "</{}>", el.name);
            return;
        }
        if chosen.is_empty() {
            self.fragment(&el.children);
        } else {
            self.line("$$o += (() => { let $$o = \"\";");
            self.fragment(&el.children);
            self.flush();
            // The last one wins.
            let html = chosen.iter().fold("$$o".to_string(), |html, v| {
                format!("$.select({html}, {v})")
            });
            self.line(&format!("return {html}; }})();"));
        }
        let _ = write!(self.pending, "</{}>", el.name);
    }

    /// `<Card title={t}>…</Card>` → `Card({ title: t, children: () => "…" }, $$r)`
    fn component(&mut self, el: &Element) {
        let mut props = Vec::new();
        for a in &el.attrs {
            match a {
                Attr::Static { name, value, .. } => {
                    props.push(format!(
                        "{name:?}: {}",
                        value
                            .as_ref()
                            .map(|v| js_str(v))
                            .unwrap_or_else(|| "true".into())
                    ));
                }
                Attr::Dynamic { name, expr, .. }
                | Attr::Bind {
                    prop: name, expr, ..
                } => {
                    let e = self.expr(&expr.code, expr.span);
                    props.push(format!("{name:?}: {e}"));
                }
                Attr::Interpolated { name, parts, .. } => {
                    let mut pieces = vec!["\"\"".to_string()];
                    for p in parts {
                        match p {
                            ValuePart::Text { data } => pieces.push(js_str(data)),
                            ValuePart::Expr { expr } => {
                                let e = self.expr(&expr.code, expr.span);
                                pieces.push(format!("$.str({e})"));
                            }
                        }
                    }
                    props.push(format!("{name:?}: {}", pieces.join(" + ")));
                }
                Attr::Spread { expr, .. } => {
                    let e = self.expr(&expr.code, expr.span);
                    props.push(format!("...{e}"));
                }
            }
        }
        if !wingfold_ir::significant(&el.children.nodes).is_empty() {
            // Children are the `children` snippet.
            let mut inner = Gen {
                names: self.names.clone(),
                scope: self.scope,
                out: String::new(),
                pending: String::new(),
                errors: Vec::new(),
                rewrite: self.rewrite,
            };
            inner.fragment(&el.children);
            inner.flush();
            self.errors.append(&mut inner.errors);
            props.push(format!(
                "\"children\": () => {{ let $$o = \"\";\n{}return $$o; }}",
                inner.out
            ));
        }
        self.pending.push_str("<!--[-->");
        self.line(&format!(
            "$$o += {}({{ {} }}, $$r);",
            el.name,
            props.join(", ")
        ));
        self.pending.push_str("<!--]--><!---->");
    }
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// Compiles a component for the server: `export default function Name(props, $$r)`
/// returning its HTML. `opts.runtime` names the server runtime.
pub fn compile_component_ssr(source: &str, name: &str, opts: &JsOptions) -> JsOutput {
    let out = build(source, name);
    let diags = out.diagnostics.clone();
    if out.has_errors() {
        return JsOutput {
            code: None,
            diagnostics: diags,
            wasm: None,
            engine: Engine::Js,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main: Vec::new(),
            heavy_file: None,
            map: None,
            css: None,
        };
    }
    let ir = out.ir.expect("no errors, so an IR");
    let doc = wingfold_syntax::parse(source).expect("already parsed by build()");
    let function = function_name(name, &doc);
    // `<script ssr="client">`: nothing on the server (its region stays empty; the browser draws it).
    if doc
        .script
        .as_ref()
        .is_some_and(|s| s.ssr.as_deref() == Some("client"))
    {
        let _ = ir;
        return JsOutput {
            code: Some(format!(
                "export default function {function}() {{\n\treturn \"\";\n}}\n"
            )),
            diagnostics: diags,
            wasm: None,
            engine: Engine::Js,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main: Vec::new(),
            heavy_file: None,
            map: None,
            css: None,
        };
    }
    let rewrite = RewriteOpts {
        base: None,
        keep_imports: opts.keep_imports,
    };
    let names: HashSet<String> = ir.signals.iter().map(|s| s.name.clone()).collect();

    let mut module = String::new();
    let mut body = String::new();
    if let Some(s) = &doc.script {
        match rewrite_program_full(
            &s.content,
            &names,
            Mode::ComponentScript,
            None,
            false,
            rewrite,
        ) {
            Ok(r) => {
                for i in &r.imports {
                    module.push_str(i);
                    module.push_str(";\n");
                }
                body.push_str(&r.code);
            }
            Err(e) => {
                return fail(
                    diags,
                    Diagnostic::error(
                        "WF401",
                        format!("cannot turn <script> into JS: {e}"),
                        s.content_span,
                    ),
                )
            }
        }
    }
    if let Some(s) = &doc.host_script {
        match rewrite_program_full(
            &s.content,
            &HashSet::new(),
            Mode::Module,
            None,
            false,
            rewrite,
        ) {
            Ok(r) => {
                module.push_str(&r.code);
                module.push('\n');
            }
            Err(e) => {
                return fail(
                    diags,
                    Diagnostic::error(
                        "WF401",
                        format!("cannot turn <script host> into JS: {e}"),
                        s.content_span,
                    ),
                )
            }
        }
    }
    let scope = ir.style.as_ref().map(|s| s.scope_class.as_str());
    let mut g = Gen {
        names,
        scope,
        out: String::new(),
        pending: String::new(),
        errors: Vec::new(),
        rewrite,
    };
    g.fragment(&doc.fragment);
    g.flush();
    if let Some(e) = g.errors.into_iter().next() {
        return fail(diags, e);
    }

    let mut css_line = String::new();
    if let Some(style) = ir.style.as_ref().filter(|_| opts.emit_css) {
        let css = scope_css(&style.css, &style.scope_class);
        let _ = writeln!(
            module,
            "const $$css = [{:?}, {}];",
            style.scope_class,
            js_str(css.trim())
        );
        css_line = "$$r.css($$css[0], $$css[1]);\n".into();
    }
    let _ = write!(
        module,
        "export default function {function}($$props, $$r = $.context()) {{\n{css_line}const $$ctx = $.ctx_push();\ntry {{\n{body}\nlet $$o = \"\";\n{}return $$o;\n}} finally {{ $.ctx_pop($$ctx); }}\n}}\n",
        g.out
    );
    module.insert_str(
        0,
        &runtime_imports(
            &module,
            &JsOptions {
                runtime: opts.runtime.clone(),
                server: true,
                ..Default::default()
            },
        ),
    );
    match strip_types(&module, &format!("{name}.ts")) {
        Ok(code) => JsOutput {
            code: Some(code),
            diagnostics: diags,
            wasm: None,
            engine: Engine::Js,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main: Vec::new(),
            heavy_file: None,
            map: None,
            css: None,
        },
        Err(e) => fail(
            diags,
            Diagnostic::error(
                "WF402",
                format!("stripping types failed: {e}"),
                Span::default(),
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssr(src: &str) -> String {
        let out = compile_component_ssr(
            src,
            "T",
            &JsOptions {
                runtime: "@wingfold/runtime/server".into(),
                ..Default::default()
            },
        );
        out.code.unwrap_or_else(|| panic!("{:#?}", out.diagnostics))
    }

    #[test]
    fn keep_imports_leaves_component_and_host_imports_for_the_bundler() {
        let src = r#"<script host>
    import { title } from "./page.wf.ts"
</script>
<script lang="ts">
    import Card from "./Card.wf"
</script>
<Card>{title}</Card>"#;
        let kept = compile_component_ssr(
            src,
            "Page",
            &JsOptions {
                keep_imports: true,
                ..Default::default()
            },
        );
        let code = kept
            .code
            .unwrap_or_else(|| panic!("{:#?}", kept.diagnostics));
        assert!(code.contains(r#"from "./Card.wf""#), "{code}");
        assert!(code.contains(r#"from "./page.wf.ts""#), "{code}");

        let built = ssr(src);
        assert!(built.contains(r#"from "./Card.js""#), "{built}");
        assert!(built.contains(r#"from "./page.js""#), "{built}");
    }

    #[test]
    fn fixed_markup_is_one_literal() {
        let code = ssr("<script lang=\"ts\">let n = $state<i32>(2)</script><div><p>a &amp; b</p><p>{n * 2}</p></div><input value={n} disabled />");
        assert!(
            code.contains("$$o += \"<div><p>a &amp; b</p><p>\";"),
            "{code}"
        );
        assert!(
            code.contains("$$o += $.esc($.get(n) * 2);"),
            "sole child: textContent, no markers: {code}"
        );
        assert!(code.contains("$$o += \"</p></div><input\";"), "{code}");
        assert!(
            code.contains("$$o += $.attr(\"value\", $.get(n));"),
            "{code}"
        );
        assert!(
            code.contains("$$o += \" disabled>\";"),
            "void element, no closing tag: {code}"
        );
    }

    #[test]
    fn blocks_components_events_and_scope() {
        let code = ssr(r#"<script lang="ts">
  import Item from "./Item.wf"
  let { items }: { items: string[] } = $props()
</script>
<ul onclick={() => 1}>{#each items as it, i (it)}<Item label={it} n={i}>x</Item>{:else}<li>none</li>{/each}</ul>
<style>ul { margin: 0 }</style>"#);
        assert!(code.contains("import Item from \"./Item.js\""), "{code}");
        assert!(!code.contains("onclick"), "events are client-only: {code}");
        assert!(
            code.contains("for (const it of $.get(items) ?? [])"),
            "{code}"
        );
        assert!(code.contains("const i = $$n++;"), "{code}");
        let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains("\"label\": it, \"n\": i, \"children\": () => {"),
            "loop variables are not signals: {code}"
        );
        assert!(
            flat.contains("const $$ctx = $.ctx_push();")
                && flat.contains("finally { $.ctx_pop($$ctx); }"),
            "a context frame per component: {code}"
        );
        assert!(code.contains("if ($$n === 0) {"), "{code}");
        assert!(code.contains("$$r.css($$css[0], $$css[1]);"), "{code}");
        assert!(
            code.contains("<ul class=\\\"wf-"),
            "same scope class as the client: {code}"
        );
    }
}
