//! `wingfold kit build <app> --out <dist>`
//!
//! ```text
//! app/routes/+page.wf              → page at /
//! app/routes/+page.ts              → its `load(ctx)`: the page gets `data`
//! app/routes/users/[id]/+page.wf   → /users/:id (the page gets `params`)
//! app/routes/api/hi/+server.ts     → GET / POST / … at /api/hi
//! app/routes/+layout.wf            → wraps every page below it ({@render children()})
//! app/routes/+layout.ts            → its `load(ctx)`: the layout gets `data`
//! app/routes/+error.wf             → shown (inside the layouts of its folder) when a
//!                                    route below throws `error(...)` or fails; the
//!                                    root one also for paths no route matches
//! export function title({ data, params }) in +page.ts / +layout.ts → <title>
//! export function meta({ data, params }) in +page.ts / +layout.ts  → <meta> tags
//! export function links({ data, params }) in +page.ts / +layout.ts → <link> tags
//! export function scripts / jsonld({ data, params }) → <script src> / JSON-LD
//! export const actions = { default(ctx), name(ctx) } in +page.ts  → form posts (`?/name`)
//! export const prerender = true in +page.ts / +layout.ts → HTML files at build time
//!   (with `export function entries()` for routes with parameters)
//! app/static/…                     → served at its own path (/favicon.svg)
//! app/hooks.ts: export function handle(ctx, next) → around every request (ctx.locals)
//! app/commands/db/seed.ts: export function run({ args }) → the command db:seed (commands.rs)
//! ```
//!
//! A page is its layouts (outermost first) and the page component. The server
//! (kit core) and the browser (the router) compose them the same way at run
//! time, so the client hydrates the server's HTML and, when moving between
//! pages, keeps the layouts both pages share.
//!
//! Output:
//!
//! ```text
//! dist/server/app.js         routes, generated matcher, settings
//! dist/server/node.js        `node dist/server/node.js`  (node:http)
//! dist/server/bun.js         `bun dist/server/bun.js`    (Bun.serve routes)
//! dist/server/workers.js     Cloudflare Workers entry (assets: dist/client)
//! dist/server/deno.js        `deno run --allow-net --allow-read --allow-env dist/server/deno.js`
//! dist/server/run.js         `node dist/server/run.js <command>` (an app with app/commands)
//! dist/server/cron.js        runs the commands with a `schedule` (when there are any)
//! dist/server/app/…          server builds of components and modules
//! dist/server/_wf/…          server runtime and kit
//! dist/client/_wf/app/…      client builds (served at /_wf/app/…)
//! dist/client/_wf/runtime/…  client runtime and router
//! dist/client/_wf/routes.js  the same matcher, for navigation in the browser
//! dist/manifest.json         source module → content-hashed file (all client files
//!                            are named `name.<hash>.js`; served as immutable)
//! dist/client/…              app/static, prerendered pages (`about.html`,
//!                            `about/__data.json`); every text file also as
//!                            `.br` and `.gz` (sent to clients that accept them)
//! ```
//!
//! Client JS is minified (oxc) before it is hashed; `--no-minify` and
//! `--no-compress` turn those off.

mod api;
/// app/commands: commands and schedules.
pub mod commands;
mod css;
/// Vercel / Netlify output after a build.
pub mod deploy;
mod env;
mod i18n;

/// `KEY=value` lines of `app/.env` (for `wingfold kit dev`).
pub use env::dotenv;
mod hash;
mod images;
mod npm;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use wingfold_js::{
    compile_component, compile_component_ssr, compile_module, strip_types, Engine, JsOptions,
    WasmLoad,
};

const RUNTIME_INDEX: &str = include_str!("../assets/runtime/index.ts");
/// Compiled engines (static JS, WebAssembly), `<script worker>` and `$derived.heavy`.
const RUNTIME_ENGINE: &str = include_str!("../assets/runtime/engine.ts");
const RUNTIME_ENGINE_WORKER: &str = include_str!("../assets/runtime/engine-worker.ts");
const RUNTIME_HEAVY: &str = include_str!("../assets/runtime/heavy.ts");
const RUNTIME_OPS: &str = include_str!("../assets/runtime/ops.ts");
/// Block building and ByteMod's applier (vendored JavaScript), loaded by modules that build blocks.
const RUNTIME_BLOCKS: &str = include_str!("../assets/runtime/blocks.ts");
const RUNTIME_BYTEMOD: &str = include_str!("../assets/runtime/bytemod-core.js");
const RUNTIME_WORKER: &str = include_str!("../assets/runtime/worker.ts");
const RUNTIME_WORKER_MAIN: &str = include_str!("../assets/runtime/worker-main.ts");
const RUNTIME_ROUTER: &str = include_str!("../assets/runtime/router.ts");
const RUNTIME_HOT: &str = include_str!("../assets/runtime/hot.ts");
const RUNTIME_HMR: &str = include_str!("../assets/runtime/hmr.ts");
const RUNTIME_DEVTOOLS: &str = include_str!("../assets/runtime/devtools.ts");
const RUNTIME_DEV_HOOKS: &str = include_str!("../assets/runtime/dev-hooks.ts");
const RUNTIME_SERVER: &str = include_str!("../assets/runtime/server.ts");
/// `@wingfold/runtime/<name>`: adapters for libraries of other frameworks (islands, headless).
const ADAPTERS: [(&str, &str); 3] = [
    ("react", include_str!("../assets/runtime/react.ts")),
    ("vue", include_str!("../assets/runtime/vue.ts")),
    ("table", include_str!("../assets/runtime/table.ts")),
];
const KIT_CORE: &str = include_str!("../assets/kit/core.ts");
const KIT_BUN: &str = include_str!("../assets/kit/bun.ts");
const KIT_NODE: &str = include_str!("../assets/kit/node.ts");
const KIT_WORKERS: &str = include_str!("../assets/kit/workers.ts");
const KIT_FETCH: &str = include_str!("../assets/kit/fetch.ts");
const KIT_DENO: &str = include_str!("../assets/kit/deno.ts");
const KIT_PRERENDER: &str = include_str!("../assets/kit/prerender.ts");
const KIT_VALIDATE: &str = include_str!("../assets/kit/validate.ts");
const KIT_ENDPOINT: &str = include_str!("../assets/kit/endpoint.ts");
const KIT_ENV: &str = include_str!("../assets/kit/env.ts");
const KIT_SESSION: &str = include_str!("../assets/kit/session.ts");
const KIT_CACHE: &str = include_str!("../assets/kit/cache.ts");
const KIT_TRACE: &str = include_str!("../assets/kit/trace.ts");
const KIT_SOCKET: &str = include_str!("../assets/kit/socket.ts");
const KIT_OPENAPI: &str = include_str!("../assets/kit/openapi.ts");
const KIT_MIDDLEWARE: &str = include_str!("../assets/kit/middleware.ts");
const KIT_COMMAND: &str = include_str!("../assets/kit/command.ts");
/// Only in the build of an app with commands.
const KIT_COMMANDS: &str = include_str!("../assets/kit/commands.ts");
const KIT_RUN: &str = include_str!("../assets/kit/run.ts");
const KIT_SCHEDULE: &str = include_str!("../assets/kit/schedule.ts");
const KIT_CRON: &str = include_str!("../assets/kit/cron.ts");
/// Only in the build of `wingfold kit run`.
const KIT_BINDINGS: &str = include_str!("../assets/kit/bindings.ts");

pub struct KitOptions {
    pub app: PathBuf,
    pub out: PathBuf,
    pub title: String,
    /// Minify the client JS (default on).
    pub minify: bool,
    /// Write `.br` and `.gz` next to the client files (default on).
    pub compress: bool,
    /// `wingfold kit dev`: an event stream the pages listen to, reloading on each message.
    pub dev_reload: Option<String>,
    /// Content-hashed client file names (default on; off for `wingfold kit dev` and for tests,
    /// where a component is found by its source path).
    pub hash: bool,
    /// The server is Rust (wingfold_build): routes have `+page.rs` / `+layout.rs` / `+server.rs`,
    /// and `rust.json` tells wingfold_build the views, the client files and the component sources.
    pub rust: bool,
    /// The runtimes to write an entry for (`node`, `bun`, `deno`, `workers`). None: app/wf.json's
    /// `"runtimes"`, or all four without it.
    pub runtimes: Option<Vec<String>>,
    /// `wingfold kit run`: only a command runs from this build, so what serves pages alone is left out
    /// (no prerendering, images as they are).
    pub for_command: bool,
}

/// Every runtime Kit has an entry for.
pub const RUNTIMES: [&str; 4] = ["node", "bun", "deno", "workers"];

/// `app/wf.json`'s `"runtimes"`: `"bun"` or `["bun", "workers"]` (None without it).
pub fn runtimes_setting(app: &Path) -> Result<Option<Vec<String>>, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok(None);
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let list: Vec<String> = match &v["runtimes"] {
        serde_json::Value::Null => return Ok(None),
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or("runtimes is a list of names ([\"bun\", \"workers\"])")
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("runtimes is a name or a list of names ([\"bun\", \"workers\"])".into()),
    };
    check_runtimes(&list)?;
    Ok(Some(list))
}

/// Each name is one of node, bun, deno and workers, and there is at least one.
pub fn check_runtimes(list: &[String]) -> Result<(), String> {
    if list.is_empty() {
        return Err("runtimes needs at least one of node, bun, deno and workers".into());
    }
    for r in list {
        if !RUNTIMES.contains(&r.as_str()) {
            return Err(format!(
                "runtimes: {r:?} is not one of node, bun, deno and workers"
            ));
        }
    }
    Ok(())
}

impl KitOptions {
    pub fn new(app: impl Into<PathBuf>, out: impl Into<PathBuf>, title: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            out: out.into(),
            title: title.into(),
            minify: true,
            compress: true,
            hash: true,
            dev_reload: None,
            rust: false,
            runtimes: None,
            for_command: false,
        }
    }
}

/// app/wf.json "env" for a Rust server: the specs, and the public values fixed at build time.
pub fn env_for_rust(app: &Path) -> Result<Option<env::EnvMaps>, String> {
    env::for_rust(app)
}

/// app/wf.json "i18n" for a Rust server: `{ locales, default, messages }` (each locale's messages,
/// the default's filled in), or None.
pub fn i18n_for_rust(app: &Path) -> Result<Option<serde_json::Value>, String> {
    Ok(i18n::load(app)?.map(|i| serde_json::json!({ "locales": i.locales, "default": i.default, "messages": i.messages })))
}

/// `socket()` of app/$api.ts: for wingfold_build's version of the file.
pub fn api_socket_runtime() -> &'static str {
    api::SOCKET_RUNTIME
}

/// The functions of app/$api.ts (`api()`, `ApiError`): for wingfold_build's version of the file.
pub fn api_runtime() -> &'static str {
    api::RUNTIME
}

/// A problem in one file: printed by the CLI.
pub struct Problem {
    pub file: PathBuf,
    pub source: String,
    pub diagnostics: Vec<wingfold_ir::Diagnostic>,
    pub message: Option<String>,
}

