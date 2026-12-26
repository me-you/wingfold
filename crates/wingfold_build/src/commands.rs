//! app/commands/<name>.rs: `pub async fn run(cmd: Command, args: Args) -> Result<()>` (either argument may
//! be left out), with `pub const DESCRIPTION` and `pub const SCHEDULE`. The names and schedules are those of
//! the TypeScript commands (wingfold_kit::commands); wingfold_server::command runs them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use syn::{FnArg, Item, Type};

use crate::{last_ident, parse_types, problem, rs_str};

pub(crate) struct Command {
    path: PathBuf,
    name: String,
    description: Option<String>,
    schedule: Option<String>,
    is_async: bool,
    /// The arguments of `run`, in its order: true for the `Command`, false for the struct.
    params: Vec<bool>,
    args: Option<String>,
    /// The `wingfold_server::command::Arg` of each field.
    fields: Vec<String>,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

pub(crate) fn find(app: &Path) -> Result<Vec<Command>, String> {
    let mut files = Vec::new();
    walk(&app.join("commands"), &mut files);
    let mut out = Vec::new();
    for path in files {
        let rel = path.strip_prefix(app).unwrap_or(&path);
        match wingfold_kit::commands::name_of(rel) {
            None => {}
            Some(Err(e)) => return Err(problem(&path, e)),
            Some(Ok(name)) => out.push(read(&path, name)?),
        }
    }
    Ok(out)
}

fn text(e: &syn::Expr) -> Option<String> {
    match e {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(s),
            ..
        }) => Some(s.value()),
        _ => None,
    }
}

