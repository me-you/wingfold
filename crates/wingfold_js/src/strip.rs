//! TypeScript → JavaScript: removes type syntax with oxc, nothing else.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_sourcemap::SourceMap;
use oxc_span::SourceType;
use oxc_transformer::{TransformOptions, Transformer};

pub fn strip_types(ts: &str, file_name: &str) -> Result<String, String> {
    strip(ts, file_name, None::<fn(&SourceMap) -> String>).map(|(code, _)| code)
}

/// `strip_types`, with the source map `f` makes of the printer's (JavaScript → `ts`).
pub fn strip_types_map(
    ts: &str,
    file_name: &str,
    f: impl FnOnce(&SourceMap) -> String,
) -> Result<(String, Option<String>), String> {
    strip(ts, file_name, Some(f))
}

fn strip(
    ts: &str,
    file_name: &str,
    map: Option<impl FnOnce(&SourceMap) -> String>,
) -> Result<(String, Option<String>), String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, ts, SourceType::ts().with_module(true)).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(format!("syntax error in the generated code: {e}"));
    }
    let mut program = ret.program;
    let scoping = SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();
    let mut options = TransformOptions::default();
    // Keep imports that are only used by generated code.
    options.typescript.only_remove_type_imports = true;
    let out = Transformer::new(&alloc, Path::new(file_name), &options)
        .build_with_scoping(scoping, &mut program);
    if let Some(e) = out.diagnostics.errors().next() {
        return Err(format!("stripping types failed: {e}"));
    }
    let options = CodegenOptions {
        source_map_path: map.as_ref().map(|_| file_name.into()),
        ..Default::default()
    };
    let printed = Codegen::new().with_options(options).build(&program);
    let json = map.and_then(|f| printed.map.as_ref().map(f));
    Ok((printed.code, json))
}

/// A React component file of the app (`.tsx` / `.jsx`, for islands): types removed,
/// JSX compiled for React's automatic runtime (`react/jsx-runtime`), and relative
/// imports of `.ts` / `.tsx` / `.jsx` files pointed at their built `.js`.
pub fn compile_jsx(src: &str, file_name: &str) -> Result<String, String> {
    let alloc = Allocator::default();
    let st = SourceType::from_path(file_name)
        .unwrap_or(SourceType::tsx())
        .with_module(true);
    let ret = Parser::new(&alloc, src, st).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(format!("syntax error: {e}"));
    }
    let mut program = ret.program;
    let scoping = SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();
    let options = TransformOptions::default();
    let out = Transformer::new(&alloc, Path::new(file_name), &options)
        .build_with_scoping(scoping, &mut program);
    if let Some(e) = out.diagnostics.errors().next() {
        return Err(format!("transforming JSX failed: {e}"));
    }
    let code = Codegen::new().build(&program).code;
    Ok(rewrite_relative(&code))
}

/// `"./x.tsx"`, `"./x.ts"`, `"./x.jsx"` in import / export specifiers → `"./x.js"`.
fn rewrite_relative(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(i) = rest.find(['"', '\'']) {
        let q = rest.as_bytes()[i] as char;
        out.push_str(&rest[..=i]);
        rest = &rest[i + 1..];
        let Some(end) = rest.find([q, '\n']) else {
            break;
        };
        let lit = &rest[..end];
        let before = out[..out.len() - 1].trim_end();
        let is_spec =
            before.ends_with("from") || before.ends_with("import") || before.ends_with("import(");
        match (
            is_spec && lit.starts_with('.'),
            crate::rewrite_import_source(lit).or_else(|| {
                lit.strip_suffix(".tsx")
                    .or(lit.strip_suffix(".jsx"))
                    .map(|b| format!("{b}.js"))
            }),
        ) {
            (true, Some(js)) => out.push_str(&js),
            _ => out.push_str(lit),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Minifies a JavaScript module (compress, mangle local names, no whitespace).
/// Exported names and property names are kept.
pub fn minify(js: &str, file_name: &str) -> Result<String, String> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, js, SourceType::mjs()).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(format!("{file_name}: syntax error before minifying: {e}"));
    }
    let mut program = ret.program;
    let out = oxc_minifier::Minifier::new(oxc_minifier::MinifierOptions::default())
        .minify(&alloc, &mut program);
    Ok(Codegen::new()
        .with_options(oxc_codegen::CodegenOptions::minify())
        .with_scoping(out.scoping)
        .build(&program)
        .code)
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips() {
        let js = super::strip_types(
            "let a: i32 = $.state<i32>(0); function f(x: Todo): void {}",
            "a.ts",
        )
        .unwrap();
        assert!(!js.contains("i32") && !js.contains("Todo"), "{js}");
    }

    #[test]
    fn minifies_and_keeps_exports() {
        let js = super::minify("import { x } from \"./a.js\";\nexport function render(target) {\n  const element = document.createElement(\"p\");\n  element.textContent = x + 1;\n  target.append(element);\n}\n", "a.js").unwrap();
        assert!(
            js.contains("export function render(") || js.contains("as render"),
            "{js}"
        );
        assert!(
            js.contains("\"./a.js\"") && !js.contains("element") && !js.contains('\n')
                || js.trim_end().lines().count() == 1,
            "{js}"
        );
    }
}