#[derive(Default, Debug)]
struct RouteFiles {
    page: Option<String>,
    load: Option<String>,
    /// +page.ts exports `actions`.
    actions: bool,
    /// `export const prerender = true / false` in +page.ts and in +layout.ts.
    prerender: Option<bool>,
    layout_prerender: Option<bool>,
    server: Option<String>,
    /// `+socket.ts`: a WebSocket at the route's path.
    socket: Option<String>,
    layout: Option<String>,
    layout_load: Option<String>,
    error: Option<String>,
    /// `+middleware.ts` of this folder: its `handle` wraps every route under it.
    middleware: Option<String>,
    /// Directory under routes/ (`users/[id]`).
    dir: PathBuf,
}

pub struct Report {
    /// app/commands, and the timezone of their schedules.
    pub commands: Vec<commands::Command>,
    pub timezone: String,
    pub routes: Vec<String>,
    pub files: usize,
    /// Prerendered paths and the size of their HTML.
    pub prerendered: Vec<(String, usize)>,
    /// Client files (static ones included): bytes as built, and as brotli.
    pub client_bytes: (usize, usize),
    /// CSS: bytes of all sources, bytes written (shared + page files), classes renamed.
    pub css: Option<(usize, usize, usize)>,
    /// Images optimized: how many, bytes of the originals, bytes of the largest WebP of each.
    pub images: Option<(usize, u64, u64)>,
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            // app/static is copied as it is, not compiled.
            if !name.starts_with('.') && name != "node_modules" && p != base.join("static") {
                walk(&p, base, out);
            }
        } else if name.ends_with(".wf")
            || (name.ends_with(".ts") && !name.ends_with(".d.ts"))
            || name.ends_with(".tsx")
            || name.ends_with(".jsx")
        {
            out.push(p.strip_prefix(base).unwrap().to_path_buf());
        }
    }
}

/// Built file for a source file: `.wf`, `.wf.ts`, `.ts` → `.js`;
/// `+page.ts` → `+page.data.js`, `+layout.ts` → `+layout.data.js` (they
/// sit next to `+page.wf` / `+layout.wf`).
fn js_name(rel: &Path) -> PathBuf {
    let name = rel.file_name().unwrap().to_str().unwrap();
    let stem = if name == "+page.ts" {
        "+page.data".to_string()
    } else if name == "+layout.ts" {
        "+layout.data".to_string()
    } else {
        name.strip_suffix(".wf.ts")
            .or_else(|| name.strip_suffix(".wf"))
            .or_else(|| name.strip_suffix(".ts"))
            .or_else(|| name.strip_suffix(".tsx"))
            .or_else(|| name.strip_suffix(".jsx"))
            .unwrap_or(name)
            .to_string()
    };
    rel.with_file_name(format!("{stem}.js"))
}

fn slash(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `users/[id]` → `/users/:id`; `(group)` folders don't count.
fn route_path(dir: &Path) -> String {
    let segs: Vec<String> = dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .filter(|s| !(s.starts_with('(') && s.ends_with(')')))
        .map(
            |s| match s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                Some(p) => format!(":{p}"),
                None => s,
            },
        )
        .collect();
    format!("/{}", segs.join("/"))
}

/// The matcher for Node and Workers (Bun matches with its own router):
/// a Map for fixed paths, then a switch on the number of segments with the
/// fixed segments compared in place.
fn matcher(paths: &[String]) -> String {
    let mut fixed = Vec::new();
    let mut by_len: BTreeMap<usize, Vec<(usize, Vec<&str>)>> = BTreeMap::new();
    for (i, p) in paths.iter().enumerate() {
        if p.contains(':') {
            let segs: Vec<&str> = p.split('/').collect();
            by_len.entry(segs.len()).or_default().push((i, segs));
        } else {
            fixed.push(format!("[{}, {i}]", serde_json::to_string(p).unwrap()));
        }
    }
    let mut m = format!(
        "const FIXED = new Map([{}]);\nconst NONE = Object.freeze({{}});\nconst dec = (s) => (s.indexOf(\"%\") < 0 ? s : decodeURIComponent(s));\n",
        fixed.join(", ")
    );
    m.push_str("function match(path) {\n  if (path.length > 1 && path.charCodeAt(path.length - 1) === 47) path = path.slice(0, -1);\n  const f = FIXED.get(path);\n  if (f !== undefined) return [f, NONE];\n");
    if !by_len.is_empty() {
        m.push_str("  const p = path.split(\"/\");\n  switch (p.length) {\n");
        for (len, mut routes) in by_len {
            // More fixed segments first: /users/new before /users/:id.
            routes.sort_by_key(|(_, segs)| {
                std::cmp::Reverse(segs.iter().filter(|s| !s.starts_with(':')).count())
            });
            let _ = writeln!(m, "    case {len}:");
            for (i, segs) in routes {
                let mut tests = Vec::new();
                let mut params = Vec::new();
                for (j, s) in segs.iter().enumerate().skip(1) {
                    match s.strip_prefix(':') {
                        Some(name) => {
                            tests.push(format!("p[{j}] !== \"\""));
                            params.push(format!(
                                "{}: dec(p[{j}])",
                                serde_json::to_string(name).unwrap()
                            ));
                        }
                        None => {
                            tests.push(format!("p[{j}] === {}", serde_json::to_string(s).unwrap()))
                        }
                    }
                }
                let _ = writeln!(
                    m,
                    "      if ({}) return [{i}, {{ {} }}];",
                    tests.join(" && "),
                    params.join(", ")
                );
            }
            m.push_str("      break;\n");
        }
        m.push_str("  }\n");
    }
    m.push_str("  return null;\n}\n");
    m
}

/// A generated file inside `app/` (`$api.ts`, …): written under another name, then renamed, so a
/// build that runs at the same time (tests in several processes) never reads half of it.
fn replace_file(path: &Path, text: &str) -> Result<(), String> {
    let name = path.file_name().unwrap().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.tmp{}", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// `app/wf.json`'s `"openapi"`, filled in (None: off). Swagger UI by default only in `wingfold kit dev`.
fn openapi_setting(
    app: &Path,
    title: &str,
    dev: bool,
) -> Result<Option<serde_json::Value>, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok(None);
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let o = match &v["openapi"] {
        serde_json::Value::Null | serde_json::Value::Bool(false) => return Ok(None),
        serde_json::Value::Bool(true) => serde_json::Map::new(),
        serde_json::Value::Object(o) => o.clone(),
        _ => {
            return Err(
                "openapi is true / false or { \"path\", \"docs\", \"title\", \"version\" }".into(),
            )
        }
    };
    let str_or = |k: &str, d: &str| -> Result<String, String> {
        match o.get(k) {
            None => Ok(d.to_string()),
            Some(serde_json::Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(format!("openapi.{k} must be a string")),
        }
    };
    let path = str_or("path", "/openapi.json")?;
    let docs = match o.get("docs") {
        None if dev => serde_json::json!("/api-docs"),
        None | Some(serde_json::Value::Bool(false)) => serde_json::Value::Bool(false),
        Some(serde_json::Value::String(s)) => serde_json::json!(s),
        Some(_) => {
            return Err(
                "openapi.docs is the path of the Swagger UI (\"/api-docs\") or false".into(),
            )
        }
    };
    for p in [Some(path.as_str()), docs.as_str()].into_iter().flatten() {
        if !p.starts_with('/') || p.contains(':') {
            return Err(format!(
                "openapi: {p} must be a fixed path that starts with /"
            ));
        }
    }
    let mut cfg = serde_json::json!({
        "path": path,
        "docs": docs,
        "title": str_or("title", title)?,
        "version": str_or("version", "1.0.0")?,
    });
    if let Some(d) = o.get("description") {
        cfg["description"] = d.clone();
    }
    if let Some(s) = o.get("servers") {
        cfg["servers"] = s.clone();
    }
    Ok(Some(cfg))
}

/// `app/wf.json`'s `"csrf"` as a field of the app (`""` when it is the default: on).
fn csrf_setting(app: &Path) -> Result<String, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok(String::new());
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    match &v["csrf"] {
        serde_json::Value::Null | serde_json::Value::Bool(true) => Ok(String::new()),
        serde_json::Value::Bool(false) => Ok(", csrf: false".into()),
        serde_json::Value::Object(o) => {
            let allow: Vec<String> = match o.get("allow") {
                None => Vec::new(),
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .map(|x| {
                        x.as_str().map(str::to_string).ok_or(
                            "csrf.allow is an array of origin strings (\"https://example.com\")",
                        )
                    })
                    .collect::<Result<_, _>>()?,
                Some(_) => {
                    return Err(
                        "csrf.allow is an array of origin strings (\"https://example.com\")".into(),
                    )
                }
            };
            Ok(format!(
                ", csrf: {{ allow: {} }}",
                serde_json::to_string(&allow).unwrap()
            ))
        }
        _ => Err("csrf is true / false or { \"allow\": [origins] }".into()),
    }
}

/// `app/wf.json`'s `"proxy"`: `{ "/api": "API_URL" }` (an environment variable of "env", read on
/// the server) or `{ "/api": "http://localhost:4000" }`. The field of the app (`""` without it),
/// and whether it reads app/$env.server.ts.
fn proxy_setting(app: &Path) -> Result<(String, bool), String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok((String::new(), false));
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let shape = "proxy is { \"/prefix\": \"ENV_NAME\" or \"http://host:port\" }";
    let o = match &v["proxy"] {
        serde_json::Value::Null => return Ok((String::new(), false)),
        serde_json::Value::Object(o) => o,
        _ => return Err(shape.into()),
    };
    let mut items = Vec::new();
    let mut env = false;
    for (prefix, target) in o {
        if !prefix.starts_with('/')
            || prefix.len() < 2
            || prefix.contains(':')
            || prefix.contains('*')
        {
            return Err(format!(
                "proxy: {prefix:?} must be a fixed path that starts with / (\"/api\")"
            ));
        }
        let t = target.as_str().ok_or(shape)?;
        let js = if t.starts_with("http://") || t.starts_with("https://") {
            serde_json::to_string(t).unwrap()
        } else {
            match v["env"].get(t) {
                None => return Err(format!("proxy: {prefix} goes to {t}, which is not in \"env\" (add \"{t}\": {{ \"type\": \"url\", \"default\": \"http://localhost:4000\" }})")),
                Some(spec) if spec["public"] == serde_json::Value::Bool(true) => {
                    return Err(format!("proxy: {t} must not be public (the server reads it)"))
                }
                Some(_) => {}
            }
            env = true;
            format!("__wf_env.{t}")
        };
        items.push(format!(
            "{{ prefix: {}, target: () => {js} }}",
            serde_json::to_string(prefix.trim_end_matches('/')).unwrap()
        ));
    }
    Ok((format!(", proxy: [{}]", items.join(", ")), env))
}

