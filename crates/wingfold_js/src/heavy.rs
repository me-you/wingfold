//! `$derived.heavy` in a worker.
//!
//! ```text
//! let stats = $derived.heavy(summarize(todos))
//!
//! // component (main thread): reads the values, the worker computes
//! let stats = $heavy.derived_heavy(() => (summarize($.get(todos))), $hj0, () => [$heavy.heavy_arg(todos)]);
//!
//! // module level: the expression and the functions it calls, as the source of a worker
//! const $hw = $heavy.heavy_worker("function summarize(list) {…}\nconst $j = [($a0) => summarize($a0)];");
//! const $hj0 = [$hw, 0];
//! ```
//!
//! An expression moves only when everything it needs is known: the values it
//! reads (copied to the worker), functions declared at the top level of the same
//! file whose own needs are the same kinds of things, functions imported from
//! relative .ts / .js modules of the app (the worker imports them), and built-ins. Otherwise it
//! stays on the main thread as before (`$hj0` is `null`) and the build says why.

use std::collections::{BTreeSet, HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};

use crate::strip::strip_types;

/// One `$derived.heavy(expr)`, as the rewriter found it.
#[derive(Debug, Clone)]
pub struct HeavyJob {
    /// The signal the declaration names (`stats`), for messages.
    pub name: String,
    /// `expr` (TypeScript) with each value it reads replaced by `$a<k>`.
    pub expr: String,
    /// The values read, in `$a<k>` order.
    pub signals: Vec<String>,
}

/// Built-ins a worker has as well (anything else must come from the same file).
const GLOBALS: &[&str] = &[
    "Array",
    "ArrayBuffer",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DataView",
    "Date",
    "Error",
    "EvalError",
    "Float32Array",
    "Float64Array",
    "Infinity",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Intl",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "SyntaxError",
    "TextDecoder",
    "TextEncoder",
    "TypeError",
    "URIError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakSet",
    "console",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "structuredClone",
    "undefined",
];

/// Reads the job out of `$derived.heavy(arg)`: the values it reads and the
/// expression over `$a<k>`. `Err`: it can't run anywhere but here.
pub fn job_of(
    src: &str,
    name: &str,
    arg: &Expression,
    names: &HashSet<String>,
) -> Result<HeavyJob, String> {
    struct Reads<'n> {
        names: &'n HashSet<String>,
        /// (start, end, replacement)
        edits: Vec<(u32, u32, String)>,
        signals: Vec<String>,
        bad: Option<&'static str>,
    }
    impl Reads<'_> {
        fn arg(&mut self, n: &str) -> String {
            let k = match self.signals.iter().position(|s| s == n) {
                Some(k) => k,
                None => {
                    self.signals.push(n.to_string());
                    self.signals.len() - 1
                }
            };
            format!("$a{k}")
        }
    }
    impl<'a> Visit<'a> for Reads<'_> {
        fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
            if self.names.contains(it.name.as_str()) {
                let a = self.arg(&it.name);
                self.edits.push((it.span.start, it.span.end, a));
            }
        }
        fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
            if it.shorthand {
                if let Expression::Identifier(id) = &it.value {
                    if self.names.contains(id.name.as_str()) {
                        let a = self.arg(&id.name);
                        self.edits
                            .push((it.span.start, it.span.end, format!("{}: {a}", id.name)));
                        return;
                    }
                }
            }
            walk::walk_object_property(self, it);
        }
        fn visit_this_expression(&mut self, _it: &ThisExpression) {
            self.bad.get_or_insert("it uses `this`");
        }
        fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
            self.bad.get_or_insert("it awaits");
            walk::walk_await_expression(self, it);
        }
        fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    }
    let mut r = Reads {
        names,
        edits: Vec::new(),
        signals: Vec::new(),
        bad: None,
    };
    r.visit_expression(arg);
    if let Some(why) = r.bad {
        return Err(why.into());
    }
    let span = arg.span();
    let mut expr = String::new();
    let mut at = span.start as usize;
    r.edits.sort_by_key(|e| e.0);
    for (s, e, t) in &r.edits {
        if (*s as usize) < at {
            continue;
        }
        expr.push_str(&src[at..*s as usize]);
        expr.push_str(t);
        at = *e as usize;
    }
    expr.push_str(&src[at..span.end as usize]);
    Ok(HeavyJob {
        name: name.to_string(),
        expr,
        signals: r.signals,
    })
}

