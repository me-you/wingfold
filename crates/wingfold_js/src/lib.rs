//! JS backend.
//!
//! Compiles the IR of a `.wf` component (or a `.wf.ts` module) to an ES
//! module that runs on `@wingfold/runtime`. This is the baseline the WASM backend
//! is measured against, and the fallback for code that cannot run in WASM.
//!
//! Shape of a compiled component:
//!
//! ```js
//! import * as $ from "@wingfold/runtime";
//! /* lifted imports, <script host> code, scoped CSS */
//! const $t0 = $.template("<p><!></p>");          // one per block
//! export default function Name($$props) {
//!   /* <script> with signal reads/writes rewritten */
//!   return $b0();
//!   function $b0() {                              // one per block
//!     const $f = $t0(), $n = $.nodes($f);
//!     const $e0 = $.at($n, [0, 0]);
//!     $.text($e0, () => $.get(count));
//!     return $f;
//!   }
//! }
//! ```

mod css;
mod direct;
mod heavy;
mod map;
mod rewrite;
mod shake;
mod ssr;
mod strip;

pub use ssr::compile_component_ssr;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use wingfold_ir::names::function_name;
use wingfold_ir::*;
use wingfold_syntax::{Document, Script, ScriptKind, Span};

pub use css::scope_css;
pub use rewrite::rewrite_import_source;
use rewrite::{rewrite_expr_at, rewrite_program_full, Mode, RewriteOpts, WasmHooks};
pub use shake::{imported_names, keep_exports};
pub use strip::{compile_jsx, minify, strip_types};
use wingfold_wasm::WasmPlan;

/// How the numeric part of a component runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    /// Everything in the JS runtime, dependencies tracked at run time.
    /// Kept as a baseline and for isolating problems (`--dynamic-js`).
    Js,
    /// Numeric part in a generated JS engine with a compile-time schedule
    /// (`--static-js`). Most of the speed-up comes from this schedule, and it
    /// needs no async loading or `.wasm` file.
    StaticJs,
    /// Numeric part in WebAssembly (`--wasm`): faster for heavy computation
    /// and uses less memory per instance.
    Wasm,
    /// Default: per component, WebAssembly where it is measurably faster
    /// (sorting, deriveds that walk an array on every change, long chains;
    /// see `WasmPlan::heavy`), the JS engine elsewhere. Small updates are as
    /// fast in both, and the JS engine costs no extra request on first load.
    #[default]
    Auto,
}

pub struct JsOptions {
    /// Module specifier the generated code imports the runtime from.
    pub runtime: String,
    /// The output runs on the server (`runtime` is the server's): `$derived.heavy` computes in place.
    pub server: bool,
    pub engine: Engine,
    /// How a `--wasm` component gets its module.
    pub wasm_load: WasmLoad,
    /// Components add their own `<style>` (`$.css` in the browser, `$$r.css`
    /// on the server). Off in Kit, which serves the CSS of all components itself.
    pub emit_css: bool,
    /// Workers as files instead of blobs (Kit), for pages whose Content-Security-Policy
    /// allows workers from 'self' only: `$derived.heavy` gets `<Name>.heavy.js` next to the
    /// component (`JsOutput::heavy_file`), `worker` components the runtime's `worker.js`.
    pub worker_files: bool,
    /// `JsOutput::map`: a source map to the `.wf` (or `.wf.ts`) source.
    pub source_map: bool,
    /// Imports stay as written (`./Card.wf`, not `./Card.js`): for bundlers that
    /// compile `.wf` files themselves.
    pub keep_imports: bool,
}

/// Where the WebAssembly module of a component comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WasmLoad {
    /// `<Name>.wasm` next to the JS, fetched relative to `import.meta.url`
    /// (compiled while it downloads; cached by the browser on its own).
    #[default]
    Fetch,
    /// `import wasm from "./<Name>.wasm"`: the platform or bundler compiles it
    /// ahead of time and hands over a `WebAssembly.Module`. Cloudflare Workers
    /// need this: they can't compile WebAssembly from bytes at run time.
    Import,
    /// The bytes as base64 inside the JS (a single file, no extra request).
    Embed,
}

impl Default for JsOptions {
    fn default() -> Self {
        Self {
            runtime: "@wingfold/runtime".into(),
            server: false,
            engine: Engine::default(),
            wasm_load: WasmLoad::default(),
            emit_css: true,
            worker_files: false,
            source_map: false,
            keep_imports: false,
        }
    }
}

/// Who chose a component's engine, for messages and the debug panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EngineChoice {
    /// The build did (`--wasm`, `--static-js`, `--dynamic-js`).
    #[default]
    Build,
    /// The component did (`engine="wasm"`, `worker`): what it says.
    Component(String),
    /// `Engine::Auto` did, and why.
    Auto(String),
}

pub struct JsOutput {
    /// The ES module, or `None` if there were errors.
    pub code: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Present when compiled with `wasm: true` and something moved to WASM.
    pub wasm: Option<WasmPlan>,
    /// The engine the component got (`Auto` resolved to `StaticJs`, `Wasm` or `Js`).
    pub engine: Engine,
    /// Why `Auto` chose run-time tracking (`Js`) for this component.
    pub dynamic_reason: Option<String>,
    /// Who chose `engine`, and why.
    pub choice: EngineChoice,
    /// `$derived.heavy` values computed on the main thread, and why (the others run in a worker).
    pub heavy_main: Vec<String>,
    /// With `worker_files`: the worker of its `$derived.heavy` values, to write as `<Name>.heavy.js`.
    pub heavy_file: Option<String>,
    /// With `source_map`: the map (JSON).
    pub map: Option<String>,
    /// Without `emit_css`: the component's CSS, scoped.
    pub css: Option<String>,
}

impl JsOutput {
    /// Development builds: the names the debug panel shows for the values the
    /// component's engine (static JS / WASM) keeps, by slot number, as JS
    /// (`[["count", false], ["double", true]]`; `true`: a `$derived`).
    pub fn engine_names_js(&self) -> String {
        let slots = self
            .wasm
            .as_ref()
            .map(|p| p.slots.as_slice())
            .unwrap_or_default();
        let items: Vec<String> = slots
            .iter()
            .map(|s| format!("[{:?}, {}]", s.name, s.derived))
            .collect();
        format!("[{}]", items.join(", "))
    }

    /// Development builds: the engine the component runs on and why, for the
    /// debug panel, as JS (`{ on: "Wasm", by: "auto", why: "sorts an array" }`).
    pub fn runs_js(&self) -> String {
        let on = match (&self.wasm, self.engine) {
            (None, _) => "JS",
            (_, Engine::Wasm) => "Wasm",
            _ => "static JS",
        };
        let (by, why) = match &self.choice {
            EngineChoice::Build => ("build", ""),
            EngineChoice::Component(why) => ("component", why.as_str()),
            EngineChoice::Auto(why) => ("auto", why.as_str()),
        };
        let small = self.engine == Engine::Wasm
            && by == "auto"
            && self.wasm.as_ref().is_some_and(|p| p.heavy_by_items);
        format!(
            "{{ on: {on:?}, by: {by:?}, why: {}, items: {small} }}",
            serde_json::json!(why)
        )
    }

    /// Development builds: the names of the component's `$state`s and
    /// `$derived`s that JS keeps, and its engine's (a bundler may shorten them
    /// in the code), as `register` / `define` of the runtime take them.
    pub fn dev_names_js(&self) -> String {
        let code = self.code.as_deref().unwrap_or_default();
        let names = |call: &str| -> String {
            let v: Vec<String> = code
                .split("let ")
                .skip(1)
                .filter_map(|rest| {
                    let (name, after) = rest.split_once(" = ")?;
                    (after.starts_with(call)
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || c == '_' || c == '$'))
                    .then(|| format!("{name:?}"))
                })
                .collect();
            v.join(", ")
        };
        format!(
            "{{ state: [{}], derived: [{}], engine: {}, runs: {} }}",
            names("$.state("),
            names("$.derived("),
            self.engine_names_js(),
            self.runs_js()
        )
    }

    /// The `.wasm` file to write next to the JS, if the component loads one.
    pub fn wasm_file(&self, load: WasmLoad) -> Option<&[u8]> {
        (self.engine == Engine::Wasm && load != WasmLoad::Embed)
            .then(|| self.wasm.as_ref().map(|p| p.bytes.as_slice()))
            .flatten()
    }
}