/// index.ts with router.ts and dev-hooks.ts in it: every page needs them, and one file
/// starts sooner than files that import each other.
fn client_runtime() -> String {
    let hooks = "import { dev, type How } from \"./dev-hooks.ts\";\n";
    let reexport = "export { dev, type How };\n";
    let at = RUNTIME_ROUTER
        .find("import { at, ")
        .expect("router.ts imports index.ts as expected");
    let end = at
        + RUNTIME_ROUTER[at..]
            .find("\"./index.ts\";\n")
            .expect("router.ts imports index.ts as expected")
        + "\"./index.ts\";\n".len();
    let router = format!("{}{}", &RUNTIME_ROUTER[..at], &RUNTIME_ROUTER[end..]);
    assert!(
        router.contains(hooks) && router.contains(reexport),
        "router.ts imports dev-hooks.ts as expected"
    );
    format!(
        "{RUNTIME_INDEX}\n{}",
        router
            .replace(hooks, RUNTIME_DEV_HOOKS)
            .replace(reexport, "")
    )
}

/// `wingfold kit dev`: a component module whose default export is the stand-in of
/// hmr.js (swapped for the newest code of the file after an edit).
fn hot_module(code: &str, engine: &str, runs: &str) -> String {
    if !code.contains("export default function ") {
        return code.to_string();
    }
    let body = code.replacen(
        "export default function ",
        "const __wf_default = function ",
        1,
    );
    format!("import {{ register as __wf_register }} from \"/_wf/runtime/hmr.js\";\n{body}\nexport default __wf_register(import.meta.url, __wf_default, {{ engine: {engine}, runs: {runs} }});\n")
}

/// The client module `spec` names in module `from` (`app/routes/+page.js`): `app/…` or `runtime/…`.
fn client_module(from: &str, spec: &str) -> Option<String> {
    if let Some(rt) = spec.strip_prefix("/_wf/runtime/") {
        return Some(format!("runtime/{rt}"));
    }
    if !spec.starts_with("./") && !spec.starts_with("../") {
        return None;
    }
    let mut path: Vec<&str> = from.split('/').collect();
    path.pop();
    for part in spec.split('/') {
        match part {
            "." => {}
            ".." => {
                path.pop()?;
            }
            p => path.push(p),
        }
    }
    Some(path.join("/"))
}

fn strip(src: &str, name: &str, imports: &[(&str, &str)]) -> Result<String, String> {
    let mut code = strip_types(src, name)?;
    for (from, to) in imports {
        code = code.replace(&format!("\"{from}\""), &format!("\"{to}\""));
    }
    Ok(code)
}

/// What [`generate`] writes the files for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GenerateFor {
    /// `wingfold kit build` / `kit dev`: the public variables need their values. Stops at the first problem.
    Build,
    /// `wingfold check --types`: only the types matter (see `env::write`). Writes what it can.
    Check,
}

/// Writes the modules an app imports but does not contain: `$env.ts`, `$env.server.ts`, `$i18n.ts`
/// and `$api.ts`. Only what the app uses, and only when it changed. `rust`: a Rust server, whose
/// `$api.ts` and environment come from wingfold_build. Returns the catalogs for the build.
pub fn generate(
    app: &Path,
    rust: bool,
    mode: GenerateFor,
) -> Result<Option<i18n::I18n>, Vec<Problem>> {
    let check = mode == GenerateFor::Check;
    let mut problems: Vec<Problem> = Vec::new();
    // Err: stop here. (wf.json that is not JSON fails twice with the same message: kept once.)
    let mut failed = |file: PathBuf, message: String| -> Result<(), Vec<Problem>> {
        if !problems
            .iter()
            .any(|p| p.message.as_ref() == Some(&message))
        {
            problems.push(Problem {
                file,
                source: String::new(),
                diagnostics: Vec::new(),
                message: Some(message),
            });
        }
        if check {
            Ok(())
        } else {
            Err(std::mem::take(&mut problems))
        }
    };
    let setting = app.join("wf.json");
    // app/$env.ts and app/$env.server.ts, from wf.json "env".
    if let Err(e) = env::write(app, !rust, check) {
        failed(setting.clone(), e)?;
    }
    // app/wf.json "i18n" and app/i18n/*.json → app/$i18n.ts, and the catalogs for the server.
    let catalogs = if check {
        i18n::read(app).map(|i| i.map(|(i, _)| i))
    } else {
        i18n::load(app)
    };
    let catalogs = match catalogs.and_then(|i| i18n::write(app, i.as_ref()).map(|()| i)) {
        Ok(i) => i,
        Err(e) => {
            failed(setting, e)?;
            None
        }
    };
    // A Rust server writes its own (from +server.rs, wingfold_build).
    if app.join("routes").is_dir() && !rust {
        if let Err(e) = api::write(app, route_path) {
            failed(app.to_path_buf(), e)?;
        }
    }
    if problems.is_empty() {
        Ok(catalogs)
    } else {
        Err(problems)
    }
}

