//! npm packages in the browser: the bare imports of the client's modules
//! (`import { createTable } from "@tanstack/table-core"`, `"react"`) are
//! resolved in `node_modules` and copied to `/_wf/npm/…`, and the imports are
//! rewritten to those URLs. No bundling: the browser loads the modules as
//! they are (HTTP/2, preloaded with the page).
//!
//! - Resolution follows Node's: `exports` (conditions `browser`, `import`,
//!   `module`, `default`, and `production` / `development`), else `browser` /
//!   `module` / `main`, else `index.js`; the extensions `.js`, `.mjs`, `.cjs`.
//! - ES modules are copied with their imports rewritten.
//! - CommonJS modules (React, …) become ES modules: the code runs in a function
//!   given `module`, `exports` and a `require` that returns what the module
//!   imported. Its exports are the names it assigns (`exports.x = …`,
//!   `module.exports = { … }`, `module.exports = require("…")`), as Node's
//!   cjs-module-lexer finds them; `export default` is `module.exports`.
//! - `process.env.NODE_ENV` is written as `"production"` (`"development"` in
//!   `wingfold kit dev`); `require` calls in the branch an `if` on it skips are not loaded.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::SourceType;
use oxc_syntax::operator::BinaryOperator;

/// A module to write: where it is read from, and its URL under `/_wf/npm/`.
struct Module {
    path: PathBuf,
    url: String,
}

/// Rewrites the bare imports of the client's modules (every `.js` under
/// `client`) and writes what they load to `client/npm/`.
pub fn vendor(client: &Path, app: &Path, dev: bool) -> Result<(), String> {
    let env = if dev { "development" } else { "production" };
    let mut own = Vec::new();
    js_files(client, &mut own);
    let npm_dir = client.join("npm");
    let mut done: HashMap<PathBuf, String> = HashMap::new();
    let mut queue: VecDeque<Module> = VecDeque::new();
    let mut r = Resolver {
        env,
        cache: HashMap::new(),
    };
    // node_modules is looked for upwards from the app: from its absolute path.
    let app = &std::env::current_dir()
        .map(|d| d.join(app))
        .unwrap_or_else(|_| app.to_path_buf());
    // The app's own modules: only their bare imports change, and only in the modules the
    // pages can load. A shared file no page imports (app/lib/db/schema.ts, imported by the
    // server and for its types) does not bring its packages (an ORM) to the browser.
    let used = reachable(client, &own, &npm_dir);
    for f in own
        .iter()
        .filter(|f| !f.starts_with(&npm_dir) && used.contains(*f))
    {
        let code = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        if !code.contains("import") && !code.contains("export") {
            continue;
        }
        let specs = esm_specifiers(&code, true);
        if specs.iter().all(|(_, _, s)| !is_bare(s)) {
            continue;
        }
        let mut edits = Vec::new();
        for (a, b, spec) in specs.into_iter().filter(|(_, _, s)| is_bare(s)) {
            let target = r
                .resolve(&spec, app)
                .ok_or_else(|| missing(&spec, f, client))?;
            let url = enqueue(&target, &mut done, &mut queue);
            edits.push((a, b, serde_json::to_string(&url).unwrap()));
        }
        std::fs::write(f, apply(&code, edits)).map_err(|e| e.to_string())?;
    }
    while let Some(m) = queue.pop_front() {
        let src =
            std::fs::read_to_string(&m.path).map_err(|e| format!("{}: {e}", m.path.display()))?;
        let src = src.replace("process.env.NODE_ENV", &format!("\"{env}\""));
        let dir = m.path.parent().unwrap().to_path_buf();
        let out = if is_esm(&m.path, &src) {
            let mut edits = Vec::new();
            for (a, b, spec) in esm_specifiers(&src, false) {
                let target = r
                    .resolve(&spec, &dir)
                    .ok_or_else(|| missing(&spec, &m.path, client))?;
                let url = enqueue(&target, &mut done, &mut queue);
                edits.push((a, b, serde_json::to_string(&url).unwrap()));
            }
            apply(&src, edits)
        } else {
            let info = cjs_info(&src);
            let mut head = String::new();
            let mut cases = String::new();
            for (i, spec) in info.requires.iter().enumerate() {
                let Some(target) = r.resolve(spec, &dir) else {
                    // A require the browser can't satisfy (a Node built-in): it throws if called.
                    continue;
                };
                let url = enqueue(&target, &mut done, &mut queue);
                let tsrc = std::fs::read_to_string(&target).unwrap_or_default();
                if is_esm(&target, &tsrc) {
                    head += &format!(
                        "import * as __wf_r{i} from {};\n",
                        serde_json::to_string(&url).unwrap()
                    );
                } else {
                    head += &format!(
                        "import __wf_r{i} from {};\n",
                        serde_json::to_string(&url).unwrap()
                    );
                }
                cases += &format!(
                    "    case {}: return __wf_r{i};\n",
                    serde_json::to_string(spec).unwrap()
                );
            }
            let mut names = BTreeSet::new();
            cjs_names(&m.path, &src, &mut r, &mut names, 0);
            let mut tail = String::from("var __wf_e = __wf_m.exports;\nexport default __wf_e;\n");
            for (i, n) in names
                .iter()
                .filter(|n| *n != "default" && *n != "__esModule")
                .enumerate()
            {
                tail += &format!(
                    "var __wf_n{i} = __wf_e[{}];\nexport {{ __wf_n{i} as {} }};\n",
                    serde_json::to_string(n).unwrap(),
                    if is_ident(n) {
                        n.clone()
                    } else {
                        serde_json::to_string(n).unwrap()
                    }
                );
            }
            format!(
                "{head}var __wf_m = {{ exports: {{}} }};\nfunction __wf_require(s) {{\n  switch (s) {{\n{cases}  }}\n  throw new Error(\"wingfold: require(\" + s + \") cannot be loaded in the browser\");\n}}\n(function (module, exports, require, process, global) {{\n{src}\n}}).call(__wf_m.exports, __wf_m, __wf_m.exports, __wf_require, {{ env: {{ NODE_ENV: \"{env}\" }} }}, globalThis);\n{tail}"
            )
        };
        let dest = client.join(m.url.trim_start_matches("/_wf/"));
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&dest, out).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(())
}

