//! Wingfold Kit with a Rust server: call this from the app's `build.rs`.
//!
//! ```ignore
//! // build.rs
//! fn main() {
//!     wingfold_build::app("app").title("My app").build();
//! }
//! // src/main.rs
//! wingfold_server::include_app!();
//! #[tokio::main]
//! async fn main() -> std::io::Result<()> { wingfold_server::serve(app()).await }
//! ```
//!
//! What it does: reads the routes' `+page.rs`, `+layout.rs` and `+server.rs`
//! (with syn: the build script runs before the app compiles), writes each
//! route folder's `$types.ts` from their structs, builds the client as
//! `wingfold kit build` does, compiles the components to Rust render functions
//! (wingfold_rs) and writes `$OUT_DIR/wf_app.rs`: the route modules, the
//! components, the handlers, the commands (app/commands) and `app()`.

mod commands;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use syn::{FnArg, Item, Pat, ReturnType, Type};
use wingfold_rs::{Field, Signature, StructDef, Ty, World};

pub struct Builder {
    app: PathBuf,
    title: String,
    clients: Vec<PathBuf>,
}

/// The app folder (`app`, relative to the crate).
pub fn app(dir: impl Into<PathBuf>) -> Builder {
    Builder {
        app: dir.into(),
        title: "Wingfold".into(),
        clients: Vec::new(),
    }
}

impl Builder {
    /// The pages' `<title>` when neither the page nor a layout gives one.
    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = t.into();
        self
    }

    /// Also writes the typed client of this app's endpoints (`app/$api.ts`) to `path` (relative to
    /// the crate), for a TypeScript Kit app whose app/wf.json `"proxy"` sends these paths here:
    /// `.api_client("../web/app/$backend.ts")`. Run on the server (in a `load`), it calls the
    /// proxy's target directly.
    pub fn api_client(mut self, path: impl Into<PathBuf>) -> Self {
        self.clients.push(path.into());
        self
    }

    /// Writes `$OUT_DIR/wf_app.rs`; on a problem, prints it and stops the build.
    pub fn build(self) {
        let root =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("call this from build.rs"));
        let out = PathBuf::from(std::env::var("OUT_DIR").expect("call this from build.rs"));
        let app = root.join(&self.app);
        println!("cargo:rerun-if-changed={}", app.display());
        // `wingfold kit dev`: the pages listen for rebuilds there (and nothing is minified or hashed).
        println!("cargo:rerun-if-env-changed=WF_DEV_RELOAD");
        let dev = std::env::var("WF_DEV_RELOAD")
            .ok()
            .filter(|s| !s.is_empty());
        if let Err(e) = generate_with(&app, &out, &self.title, dev) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        for c in &self.clients {
            if let Err(e) = write_client(&app, &root.join(c)) {
                eprintln!("api_client: {e}");
                std::process::exit(1);
            }
        }
    }
}

/// app/$api.ts as a client for another app (the one that proxies to this server).
fn write_client(app: &Path, to: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(app.join("$api.ts")) else {
        return Err("this app has no +server.rs, so there is no client to write".into());
    };
    let from = "  const url = urlOf(path, args);\n";
    if !text.contains(from) {
        return Err("app/$api.ts is not in the expected form".into());
    }
    // The page's address in the browser; on the server (no page), the proxy's target.
    let base = "(typeof location === \"undefined\" ? ((globalThis as { __wf_api?: string }).__wf_api ?? \"http://localhost/\") : location.href)";
    let text = text
        .replacen(
            "// Written by wingfold_build from app/routes/**/+server.rs and +socket.rs: typed calls to this app's endpoints\n// from the browser.",
            "// Written by wingfold_build (api_client) from a Rust server's app/routes/**/+server.rs: typed calls to its\n// endpoints, through this app's app/wf.json \"proxy\" in the browser, and to the proxy's target on the server.",
            1,
        )
        .replace(from, &format!("  const url = new URL(urlOf(path, args), {base}).href;\n"))
        .replace("new URL(path, location.href)", &format!("new URL(path, {base})"));
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    write_if_changed(to, &text)
}

// ------------------------------------------------------------- route files

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Page,
    Layout,
    Server,
    /// `+middleware.rs`: its `handle` around the routes under its folder.
    Middleware,
    /// `+socket.rs`: a WebSocket (`open`, `message`, `close`).
    Socket,
    /// app/hooks.rs: its `handle` around every request.
    Hooks,
}

struct RsStruct {
    name: String,
    public: bool,
    generic: bool,
    rename_all: Option<String>,
    fields: Vec<RsField>,
    /// `#[derive(Serialize)]` with only the attributes `json_impls` writes the same JSON for.
    json_ok: bool,
}

struct RsField {
    rust: String,
    ty: Type,
    public: bool,
    rename: Option<String>,
    skip: bool,
    /// `skip_serializing_if = "Option::is_none"`: `field?: T` in TypeScript.
    omit_none: bool,
    /// `#[serde(default)]`: may be left out when sent.
    has_default: bool,
}

#[derive(Debug)]
enum Arg {
    CtxMut,
    Ctx,
    Query(Type),
    Json(Type),
    Form(Type),
    Path(Type),
    /// `&Data` (title / meta).
    Data,
    /// What follows a hook or middleware.
    Next,
}

struct RsFn {
    /// The return type (for $api.ts).
    ret: Option<Type>,
    /// Its `///` comment (OpenAPI's summary and description).
    doc: String,
    is_async: bool,
    args: Vec<Arg>,
    /// Returns `Result<…>`: `?` after the call.
    result: bool,
    /// Returns `Option<…>` (title).
    option: bool,
}

struct RsFile {
    /// Its module: `crate::__wf::routes::r{idx}`.
    idx: usize,
    path: PathBuf,
    /// Folder under routes/ (`users/[id]`, `` for routes/ itself).
    dir: String,
    kind: Kind,
    structs: Vec<RsStruct>,
    /// Enums of unit variants: their name and the variants as serde writes them.
    enums: Vec<(String, Vec<String>)>,
    /// `use` names → full paths.
    uses: HashMap<String, String>,
    /// `pub const` names (CACHE, PRERENDER).
    consts: HashSet<String>,
    fns: HashMap<String, RsFn>,
    /// `pub mod actions { pub async fn default(…) … }` of a +page.rs, in source order.
    actions: Vec<(String, RsFn)>,
    /// A +socket.rs's functions: name → (async, returns Result, argument types after the socket).
    socket_fns: HashMap<String, (bool, bool, Vec<Type>)>,
    /// `pub type X = …;` (a +socket.rs's `Out`).
    aliases: HashMap<String, Type>,
}

fn problem(file: &Path, msg: impl std::fmt::Display) -> String {
    format!("{}: {msg}", file.display())
}

fn find_rs(dir: &Path, routes: &Path, out: &mut Vec<(PathBuf, String, Kind)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            find_rs(&p, routes, out);
            continue;
        }
        let kind = match p.file_name().and_then(|n| n.to_str()) {
            Some("+page.rs") => Kind::Page,
            Some("+layout.rs") => Kind::Layout,
            Some("+server.rs") => Kind::Server,
            Some("+middleware.rs") => Kind::Middleware,
            Some("+socket.rs") => Kind::Socket,
            _ => continue,
        };
        let dir = p
            .parent()
            .unwrap()
            .strip_prefix(routes)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        out.push((p, dir, kind));
    }
}

fn serde_attrs(attrs: &[syn::Attribute]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for a in attrs {
        if !a.path().is_ident("serde") {
            continue;
        }
        let _ = a.parse_nested_meta(|m| {
            let key = m
                .path
                .get_ident()
                .map(|i| i.to_string())
                .unwrap_or_default();
            let value = match m.value() {
                Ok(v) => v.parse::<syn::LitStr>().ok().map(|s| s.value()),
                Err(_) => None,
            };
            out.push((key, value));
            Ok(())
        });
    }
    out
}