/// The `///` comment, in one line.
fn doc(attrs: &[syn::Attribute]) -> String {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => text(&nv.value).map(|t| t.trim().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How an argument of this type is written: its Kind, and whether it may be left out.
fn kind(ty: &Type) -> (&'static str, bool) {
    let name = |t: &Type| last_ident(t).map(|(n, a)| (n, a.into_iter().next()));
    let number = |n: &str| {
        matches!(
            n,
            "u8" | "u16"
                | "u32"
                | "u64"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "isize"
                | "f32"
                | "f64"
        )
    };
    match name(ty) {
        Some((n, _)) if n == "bool" => ("Flag", true),
        Some((n, _)) if number(&n) => ("Number", false),
        Some((n, Some(inner))) if n == "Option" => (kind(&inner).0, true),
        Some((n, Some(inner))) if n == "Vec" => match name(&inner) {
            Some((n, _)) if number(&n) => ("Numbers", true),
            _ => ("Texts", true),
        },
        _ => ("Text", false),
    }
}

fn read(path: &Path, name: String) -> Result<Command, String> {
    const SHAPE: &str = "write pub async fn run(cmd: Command, args: Args) -> Result<()> (or without cmd or args), with struct Args in the same file; for a file that is not a command, start its name with _";
    let src = std::fs::read_to_string(path).map_err(|e| problem(path, e))?;
    let file = syn::parse_file(&src).map_err(|e| problem(path, e))?;
    let (structs, _, _) = parse_types(&file);
    let mut c = Command {
        path: path.to_path_buf(),
        name,
        description: None,
        schedule: None,
        is_async: false,
        params: Vec::new(),
        args: None,
        fields: Vec::new(),
    };
    let mut found = false;
    for item in &file.items {
        match item {
            Item::Const(k) if k.ident == "DESCRIPTION" || k.ident == "SCHEDULE" => {
                let Some(t) = text(&k.expr) else {
                    return Err(problem(path, format!("{} must be a plain string (pub const {}: &str = \"…\";): build.rs reads it without running it", k.ident, k.ident)));
                };
                if k.ident == "SCHEDULE" {
                    wingfold_kit::commands::check(&t).map_err(|e| problem(path, e))?;
                    c.schedule = Some(t);
                } else {
                    c.description = Some(t);
                }
            }
            Item::Fn(f) if f.sig.ident == "run" && matches!(f.vis, syn::Visibility::Public(_)) => {
                found = true;
                c.is_async = f.sig.asyncness.is_some();
                for a in &f.sig.inputs {
                    let ty = match a {
                        FnArg::Typed(t) => last_ident(&t.ty).map(|(n, _)| n),
                        _ => None,
                    };
                    match ty {
                        Some(n) if n == "Command" && !c.params.contains(&true) => {
                            c.params.push(true)
                        }
                        Some(n) if c.args.is_none() && structs.iter().any(|s| s.name == n) => {
                            c.params.push(false);
                            c.args = Some(n);
                        }
                        _ => return Err(problem(path, SHAPE)),
                    }
                }
            }
            _ => {}
        }
    }
    if !found {
        return Err(problem(path, SHAPE));
    }
    if let Some(s) = c
        .args
        .as_ref()
        .and_then(|n| structs.iter().find(|s| s.name == *n))
    {
        if !s.public {
            return Err(problem(
                path,
                format!("struct {} must be pub (build.rs's code reads it)", s.name),
            ));
        }
        let docs = file.items.iter().find_map(|i| match i {
            Item::Struct(x) if x.ident == s.name => Some(
                x.fields
                    .iter()
                    .map(|f| doc(&f.attrs))
                    .collect::<Vec<String>>(),
            ),
            _ => None,
        });
        for (i, f) in s.fields.iter().enumerate() {
            let (kind, optional) = kind(&f.ty);
            let help = docs
                .as_ref()
                .and_then(|d| d.get(i).cloned())
                .unwrap_or_default();
            c.fields.push(format!(
                "wingfold_server::command::Arg {{ flag: {}, field: {}, kind: wingfold_server::command::Kind::{kind}, required: {}, doc: {} }}",
                rs_str(&f.rust.trim_start_matches("r#").replace('_', "-")),
                rs_str(&f.ts_name(s)),
                !optional && !f.has_default,
                rs_str(&help),
            ));
        }
    }
    Ok(c)
}

/// The module of each command's file.
pub(crate) fn modules(commands: &[Command]) -> String {
    let mut o = String::from("pub mod commands {\n");
    for (i, c) in commands.iter().enumerate() {
        let _ = writeln!(
            o,
            "#[path = {}]\npub mod c{i};",
            rs_str(&c.path.display().to_string())
        );
    }
    o + "}\n"
}

/// `static COMMANDS`, for `App`.
pub(crate) fn table(commands: &[Command]) -> String {
    let mut o = String::new();
    let option = |s: &Option<String>| match s {
        Some(s) => format!("Some({})", rs_str(s)),
        None => "None".into(),
    };
    let mut entries = Vec::new();
    for (i, c) in commands.iter().enumerate() {
        let read = match &c.args {
            Some(t) => format!(
                "let args = match wingfold_server::command::args::<commands::c{i}::{t}>(v) {{ Ok(a) => a, Err(e) => return Err(e) }};"
            ),
            None => "let _ = v;".into(),
        };
        let params: Vec<&str> = c
            .params
            .iter()
            .map(|cmd| if *cmd { "cmd" } else { "args" })
            .collect();
        let _ = writeln!(
            o,
            "fn check_command{i}(v: wingfold_server::serde_json::Value) -> std::result::Result<(), wingfold_server::command::Failure> {{ {read} Ok(()) }}\nfn command{i}(cmd: wingfold_server::command::Command, v: wingfold_server::serde_json::Value) -> BoxFuture<'static, std::result::Result<(), wingfold_server::command::Failure>> {{\nBox::pin(async move {{ {read} wingfold_server::command::Outcome::outcome(commands::c{i}::run({}){}) }})\n}}",
            params.join(", "),
            if c.is_async { ".await" } else { "" }
        );
        entries.push(format!(
            "wingfold_server::command::Entry {{ name: {}, description: {}, schedule: {}, args: &[{}], check: check_command{i}, run: command{i} }}",
            rs_str(&c.name),
            option(&c.description),
            option(&c.schedule),
            c.fields.join(", ")
        ));
    }
    let _ = writeln!(
        o,
        "static COMMANDS: [wingfold_server::command::Entry; {}] = [\n{}\n];",
        entries.len(),
        entries.join(",\n")
    );
    o
}