/// The app's modules the browser can load: from the route table, the pages, layouts and other
/// components and the runtime, following their imports (relative, and `/_wf/…`).
fn reachable(client: &Path, own: &[PathBuf], npm_dir: &Path) -> std::collections::HashSet<PathBuf> {
    let all: std::collections::HashSet<&PathBuf> = own.iter().collect();
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<PathBuf> = own
        .iter()
        .filter(|f| {
            !f.starts_with(npm_dir)
                && (f.starts_with(client.join("app/routes"))
                    || f.starts_with(client.join("runtime"))
                    || f.parent() == Some(client)
                    // every component (it builds its markup with $.template): a page may load it
                    // later, and the test helper renders components on their own. .ts modules
                    // count when a component imports them.
                    || std::fs::read_to_string(f).is_ok_and(|c| c.contains("$.template(")))
        })
        .cloned()
        .collect();
    while let Some(f) = todo.pop() {
        if !seen.insert(f.clone()) {
            continue;
        }
        let Ok(code) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (_, _, spec) in esm_specifiers(&code, true) {
            let target = if let Some(rest) = spec.strip_prefix("/_wf/") {
                client.join(rest)
            } else if spec.starts_with("./") || spec.starts_with("../") {
                lexical(&f.parent().unwrap().join(&spec))
            } else {
                continue;
            };
            if all.contains(&target) && !seen.contains(&target) {
                todo.push(target);
            }
        }
    }
    seen
}

fn missing(spec: &str, from: &Path, client: &Path) -> String {
    let shown = from
        .strip_prefix(client)
        .map(|p| format!("/_wf/{}", p.display()))
        .unwrap_or_else(|_| from.display().to_string());
    format!(
        "{spec}, imported by {shown}, is not in node_modules (npm install {})",
        package_name(spec).0
    )
}

fn enqueue(
    target: &Path,
    done: &mut HashMap<PathBuf, String>,
    queue: &mut VecDeque<Module>,
) -> String {
    if let Some(u) = done.get(target) {
        return u.clone();
    }
    let url = url_of(target);
    done.insert(target.to_path_buf(), url.clone());
    queue.push_back(Module {
        path: target.to_path_buf(),
        url: url.clone(),
    });
    url
}