pub fn build(opts: &KitOptions) -> Result<Report, Vec<Problem>> {
    let routes_dir = opts.app.join("routes");
    let i18n_cfg = generate(&opts.app, opts.rust, GenerateFor::Build)?;
    let mut files = Vec::new();
    walk(&opts.app, &opts.app, &mut files);
    let problem = |file: &Path, message: String| Problem {
        file: file.to_path_buf(),
        source: String::new(),
        diagnostics: Vec::new(),
        message: Some(message),
    };
    if !routes_dir.is_dir() {
        return Err(vec![problem(
            &routes_dir,
            "there is no routes folder".into(),
        )]);
    }
    // Before anything is written: no two files of the app go to one.
    let mut outputs = wingfold_ir::outputs::Outputs::default();
    let clashes: Vec<Problem> = files
        .iter()
        .filter_map(|rel| {
            outputs
                .claim(&js_name(rel), rel)
                .err()
                .map(|e| problem(&opts.app.join(rel), e))
        })
        .collect();
    if !clashes.is_empty() {
        return Err(clashes);
    }
    let server = opts.out.join("server");
    let client = opts.out.join("client/_wf");
    // A fresh build: old hashed files and prerendered pages would otherwise stay around.
    for old in [&server, &opts.out.join("client")] {
        if old.is_dir() {
            if let Err(e) = std::fs::remove_dir_all(old) {
                return Err(vec![problem(old, e.to_string())]);
            }
        }
    }
    let mut problems = Vec::new();
    // CSS: which classes each component uses, renames (aggressive mode), scoped styles.
    let mut css_cfg =
        css::config(&opts.app).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
    // `wingfold kit dev`: the CSS always as files, so an edit swaps them in place.
    if opts.dev_reload.is_some() {
        css_cfg.opts.inline_budget = 0;
    }
    // Images: <img src="/x.jpg"> of app/static → widths in WebP / AVIF, srcset, width / height, lazy.
    let img_cfg =
        images::config(&opts.app).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
    let imgs = images::prepare(
        &opts.app,
        &files,
        &img_cfg,
        opts.dev_reload.is_some() || opts.for_command,
    )
    .map_err(|e| vec![problem(&opts.app, e)])?;
    let read_wf = |rel: &Path| -> Result<String, String> {
        let src = std::fs::read_to_string(opts.app.join(rel))
            .map_err(|e| format!("{}: {e}", rel.display()))?;
        Ok(imgs.source(rel, src))
    };
    let prep = css::prepare(&opts.app, &files, &css_cfg, &read_wf)
        .map_err(|e| vec![problem(&opts.app, e)])?;
    // Built module (`app/routes/+page.js`) → its source file.
    let mut rel_of: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut routes: BTreeMap<String, RouteFiles> = BTreeMap::new();
    // Built client module (`app/…/+page.js`) → URL of its .wasm, for components that have one.
    let mut wasm_of: BTreeMap<String, String> = BTreeMap::new();
    // Client module → the client modules it imports (in the app, and parts of the runtime).
    let mut client_imports: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // The same for `import("…")`: loaded later, so not preloaded.
    let mut client_later: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Rust server: the components wingfold_build compiles.
    let mut rust_components: Vec<serde_json::Value> = Vec::new();

    let timezone =
        commands::timezone(&opts.app).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
    let mut command_list: Vec<commands::Command> = Vec::new();

    let mut adapters: BTreeSet<&'static str> = BTreeSet::new();
    for rel in &files {
        let src_path = opts.app.join(rel);
        let source = match std::fs::read_to_string(&src_path) {
            Ok(s) => s,
            Err(e) => {
                problems.push(problem(&src_path, e.to_string()));
                continue;
            }
        };
        let source = prep.source(rel, imgs.source(rel, source));
        let name = rel.file_name().unwrap().to_str().unwrap().to_string();
        if opts.rust {
            if name.ends_with(".wf") {
                // wingfold_build compiles the same source (classes renamed) to Rust.
                if let Err(e) = write(&opts.out.join("rust/src").join(rel), &source) {
                    problems.push(problem(&src_path, e));
                }
                rust_components.push(serde_json::json!({
                    "rel": slash(rel),
                    "scope": prep.styles.get(rel).and_then(|(s, _)| prep.scopes.get(s).map(|to| [s.clone(), to.clone()])),
                }));
            } else if src_path.starts_with(&routes_dir)
                && matches!(
                    name.as_str(),
                    "+page.ts" | "+layout.ts" | "+server.ts" | "+middleware.ts" | "+socket.ts"
                )
            {
                problems.push(problem(&src_path, format!("with a Rust server, write {} instead of {name} (one app cannot mix TypeScript and Rust servers)", name.replace(".ts", ".rs"))));
            }
        }
        let out_rel = js_name(rel);
        if commands::inside(rel) && name.ends_with(".ts") {
            let module = slash(&Path::new("app").join(&out_rel));
            match commands::read(rel, module, &source) {
                Some(Ok(_)) if opts.rust => problems.push(problem(&src_path, format!("with a Rust server, write {} instead of {name} (one app cannot mix TypeScript and Rust servers)", name.replace(".ts", ".rs")))),
                Some(Ok(c)) => command_list.push(c),
                Some(Err(e)) => problems.push(problem(&src_path, e)),
                None => {}
            }
        }
        rel_of.insert(slash(&Path::new("app").join(&out_rel)), rel.clone());
        let depth = rel.components().count(); // server/app/<rel> → server/_wf/server.js
        let server_runtime = format!("{}_wf/server.js", "../".repeat(depth));
        // Components do not add their own <style>: Kit serves all the CSS (see css.rs).
        let server_opts = JsOptions {
            runtime: server_runtime,
            server: true,
            emit_css: false,
            ..Default::default()
        };
        // Per component: WebAssembly where it pays off (see Engine::Auto), fetched next to the JS.
        // Workers as files: pages whose Content-Security-Policy allows workers from 'self' only can use them.
        let client_opts = JsOptions {
            runtime: "/_wf/runtime/index.js".into(),
            engine: Engine::Auto,
            emit_css: false,
            worker_files: true,
            ..Default::default()
        };
        let stem = out_rel
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .trim_start_matches('+')
            .replace(['.', '-', '[', ']'], "_");
        let stem = if stem.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            stem
        } else {
            format!("C_{stem}")
        };

        let (server_out, client_out) = if name.ends_with(".tsx") || name.ends_with(".jsx") {
            // A React component of the app (an island, see @wingfold/runtime/react): the same JS for both.
            let out = |r: Result<String, String>| match r {
                Ok(code) => wingfold_js::JsOutput {
                    code: Some(code),
                    diagnostics: vec![],
                    wasm: None,
                    engine: Engine::Js,
                    dynamic_reason: None,
                    choice: Default::default(),
                    heavy_main: Vec::new(),
                    heavy_file: None,
                    map: None,
                    css: None,
                },
                Err(e) => wingfold_js::JsOutput {
                    code: None,
                    diagnostics: vec![wingfold_ir::Diagnostic::error(
                        "WF403",
                        e,
                        Default::default(),
                    )],
                    wasm: None,
                    engine: Engine::Js,
                    dynamic_reason: None,
                    choice: Default::default(),
                    heavy_main: Vec::new(),
                    heavy_file: None,
                    map: None,
                    css: None,
                },
            };
            (
                out(wingfold_js::compile_jsx(&source, &name)),
                Some(out(wingfold_js::compile_jsx(&source, &name))),
            )
        } else if name.ends_with(".wf") {
            (
                compile_component_ssr(&source, &stem, &server_opts),
                Some(compile_component(&source, &stem, &client_opts)),
            )
        } else {
            // Server only (never sent to the browser): route modules, app/hooks.ts, app/commands, `*.server.ts`.
            let client_side = !matches!(
                name.as_str(),
                "+server.ts" | "+socket.ts" | "+page.ts" | "+layout.ts" | "+middleware.ts"
            ) && rel.as_path() != Path::new("hooks.ts")
                && !commands::inside(rel)
                && !name.ends_with(".server.ts");
            (
                compile_module(&source, &name, &server_opts),
                client_side.then(|| compile_module(&source, &name, &client_opts)),
            )
        };
        // The browser's code may not pull in the server's (secrets, the database).
        if client_out.is_some() {
            if let Some(spec) = env::server_import(&source, rel) {
                problems.push(problem(
                    &src_path,
                    format!("code that runs in the browser imports the server-only {spec} (secrets and the like would reach the browser). Pass the value from server code (load in +page.ts, …), or use import type for types only"),
                ));
            }
        }
        // `@wingfold/kit` in server code is the kit copied next to the app.
        let kit = format!("\"{}_wf/kit/core.js\"", "../".repeat(depth));
        // `<stem>.heavy.js` next to the client JS: the worker of its `$derived.heavy` values.
        if let Some(h) = client_out.as_ref().and_then(|o| o.heavy_file.as_ref()) {
            let file = out_rel.with_file_name(format!("{stem}.heavy.js"));
            if let Err(e) = outputs.claim(&file, rel) {
                problems.push(problem(&src_path, e));
            } else if let Err(e) = write(&client.join("app").join(&file), h) {
                problems.push(problem(&src_path, e));
            }
        }
        // `<stem>.wasm` next to the client JS: what the module fetches (`./<stem>.wasm`).
        if let Some(bytes) = client_out
            .as_ref()
            .and_then(|o| o.wasm_file(WasmLoad::Fetch))
        {
            let file = out_rel.with_file_name(format!("{stem}.wasm"));
            // (`to-do.wf` and `to_do.wf`: both `to_do.wasm`.)
            let written = outputs
                .claim(&file, rel)
                .and_then(|()| write_bytes(&client.join("app").join(&file), bytes));
            match written {
                Ok(()) => {
                    wasm_of.insert(
                        slash(&Path::new("app").join(&out_rel)),
                        format!("/_wf/{}", slash(&Path::new("app").join(&file))),
                    );
                }
                Err(e) => problems.push(problem(&src_path, e)),
            }
        }
        for (out, dir) in [
            (Some(server_out), &server.join("app")),
            (client_out, &client.join("app")),
        ] {
            let Some(out) = out else { continue };
            let hot = opts.dev_reload.is_some() && name.ends_with(".wf");
            let engine_names = out.engine_names_js();
            let runs = out.runs_js();
            match out.code.map(|c| prep.code(rel, c)).map(|c| {
                // Only the module specifiers are rewritten (imports, re-exports, `import("…")`):
                // the same text inside a string or a comment stays as it is.
                let on_server = dir.starts_with(&server);
                let c = npm::rewrite_specifiers(&c, |spec| {
                    if !on_server {
                        let from = slash(&Path::new("app").join(&out_rel));
                        let later = c.contains(&format!("import({spec:?})"));
                        if let Some(to) = client_module(&from, spec) {
                            let list = if later {
                                &mut client_later
                            } else {
                                &mut client_imports
                            };
                            list.entry(from).or_default().push(to);
                        }
                    }
                    // @wingfold/runtime/react, /vue, /table: copied next to the runtime when used.
                    if let Some(a) = ADAPTERS
                        .iter()
                        .find(|a| spec.strip_prefix("@wingfold/runtime/") == Some(a.0))
                    {
                        adapters.insert(a.0);
                        return Some(if on_server {
                            kit.replace("kit/core.js", &format!("runtime/{}.js", a.0))
                        } else {
                            format!("\"/_wf/runtime/{}.js\"", a.0)
                        });
                    }
                    match (spec, on_server) {
                        // `navigate` on the server: a stand-in (moving is the browser's).
                        ("@wingfold/kit", true) => Some(kit.clone()),
                        ("@wingfold/runtime/router", true) => {
                            Some(kit.replace("core.js", "router.js"))
                        }
                        // The router the page already runs (the same module, so the same state).
                        ("@wingfold/runtime/router", false) => {
                            Some("\"/_wf/runtime/index.js\"".to_string())
                        }
                        _ => None,
                    }
                });
                if !on_server && hot {
                    hot_module(&c, &engine_names, &runs)
                } else {
                    c
                }
            }) {
                Some(code) => {
                    if let Err(e) = write(&dir.join(&out_rel), &code) {
                        problems.push(problem(&src_path, e));
                    }
                }
                None => problems.push(Problem {
                    file: src_path.clone(),
                    source: source.clone(),
                    diagnostics: out.diagnostics,
                    message: None,
                }),
            }
        }

        if let Ok(in_routes) = src_path.strip_prefix(&routes_dir) {
            let dir = in_routes.parent().unwrap_or(Path::new(""));
            let entry = routes.entry(route_path(dir)).or_default();
            entry.dir = dir.to_path_buf();
            let built = slash(&Path::new("app").join(&out_rel));
            match name.as_str() {
                "+page.wf" => entry.page = Some(built),
                "+page.ts" => {
                    entry.load = Some(built);
                    entry.actions = exports_name(&source, "actions");
                    entry.prerender = prerender_flag(&source);
                }
                "+server.ts" => entry.server = Some(built),
                "+socket.ts" => entry.socket = Some(built),
                "+layout.wf" => entry.layout = Some(built),
                "+layout.ts" => {
                    entry.layout_load = Some(built);
                    entry.layout_prerender = prerender_flag(&source);
                }
                "+error.wf" => entry.error = Some(built),
                "+middleware.ts" => {
                    if !exports_name(&source, "handle") {
                        problems.push(problem(&src_path, "+middleware.ts must have `export function handle(ctx, next)` (or `export const handle = …`)".to_string()));
                    }
                    entry.middleware = Some(built);
                }
                _ => {}
            }
        }
    }
    if opts.rust {
        let mut rs = Vec::new();
        rust_route_files(&routes_dir, &mut rs);
        for p in rs {
            let dir = p
                .parent()
                .unwrap()
                .strip_prefix(&routes_dir)
                .unwrap()
                .to_path_buf();
            let entry = routes.entry(route_path(&dir)).or_default();
            entry.dir = dir;
            let source = std::fs::read_to_string(&p).unwrap_or_default();
            let marker = slash(p.strip_prefix(&opts.app).unwrap());
            match p.file_name().unwrap().to_str().unwrap() {
                "+page.rs" => {
                    entry.prerender = rust_prerender_flag(&source);
                    entry.load = Some(marker);
                    entry.actions = source.contains("pub mod actions");
                }
                "+layout.rs" => {
                    entry.layout_prerender = rust_prerender_flag(&source);
                    entry.layout_load = Some(marker);
                }
                "+socket.rs" => entry.socket = Some(marker),
                _ => entry.server = Some(marker),
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    // What a page's client modules fetch, preloaded with the HTML: the modules they import (and
    // those import), the parts of the runtime that all of these use, and their .wasm files.
    let preload_urls = |modules: &[&String]| -> Vec<String> {
        let mut seen: BTreeSet<&str> = modules.iter().map(|m| m.as_str()).collect();
        let mut todo: Vec<&str> = seen.iter().copied().collect();
        let mut parts: BTreeSet<&str> = BTreeSet::new();
        let mut nested: Vec<&str> = Vec::new();
        while let Some(m) = todo.pop() {
            for to in client_imports.get(m).into_iter().flatten() {
                match to.strip_prefix("runtime/") {
                    Some("engine.js") => parts.extend(["engine", "ops"]),
                    Some("engine-worker.js") => parts.extend(["engine", "engine-worker", "ops"]),
                    Some("heavy.js") => parts.extend(["heavy"]),
                    Some(_) => {}
                    None if seen.insert(to) => {
                        nested.push(to);
                        todo.push(to);
                    }
                    None => {}
                }
            }
        }
        let wasm = modules
            .iter()
            .map(|m| m.as_str())
            .chain(nested.iter().copied())
            .filter_map(|m| wasm_of.get(m).cloned());
        let nested = nested
            .iter()
            .filter(|m| m.ends_with(".js"))
            .map(|m| format!("/_wf/{m}"));
        parts
            .iter()
            .map(|p| format!("/_wf/runtime/{p}.js"))
            .chain(nested)
            .chain(wasm)
            .collect()
    };
    let preload =
        |modules: &[&String]| -> String { serde_json::to_string(&preload_urls(modules)).unwrap() };
    // Layouts by directory; a page's chain is its layouts, outermost first.
    let layouts: BTreeMap<PathBuf, &RouteFiles> = routes
        .values()
        .filter(|f| f.layout.is_some())
        .map(|f| (f.dir.clone(), f))
        .collect();
    let chain = |dir: &Path| -> Vec<(PathBuf, &RouteFiles)> {
        let mut dirs: Vec<PathBuf> = dir.ancestors().map(Path::to_path_buf).collect();
        dirs.reverse();
        dirs.into_iter()
            .filter_map(|d| layouts.get(&d).map(|f| (d, *f)))
            .collect()
    };
    // Error views: each +error.wf inside the layouts of its folder.
    // `$x(D0, "load")` reads an optional export of a +page.ts / +layout.ts. A file may leave
    // out any of them; written as `D0.load`, bundlers (esbuild in Wrangler, Vite) would warn
    // that the import is always undefined.
    let mut app = String::from("const $x = (m, k) => m[k];\n");
    let mut error_views: BTreeMap<PathBuf, String> = BTreeMap::new();
    // The same error views for the browser's router: their modules.
    let mut error_client: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut rust_errors: BTreeMap<PathBuf, serde_json::Value> = BTreeMap::new();
    for (k, f) in routes.values().filter(|f| f.error.is_some()).enumerate() {
        let e = f.error.as_ref().unwrap();
        let _ = writeln!(app, "import Err{k} from \"./{e}\";");
        let (mut comps, mut loads, mut titles, mut metas, mut client) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut links = Vec::new();
        let mut mods = Vec::new();
        let mut modules: Vec<&String> = Vec::new();
        for (j, (_, lf)) in chain(&f.dir).iter().enumerate() {
            let l = lf.layout.as_ref().unwrap();
            let _ = writeln!(app, "import E{k}L{j} from \"./{l}\";");
            comps.push(format!("E{k}L{j}"));
            client.push(format!("\"/_wf/{l}\""));
            modules.push(l);
            match &lf.layout_load {
                Some(d) => {
                    let _ = writeln!(app, "import * as E{k}D{j} from \"./{d}\";");
                    loads.push(format!("$x(E{k}D{j}, \"load\")"));
                    titles.push(format!("$x(E{k}D{j}, \"title\")"));
                    metas.push(format!("$x(E{k}D{j}, \"meta\")"));
                    links.push(format!("$x(E{k}D{j}, \"links\")"));
                    mods.push(format!("E{k}D{j}"));
                }
                None => {
                    loads.push("undefined".into());
                    titles.push("undefined".into());
                    metas.push("undefined".into());
                    links.push("undefined".into());
                    mods.push("undefined".into());
                }
            }
        }
        let client_layouts = client.join(", ");
        client.push(format!("\"/_wf/{e}\""));
        modules.push(e);
        let wasm = preload(&modules);
        rust_errors.insert(
            f.dir.clone(),
            serde_json::json!({
                "dir": slash(&f.dir),
                "page": rel_of.get(e).map(|r| slash(r)),
                "layouts": chain(&f.dir).iter().map(|(d, lf)| serde_json::json!({ "dir": slash(d), "component": rel_of.get(lf.layout.as_ref().unwrap()).map(|r| slash(r)) })).collect::<Vec<_>>(),
                "client": modules.iter().map(|m| format!("/_wf/{m}")).collect::<Vec<_>>(),
                "preload": preload_urls(&modules),
            }),
        );
        error_client.insert(
            f.dir.clone(),
            format!(
                "{{ layouts: [{client_layouts}], page: \"/_wf/{e}\"{} }}",
                if wasm == "[]" {
                    String::new()
                } else {
                    format!(", preload: {wasm}")
                }
            ),
        );
        error_views.insert(
            f.dir.clone(),
            format!(
                "{{ page: Err{k}, layouts: [{}], layoutLoads: [{}], layoutTitles: [{}], layoutMetas: [{}], layoutLinks: [{}], layoutMods: [{}], client: [{}], preload: {} }}",
                comps.join(", "),
                loads.join(", "),
                titles.join(", "),
                metas.join(", "),
                links.join(", "),
                mods.join(", "),
                client.join(", "),
                wasm
            ),
        );
    }
    let mut views = String::new();
    let error_names: BTreeMap<PathBuf, String> = error_views
        .iter()
        .enumerate()
        .map(|(k, (dir, v))| {
            let _ = writeln!(views, "const ERR{k} = {v};");
            (dir.clone(), format!("ERR{k}"))
        })
        .collect();
    let nearest_error = |dir: &Path| dir.ancestors().find_map(|d| error_names.get(d)).cloned();

    // CSS: per page, the components it shows (page, layouts, error pages, what they import) → its rules.
    let page_routes: Vec<(&String, &RouteFiles)> = routes
        .iter()
        .filter(|(_, f)| f.page.is_some() && f.server.is_none())
        .collect();
    // What a source file imports, by its built client module.
    let built_of: BTreeMap<&Path, &str> = rel_of
        .iter()
        .map(|(b, r)| (r.as_path(), b.as_str()))
        .collect();
    let imports = |rel: &Path| -> Vec<PathBuf> {
        let Some(b) = built_of.get(rel) else {
            return vec![];
        };
        [&client_imports, &client_later]
            .iter()
            .filter_map(|m| m.get(*b))
            .flatten()
            .filter_map(|to| rel_of.get(to).cloned())
            .collect()
    };
    let mut usage_classes = Vec::new();
    let mut usage_ids = Vec::new();
    for (_, f) in &page_routes {
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut add = |b: &String| {
            if let Some(r) = rel_of.get(b) {
                roots.push(r.clone());
            }
        };
        add(f.page.as_ref().unwrap());
        for (_, lf) in chain(&f.dir) {
            add(lf.layout.as_ref().unwrap());
        }
        for d in f.dir.ancestors() {
            if let Some(e) = routes
                .values()
                .find(|r| r.dir == d)
                .and_then(|r| r.error.as_ref())
            {
                add(e);
            }
        }
        let (c, i) = prep.usage(&prep.reach(&roots, &imports));
        usage_classes.push(c);
        usage_ids.push(i);
    }
    // Pages without routes of their own (the 404 page): everything the app's components use.
    let all_css = prep.all_css();
    let mut page_css: BTreeMap<String, (Option<String>, Vec<String>)> = BTreeMap::new();
    let mut shared_url = None;
    let mut css_report = None;
    if !all_css.trim().is_empty() && !page_routes.is_empty() {
        let out = wingfold_css::optimize(
            &all_css,
            &usage_classes,
            &usage_ids,
            &prep.css_renames(),
            &css_cfg.opts,
        )
        .map_err(|e| vec![problem(&opts.app, format!("CSS: {e}"))])?;
        if !out.shared.is_empty() {
            write(&client.join("css/app.css"), &out.shared)
                .map_err(|e| vec![problem(&opts.app, e)])?;
            shared_url = Some("/_wf/css/app.css".to_string());
        }
        for (k, ((path, _), pc)) in page_routes.iter().zip(out.pages).enumerate() {
            let mut urls: Vec<String> = shared_url.iter().cloned().collect();
            if !pc.own.is_empty() {
                write(&client.join(format!("css/p{k}.css")), &pc.own)
                    .map_err(|e| vec![problem(&opts.app, e)])?;
                urls.push(format!("/_wf/css/p{k}.css"));
            }
            page_css.insert((*path).clone(), (pc.inline, urls));
        }
        css_report = Some((
            out.before,
            out.after,
            prep.renames.len() + prep.scopes.len(),
        ));
    }

    // The optimized images, from the cache.
    for o in &imgs.outputs {
        let to = client.join(&o.rel);
        std::fs::create_dir_all(to.parent().unwrap())
            .map_err(|e| vec![problem(&opts.out, e.to_string())])?;
        std::fs::copy(&o.file, &to).map_err(|e| vec![problem(&o.file, e.to_string())])?;
    }

    // app/wf.json "csrf": false (form posts from anywhere) or { "allow": [origins] }; on by default.
    let csrf_field =
        csrf_setting(&opts.app).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
    // app/wf.json "proxy": prefixes the app sends on to another server.
    let (proxy_field, proxy_env) =
        proxy_setting(&opts.app).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
    // app/wf.json "openapi": true or { path, docs, title, version, description, servers }.
    let openapi_cfg = openapi_setting(&opts.app, &opts.title, opts.dev_reload.is_some())
        .map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;

    // The app: routes, matcher and settings.
    let mut list = Vec::new();
    let mut client_list = Vec::new();
    let mut paths = Vec::new();
    let mut any_prerender = false;
    // +middleware.ts: imported once each; a route gets those of its folder and the folders above, outermost first.
    let mut mw_names: BTreeMap<PathBuf, String> = BTreeMap::new();
    // `wingfold kit dev`: the files behind each step, for the server's timeline (trace.ts).
    let mut mw_files: BTreeMap<PathBuf, String> = BTreeMap::new();
    // The source file of a server module: `app/routes/+layout.data.js` → `app/routes/+layout.ts`.
    let ts_name = |js: &str| {
        js.strip_suffix(".data.js")
            .or_else(|| js.strip_suffix(".js"))
            .map(|b| format!("{b}.ts"))
            .unwrap_or_else(|| js.to_string())
    };
    for (k, f) in routes
        .values()
        .filter(|f| f.middleware.is_some())
        .enumerate()
    {
        let _ = writeln!(
            app,
            "import * as MW{k} from \"./{}\";",
            f.middleware.as_ref().unwrap()
        );
        mw_names.insert(f.dir.clone(), format!("MW{k}.handle"));
        mw_files.insert(f.dir.clone(), ts_name(f.middleware.as_ref().unwrap()));
    }
    let rust_error_index: BTreeMap<PathBuf, usize> = rust_errors
        .keys()
        .enumerate()
        .map(|(k, d)| (d.clone(), k))
        .collect();
    let mut rust_routes: Vec<serde_json::Value> = Vec::new();
    for (i, (path, f)) in routes
        .iter()
        .filter(|(_, f)| f.page.is_some() || f.server.is_some() || f.socket.is_some())
        .enumerate()
    {
        if opts.rust {
            let ls = chain(&f.dir);
            let mut modules: Vec<&String> = ls
                .iter()
                .map(|(_, lf)| lf.layout.as_ref().unwrap())
                .collect();
            if let Some(p) = &f.page {
                modules.push(p);
            }
            rust_routes.push(serde_json::json!({
                "path": path,
                "dir": slash(&f.dir),
                "server": f.server.is_some(),
                "socket": f.socket.is_some(),
                "page": f.page.as_ref().and_then(|p| rel_of.get(p)).map(|r| slash(r)),
                "layouts": ls.iter().map(|(d, lf)| serde_json::json!({ "dir": slash(d), "component": rel_of.get(lf.layout.as_ref().unwrap()).map(|r| slash(r)) })).collect::<Vec<_>>(),
                "css": page_css.get(path).map(|(inline, files)| serde_json::json!({ "inline": inline, "files": files })),
                "client": modules.iter().map(|m| format!("/_wf/{m}")).collect::<Vec<_>>(),
                "preload": preload_urls(&modules),
                "error": f.dir.ancestors().find_map(|d| rust_error_index.get(d)),
            }));
        }
        let mut fields = vec![format!("path: {}", serde_json::to_string(path).unwrap())];
        let mut mw: Vec<&String> = f.dir.ancestors().filter_map(|d| mw_names.get(d)).collect();
        mw.reverse();
        if !mw.is_empty() {
            fields.push(format!(
                "mw: [{}]",
                mw.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ));
            if opts.dev_reload.is_some() {
                let mut files: Vec<&String> =
                    f.dir.ancestors().filter_map(|d| mw_files.get(d)).collect();
                files.reverse();
                fields.push(format!(
                    "mwFiles: {}",
                    serde_json::to_string(&files).unwrap()
                ));
            }
        }
        if let Some(s) = &f.socket {
            let _ = writeln!(app, "import W{i} from \"./{s}\";");
            fields.push(format!("socket: W{i}"));
        }
        if let Some(s) = &f.server {
            let _ = writeln!(app, "import * as A{i} from \"./{s}\";");
            fields.push(format!("api: A{i}"));
            client_list.push("  {}".to_string());
        } else if f.page.is_none() {
            // Only a WebSocket here.
            client_list.push("  {}".to_string());
        } else if let Some(page) = &f.page {
            let _ = writeln!(app, "import P{i} from \"./{page}\";");
            fields.push(format!("page: P{i}"));
            if let Some((inline, urls)) = page_css.get(path) {
                fields.push(format!(
                    "css: {{ inline: {}, files: {} }}",
                    serde_json::to_string(inline).unwrap(),
                    serde_json::to_string(urls).unwrap()
                ));
            }
            let ls = chain(&f.dir);
            let mut trace_layouts: Vec<String> = Vec::new();
            let mut any_load = f.load.is_some();
            let mut client_layouts = Vec::new();
            let mut modules: Vec<&String> = Vec::new();
            if !ls.is_empty() {
                let mut comps = Vec::new();
                let mut loads = Vec::new();
                let mut titles = Vec::new();
                let mut metas = Vec::new();
                let mut links = Vec::new();
                let mut mods = Vec::new();
                for (j, (_, lf)) in ls.iter().enumerate() {
                    let l = lf.layout.as_ref().unwrap();
                    let _ = writeln!(app, "import L{i}_{j} from \"./{l}\";");
                    comps.push(format!("L{i}_{j}"));
                    client_layouts.push(format!("\"/_wf/{l}\""));
                    modules.push(l);
                    match &lf.layout_load {
                        Some(d) => {
                            trace_layouts.push(ts_name(d));
                            let _ = writeln!(app, "import * as D{i}_{j} from \"./{d}\";");
                            loads.push(format!("$x(D{i}_{j}, \"load\")"));
                            titles.push(format!("$x(D{i}_{j}, \"title\")"));
                            metas.push(format!("$x(D{i}_{j}, \"meta\")"));
                            links.push(format!("$x(D{i}_{j}, \"links\")"));
                            mods.push(format!("D{i}_{j}"));
                            any_load = true;
                        }
                        None => {
                            trace_layouts.push(String::new());
                            loads.push("undefined".into());
                            titles.push("undefined".into());
                            metas.push("undefined".into());
                            links.push("undefined".into());
                            mods.push("undefined".into());
                        }
                    }
                }
                fields.push(format!("layouts: [{}]", comps.join(", ")));
                fields.push(format!("layoutLoads: [{}]", loads.join(", ")));
                fields.push(format!("layoutTitles: [{}]", titles.join(", ")));
                fields.push(format!("layoutMetas: [{}]", metas.join(", ")));
                fields.push(format!("layoutLinks: [{}]", links.join(", ")));
                fields.push(format!("layoutMods: [{}]", mods.join(", ")));
            }
            if let Some(l) = &f.load {
                let _ = writeln!(app, "import * as D{i} from \"./{l}\";");
                fields.push(format!("load: $x(D{i}, \"load\")"));
                fields.push(format!("title: $x(D{i}, \"title\")"));
                fields.push(format!("meta: $x(D{i}, \"meta\")"));
                fields.push(format!("links: $x(D{i}, \"links\")"));
                fields.push(format!("mod: D{i}"));
                fields.push(format!("actions: $x(D{i}, \"actions\")"));
            }
            if opts.dev_reload.is_some() {
                fields.push(format!(
                    "files: {}",
                    serde_json::json!({ "layouts": trace_layouts, "load": f.load.as_deref().map(ts_name) })
                ));
            }
            if let Some(e) = nearest_error(&f.dir) {
                fields.push(format!("error: {e}"));
            }
            let prerender = f
                .prerender
                .or_else(|| ls.iter().rev().find_map(|(_, lf)| lf.layout_prerender))
                .unwrap_or(false);
            if prerender {
                fields.push("prerender: true".into());
                if f.load.is_some() {
                    fields.push(format!("entries: $x(D{i}, \"entries\")"));
                }
                any_prerender = true;
            }
            let mut client_modules = client_layouts.clone();
            client_modules.push(format!("\"/_wf/{page}\""));
            modules.push(page);
            let wasm = preload(&modules);
            fields.push(format!("client: [{}]", client_modules.join(", ")));
            fields.push(format!("preload: {wasm}"));
            let err = f
                .dir
                .ancestors()
                .find_map(|d| error_client.get(d))
                .map(|e| format!(", error: {e}"))
                .unwrap_or_default();
            client_list.push(format!(
                "  {{ layouts: [{}], page: \"/_wf/{page}\", load: {any_load}{}{}{}{}{err} }}",
                client_layouts.join(", "),
                page_css
                    .get(path)
                    .filter(|(_, u)| !u.is_empty())
                    .map(|(_, u)| format!(", css: {}", serde_json::to_string(u).unwrap()))
                    .unwrap_or_default(),
                if f.actions { ", actions: true" } else { "" },
                if prerender { ", prerender: true" } else { "" },
                if wasm == "[]" {
                    String::new()
                } else {
                    format!(", preload: {wasm}")
                }
            ));
        }
        list.push(format!("  {{ {} }}", fields.join(", ")));
        paths.push(path.clone());
    }
    // app/wf.json "openapi": the document of the endpoints (and Swagger UI), as routes of their own.
    if let Some(cfg) = &openapi_cfg {
        let _ = writeln!(app, "import {{ openapi, openapiDocs }} from \"./_wf/kit/openapi.js\";\nconst OPENAPI = {cfg};");
        let mut add = |path: &str, handler: &str| -> Result<(), Vec<Problem>> {
            if paths.iter().any(|p| p == path) {
                return Err(vec![problem(
                    &opts.app.join("wf.json"),
                    format!("openapi: {path} is already a route (choose another path)"),
                )]);
            }
            list.push(format!(
                "  {{ path: {}, api: {{ GET: () => {handler} }} }}",
                serde_json::to_string(path).unwrap()
            ));
            client_list.push("  {}".into());
            paths.push(path.to_string());
            Ok(())
        };
        add(cfg["path"].as_str().unwrap(), "openapi(routes, OPENAPI)")?;
        if let Some(docs) = cfg["docs"].as_str() {
            add(docs, "openapiDocs(OPENAPI)")?;
        }
    }
    // app/hooks.ts: `handle` around every request.
    let hooks = opts.app.join("hooks.ts").is_file();
    if hooks {
        let _ = writeln!(app, "import * as Hooks from \"./app/hooks.js\";");
    }
    if proxy_env {
        let _ = writeln!(
            app,
            "import {{ env as __wf_env }} from \"./app/$env.server.js\";"
        );
    }
    let _ = write!(
        app,
        "\n{views}\nconst routes = [\n{}\n];\n\n{}",
        list.join(",\n"),
        matcher(&paths)
    );
    let _ = writeln!(
        app,
        "\n// `assets` is read by the Node and Bun adapters only (Workers serve them as static assets).\nexport default {{ routes, match, get assets() {{ return new URL(\"../client/_wf/\", import.meta.url).href; }}, get files() {{ return new URL(\"../client/\", import.meta.url).href; }}, runtime: \"/_wf/runtime/index.js\", routesModule: \"/_wf/routes.js\", ops: \"/_wf/runtime/ops.js\", title: {}{}{} }};",
        serde_json::to_string(&opts.title).unwrap(),
        opts.dev_reload.as_ref().map(|u| format!(", dev: {}", serde_json::to_string(u).unwrap())).unwrap_or_default()
            + if hooks { ", handle: Hooks.handle" } else { "" }
            + &csrf_field
            + &proxy_field
            + &i18n_cfg.as_ref().map(i18n::field).unwrap_or_default()
            // Error pages and the 404 page: the shared CSS.
            + &shared_url.as_ref().map(|u| format!(", css: {{ inline: null, files: [{}] }}", serde_json::to_string(u).unwrap())).unwrap_or_default(),
        error_names.get(Path::new("")).map(|e| format!(", notFound: {e}")).unwrap_or_default()
    );
    // The runtimes the app runs on: an entry (and an adapter) for each.
    let runtimes: Vec<String> = match &opts.runtimes {
        Some(r) => {
            check_runtimes(r).map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
            r.clone()
        }
        None => runtimes_setting(&opts.app)
            .map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?
            .unwrap_or_else(|| RUNTIMES.iter().map(|r| r.to_string()).collect()),
    };
    let wanted = |name: &str| runtimes.iter().any(|r| r == name);
    let scheduled = command_list.iter().any(|c| c.schedule.is_some());
    let workers_entry = if scheduled {
        let crons = commands::worker_crons(&command_list, &timezone)
            .map_err(|e| vec![problem(&opts.app.join("wf.json"), e)])?;
        commands::workers_entry(&crons)
    } else {
        "import { handler } from \"./_wf/kit/workers.js\";\nimport app from \"./app.js\";\n\nexport default handler(app);\n".to_string()
    };
    let entries = [
        (
            "node.js",
            "import { readFileSync } from \"node:fs\";\nimport { serve } from \"./_wf/kit/node.js\";\nimport app from \"./app.js\";\n\nconst port = Number(process.env.PORT ?? 3000);\n// TLS_KEY and TLS_CERT (PEM files): HTTP/2, where browsers use 103 Early Hints.\nconst tls = process.env.TLS_KEY && process.env.TLS_CERT ? { key: readFileSync(process.env.TLS_KEY), cert: readFileSync(process.env.TLS_CERT) } : undefined;\nserve(app, { port, tls });\nconsole.log(`${tls ? \"https\" : \"http\"}://localhost:${port}`);\n",
        ),
        (
            "bun.js",
            "import { serve } from \"./_wf/kit/bun.js\";\nimport app from \"./app.js\";\n\nconst server = serve(app, { port: Number(process.env.PORT ?? 3000) });\nconsole.log(`http://localhost:${server.port}`);\n",
        ),
        ("workers.js", workers_entry.as_str()),
        (
            "deno.js",
            "import { serve } from \"./_wf/kit/deno.js\";\nimport app from \"./app.js\";\n\nserve(app, { port: Number(Deno.env.get(\"PORT\") ?? 3000), onListen: ({ port }) => console.log(`http://localhost:${port}`) });\n",
        ),
    ];
    let client_routes = format!(
        "// Generated by wingfold kit build: the server's routes, for navigation in the browser.\nexport const title = {};\nexport const routes = [\n{}\n];\n\n{}export {{ match }};\n",
        serde_json::to_string(&opts.title).unwrap(),
        client_list.join(",\n"),
        matcher(&paths)
    );
    let support = (|| -> Result<(), String> {
        // Without `wingfold kit dev`, nothing listens to what the runtime tells development tools.
        let part = |ts: &str| {
            if opts.dev_reload.is_some() {
                ts.to_string()
            } else {
                without_dev_hooks(ts)
            }
        };
        // The client side first: every client file gets its content-hashed name.
        write(&client.join("routes.js"), &client_routes)?;
        write(
            &client.join("runtime/index.js"),
            &strip(&part(&client_runtime()), "index.ts", &[])?,
        )?;
        // Parts of the runtime, fetched by pages whose components use them.
        write(
            &client.join("runtime/engine.js"),
            &strip(
                &part(RUNTIME_ENGINE),
                "engine.ts",
                &[
                    ("./index.ts", "./index.js"),
                    ("./ops.ts", "./ops.js"),
                    ("./blocks.ts", "./blocks.js"),
                ],
            )?,
        )?;
        write(
            &client.join("runtime/engine-worker.js"),
            &strip(
                &part(RUNTIME_ENGINE_WORKER),
                "engine-worker.ts",
                &[
                    ("./index.ts", "./index.js"),
                    ("./engine.ts", "./engine.js"),
                    ("./ops.ts", "./ops.js"),
                    ("./worker-main.ts", "./worker-main.js"),
                ],
            )?,
        )?;
        write(
            &client.join("runtime/heavy.js"),
            &strip(RUNTIME_HEAVY, "heavy.ts", &[("./index.ts", "./index.js")])?,
        )?;
        // The Worker of `<script worker>` components (engine-worker.js starts it as ./worker.js).
        write(
            &client.join("runtime/worker-main.js"),
            &strip(RUNTIME_WORKER_MAIN, "worker-main.ts", &[])?,
        )?;
        write(
            &client.join("runtime/worker.js"),
            &strip(
                RUNTIME_WORKER,
                "worker.ts",
                &[("./worker-main.ts", "./worker-main.js")],
            )?,
        )?;
        write(
            &client.join("runtime/ops.js"),
            &strip(RUNTIME_OPS, "ops.ts", &[])?,
        )?;
        write(
            &client.join("runtime/blocks.js"),
            &strip(RUNTIME_BLOCKS, "blocks.ts", &[("./ops.ts", "./ops.js")])?,
        )?;
        write(&client.join("runtime/bytemod-core.js"), RUNTIME_BYTEMOD)?;
        if opts.dev_reload.is_some() {
            write(
                &client.join("runtime/hot.js"),
                &strip(
                    RUNTIME_HOT,
                    "hot.ts",
                    &[("./index.ts", "./index.js"), ("./engine.ts", "./engine.js")],
                )?,
            )?;
            write(
                &client.join("runtime/hmr.js"),
                &strip(
                    RUNTIME_HMR,
                    "hmr.ts",
                    &[
                        ("./hot.ts", "./hot.js"),
                        ("./router.ts", "./index.js"),
                        ("./devtools.ts", "./devtools.js"),
                    ],
                )?,
            )?;
            // The debug panel (hmr.js starts it).
            write(
                &client.join("runtime/devtools.js"),
                &strip(
                    RUNTIME_DEVTOOLS,
                    "devtools.ts",
                    &[
                        ("./index.ts", "./index.js"),
                        ("./engine.ts", "./engine.js"),
                        ("./blocks.ts", "./blocks.js"),
                        ("./ops.ts", "./ops.js"),
                        ("./dev-hooks.ts", "./index.js"),
                    ],
                )?,
            )?;
        }
        for a in ADAPTERS.iter().filter(|a| adapters.contains(a.0)) {
            let code = strip(a.1, &format!("{}.ts", a.0), &[])?;
            write(&client.join(format!("runtime/{}.js", a.0)), &code)?;
            write(&server.join(format!("_wf/runtime/{}.js", a.0)), &code)?;
        }
        // npm packages the browser's modules import: copied to /_wf/npm (npm.rs).
        npm::vendor(&client, &opts.app, opts.dev_reload.is_some())?;
        if opts.minify {
            // (With the plain names of tests and tools, the runtime is whole: they may use all of it.)
            if opts.dev_reload.is_none() && opts.hash {
                shake_runtime(&client)?;
            }
            minify_dir(&client)?;
        }
        // `wingfold kit dev`: the names stay (an edit is fetched under the same name, hmr.js).
        let names = if opts.dev_reload.is_some() || !opts.hash {
            BTreeMap::new()
        } else {
            hash::hash_client(&client)?
        };
        // The server refers to them by their new names (module lists, preloads, the start script).
        let mut app = app.clone();
        for (old, new) in &names {
            app = app.replace(&format!("\"{old}\""), &format!("\"{new}\""));
        }
        write(&server.join("app.js"), &app)?;
        if opts.rust {
            let manifest = serde_json::json!({
                "title": opts.title,
                "runtime": "/_wf/runtime/index.js",
                "routes_module": "/_wf/routes.js",
                "dev": opts.dev_reload,
                "css": shared_url.as_ref().map(|u| serde_json::json!({ "inline": null, "files": [u] })),
                "not_found": rust_error_index.get(Path::new("")),
                "errors": rust_errors.values().collect::<Vec<_>>(),
                "routes": rust_routes,
                "components": rust_components,
            });
            let mut text = serde_json::to_string_pretty(&manifest).unwrap();
            for (old, new) in &names {
                text = text.replace(&format!("\"{old}\""), &format!("\"{new}\""));
            }
            write(&opts.out.join("rust.json"), &text)?;
        }
        // The server files are ES modules: said once here, so Node does not parse them twice to find out.
        write(&server.join("package.json"), "{ \"type\": \"module\" }\n")?;
        // For tools and tests: which file a source module became.
        write(
            &opts.out.join("manifest.json"),
            &serde_json::to_string_pretty(&names).unwrap(),
        )?;
        // Cloudflare Workers Static Assets: the hashed files never change.
        write(
            &opts.out.join("client/_headers"),
            "/_wf/*\n  Cache-Control: public, max-age=31536000, immutable\n",
        )?;
        for (name, text) in entries {
            if wanted(name.trim_end_matches(".js")) {
                write(&server.join(name), text)?;
            }
        }
        // app/commands: their list, and what runs them (a Worker has no command line).
        let command_line =
            !command_list.is_empty() && ["node", "bun", "deno"].map(wanted).contains(&true);
        if !command_list.is_empty() {
            write(
                &server.join("commands.js"),
                &commands::table(&command_list, &timezone),
            )?;
        }
        if command_line {
            write(&server.join("run.js"), commands::RUN_ENTRY)?;
            if scheduled {
                write(&server.join("cron.js"), commands::CRON_ENTRY)?;
            }
        }
        write(
            &server.join("_wf/kit/router.js"),
            "// `@wingfold/runtime/router` in server code: moving between pages is the browser's.\nexport function navigate() {\n  throw new Error(\"navigate() is for the browser (on the server, use redirect())\");\n}\nexport const refresh = navigate;\n",
        )?;
        write(
            &server.join("_wf/server.js"),
            &strip(RUNTIME_SERVER, "server.ts", &[])?,
        )?;
        write(
            &server.join("_wf/kit/core.js"),
            &strip(
                KIT_CORE,
                "core.ts",
                &[
                    ("@wingfold/runtime/server", "../server.js"),
                    ("./validate.ts", "./validate.js"),
                    ("./endpoint.ts", "./endpoint.js"),
                    ("./middleware.ts", "./middleware.js"),
                    ("./socket.ts", "./socket.js"),
                    ("./command.ts", "./command.js"),
                    ("./cache.ts", "./cache.js"),
                    ("./session.ts", "./session.js"),
                    ("./env.ts", "./env.js"),
                    ("./trace.ts", "./trace.js"),
                ],
            )?,
        )?;
        for (src, name) in [
            (KIT_BUN, "bun"),
            (KIT_NODE, "node"),
            (KIT_WORKERS, "workers"),
            (KIT_FETCH, "fetch"),
            (KIT_DENO, "deno"),
            (KIT_PRERENDER, "prerender"),
            (KIT_VALIDATE, "validate"),
            (KIT_ENDPOINT, "endpoint"),
            (KIT_MIDDLEWARE, "middleware"),
            (KIT_OPENAPI, "openapi"),
            (KIT_SOCKET, "socket"),
            (KIT_CACHE, "cache"),
            (KIT_SESSION, "session"),
            (KIT_ENV, "env"),
            (KIT_TRACE, "trace"),
            (KIT_COMMAND, "command"),
            (KIT_COMMANDS, "commands"),
            (KIT_RUN, "run"),
            (KIT_SCHEDULE, "schedule"),
            (KIT_CRON, "cron"),
        ] {
            let used = match name {
                "commands" => !command_list.is_empty(),
                "run" => command_line,
                "schedule" => scheduled,
                "cron" => command_line && scheduled,
                _ => !RUNTIMES.contains(&name) || wanted(name),
            };
            if !used {
                continue;
            }
            write(
                &server.join(format!("_wf/kit/{name}.js")),
                &strip(
                    src,
                    &format!("{name}.ts"),
                    &[
                        ("./core.ts", "./core.js"),
                        ("./validate.ts", "./validate.js"),
                        ("./endpoint.ts", "./endpoint.js"),
                        ("./middleware.ts", "./middleware.js"),
                        ("./socket.ts", "./socket.js"),
                        ("./fetch.ts", "./fetch.js"),
                        ("./command.ts", "./command.js"),
                        ("./commands.ts", "./commands.js"),
                        ("./schedule.ts", "./schedule.js"),
                    ],
                )?,
            )?;
        }
        Ok(())
    })();
    if let Err(e) = support {
        return Err(vec![problem(&opts.out, e)]);
    }
    if opts.for_command {
        local_bindings(&server, &files).map_err(|e| vec![problem(&opts.out, e)])?;
    }
    // app/static: served at its own path.
    let static_dir = opts.app.join("static");
    if static_dir.is_dir() {
        if let Err(e) = copy_dir(&static_dir, &opts.out.join("client")) {
            return Err(vec![problem(&static_dir, e)]);
        }
    }
    // A Rust server renders them itself (when it starts, and `--prerender <dir>`).
    let prerendered = if any_prerender && !opts.rust && !opts.for_command {
        run_prerender(&server).map_err(|e| vec![problem(&opts.out, e)])?
    } else {
        Vec::new()
    };
    let client_bytes = if opts.compress {
        compress_dir(&opts.out.join("client")).map_err(|e| vec![problem(&opts.out, e)])?
    } else {
        (0, 0)
    };
    // Workers Static Assets: Cloudflare compresses by itself; the .br / .gz copies stay out of the upload.
    // Workers' static assets cannot pick a file by `Accept`: the WebP only.
    write(
        &opts.out.join("client/.assetsignore"),
        "*.br\n*.gz\n*.avif\n",
    )
    .map_err(|e| vec![problem(&opts.out, e)])?;
    Ok(Report {
        commands: command_list,
        timezone,
        routes: paths,
        files: files.len(),
        prerendered,
        client_bytes,
        css: css_report,
        images: (imgs.count > 0).then_some((imgs.count, imgs.before, imgs.after)),
    })
}

/// `+page.rs`, `+layout.rs`, `+server.rs` under routes/.
fn rust_route_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rust_route_files(&p, out);
        } else if matches!(
            p.file_name().and_then(|n| n.to_str()),
            Some("+page.rs" | "+layout.rs" | "+server.rs" | "+socket.rs")
        ) {
            out.push(p);
        }
    }
}

