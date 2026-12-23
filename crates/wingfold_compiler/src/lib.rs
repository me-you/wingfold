//! The compiler behind `@wingfold/compiler`, as a WebAssembly module.
//!
//! JavaScript writes a request (JSON) into memory from `alloc`, calls
//! `compile(ptr, len)`, and reads the answer (JSON) at `out_ptr()` /
//! `out_len()` and the component's own `.wasm`, if it has one, at `wasm_ptr()`
//! / `wasm_len()`. After a trap, `panic_ptr()` / `panic_len()` say why.
//! packages/compiler/index.js is the other side.

use std::cell::RefCell;

use serde::Deserialize;
use wingfold_ir::Severity;
use wingfold_js::{Engine, JsOptions, WasmLoad};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    source: String,
    /// The component function's name, or a module's file name.
    name: String,
    /// A `.wf.ts` module rather than a component.
    #[serde(default)]
    module: bool,
    #[serde(default)]
    server: bool,
    runtime: Option<String>,
    engine: Option<String>,
    wasm: Option<String>,
    #[serde(default = "yes")]
    inject_css: bool,
    #[serde(default)]
    worker_files: bool,
    #[serde(default)]
    source_map: bool,
    #[serde(default)]
    keep_imports: bool,
}

fn yes() -> bool {
    true
}

#[derive(Default)]
struct Buffers {
    input: Vec<u8>,
    out: Vec<u8>,
    wasm: Vec<u8>,
    panic: Vec<u8>,
}

thread_local! {
    static BUF: RefCell<Buffers> = RefCell::default();
}

fn run(input: &[u8]) -> Result<(serde_json::Value, Vec<u8>), String> {
    let r: Request = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let mut opts = JsOptions {
        emit_css: r.inject_css,
        worker_files: r.worker_files,
        source_map: r.source_map,
        keep_imports: r.keep_imports,
        server: r.server,
        ..Default::default()
    };
    if let Some(rt) = r.runtime {
        opts.runtime = rt;
    } else if r.server {
        opts.runtime = "@wingfold/runtime/server".into();
    }
    opts.engine = match r.engine.as_deref() {
        None | Some("auto") => Engine::Auto,
        Some("wasm") => Engine::Wasm,
        Some("static-js") => Engine::StaticJs,
        Some("dynamic-js") => Engine::Js,
        Some(e) => {
            return Err(format!(
                "engine: auto, wasm, static-js or dynamic-js (got {e})"
            ))
        }
    };
    opts.wasm_load = match r.wasm.as_deref() {
        None | Some("embed") => WasmLoad::Embed,
        Some("fetch") => WasmLoad::Fetch,
        Some("import") => WasmLoad::Import,
        Some(e) => return Err(format!("wasm: embed, fetch or import (got {e})")),
    };
    let out = if r.module {
        wingfold_js::compile_module(&r.source, &r.name, &opts)
    } else if r.server {
        wingfold_js::compile_component_ssr(&r.source, &r.name, &opts)
    } else {
        wingfold_js::compile_component(&r.source, &r.name, &opts)
    };
    let diagnostics: Vec<serde_json::Value> = out
        .diagnostics
        .iter()
        .map(|d| {
            let (line, column) = position(&r.source, d.span.start as usize);
            let (end_line, end_column) = position(&r.source, d.span.end as usize);
            serde_json::json!({
                "severity": if d.severity == Severity::Error { "error" } else { "warning" },
                "code": d.code, "message": d.message, "help": d.help,
                "line": line, "column": column, "endLine": end_line, "endColumn": end_column,
            })
        })
        .collect();
    let wasm = out
        .wasm_file(opts.wasm_load)
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    let names = if r.module {
        None
    } else {
        Some(out.dev_names_js())
    };
    Ok((
        serde_json::json!({
            "code": out.code, "map": out.map, "css": out.css, "heavy": out.heavy_file,
            "names": names, "diagnostics": diagnostics,
        }),
        wasm,
    ))
}

/// Line (from 1) and UTF-16 column (from 0) of a byte offset.
fn position(source: &str, offset: usize) -> (usize, usize) {
    let mut at = offset.min(source.len());
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    let before = &source[..at];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (
        before.matches('\n').count() + 1,
        before[start..].encode_utf16().count(),
    )
}

/// Room for a request of `len` bytes.
#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    std::panic::set_hook(Box::new(|p| {
        BUF.with(|b| {
            if let Ok(mut b) = b.try_borrow_mut() {
                b.panic = p.to_string().into_bytes();
            }
        })
    }));
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        b.input = vec![0; len];
        b.input.as_mut_ptr()
    })
}

/// Compiles the request in memory from `alloc`. The answer is `{"error": …}`
/// when the request itself was wrong.
#[no_mangle]
pub extern "C" fn compile() {
    let input = BUF.with(|b| std::mem::take(&mut b.borrow_mut().input));
    let (json, wasm) =
        run(&input).unwrap_or_else(|e| (serde_json::json!({ "error": e }), Vec::new()));
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        b.out = json.to_string().into_bytes();
        b.wasm = wasm;
    });
}

macro_rules! buffer {
    ($ptr:ident, $len:ident, $f:ident) => {
        #[no_mangle]
        pub extern "C" fn $ptr() -> *const u8 {
            BUF.with(|b| b.borrow().$f.as_ptr())
        }
        #[no_mangle]
        pub extern "C" fn $len() -> usize {
            BUF.with(|b| b.borrow().$f.len())
        }
    };
}
buffer!(out_ptr, out_len, out);
buffer!(wasm_ptr, wasm_len, wasm);
buffer!(panic_ptr, panic_len, panic);