/// `…/node_modules/react/cjs/x.js` → `/_wf/npm/react/cjs/x.js` (nested node_modules → `_nm`).
fn url_of(p: &Path) -> String {
    let parts: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let first = parts.iter().position(|s| s == "node_modules");
    let rest: Vec<String> = match first {
        Some(i) => parts[i + 1..].to_vec(),
        // Outside node_modules (a linked workspace package): by its folder name.
        None => parts[parts.len().saturating_sub(3)..].to_vec(),
    };
    let rest: Vec<String> = rest
        .into_iter()
        .map(|s| {
            if s == "node_modules" {
                "_nm".into()
            } else if let Some(t) = s.strip_prefix('.') {
                format!("_{t}")
            } else {
                s
            }
        })
        .collect();
    let url = format!("/_wf/npm/{}", rest.join("/"));
    // Served, minified and hashed as .js.
    match url.strip_suffix(".mjs").or(url.strip_suffix(".cjs")) {
        Some(b) => format!("{b}.js"),
        None => url,
    }
}

fn js_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            js_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "js" || x == "mjs") {
            out.push(p);
        }
    }
}

fn is_bare(s: &str) -> bool {
    !(s.starts_with('.')
        || s.starts_with('/')
        || s.contains("://")
        || s.starts_with("data:")
        || s.starts_with("node:"))
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|f| f.is_alphabetic() || f == '_' || f == '$')
        && c.all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
}

fn apply(src: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for (a, b, t) in edits {
        if a < at {
            continue;
        }
        out.push_str(&src[at..a]);
        out.push_str(&t);
        at = b;
    }
    out.push_str(&src[at..]);
    out
}

// ------------------------------------------------------------------ resolution

/// Removes `.` and `..` from a path without touching the disk.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn package_name(spec: &str) -> (String, String) {
    let mut parts = spec.splitn(3, '/');
    let a = parts.next().unwrap_or("");
    if a.starts_with('@') {
        let b = parts.next().unwrap_or("");
        let rest = parts
            .next()
            .map(|r| format!("./{r}"))
            .unwrap_or_else(|| ".".into());
        (format!("{a}/{b}"), rest)
    } else {
        let rest: Vec<&str> = spec.splitn(2, '/').collect();
        (
            a.to_string(),
            rest.get(1)
                .map(|r| format!("./{r}"))
                .unwrap_or_else(|| ".".into()),
        )
    }
}

struct Resolver {
    env: &'static str,
    cache: HashMap<(String, PathBuf), Option<PathBuf>>,
}

impl Resolver {
    /// A specifier imported from a module in `dir`.
    fn resolve(&mut self, spec: &str, dir: &Path) -> Option<PathBuf> {
        if spec.starts_with("./") || spec.starts_with("../") {
            // `a/b/../c` → `a/c`: a module reached through different relative paths (packages
            // whose files import each other in a cycle) is the same module, written once.
            return file_like(&lexical(&dir.join(spec)));
        }
        if !is_bare(spec) {
            return None;
        }
        let key = (spec.to_string(), dir.to_path_buf());
        if let Some(v) = self.cache.get(&key) {
            return v.clone();
        }
        let v = self.bare(spec, dir);
        self.cache.insert(key, v.clone());
        v
    }