/// `export const prerender = true` / `false` in a +page.ts or +layout.ts.
/// `pub const PRERENDER: bool = true;` in a +page.rs / +layout.rs.
fn rust_prerender_flag(source: &str) -> Option<bool> {
    let words: Vec<&str> = source
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(4)
        .find(|w| {
            w[0] == "const"
                && w[1] == "PRERENDER"
                && w[2] == "bool"
                && matches!(w[3], "true" | "false")
        })
        .map(|w| w[3] == "true")
}

fn prerender_flag(source: &str) -> Option<bool> {
    let words: Vec<&str> = source
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(4)
        .find(|w| {
            w[0] == "export"
                && matches!(w[1], "const" | "let")
                && w[2] == "prerender"
                && matches!(w[3], "true" | "false")
        })
        .map(|w| w[3] == "true")
}

/// `wingfold kit run`: `cloudflare:workers`, which only a Worker has, becomes `_wf/kit/bindings.js`.
fn local_bindings(server: &Path, files: &[PathBuf]) -> Result<(), String> {
    let mut used = false;
    for rel in files {
        let rel = Path::new("app").join(js_name(rel));
        let path = server.join(&rel);
        let Ok(code) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !deploy::imports(&code).contains(&"cloudflare:workers") {
            continue;
        }
        used = true;
        let to = format!(
            "{}_wf/kit/bindings.js",
            "../".repeat(rel.components().count() - 1)
        );
        write(
            &path,
            &code
                .replace("\"cloudflare:workers\"", &format!("\"{to}\""))
                .replace("'cloudflare:workers'", &format!("'{to}'")),
        )?;
    }
    if used {
        write(
            &server.join("_wf/kit/bindings.js"),
            &strip(KIT_BINDINGS, "bindings.ts", &[])?,
        )?;
    }
    Ok(())
}

