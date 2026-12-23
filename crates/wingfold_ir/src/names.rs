//! Names in a component's scripts that would meet the ones in the code written from it:
//! names the compiler keeps for itself (WF105), `export` in `<script>` (WF106), and the
//! name of the component's own function (`function_name`).

use std::collections::HashSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use wingfold_syntax::{Document, Span};

use crate::ir::Diagnostic;

/// Names in generated code. `$` with anything else (`$store`, `$el`) is free to use.
pub fn reserved(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('$') else {
        return false;
    };
    if rest.is_empty()
        || rest.starts_with('$')
        || rest.starts_with("sel_")
        || rest.starts_with("now_")
    {
        return true;
    }
    if matches!(
        rest,
        "state" | "derived" | "effect" | "props" | "context" // the runes
            | "engine" | "engine_worker" | "heavy" | "wasm" | "wm" | "hw" | "wa" | "wfa"
            | "a" | "f" | "i" | "j" | "n" | "p" | "v" | "item" | "index"
    ) {
        return true;
    }
    // `$t0`, `$e12`, …
    let kind = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    kind.len() < rest.len() && matches!(kind, "a" | "b" | "e" | "hj" | "p" | "t")
}

struct Finder {
    found: Vec<(String, oxc_span::Span)>,
}

impl<'a> Visit<'a> for Finder {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if reserved(it.name.as_str()) {
            self.found.push((it.name.to_string(), it.span));
        }
    }
}

fn error(name: &str, span: Span) -> Diagnostic {
    let mut d = Diagnostic::error(
        "WF105",
        format!("{name} is a name the compiler uses itself"),
        span,
    );
    d.help = Some(if name == "$" {
        "give it another name, such as `import jQuery from \"jquery\"` or `import { $ as query } from …`".into()
    } else {
        "give it another name (for an import: `import { name as other }`)".into()
    });
    d
}

/// WF105 for every name a program declares, at any depth.
pub fn check_program(program: &Program, base: u32, diags: &mut Vec<Diagnostic>) {
    let mut f = Finder { found: Vec::new() };
    f.visit_program(program);
    for (name, s) in f.found {
        diags.push(error(
            &name,
            Span {
                start: base + s.start,
                end: base + s.end,
            },
        ));
    }
}

/// WF105 for the names of a template block: `{#each xs as $n}`, `{#snippet $t0($i)}`, `{:then $v}`.
pub fn check_pattern(pattern: &str, span: Span, diags: &mut Vec<Diagnostic>) {
    if !pattern.contains('$') {
        return;
    }
    let alloc = Allocator::default();
    let code = format!("({pattern}) => 0");
    let ret = Parser::new(&alloc, &code, SourceType::ts().with_module(true)).parse();
    let mut f = Finder { found: Vec::new() };
    f.visit_program(&ret.program);
    diags.extend(f.found.into_iter().map(|(name, _)| error(&name, span)));
}

/// WF106: `<script>` is the inside of the component's function, which has nothing to export.
/// (Types are fine: they are gone in the output.)
pub fn check_exports(program: &Program, base: u32, diags: &mut Vec<Diagnostic>) {
    for stmt in &program.body {
        let value = match stmt {
            Statement::ExportDeclaration(e) => match &e.declaration {
                // `export let`: Svelte's props (WF503).
                Declaration::VariableDeclaration(v) => v.kind != VariableDeclarationKind::Let,
                Declaration::FunctionDeclaration(_)
                | Declaration::ClassDeclaration(_)
                | Declaration::TSEnumDeclaration(_) => true,
                _ => false,
            },
            Statement::ExportNamedDeclaration(e) => !e.export_kind.is_type(),
            Statement::ExportFromDeclaration(e) => !e.export_kind.is_type(),
            Statement::ExportAllDeclaration(e) => !e.export_kind.is_type(),
            Statement::ExportDefaultDeclaration(_) => true,
            _ => false,
        };
        if value {
            let s = stmt.span();
            let mut d = Diagnostic::error(
                "WF106",
                "<script> cannot export: it runs once for each use of the component",
                Span {
                    start: base + s.start,
                    end: base + s.start + "export".len() as u32,
                },
            );
            d.help = Some("put what other files need in a .ts file (.wf.ts for $state and $derived), or in <script host>".into());
            diags.push(d);
        }
    }
}

const WORDS: &[&str] = &[
    "arguments",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// The component's function: its file's name as an identifier (`todo-item` → `todo_item`), with a
/// number after it where the file has that name at the top level already (`Button.wf` that wraps
/// `ui/Button.wf`, `Tree.wf` that uses itself).
pub fn function_name(name: &str, doc: &Document) -> String {
    let mut id: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '$' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if id.starts_with(|c: char| c.is_numeric()) || id.is_empty() {
        id.insert(0, '_');
    }
    let taken = top_level(doc);
    let free = |n: &str| !taken.contains(n) && !reserved(n) && !WORDS.contains(&n);
    if free(&id) {
        return id;
    }
    // (`$` alone would give `$$1`, a name kept for the compiler.)
    let stem = if reserved(&id) { format!("_{id}") } else { id };
    (1..)
        .map(|k| format!("{stem}${k}"))
        .find(|n| free(n))
        .unwrap()
}

/// What stands beside the function in the module: the imports of both scripts, and all of `<script host>`.
fn top_level(doc: &Document) -> HashSet<String> {
    struct Names(HashSet<String>);
    impl<'a> Visit<'a> for Names {
        fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
            self.0.insert(it.name.to_string());
        }
    }
    let mut names = Names(HashSet::new());
    for (s, all) in [(&doc.script, false), (&doc.host_script, true)] {
        let Some(s) = s else { continue };
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, &s.content, SourceType::ts().with_module(true)).parse();
        for stmt in &ret.program.body {
            if all || matches!(stmt, Statement::ImportDeclaration(_)) {
                names.visit_statement(stmt);
            }
        }
    }
    names.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(file: &str, src: &str) -> String {
        function_name(file, &wingfold_syntax::parse(src).unwrap())
    }

    #[test]
    fn the_function_has_a_name_of_its_own() {
        assert_eq!(name("Button", "<p>x</p>"), "Button");
        assert_eq!(
            name(
                "Button",
                "<script>import Button from \"./ui/Button.wf\"</script><Button />"
            ),
            "Button$1"
        );
        assert_eq!(
            name(
                "Button",
                "<script>import Button, { Button$1 } from \"./x\"</script><Button />"
            ),
            "Button$2"
        );
        assert_eq!(
            name("Button", "<script>let Button = 1</script><p>{Button}</p>"),
            "Button",
            "inside the function"
        );
        assert_eq!(
            name("load", "<script host>function load() {}</script><p>x</p>"),
            "load$1"
        );
        assert_eq!(name("todo-item", "<p>x</p>"), "todo_item");
        assert_eq!(name("404", "<p>x</p>"), "_404");
        assert_eq!(name("delete", "<p>x</p>"), "delete$1");
        assert_eq!(name("$", "<p>x</p>"), "_$$1");
        assert_eq!(name("部品", "<p>x</p>"), "部品");
    }

    #[test]
    fn kept_names() {
        for n in [
            "$", "$$x", "$engine", "$t0", "$e12", "$hj3", "$sel_a", "$i", "$state",
        ] {
            assert!(reserved(n), "{n}");
        }
        for n in ["$store", "$el", "$t", "$x1", "x", "a$b", "$items"] {
            assert!(!reserved(n), "{n}");
        }
    }
}