fn last_ident(ty: &Type) -> Option<(String, Vec<Type>)> {
    match ty {
        Type::Path(p) => {
            let seg = p.path.segments.last()?;
            let args = match &seg.arguments {
                syn::PathArguments::AngleBracketed(a) => a
                    .args
                    .iter()
                    .filter_map(|g| match g {
                        syn::GenericArgument::Type(t) => Some(t.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            Some((seg.ident.to_string(), args))
        }
        Type::Group(g) => last_ident(&g.elem),
        Type::Paren(p) => last_ident(&p.elem),
        _ => None,
    }
}

/// The `#[serde(…)]` keys and values, or None when one cannot be read.
fn serde_attrs_strict(attrs: &[syn::Attribute]) -> Option<Vec<(String, Option<String>)>> {
    let mut out = Vec::new();
    for a in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        a.parse_nested_meta(|m| {
            let key = m
                .path
                .get_ident()
                .map(|i| i.to_string())
                .unwrap_or_default();
            let value = if m.input.peek(syn::Token![=]) {
                Some(m.value()?.parse::<syn::LitStr>()?.value())
            } else {
                None
            };
            if !m.input.is_empty() && !m.input.peek(syn::Token![,]) {
                return Err(m.error("not read"));
            }
            out.push((key, value));
            Ok(())
        })
        .ok()?;
    }
    Some(out)
}

/// Whether serde's derived `Serialize` of `s` writes JSON that `json_impls` writes too:
/// derived (not written by hand), named fields, and only these attributes.
fn json_ok(s: &syn::ItemStruct) -> bool {
    let derived = s
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .any(|a| {
            a.parse_args_with(
                syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
            )
            .is_ok_and(|ps| {
                ps.iter()
                    .any(|p| p.segments.last().is_some_and(|x| x.ident == "Serialize"))
            })
        });
    let syn::Fields::Named(named) = &s.fields else {
        return false;
    };
    if !derived || !s.generics.params.is_empty() {
        return false;
    }
    let Some(attrs) = serde_attrs_strict(&s.attrs) else {
        return false;
    };
    for (k, v) in &attrs {
        match (k.as_str(), v.as_deref()) {
            (
                "rename_all",
                Some(
                    "lowercase"
                    | "UPPERCASE"
                    | "PascalCase"
                    | "camelCase"
                    | "snake_case"
                    | "SCREAMING_SNAKE_CASE"
                    | "kebab-case",
                ),
            ) => {}
            ("default" | "deny_unknown_fields" | "crate" | "rename" | "expecting", _) => {}
            _ => return false,
        }
    }
    named.named.iter().all(|f| {
        let Some(attrs) = serde_attrs_strict(&f.attrs) else {
            return false;
        };
        let skip = attrs
            .iter()
            .any(|(k, _)| k == "skip" || k == "skip_serializing");
        let name = f.ident.as_ref().unwrap().to_string();
        let plain = {
            let n = name.trim_start_matches("r#");
            !n.is_empty()
                && n.starts_with(|c: char| c.is_ascii_lowercase())
                && n.split('_').all(|w| {
                    !w.is_empty()
                        && w.chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                })
        };
        let visible = matches!(f.vis, syn::Visibility::Public(_))
            || matches!(&f.vis, syn::Visibility::Restricted(r) if r.path.is_ident("crate"));
        (skip || (plain && visible))
            && attrs.iter().all(|(k, v)| match (k.as_str(), v.as_deref()) {
                ("rename", Some(_))
                | ("skip" | "skip_serializing" | "skip_deserializing" | "default" | "alias", _) => {
                    true
                }
                ("skip_serializing_if", Some("Option::is_none")) => {
                    last_ident(&f.ty).is_some_and(|(n, a)| n == "Option" && a.len() == 1)
                }
                _ => false,
            })
    })
}

/// Structs, enums (name, variants) and `use`s (name → path).
type FileTypes = (
    Vec<RsStruct>,
    Vec<(String, Vec<String>)>,
    HashMap<String, String>,
);

/// The structs, enums and `use`s of a file (what types it names).
fn parse_types(file: &syn::File) -> FileTypes {
    let mut structs = Vec::new();
    let mut enums = Vec::new();
    let mut uses = HashMap::new();
    for item in &file.items {
        match item {
            Item::Use(u) => use_tree(&u.tree, String::new(), &mut uses),
            Item::Struct(s) => {
                let syn::Fields::Named(named) = &s.fields else {
                    continue;
                };
                let has_default_all = serde_attrs(&s.attrs).iter().any(|(k, _)| k == "default");
                let rename_all = serde_attrs(&s.attrs)
                    .into_iter()
                    .find(|(k, _)| k == "rename_all")
                    .and_then(|(_, v)| v);
                let mut fields = Vec::new();
                for f in &named.named {
                    let attrs = serde_attrs(&f.attrs);
                    let get = |k: &str| attrs.iter().find(|(x, _)| x == k);
                    fields.push(RsField {
                        rust: f.ident.as_ref().unwrap().to_string(),
                        ty: f.ty.clone(),
                        public: matches!(f.vis, syn::Visibility::Public(_)) || matches!(&f.vis, syn::Visibility::Restricted(r) if r.path.is_ident("crate")),
                        rename: get("rename").and_then(|(_, v)| v.clone()),
                        skip: get("skip").is_some() || get("skip_serializing").is_some(),
                        omit_none: get("skip_serializing_if").is_some(),
                        has_default: has_default_all || get("default").is_some(),
                    });
                }
                let json_ok = json_ok(s);
                structs.push(RsStruct {
                    name: s.ident.to_string(),
                    public: matches!(s.vis, syn::Visibility::Public(_)),
                    generic: !s.generics.params.is_empty(),
                    rename_all,
                    fields,
                    json_ok,
                });
            }
            Item::Enum(e)
                if e.variants
                    .iter()
                    .all(|v| matches!(v.fields, syn::Fields::Unit)) =>
            {
                let rule = serde_attrs(&e.attrs)
                    .into_iter()
                    .find(|(k, _)| k == "rename_all")
                    .and_then(|(_, v)| v);
                let names = e
                    .variants
                    .iter()
                    .map(|v| {
                        serde_attrs(&v.attrs)
                            .into_iter()
                            .find(|(k, _)| k == "rename")
                            .and_then(|(_, x)| x)
                            .unwrap_or_else(|| {
                                let n = v.ident.to_string();
                                match rule.as_deref() {
                                    Some("lowercase") => n.to_lowercase(),
                                    Some("UPPERCASE") => n.to_uppercase(),
                                    Some("camelCase") => n
                                        .get(..1)
                                        .map(|c| c.to_lowercase() + &n[1..])
                                        .unwrap_or_default(),
                                    Some("snake_case")
                                    | Some("kebab-case")
                                    | Some("SCREAMING_SNAKE_CASE") => {
                                        let mut o = String::new();
                                        for (i, c) in n.chars().enumerate() {
                                            if c.is_uppercase() && i > 0 {
                                                o.push(if rule.as_deref() == Some("kebab-case") {
                                                    '-'
                                                } else {
                                                    '_'
                                                });
                                            }
                                            o.extend(c.to_lowercase());
                                        }
                                        if rule.as_deref() == Some("SCREAMING_SNAKE_CASE") {
                                            o.to_uppercase()
                                        } else {
                                            o
                                        }
                                    }
                                    _ => n,
                                }
                            })
                    })
                    .collect();
                enums.push((e.ident.to_string(), names));
            }
            _ => {}
        }
    }
    (structs, enums, uses)
}

/// `use a::b::{C, D as E}` → C → a::b::C, E → a::b::D.
fn use_tree(t: &syn::UseTree, prefix: String, out: &mut HashMap<String, String>) {
    let join = |p: &str, x: &str| {
        if p.is_empty() {
            x.to_string()
        } else {
            format!("{p}::{x}")
        }
    };
    match t {
        syn::UseTree::Path(p) => use_tree(&p.tree, join(&prefix, &p.ident.to_string()), out),
        syn::UseTree::Name(n) => {
            out.insert(n.ident.to_string(), join(&prefix, &n.ident.to_string()));
        }
        syn::UseTree::Rename(r) => {
            out.insert(r.rename.to_string(), join(&prefix, &r.ident.to_string()));
        }
        syn::UseTree::Group(g) => {
            for t in &g.items {
                use_tree(t, prefix.clone(), out);
            }
        }
        syn::UseTree::Glob(_) => {}
    }
}

fn parse_file(idx: usize, path: PathBuf, dir: String, kind: Kind) -> Result<RsFile, String> {
    let src = std::fs::read_to_string(&path).map_err(|e| problem(&path, e))?;
    let file = syn::parse_file(&src).map_err(|e| problem(&path, e))?;
    let (structs, enums, uses) = parse_types(&file);
    let mut fns = HashMap::new();
    let mut actions = Vec::new();
    let mut consts = HashSet::new();
    let mut socket_fns = HashMap::new();
    let mut aliases = HashMap::new();
    for item in &file.items {
        match item {
            Item::Mod(m) if m.ident == "actions" => {
                let Some((_, items)) = &m.content else {
                    continue;
                };
                for it in items {
                    if let Item::Fn(f) = it {
                        if matches!(f.vis, syn::Visibility::Public(_)) {
                            actions.push((f.sig.ident.to_string(), fn_info(f, &path)?));
                        }
                    }
                }
            }
            Item::Fn(f) if kind == Kind::Socket => {
                if matches!(f.vis, syn::Visibility::Public(_)) {
                    let args: Vec<Type> = f
                        .sig
                        .inputs
                        .iter()
                        .skip(1)
                        .filter_map(|a| {
                            if let FnArg::Typed(t) = a {
                                Some((*t.ty).clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    let result = matches!(&f.sig.output, ReturnType::Type(_, t) if last_ident(t).is_some_and(|(n, _)| n == "Result"));
                    socket_fns.insert(
                        f.sig.ident.to_string(),
                        (f.sig.asyncness.is_some(), result, args),
                    );
                }
            }
            Item::Type(t) if matches!(t.vis, syn::Visibility::Public(_)) => {
                aliases.insert(t.ident.to_string(), (*t.ty).clone());
            }
            Item::Fn(f) => {
                let name = f.sig.ident.to_string();
                if matches!(f.vis, syn::Visibility::Public(_)) {
                    fns.insert(name, fn_info(f, &path)?);
                }
            }
            Item::Const(c) if matches!(c.vis, syn::Visibility::Public(_)) => {
                consts.insert(c.ident.to_string());
            }
            _ => {}
        }
    }
    Ok(RsFile {
        idx,
        path,
        dir,
        kind,
        structs,
        enums,
        uses,
        consts,
        fns,
        actions,
        socket_fns,
        aliases,
    })
}

fn fn_info(f: &syn::ItemFn, path: &Path) -> Result<RsFn, String> {
    {
        {
            {
                let name = f.sig.ident.to_string();
                let mut args = Vec::new();
                for a in &f.sig.inputs {
                    let FnArg::Typed(t) = a else {
                        return Err(problem(path, format!("{name}: cannot take self")));
                    };
                    let arg = match &*t.ty {
                        Type::Reference(r) => match last_ident(&r.elem) {
                            Some((n, _)) if n == "Ctx" => {
                                if r.mutability.is_some() {
                                    Arg::CtxMut
                                } else {
                                    Arg::Ctx
                                }
                            }
                            _ => Arg::Data,
                        },
                        other => match last_ident(other) {
                            Some((n, a)) if n == "Query" && !a.is_empty() => {
                                Arg::Query(a[0].clone())
                            }
                            Some((n, a)) if n == "Json" && !a.is_empty() => Arg::Json(a[0].clone()),
                            Some((n, a)) if n == "Form" && !a.is_empty() => Arg::Form(a[0].clone()),
                            Some((n, a)) if n == "Path" && !a.is_empty() => Arg::Path(a[0].clone()),
                            Some((n, _)) if n == "Next" => Arg::Next,
                            _ => {
                                let pat = match &*t.pat {
                                    Pat::Ident(i) => i.ident.to_string(),
                                    _ => "argument".into(),
                                };
                                return Err(problem(
                                    path,
                                    format!("{pat} of {name}: an argument is one of &mut Ctx, Query<T>, Json<T>, Form<T>, Path<T>"),
                                ));
                            }
                        },
                    };
                    args.push(arg);
                }
                let (result, option) = match &f.sig.output {
                    ReturnType::Type(_, t) => {
                        let n = last_ident(t).map(|(n, _)| n);
                        (
                            n.as_deref() == Some("Result"),
                            n.as_deref() == Some("Option"),
                        )
                    }
                    ReturnType::Default => (false, false),
                };
                let _ = name;
                let ret = match &f.sig.output {
                    ReturnType::Type(_, t) => Some((**t).clone()),
                    ReturnType::Default => None,
                };
                let doc = f
                    .attrs
                    .iter()
                    .filter(|a| a.path().is_ident("doc"))
                    .filter_map(|a| match &a.meta {
                        syn::Meta::NameValue(nv) => match &nv.value {
                            syn::Expr::Lit(syn::ExprLit {
                                lit: syn::Lit::Str(s),
                                ..
                            }) => Some(s.value().trim().to_string()),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(RsFn {
                    ret,
                    doc,
                    is_async: f.sig.asyncness.is_some(),
                    args,
                    result,
                    option,
                })
            }
        }
    }
}

fn rename_case(name: &str, rule: Option<&str>) -> String {
    let words: Vec<String> = name
        .split('_')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let cap = |w: &str| {
        w.get(..1)
            .map(|c| c.to_uppercase() + &w[1..])
            .unwrap_or_default()
    };
    match rule {
        Some("camelCase") => words
            .iter()
            .enumerate()
            .map(|(i, w)| if i == 0 { w.clone() } else { cap(w) })
            .collect(),
        Some("PascalCase") => words.iter().map(|w| cap(w)).collect(),
        Some("lowercase") => name.to_lowercase(),
        Some("UPPERCASE") => name.to_uppercase(),
        Some("kebab-case") => words.join("-"),
        Some("SCREAMING_SNAKE_CASE") => name.to_uppercase(),
        _ => name.to_string(),
    }
}

impl RsField {
    fn ts_name(&self, s: &RsStruct) -> String {
        self.rename.clone().unwrap_or_else(|| {
            rename_case(self.rust.trim_start_matches("r#"), s.rename_all.as_deref())
        })
    }
}

/// A file that defines types: a route file (`crate::__wf::routes::rN`) or one of the crate's src/ modules.
struct TypeFile {
    module: String,
    path: PathBuf,
    structs: Vec<RsStruct>,
    enums: Vec<(String, Vec<String>)>,
    uses: HashMap<String, String>,
}

/// Every type the routes can name: theirs, and the crate's (src/**.rs, resolved through `use`).
struct Types {
    files: Vec<TypeFile>,
}

impl Types {
    fn new(routes: &[RsFile], src: &Path) -> Types {
        let mut files: Vec<TypeFile> = routes
            .iter()
            .map(|f| TypeFile {
                module: format!("crate::__wf::routes::r{}", f.idx),
                path: f.path.clone(),
                structs: f.structs.iter().map(RsStruct::clone_shallow).collect(),
                enums: f.enums.clone(),
                uses: f.uses.clone(),
            })
            .collect();
        let mut list = Vec::new();
        walk_files(src, src, &mut list);
        for rel in list {
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            let Some(stem) = rel_s.strip_suffix(".rs") else {
                continue;
            };
            let module = match stem {
                "main" | "lib" => "crate".to_string(),
                s => format!("crate::{}", s.trim_end_matches("/mod").replace('/', "::")),
            };
            let path = src.join(&rel);
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(file) = syn::parse_file(&text) else {
                continue;
            };
            let (structs, enums, uses) = parse_types(&file);
            files.push(TypeFile {
                module,
                path,
                structs,
                enums,
                uses,
            });
        }
        Types { files }
    }

    /// A full path (`crate::auth::User`) → (file, name).
    fn find(&self, full: &str) -> Option<(usize, String)> {
        let (module, name) = full.rsplit_once("::")?;
        let fi = self.files.iter().position(|f| {
            f.module == module
                && (f.structs.iter().any(|s| s.name == name)
                    || f.enums.iter().any(|(n, _)| n == name))
        })?;
        Some((fi, name.to_string()))
    }

    /// A type path as written in file `fi` → (file, name) of its definition.
    fn resolve(&self, fi: usize, p: &syn::Path) -> Option<(usize, String)> {
        let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        let f = &self.files[fi];
        if segs.len() == 1 {
            let n = &segs[0];
            if f.structs.iter().any(|s| s.name == *n) || f.enums.iter().any(|(x, _)| x == n) {
                return Some((fi, n.clone()));
            }
            return self.find(f.uses.get(n)?);
        }
        let parent = |m: &str| {
            m.rsplit_once("::")
                .map(|(a, _)| a.to_string())
                .unwrap_or_else(|| "crate".into())
        };
        let full = match segs[0].as_str() {
            "crate" => segs.join("::"),
            "self" => format!("{}::{}", f.module, segs[1..].join("::")),
            "super" => format!("{}::{}", parent(&f.module), segs[1..].join("::")),
            first => format!("{}::{}", f.uses.get(first)?, segs[1..].join("::")),
        };
        self.find(&full)
    }

    fn key(&self, fi: usize, name: &str) -> String {
        format!("{}::{name}", self.files[fi].module)
    }
}

impl RsStruct {
    fn clone_shallow(&self) -> RsStruct {
        RsStruct {
            name: self.name.clone(),
            public: self.public,
            generic: self.generic,
            rename_all: self.rename_all.clone(),
            json_ok: self.json_ok,
            fields: self
                .fields
                .iter()
                .map(|f| RsField {
                    rust: f.rust.clone(),
                    ty: f.ty.clone(),
                    public: f.public,
                    rename: f.rename.clone(),
                    skip: f.skip,
                    omit_none: f.omit_none,
                    has_default: f.has_default,
                })
                .collect(),
        }
    }
}

fn type_path(t: &Type) -> Option<&syn::Path> {
    match t {
        Type::Path(p) if p.qself.is_none() => Some(&p.path),
        Type::Group(g) => type_path(&g.elem),
        Type::Paren(p) => type_path(&p.elem),
        _ => None,
    }
}

/// A field's type for the render functions (None: not usable there).
fn render_ty(t: &Type, types: &Types, fi: usize) -> Option<(Ty, bool)> {
    if let Type::Reference(r) = t {
        return render_ty(&r.elem, types, fi);
    }
    let (n, args) = last_ident(t)?;
    Some(match n.as_str() {
        "String" => (Ty::Str, false),
        "bool" => (Ty::Bool, false),
        "i32" => (Ty::Int, false),
        "f64" => (Ty::Num, false),
        "f32" | "i8" | "i16" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize" | "isize" => {
            (Ty::Num, true)
        }
        "Vec" => {
            let (e, c) = render_ty(args.first()?, types, fi)?;
            (Ty::Arr(Box::new(e)), c)
        }
        "Option" => {
            let (e, c) = render_ty(args.first()?, types, fi)?;
            (Ty::Opt(Box::new(e)), c)
        }
        "HashMap" if matches!(args.first().and_then(last_ident), Some((k, _)) if k == "String") => {
            let (e, c) = render_ty(args.get(1)?, types, fi)?;
            (Ty::Map(Box::new(e)), c)
        }
        "Box" | "Arc" | "Rc" => render_ty(args.first()?, types, fi)?,
        "Defer" => {
            let (e, c) = render_ty(args.first()?, types, fi)?;
            (Ty::Prom(Box::new(e)), c)
        }
        _ => {
            let (tf, name) = types.resolve(fi, type_path(t)?)?;
            let st = types.files[tf].structs.iter().find(|s| s.name == name)?;
            if !st.public || st.generic {
                return None;
            }
            (Ty::Struct(types.key(tf, &name)), false)
        }
    })
}

/// TypeScript names for the Rust types one generated file uses, and the ones it still has to write.
struct Namer {
    names: HashMap<(usize, String), String>,
    queue: Vec<(usize, String)>,
    /// `$api.ts`: `T{file}_{Name}`; `$types.ts`: the Rust name (`LayoutData` for +layout.rs's `Data`).
    prefixed: bool,
}

impl Namer {
    fn new(prefixed: bool) -> Namer {
        Namer {
            names: HashMap::new(),
            queue: Vec::new(),
            prefixed,
        }
    }
    fn name(&mut self, fi: usize, n: &str) -> String {
        if let Some(x) = self.names.get(&(fi, n.to_string())) {
            return x.clone();
        }
        let mut name = if self.prefixed {
            format!("T{fi}_{n}")
        } else {
            n.to_string()
        };
        while self.names.values().any(|v| *v == name) {
            name = format!("{name}_{fi}");
        }
        self.names.insert((fi, n.to_string()), name.clone());
        self.queue.push((fi, n.to_string()));
        name
    }
}

/// A Rust type (named in file `fi`) as TypeScript.
fn ts_ty(t: &Type, types: &Types, fi: usize, namer: &mut Namer) -> Result<String, String> {
    if let Type::Reference(r) = t {
        return ts_ty(&r.elem, types, fi, namer);
    }
    if let Type::Array(a) = t {
        return Ok(format!("{}[]", ts_ty(&a.elem, types, fi, namer)?));
    }
    if let Type::Tuple(tu) = t {
        if tu.elems.is_empty() {
            return Ok("null".into());
        }
        let parts: Result<Vec<String>, String> = tu
            .elems
            .iter()
            .map(|e| ts_ty(e, types, fi, namer))
            .collect();
        return Ok(format!("[{}]", parts?.join(", ")));
    }
    let path = &types.files[fi].path;
    let Some((n, args)) = last_ident(t) else {
        return Err(problem(
            path,
            format!(
                "the type {} cannot be turned into TypeScript",
                quote::quote!(#t)
            ),
        ));
    };
    let arg = |i: usize, namer: &mut Namer| -> Result<String, String> {
        args.get(i)
            .map(|a| ts_ty(a, types, fi, namer))
            .unwrap_or_else(|| Ok("unknown".into()))
    };
    Ok(match n.as_str() {
        "String" | "str" | "char" | "Uuid" | "DateTime" | "NaiveDate" | "NaiveDateTime" | "OffsetDateTime" | "PrimitiveDateTime" | "Date" => "string".into(),
        "bool" => "boolean".into(),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize" | "isize" | "f32" | "f64" => "number".into(),
        "Vec" | "VecDeque" | "HashSet" | "BTreeSet" => {
            let e = arg(0, namer)?;
            if e.contains(' ') {
                format!("({e})[]")
            } else {
                format!("{e}[]")
            }
        }
        "Option" => format!("{} | null", arg(0, namer)?),
        "Defer" => format!("Promise<{}>", arg(0, namer)?),
        "Box" | "Arc" | "Rc" | "Cow" => arg(args.len().saturating_sub(1), namer)?,
        "HashMap" | "BTreeMap" => format!("Record<string, {}>", arg(1, namer)?),
        "Value" => "unknown".into(),
        other => match type_path(t).and_then(|p| types.resolve(fi, p)) {
            Some((tf, name)) => namer.name(tf, &name),
            None => {
                return Err(problem(
                    path,
                    format!("the type {other} cannot be turned into TypeScript (use a struct or enum of this crate, or String, numbers, bool, Vec, Option, HashMap; wrap a type from another crate in a struct of your own)"),
                ))
            }
        },
    })
}

/// The interfaces and unions of every type `namer` has handed out (and those they name).
/// `input`: `#[serde(default)]` fields may be left out (`$api.ts`'s arguments).
fn ts_decls(types: &Types, namer: &mut Namer, export: bool) -> Result<String, String> {
    let mut out = String::new();
    let mut done = HashSet::new();
    let ex = if export { "export " } else { "" };
    while let Some((fi, n)) = namer.queue.pop() {
        if !done.insert((fi, n.clone())) {
            continue;
        }
        let ts_name = namer.names[&(fi, n.clone())].clone();
        let f = &types.files[fi];
        if let Some((_, variants)) = f.enums.iter().find(|(x, _)| *x == n) {
            let union: Vec<String> = variants
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect();
            let _ = write!(
                out,
                "\n{ex}type {ts_name} = {};\n",
                if union.is_empty() {
                    "never".to_string()
                } else {
                    union.join(" | ")
                }
            );
            continue;
        }
        let Some(st) = f.structs.iter().find(|x| x.name == n) else {
            continue;
        };
        let mut body = String::new();
        for fl in st.fields.iter().filter(|fl| !fl.skip) {
            let mut t = ts_ty(&fl.ty, types, fi, namer)?;
            let optional = fl.omit_none || fl.has_default;
            if fl.omit_none && t.ends_with(" | null") {
                t.truncate(t.len() - " | null".len());
            }
            let key = fl.ts_name(st);
            let key = if key
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
            {
                key
            } else {
                serde_json::to_string(&key).unwrap()
            };
            let _ = writeln!(body, "  {key}{}: {t};", if optional { "?" } else { "" });
        }
        let _ = write!(out, "\n{ex}interface {ts_name} {{\n{body}}}\n");
    }
    Ok(out)
}

/// routes/<dir>/$types.ts: the types of +page.rs and +layout.rs (`Data` of +layout.rs as `LayoutData`),
/// and those they name from elsewhere in the crate. Returns the text and (TS name, struct key).
fn types_ts(files: &[&RsFile], types: &Types) -> Result<(String, Vec<(String, String)>), String> {
    let mut namer = Namer::new(false);
    // The layout first, so that a page's own `Data` keeps its name.
    let mut order: Vec<&&RsFile> = files.iter().collect();
    order.sort_by_key(|f| f.kind != Kind::Layout);
    let mut names = Vec::new();
    for f in order {
        for st in &f.structs {
            let ts = if f.kind == Kind::Layout && st.name == "Data" {
                "LayoutData".to_string()
            } else {
                st.name.clone()
            };
            if namer.names.values().any(|v| *v == ts) {
                continue;
            }
            namer.names.insert((f.idx, st.name.clone()), ts.clone());
            namer.queue.push((f.idx, st.name.clone()));
            names.push((ts, types.key(f.idx, &st.name)));
        }
        for (e, _) in &f.enums {
            namer.name(f.idx, e);
        }
    }
    // Every exported name (also those from src/) can be imported by the components.
    let body = ts_decls(types, &mut namer, true)?;
    for ((fi, n), ts) in &namer.names {
        if !names.iter().any(|(x, _)| x == ts)
            && types.files[*fi].structs.iter().any(|s| s.name == *n)
        {
            names.push((ts.clone(), types.key(*fi, n)));
        }
    }
    Ok((
        format!(
            "// Generated by wingfold_build from +page.rs and +layout.rs (do not edit).\n{body}"
        ),
        names,
    ))
}

fn route_path(dir: &str) -> String {
    let segs: Vec<String> = dir
        .split('/')
        .filter(|s| !s.is_empty() && !(s.starts_with('(') && s.ends_with(')')))
        .map(
            |s| match s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                Some(p) => format!(":{p}"),
                None => s.to_string(),
            },
        )
        .collect();
    format!("/{}", segs.join("/"))
}

/// What a handler's return type gives the caller (as JSON).
fn ts_out(t: &Type, types: &Types, fi: usize, namer: &mut Namer) -> Result<String, String> {
    let Some((n, args)) = last_ident(t) else {
        return ts_ty(t, types, fi, namer);
    };
    match n.as_str() {
        "Result" | "Json" => match args.first() {
            Some(a) => ts_out(a, types, fi, namer),
            None => Ok("unknown".into()),
        },
        "Reply" | "Response" => Ok("unknown".into()),
        "String" | "str" => Ok("string".into()),
        _ => {
            if let Type::Tuple(tu) = t {
                if tu.elems.is_empty() {
                    return Ok("undefined".into());
                }
            }
            ts_ty(t, types, fi, namer)
        }
    }
}

/// app/$api.ts from the +server.rs files: the same typed client as the TypeScript server's.
fn api_ts(files: &[RsFile], types: &Types) -> Result<Option<String>, String> {
    let servers: Vec<&RsFile> = files.iter().filter(|f| f.kind == Kind::Server).collect();
    let sockets: Vec<&RsFile> = files.iter().filter(|f| f.kind == Kind::Socket).collect();
    if servers.is_empty() && sockets.is_empty() {
        return Ok(None);
    }
    let mut namer = Namer::new(true);
    let mut routes = String::new();
    for f in servers {
        let mut methods = String::new();
        for (m, name) in [
            ("GET", "get"),
            ("POST", "post"),
            ("PUT", "put"),
            ("PATCH", "patch"),
            ("DELETE", "delete"),
        ] {
            let Some(fi) = f.fns.get(name) else { continue };
            let mut spec = Vec::new();
            for a in &fi.args {
                let (key, t) = match a {
                    Arg::Query(t) => ("query", t),
                    Arg::Json(t) | Arg::Form(t) => ("body", t),
                    Arg::Path(t) => ("params", t),
                    _ => continue,
                };
                let ts = ts_ty(t, types, f.idx, &mut namer)?;
                spec.push(format!("{key}: StandardSchemaV1<{ts}>"));
            }
            let out = match &fi.ret {
                Some(t) => ts_out(t, types, f.idx, &mut namer)?,
                None => "undefined".into(),
            };
            let _ = writeln!(
                methods,
                "    {m}: {{ \"~spec\"?: {{ {} }}; \"~out\"?: {out} }};",
                spec.join("; ")
            );
        }
        let _ = writeln!(
            routes,
            "  {}: {{\n{methods}  }};",
            serde_json::to_string(&route_path(&f.dir)).unwrap()
        );
    }
    // Sockets: what `message` takes, and `pub type Out` (what the server sends).
    let mut socket_types = String::new();
    for f in &sockets {
        let mut spec = Vec::new();
        if let Some(t) = f.socket_fns.get("message").and_then(|(_, _, a)| a.first()) {
            spec.push(format!(
                "input: StandardSchemaV1<{}>",
                ts_ty(t, types, f.idx, &mut namer)?
            ));
        }
        if let Some(t) = f.aliases.get("Out") {
            spec.push(format!(
                "output: StandardSchemaV1<{}>",
                ts_ty(t, types, f.idx, &mut namer)?
            ));
        }
        if let Some(t) = f.aliases.get("Query") {
            spec.push(format!(
                "query: StandardSchemaV1<{}>",
                ts_ty(t, types, f.idx, &mut namer)?
            ));
        }
        let _ = writeln!(
            socket_types,
            "  {}: {{ \"~spec\": {{ {} }} }};",
            serde_json::to_string(&route_path(&f.dir)).unwrap(),
            spec.join("; ")
        );
    }
    let decls = ts_decls(types, &mut namer, false)?;
    let (imports, sockets_part, socket_runtime) = if sockets.is_empty() {
        ("ApiMethods, StandardSchemaV1", String::new(), "")
    } else {
        (
            "ApiMethods, StandardSchemaV1, LiveSocket, SocketConnect",
            format!(
                "\n/** Path → its +socket.rs. */\nexport type Sockets = {{\n{socket_types}}};\n"
            ),
            wingfold_kit::api_socket_runtime(),
        )
    };
    Ok(Some(format!(
        "// Written by wingfold_build from app/routes/**/+server.rs and +socket.rs: typed calls to this app's endpoints\n// from the browser. Do not edit: it is written again on each build.\n\nimport type {{ {imports} }} from \"@wingfold/kit\";\n{decls}\n/** Path (as the server matches it) → its +server.rs. */\nexport type Routes = {{\n{routes}}};\n{sockets_part}{}{socket_runtime}",
        wingfold_kit::api_runtime()
    )))
}

/// `components.schemas`, and the name each Rust type got there.
#[derive(Default)]
struct Schemas {
    map: serde_json::Map<String, serde_json::Value>,
    keys: HashMap<(usize, String), String>,
}

/// A Rust type (named in file `fi`) as JSON Schema; structs and enums go to `components`.
fn schema_of(t: &Type, types: &Types, fi: usize, comps: &mut Schemas) -> serde_json::Value {
    use serde_json::json;
    if let Type::Reference(r) = t {
        return schema_of(&r.elem, types, fi, comps);
    }
    if let Type::Tuple(tu) = t {
        if tu.elems.is_empty() {
            return json!({ "type": "null" });
        }
    }
    let Some((n, args)) = last_ident(t) else {
        return json!({});
    };
    let arg = |i: usize, comps: &mut Schemas| {
        args.get(i)
            .map(|a| schema_of(a, types, fi, comps))
            .unwrap_or(json!({}))
    };
    match n.as_str() {
        "String" | "str" | "char" => json!({ "type": "string" }),
        "Uuid" => json!({ "type": "string", "format": "uuid" }),
        "DateTime" | "OffsetDateTime" => json!({ "type": "string", "format": "date-time" }),
        "NaiveDate" | "Date" => json!({ "type": "string", "format": "date" }),
        "bool" => json!({ "type": "boolean" }),
        "i8" | "i16" | "i32" | "i64" | "isize" => json!({ "type": "integer" }),
        "u8" | "u16" | "u32" | "u64" | "usize" => json!({ "type": "integer", "minimum": 0 }),
        "f32" | "f64" => json!({ "type": "number" }),
        "Vec" | "VecDeque" | "HashSet" | "BTreeSet" => {
            json!({ "type": "array", "items": arg(0, comps) })
        }
        "Option" => json!({ "anyOf": [arg(0, comps), { "type": "null" }] }),
        "Box" | "Arc" | "Rc" | "Defer" | "Json" | "Result" => arg(0, comps),
        "HashMap" | "BTreeMap" => {
            json!({ "type": "object", "additionalProperties": arg(1, comps) })
        }
        "Value" => json!({}),
        _ => {
            let Some((tf, name)) = type_path(t).and_then(|p| types.resolve(fi, p)) else {
                return json!({});
            };
            let file = &types.files[tf];
            if let Some(key) = comps.keys.get(&(tf, name.clone())) {
                return json!({ "$ref": format!("#/components/schemas/{key}") });
            }
            let mut key = name.clone();
            let mut n = 2;
            while comps.map.contains_key(&key) {
                key = format!("{name}{n}");
                n += 1;
            }
            comps.keys.insert((tf, name.clone()), key.clone());
            {
                comps.map.insert(key.clone(), json!({}));
                let schema =
                    if let Some((_, variants)) = file.enums.iter().find(|(x, _)| *x == name) {
                        json!({ "type": "string", "enum": variants })
                    } else if let Some(st) = file.structs.iter().find(|x| x.name == name) {
                        let mut props = serde_json::Map::new();
                        let mut required = Vec::new();
                        for fl in st.fields.iter().filter(|f| !f.skip) {
                            let optional = fl.has_default
                                || fl.omit_none
                                || last_ident(&fl.ty).is_some_and(|(n, _)| n == "Option");
                            let key = fl.ts_name(st);
                            if !optional {
                                required.push(key.clone());
                            }
                            props.insert(key, schema_of(&fl.ty, types, tf, comps));
                        }
                        json!({ "type": "object", "properties": props, "required": required })
                    } else {
                        json!({})
                    };
                comps.map.insert(key.clone(), schema);
            }
            json!({ "$ref": format!("#/components/schemas/{key}") })
        }
    }
}

/// app/wf.json "openapi": the OpenAPI 3.1 document of the +server.rs endpoints (as the TypeScript server's).
fn openapi_doc(files: &[RsFile], types: &Types, cfg: &serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    let invalid = json!({
        "type": "object",
        "properties": {
            "error": { "const": "invalid" },
            "where": { "enum": ["params", "query", "body"] },
            "issues": { "type": "array", "items": { "type": "object", "properties": { "path": { "type": "string" }, "message": { "type": "string" } }, "required": ["path", "message"] } }
        },
        "required": ["error", "where", "issues"]
    });
    let mut comps = Schemas::default();
    let mut paths = serde_json::Map::new();
    let mut servers: Vec<&RsFile> = files.iter().filter(|f| f.kind == Kind::Server).collect();
    servers.sort_by_key(|f| route_path(&f.dir));
    for f in servers {
        let path = route_path(&f.dir);
        let mut item = serde_json::Map::new();
        for (m, name) in [
            ("GET", "get"),
            ("POST", "post"),
            ("PUT", "put"),
            ("PATCH", "patch"),
            ("DELETE", "delete"),
        ] {
            let Some(fi) = f.fns.get(name) else { continue };
            let words: Vec<String> = path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if let Some(p) = s.strip_prefix(':') {
                        format!("By {p}")
                    } else {
                        s.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(|w| w[..1].to_uppercase() + &w[1..])
                .collect();
            let mut op = serde_json::Map::new();
            op.insert(
                "operationId".into(),
                json!(format!("{name}{}", words.join(""))),
            );
            if !fi.doc.is_empty() {
                let (summary, rest) = fi.doc.split_once("\n").unwrap_or((&fi.doc, ""));
                op.insert("summary".into(), json!(summary.trim()));
                if !rest.trim().is_empty() {
                    op.insert("description".into(), json!(rest.trim()));
                }
            }
            let mut parameters: Vec<serde_json::Value> = path
                .split('/')
                .filter_map(|s| s.strip_prefix(':'))
                .map(|p| json!({ "name": p, "in": "path", "required": true, "schema": { "type": "string" } }))
                .collect();
            let mut inputs = false;
            for a in &fi.args {
                match a {
                    Arg::Query(t) => {
                        inputs = true;
                        let s = schema_of(t, types, f.idx, &mut comps);
                        let target = s["$ref"]
                            .as_str()
                            .and_then(|r| r.rsplit('/').next())
                            .and_then(|k| comps.map.get(k))
                            .cloned()
                            .unwrap_or(s);
                        let req: Vec<String> = target["required"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        for (k, v) in target["properties"].as_object().into_iter().flatten() {
                            let mut p = json!({ "name": k, "in": "query", "schema": v });
                            if req.contains(k) {
                                p["required"] = json!(true);
                            }
                            parameters.push(p);
                        }
                    }
                    Arg::Json(t) | Arg::Form(t) => {
                        inputs = true;
                        let s = schema_of(t, types, f.idx, &mut comps);
                        let kind = if matches!(a, Arg::Json(_)) {
                            "application/json"
                        } else {
                            "application/x-www-form-urlencoded"
                        };
                        op.insert(
                            "requestBody".into(),
                            json!({ "required": true, "content": { kind: { "schema": s } } }),
                        );
                    }
                    Arg::Path(_) => inputs = true,
                    _ => {}
                }
            }
            if !parameters.is_empty() {
                op.insert("parameters".into(), json!(parameters));
            }
            let mut responses = serde_json::Map::new();
            let out = fi.ret.as_ref().and_then(|t| {
                let (n, _) = last_ident(t)?;
                (!matches!(n.as_str(), "Reply" | "Response"))
                    .then(|| schema_of(t, types, f.idx, &mut comps))
            });
            let ok = match out {
                Some(s) if s.get("type") == Some(&json!("null")) => json!({ "description": "OK" }),
                Some(s)
                    if s.get("type") == Some(&json!("string"))
                        && fi
                            .ret
                            .as_ref()
                            .is_some_and(|t| !quote::quote!(#t).to_string().contains("Json")) =>
                {
                    json!({ "description": "OK", "content": { "text/plain": { "schema": s } } })
                }
                Some(s) => {
                    json!({ "description": "OK", "content": { "application/json": { "schema": s } } })
                }
                None => json!({ "description": "OK" }),
            };
            responses.insert(
                if fi
                    .ret
                    .as_ref()
                    .is_some_and(|t| matches!(t, Type::Tuple(tu) if tu.elems.is_empty()))
                    || fi.ret.is_none()
                {
                    "204".into()
                } else {
                    "200".into()
                },
                ok,
            );
            if inputs {
                responses.insert("400".into(), json!({ "description": "Invalid input", "content": { "application/json": { "schema": invalid } } }));
            }
            op.insert("responses".into(), json!(responses));
            item.insert(m.to_lowercase(), json!(op));
        }
        if !item.is_empty() {
            let open: String = path
                .split('/')
                .map(|s| {
                    s.strip_prefix(':')
                        .map(|p| format!("{{{p}}}"))
                        .unwrap_or(s.to_string())
                })
                .collect::<Vec<_>>()
                .join("/");
            paths.insert(open, json!(item));
        }
    }
    let mut info = json!({ "title": cfg["title"].as_str().unwrap_or("API"), "version": cfg["version"].as_str().unwrap_or("1.0.0") });
    if let Some(d) = cfg["description"].as_str() {
        info["description"] = json!(d);
    }
    let mut doc = json!({ "openapi": "3.1.0", "info": info });
    if let Some(s) = cfg.get("servers") {
        doc["servers"] = s.clone();
    }
    doc["paths"] = json!(paths);
    if !comps.map.is_empty() {
        doc["components"] = json!({ "schemas": comps.map });
    }
    doc
}

fn write_if_changed(path: &Path, text: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(path, text).map_err(|e| problem(path, e))
}

// ---------------------------------------------------------------- the world

struct Env {
    structs: HashMap<String, StructDef>,
    /// Component folder (`routes/users/[id]`) → `$types` names → struct keys.
    types: HashMap<String, HashMap<String, String>>,
    /// Component (`routes/+page.wf`) → its module index.
    module: HashMap<String, usize>,
    sources: Vec<String>,
    sigs: RefCell<HashMap<usize, Option<Signature>>>,
}

struct CompWorld<'e> {
    env: &'e Env,
    /// Folder of the component under app/ (`routes/users/[id]`).
    dir: String,
    deps: RefCell<Vec<usize>>,
}

/// `a/b` + `../c/D.wf` → `a/c/D.wf`.
fn join_rel(dir: &str, spec: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn dir_of(rel: &str) -> String {
    rel.rsplit_once('/')
        .map(|(d, _)| d.to_string())
        .unwrap_or_default()
}

impl World for CompWorld<'_> {
    fn struct_def(&self, key: &str) -> Option<&StructDef> {
        self.env.structs.get(key)
    }
    fn import_type(&self, spec: &str, name: &str) -> Option<String> {
        let spec = spec.trim_end_matches(".ts");
        if !spec.ends_with("$types") {
            return None;
        }
        let dir = join_rel(&self.dir, spec.trim_end_matches("$types"));
        self.env.types.get(&dir)?.get(name).cloned()
    }
    fn import_component(&self, spec: &str) -> Option<(String, Signature)> {
        let rel = join_rel(&self.dir, spec);
        let k = *self.env.module.get(&rel)?;
        self.deps.borrow_mut().push(k);
        Some((format!("super::c{k}"), self.env.signature(k)?))
    }
}

impl Env {
    fn signature(&self, k: usize) -> Option<Signature> {
        if let Some(s) = self.sigs.borrow().get(&k) {
            return s.clone();
        }
        self.sigs.borrow_mut().insert(k, None); // a cycle: no signature
        let rel = self
            .module
            .iter()
            .find(|(_, v)| **v == k)
            .map(|(r, _)| r.clone())?;
        let w = CompWorld {
            env: self,
            dir: dir_of(&rel),
            deps: RefCell::new(Vec::new()),
        };
        let sig = wingfold_rs::signature(&self.sources[k], &w).ok();
        self.sigs.borrow_mut().insert(k, sig.clone());
        sig
    }
}

// --------------------------------------------------------------- generation

fn rs_str(s: &str) -> String {
    format!("{s:?}")
}

fn str_slice(v: &serde_json::Value) -> String {
    let items: Vec<String> = v
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(rs_str).collect())
        .unwrap_or_default();
    format!("&[{}]", items.join(", "))
}

fn css_expr(v: &serde_json::Value) -> String {
    if v.is_null() {
        return "None".into();
    }
    let inline = match v["inline"].as_str() {
        Some(s) => format!("Some({})", rs_str(s)),
        None => "None".into(),
    };
    format!(
        "Some(wingfold_server::Css {{ inline: {inline}, files: {} }})",
        str_slice(&v["files"])
    )
}

/// What a page or an error page shows: its layouts (folder, component) and the innermost component.
/// `rt::WriteJson` for the data of pages whose `load` returns a struct serde's derive
/// would write plainly (`json_ok`), and the structs in it: the same JSON, written directly.
/// Fields of other types (floats, maps, dates, enums, …) go through serde_json as before.
/// Returns the impls and the pages (file indexes) that use them.
fn json_impls(files: &[RsFile], types: &Types) -> (String, HashSet<usize>) {
    let mut out = String::new();
    let mut pages = HashSet::new();
    let mut done: HashSet<String> = HashSet::new();
    let mut todo: Vec<(usize, String)> = Vec::new();
    for (fi, f) in files
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(f.kind, Kind::Page))
    {
        let Some(ret) = f.fns.get("load").and_then(|l| l.ret.as_ref()) else {
            continue;
        };
        let t = match last_ident(ret) {
            Some((n, a)) if n == "Result" && !a.is_empty() => a[0].clone(),
            _ => ret.clone(),
        };
        let Some((tfi, name)) = type_path(&t).and_then(|p| types.resolve(fi, p)) else {
            continue;
        };
        if !types.files[tfi]
            .structs
            .iter()
            .any(|s| s.name == name && s.json_ok && s.public)
        {
            continue;
        }
        pages.insert(f.idx);
        todo.push((tfi, name));
    }
    while let Some((fi, name)) = todo.pop() {
        let key = types.key(fi, &name);
        if !done.insert(key.clone()) {
            continue;
        }
        let st = types.files[fi]
            .structs
            .iter()
            .find(|s| s.name == name)
            .expect("found");
        let fields: Vec<&RsField> = st.fields.iter().filter(|f| !f.skip).collect();
        let flag = fields.iter().any(|f| f.omit_none);
        let mut body = String::from("out.push('{');\n");
        if flag {
            body += "let mut __c = false;\n";
        }
        for (i, f) in fields.iter().enumerate() {
            let k = serde_json::to_string(&f.ts_name(st)).unwrap();
            let comma = if flag {
                "if __c { out.push(','); }\n__c = true;\n"
            } else if i > 0 {
                "out.push(',');\n"
            } else {
                ""
            };
            let value = json_value(&f.ty, &format!("&self.{}", f.rust), fi, types, &mut todo, 0);
            let field = format!(
                "{comma}out.push_str({});\n{value}\n",
                rs_str(&format!("{k}:"))
            );
            if f.omit_none {
                // Left out when None (`skip_serializing_if = "Option::is_none"`).
                let _ = write!(body, "if self.{}.is_some() {{\n{field}}}\n", f.rust);
            } else {
                body += &field;
            }
        }
        body += "out.push('}');\nOk(())";
        let _ = writeln!(out, "impl wingfold_server::rt::WriteJson for {key} {{\nfn write_json(&self, out: &mut String) -> Result<(), wingfold_server::serde_json::Error> {{\n{body}\n}}\n}}");
    }
    (out, pages)
}

/// The code writing the value `e` (an expression of type `&t`) as JSON.
fn json_value(
    t: &Type,
    e: &str,
    fi: usize,
    types: &Types,
    todo: &mut Vec<(usize, String)>,
    depth: usize,
) -> String {
    let serde = || format!("wingfold_server::rt::json::serde(out, {e})?;");
    let Some(p) = type_path(t) else {
        return serde();
    };
    // A std type only when the file does not have (or import) one of that name.
    let f = &types.files[fi];
    let std_name = |n: &str| {
        let prefixed = p.segments.len() > 1
            && matches!(
                p.segments[0].ident.to_string().as_str(),
                "std" | "core" | "alloc"
            );
        (p.segments.len() == 1 || prefixed)
            && !f.structs.iter().any(|s| s.name == n)
            && !f.enums.iter().any(|(x, _)| x == n)
            && !f.uses.contains_key(n)
    };
    let Some((n, args)) = last_ident(t) else {
        return serde();
    };
    match n.as_str() {
        "String" if args.is_empty() && std_name("String") => {
            format!("wingfold_server::rt::json::str(out, {e});")
        }
        "bool" if args.is_empty() && std_name("bool") => {
            format!("out.push_str(if *{e} {{ \"true\" }} else {{ \"false\" }});")
        }
        "i8" | "i16" | "i32" | "i64" | "isize" if args.is_empty() && std_name(&n) => {
            format!("wingfold_server::rt::json::int(out, *{e} as i64);")
        }
        "u8" | "u16" | "u32" | "u64" | "usize" if args.is_empty() && std_name(&n) => {
            format!("wingfold_server::rt::json::uint(out, *{e} as u64);")
        }
        "Option" if args.len() == 1 && std_name("Option") => {
            let v = format!("__v{depth}");
            let inner = json_value(&args[0], &v, fi, types, todo, depth + 1);
            format!("match {e} {{ Some({v}) => {{ {inner} }} None => out.push_str(\"null\"), }}")
        }
        "Vec" if args.len() == 1 && std_name("Vec") => {
            let (i, v) = (format!("__i{depth}"), format!("__v{depth}"));
            let inner = json_value(&args[0], &v, fi, types, todo, depth + 1);
            format!("out.push('[');\nfor ({i}, {v}) in ({e}).iter().enumerate() {{ if {i} > 0 {{ out.push(','); }} {inner} }}\nout.push(']');")
        }
        _ => match types.resolve(fi, p) {
            Some((sfi, sname))
                if args.is_empty()
                    && types.files[sfi]
                        .structs
                        .iter()
                        .any(|s| s.name == sname && s.json_ok && s.public) =>
            {
                todo.push((sfi, sname));
                format!("wingfold_server::rt::WriteJson::write_json({e}, out)?;")
            }
            _ => serde(),
        },
    }
}

struct ViewPlan {
    layouts: Vec<(String, usize)>,
    page: usize,
}

struct Gen<'a> {
    env: &'a Env,
    files: &'a [RsFile],
    /// Route folder → +page.rs / +layout.rs / +server.rs.
    by_dir: HashMap<(String, Kind), usize>,
    out: String,
    problems: Vec<String>,
    /// Statements the next render call needs before it (`form`'s struct).
    pre: Vec<String>,
    /// Pages whose data has generated JSON writing (`json_impls`).
    json_pages: HashSet<usize>,
}

impl Gen<'_> {
    fn file(&self, dir: &str, kind: Kind) -> Option<&RsFile> {
        self.by_dir
            .get(&(dir.to_string(), kind))
            .map(|i| &self.files[*i])
    }

    /// `routes::r3::load(&mut *ctx).await?`
    fn call(&self, f: &RsFile, name: &str, data: Option<&str>) -> Option<String> {
        let fi = f.fns.get(name)?;
        Some(self.call_fn(f, name, fi, data))
    }

    fn call_fn(&self, f: &RsFile, name: &str, fi: &RsFn, data: Option<&str>) -> String {
        // The inputs first (they read ctx), then the call (which may borrow it mutably).
        let mut lets = String::new();
        let args: Vec<String> = fi
            .args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let input = match a {
                    Arg::CtxMut => return "&mut *ctx".to_string(),
                    Arg::Ctx => return "&*ctx".to_string(),
                    Arg::Data => return format!("&{}", data.unwrap_or("()")),
                    Arg::Next => return "next".to_string(),
                    Arg::Query(_) => "wingfold_server::Query(ctx.query()?)",
                    Arg::Json(_) => "wingfold_server::Json(ctx.json()?)",
                    Arg::Form(_) => "wingfold_server::Form(ctx.form_any().await?)",
                    Arg::Path(_) => "wingfold_server::Path(ctx.path_params()?)",
                };
                let _ = write!(lets, "let __a{i} = {input}; ");
                format!("__a{i}")
            })
            .collect();
        let mut c = format!("routes::r{}::{name}({})", f.idx, args.join(", "));
        if fi.is_async {
            c += ".await";
        }
        if !lets.is_empty() {
            c = format!("{{ {lets}{c} }}");
        }
        if fi.result {
            c += "?";
        }
        c
    }

    /// The value of one prop the server gives a page component.
    fn prop_value(
        &mut self,
        comp: usize,
        p: &wingfold_rs::Prop,
        data: Option<&str>,
        children: Option<&str>,
        error: bool,
        what: &str,
    ) -> Option<String> {
        let path_of = |t: &Ty| -> Option<String> {
            match t {
                Ty::Struct(k) if k.starts_with("local::") => {
                    Some(format!("c::c{comp}::Local{}", &k["local::".len()..]))
                }
                Ty::Struct(k) => self.env.structs.get(k).map(|d| d.rust_path.clone()),
                _ => None,
            }
        };
        let inner = match &p.ty {
            Ty::Opt(t) => t.as_ref(),
            t => t,
        };
        let v = match p.name.as_str() {
            "data" => {
                let Some(d) = data else {
                    if p.optional || matches!(p.ty, Ty::Opt(_)) {
                        return Some(if p.wrapped() || matches!(p.ty, Ty::Opt(_)) {
                            "None".into()
                        } else {
                            "Default::default()".into()
                        });
                    }
                    self.problems.push(format!("{what}: the component takes data, but there is no load (write pub fn load in +page.rs / +layout.rs)"));
                    return None;
                };
                match inner {
                    Ty::Struct(k) if !k.starts_with("local::") => format!("&{d}"),
                    t => {
                        let Some(path) = path_of(t) else {
                            self.problems.push(format!("{what}: the type of data must be a struct (Data in $types, or {{ … }} written in the component)"));
                            return None;
                        };
                        format!("&wingfold_server::convert::<_, {path}>(&{d})")
                    }
                }
            }
            "params" | "error" => {
                let src = if p.name == "params" {
                    "__params"
                } else {
                    "__error"
                };
                if p.name == "error" && !error {
                    return Some("None".into());
                }
                let Some(path) = path_of(inner) else {
                    self.problems
                        .push(format!("{what}: write the type of {} as {{ … }}", p.name));
                    return None;
                };
                format!("&wingfold_server::convert::<_, {path}>(&{src})")
            }
            "form" => {
                let Some(path) = path_of(inner) else {
                    self.problems.push(format!(
                        "{what}: write the type of form as {{ … }} (the shape an action returns)"
                    ));
                    return None;
                };
                self.pre.push(format!("let __fc{comp}: Option<{path}> = __form_v.as_ref().map(|v| wingfold_server::convert(v));"));
                return Some(format!("__fc{comp}.as_ref()"));
            }
            "children" => match children {
                Some(c) => format!("&{c}"),
                None => return Some("None".into()),
            },
            _ if p.optional || matches!(p.ty, Ty::Opt(_)) => return Some("None".into()),
            other => {
                self.problems.push(format!("{what}: the server does not pass the prop `{other}` (use data, params, error or children)"));
                return None;
            }
        };
        Some(if p.wrapped() || matches!(p.ty, Ty::Opt(_)) {
            format!("Some({v})")
        } else {
            v
        })
    }

    /// `c::c3::render(&c::c3::Props { … }, r);`
    fn render(
        &mut self,
        comp: usize,
        data: Option<&str>,
        children: Option<&str>,
        error: bool,
        what: &str,
    ) -> String {
        let Some(sig) = self.env.signature(comp) else {
            return String::new();
        };
        let mut fields = Vec::new();
        for p in &sig.props {
            if let Some(v) = self.prop_value(comp, p, data, children, error, what) {
                fields.push(format!("{}: {v}", rust_field(&p.name)));
            }
        }
        fields.push("__p: std::marker::PhantomData".into());
        let pre: String = std::mem::take(&mut self.pre).join(" ");
        format!(
            "{{ {pre} c::c{comp}::render(&c::c{comp}::Props {{ {} }}, r); }}",
            fields.join(", ")
        )
    }

    /// The layouts' loads (`let __l0 = …;`), the page's, the props JSON, the render.
    /// `page_dir`: the page's folder (its +page.rs), None for an error page.
    fn view_body(
        &mut self,
        v: &ViewPlan,
        page_dir: Option<&str>,
        status: &str,
        view: &str,
        what: &str,
    ) -> String {
        let mut b = String::new();
        let mut layout_vars = Vec::new();
        for (j, (dir, _)) in v.layouts.iter().enumerate() {
            let var = match self
                .file(dir, Kind::Layout)
                .and_then(|f| self.call(f, "load", None))
            {
                Some(c) => {
                    let file = format!(
                        "app/routes/{}+layout.rs",
                        if dir.is_empty() {
                            String::new()
                        } else {
                            format!("{dir}/")
                        }
                    );
                    let _ = writeln!(b, "let __s = ctx.mark();\nlet __l{j} = {c};\nctx.span(__s, \"load-layout-{}\", \"load ({file})\");", j + 1);
                    Some(format!("__l{j}"))
                }
                None => None,
            };
            layout_vars.push(var);
        }
        let page_file = page_dir.and_then(|d| self.file(d, Kind::Page));
        // A form post: the action first, then the page with what it returned.
        b += "let mut __form: Option<String> = None;\nlet mut __failed = false;\nlet mut __status: u16 = 200;\n";
        if let Some(f) = page_file.filter(|f| !f.actions.is_empty()) {
            let mut arms = String::new();
            for (name, fi) in &f.actions {
                let c = self.call_fn(f, &format!("actions::{}", rust_field(name)), fi, None);
                let _ = writeln!(
                    arms,
                    "{} => {{ let __v = {c}; wingfold_server::to_json(&__v) }}",
                    rs_str(name)
                );
            }
            let _ = writeln!(
                b,
                "if ctx.method() == \"POST\" {{\nlet __name = wingfold_server::action_name(ctx);\nlet __s = ctx.mark();\nlet __r: wingfold_server::Result<String> = async {{ match __name.as_str() {{\n{arms}_ => Err(wingfold_server::error(404, format!(\"no action named \\\"{{}}\\\"\", __name))),\n}} }}.await;\nctx.span(__s, &format!(\"action-{{}}\", __name), format!(\"action ({{}})\", __name));\nlet (__j, __s, __f) = wingfold_server::action_result(ctx, __r)?;\n__status = __s;\n__failed = __f;\nif __j != \"null\" {{ __form = Some(__j); }}\n}}"
            );
        }
        let data = match page_file.and_then(|f| self.call(f, "load", None)) {
            Some(c) => {
                let file = format!(
                    "app/routes/{}+page.rs",
                    page_dir
                        .filter(|d| !d.is_empty())
                        .map(|d| format!("{d}/"))
                        .unwrap_or_default()
                );
                let _ = writeln!(b, "let __s = ctx.mark();\nlet __d = {c};\nctx.span(__s, \"load-page\", \"load ({file})\");");
                Some("__d".to_string())
            }
            None => None,
        };
        b += "let __sr = ctx.mark();\nlet mut __p = wingfold_server::Props::new(ctx);\n";
        if page_dir.is_none() {
            b += "__p.raw(\"error\", &wingfold_server::error_json(status, &message));\n";
        } else if data.is_some() {
            if page_file.is_some_and(|f| self.json_pages.contains(&f.idx)) {
                b += "__p.field_json(\"data\", &__d)?;\n";
            } else {
                b += "__p.field(\"data\", &__d)?;\n";
            }
        }
        if !v.layouts.is_empty() && (page_dir.is_some() || layout_vars.iter().any(Option::is_some))
        {
            let parts: Vec<String> = layout_vars
                .iter()
                .map(|v| match v {
                    Some(v) => format!("__p.json(&{v})?"),
                    None => "\"null\".to_string()".into(),
                })
                .collect();
            let _ = writeln!(
                b,
                "let __ld = format!(\"[{}]\", {});\n__p.raw(\"layoutData\", &__ld);",
                vec!["{}"; parts.len()].join(","),
                parts.join(", ")
            );
        }
        // The title: the page's, else the innermost layout's; the meta: layouts outermost first, then the page.
        let mut titles = Vec::new();
        if let Some(f) = page_file {
            if let Some(c) = self.call(f, "title", data.as_deref()) {
                titles.push((c, f.fns["title"].option));
            }
        }
        for (j, (dir, _)) in v.layouts.iter().enumerate().rev() {
            if let (Some(f), Some(var)) = (self.file(dir, Kind::Layout), &layout_vars[j]) {
                if let Some(c) = self.call(f, "title", Some(var)) {
                    titles.push((c, f.fns["title"].option));
                }
            }
        }
        for (c, option) in titles {
            let c = if option {
                c
            } else {
                format!("Some(({c}).into())")
            };
            let _ = writeln!(b, "if __p.title.is_none() {{ __p.title = {c}; }}");
        }
        if page_dir.is_none() {
            b += "if __p.title.is_none() { __p.title = Some(message.clone()); }\n";
        }
        for (j, (dir, _)) in v.layouts.iter().enumerate() {
            if let (Some(f), Some(var)) = (self.file(dir, Kind::Layout), &layout_vars[j]) {
                if let Some(c) = self.call(f, "meta", Some(var)) {
                    let _ = writeln!(b, "__p.add_meta({c});");
                }
            }
        }
        if let (Some(f), Some(d)) = (page_file, &data) {
            if let Some(c) = self.call(f, "meta", Some(d)) {
                let _ = writeln!(b, "__p.add_meta({c});");
            }
        }
        // links(), scripts(), jsonld(): the layouts' first, then the page's.
        for (name, add) in [
            ("links", "add_links"),
            ("scripts", "add_scripts"),
            ("jsonld", "add_jsonld"),
        ] {
            for (j, (dir, _)) in v.layouts.iter().enumerate() {
                if let (Some(f), Some(var)) = (self.file(dir, Kind::Layout), &layout_vars[j]) {
                    if let Some(c) = self.call(f, name, Some(var)) {
                        let _ = writeln!(b, "__p.{add}({c});");
                    }
                }
            }
            if let Some(f) = page_file {
                if let Some(c) = self.call(f, name, data.as_deref()) {
                    let _ = writeln!(b, "__p.{add}({c});");
                }
            }
        }
        if page_dir.is_some() {
            b += "__p.form = __form.clone();\n__p.failed = __failed && ctx.wants_data();\n";
        }
        b += "let __props = __p.finish();\n";
        let json_status = if page_dir.is_some() { "200" } else { status };
        let _ = writeln!(b, "if ctx.wants_data() {{ ctx.span(__sr, \"render\", \"data (JSON)\"); return Ok(wingfold_server::data_reply({json_status}, __props)); }}");
        b += "let __form_v: Option<wingfold_server::serde_json::Value> = __form.as_deref().and_then(|j| wingfold_server::serde_json::from_str(j).ok());\n";
        // `params` as a JSON value only when a component reads it (filled in below).
        let params_at = b.len();
        if page_dir.is_none() {
            b += "let __error = wingfold_server::serde_json::json!({ \"status\": status, \"message\": message });\n";
        }
        b += "let mut __r = wingfold_server::rt::R::new();\nlet __locale = wingfold_server::i18n::enter(ctx);\n{\nlet r = &mut __r;\n";
        // Inside out: the page, then each layout around what is inside it.
        let page_call = self.render(v.page, data.as_deref(), None, page_dir.is_none(), what);
        let mut inner = format!("let __c{} = |r: &mut wingfold_server::rt::R| {{ r.push(\"<!--[-->\"); {page_call} r.push(\"<!--]--><!---->\"); }};\n", v.layouts.len());
        let mut code = String::new();
        if v.layouts.is_empty() {
            code = format!("{page_call}\n");
            inner.clear();
        }
        for j in (0..v.layouts.len()).rev() {
            let call = self.render(
                v.layouts[j].1,
                layout_vars[j].as_deref(),
                Some(&format!("__c{}", j + 1)),
                page_dir.is_none(),
                what,
            );
            if j == 0 {
                code = format!("{inner}{call}\n");
            } else {
                inner += &format!("let __c{j} = |r: &mut wingfold_server::rt::R| {{ r.push(\"<!--[-->\"); {call} r.push(\"<!--]--><!---->\"); }};\n");
            }
        }
        if code.contains("__params") {
            b.insert_str(
                params_at,
                "let __params = wingfold_server::params_json(ctx);\n",
            );
        }
        b += &code;
        b += "}\n";
        let html_status = if page_dir.is_some() {
            "__status"
        } else {
            status
        };
        b += "ctx.span(__sr, \"render\", \"render (HTML)\");\n";
        let _ = writeln!(
            b,
            "Ok(wingfold_server::page(&SHELL, &{view}, {html_status}, __props, &__r.out))"
        );
        b
    }
}

fn rust_field(name: &str) -> String {
    const KW: &[&str] = &[
        "type", "match", "fn", "struct", "impl", "mod", "use", "ref", "move", "loop", "self",
        "super", "crate", "where", "async", "await", "dyn", "box", "trait", "enum", "static",
        "const", "let", "in", "for", "while", "if", "else", "return", "pub", "mut", "as", "break",
        "continue", "extern", "true", "false", "unsafe", "override", "priv", "macro", "abstract",
        "become", "do", "final", "typeof", "unsized", "virtual", "yield", "try", "gen",
    ];
    if KW.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_string()
    }
}

fn walk_files(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk_files(&p, root, out);
        } else {
            out.push(p.strip_prefix(root).unwrap().to_path_buf());
        }
    }
}

/// Everything: `$types.ts` in the route folders, the client in `$OUT_DIR/wf`, `$OUT_DIR/wf_app.rs`.
pub fn generate(app: &Path, out: &Path, title: &str) -> Result<(), String> {
    generate_with(app, out, title, None)
}

/// `generate`, for `wingfold kit dev` when `dev` is the URL of its reload stream.
pub fn generate_with(
    app: &Path,
    out: &Path,
    title: &str,
    dev: Option<String>,
) -> Result<(), String> {
    let routes_dir = app.join("routes");
    let mut found = Vec::new();
    find_rs(&routes_dir, &routes_dir, &mut found);
    if app.join("hooks.rs").is_file() {
        found.push((app.join("hooks.rs"), String::new(), Kind::Hooks));
    }
    let mut files = Vec::new();
    for (i, (p, dir, kind)) in found.into_iter().enumerate() {
        let f = parse_file(i, p, dir, kind)?;
        if matches!(kind, Kind::Hooks | Kind::Middleware) && !f.fns.contains_key("handle") {
            return Err(problem(
                &f.path,
                "write pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply>",
            ));
        }
        files.push(f);
    }

    let commands = commands::find(app)?;

    // Structs the components can read: pub structs (of the routes and of src/), their pub fields.
    let types = Types::new(&files, &app.parent().unwrap_or(app).join("src"));
    let mut env = Env {
        structs: HashMap::new(),
        types: HashMap::new(),
        module: HashMap::new(),
        sources: Vec::new(),
        sigs: RefCell::new(HashMap::new()),
    };
    for (fi, tf) in types.files.iter().enumerate() {
        for s in tf.structs.iter().filter(|s| s.public && !s.generic) {
            let fields = s
                .fields
                .iter()
                .filter(|fl| fl.public && !fl.skip)
                .filter_map(|fl| {
                    render_ty(&fl.ty, &types, fi).map(|(ty, num_cast)| Field {
                        ts: fl.ts_name(s),
                        rust: fl.rust.clone(),
                        ty,
                        num_cast,
                    })
                })
                .collect();
            let key = types.key(fi, &s.name);
            env.structs.insert(
                key.clone(),
                StructDef {
                    rust_path: key,
                    fields,
                },
            );
        }
    }
    // $types.ts per folder with a +page.rs or +layout.rs.
    let mut by_folder: BTreeMap<String, Vec<&RsFile>> = BTreeMap::new();
    for f in files
        .iter()
        .filter(|f| matches!(f.kind, Kind::Page | Kind::Layout))
    {
        by_folder.entry(f.dir.clone()).or_default().push(f);
    }
    for (dir, fs) in &by_folder {
        let (text, names) = types_ts(fs, &types)?;
        let file = routes_dir.join(dir).join("$types.ts");
        if names.is_empty() {
            // No structs: no file (one of ours from before goes).
            if std::fs::read_to_string(&file)
                .is_ok_and(|t| t.starts_with("// Generated by wingfold_build"))
            {
                let _ = std::fs::remove_file(&file);
            }
        } else {
            write_if_changed(&file, &text)?;
        }
        let comp_dir = if dir.is_empty() {
            "routes".to_string()
        } else {
            format!("routes/{dir}")
        };
        let map = env.types.entry(comp_dir).or_default();
        for (ts, key) in names {
            map.insert(ts, key);
        }
    }

    // app/$api.ts (before the client build: pages import it).
    let api_file = app.join("$api.ts");
    match api_ts(&files, &types)? {
        Some(text) => write_if_changed(&api_file, &text)?,
        None => {
            if std::fs::read_to_string(&api_file)
                .is_ok_and(|t| t.starts_with("// Written by wingfold_build"))
            {
                let _ = std::fs::remove_file(&api_file);
            }
        }
    }

    // The client, and what the server needs to know about it.
    let wf_out = out.join("wf");
    let mut opts = wingfold_kit::KitOptions::new(app, &wf_out, title);
    opts.rust = true;
    if let Some(url) = dev {
        opts.dev_reload = Some(url);
        opts.minify = false;
        opts.compress = false;
        opts.hash = false;
    }
    if let Err(problems) = wingfold_kit::build(&opts) {
        let mut msg = String::new();
        for p in problems {
            if let Some(m) = &p.message {
                let _ = writeln!(msg, "{}: {m}", p.file.display());
            }
            for d in &p.diagnostics {
                let _ = writeln!(
                    msg,
                    "{}",
                    diagnostic(&p.file.display().to_string(), &p.source, d)
                );
            }
        }
        return Err(msg);
    }
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(wf_out.join("rust.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let comps = manifest["components"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut scopes = Vec::new();
    for (k, c) in comps.iter().enumerate() {
        let rel = c["rel"].as_str().unwrap().to_string();
        env.sources.push(
            std::fs::read_to_string(wf_out.join("rust/src").join(&rel))
                .map_err(|e| e.to_string())?,
        );
        env.module.insert(rel, k);
        scopes.push(c["scope"].as_array().map(|a| {
            (
                a[0].as_str().unwrap().to_string(),
                a[1].as_str().unwrap().to_string(),
            )
        }));
    }
    let comp_of = |v: &serde_json::Value| -> Option<usize> {
        v.as_str().and_then(|r| env.module.get(r).copied())
    };

    // Which components the server renders: the views', and what they import.
    let mut roots: Vec<usize> = Vec::new();
    let view_of = |v: &serde_json::Value, page_key: &str| -> Option<ViewPlan> {
        let page = comp_of(&v[page_key])?;
        let layouts = v["layouts"]
            .as_array()?
            .iter()
            .filter_map(|l| Some((l["dir"].as_str()?.to_string(), comp_of(&l["component"])?)))
            .collect();
        Some(ViewPlan { layouts, page })
    };
    let routes = manifest["routes"].as_array().cloned().unwrap_or_default();
    let errors = manifest["errors"].as_array().cloned().unwrap_or_default();
    for v in routes.iter().chain(&errors) {
        if let Some(p) = view_of(v, "page") {
            roots.push(p.page);
            roots.extend(p.layouts.iter().map(|(_, c)| *c));
        }
    }
    let mut compiled: BTreeMap<usize, String> = BTreeMap::new();
    let mut queue = roots;
    let mut problems = Vec::new();
    while let Some(k) = queue.pop() {
        if compiled.contains_key(&k) {
            continue;
        }
        let rel = env
            .module
            .iter()
            .find(|(_, v)| **v == k)
            .map(|(r, _)| r.clone())
            .unwrap();
        let w = CompWorld {
            env: &env,
            dir: dir_of(&rel),
            deps: RefCell::new(Vec::new()),
        };
        let o = wingfold_rs::compile(&env.sources[k], &w);
        let file = app.join(&rel).display().to_string();
        for d in &o.diagnostics {
            problems.push(diagnostic(&file, &env.sources[k], d));
        }
        let mut code = o.code;
        if let Some((from, to)) = &scopes[k] {
            code = code.replace(from.as_str(), to);
        }
        compiled.insert(k, code);
        queue.extend(w.deps.into_inner());
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }

    let (json_code, json_pages) = json_impls(&files, &types);
    let mut g = Gen {
        env: &env,
        files: &files,
        by_dir: files
            .iter()
            .enumerate()
            .map(|(i, f)| ((f.dir.clone(), f.kind), i))
            .collect(),
        out: String::new(),
        problems: Vec::new(),
        pre: Vec::new(),
        json_pages,
    };
    let mut o = String::new();
    o +=
        "// Generated by wingfold_build: the routes, the components and the handlers of the app.\n";
    o += "#[allow(clippy::all, unused_imports, unused_variables, unused_mut, non_snake_case, dead_code)]\npub mod __wf {\n";
    o += "use wingfold_server::{Reply, Ctx, BoxFuture};\n";
    o += &json_code;
    o += "pub mod routes {\n";
    for f in &files {
        let _ = writeln!(
            o,
            "#[path = {}]\npub mod r{};",
            rs_str(&f.path.display().to_string()),
            f.idx
        );
    }
    o += "}\n";
    o += &commands::modules(&commands);
    o += "pub mod c {\n";
    for (k, code) in &compiled {
        let _ = writeln!(o, "pub mod c{k} {{\nuse wingfold_server::rt::{{self, R}};\nuse std::borrow::Cow;\n{code}}}");
    }
    o += "}\n";
    // The structs the components read (only those: a struct of src/ outside the module tree has no path).
    let all_code: String = compiled.values().cloned().collect();
    for k in env
        .structs
        .keys()
        .filter(|k| all_code.contains(&env.structs[*k].rust_path))
    {
        let _ = writeln!(
            o,
            "impl wingfold_server::rt::Struct for {} {{}}",
            env.structs[k].rust_path
        );
    }
    let shell = format!(
        "pub static SHELL: wingfold_server::Shell = wingfold_server::Shell {{ title: {}, runtime: {}, routes: {}, dev: {}, css: {} }};\n",
        rs_str(manifest["title"].as_str().unwrap_or("Wingfold")),
        rs_str(manifest["runtime"].as_str().unwrap()),
        rs_str(manifest["routes_module"].as_str().unwrap()),
        match manifest["dev"].as_str() {
            Some(d) => format!("Some({})", rs_str(d)),
            None => "None".into(),
        },
        css_expr(&manifest["css"]),
    );
    o += &shell;

    // Error pages.
    for (k, e) in errors.iter().enumerate() {
        let Some(plan) = view_of(e, "page") else {
            continue;
        };
        let _ = writeln!(
            o,
            "static EVIEW{k}: wingfold_server::View = wingfold_server::View::new({}, {}, None);",
            str_slice(&e["client"]),
            str_slice(&e["preload"])
        );
        let what = format!(
            "routes/{}+error.wf",
            e["dir"]
                .as_str()
                .map(|d| if d.is_empty() {
                    String::new()
                } else {
                    format!("{d}/")
                })
                .unwrap_or_default()
        );
        let body = g.view_body(&plan, None, "status", &format!("EVIEW{k}"), &what);
        let bare = {
            let call = g.render(plan.page, None, None, true, &what);
            format!(
                "if ctx.wants_data() {{ return Reply::json(status, format!(\"{{{{\\\"error\\\":{{}},\\\"bare\\\":true}}}}\", wingfold_server::error_json(status, &message))); }}\nlet __params = wingfold_server::params_json(ctx);\nlet __error = wingfold_server::serde_json::json!({{ \"status\": status, \"message\": message }});\nlet mut __p = wingfold_server::Props::new(ctx);\n__p.raw(\"error\", &wingfold_server::error_json(status, &message));\n__p.title = Some(message.clone());\nlet __props = __p.finish();\nlet mut __r = wingfold_server::rt::R::new();\nlet __locale = wingfold_server::i18n::enter(ctx);\n{{ let r = &mut __r; {call} }}\nwingfold_server::bare_page(&SHELL, &EVIEW{k}, status, __props, &__r.out)"
            )
        };
        let _ = writeln!(
            o,
            "fn err{k}<'c>(ctx: &'c mut Ctx, status: u16, message: String) -> BoxFuture<'c, Reply> {{\nBox::pin(async move {{\nlet res: wingfold_server::Result<Reply> = async {{\n{body}}}.await;\nmatch res {{\nOk(r) => r,\nErr(_) => {{\n{bare}\n}}\n}}\n}})\n}}"
        );
    }

    // app/hooks.rs and +middleware.rs: their `handle`, as the server calls it.
    for f in files
        .iter()
        .filter(|f| matches!(f.kind, Kind::Hooks | Kind::Middleware))
    {
        let c = g.call(f, "handle", None).unwrap();
        let _ = writeln!(
            o,
            "fn mw{}<'c>(ctx: &'c mut Ctx, next: wingfold_server::Next) -> BoxFuture<'c, wingfold_server::Result<Reply>> {{\nBox::pin(async move {{ wingfold_server::IntoReply::into_reply({}) }})\n}}",
            f.idx,
            c.trim_end_matches('?')
        );
    }
    let hooks: Vec<String> = files
        .iter()
        .filter(|f| f.kind == Kind::Hooks)
        .map(|f| format!("mw{}", f.idx))
        .collect();
    let _ = writeln!(
        o,
        "static HOOKS: [wingfold_server::Handle; {}] = [{}];",
        hooks.len(),
        hooks.join(", ")
    );
    // Their files, for the `wingfold kit dev` timeline.
    let around_names_of = |dir: &str| -> Vec<String> {
        let mut names: Vec<String> = hooks.iter().map(|_| "app/hooks.rs".to_string()).collect();
        let segs: Vec<&str> = dir.split('/').filter(|x| !x.is_empty()).collect();
        for i in 0..=segs.len() {
            let d = segs[..i].join("/");
            if files
                .iter()
                .any(|f| f.kind == Kind::Middleware && f.dir == d)
            {
                names.push(format!(
                    "app/routes/{}+middleware.rs",
                    if d.is_empty() {
                        String::new()
                    } else {
                        format!("{d}/")
                    }
                ));
            }
        }
        names
    };
    let around_of = |dir: &str| -> Vec<String> {
        let mut chain = hooks.clone();
        let mut d = String::new();
        let segs: Vec<&str> = dir.split('/').filter(|x| !x.is_empty()).collect();
        for i in 0..=segs.len() {
            if i > 0 {
                d = segs[..i].join("/");
            }
            if let Some(f) = files
                .iter()
                .find(|f| f.kind == Kind::Middleware && f.dir == d)
            {
                chain.push(format!("mw{}", f.idx));
            }
        }
        chain
    };

    // Routes.
    let mut table = Vec::new();
    for (i, r) in routes.iter().enumerate() {
        let path = r["path"].as_str().unwrap();
        let dir = r["dir"].as_str().unwrap_or("");
        let err = match r["error"].as_u64() {
            Some(k) => format!("Some(err{k})"),
            None => "None".into(),
        };
        if r["socket"].as_bool() == Some(true) {
            let Some(f) = g.file(dir, Kind::Socket) else {
                continue;
            };
            // Accepted at the end of hooks and middleware: 101.
            let _ = writeln!(o, "fn route{i}<'c>(ctx: &'c mut Ctx) -> BoxFuture<'c, Reply> {{ Box::pin(async {{ Reply::empty(101) }}) }}");
            let call = |name: &str, args: &str| -> Option<String> {
                let (is_async, _, _) = f.socket_fns.get(name)?;
                Some(format!(
                    "routes::r{}::{name}({args}){}",
                    f.idx,
                    if *is_async { ".await" } else { "" }
                ))
            };
            let open = match call("open", "ws") {
                Some(c) => {
                    let _ = writeln!(o, "fn sopen{i}<'s>(ws: &'s mut wingfold_server::socket::Socket) -> BoxFuture<'s, wingfold_server::Result<()>> {{ Box::pin(async move {{ wingfold_server::socket::Done::done({c}) }}) }}");
                    format!("Some(sopen{i})")
                }
                None => "None".into(),
            };
            let message = match f.socket_fns.get("message") {
                Some(_) => {
                    // The message's type: the one `message` takes (inferred).
                    let c = call("message", "ws, __m").unwrap();
                    let _ = writeln!(o, "fn smsg{i}<'s>(ws: &'s mut wingfold_server::socket::Socket, __t: String) -> BoxFuture<'s, wingfold_server::Result<()>> {{ Box::pin(async move {{ let Some(__m) = wingfold_server::socket::parse(ws, &__t) else {{ return Ok(()) }}; wingfold_server::socket::Done::done({c}) }}) }}");
                    format!("Some(smsg{i})")
                }
                None => "None".into(),
            };
            let close = match f.socket_fns.get("close") {
                Some((_, _, args)) => {
                    let c = call(
                        "close",
                        if args.len() >= 2 {
                            "ws, __code, __reason"
                        } else {
                            "ws"
                        },
                    )
                    .unwrap();
                    let _ = writeln!(o, "fn sclose{i}<'s>(ws: &'s mut wingfold_server::socket::Socket, __code: u16, __reason: String) -> BoxFuture<'s, ()> {{ Box::pin(async move {{ let _ = wingfold_server::socket::Done::done({c}); }}) }}");
                    format!("Some(sclose{i})")
                }
                None => "None".into(),
            };
            let _ = writeln!(o, "static SOCKET{i}: wingfold_server::socket::Handlers = wingfold_server::socket::Handlers {{ open: {open}, message: {message}, close: {close} }};");
        } else if r["server"].as_bool() == Some(true) {
            let Some(f) = g.file(dir, Kind::Server) else {
                continue;
            };
            let mut arms = String::new();
            for (m, name) in [
                ("GET\" | \"HEAD", "get"),
                ("POST", "post"),
                ("PUT", "put"),
                ("PATCH", "patch"),
                ("DELETE", "delete"),
            ] {
                if let Some(c) = g.call(f, name, None) {
                    let c = c.trim_end_matches('?').to_string();
                    let up = name.to_uppercase();
                    let _ = writeln!(arms, "\"{m}\" => {{ let __s = ctx.mark(); let __r = wingfold_server::IntoReply::into_reply({c}); ctx.span(__s, \"api-{up}\", \"{up} handler\"); __r }}");
                }
            }
            let _ = writeln!(
                o,
                "fn route{i}<'c>(ctx: &'c mut Ctx) -> BoxFuture<'c, Reply> {{\nBox::pin(async move {{\nlet res: wingfold_server::Result<Reply> = async {{\nmatch ctx.method() {{\n{arms}_ => Ok(Reply::text(405, \"Method Not Allowed\")),\n}}\n}}.await;\nmatch res {{ Ok(r) => r, Err(e) => wingfold_server::caught(ctx, e, false, None).await }}\n}})\n}}"
            );
        } else {
            let Some(plan) = view_of(r, "page") else {
                continue;
            };
            let _ = writeln!(
                o,
                "static VIEW{i}: wingfold_server::View = wingfold_server::View::new({}, {}, {});",
                str_slice(&r["client"]),
                str_slice(&r["preload"]),
                css_expr(&r["css"])
            );
            let what = format!(
                "routes/{}+page.wf",
                if dir.is_empty() {
                    String::new()
                } else {
                    format!("{dir}/")
                }
            );
            let body = g.view_body(&plan, Some(dir), "200", &format!("VIEW{i}"), &what);
            let posts = g
                .file(dir, Kind::Page)
                .is_some_and(|f| !f.actions.is_empty());
            let check = if posts {
                "if !matches!(ctx.method(), \"GET\" | \"HEAD\" | \"POST\") { return Reply::not_allowed(\"GET, HEAD, POST\"); }"
            } else {
                "if !matches!(ctx.method(), \"GET\" | \"HEAD\") { return Reply::not_allowed(\"GET, HEAD\"); }"
            };
            let _ = writeln!(
                o,
                "fn route{i}<'c>(ctx: &'c mut Ctx) -> BoxFuture<'c, Reply> {{\nBox::pin(async move {{\n{check}\nlet res: wingfold_server::Result<Reply> = async {{\n{body}}}.await;\nmatch res {{ Ok(r) => r, Err(e) => wingfold_server::caught(ctx, e, true, {err}).await }}\n}})\n}}"
            );
        }
        let around = around_of(dir);
        let _ = writeln!(
            o,
            "static AROUND{i}: [wingfold_server::Handle; {}] = [{}];",
            around.len(),
            around.join(", ")
        );
        let names = around_names_of(dir);
        let _ = writeln!(
            o,
            "static AROUND_NAMES{i}: [&str; {}] = [{}];",
            names.len(),
            names
                .iter()
                .map(|n| rs_str(n))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let is_socket = r["socket"].as_bool() == Some(true);
        let page = r["server"].as_bool() != Some(true) && !is_socket;
        // CACHE / PRERENDER: the page's, else the nearest layout's.
        let segs: Vec<&str> = dir.split('/').filter(|x| !x.is_empty()).collect();
        let nearest = |name: &str| -> Option<String> {
            if let Some(f) = g.file(dir, Kind::Page).filter(|f| f.consts.contains(name)) {
                return Some(format!("routes::r{}::{name}", f.idx));
            }
            (0..=segs.len()).rev().find_map(|n| {
                g.file(&segs[..n].join("/"), Kind::Layout)
                    .filter(|f| f.consts.contains(name))
                    .map(|f| format!("routes::r{}::{name}", f.idx))
            })
        };
        let cache = match nearest("CACHE").filter(|_| page) {
            Some(c) => format!("Some({c})"),
            None => "None".into(),
        };
        let prerender = match nearest("PRERENDER").filter(|_| page) {
            Some(c) => {
                let entries = match g
                    .file(dir, Kind::Page)
                    .and_then(|f| f.fns.get("entries").map(|_| f.idx))
                {
                    Some(idx) => format!("wingfold_server::entries_of(routes::r{idx}::entries())"),
                    None if path.contains(':') => {
                        g.problems.push(format!("routes/{dir}/+page.rs: to prerender a page with parameters, list their values in pub fn entries()"));
                        "Vec::new()".into()
                    }
                    None => "vec![Vec::new()]".into(),
                };
                if g.file(dir, Kind::Page)
                    .is_some_and(|f| !f.actions.is_empty())
                {
                    g.problems.push(format!(
                        "routes/{dir}/+page.rs: a page with form actions cannot be prerendered"
                    ));
                }
                let _ = writeln!(
                    o,
                    "fn entries{i}() -> Vec<Vec<(String, String)>> {{ {entries} }}"
                );
                format!("if {c} {{ Some(entries{i}) }} else {{ None }}")
            }
            None => "None".into(),
        };
        table.push(format!(
            "wingfold_server::Route {{ path: {}, handler: route{i}, around: &AROUND{i}, around_names: &AROUND_NAMES{i}, page: {page}, error: {}, cache: {cache}, prerender: {prerender}, socket: {} }}",
            rs_str(path),
            if page { err.clone() } else { "None".into() },
            if is_socket { format!("Some(&SOCKET{i})") } else { "None".into() }
        ));
    }
    if !g.problems.is_empty() {
        return Err(g.problems.join("\n"));
    }
    let _ = writeln!(
        o,
        "static ROUTES: [wingfold_server::Route; {}] = [\n{}\n];",
        table.len(),
        table.join(",\n")
    );

    // The client files and app/static, in the binary.
    let client = wf_out.join("client");
    let mut list = Vec::new();
    walk_files(&client, &client, &mut list);
    let mut entries = Vec::new();
    for rel in &list {
        let name = rel.to_string_lossy().replace('\\', "/");
        if name.ends_with(".br")
            || name.ends_with(".gz")
            || name == "_headers"
            || name == ".assetsignore"
        {
            continue;
        }
        let abs = client.join(rel);
        let side = |ext: &str| -> String {
            let mut p = abs.clone().into_os_string();
            p.push(ext);
            let p = PathBuf::from(p);
            if p.is_file() {
                format!("Some(include_bytes!({}))", rs_str(&p.display().to_string()))
            } else {
                "None".into()
            }
        };
        entries.push(format!(
            "wingfold_server::File {{ path: {}, body: include_bytes!({}), br: {}, gz: {} }}",
            rs_str(&format!("/{name}")),
            rs_str(&abs.display().to_string()),
            side(".br"),
            side(".gz")
        ));
    }
    let _ = writeln!(
        o,
        "static FILES: [wingfold_server::File; {}] = [\n{}\n];",
        entries.len(),
        entries.join(",\n")
    );
    // app/wf.json "env": the Env struct, read and checked once (app() asks for it at start).
    let env = wingfold_kit::env_for_rust(app)?;
    let env_check = if let Some((specs, publics)) = &env {
        let mut fields = String::new();
        for (name, spec) in specs {
            let t = match spec["type"].as_str().unwrap_or("string") {
                "int" => "i64",
                "number" => "f64",
                "boolean" => "bool",
                _ => "String",
            };
            let optional =
                spec["optional"].as_bool() == Some(true) && spec.get("default").is_none();
            let t = if optional {
                format!("Option<{t}>")
            } else {
                t.to_string()
            };
            let _ = writeln!(fields, "    pub {name}: {t},");
        }
        let _ = writeln!(
            o,
            "/// The environment variables of app/wf.json \"env\", checked when the server starts.\n#[derive(wingfold_server::serde::Deserialize)]\n#[serde(crate = \"wingfold_server::serde\")]\n#[allow(non_snake_case)]\npub struct Env {{\n{fields}}}\nstatic ENV: std::sync::OnceLock<Env> = std::sync::OnceLock::new();\n/// `crate::env().NAME`\npub fn env() -> &'static Env {{\nENV.get_or_init(|| wingfold_server::env::read({}, {}))\n}}",
            rs_str(&serde_json::Value::Object(specs.clone()).to_string()),
            rs_str(&serde_json::Value::Object(publics.clone()).to_string())
        );
        "let _ = env();\n"
    } else {
        ""
    };
    // app/wf.json "csrf": false, or { "allow": [origins] }.
    let cfg: serde_json::Value = std::fs::read_to_string(app.join("wf.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let csrf_on = cfg["csrf"].as_bool() != Some(false);
    let csrf_allow: Vec<String> = cfg["csrf"]["allow"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(rs_str).collect())
        .unwrap_or_default();
    let csrf_allow = csrf_allow.join(", ");
    // app/wf.json "i18n": the messages, in the binary.
    let i18n = match wingfold_kit::i18n_for_rust(app)? {
        Some(v) => {
            let _ = writeln!(o, "static I18N: std::sync::LazyLock<wingfold_server::i18n::I18n> = std::sync::LazyLock::new(|| wingfold_server::i18n::I18n::from_json({}));", rs_str(&v.to_string()));
            "Some(&*I18N)"
        }
        None => "None",
    };
    // app/wf.json "openapi": the document, made now, served at its path (and Swagger UI at "docs").
    let openapi = match cfg.get("openapi").filter(|v| v.is_object()) {
        Some(c) => {
            let doc = openapi_doc(&files, &types, c);
            let path = c["path"].as_str().unwrap_or("/openapi.json");
            let docs = match c["docs"].as_str() {
                Some(d) => format!("Some({})", rs_str(d)),
                None => "None".into(),
            };
            format!(
                "Some(wingfold_server::OpenApi {{ path: {}, json: {}, docs: {docs}, title: {} }})",
                rs_str(path),
                rs_str(&doc.to_string()),
                rs_str(c["title"].as_str().unwrap_or("API"))
            )
        }
        None => "None".into(),
    };
    o += &commands::table(&commands);
    let timezone = rs_str(&wingfold_kit::commands::timezone(app)?);
    let not_found = match manifest["not_found"].as_u64() {
        Some(k) => format!("Some(err{k})"),
        None => "None".into(),
    };
    let _ = writeln!(
        o,
        "/// The app: `wingfold_server::serve(app())`, or `wingfold_server::router(app())` for axum.\npub fn app() -> wingfold_server::App {{\n{env_check}wingfold_server::App {{ routes: &ROUTES, not_found: {not_found}, hooks: &HOOKS, files: &FILES, csrf: {csrf_on}, csrf_allow: &[{csrf_allow}], i18n: {i18n}, openapi: {openapi}, dev: SHELL.dev.is_some(), commands: &COMMANDS, timezone: {timezone} }}\n}}\n}}\npub use __wf::app;{}",
        if env.is_some() { "\npub use __wf::{env, Env};" } else { "" }
    );
    let _ = &g.out;
    write_if_changed(&out.join("wf_app.rs"), &o)
}

fn diagnostic(file: &str, source: &str, d: &wingfold_ir::Diagnostic) -> String {
    let (line, col) = wingfold_syntax::line_col(source, d.span.start);
    let mut s = format!("{file}:{line}:{col}: error[{}]: {}", d.code, d.message);
    if let Some(text) = source.lines().nth(line.saturating_sub(1)) {
        let _ = write!(s, "\n  {line:>4} | {text}");
    }
    if let Some(h) = &d.help {
        let _ = write!(s, "\n       = help: {h}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths() {
        assert_eq!(rename_case("created_at", Some("camelCase")), "createdAt");
        assert_eq!(rename_case("created_at", None), "created_at");
        assert_eq!(join_rel("routes/users", "../../lib/Card.wf"), "lib/Card.wf");
        assert_eq!(join_rel("routes", "./$types"), "routes/$types");
    }

    #[test]
    fn types_from_structs() {
        let src = r#"
            use serde::Serialize;
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            pub struct Data { pub user_name: String, pub posts: Vec<Post>, pub score: Option<i64>, #[serde(skip)] pub secret: String }
            #[derive(Serialize)]
            pub struct Post { pub title: String, pub likes: i32 }
            pub async fn load(ctx: &mut Ctx) -> Result<Data> { todo!() }
            pub fn title(d: &Data) -> String { d.user_name.clone() }
        "#;
        let dir = std::env::temp_dir().join(format!("wf_build_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("+page.rs");
        std::fs::write(&p, src).unwrap();
        let f = parse_file(0, p, String::new(), Kind::Page).unwrap();
        assert!(f.fns["load"].is_async && f.fns["load"].result);
        assert!(matches!(f.fns["title"].args[..], [Arg::Data]));
        let types = Types::new(std::slice::from_ref(&f), &dir.join("src"));
        let (ts, names) = types_ts(&[&f], &types).unwrap();
        assert!(ts.contains("export interface Data {\n  userName: string;\n  posts: Post[];\n  score: number | null;\n}"), "{ts}");
        assert!(
            ts.contains("export interface Post {\n  title: string;\n  likes: number;\n}"),
            "{ts}"
        );
        assert_eq!(names.len(), 2);
    }
}