/// The runtime's source without its calls of the hooks of `hot` (index.ts), which only development
/// tools set: `hot.write?.(s);` and the like, a line each. (`withoutDevHooks` of @wingfold/vite does the same.)
fn without_dev_hooks(ts: &str) -> String {
    let hook = |l: &str| {
        let l = l.trim();
        // `if (hot.engineRan) …;`
        if l.starts_with("if (hot.") {
            return l.ends_with(';');
        }
        let call = l.strip_prefix("if (o) ").unwrap_or(l);
        call.strip_prefix("hot.")
            .and_then(|c| c.split_once("?.("))
            .is_some_and(|(name, _)| name.chars().all(char::is_alphanumeric))
            && call.ends_with(");")
    };
    ts.lines()
        .filter(|l| !hook(l))
        .map(|l| match l.trim() {
            "const live = hot.live?.();" => {
                "  const live = undefined as Set<() => void> | undefined;"
            }
            _ => l,
        })
        .fold(String::with_capacity(ts.len()), |out, l| out + l + "\n")
}

/// Leaves in runtime/index.js only what the app's modules import from it.
///
/// Parts of the runtime no module leads to (engine.js without a component that has an engine, …) are
/// removed: they import what may be gone.
fn shake_runtime(client: &Path) -> Result<(), String> {
    const ALWAYS: [&str; 2] = ["index.js", "ops.js"];
    let mut files = Vec::new();
    js_files(client, &mut files)?;
    let runtime = client.join("runtime");
    let (mut parts, mut texts): (Vec<_>, Vec<_>) = files
        .into_iter()
        .partition(|(p, _)| p.parent() == Some(&runtime));
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    let is_runtime = |spec: &str| spec == "./index.js" || spec.ends_with("/runtime/index.js");
    // The parts something refers to, until there are no more.
    loop {
        let (more, rest): (Vec<_>, Vec<_>) = parts.into_iter().partition(|(p, _)| {
            let n = name(p);
            n != "index.js"
                && (ALWAYS.contains(&n.as_str())
                    || texts.iter().any(|(from, text)| {
                        text.contains(&format!("runtime/{n}"))
                            || (from.parent() == Some(&runtime) && text.contains(&format!("./{n}")))
                    }))
        });
        parts = rest;
        if more.is_empty() {
            break;
        }
        texts.extend(more);
    }
    // The page's own script calls `start` (core.ts, wingfold_server).
    let mut used: BTreeSet<String> = ["start".to_string()].into();
    for (path, text) in &texts {
        // (`./index.js` of another folder is another file.)
        let in_runtime = path.parent() == Some(&runtime);
        let of = |spec: &str| is_runtime(spec) && (in_runtime || spec != "./index.js");
        match wingfold_js::imported_names(text, &of) {
            Some(names) => used.extend(names),
            None => return Ok(()),
        }
    }
    for (path, text) in parts {
        if name(&path) == "index.js" {
            let js = wingfold_js::keep_exports(&text, &used)?;
            std::fs::write(&path, js).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// The .js files under `dir`, with their text.
fn js_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.is_dir() {
            js_files(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "js") {
            let js = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            out.push((p, js));
        }
    }
    Ok(())
}

/// Every .js file under `dir`, minified in place.
fn minify_dir(dir: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.is_dir() {
            minify_dir(&p)?;
        } else if p.extension().is_some_and(|x| x == "js") {
            let js = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let out = wingfold_js::minify(&js, &p.display().to_string())?;
            std::fs::write(&p, out).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        let name = p.file_name().unwrap();
        if name.to_string_lossy() == "_wf" {
            return Err(format!("{}: _wf is a name Wingfold uses", p.display()));
        }
        let dest = to.join(name);
        if p.is_dir() {
            std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
            copy_dir(&p, &dest)?;
        } else {
            std::fs::copy(&p, &dest).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(())
}

/// Runs dist/server/_wf/kit/prerender.js with Node (else Bun): the pages it wrote, with their sizes.
fn run_prerender(server: &Path) -> Result<Vec<(String, usize)>, String> {
    let script = server.join("_wf/kit/prerender.js");
    let mut tried = Vec::new();
    let runtimes = match std::env::var("WF_JS") {
        Ok(js) => vec![js],
        Err(_) => vec!["node".to_string(), "bun".to_string()],
    };
    for js in runtimes {
        match std::process::Command::new(&js).arg(&script).output() {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if !out.status.success() {
                    return Err(format!(
                        "prerendering failed:\n{}{}",
                        String::from_utf8_lossy(&out.stderr),
                        stdout
                    ));
                }
                return Ok(stdout
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(p, n)| (p.to_string(), n.parse().unwrap_or(0)))
                    .collect());
            }
            Err(e) => tried.push(format!("{js}: {e}")),
        }
    }
    Err(format!(
        "prerendering needs Node.js or Bun (WF_JS can name one): {}",
        tried.join(", ")
    ))
}

const COMPRESSIBLE: &[&str] = &[
    "js", "css", "html", "json", "svg", "wasm", "txt", "xml", "map",
];

/// `.br` (brotli, best) and `.gz` (gzip, best) next to every text file worth it.
/// Returns the bytes of the client files before and after brotli.
fn compress_dir(dir: &Path) -> Result<(usize, usize), String> {
    use std::io::Write as _;
    let mut total = (0, 0);
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.is_dir() {
            let (a, b) = compress_dir(&p)?;
            total.0 += a;
            total.1 += b;
            continue;
        }
        if !p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| COMPRESSIBLE.contains(&x))
        {
            continue;
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let mut br = Vec::new();
        {
            let mut w = brotli::CompressorWriter::new(&mut br, 4096, 11, 22);
            w.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&bytes).map_err(|e| e.to_string())?;
        let gz = gz.finish().map_err(|e| e.to_string())?;
        total.0 += bytes.len();
        // Small files gain nothing (and cost a request header): kept as they are.
        if br.len() + 32 >= bytes.len() {
            total.1 += bytes.len();
            continue;
        }
        total.1 += br.len();
        let add = |ext: &str, data: &[u8]| {
            let mut name = p.as_os_str().to_owned();
            name.push(ext);
            std::fs::write(PathBuf::from(name), data).map_err(|e| format!("{}: {e}", p.display()))
        };
        add(".br", &br)?;
        if gz.len() < bytes.len() {
            add(".gz", &gz)?;
        }
    }
    Ok(total)
}

/// Does a module export `name` (`export const name`, `export function name`,
/// `export { name }`)? Decides what the client is told about a route.
fn exports_name(source: &str, name: &str) -> bool {
    let words: Vec<&str> = source
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(3).any(|w| {
        w[0] == "export" && matches!(w[1], "const" | "let" | "var" | "function") && w[2] == name
    }) || words
        .windows(4)
        .any(|w| w[0] == "export" && w[1] == "async" && w[2] == "function" && w[3] == name)
        || source.split("export {").skip(1).any(|rest| {
            rest.split('}').next().is_some_and(|list| {
                list.split(',')
                    .any(|item| item.split_whitespace().last() == Some(name))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_module_specifiers_are_rewritten() {
        // A quoted package name in a string or a comment is text, not an import
        // (docs that mention "@wingfold/runtime/react" must not pull in React).
        let src = concat!(
            "import { island } from \"@wingfold/runtime/react\";\n",
            "export { navigate } from \"@wingfold/runtime/router\";\n",
            "const docs = \"use \\\"@wingfold/runtime/react\\\" for islands\";\n",
            "const kit = '\"@wingfold/kit\"'; // \"@wingfold/kit\"\n",
            "const later = () => import(\"@wingfold/kit\");\n",
        );
        let mut seen = Vec::new();
        let out = npm::rewrite_specifiers(src, |spec| {
            seen.push(spec.to_string());
            Some(format!("\"/x/{}.js\"", spec.rsplit('/').next().unwrap()))
        });
        assert_eq!(
            seen,
            [
                "@wingfold/runtime/react",
                "@wingfold/runtime/router",
                "@wingfold/kit"
            ]
        );
        assert!(
            out.contains("import { island } from \"/x/react.js\";"),
            "{out}"
        );
        assert!(
            out.contains("export { navigate } from \"/x/router.js\";"),
            "{out}"
        );
        assert!(out.contains("import(\"/x/kit.js\")"), "{out}");
        assert!(
            out.contains("const docs = \"use \\\"@wingfold/runtime/react\\\" for islands\";"),
            "{out}"
        );
        assert!(
            out.contains("const kit = '\"@wingfold/kit\"'; // \"@wingfold/kit\""),
            "{out}"
        );
    }

    #[test]
    fn paths_and_names() {
        assert_eq!(route_path(Path::new("")), "/");
        assert_eq!(route_path(Path::new("users/[id]")), "/users/:id");
        assert_eq!(route_path(Path::new("(site)/about")), "/about");
        assert_eq!(
            js_name(Path::new("routes/+page.ts")),
            PathBuf::from("routes/+page.data.js")
        );
        assert_eq!(
            js_name(Path::new("lib/todos.wf.ts")),
            PathBuf::from("lib/todos.js")
        );
        assert_eq!(
            js_name(Path::new("routes/+page.wf")),
            PathBuf::from("routes/+page.js")
        );
    }

    #[test]
    fn prerender_flags() {
        assert_eq!(prerender_flag("export const prerender = true;"), Some(true));
        assert_eq!(prerender_flag("export const prerender=false"), Some(false));
        assert_eq!(prerender_flag("// prerender = true"), None);
    }

    #[test]
    fn finds_exports() {
        assert!(exports_name("export const actions = {}", "actions"));
        assert!(exports_name(
            "export async function actions() {}",
            "actions"
        ));
        assert!(exports_name(
            "const a = 1; export { a as actions, b }",
            "actions"
        ));
        assert!(!exports_name(
            "export const actionsList = 1; // actions",
            "actions"
        ));
    }

    #[test]
    fn matcher_prefers_fixed_segments() {
        let m = matcher(&[
            "/".into(),
            "/users/:id".into(),
            "/users/new".into(),
            "/a/:x/b/:y".into(),
        ]);
        assert!(
            m.contains("const FIXED = new Map([[\"/\", 0], [\"/users/new\", 2]]);"),
            "{m}"
        );
        assert!(
            m.contains(
                "if (p[1] === \"users\" && p[2] !== \"\") return [1, { \"id\": dec(p[2]) }];"
            ),
            "{m}"
        );
        assert!(m.contains("case 5:"), "{m}");
    }
}
