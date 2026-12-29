//! What modules use of the runtime, and a runtime without the rest: Kit's production builds serve
//! every page one runtime file, which holds only what the app's modules import.
//!
//! An export nobody imports loses its `export`; the minifier then drops what nothing uses any more.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, Declaration, Expression, IdentifierReference, ImportDeclarationSpecifier,
    ImportExpression, Statement, StaticMemberExpression,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

/// The names `js` imports from the modules `is_runtime` says are the runtime. None: it cannot be told
/// (the module object is passed on, or everything is exported again), so all of them may be used.
pub fn imported_names(js: &str, is_runtime: &dyn Fn(&str) -> bool) -> Option<BTreeSet<String>> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, js, SourceType::mjs()).parse();
    if ret.diagnostics.errors().next().is_some() {
        return None;
    }
    let mut names = BTreeSet::new();
    let mut spaces = BTreeSet::new();
    for stmt in &ret.program.body {
        match stmt {
            Statement::ImportDeclaration(d) if is_runtime(text(js, d.source.span)) => {
                for spec in d.specifiers.iter().flatten() {
                    match spec {
                        ImportDeclarationSpecifier::ImportSpecifier(s) => {
                            names.insert(s.imported.name().to_string());
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                            spaces.insert(s.local.name.to_string());
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => return None,
                    }
                }
            }
            Statement::ExportFromDeclaration(d) if is_runtime(text(js, d.source.span)) => {
                names.extend(d.specifiers.iter().map(|s| s.local.name().to_string()));
            }
            Statement::ExportAllDeclaration(d) if is_runtime(text(js, d.source.span)) => {
                return None
            }
            _ => {}
        }
    }
    let mut uses = Uses {
        js,
        spaces: &spaces,
        is_runtime,
        names,
        whole: false,
    };
    uses.visit_program(&ret.program);
    (!uses.whole).then_some(uses.names)
}

/// A string literal's text.
fn text(js: &str, span: Span) -> &str {
    span.source_text(js).trim_matches(['"', '\'', '`'])
}

struct Uses<'s> {
    js: &'s str,
    /// `$` of `import * as $`.
    spaces: &'s BTreeSet<String>,
    is_runtime: &'s dyn Fn(&str) -> bool,
    names: BTreeSet<String>,
    whole: bool,
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_static_member_expression(&mut self, e: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(id) = &e.object {
            if self.spaces.contains(id.name.as_str()) {
                self.names.insert(e.property.name.to_string());
                return;
            }
        }
        walk::walk_static_member_expression(self, e);
    }
    // (A local variable of the same name counts too: that keeps more, never less.)
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.whole |= self.spaces.contains(id.name.as_str());
    }
    fn visit_import_expression(&mut self, e: &ImportExpression<'a>) {
        match &e.source {
            Expression::StringLiteral(s) => self.whole |= (self.is_runtime)(text(self.js, s.span)),
            _ => walk::walk_import_expression(self, e),
        }
    }
}

/// `js` with only the exports in `keep`; the others stay as code of the module.
pub fn keep_exports(js: &str, keep: &BTreeSet<String>) -> Result<String, String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, js, SourceType::mjs()).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(format!("the runtime does not parse: {e}"));
    }
    let mut out = String::with_capacity(js.len());
    let mut at = 0;
    for stmt in &ret.program.body {
        match stmt {
            Statement::ExportDeclaration(d) => {
                let named = |id: Option<&str>| id.is_some_and(|i| keep.contains(i));
                let used = match &d.declaration {
                    Declaration::FunctionDeclaration(f) => {
                        named(f.id.as_ref().map(|i| i.name.as_str()))
                    }
                    Declaration::ClassDeclaration(c) => {
                        named(c.id.as_ref().map(|i| i.name.as_str()))
                    }
                    Declaration::VariableDeclaration(v) => {
                        v.declarations.iter().any(|v| match &v.id {
                            BindingPattern::BindingIdentifier(i) => keep.contains(i.name.as_str()),
                            _ => true,
                        })
                    }
                    _ => true,
                };
                if !used {
                    out.push_str(&js[at..d.span.start as usize]);
                    at = d.declaration.span().start as usize;
                }
            }
            Statement::ExportNamedDeclaration(d) => {
                let kept: Vec<&str> = d
                    .specifiers
                    .iter()
                    .filter(|s| keep.contains(&s.exported.name().to_string()))
                    .map(|s| s.span.source_text(js))
                    .collect();
                out.push_str(&js[at..d.span.start as usize]);
                if !kept.is_empty() {
                    out += &format!("export {{ {} }};", kept.join(", "));
                }
                at = d.span.end as usize;
            }
            _ => {}
        }
    }
    out.push_str(&js[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(js: &str) -> Option<Vec<String>> {
        imported_names(js, &|s| s == "rt").map(|n| n.into_iter().collect())
    }

    #[test]
    fn what_a_module_uses() {
        let js = "import * as $ from 'rt'; import { b as c } from 'rt'; import { x } from 'other'; $.a(() => $.d.e);";
        assert_eq!(names(js).unwrap(), ["a", "b", "d"]);
        assert_eq!(
            names("export { m, n as o } from 'rt';").unwrap(),
            ["m", "n"]
        );
        for whole in [
            "import * as $ from 'rt'; f($);",
            "import * as $ from 'rt'; $['a']();",
            "import * as $ from 'rt'; const { a } = $;",
            "export * from 'rt';",
            "import('rt').then((m) => m.a());",
        ] {
            assert_eq!(names(whole), None, "{whole}");
        }
    }

    #[test]
    fn the_rest_goes() {
        let js = "const S = new Set(['x']);\nexport function a() { return b(); }\nfunction b() { return 1; }\nexport function c() { return S.has('x'); }\nexport const d = 2, e = 3;\nexport class F {}\nlet g = 1;\nexport { g, b as h };\n";
        let keep = ["a", "h"].map(String::from).into();
        let out = keep_exports(js, &keep).unwrap();
        assert!(
            out.contains("export function a") && out.contains("export { b as h };"),
            "{out}"
        );
        let min = crate::minify(&out, "a.js").unwrap();
        assert!(
            !min.contains("Set") && !min.contains("class") && min.contains("as h"),
            "{min}"
        );
        assert!(
            imported_names(&out, &|_| false).is_some(),
            "it still parses"
        );
    }
}
