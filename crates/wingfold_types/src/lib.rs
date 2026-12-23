//! Type checking for `.wf` files.
//!
//! A component becomes one TypeScript module (its "shadow"): the host script
//! and the script verbatim, then a function that walks the template, writing
//! each template expression as a TS statement in the scope it has in the
//! template (`{#each}` items, snippet parameters). Event handlers, component
//! props and `bind:` get small typed wrappers (declared in `wf-env.d.ts`).
//! The shadow ends with a typed default export, so components importing it
//! check their props.
//!
//! Every byte of the shadow maps back to the `.wf`: expressions copied
//! verbatim map character by character, the glue around them maps to the
//! node it was written for. The project's own `tsc` checks the shadows (see
//! [`check`]); its messages are moved back onto the `.wf` source.

use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use wingfold_syntax::ast::{self as wf, Attr, Document, ElementKind, Fragment, Node, ValuePart};

mod tsc;
pub use tsc::{check, CheckOptions, TsDiagnostic};

/// The ambient declarations shadows and `.wf.ts` modules are checked against.
pub const ENV_DTS: &str = include_str!("../assets/wf-env.d.ts");

#[derive(Debug, Clone, Copy)]
struct Seg {
    gen: usize,
    len: usize,
    src: usize,
    /// Copied text: offsets inside it map one to one.
    verbatim: bool,
}

/// A component as TypeScript, with the map back to its source.
#[derive(Debug, Clone)]
pub struct Shadow {
    pub code: String,
    segs: Vec<Seg>,
}

impl Shadow {
    /// Byte offset in the `.wf` for a byte offset in the shadow.
    pub fn source_offset(&self, gen: usize) -> usize {
        let i = self.segs.partition_point(|s| s.gen <= gen);
        match i.checked_sub(1).map(|i| self.segs[i]) {
            Some(s) if s.verbatim && gen < s.gen + s.len => s.src + (gen - s.gen),
            Some(s) => s.src,
            None => 0,
        }
    }

    /// The map in UTF-16 units (what editors and TypeScript count in):
    /// `[shadow offset, length, source offset, 1 if copied verbatim]`.
    pub fn map_utf16(&self, source: &str) -> Vec<[u32; 4]> {
        let units = |text: &str| -> Vec<u32> {
            // UTF-16 offset of every byte offset that starts a character (and the end).
            let mut v = vec![0u32; text.len() + 1];
            let mut u = 0u32;
            for (i, ch) in text.char_indices() {
                v[i] = u;
                u += ch.len_utf16() as u32;
            }
            v[text.len()] = u;
            v
        };
        let (g, s) = (units(&self.code), units(source));
        self.segs
            .iter()
            .map(|seg| {
                let gen = g[seg.gen];
                let len = g[seg.gen + seg.len] - gen;
                [gen, len, s[seg.src.min(source.len())], seg.verbatim as u32]
            })
            .collect()
    }

    /// Byte offset in the shadow for tsc's 1-based line and UTF-16 column.
    pub fn gen_offset(&self, line: usize, col: usize) -> usize {
        let start: usize = self
            .code
            .split_inclusive('\n')
            .take(line.saturating_sub(1))
            .map(str::len)
            .sum();
        let mut units = 0;
        for (i, ch) in self.code[start..].char_indices() {
            if units >= col.saturating_sub(1) || ch == '\n' {
                return start + i;
            }
            units += ch.len_utf16();
        }
        self.code.len()
    }
}

struct W<'s> {
    src: &'s str,
    out: String,
    segs: Vec<Seg>,
    /// Source point the glue being written belongs to.
    at: usize,
}