    fn bare(&self, spec: &str, dir: &Path) -> Option<PathBuf> {
        let (name, sub) = package_name(spec);
        let root = dir
            .ancestors()
            .map(|d| d.join("node_modules").join(&name))
            .find(|p| p.join("package.json").is_file())?;
        let pkg: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("package.json")).ok()?).ok()?;
        if pkg.get("exports").is_some() {
            // In the order written: the first matching condition wins.
            let ordered: Ordered =
                serde_json::from_str(&std::fs::read_to_string(root.join("package.json")).ok()?)
                    .ok()?;
            let Ordered::Obj(fields) = ordered else {
                return None;
            };
            let exports = fields.into_iter().find(|(k, _)| k == "exports")?.1;
            let target = self.exports(&exports, &sub)?;
            return file_like(&root.join(target));
        }
        if sub != "." {
            return file_like(&root.join(&sub));
        }
        for field in ["browser", "module", "main"] {
            if let Some(m) = pkg.get(field).and_then(|v| v.as_str()) {
                if let Some(p) = file_like(&root.join(m)) {
                    return Some(p);
                }
            }
        }
        file_like(&root.join("index.js"))
    }

    fn exports(&self, exports: &Ordered, sub: &str) -> Option<String> {
        // `"exports": "./x.js"` or conditions without subpaths.
        let subpaths = matches!(exports, Ordered::Obj(o) if o.first().is_some_and(|(k, _)| k.starts_with('.')));
        if !subpaths {
            return if sub == "." {
                self.conditions(exports)
            } else {
                None
            };
        }
        let Ordered::Obj(map) = exports else {
            return None;
        };
        if let Some((_, v)) = map.iter().find(|(k, _)| k == sub) {
            return self.conditions(v);
        }
        // "./*" patterns: the longest prefix wins.
        let mut best: Option<(usize, String)> = None;
        for (k, v) in map {
            if let Some((pre, post)) = k.split_once('*') {
                if sub.starts_with(pre)
                    && sub.ends_with(post)
                    && sub.len() >= pre.len() + post.len()
                {
                    let star = &sub[pre.len()..sub.len() - post.len()];
                    if best.as_ref().is_none_or(|(l, _)| pre.len() > *l) {
                        if let Some(t) = self.conditions(v) {
                            best = Some((pre.len(), t.replace('*', star)));
                        }
                    }
                }
            }
        }
        best.map(|(_, t)| t)
    }

    fn conditions(&self, v: &Ordered) -> Option<String> {
        match v {
            Ordered::Str(s) => Some(s.clone()),
            Ordered::Arr(a) => a.iter().find_map(|x| self.conditions(x)),
            Ordered::Obj(o) => o.iter().find_map(|(k, x)| {
                (matches!(k.as_str(), "browser" | "import" | "module" | "default") || k == self.env)
                    .then(|| self.conditions(x))
                    .flatten()
            }),
            Ordered::Other => None,
        }
    }
}

/// JSON with objects in the order written (package.json's `exports`: the order decides).
enum Ordered {
    Str(String),
    Arr(Vec<Ordered>),
    Obj(Vec<(String, Ordered)>),
    Other,
}

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_str<E>(self, v: &str) -> Result<Ordered, E> {
                Ok(Ordered::Str(v.to_string()))
            }
            fn visit_string<E>(self, v: String) -> Result<Ordered, E> {
                Ok(Ordered::Str(v))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Ordered, E> {
                Ok(Ordered::Other)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Ordered, E> {
                Ok(Ordered::Other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Ordered, E> {
                Ok(Ordered::Other)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Ordered, E> {
                Ok(Ordered::Other)
            }
            fn visit_unit<E>(self) -> Result<Ordered, E> {
                Ok(Ordered::Other)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> Result<Ordered, A::Error> {
                let mut v = Vec::new();
                while let Some(x) = a.next_element()? {
                    v.push(x);
                }
                Ok(Ordered::Arr(v))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut a: A,
            ) -> Result<Ordered, A::Error> {
                let mut v = Vec::new();
                while let Some((k, x)) = a.next_entry::<String, Ordered>()? {
                    v.push((k, x));
                }
                Ok(Ordered::Obj(v))
            }
        }
        d.deserialize_any(V)
    }
}

/// A path as a file: itself, with an extension, or a folder's index.
fn file_like(p: &Path) -> Option<PathBuf> {
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    for ext in ["js", "mjs", "cjs"] {
        let q = PathBuf::from(format!("{}.{ext}", p.display()));
        if q.is_file() {
            return Some(q);
        }
    }
    if p.is_dir() {
        if let Ok(pkg) = std::fs::read_to_string(p.join("package.json")) {
            if let Some(m) = serde_json::from_str::<serde_json::Value>(&pkg)
                .ok()
                .and_then(|j| {
                    j.get("module")
                        .or(j.get("main"))
                        .and_then(|v| v.as_str().map(String::from))
                })
            {
                if let Some(f) = file_like(&p.join(m)) {
                    return Some(f);
                }
            }
        }
        for ext in ["js", "mjs"] {
            let q = p.join(format!("index.{ext}"));
            if q.is_file() {
                return Some(q);
            }
        }
    }
    None
}

// ------------------------------------------------------------------ ESM

/// Is this file an ES module? `.mjs`, or it has import / export statements (`.cjs` never).
fn is_esm(path: &Path, src: &str) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some("mjs") => return true,
        Some("cjs") => return false,
        _ => {}
    }
    if !src.contains("import") && !src.contains("export") {
        return false;
    }
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::mjs()).parse();
    !ret.fatal_error && ret.module_record.has_module_syntax
}