fn fail(mut diagnostics: Vec<Diagnostic>, d: Diagnostic) -> JsOutput {
    diagnostics.push(d);
    JsOutput {
        code: None,
        diagnostics,
        wasm: None,
        engine: Engine::Js,
        dynamic_reason: None,
        choice: Default::default(),
        heavy_main: Vec::new(),
        heavy_file: None,
        map: None,
        css: None,
    }
}

/// `worker`: array slots the JS side never reads (only `let x = $engine.wasm_slot($i, k)` and
/// `$.set(x, …)` mention them) and whose records hold no strings. The Worker doesn't send
/// their changes back: nothing on the main thread would look at them. (Strings are kept,
/// since the string table's sweep reads every string the instance holds.)
fn quiet_arrays(p: &WasmPlan, module: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for (k, fields) in &p.arrays {
        if fields.iter().any(|(_, t)| *t == 3) {
            continue;
        }
        let Some(slot) = p.slots.get(*k as usize) else {
            continue;
        };
        let name = &slot.name;
        let decl = format!("let {name} = $engine.wasm_slot($i, {k})");
        let set = format!("$.set({name}, ");
        let mut rest = module.replacen(&decl, "", 1);
        rest = rest.replace(&set, "$.set(_, ");
        let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let used = rest.match_indices(name.as_str()).any(|(i, _)| {
            let before = rest[..i].chars().next_back();
            let after = rest[i + name.len()..].chars().next();
            !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
        });
        if !used {
            out.push(*k);
        }
    }
    out
}

/// `worker`: a function that stays in JS, writes an engine value and reads an
/// engine derived value. In the Worker the derived updates after the function
/// returns, so the read would see the old value (`"save() changes count and reads total"`).
fn worker_stale_read(ir: &ComponentIr, p: &WasmPlan) -> Option<String> {
    let slot = |id: &u32| {
        p.slot_of
            .get(&ir.signals[*id as usize].name)
            .map(|k| &p.slots[*k as usize])
    };
    for f in &ir.functions {
        if p.fn_handlers.contains_key(&f.name) {
            continue;
        }
        let Some(w) = f.writes.iter().find_map(&slot) else {
            continue;
        };
        if let Some(r) = f.reads.iter().filter_map(&slot).find(|s| s.derived) {
            return Some(format!(
                "{}(), which runs in JS, changes {} and reads {}",
                f.name, w.name, r.name
            ));
        }
    }
    None
}

/// A part of the runtime with a file of its own (`engine`, `heavy`, …): where to import it from,
/// next to `runtime` (`@wingfold/runtime/engine`, `/wingfold/engine.js`).
pub fn runtime_part(runtime: &str, part: &str) -> String {
    let (dir, file) = runtime.rsplit_once('/').unwrap_or(("", runtime));
    match file.rsplit_once('.') {
        Some((_, ext @ ("js" | "mjs" | "ts"))) => format!("{dir}/{part}.{ext}"),
        _ => format!("{runtime}/{part}"),
    }
}

/// The runtime's imports of a module: `$`, and the parts its code uses.
fn runtime_imports(code: &str, opts: &JsOptions) -> String {
    let mut out = format!("import * as $ from {:?};\n", opts.runtime);
    for (name, part) in [
        ("$engine", "engine"),
        ("$engine_worker", "engine-worker"),
        ("$heavy", "heavy"),
    ] {
        if !code.contains(&format!("{name}.")) {
            continue;
        }
        let _ = if opts.server {
            // The server's runtime is one file.
            writeln!(out, "const {name} = $;")
        } else {
            writeln!(
                out,
                "import * as {name} from {:?};",
                runtime_part(&opts.runtime, part)
            )
        };
    }
    out
}

/// Defines `$hj<n>` for each `$derived.heavy` (see `heavy.rs`) and returns the
/// ones that stay on the main thread, with why (`"stats: `load` is async"`).
/// With `file` (the name the worker file gets, `Name.heavy.js`), its content is returned
/// instead of going into the module as a string.
fn heavy_defs(
    jobs: &[Result<heavy::HeavyJob, String>],
    fns: &HashMap<String, Result<String, String>>,
    imports: &HashMap<String, heavy::Imported>,
    file: Option<&str>,
    module: &mut String,
) -> (Vec<String>, Option<String>) {
    if jobs.is_empty() {
        return (Vec::new(), None);
    }
    let (w, why) = heavy::worker(jobs, fns, imports);
    let mut out_file = None;
    if let (Some(w), Some(name)) = (&w, file) {
        out_file = Some(heavy::worker_file(w));
        let _ = writeln!(
            module,
            "const $hw = $heavy.heavy_worker(\"\", [], new URL({:?}, import.meta.url).href);",
            format!("./{name}")
        );
    } else if let Some(w) = &w {
        // Modules it imports: their URLs resolved from this module, at run time.
        let imports: Vec<String> = w
            .imports
            .iter()
            .map(|(spec, names)| {
                let names: Vec<String> = names
                    .iter()
                    .map(|(n, l)| format!("[{n:?}, {l:?}]"))
                    .collect();
                format!(
                    "[new URL({spec:?}, import.meta.url).href, [{}]]",
                    names.join(", ")
                )
            })
            .collect();
        let imports = if imports.is_empty() {
            String::new()
        } else {
            format!(", [{}]", imports.join(", "))
        };
        let _ = writeln!(
            module,
            "const $hw = $heavy.heavy_worker({}{imports});",
            serde_json::to_string(&w.src).unwrap()
        );
    }
    let mut main = Vec::new();
    for (n, (job, why)) in jobs.iter().zip(&why).enumerate() {
        match why {
            None => {
                let _ = writeln!(module, "const $hj{n} = [$hw, {n}];");
            }
            Some(why) => {
                if job.is_ok() {
                    let _ = writeln!(module, "const $hj{n} = null;");
                }
                match job {
                    Ok(j) => main.push(format!("{}: {why}", j.name)),
                    Err(_) => main.push(why.clone()),
                }
            }
        }
    }
    (main, out_file)
}

/// WASM slots that no JS-side code reads or writes: they need no JS proxy.
/// A `<script>` function that stays in JS and writes an array slot: `"update() changes rows"`.
fn js_array_writer(ir: &ComponentIr, p: &WasmPlan) -> Option<String> {
    let arrays: HashSet<u32> = p.arrays.iter().map(|(k, _)| *k).collect();
    for f in &ir.functions {
        if p.fn_handlers.contains_key(&f.name) {
            continue;
        }
        for w in &f.writes {
            let name = &ir.signals[*w as usize].name;
            if p.slot_of.get(name).is_some_and(|k| arrays.contains(k)) {
                return Some(format!(
                    "{}(), which runs in JS, changes the array {name}",
                    f.name
                ));
            }
        }
    }
    None
}