impl W<'_> {
    fn glue(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.segs.push(Seg {
            gen: self.out.len(),
            len: s.len(),
            src: self.at,
            verbatim: false,
        });
        self.out.push_str(s);
    }

    /// Glue reported at `src`.
    fn glue_at(&mut self, s: &str, src: u32) {
        let keep = self.at;
        self.at = src as usize;
        self.glue(s);
        self.at = keep;
    }

    /// Source text copied as is.
    fn copy(&mut self, span: wf::Span) {
        let (a, b) = (span.start as usize, span.end as usize);
        self.segs.push(Seg {
            gen: self.out.len(),
            len: b - a,
            src: a,
            verbatim: true,
        });
        self.out.push_str(&self.src[a..b]);
    }

    /// A template expression, parenthesized: copied when its span holds
    /// exactly its code, otherwise written as glue at its start.
    fn expr(&mut self, e: &wf::Expr) {
        self.glue_at("(", e.span.start);
        let (a, b) = (e.span.start as usize, e.span.end as usize);
        if self.src.get(a..b) == Some(e.code.as_str()) {
            self.copy(e.span);
        } else {
            self.glue_at(&e.code, e.span.start);
        }
        self.glue_at(")", e.span.end.saturating_sub(1));
    }

    fn fragment(&mut self, f: &Fragment, depth: usize) {
        for n in &f.nodes {
            self.node(n, depth);
        }
    }

    fn indent(&mut self, depth: usize) {
        self.glue(&"  ".repeat(depth));
    }

    fn node(&mut self, n: &Node, depth: usize) {
        match n {
            Node::Text { .. } => {}
            Node::Expr { expr, .. } | Node::Render { expr, .. } => {
                self.indent(depth);
                self.expr(expr);
                self.glue(";\n");
            }
            Node::Element(el) => self.element(el, depth),
            Node::If(b) => {
                self.at = b.span.start as usize;
                for (i, br) in b.branches.iter().enumerate() {
                    self.indent(depth);
                    self.glue(if i == 0 { "if " } else { "else if " });
                    self.expr(&br.test);
                    self.glue(" {\n");
                    self.fragment(&br.body, depth + 1);
                    self.indent(depth);
                    self.glue("}\n");
                }
                if let Some(alt) = &b.alternate {
                    self.indent(depth);
                    self.glue("else {\n");
                    self.fragment(alt, depth + 1);
                    self.indent(depth);
                    self.glue("}\n");
                }
            }
            Node::Each(b) => {
                self.at = b.span.start as usize;
                self.indent(depth);
                self.glue(&format!("for (const {} of __wf_each", b.item));
                self.expr(&b.list);
                self.glue(") {\n");
                if let Some(i) = &b.index {
                    self.indent(depth + 1);
                    self.glue(&format!("const {i}: number = 0;\n"));
                }
                if let Some(k) = &b.key {
                    self.indent(depth + 1);
                    self.expr(k);
                    self.glue(";\n");
                }
                self.fragment(&b.body, depth + 1);
                self.indent(depth);
                self.glue("}\n");
                if let Some(fb) = &b.fallback {
                    self.indent(depth);
                    self.glue("{\n");
                    self.fragment(fb, depth + 1);
                    self.indent(depth);
                    self.glue("}\n");
                }
            }
            Node::Await(b) => {
                // { const __wf_aN = promise; pending; { const v = __wf_value(__wf_aN); then } { const e: unknown = …; catch } }
                self.at = b.span.start as usize;
                let a = format!("__wf_a{depth}");
                self.indent(depth);
                self.glue(&format!("{{ const {a} = "));
                self.expr(&b.promise);
                self.glue(";\n");
                if let Some(p) = &b.pending {
                    self.fragment(p, depth + 1);
                }
                if let Some(t) = &b.then {
                    self.indent(depth + 1);
                    let pat = if t.pattern.is_empty() {
                        "_"
                    } else {
                        t.pattern.as_str()
                    };
                    self.glue(&format!("{{ const {pat} = __wf_value({a});\n"));
                    self.fragment(&t.body, depth + 2);
                    self.indent(depth + 1);
                    self.glue("}\n");
                }
                if let Some(c) = &b.catch {
                    self.indent(depth + 1);
                    let pat = if c.pattern.is_empty() {
                        "_"
                    } else {
                        c.pattern.as_str()
                    };
                    self.glue(&format!("{{ const {pat}: any = {a};\n"));
                    self.fragment(&c.body, depth + 2);
                    self.indent(depth + 1);
                    self.glue("}\n");
                }
                self.indent(depth);
                self.glue("}\n");
            }
            Node::Snippet(s) => {
                self.at = s.span.start as usize;
                self.indent(depth);
                self.glue(&format!("function {}({}) {{\n", s.name, s.params));
                self.fragment(&s.body, depth + 1);
                self.indent(depth);
                self.glue("}\n");
            }
        }
    }

    fn element(&mut self, el: &wf::Element, depth: usize) {
        self.at = el.span.start as usize;
        match el.kind {
            ElementKind::Html => {
                for a in &el.attrs {
                    match a {
                        Attr::Static { .. } => {}
                        Attr::Dynamic { name, expr, span }
                            if name.len() > 2 && name.starts_with("on") =>
                        {
                            self.indent(depth);
                            self.glue_at(&format!("__wf_event({:?}, ", &name[2..]), span.start);
                            self.expr(expr);
                            self.glue(");\n");
                        }
                        Attr::Dynamic { expr, .. } => {
                            self.indent(depth);
                            self.expr(expr);
                            self.glue(";\n");
                        }
                        Attr::Interpolated { parts, .. } => {
                            for p in parts {
                                if let ValuePart::Expr { expr } = p {
                                    self.indent(depth);
                                    self.expr(expr);
                                    self.glue(";\n");
                                }
                            }
                        }
                        // `bind:this={box}`: the element's type must fit the variable's.
                        Attr::Bind { prop, expr, .. } if prop == "this" => {
                            self.indent(depth);
                            self.expr(expr);
                            self.glue(&format!(" = __wf_this({:?});\n", el.name));
                        }
                        // Must be assignable: `bind:value={total * 2}` or a const is an error.
                        Attr::Bind { expr, .. } => {
                            self.indent(depth);
                            self.expr(expr);
                            self.glue(" = ");
                            self.expr(expr);
                            self.glue(";\n");
                        }
                        Attr::Spread { expr, .. } => {
                            self.indent(depth);
                            self.glue("({ ...");
                            self.expr(expr);
                            self.glue(" });\n");
                        }
                    }
                }
            }
            ElementKind::Component => {
                // `<Item todo={t} />` → `__wf_props(Item, { "todo": (t) })`: unknown,
                // missing and mistyped props are reported on the tag.
                let name_at = el.span.start as usize + 1;
                self.indent(depth);
                self.glue("__wf_props(");
                self.copy(wf::Span::new(name_at, name_at + el.name.len()));
                self.glue(", {");
                for a in &el.attrs {
                    match a {
                        Attr::Static { name, value, span } => {
                            let v = value
                                .as_ref()
                                .map(|v| format!("{v:?}"))
                                .unwrap_or_else(|| "true".into());
                            self.glue_at(&format!(" {name:?}: {v},"), span.start);
                        }
                        Attr::Dynamic { name, expr, span }
                        | Attr::Bind {
                            prop: name,
                            expr,
                            span,
                        } => {
                            self.glue_at(&format!(" {name:?}: "), span.start);
                            self.expr(expr);
                            self.glue(",");
                        }
                        Attr::Interpolated { name, parts, span } => {
                            self.glue_at(&format!(" {name:?}: \"\""), span.start);
                            for p in parts {
                                match p {
                                    ValuePart::Text { data } => self.glue(&format!(" + {data:?}")),
                                    ValuePart::Expr { expr } => {
                                        self.glue(" + ");
                                        self.expr(expr);
                                    }
                                }
                            }
                            self.glue(",");
                        }
                        Attr::Spread { expr, .. } => {
                            self.glue(" ...");
                            self.expr(expr);
                            self.glue(",");
                        }
                    }
                }
                self.glue_at(" });\n", el.span.start);
            }
        }
        self.fragment(&el.children, depth);
    }
}