/// Top-level functions of a script or module (`function f() {}` and `const f = (…) => …`),
/// by name: their source (TypeScript), or why a worker can't run them.
pub fn top_level_fns(code: &str) -> HashMap<String, Result<String, String>> {
    let mut out = HashMap::new();
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, code, SourceType::ts().with_module(true)).parse();
    if ret.diagnostics.errors().next().is_some() {
        return out;
    }
    let text = |s: oxc_span::Span| code[s.start as usize..s.end as usize].to_string();
    for st in &ret.program.body {
        let st = match st {
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::FunctionDeclaration(f) => {
                    add_fn(&mut out, f, text(f.span));
                    continue;
                }
                Declaration::VariableDeclaration(v) => {
                    add_const(&mut out, v, code);
                    continue;
                }
                _ => continue,
            },
            st => st,
        };
        match st {
            Statement::FunctionDeclaration(f) => add_fn(&mut out, f, text(f.span)),
            Statement::VariableDeclaration(v) => add_const(&mut out, v, code),
            _ => {}
        }
    }
    out
}

fn add_fn(out: &mut HashMap<String, Result<String, String>>, f: &Function, src: String) {
    let Some(id) = &f.id else { return };
    let v = if f.r#async || f.generator {
        Err(format!("`{}` is async", id.name))
    } else if f.body.is_none() {
        // An overload signature: the implementation comes later under the same name.
        return;
    } else {
        Ok(src)
    };
    out.insert(id.name.to_string(), v);
}

fn add_const(
    out: &mut HashMap<String, Result<String, String>>,
    v: &VariableDeclaration,
    code: &str,
) {
    if v.kind != VariableDeclarationKind::Const {
        return;
    }
    for d in &v.declarations {
        let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) else {
            continue;
        };
        let asyncy = match init {
            Expression::ArrowFunctionExpression(a) => a.r#async,
            Expression::FunctionExpression(f) => f.r#async || f.generator,
            _ => continue,
        };
        let s = init.span();
        let v = if asyncy {
            Err(format!("`{}` is async", id.name))
        } else {
            Ok(format!(
                "const {} = {};",
                id.name,
                &code[s.start as usize..s.end as usize]
            ))
        };
        out.insert(id.name.to_string(), v);
    }
}

/// A value imported from another module of the app that the worker can import too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The exported name (`default`, `*` for a namespace import).
    pub name: String,
    /// The built module, relative to this one (`./util.js`).
    pub spec: String,
}

/// Value imports of a script or module from relative TypeScript or JavaScript files (not `.wf`
/// components or `.wf.ts` state, not packages): by local name. A worker loads those
/// files itself, so a `$derived.heavy` may call functions from them.
pub fn top_level_imports(code: &str, keep: bool) -> HashMap<String, Imported> {
    let mut out = HashMap::new();
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, code, SourceType::ts().with_module(true)).parse();
    if ret.diagnostics.errors().next().is_some() {
        return out;
    }
    for st in &ret.program.body {
        let Statement::ImportDeclaration(d) = st else {
            continue;
        };
        if d.import_kind.is_type() {
            continue;
        }
        let src = d.source.value.as_str().unwrap_or_default();
        let ok = src.starts_with('.')
            && !src.ends_with(".wf")
            && !src.ends_with(".wf.ts")
            && !src.ends_with(".d.ts");
        let Some(spec) = ok.then(|| {
            crate::rewrite::rewrite_import_source(src)
                .filter(|_| !keep)
                .unwrap_or_else(|| src.to_string())
        }) else {
            continue;
        };
        if !(spec.ends_with(".js") || spec.ends_with(".mjs") || keep) {
            continue;
        }
        for sp in d.specifiers.iter().flatten() {
            let (local, name) = match sp {
                ImportDeclarationSpecifier::ImportSpecifier(x) => {
                    if x.import_kind.is_type() {
                        continue;
                    }
                    (x.local.name.to_string(), x.imported.name().to_string())
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(x) => {
                    (x.local.name.to_string(), "default".into())
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(x) => {
                    (x.local.name.to_string(), "*".into())
                }
            };
            out.insert(
                local,
                Imported {
                    name,
                    spec: spec.clone(),
                },
            );
        }
    }
    out
}

/// What the worker needs: its source, and the modules it imports (`[(spec, [(name, local)])]`).
pub struct Worker {
    pub src: String,
    pub imports: Vec<(String, Vec<(String, String)>)>,
}

/// The runtime's worker loop for `$derived.heavy` (`HEAVY_BOOT` in packages/runtime/src/heavy.ts;
/// a test keeps the two the same).
pub const HEAVY_BOOT: &str = "\nconst $wa=(v)=>{if(!v||v.$wfa!==1)return v;const{d,f,t,ids,names}=v,s=new Map(),n=f.length+1,o=[];for(let k=0;k<ids.length;k++)s.set(ids[k],names[k]);for(let r=0;r<d.length;r+=n){const x={};for(let k=0;k<f.length;k++){const raw=d[r+k];x[f[k]]=t[k]===2?raw!==0:t[k]===3?s.get(raw):raw}o.push(x)}return o};onmessage=(e)=>{const[i,j,a]=e.data;let m;try{m=[i,0,$j[j](...a.map($wa))]}catch(x){m=[i,1]}try{postMessage(m)}catch(x){postMessage([i,1])}};";

/// The worker as a module file of its own (`Name.heavy.js`, next to the component):
/// its imports stay relative.
pub fn worker_file(w: &Worker) -> String {
    let mut out = String::from(
        "// The worker of this component's $derived.heavy values (written by wingfold).\n",
    );
    for (spec, names) in &w.imports {
        let ns = names.iter().find(|(n, _)| n == "*");
        let list: Vec<String> = names
            .iter()
            .filter(|(n, _)| n != "*")
            .map(|(n, l)| {
                if n == l {
                    n.clone()
                } else {
                    format!("{n} as {l}")
                }
            })
            .collect();
        if let Some((_, l)) = ns {
            out.push_str(&format!("import * as {l} from {spec:?};\n"));
        }
        if !list.is_empty() {
            out.push_str(&format!(
                "import {{ {} }} from {spec:?};\n",
                list.join(", ")
            ));
        }
    }
    out.push_str(&w.src);
    out.push_str(HEAVY_BOOT);
    out.push('\n');
    out
}

/// Names a piece of TypeScript uses without declaring (types ignored).
fn free_names(ts: &str) -> Result<BTreeSet<String>, String> {
    let js = strip_types(ts, "heavy.ts")?;
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, &js, SourceType::mjs()).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        return Err(e.to_string());
    }
    let sem = SemanticBuilder::new().build(&ret.program).semantic;
    Ok(sem
        .scoping()
        .root_unresolved_references()
        .keys()
        .map(|k| k.as_str().to_string())
        .collect())
}