/// The module specifiers of an ES module: (start, end of the string with its quotes, value).
fn esm_specifiers(src: &str, app: bool) -> Vec<(usize, usize, String)> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::mjs()).parse();
    let mut v = Specs { out: Vec::new() };
    v.visit_program(&ret.program);
    let _ = app;
    v.out
}

/// Rewrites the module specifiers of an ES module (static imports, re-exports and
/// `import("…")`) with `f`, which gets each specifier and returns its replacement,
/// quotes included. Strings anywhere else in the code are left as they are.
pub(crate) fn rewrite_specifiers(src: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut specs = esm_specifiers(src, false);
    specs.sort_by_key(|s| s.0);
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for (start, end, value) in specs {
        if start < last {
            continue;
        }
        if let Some(rep) = f(&value) {
            out.push_str(&src[last..start]);
            out.push_str(&rep);
            last = end;
        }
    }
    out.push_str(&src[last..]);
    out
}

struct Specs {
    out: Vec<(usize, usize, String)>,
}

impl Specs {
    fn lit(&mut self, s: &StringLiteral) {
        self.out.push((
            s.span.start as usize,
            s.span.end as usize,
            s.value.as_str().unwrap_or("").to_string(),
        ));
    }
}

impl<'a> Visit<'a> for Specs {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.lit(&it.source);
    }
    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.lit(&it.source);
    }
    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.lit(&it.source);
    }
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.source {
            self.lit(s);
        }
        walk::walk_import_expression(self, it);
    }
}

// ------------------------------------------------------------------ CommonJS

#[derive(Default)]
struct CjsInfo {
    /// `require("…")` in the branches that run.
    requires: Vec<String>,
    /// Names it assigns to exports.
    names: Vec<String>,
    /// `module.exports = require("…")`: everything that module exports.
    reexports: Vec<String>,
}

fn cjs_info(src: &str) -> CjsInfo {
    let alloc = Allocator::default();
    let mut ret = Parser::new(&alloc, src, SourceType::cjs()).parse();
    if ret.fatal_error {
        ret = Parser::new(&alloc, src, SourceType::script()).parse();
    }
    let mut v = Cjs::default();
    v.visit_program(&ret.program);
    v.info
}

fn cjs_names(path: &Path, src: &str, r: &mut Resolver, names: &mut BTreeSet<String>, depth: usize) {
    if depth > 8 {
        return;
    }
    let info = cjs_info(src);
    names.extend(info.names);
    for spec in info.reexports {
        if let Some(t) = r.resolve(&spec, path.parent().unwrap()) {
            let s = std::fs::read_to_string(&t)
                .unwrap_or_default()
                .replace("process.env.NODE_ENV", &format!("\"{}\"", r.env));
            if is_esm(&t, &s) {
                continue;
            }
            cjs_names(&t, &s, r, names, depth + 1);
        }
    }
}

#[derive(Default)]
struct Cjs {
    info: CjsInfo,
}

/// `"a" === "b"` and the like, once process.env.NODE_ENV is a string.
fn known(e: &Expression) -> Option<bool> {
    match e {
        Expression::BinaryExpression(b) => {
            let (Expression::StringLiteral(l), Expression::StringLiteral(r)) = (&b.left, &b.right)
            else {
                return None;
            };
            let same = l.value.as_str() == r.value.as_str();
            match b.operator {
                BinaryOperator::StrictEquality | BinaryOperator::Equality => Some(same),
                BinaryOperator::StrictInequality | BinaryOperator::Inequality => Some(!same),
                _ => None,
            }
        }
        Expression::ParenthesizedExpression(p) => known(&p.expression),
        _ => None,
    }
}

fn is_module_exports(e: &Expression) -> bool {
    matches!(e, Expression::StaticMemberExpression(m) if m.property.name == "exports" && matches!(&m.object, Expression::Identifier(o) if o.name == "module"))
}