/// The props type written on `$props()`: the variable's annotation or the
/// call's type argument, and where it is in the script. No `$props()` → `{}`;
/// no type → any props.
fn props_type(script: &str) -> (String, usize) {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, script, SourceType::ts().with_module(true)).parse();
    for stmt in &ret.program.body {
        let Statement::VariableDeclaration(v) = stmt else {
            continue;
        };
        for d in &v.declarations {
            let Some(Expression::CallExpression(call)) = &d.init else {
                continue;
            };
            if !matches!(&call.callee, Expression::Identifier(id) if id.name == "$props") {
                continue;
            }
            if let Some(t) = &d.type_annotation {
                let s = t.type_annotation.span();
                return (
                    script[s.start as usize..s.end as usize].to_string(),
                    s.start as usize,
                );
            }
            if let Some(args) = &call.type_arguments {
                if let Some(t) = args.params.first() {
                    let s = t.span();
                    return (
                        script[s.start as usize..s.end as usize].to_string(),
                        s.start as usize,
                    );
                }
            }
            return ("Record<string, any>".into(), call.span.start as usize);
        }
    }
    ("{}".into(), 0)
}

/// A component as TypeScript.
pub fn shadow(source: &str, doc: &Document) -> Shadow {
    let mut w = W {
        src: source,
        out: String::new(),
        segs: Vec::new(),
        at: 0,
    };
    for s in [&doc.host_script, &doc.script].into_iter().flatten() {
        w.at = s.span.start as usize;
        w.copy(s.content_span);
        w.glue("\n;\n");
    }
    w.at = 0;
    w.glue("function __wf_template() {\n");
    w.fragment(&doc.fragment, 1);
    w.glue("}\n");
    // The props type again, for importers: copied, so an error in it is
    // reported once, where it is written.
    w.glue("export default __wf_component<");
    match &doc.script {
        Some(s) => {
            let (t, at) = props_type(&s.content);
            let at = s.content_span.start as usize + at;
            if source.get(at..at + t.len()) == Some(t.as_str()) {
                w.copy(wf::Span::new(at, at + t.len()));
            } else {
                w.glue_at(&t, at as u32);
            }
        }
        None => w.glue("{}"),
    }
    w.glue(">();\n");
    Shadow {
        code: w.out,
        segs: w.segs,
    }
}