/// The worker for a file's jobs: its source (JavaScript, `None` if no job moves)
/// and, per job, why it stays on the main thread (`None`: it moves).
/// `fns`: the file's top-level functions (`top_level_fns`, host script included).
pub fn worker(
    jobs: &[Result<HeavyJob, String>],
    fns: &HashMap<String, Result<String, String>>,
    imports: &HashMap<String, Imported>,
) -> (Option<Worker>, Vec<Option<String>>) {
    let globals: HashSet<&str> = GLOBALS.iter().copied().collect();
    let mut needed: BTreeSet<String> = BTreeSet::new();
    let mut entries = Vec::new();
    let mut reasons = Vec::new();
    for job in jobs {
        let job = match job {
            Ok(j) => j,
            Err(why) => {
                entries.push("null".to_string());
                reasons.push(Some(why.clone()));
                continue;
            }
        };
        let params: Vec<String> = (0..job.signals.len()).map(|k| format!("$a{k}")).collect();
        let f = format!("({}) => ({})", params.join(", "), job.expr);
        match resolve(&f, fns, imports, &globals) {
            Ok(names) => {
                needed.extend(names);
                entries.push(f);
                reasons.push(None);
            }
            Err(why) => {
                entries.push("null".to_string());
                reasons.push(Some(why));
            }
        }
    }
    if reasons.iter().all(Option::is_some) {
        return (None, reasons);
    }
    let mut ts = String::new();
    let mut by_spec: std::collections::BTreeMap<String, Vec<(String, String)>> = Default::default();
    for n in &needed {
        if let Some(Ok(src)) = fns.get(n) {
            ts.push_str(src);
            ts.push('\n');
        } else if let Some(i) = imports.get(n) {
            by_spec
                .entry(i.spec.clone())
                .or_default()
                .push((i.name.clone(), n.clone()));
        }
    }
    ts.push_str(&format!("const $j = [{}];\n", entries.join(", ")));
    match strip_types(&ts, "heavy.ts") {
        Ok(js) => (
            Some(Worker {
                src: js,
                imports: by_spec.into_iter().collect(),
            }),
            reasons,
        ),
        Err(e) => (
            None,
            jobs.iter()
                .map(|_| Some(format!("cannot build the worker: {e}")))
                .collect(),
        ),
    }
}