fn require_of<'b>(e: &'b Expression) -> Option<&'b str> {
    let Expression::CallExpression(c) = e else {
        return None;
    };
    let Expression::Identifier(i) = &c.callee else {
        return None;
    };
    if i.name != "require" || c.arguments.len() != 1 {
        return None;
    }
    match c.arguments[0].as_expression()? {
        Expression::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

impl<'a> Visit<'a> for Cjs {
    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        match known(&it.test) {
            Some(true) => self.visit_statement(&it.consequent),
            Some(false) => {
                if let Some(a) = &it.alternate {
                    self.visit_statement(a);
                }
            }
            None => walk::walk_if_statement(self, it),
        }
    }
    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        match known(&it.test) {
            Some(true) => self.visit_expression(&it.consequent),
            Some(false) => self.visit_expression(&it.alternate),
            None => walk::walk_conditional_expression(self, it),
        }
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        walk::walk_call_expression(self, it);
        if let Expression::Identifier(i) = &it.callee {
            if i.name == "require" && it.arguments.len() == 1 {
                if let Some(Expression::StringLiteral(s)) = it.arguments[0].as_expression() {
                    let v = s.value.as_str().unwrap_or("").to_string();
                    if !self.info.requires.contains(&v) {
                        self.info.requires.push(v);
                    }
                }
            }
        }
        // Object.defineProperty(exports, "x", …)
        if let Expression::StaticMemberExpression(m) = &it.callee {
            if m.property.name == "defineProperty"
                && matches!(&m.object, Expression::Identifier(o) if o.name == "Object")
            {
                let target = it.arguments.first().and_then(|a| a.as_expression());
                let is_exports = target.is_some_and(|t| {
                    matches!(t, Expression::Identifier(i) if i.name == "exports")
                        || is_module_exports(t)
                });
                if is_exports {
                    if let Some(Expression::StringLiteral(s)) =
                        it.arguments.get(1).and_then(|a| a.as_expression())
                    {
                        self.info
                            .names
                            .push(s.value.as_str().unwrap_or("").to_string());
                    }
                }
            }
        }
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::StaticMemberExpression(m) = &it.left {
            let on_exports = matches!(&m.object, Expression::Identifier(o) if o.name == "exports")
                || is_module_exports(&m.object);
            if on_exports {
                self.info.names.push(m.property.name.to_string());
            } else if m.property.name == "exports"
                && matches!(&m.object, Expression::Identifier(o) if o.name == "module")
            {
                // module.exports = require("…") / { a, b: … }
                if let Some(s) = require_of(&it.right) {
                    self.info.reexports.push(s.to_string());
                } else if let Expression::ObjectExpression(o) = &it.right {
                    for p in &o.properties {
                        if let ObjectPropertyKind::ObjectProperty(p) = p {
                            match &p.key {
                                PropertyKey::StaticIdentifier(k) => {
                                    self.info.names.push(k.name.to_string())
                                }
                                PropertyKey::StringLiteral(k) => self
                                    .info
                                    .names
                                    .push(k.value.as_str().unwrap_or("").to_string()),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        walk::walk_assignment_expression(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_are_normalized() {
        // A cycle of relative imports reaches the same file by different paths.
        let p =
            std::path::Path::new("/a/node_modules/x/pg-core/query-builders/../columns/./common.js");
        assert_eq!(
            lexical(p),
            std::path::PathBuf::from("/a/node_modules/x/pg-core/columns/common.js")
        );
    }

    #[test]
    fn package_names() {
        assert_eq!(package_name("react"), ("react".into(), ".".into()));
        assert_eq!(
            package_name("react-dom/client"),
            ("react-dom".into(), "./client".into())
        );
        assert_eq!(
            package_name("@tanstack/table-core"),
            ("@tanstack/table-core".into(), ".".into())
        );
        assert_eq!(
            package_name("@vue/shared/dist/x.js"),
            ("@vue/shared".into(), "./dist/x.js".into())
        );
    }

    #[test]
    fn cjs_exports_and_branches() {
        let src = "'use strict';\nif (\"production\" === 'production') { module.exports = require('./a.prod.js'); } else { module.exports = require('./a.dev.js'); }\nexports.x = 1; exports.y = function () { require('./lazy') }; Object.defineProperty(exports, 'z', { value: 1 });";
        let i = cjs_info(src);
        assert_eq!(i.requires, vec!["./a.prod.js", "./lazy"]);
        assert_eq!(i.reexports, vec!["./a.prod.js"]);
        assert_eq!(i.names, vec!["x", "y", "z"]);
    }

    #[test]
    fn urls() {
        assert_eq!(
            url_of(Path::new("/p/node_modules/react/cjs/react.js")),
            "/_wf/npm/react/cjs/react.js"
        );
        assert_eq!(
            url_of(Path::new("/p/node_modules/a/node_modules/b/i.js")),
            "/_wf/npm/a/_nm/b/i.js"
        );
    }
}