fn wasm_only_slots(ir: &ComponentIr, p: &WasmPlan) -> HashSet<String> {
    let mut used: HashSet<SignalId> = HashSet::new();
    let mut add = |deps: &[SignalId]| used.extend(deps.iter().copied());
    for s in &ir.signals {
        if !p.slot_of.contains_key(&s.name) {
            add(&s.deps);
        }
    }
    for f in &ir.functions {
        if !p.fn_handlers.contains_key(&f.name) {
            add(&f.reads);
            add(&f.writes);
        }
    }
    // `$effect` runs in JS: what it touches needs a JS-side handle.
    for e in &ir.effects {
        add(&e.reads);
        add(&e.writes);
    }
    let root = ir.template.root;
    for b in &ir.template.blocks {
        for (i, bind) in b.bindings.iter().enumerate() {
            if b.id == root && p.root_bindings.contains_key(&i) {
                continue;
            }
            if p.inline_handlers.contains_key(&(b.id, i)) {
                continue;
            }
            match &bind.kind {
                BindingKind::Text { value }
                | BindingKind::ElementText { value }
                | BindingKind::Attr { value, .. }
                | BindingKind::Spread { value }
                | BindingKind::Select { value, .. } => add(&value.deps),
                BindingKind::Event { handler, .. } => {
                    // `onclick={fn}` naming a WASM function reads nothing on the JS side.
                    if !p.fn_handlers.contains_key(handler.code.trim()) {
                        add(&handler.deps)
                    }
                }
                BindingKind::Bind { target, .. } => add(&target.deps),
                BindingKind::If { branches, .. } => {
                    branches.iter().for_each(|br| add(&br.test.deps))
                }
                BindingKind::Await { promise, .. } => add(&promise.deps),
                BindingKind::Each { list, key, .. } => {
                    add(&list.deps);
                    if let Some(k) = key {
                        add(&k.deps);
                    }
                }
                BindingKind::Component { props, .. } => {
                    props.iter().for_each(|pr| add(&pr.value.deps))
                }
                BindingKind::Render { call } => add(&call.deps),
            }
        }
    }
    p.slots
        .iter()
        .filter(|s| {
            ir.signals
                .iter()
                .find(|x| x.name == s.name)
                .is_some_and(|x| !used.contains(&x.id))
        })
        .map(|s| s.name.clone())
        .collect()
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// --------------------------------------------------------------- component

pub fn compile_component(source: &str, name: &str, opts: &JsOptions) -> JsOutput {
    let mut out = compile_component_inner(source, name, opts);
    // `<script ssr="client">`: the server left the region empty, so the browser draws it there
    // (while hydrating the rest of the page around it).
    let doc = wingfold_syntax::parse(source).ok();
    let client_only = |d: &Document| {
        d.script
            .as_ref()
            .is_some_and(|s| s.ssr.as_deref() == Some("client"))
    };
    if let Some(doc) = doc.filter(client_only) {
        if let Some(code) = &mut out.code {
            let name = function_name(name, &doc);
            let from = format!("export default function {name}(");
            if code.contains(&from) {
                *code = code.replacen(&from, &format!("function {name}("), 1)
                    + &format!("export default $.client_only({name});\n");
            }
        }
    }
    out
}

/// Why `Auto` leaves a component to the JS runtime: nothing for an engine to run.
pub const NOTHING_COMPILED: &str =
    "no numeric value whose order of computation is known at compile time";
/// Why `Auto` takes static JS.
pub const NOTHING_HEAVY: &str = "no heavy computation: WASM would be as fast and add a download";

fn compile_component_inner(source: &str, name: &str, opts: &JsOptions) -> JsOutput {
    let built = build(source, name);
    let diags = built.diagnostics;
    let Some(ir) = built.ir else {
        return JsOutput {
            code: None,
            diagnostics: diags,
            wasm: None,
            engine: opts.engine,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main: Vec::new(),
            heavy_file: None,
            map: None,
            css: None,
        };
    };
    if diags.iter().any(|d| d.severity == Severity::Error) {
        return JsOutput {
            code: None,
            diagnostics: diags,
            wasm: None,
            engine: opts.engine,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main: Vec::new(),
            heavy_file: None,
            map: None,
            css: None,
        };
    }
    let doc = wingfold_syntax::parse(source).expect("already parsed by build()");
    let names: HashSet<String> = ir.signals.iter().map(|s| s.name.clone()).collect();

    let worker = doc.script.as_ref().is_some_and(|s| s.worker);
    // The module builds root-block `{#if}` itself, except in a Worker.
    let mut plan = if opts.engine != Engine::Js {
        Some(wingfold_wasm::plan(&ir, doc.script.as_ref(), !worker)).filter(|p| !p.is_empty())
    } else {
        None
    };
    let wanted = doc.script.as_ref().and_then(|s| s.engine.as_deref());
    if worker && opts.engine == Engine::Auto && plan.is_none() {
        let s = doc.script.as_ref().unwrap();
        return fail(
            diags,
            Diagnostic::error("WF406", "`worker` runs the WASM part of the component in a Worker, but nothing in it can run in WASM", s.span)
                .with_help("`wingfold build --wasm` lists why each value stays in JS; remove `worker` if the component has no heavy computation"),
        );
    }
    let dynamic_reason = plan.as_ref().and_then(|p| {
        if p.arrays.is_empty() {
            // A compiled engine saves about a microsecond per update here, for ten times the code.
            return Some("a few values and no engine array: the smallest output".to_string());
        }
        js_array_writer(&ir, p).map(|why| format!("{why}; arrays can be changed in place"))
    });
    let engine = match (opts.engine, wanted) {
        // The component says where it goes (`<script engine="…">`): it knows its data.
        (Engine::Auto, Some("wasm")) if plan.is_some() => Engine::Wasm,
        (Engine::Auto, Some("js")) => Engine::StaticJs,
        // `worker`: the WASM module is what goes to the Worker.
        (Engine::Auto, _) if worker && plan.is_some() => Engine::Wasm,
        (Engine::Auto, _) if plan.as_ref().is_some_and(|p| p.heavy.is_some()) => Engine::Wasm,
        // No array to keep, or JS code rewriting an array the engine would own: each handler
        // would copy the whole array out and back. Run-time tracking edits it in place.
        (Engine::Auto, _) if dynamic_reason.is_some() => Engine::Js,
        (Engine::Auto, _) => Engine::StaticJs,
        (e, _) => e,
    };
    let choice = match (opts.engine, wanted) {
        (Engine::Auto, Some(e)) if e == "js" || plan.is_some() => {
            EngineChoice::Component(format!("engine={e:?}"))
        }
        (Engine::Auto, _) if worker => EngineChoice::Component("worker".into()),
        (Engine::Auto, _) => EngineChoice::Auto(match (&plan, &dynamic_reason) {
            (None, _) => NOTHING_COMPILED.into(),
            (Some(p), _) if p.heavy.is_some() => p.heavy.clone().unwrap(),
            (_, Some(why)) => why.clone(),
            _ => NOTHING_HEAVY.into(),
        }),
        _ => EngineChoice::Build,
    };
    if engine == Engine::Js {
        plan = None;
    }
    // Only the WASM engine builds blocks: with the JS engine they stay with the runtime.
    if engine != Engine::Wasm {
        if let Some(p) = &mut plan {
            p.owned.clear();
            p.owned_lists.clear();
            p.templates.clear();
            // Row handlers take the row's key, which only rows the module builds pass.
            for k in std::mem::take(&mut p.row_handlers) {
                p.inline_handlers.remove(&k);
            }
        }
    }
    let dynamic_reason = if engine == Engine::Js && opts.engine == Engine::Auto {
        dynamic_reason
    } else {
        None
    };
    let worker = worker && engine == Engine::Wasm;
    if worker {
        if let (Some(p), Some(s)) = (&plan, &doc.script) {
            if let Some(why) = worker_stale_read(&ir, p) {
                return fail(
                    diags,
                    Diagnostic::error("WF406", format!("with `worker`, {why}"), s.span).with_help(
                        "the Worker computes the derived value after the function returns, so the function would read the old one; \
                         move the function into <script> so it runs in WASM, or read the value in a $effect",
                    ),
                );
            }
        }
    }
    let hooks = plan.as_ref().map(|p| WasmHooks {
        slots: p.slot_of.clone(),
        fns: p
            .fn_handlers
            .iter()
            .map(|(n, h)| {
                (
                    n.clone(),
                    (*h, p.fn_params.get(n).cloned().unwrap_or_default()),
                )
            })
            .collect(),
        unread: wasm_only_slots(&ir, p),
    });

    let mapped = opts.source_map && map::usable(source);
    let ropts = |at: u32| RewriteOpts {
        base: mapped.then_some(at),
        keep_imports: opts.keep_imports,
    };
    let mut module = String::new();
    if let Some(p) = &plan {
        let types: Vec<String> = p.slots.iter().map(|s| s.ty.code().to_string()).collect();
        let strings = serde_json::to_string(&p.strings).unwrap();
        let arrays: serde_json::Map<String, serde_json::Value> = p
            .arrays
            .iter()
            .map(|(k, fields)| (k.to_string(), serde_json::json!(fields)))
            .collect();
        let arrays = serde_json::Value::Object(arrays);
        if engine == Engine::Wasm {
            let src = match opts.wasm_load {
                WasmLoad::Fetch => {
                    format!("new URL({:?}, import.meta.url)", format!("./{name}.wasm"))
                }
                WasmLoad::Import => {
                    let _ = writeln!(module, "import $wasm from {:?};", format!("./{name}.wasm"));
                    "$wasm".to_string()
                }
                WasmLoad::Embed => format!("{:?}", base64(&p.bytes)),
            };
            let load = if worker {
                "$engine_worker.wasm_load_worker"
            } else {
                "$engine.wasm_load"
            };
            // `worker`: the arrays JS never reads are filled in below (`/*$quiet*/`).
            let quiet = if worker { "/*$quiet*/" } else { "" };
            // The blocks the module builds: [template, HTML for hydration, marks].
            let blocks = if p.templates.is_empty() {
                String::new()
            } else {
                let list: Vec<serde_json::Value> = p
                    .templates
                    .iter()
                    .map(|t| {
                        serde_json::json!([
                            t.words,
                            t.html,
                            t.marks
                                .iter()
                                .map(|(k, path)| {
                                    let mut v = vec![*k as u32];
                                    v.extend(path);
                                    v
                                })
                                .collect::<Vec<_>>()
                        ])
                    })
                    .collect();
                format!(", {}", serde_json::Value::Array(list))
            };
            let _ = writeln!(
                module,
                "const $wm = await {load}({src}, [{}], {strings}, {arrays}{quiet}{blocks});",
                types.join(", ")
            );
        } else {
            let _ = writeln!(
                module,
                "const $wm = $engine.js_engine({}, [{}], {strings}, {arrays});",
                p.js_engine,
                types.join(", ")
            );
        }
    }

    // <script>: imports lifted to module level, the rest becomes the component body.
    let mut body = String::new();
    let mut heavy_jobs = Vec::new();
    if plan.is_some() {
        body.push_str("const $i = $engine.wasm_instance($wm);\n");
    }
    if let Some(s) = &doc.script {
        match rewrite_program_full(
            &s.content,
            &names,
            Mode::ComponentScript,
            hooks.as_ref(),
            true,
            ropts(s.content_span.start),
        ) {
            Ok(r) => {
                for i in &r.imports {
                    module.push_str(i);
                    module.push_str(";\n");
                }
                body.push_str(&r.code);
                heavy_jobs = r.heavy;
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

    // <script host>: module level, as written (imports of .wf files renamed).
    if let Some(s) = &doc.host_script {
        match rewrite_program_full(
            &s.content,
            &HashSet::new(),
            Mode::Module,
            None,
            false,
            ropts(s.content_span.start),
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

    // `$derived.heavy`: the worker, with the functions of this file the expressions call.
    let mut fns = HashMap::new();
    let mut imports = HashMap::new();
    if !heavy_jobs.is_empty() {
        for s in [&doc.host_script, &doc.script].into_iter().flatten() {
            fns.extend(heavy::top_level_fns(&s.content));
            imports.extend(heavy::top_level_imports(&s.content, opts.keep_imports));
        }
    }
    let heavy_name = format!("{name}.heavy.js");
    let (heavy_main, heavy_file) = heavy_defs(
        &heavy_jobs,
        &fns,
        &imports,
        opts.worker_files.then_some(heavy_name.as_str()),
        &mut module,
    );

    let mut css_out = None;
    if let Some(style) = &ir.style {
        let css = scope_css(&style.css, &style.scope_class);
        if !opts.emit_css {
            css_out = Some(css);
        } else {
            let _ = writeln!(
                module,
                "$.css({:?}, {});",
                style.scope_class,
                serde_json::to_string(css.trim()).unwrap()
            );
        }
    }

    let mut gen = Gen {
        ir: &ir,
        rows: HashMap::new(),
        names: &names,
        diags: Vec::new(),
        wasm: plan.as_ref(),
        selectors: Vec::new(),
        source: mapped.then_some(source),
        keep_imports: opts.keep_imports,
    };
    gen.plan_rows();
    for b in &ir.template.blocks {
        let _ = writeln!(
            module,
            "const $t{} = $.template({}{});",
            b.id,
            serde_json::to_string(&b.html).unwrap(),
            match b.namespace {
                Namespace::Html => "",
                Namespace::Svg => r#", "svg""#,
                Namespace::MathMl => r#", "math""#,
            }
        );
    }

    let _ = writeln!(
        module,
        "\nexport default function {}($$props) {{",
        function_name(name, &doc)
    );
    module.push_str(&body);
    module.push('\n');
    let mut blocks = String::new();
    for s in &ir.template.snippets {
        gen.snippet(s, &mut blocks);
    }
    for b in &ir.template.blocks {
        gen.block(b, &mut blocks);
    }
    for s in &gen.selectors {
        let _ = writeln!(module, "const $sel_{s} = $.selector({s});");
    }
    let _ = writeln!(module, "return $b{}();", ir.template.root);
    module.push_str(&blocks);
    module.push_str("}\n");
    if let (true, Some(p)) = (worker, &plan) {
        let quiet = quiet_arrays(p, &map::settle(&module).0);
        let list = match (quiet.is_empty(), opts.worker_files) {
            (_, true) => format!(", {quiet:?}, true"),
            (true, false) => String::new(),
            (false, false) => format!(", {quiet:?}"),
        };
        module = module.replacen("/*$quiet*/", &list, 1);
    }

    let mut diags = diags;
    diags.extend(gen.diags);
    if diags.iter().any(|d| d.severity == Severity::Error) {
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
    module.insert_str(0, &runtime_imports(&module, opts));
    let printed = print(
        &module,
        &format!("{name}.ts"),
        mapped.then_some((source, format!("{name}.wf"))),
    );
    match printed {
        Ok((js, map)) => JsOutput {
            code: Some(js),
            diagnostics: diags,
            wasm: plan,
            engine,
            dynamic_reason,
            choice,
            heavy_main,
            heavy_file,
            map,
            css: css_out,
        },
        Err(e) => fail(
            diags,
            Diagnostic::error("WF403", e, Span::default())
                .with_help(format!("generated code:\n{module}")),
        ),
    }
}

/// The module's text → JavaScript, with a source map to `source` (its text and file name) if wanted.
fn print(
    module: &str,
    file_name: &str,
    source: Option<(&str, String)>,
) -> Result<(String, Option<String>), String> {
    let Some((source, file)) = source else {
        return strip_types(module, file_name).map(|js| (js, None));
    };
    let (text, marks) = map::settle(module);
    strip::strip_types_map(&text, file_name, |m| {
        map::compose(m, &text, &marks, source, &file)
    })
}

struct Gen<'a> {
    ir: &'a ComponentIr,
    names: &'a HashSet<String>,
    diags: Vec<Diagnostic>,
    wasm: Option<&'a WasmPlan>,
    /// State compared with a row's value in `{#each}` rows (`sel === row.id`): gets a `$.selector`.
    selectors: Vec<String>,
    /// Rows of engine arrays written directly (`direct.rs`), by their block.
    rows: HashMap<BlockId, direct::Rows>,
    /// The component's source, when expressions are marked for the source map.
    source: Option<&'a str>,
    /// `import("./Card.wf")` in an expression stays as written.
    keep_imports: bool,
}

fn is_ident(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
}

/// What a `<select>` shows, for `$.select`: `undefined` leaves the choice alone.
/// `v`: an expression in parentheses.
fn select_value(v: &str, spread: bool) -> String {
    if spread {
        format!("{v}?.value ?? undefined")
    } else {
        format!("{v} ?? \"\"")
    }
}

impl Gen<'_> {
    /// The variable that `bind:` writes (reported when it is not one).
    fn bound(&mut self, prop: &str, target: &ExprIr, span: Span) -> Option<String> {
        if !is_ident(&target.code) {
            self.diags.push(Diagnostic::error(
                "WF404",
                format!("bind:{prop} takes only a variable name (`{}`)", target.code),
                span,
            ));
            return None;
        }
        Some(target.code.trim().to_string())
    }

    /// A rewritten expression, wrapped in parentheses.
    fn x(&mut self, e: &ExprIr, locals: &[String], span: Span) -> String {
        self.x_in(e, self.names, locals, span)
    }

    /// `x`, where `signals` are the component's signals in scope.
    fn x_in(
        &mut self,
        e: &ExprIr,
        signals: &HashSet<String>,
        locals: &[String],
        span: Span,
    ) -> String {
        let mut names = signals.clone();
        names.extend(locals.iter().cloned());
        // Runtime tracking only: `sel === row.id` in a row → one selector instead of an update of every row.
        let code = if self.wasm.is_none() {
            let (code, sels) = rewrite::selector_pass(&e.code, self.names, locals, None);
            for s in sels {
                if !self.selectors.contains(&s) {
                    self.selectors.push(s);
                }
            }
            code
        } else {
            e.code.clone()
        };
        // Where the expression is: inside its binding, as written.
        let at = self.source.and_then(|s| {
            let i = s
                .get(span.start as usize..span.end as usize)?
                .find(e.code.as_str())?;
            Some(span.start + i as u32)
        });
        let opts = RewriteOpts {
            base: at.filter(|_| code == e.code),
            keep_imports: self.keep_imports,
        };
        match rewrite_expr_at(&code, &names, opts) {
            Ok(c) => match at {
                Some(at) if code != e.code => format!("{}({c}){}", map::written(at), map::none()),
                _ => format!("({c})"),
            },
            Err(msg) => {
                self.diags.push(Diagnostic::error(
                    "WF003",
                    format!("syntax error in an expression: {msg}"),
                    span,
                ));
                "undefined".into()
            }
        }
    }

    /// `{#each slot as t (t.field)}` over an engine array slot → (slot name, key field index or -1).
    fn engine_each(
        &self,
        list: &ExprIr,
        item: &str,
        key: Option<&ExprIr>,
        locals: &[String],
    ) -> Option<(String, i32)> {
        let w = self.wasm?;
        let name = list.code.trim();
        if locals.iter().any(|l| l == name) || !is_ident(item) {
            return None;
        }
        let &k = w.slot_of.get(name)?;
        if !matches!(w.slots[k as usize].ty, wingfold_wasm::NumTy::Arr(_)) {
            return None;
        }
        let fields = &w.arrays.iter().find(|(s, _)| *s == k)?.1;
        let key_field = match key {
            None => -1,
            Some(kx) => {
                let field = kx.code.trim().strip_prefix(&format!("{}.", item.trim()))?;
                fields.iter().position(|(n, _)| n == field)? as i32
            }
        };
        Some((name.to_string(), key_field))
    }

    /// Finds the `{#each}` rows whose bindings the list writes.
    fn plan_rows(&mut self) {
        let ir = self.ir;
        for b in &ir.template.blocks {
            for bind in &b.bindings {
                let BindingKind::Each {
                    item,
                    index,
                    key,
                    block,
                    ..
                } = &bind.kind
                else {
                    continue;
                };
                // `{ a, b }` as the item: a derived per name.
                if !is_ident(item) {
                    continue;
                }
                let row = &ir.template.blocks[*block as usize];
                let tracked = self.wasm.is_none();
                // `sel === row.id` where `row.id` is the key: the list writes the two rows concerned.
                let mut selectors: Vec<String> = Vec::new();
                let mut by_key: HashMap<usize, String> = HashMap::new();
                for (i, b) in row.bindings.iter().enumerate() {
                    let (
                        Some(k),
                        BindingKind::Attr { value, .. }
                        | BindingKind::Text { value }
                        | BindingKind::ElementText { value },
                    ) = (key, &b.kind)
                    else {
                        continue;
                    };
                    let (code, sels) =
                        rewrite::selector_pass(&value.code, self.names, &row.locals, Some(&k.code));
                    if sels.is_empty() {
                        continue;
                    }
                    by_key.insert(i, code);
                    for s in sels {
                        if !selectors.contains(&s) {
                            selectors.push(s);
                        }
                    }
                }
                let has_selector = |i: usize, e: &ExprIr| {
                    let code = by_key.get(&i).unwrap_or(&e.code);
                    tracked
                        && !rewrite::selector_pass(code, self.names, &row.locals, None)
                            .1
                            .is_empty()
                };
                if let Some(mut r) =
                    direct::rows(row, index.as_deref().map(str::trim), has_selector)
                {
                    by_key.retain(|i, _| r.direct.contains(i));
                    selectors
                        .retain(|s| by_key.values().any(|c| c.contains(&format!("$now_{s}$"))));
                    r.by_key = by_key;
                    r.selectors = selectors;
                    self.rows.insert(*block, r);
                }
            }
        }
    }

    /// `, ($p, item, index) => { … }, flags`: writes a row (`$p`: its nodes, in the order of `direct`).
    /// The item and the index are plain values in it.
    fn row_writer(&mut self, block: BlockId, item: &str, index: Option<&str>) -> String {
        let Some(rows) = self.rows.get(&block).cloned() else {
            return String::new();
        };
        let b = &self.ir.template.blocks[block as usize];
        let locals: Vec<String> = b
            .locals
            .iter()
            .filter(|l| *l != item && Some(l.as_str()) != index)
            .cloned()
            .collect();
        // A signal of the component by the item's name is hidden in the row.
        let params = [Some(item), index].into_iter().flatten();
        let names = self.names;
        let hidden: HashSet<String> = names
            .iter()
            .filter(|n| !params.clone().any(|p| p == n.as_str()))
            .cloned()
            .collect();
        let mut out = format!(
            ", ($p, {}) => {{ ",
            params.clone().collect::<Vec<_>>().join(", ")
        );
        for (at, &i) in rows.direct.iter().enumerate() {
            let bind = &b.bindings[i];
            let (put, value) = match &bind.kind {
                BindingKind::Attr { name, value } => {
                    (format!("$.put_attr($p[{at}], {name:?}, "), value)
                }
                BindingKind::Text { value } | BindingKind::ElementText { value } => {
                    (format!("$.put($p[{at}], "), value)
                }
                _ => unreachable!("only texts and attributes are written by the list"),
            };
            let code = match rows.by_key.get(&i) {
                Some(code) => {
                    let mut value = value.clone();
                    value.code = code.clone();
                    self.x_in(&value, &hidden, &locals, bind.span)
                }
                None => self.x_in(value, &hidden, &locals, bind.span),
            };
            let _ = write!(out, "{put}{code}); ");
        }
        let _ = write!(out, "}}, {}", rows.flags);
        if !rows.selectors.is_empty() {
            for s in &rows.selectors {
                out = out.replace(&format!("$now_{s}$"), &format!("$.peek({s})"));
            }
            let _ = write!(out, ", [{}]", rows.selectors.join(", "));
        }
        out
    }

    /// The item's name in the rows of `block`, and whether they are over an engine array.
    fn row_item(&self, block: BlockId) -> (String, bool) {
        for b in &self.ir.template.blocks {
            for bind in &b.bindings {
                match &bind.kind {
                    BindingKind::Each {
                        list,
                        item,
                        key,
                        block: of,
                        ..
                    } if *of == block => {
                        let engine = self
                            .engine_each(list, item, key.as_ref(), &b.locals)
                            .is_some();
                        return (item.trim().to_string(), engine);
                    }
                    _ => {}
                }
            }
        }
        Default::default()
    }

    /// The row's function: `($item, $index) => …`, with `$p` when the list writes some of it.
    fn call_row(&self, block: BlockId, prelude: &str) -> String {
        let call = self.call_block(block);
        match self.rows.contains_key(&block) {
            true => format!(
                "($item, $index, $p) => {{ {prelude}return {}, $p); }}",
                &call[..call.len() - 1]
            ),
            false => format!("($item, $index) => {{ {prelude}return {call}; }}"),
        }
    }

    fn call_block(&self, id: BlockId) -> String {
        format!(
            "$b{id}({})",
            self.ir.template.blocks[id as usize].locals.join(", ")
        )
    }

    fn snippet(&mut self, s: &SnippetIr, out: &mut String) {
        let params = pattern_names(&s.params);
        let block = &self.ir.template.blocks[s.block as usize];
        if block.locals.len() > params.len() {
            self.diags.push(Diagnostic::error(
                "WF402",
                format!(
                    "the snippet `{}` can only be at the top level of the file for now (a limitation of the JS output)",
                    s.name
                ),
                Span::default(),
            ));
            return;
        }
        let ps: Vec<String> = (0..params.len()).map(|i| format!("$p{i}")).collect();
        // A function declaration: hoisted, so the markup (built before it in the body) can pass it.
        let _ = write!(out, "function {}({}) {{ ", s.name, ps.join(", "));
        for (i, p) in params.iter().enumerate() {
            let _ = write!(out, "const {p} = $.value($p{i}); ");
        }
        let _ = writeln!(out, "return {}; }}", self.call_block(s.block));
    }

    fn block(&mut self, b: &BlockIr, out: &mut String) {
        let rows = self.rows.get(&b.id).cloned();
        let mut params = b.locals.clone();
        if rows.is_some() {
            params.push("$p".into());
        }
        let _ = writeln!(out, "function $b{}({}) {{", b.id, params.join(", "));
        let _ = writeln!(out, "  const $f = $t{}(), $n = $.nodes($f);", b.id);

        // Resolve every node before any binding inserts nodes and shifts indices.
        let mut vars: BTreeMap<Vec<u32>, String> = BTreeMap::new();
        for bind in &b.bindings {
            let next = vars.len();
            vars.entry(bind.path.clone())
                .or_insert_with(|| format!("$e{next}"));
        }
        let mut by_index: Vec<(&Vec<u32>, &String)> = vars.iter().collect();
        by_index.sort_by_key(|(_, v)| v[2..].parse::<usize>().unwrap_or(0));
        for (path, var) in by_index {
            let p: Vec<String> = path.iter().map(|i| i.to_string()).collect();
            let _ = writeln!(out, "  const {var} = $.at($n, [{}]);", p.join(", "));
        }

        let locals = &b.locals;
        let mut plain = None;
        if let Some(r) = &rows {
            // The nodes the row's writer fills in.
            let nodes: Vec<String> = r
                .direct
                .iter()
                .map(|&i| {
                    let el = &vars[&b.bindings[i].path];
                    match &b.bindings[i].kind {
                        BindingKind::Text { .. } => format!("$.text_slot({el})"),
                        BindingKind::ElementText { .. } => format!("$.text_in({el})"),
                        _ => el.clone(),
                    }
                })
                .collect();
            let _ = writeln!(out, "  $p.push({});", nodes.join(", "));
            let (item, engine) = self.row_item(b.id);
            if engine && r.flags & direct::LIGHT != 0 {
                // The row itself, not a signal of it.
                plain = Some(item);
            }
        }
        let is_root = b.id == self.ir.template.root;
        for (idx, bind) in b.bindings.iter().enumerate() {
            if rows.as_ref().is_some_and(|r| r.direct.contains(&idx)) {
                continue;
            }
            let el = vars[&bind.path].clone();
            let span = bind.span;
            if let Some(w) = self.wasm {
                if let Some(anchor) = w.owned.get(&idx).filter(|_| is_root) {
                    // An `{#if}` or `{#each}` the module builds: JS only registers its anchor.
                    if w.owned_lists.contains(&idx) {
                        let _ = writeln!(out, "  $engine.wasm_node($i, {anchor}, {el}, 1);");
                    } else {
                        let _ = writeln!(out, "  $engine.wasm_node($i, {anchor}, {el});");
                    }
                    continue;
                }
                if let Some(rb) = w.root_bindings.get(&idx).filter(|_| is_root) {
                    // Attribute names travel in the commands, so only the node is registered.
                    let line = match &bind.kind {
                        BindingKind::Text { .. } => {
                            format!("$engine.wasm_text($i, {}, {el});", rb.node)
                        }
                        _ => format!("$engine.wasm_node($i, {}, {el});", rb.node),
                    };
                    let _ = writeln!(out, "  {line}");
                    continue;
                }
                if let (BindingKind::Event { event, .. }, Some(h)) =
                    (&bind.kind, w.inline_handlers.get(&(b.id, idx)))
                {
                    let _ = writeln!(
                        out,
                        "  $.{}({el}, {event:?}, () => () => $engine.wasm_call($i, {h}));",
                        event_fn(event)
                    );
                    continue;
                }
            }
            let line = match &bind.kind {
                BindingKind::Text { value } => {
                    format!("$.text({el}, () => {});", self.x(value, locals, span))
                }
                BindingKind::ElementText { value } => {
                    format!("$.el_text({el}, () => {});", self.x(value, locals, span))
                }
                BindingKind::Attr { name, value } => format!(
                    "$.attr({el}, {name:?}, () => {});",
                    self.x(value, locals, span)
                ),
                BindingKind::Event { event, handler } => {
                    let h = match &plain {
                        Some(item) => {
                            let mut names = self.names.clone();
                            names.remove(item);
                            let locals: Vec<String> =
                                locals.iter().filter(|l| *l != item).cloned().collect();
                            self.x_in(handler, &names, &locals, span)
                        }
                        None => self.x(handler, locals, span),
                    };
                    format!("$.{}({el}, {event:?}, () => {h});", event_fn(event))
                }
                BindingKind::Spread { value } => {
                    format!("$.spread({el}, () => {});", self.x(value, locals, span))
                }
                BindingKind::Bind { prop, target } => {
                    let Some(state) = self.bound(prop, target, span) else {
                        continue;
                    };
                    format!("$.bind({el}, {prop:?}, {state});")
                }
                BindingKind::Select { value, from } => {
                    let to = match from {
                        SelectFrom::Bind => match self.bound("value", value, span) {
                            Some(state) => format!(", {state}"),
                            None => continue,
                        },
                        _ => String::new(),
                    };
                    let v = self.x(value, locals, span);
                    let v = select_value(&v, *from == SelectFrom::Spread);
                    format!("$.select({el}, () => {v}{to});")
                }
                BindingKind::If {
                    branches,
                    alternate,
                } => {
                    let bs: Vec<String> = branches
                        .iter()
                        .map(|br| {
                            format!(
                                "[() => {}, () => {}]",
                                self.x(&br.test, locals, span),
                                self.call_block(br.block)
                            )
                        })
                        .collect();
                    let alt = alternate
                        .map(|a| format!("() => {}", self.call_block(a)))
                        .unwrap_or_else(|| "null".into());
                    format!("$.if_block({el}, [{}], {alt});", bs.join(", "))
                }
                BindingKind::Each {
                    list,
                    item,
                    index,
                    key,
                    block,
                    fallback,
                } if self.engine_each(list, item, key.as_ref(), locals).is_some() => {
                    // Rows over an engine array: no copy into JS objects, redraw changed rows only.
                    let (slot, key_field) =
                        self.engine_each(list, item, key.as_ref(), locals).unwrap();
                    let mut prelude = format!("const {} = $item; ", item.trim());
                    if let Some(i) = index {
                        let _ = write!(prelude, "const {i} = $index; ");
                    }
                    let row = self.call_row(*block, &prelude);
                    let fb = fallback
                        .map(|f| format!("() => {}", self.call_block(f)))
                        .unwrap_or_else(|| "null".into());
                    let direct =
                        self.row_writer(*block, item.trim(), index.as_deref().map(str::trim));
                    format!("$engine.each_engine({el}, {slot}, {key_field}, {row}, {fb}{direct});")
                }
                BindingKind::Each {
                    list,
                    item,
                    index,
                    key,
                    block,
                    fallback,
                } => {
                    let mut prelude = String::new();
                    if is_ident(item) {
                        let _ = write!(prelude, "const {} = $item; ", item.trim());
                    } else {
                        for n in pattern_names(item) {
                            let _ =
                                write!(prelude, "const {n} = $.derived(() => $.get($item).{n}); ");
                        }
                    }
                    if let Some(i) = index {
                        let _ = write!(prelude, "const {i} = $index; ");
                    }
                    let inner = &self.ir.template.blocks[*block as usize].locals.clone();
                    let key_fn = key
                        .as_ref()
                        .map(|k| {
                            format!(
                                "($item, $index) => {{ {prelude}return {}; }}",
                                self.x(k, inner, span)
                            )
                        })
                        .unwrap_or_else(|| "null".into());
                    let row = self.call_row(*block, &prelude);
                    let direct =
                        self.row_writer(*block, item.trim(), index.as_deref().map(str::trim));
                    let fb = fallback
                        .map(|f| format!("() => {}", self.call_block(f)))
                        .unwrap_or_else(|| "null".into());
                    format!(
                        "$.each({el}, () => {}, {key_fn}, {row}, {fb}{direct});",
                        self.x(list, locals, span)
                    )
                }
                BindingKind::Await {
                    promise,
                    pending,
                    then,
                    catch,
                } => {
                    // The value as a signal, like an {#each} item: a later value of the same branch updates in place.
                    let branch = |this: &Self, b: &Option<(String, BlockId)>| match b {
                        None => "null".to_string(),
                        Some((pat, block)) => {
                            let mut prelude = String::new();
                            if is_ident(pat) {
                                let _ = write!(prelude, "const {} = $v; ", pat.trim());
                            } else {
                                for n in pattern_names(pat) {
                                    let _ = write!(
                                        prelude,
                                        "const {n} = $.derived(() => $.get($v).{n}); "
                                    );
                                }
                            }
                            format!("($v) => {{ {prelude}return {}; }}", this.call_block(*block))
                        }
                    };
                    let pend = pending
                        .map(|p| format!("() => {}", self.call_block(p)))
                        .unwrap_or_else(|| "null".into());
                    let (t, c) = (branch(self, then), branch(self, catch));
                    format!(
                        "$.await_block({el}, () => {}, {pend}, {t}, {c});",
                        self.x(promise, locals, span)
                    )
                }
                BindingKind::Component {
                    name,
                    props,
                    children,
                } => {
                    let mut ps: Vec<String> = Vec::new();
                    for p in props {
                        if p.name == "..." {
                            ps.push(format!(
                                "...$.spread_props(() => {})",
                                self.x(&p.value, locals, span)
                            ));
                        } else {
                            let key = p.name.strip_prefix("bind:").unwrap_or(&p.name);
                            ps.push(format!("{key:?}: () => {}", self.x(&p.value, locals, span)));
                        }
                    }
                    if let Some(c) = children {
                        ps.push(format!("\"children\": () => () => {}", self.call_block(*c)));
                    }
                    format!("$.component({el}, {name}, {{ {} }});", ps.join(", "))
                }
                BindingKind::Render { call } => {
                    format!("$.render({el}, () => {});", self.x(call, locals, span))
                }
            };
            let _ = writeln!(out, "  {line}");
        }
        if is_root
            && self
                .wasm
                .is_some_and(|w| !w.root_bindings.is_empty() || !w.owned.is_empty())
        {
            out.push_str("  $engine.wasm_render($i);\n");
        }
        out.push_str("  return $f;\n}\n");
    }
}

// ------------------------------------------------------------------ module

/// Compiles a `.wf.ts` module: `$state` / `$derived` at module level,
/// shared by every component that imports it.
pub fn compile_module(source: &str, file_name: &str, opts: &JsOptions) -> JsOutput {
    let script = Script {
        kind: ScriptKind::Main,
        lang: "ts".into(),
        engine: None,
        ssr: None,
        worker: false,
        content: source.to_string(),
        content_span: Span {
            start: 0,
            end: source.len() as u32,
        },
        span: Span {
            start: 0,
            end: source.len() as u32,
        },
    };
    let mut diags = Vec::new();
    let info = wingfold_ir::script::analyze_main(&script, &mut diags);
    if diags.iter().any(|d| d.severity == Severity::Error) {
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
    if info.signals.iter().any(|s| s.kind == SignalKind::Prop) {
        return fail(
            diags,
            Diagnostic::error(
                "WF405",
                "$props() can only be used inside a component",
                Span::default(),
            ),
        );
    }
    let mut names: HashSet<String> = info.signals.iter().map(|s| s.name.clone()).collect();
    for (local, src) in &info.imports {
        if src.ends_with(".wf.ts") {
            names.insert(local.clone());
        }
    }
    let mapped = opts.source_map && map::usable(source);
    let (rewritten, heavy_jobs) = match rewrite_program_full(
        source,
        &names,
        Mode::Module,
        None,
        !opts.server,
        RewriteOpts {
            base: mapped.then_some(0),
            keep_imports: opts.keep_imports,
        },
    ) {
        Ok(r) => (r.code, r.heavy),
        Err(e) => {
            return fail(
                diags,
                Diagnostic::error(
                    "WF401",
                    format!("cannot turn into JS: {e}"),
                    Span::default(),
                ),
            )
        }
    };
    let (fns, imports) = if heavy_jobs.is_empty() {
        (HashMap::new(), HashMap::new())
    } else {
        (
            heavy::top_level_fns(source),
            heavy::top_level_imports(source, opts.keep_imports),
        )
    };
    let mut defs = String::new();
    let stem = std::path::Path::new(file_name)
        .file_name()
        .and_then(|f| f.to_str())
        .map(|f| {
            f.trim_end_matches(".ts")
                .trim_end_matches(".wf")
                .to_string()
        })
        .unwrap_or_default();
    let heavy_name = format!("{stem}.heavy.js");
    let (heavy_main, heavy_file) = heavy_defs(
        &heavy_jobs,
        &fns,
        &imports,
        opts.worker_files.then_some(heavy_name.as_str()),
        &mut defs,
    );
    let code = format!("{defs}{rewritten}");
    let ts = runtime_imports(&code, opts) + &code;
    match print(
        &ts,
        file_name,
        mapped.then(|| (source, file_name.to_string())),
    ) {
        Ok((js, map)) => JsOutput {
            code: Some(js),
            diagnostics: diags,
            wasm: None,
            engine: Engine::Js,
            dynamic_reason: None,
            choice: Default::default(),
            heavy_main,
            heavy_file,
            map,
            css: None,
        },
        Err(e) => fail(diags, Diagnostic::error("WF403", e, Span::default())),
    }
}

/// Events the runtime listens to on the document (the same list as `DELEGATED` in packages/runtime/src/index.ts;
/// a test compares them). Any other is attached to its element.
const DELEGATED: [&str; 22] = [
    "beforeinput",
    "change",
    "click",
    "contextmenu",
    "dblclick",
    "focusin",
    "focusout",
    "input",
    "keydown",
    "keyup",
    "mousedown",
    "mousemove",
    "mouseout",
    "mouseover",
    "mouseup",
    "pointerdown",
    "pointermove",
    "pointerout",
    "pointerover",
    "pointerup",
    "reset",
    "submit",
];

/// The runtime function that attaches a handler of this event.
fn event_fn(event: &str) -> &'static str {
    if DELEGATED.contains(&event) {
        "event_doc"
    } else {
        "event_on"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_the_runtime_delegates() {
        // (Not there when the crate is tested on its own.)
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/runtime/src/index.ts"
        );
        let Ok(ts) = std::fs::read_to_string(path) else {
            return;
        };
        let list = ts
            .split("const DELEGATED")
            .nth(1)
            .unwrap()
            .split("]);")
            .next()
            .unwrap();
        let names: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        assert_eq!(names, DELEGATED);
        assert!(js("<input onfocus={() => 1} />").contains("$.event_on("));
    }

    fn js(src: &str) -> String {
        let out = compile_component(
            src,
            "T",
            &JsOptions {
                engine: Engine::Js,
                ..Default::default()
            },
        );
        match out.code {
            Some(c) => c,
            None => panic!("{:#?}", out.diagnostics),
        }
    }

    #[test]
    fn worker_components() {
        let opts = JsOptions::default();
        let ok = compile_component(
            r#"<script lang="ts" worker>let n = $state<i32>(0)
let d = $derived(n * 2)</script><button onclick={() => n++}>{d}</button>"#,
            "W",
            &opts,
        );
        let code = ok.code.expect("compiles");
        assert!(code.contains("$engine_worker.wasm_load_worker("), "{code}");
        assert_eq!(ok.engine, Engine::Wasm);
        // A function that stays in JS (async), writes `n` and reads `d`: it would see the old `d`.
        let stale = compile_component(
            r#"<script lang="ts" worker>let n = $state<i32>(0)
let d = $derived(n * 2)
async function f() { await 0; n = 5; console.log(d) }</script><button onclick={f}>{d}</button>"#,
            "W",
            &opts,
        );
        assert!(stale.code.is_none());
        let msg = &stale.diagnostics.last().unwrap().message;
        assert!(
            msg.contains("f()") && msg.contains("changes n and reads d"),
            "{msg}"
        );
        // Nothing for WASM: an error that says so.
        let none = compile_component(
            r#"<script lang="ts" worker>let s = $state<() => void>(() => {})</script><p></p>"#,
            "W",
            &opts,
        );
        assert_eq!(none.diagnostics.last().unwrap().code, "WF406");
    }

    #[test]
    fn counter() {
        let code = js(
            r#"<script>let count = $state<i32>(0)</script><button onclick={() => count++}>{count}</button>"#,
        );
        assert!(code.contains("let count = $.state(0)"), "{code}");
        assert!(
            code.contains("$.event_doc($e0, \"click\", () => (() => $.update(count, 1)))"),
            "{code}"
        );
        assert!(
            code.contains("$.el_text($e0, () => $.get(count))"),
            "{code}"
        );
    }

    #[test]
    fn each_if_component_snippet() {
        let code = js(r#"<script>
import Item from "./Item.wf"
let { items, header }: { items: Todo[]; header: Snippet } = $props()
let show = $state(true)
</script>
{#snippet row(label: string)}<i>{label}</i>{/snippet}
{@render header()}
{#if show}<ul>{#each items as { id, title } (id)}<li>{title}</li>{/each}</ul>{/if}
<Item value={items.length}>child</Item>"#);
        assert!(code.contains("import Item from \"./Item.js\""), "{code}");
        assert!(
            code.contains("const items = $.prop($$props, \"items\")"),
            "{code}"
        );
        assert!(code.contains("function row($p0)"), "{code}");
        assert!(code.contains("$.render("), "{code}");
        assert!(code.contains("$.if_block("), "{code}");
        assert!(
            code.contains("const title = $.derived(() => $.get($item).title)"),
            "{code}"
        );
        assert!(code.contains("$.component("), "{code}");
        assert!(code.contains("children"), "{code}");
    }

    #[test]
    fn wasm_counter() {
        let src = r#"<script>let count = $state<i32>(0); let label = $state("n"); function reset() { count = 0 }</script>
<button onclick={() => count++}>{count}</button><p>{label}: {count * 2}</p><button onclick={reset}>0</button>"#;
        let out = compile_component(
            src,
            "T",
            &JsOptions {
                engine: Engine::Wasm,
                ..Default::default()
            },
        );
        let code = out.code.unwrap_or_else(|| panic!("{:#?}", out.diagnostics));
        assert!(code.contains("await $engine.wasm_load("), "{code}");
        assert!(
            !code.contains("let count"),
            "count is only used by WASM, so it gets no JS proxy: {code}"
        );
        assert!(
            code.contains("\"n\""),
            "label's initial string is in the string table: {code}"
        );
        assert!(
            code.contains("function reset() {\n\t\t$engine.wasm_call($i, 0);"),
            "{code}"
        );
        assert!(
            code.contains("$engine.wasm_call($i, 1)"),
            "inline handler: {code}"
        );
        assert!(code.contains("$engine.wasm_node($i, 1,"), "{code}");
        assert!(code.contains("$engine.wasm_render($i)"), "{code}");
    }

    #[test]
    fn wasm_load_modes() {
        let src = r#"<script>let count = $state<i32>(0)</script><button onclick={() => count++}>{count}</button>"#;
        let build = |wasm_load| {
            compile_component(
                src,
                "Clicker",
                &JsOptions {
                    engine: Engine::Wasm,
                    wasm_load,
                    ..Default::default()
                },
            )
            .code
            .unwrap()
        };
        let fetch = build(WasmLoad::Fetch);
        assert!(
            fetch.contains(r#"$engine.wasm_load(new URL("./Clicker.wasm", import.meta.url),"#),
            "{fetch}"
        );
        let import = build(WasmLoad::Import);
        assert!(
            import.contains(
                "import $wasm from \"./Clicker.wasm\";\nconst $wm = await $engine.wasm_load($wasm,"
            ),
            "{import}"
        );
        let embed = build(WasmLoad::Embed);
        assert!(
            embed.contains("$engine.wasm_load(\"AGFzbQ"),
            "the bytes as base64 (\\0asm): {embed}"
        );
        assert_eq!(WasmLoad::default(), WasmLoad::Fetch);
    }

    #[test]
    fn a_few_values_need_no_engine() {
        assert_eq!(JsOptions::default().engine, Engine::Auto);
        let src = r#"<script>let count = $state<i32>(0); let d = $derived(count % 3 === 0 && count > 0)</script><button onclick={() => count++}>{count} {d}</button>"#;
        let out = compile_component(src, "T", &JsOptions::default());
        let code = out
            .code
            .clone()
            .unwrap_or_else(|| panic!("{:#?}", out.diagnostics));
        assert!(
            !code.contains("$engine"),
            "a few values: no engine at all: {code}"
        );
        assert!(!code.contains("wasm_load"), "{code}");
        assert_eq!(out.engine, Engine::Js);
        // Lists of records: static JS.
        let list = compile_component(
            "<script>interface P { id: i32; n: i32 }\nlet ps = $state<P[]>([])\nfunction add() { ps.push({ id: 1, n: 2 }) }</script><ul onclick={add}>{#each ps as p (p.id)}<li>{p.n}</li>{/each}</ul>",
            "T",
            &JsOptions::default(),
        );
        assert_eq!(list.engine, Engine::StaticJs, "{:?}", list.diagnostics);
        assert!(list.code.unwrap().contains("$engine.each_engine("));
        assert!(out.wasm_file(WasmLoad::Fetch).is_none());
    }

    #[test]
    fn auto_picks_wasm_where_it_pays_off() {
        let head = "<script>interface P { id: i32; v: f64 }\nlet ps = $state<P[]>([])\n";
        let pick = |body: &str| {
            let out = compile_component(
                &format!("{head}{body}</script><p>{{ps.length}}</p>"),
                "T",
                &JsOptions::default(),
            );
            (out.engine, out.wasm.and_then(|p| p.heavy))
        };
        assert_eq!(
            pick("let s = $derived(ps.toSorted((a, b) => a.v - b.v))\n"),
            (Engine::Wasm, Some("sorts an array".into()))
        );
        assert_eq!(
            pick("function f() { ps.sort((a, b) => a.id - b.id) }\n"),
            (Engine::Wasm, Some("sorts an array".into()))
        );
        assert_eq!(
            pick("let big = $derived(ps.filter(p => p.v > 1))\n"),
            (
                Engine::Wasm,
                Some("the derived value `big` walks an array every time".into())
            )
        );
        // Kept by deltas: O(1) per change, as fast in JS.
        assert_eq!(
            pick("let n = $derived(ps.filter(p => p.v > 1).length)\n").0,
            Engine::StaticJs
        );
        let chain: String = (1..40)
            .map(|i| format!("let d{i} = $derived(d{} + 1)\n", i - 1))
            .collect();
        let long = compile_component(
            &format!("<script>let d0 = $state<i32>(0)\n{chain}</script><p>{{d39}}</p>"),
            "T",
            &JsOptions::default(),
        );
        assert_eq!(
            (long.engine, long.wasm.and_then(|p| p.heavy)),
            (Engine::Wasm, Some("a chain of 39 derived values".into()))
        );
        // The component's own choice wins over the automatic one.
        let forced = compile_component(
            "<script lang=\"ts\" engine=\"wasm\">let n = $state<i32>(0)</script><p>{n}</p>",
            "T",
            &JsOptions::default(),
        );
        assert_eq!(forced.engine, Engine::Wasm);
        let kept = compile_component(
            "<script engine=\"js\">interface P { id: i32; v: f64 }\nlet ps = $state<P[]>([])\nlet s = $derived(ps.toSorted((a, b) => a.v - b.v))\n</script><p>{s.length}</p>",
            "T",
            &JsOptions::default(),
        );
        assert_eq!(kept.engine, Engine::StaticJs, "{:?}", kept.diagnostics);
        // An explicit --wasm / --static-js for the build wins over both.
        let all = compile_component(
            "<script engine=\"js\">let n = $state<i32>(0)</script><p>{n}</p>",
            "T",
            &JsOptions {
                engine: Engine::Wasm,
                ..Default::default()
            },
        );
        assert_eq!(all.engine, Engine::Wasm);
        let short: String = (1..10)
            .map(|i| format!("let d{i} = $derived(d{} + 1)\n", i - 1))
            .collect();
        assert_eq!(
            compile_component(
                &format!("<script>let d0 = $state<i32>(0)\n{short}</script><p>{{d9}}</p>"),
                "T",
                &JsOptions::default()
            )
            .engine,
            Engine::Js
        );
    }

    #[test]
    fn module() {
        let out = compile_module("export const todos = $state<Todo[]>([])\nexport const n = $derived(todos.length)\nexport function add(t: Todo) { todos.push(t) }", "todos.wf.ts", &JsOptions::default());
        let code = out.code.unwrap();
        assert!(
            code.contains("export const n = $.derived(() => $.get(todos).length)"),
            "{code}"
        );
        assert!(
            code.contains("$.mutate_list(todos, ($v) => $v.push(t))"),
            "{code}"
        );
    }
}
