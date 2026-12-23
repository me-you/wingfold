//! `.wf` file parser.
//!
//! ```text
//! <script lang="ts"> … </script>        → Document::script      (WASM where possible)
//! <script lang="ts" host> … </script>   → Document::host_script (always JS)
//! <style> … </style>                    → Document::style       (scoped by default)
//! everything else at the top level      → Document::fragment    (markup)
//! ```

pub mod ast;
pub mod fmt;
mod parser;

pub use ast::*;
pub use fmt::{format_markup, FormatOptions};
pub use parser::{parse, ParseError};

/// 1-based line and column (in characters) for a byte offset.
pub fn line_col(source: &str, offset: u32) -> (usize, usize) {
    let offset = (offset as usize).min(source.len());
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> Document {
        match parse(src) {
            Ok(d) => d,
            Err(e) => panic!("parse failed: {} at {:?}", e.message, e.span),
        }
    }

    fn err(src: &str) -> ParseError {
        parse(src).expect_err("expected a parse error")
    }

    fn elements(f: &Fragment) -> Vec<&Element> {
        f.nodes
            .iter()
            .filter_map(|n| {
                if let Node::Element(e) = n {
                    Some(e)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn splits_scripts_style_and_markup() {
        let d = ok(r#"<script lang="ts">let a = $state(1)</script>
<script lang="ts" host>export async function load() {}</script>
<p>{a}</p>
<style>p { color: red }</style>"#);
        assert_eq!(d.script.as_ref().unwrap().content, "let a = $state(1)");
        assert_eq!(d.script.as_ref().unwrap().kind, ScriptKind::Main);
        assert_eq!(d.host_script.as_ref().unwrap().kind, ScriptKind::Host);
        assert!(d.style.unwrap().content.contains("color"));
        assert_eq!(elements(&d.fragment)[0].name, "p");
    }

    #[test]
    fn script_content_span_points_into_source() {
        let src = "<script>let x = 1</script>";
        let d = ok(src);
        let s = d.script.unwrap();
        assert_eq!(
            &src[s.content_span.start as usize..s.content_span.end as usize],
            "let x = 1"
        );
    }

    #[test]
    fn attributes() {
        let d = ok(
            r#"<input type="text" disabled value={v} class="a {b} c" bind:value={q} onclick={() => n++} {id} {...rest} />"#,
        );
        let e = elements(&d.fragment)[0];
        assert!(e.self_closing);
        let kinds: Vec<&str> = e
            .attrs
            .iter()
            .map(|a| match a {
                Attr::Static { .. } => "static",
                Attr::Dynamic { .. } => "dynamic",
                Attr::Interpolated { .. } => "interp",
                Attr::Bind { .. } => "bind",
                Attr::Spread { .. } => "spread",
            })
            .collect();
        assert_eq!(
            kinds,
            ["static", "static", "dynamic", "interp", "bind", "dynamic", "dynamic", "spread"]
        );
        if let Attr::Dynamic { name, expr, .. } = &e.attrs[5] {
            assert_eq!(name, "onclick");
            assert_eq!(expr.code, "() => n++");
        }
    }

    #[test]
    fn expressions_with_braces_strings_and_templates() {
        let d = ok("<p>{f({ a: '}' }, `x${ {b:1}.b }}`)}</p>");
        let p = elements(&d.fragment)[0];
        match &p.children.nodes[0] {
            Node::Expr { expr, .. } => assert_eq!(expr.code, "f({ a: '}' }, `x${ {b:1}.b }}`)"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn expr_span_matches_source() {
        let src = "<p>{  count + 1 }</p>";
        let d = ok(src);
        if let Node::Expr { expr, .. } = &elements(&d.fragment)[0].children.nodes[0] {
            assert_eq!(
                &src[expr.span.start as usize..expr.span.end as usize],
                "count + 1"
            );
        } else {
            panic!()
        }
    }

    #[test]
    fn if_else_if_else() {
        let d = ok("{#if a}A{:else if b}B{:else}C{/if}");
        let Node::If(b) = &d.fragment.nodes[0] else {
            panic!()
        };
        assert_eq!(b.branches.len(), 2);
        assert_eq!(b.branches[1].test.code, "b");
        assert!(b.alternate.is_some());
    }

    #[test]
    fn each_with_index_key_and_fallback() {
        let src = "{#each items.filter(x => x.ok) as { id, title }, i (id)}<li>{title}</li>{:else}none{/each}";
        let d = ok(src);
        let Node::Each(e) = &d.fragment.nodes[0] else {
            panic!()
        };
        assert_eq!(e.list.code, "items.filter(x => x.ok)");
        assert_eq!(e.item, "{ id, title }");
        assert_eq!(e.index.as_deref(), Some("i"));
        assert_eq!(e.key.as_ref().unwrap().code, "id");
        assert_eq!(
            &src[e.key.as_ref().unwrap().span.start as usize
                ..e.key.as_ref().unwrap().span.end as usize],
            "id"
        );
        assert!(e.fallback.is_some());
    }

    #[test]
    fn snippet_and_render() {
        let d = ok(
            "{#snippet row(item: Todo, i: i32)}<td>{item.title}</td>{/snippet}{@render row(t, 0)}",
        );
        let Node::Snippet(s) = &d.fragment.nodes[0] else {
            panic!()
        };
        assert_eq!(s.name, "row");
        assert_eq!(s.params, "item: Todo, i: i32");
        assert!(
            matches!(&d.fragment.nodes[1], Node::Render { expr, .. } if expr.code == "row(t, 0)")
        );
    }

    #[test]
    fn components_and_void_elements() {
        let d = ok("<div><br><TodoItem todo={t} /><ui.Button>ok</ui.Button></div>");
        let div = elements(&d.fragment)[0];
        let kids = elements(&div.children);
        assert_eq!(kids[0].name, "br");
        assert_eq!(kids[1].kind, ElementKind::Component);
        assert_eq!(kids[2].kind, ElementKind::Component);
    }

    #[test]
    fn comments_are_skipped() {
        let d = ok("<!-- note --><p>x</p>");
        assert_eq!(elements(&d.fragment).len(), 1);
    }

    #[test]
    fn error_vue_style_event() {
        assert!(err("<button @click={f}>x</button>")
            .message
            .contains("onclick"));
    }

    #[test]
    fn error_unclosed_element() {
        assert!(err("<div><p>x</div>").message.contains("</p>"));
    }

    #[test]
    fn error_unclosed_block() {
        assert!(err("{#if a}<p>x</p>").message.contains("{/if}"));
    }

    #[test]
    fn error_nested_script() {
        assert!(err("<div><script>x</script></div>")
            .message
            .contains("top level"));
    }

    #[test]
    fn error_unknown_block() {
        assert!(err("{#await p}{:then a}{:then b}{/await}")
            .message
            .contains("two"));
        assert!(err("{#await p}…").message.contains("{/await}"));
    }

    #[test]
    fn error_stray_close() {
        assert!(parse("</div>").is_err());
        assert!(parse("{/if}").is_err());
    }

    #[test]
    fn line_col_works() {
        let src = "ab\ncdé\nx";
        assert_eq!(line_col(src, 0), (1, 1));
        assert_eq!(line_col(src, 3), (2, 1));
        assert_eq!(line_col(src, src.find('x').unwrap() as u32), (3, 1));
    }
}