/// The functions `code` needs, transitively, when all of them can go to a worker.
fn resolve(
    code: &str,
    fns: &HashMap<String, Result<String, String>>,
    imports: &HashMap<String, Imported>,
    globals: &HashSet<&str>,
) -> Result<BTreeSet<String>, String> {
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut todo: Vec<String> = free_names(code)?.into_iter().collect();
    while let Some(n) = todo.pop() {
        if globals.contains(n.as_str()) || done.contains(&n) {
            continue;
        }
        match fns.get(&n) {
            Some(Ok(src)) => {
                done.insert(n.clone());
                todo.extend(free_names(src)?);
            }
            Some(Err(why)) => return Err(why.clone()),
            // Imported from a module of the app: the worker imports it too.
            None if imports.contains_key(&n) => {
                done.insert(n.clone());
            }
            None => {
                return Err(format!(
                    "`{n}` is neither a function of this file nor imported from a .ts / .js file of the app"
                ))
            }
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(expr: &str, names: &[&str]) -> Result<HeavyJob, String> {
        let alloc = Allocator::default();
        let e = Parser::new(&alloc, expr, SourceType::ts())
            .parse_expression()
            .unwrap();
        let names: HashSet<String> = names.iter().map(|s| s.to_string()).collect();
        job_of(expr, "x", &e, &names)
    }

    #[test]
    fn imported_functions_are_imported_by_the_worker() {
        let imports = top_level_imports(
            "import { mean as avg, type T } from \"./stats.ts\"\nimport util from \"./util.js\"\nimport * as ns from \"./ns.ts\"\n\
             import { todos } from \"./todos.wf.ts\"\nimport C from \"./C.wf\"\nimport { x } from \"pkg\"\nimport type { U } from \"./u.ts\"",
            false
        );
        assert_eq!(
            imports["avg"],
            Imported {
                name: "mean".into(),
                spec: "./stats.js".into()
            }
        );
        assert_eq!(imports["util"].name, "default");
        assert_eq!(imports["ns"].name, "*");
        assert!(
            !imports.contains_key("T")
                && !imports.contains_key("todos")
                && !imports.contains_key("C")
        );
        assert!(!imports.contains_key("x") && !imports.contains_key("U"));
        let jobs = vec![
            job("avg(xs) + ns.k + util(1)", &["xs"]),
            job("x(xs)", &["xs"]),
        ];
        let (w, why) = worker(&jobs, &HashMap::new(), &imports);
        let w = w.unwrap();
        assert_eq!(why[0], None);
        assert!(why[1].as_deref().unwrap().contains("`x`"), "{why:?}");
        assert_eq!(
            w.imports,
            vec![
                (
                    "./ns.js".to_string(),
                    vec![("*".to_string(), "ns".to_string())]
                ),
                (
                    "./stats.js".to_string(),
                    vec![("mean".to_string(), "avg".to_string())]
                ),
                (
                    "./util.js".to_string(),
                    vec![("default".to_string(), "util".to_string())]
                ),
            ]
        );
    }

    #[test]
    fn the_worker_loop_matches_the_runtime() {
        let rt = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/runtime/src/heavy.ts"
        ));
        let Ok(rt) = rt else { return }; // published crate: no runtime next to it
        let start = rt.find("const HEAVY_BOOT =").unwrap();
        let end = start + rt[start..].find(";\n\n").unwrap();
        let joined: String = rt[start..end]
            .split('"')
            .enumerate()
            .filter(|(i, _)| i % 2 == 1)
            .map(|(_, p)| p.replace("\\n", "\n"))
            .collect();
        assert_eq!(joined, HEAVY_BOOT);
    }

    #[test]
    fn reads_become_arguments() {
        let j = job(
            "summarize(todos, { query }, todos.length + n)",
            &["todos", "query", "n"],
        )
        .unwrap();
        assert_eq!(j.expr, "summarize($a0, { query: $a1 }, $a0.length + $a2)");
        assert_eq!(j.signals, ["todos", "query", "n"]);
        assert!(job("this.x + n", &["n"]).is_err());
    }

    #[test]
    fn functions_of_the_file_go_along() {
        let fns = top_level_fns(
            "export function summarize(list: number[]): number { return total(list) / list.length }\n\
             const total = (l: number[]) => l.reduce((a, b) => a + b, 0)\n\
             function unrelated() { return document.title }\n\
             async function later() {}\n\
             let notConst = () => 1",
        );
        assert!(
            fns.contains_key("summarize")
                && fns.contains_key("total")
                && fns.contains_key("unrelated")
        );
        assert!(fns["later"].is_err() && !fns.contains_key("notConst"));
        let jobs = vec![
            job("summarize(xs)", &["xs"]),
            job("unrelated() + n", &["n"]),
            job("later()", &[]),
            job("Math.max(...xs)", &["xs"]),
        ];
        let (w, why) = worker(&jobs, &fns, &HashMap::new());
        let src = w.unwrap().src;
        assert_eq!(why[0], None);
        assert!(why[1].as_deref().unwrap().contains("document"), "{why:?}");
        assert!(why[2].as_deref().unwrap().contains("async"));
        assert_eq!(why[3], None);
        assert!(
            src.contains("function summarize(list)") && src.contains("const total"),
            "{src}"
        );
        assert!(
            !src.contains("unrelated") && !src.contains("number[]"),
            "{src}"
        );
        let flat: String = src.split_whitespace().collect();
        assert!(
            flat.contains("const$j=[($a0)=>summarize($a0),null,null,($a0)=>Math.max(...$a0)]"),
            "{src}"
        );
    }
}