/// Where a `.wf` file's shadow goes in the mirror directory.
pub fn shadow_path(mirror: &Path, rel: &Path) -> PathBuf {
    let mut p = mirror.join(rel).into_os_string();
    p.push(".ts");
    PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(src: &str) -> Shadow {
        shadow(src, &wingfold_syntax::parse(src).unwrap())
    }

    #[test]
    fn expressions_map_back_verbatim() {
        let src = "<script lang=\"ts\">let n = $state(0)</script>\n<p title={n + 1}>{n * 2}</p>";
        let s = sh(src);
        let at = s.code.find("n * 2").unwrap();
        assert_eq!(&src[s.source_offset(at)..s.source_offset(at) + 5], "n * 2");
        let at = s.code.find("let n").unwrap();
        assert_eq!(s.source_offset(at), src.find("let n").unwrap());
        assert!(
            s.code.ends_with("export default __wf_component<{}>();\n"),
            "{}",
            s.code
        );
    }

    #[test]
    fn scopes_events_props_and_bind() {
        let src = r#"<script lang="ts">
  import Item from "./Item.wf"
  let { items, title = "x" }: { items: string[]; title?: string } = $props()
  let q = $state("")
</script>
<input bind:value={q} />
{#each items as it, i (it)}<Item label={it} n={i} onpick={() => {}} />{/each}
<button onclick={(e) => e.clientX}>{title}</button>"#;
        let s = sh(src);
        for part in [
            "for (const it of __wf_each(items)) {",
            "const i: number = 0;",
            "__wf_props(Item, { \"label\": (it), \"n\": (i), \"onpick\": (() => {}), });",
            "(q) = (q);",
            "__wf_event(\"click\", ((e) => e.clientX));",
            "export default __wf_component<{ items: string[]; title?: string }>();",
        ] {
            assert!(s.code.contains(part), "missing {part:?} in\n{}", s.code);
        }
        // Glue for a component's props maps to its tag.
        let at = s.code.find("__wf_props(").unwrap();
        assert_eq!(&src[s.source_offset(at)..s.source_offset(at) + 5], "<Item");
    }

    #[test]
    fn utf16_columns() {
        let s = Shadow {
            code: "ab\nあいx".into(),
            segs: Vec::new(),
        };
        // tsc columns count UTF-16 units: `x` is column 3 of line 2.
        assert_eq!(&s.code[s.gen_offset(2, 3)..], "x");
    }
}
