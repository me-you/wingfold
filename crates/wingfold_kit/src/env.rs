//! Typed environment variables, declared in `app/wf.json`:
//!
//! ```json
//! { "env": {
//!     "SESSION_SECRET": { "min": 32 },
//!     "DATABASE_URL": { "type": "url", "optional": true },
//!     "TODO_LIMIT": { "type": "int", "default": 20, "min": 1, "max": 100 },
//!     "PUBLIC_SITE_NAME": { "public": true, "default": "Wingfold demo" }
//! } }
//! ```
//!
//! The build writes two modules next to it:
//! - `app/$env.server.ts`: the server's variables, read when the server starts
//!   (process.env, Deno.env, the Workers env) and checked; a missing or wrong
//!   one stops it with the list. Server only (`*.server.ts`): a module the
//!   browser runs may not import it (the build stops).
//! - `app/$env.ts`: the `public` ones, fixed at build time (from the build's
//!   environment, then `app/.env`, then `default`): for the browser too.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

const TYPES: [&str; 6] = ["string", "int", "number", "boolean", "url", "enum"];

/// `KEY=value` lines of `app/.env` (`#` comments, optional quotes).
pub fn dotenv(app: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(app.join(".env")) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        let v = if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')))
        {
            &v[1..v.len() - 1]
        } else {
            v
        };
        out.insert(k.trim().to_string(), v.to_string());
    }
    out
}

fn ts_type(spec: &Map<String, Value>) -> String {
    let base = match spec.get("type").and_then(Value::as_str).unwrap_or("string") {
        "int" | "number" => "number".to_string(),
        "boolean" => "boolean".to_string(),
        "enum" => spec["values"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_else(|| "string".into()),
        _ => "string".to_string(),
    };
    if spec.get("optional").and_then(Value::as_bool) == Some(true) && spec.get("default").is_none()
    {
        format!("{base} | undefined")
    } else {
        base
    }
}

/// A value from the environment (text), checked and typed as the spec says.
fn parse(name: &str, raw: &str, spec: &Map<String, Value>) -> Result<Value, String> {
    let num = |k: &str| spec.get(k).and_then(Value::as_f64);
    let range = |n: f64, what: &str| -> Result<(), String> {
        if let Some(m) = num("min") {
            if n < m {
                return Err(format!("{name}: the {what} must be at least {m}"));
            }
        }
        if let Some(m) = num("max") {
            if n > m {
                return Err(format!("{name}: the {what} must be at most {m}"));
            }
        }
        Ok(())
    };
    match spec.get("type").and_then(Value::as_str).unwrap_or("string") {
        "int" => {
            let n: i64 = raw
                .trim()
                .parse()
                .map_err(|_| format!("{name} must be an integer ({raw:?})"))?;
            range(n as f64, "value")?;
            Ok(Value::from(n))
        }
        "number" => {
            let n: f64 = raw
                .trim()
                .parse()
                .ok()
                .filter(|n: &f64| n.is_finite())
                .ok_or(format!("{name} must be a number ({raw:?})"))?;
            range(n, "value")?;
            Ok(Value::from(n))
        }
        "boolean" => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" | "" => Ok(Value::Bool(false)),
            _ => Err(format!("{name} must be true or false ({raw:?})")),
        },
        "enum" => {
            let ok = spec["values"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(raw)));
            if ok {
                Ok(Value::from(raw))
            } else {
                Err(format!(
                    "{name} must be one of {} ({raw:?})",
                    spec["values"]
                ))
            }
        }
        t => {
            // URL.canParse of the TypeScript server: the WHATWG URL parser (https://…, postgres://…,
            // file:local.db of libSQL; not https:// without a host).
            if t == "url" && url::Url::parse(raw).is_err() {
                return Err(format!("{name} must be a URL ({raw:?})"));
            }
            range(raw.chars().count() as f64, "length")?;
            Ok(Value::from(raw))
        }
    }
}

/// The declared variables, checked (name → spec).
fn specs(app: &Path) -> Result<Option<Map<String, Value>>, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let Some(env) = v.get("env") else {
        return Ok(None);
    };
    let env = env
        .as_object()
        .ok_or("env is { NAME: { type, public, optional, default, min, max } }")?;
    let mut out = Map::new();
    for (name, spec) in env {
        if !name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            || !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(format!(
                "env: {name} must be a name of capital letters, digits and _"
            ));
        }
        let spec = match spec {
            Value::String(t) => {
                let mut m = Map::new();
                m.insert("type".into(), Value::from(t.as_str()));
                m
            }
            Value::Object(m) => m.clone(),
            _ => {
                return Err(format!(
                    "env.{name} is {{ \"type\": … }} or the name of a type"
                ))
            }
        };
        let t = spec.get("type").and_then(Value::as_str).unwrap_or("string");
        if !TYPES.contains(&t) {
            return Err(format!("env.{name}: type is one of {}", TYPES.join(" / ")));
        }
        if t == "enum"
            && !spec.get("values").is_some_and(|v| {
                v.as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
            })
        {
            return Err(format!(
                "env.{name}: an enum needs \"values\": [\"a\", \"b\"]"
            ));
        }
        // A default is checked like a value from the environment.
        if let Some(d) = spec.get("default") {
            let text = match d {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            parse(name, &text, &spec).map_err(|e| format!("default of env.{name}: {e}"))?;
        }
        out.insert(name.clone(), Value::Object(spec));
    }
    Ok(Some(out))
}

const HEAD: &str = "// Written by `wingfold kit build` from app/wf.json \"env\". Do not edit: it is written again on each build.\n";

fn put(path: &Path, text: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        crate::replace_file(path, text)?;
    }
    Ok(())
}

/// Writes `app/$env.ts` and `app/$env.server.ts` (or removes the ones it wrote, with no "env").
/// `server`: also app/$env.server.ts (not for a Rust server: wingfold_build writes its `Env`).
/// `check`: only the types matter. A public variable without a (valid) value is not an error, and
/// an `$env.ts` with the same types keeps its values: they are the build's.
pub fn write(app: &Path, server: bool, check: bool) -> Result<(), String> {
    let server_file = app.join("$env.server.ts");
    let public_file = app.join("$env.ts");
    let Some(specs) = specs(app)? else {
        for f in [&server_file, &public_file] {
            if std::fs::read_to_string(f).is_ok_and(|t| t.starts_with(HEAD)) {
                let _ = std::fs::remove_file(f);
            }
        }
        return Ok(());
    };
    let dot = dotenv(app);
    let (mut pub_types, mut pub_values, mut srv_types, mut srv_specs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut missing = Vec::new();
    for (name, spec) in &specs {
        let spec = spec.as_object().unwrap();
        let ty = ts_type(spec);
        if spec.get("public").and_then(Value::as_bool) == Some(true) {
            // An empty value counts as none (as on the server).
            let raw = std::env::var(name)
                .ok()
                .filter(|v| !v.is_empty())
                .or_else(|| dot.get(name).cloned().filter(|v| !v.is_empty()));
            // None: no value to write (only when checking).
            let value = match raw {
                Some(r) => match parse(name, &r, spec) {
                    Ok(v) => Some(v),
                    Err(_) if check => None,
                    Err(e) => return Err(e),
                },
                None => match spec.get("default") {
                    Some(d) => Some(d.clone()),
                    None if spec.get("optional").and_then(Value::as_bool) == Some(true) => {
                        Some(Value::Null)
                    }
                    None if check => None,
                    None => {
                        missing.push(name.clone());
                        continue;
                    }
                },
            };
            pub_types.push(format!("  readonly {name}: {ty};"));
            pub_values.push(format!(
                "  {name}: {},",
                match value {
                    // `never` fits every type. The build does not keep it: it writes the file again.
                    None => "undefined as never".into(),
                    Some(Value::Null) => "undefined".into(),
                    Some(v) => v.to_string(),
                }
            ));
        } else {
            let mut s = spec.clone();
            s.remove("public");
            srv_types.push(format!("  readonly {name}: {ty};"));
            srv_specs.push(format!("  {name}: {},", Value::Object(s)));
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "a public environment variable is missing (it is fixed at build time: set it in the environment or app/.env, or give a default): {}",
            missing.join(", ")
        ));
    }
    let types = format!(
        "{HEAD}// The public values (\"public\": true), fixed when the app was built: the browser may see them.\n\nexport const env: {{\n{}\n}} = {{\n",
        pub_types.join("\n")
    );
    // `wingfold kit dev` watches app/: a check in another terminal must not change the values.
    if !(check && std::fs::read_to_string(&public_file).is_ok_and(|t| t.starts_with(&types))) {
        put(
            &public_file,
            &format!("{types}{}\n}};\n", pub_values.join("\n")),
        )?;
    }
    if !server {
        if std::fs::read_to_string(&server_file).is_ok_and(|t| t.starts_with(HEAD)) {
            let _ = std::fs::remove_file(&server_file);
        }
        return Ok(());
    }
    put(
        &server_file,
        &format!(
            "{HEAD}// The server's values, read from the environment when the server starts and checked\n// (a missing or wrong one stops it, with the list). Server only: the browser never gets this file.\n\nimport {{ readEnv }} from \"@wingfold/kit\";\n\nexport const env = readEnv<{{\n{}\n}}>({{\n{}\n}});\n",
            srv_types.join("\n"),
            srv_specs.join("\n")
        ),
    )
}

/// The declared variables, and the public ones' values.
pub type EnvMaps = (Map<String, Value>, Map<String, Value>);

/// For a Rust server (wingfold_build): the declared variables, and the public ones' values as fixed
/// at build time (the same values app/$env.ts gives the browser).
pub fn for_rust(app: &Path) -> Result<Option<EnvMaps>, String> {
    let Some(specs) = specs(app)? else {
        return Ok(None);
    };
    let dot = dotenv(app);
    let mut publics = Map::new();
    for (name, spec) in &specs {
        let spec = spec.as_object().unwrap();
        if spec.get("public").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let raw = std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| dot.get(name).cloned().filter(|v| !v.is_empty()));
        let value = match raw {
            Some(r) => parse(name, &r, spec)?,
            None => match spec.get("default") {
                Some(d) => d.clone(),
                None if spec.get("optional").and_then(Value::as_bool) == Some(true) => Value::Null,
                None => return Err(format!("a public environment variable is missing (it is fixed at build time: set it in the environment or app/.env, or give a default): {name}")),
            },
        };
        publics.insert(name.clone(), value);
    }
    Ok(Some((specs, publics)))
}

/// Whether `spec`, imported by the app's file `from`, is under app/commands.
fn in_commands(from: &Path, spec: &str) -> bool {
    let mut path: Vec<&str> = from
        .parent()
        .into_iter()
        .flat_map(|d| d.iter().filter_map(|c| c.to_str()))
        .collect();
    for part in spec.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            p => path.push(p),
        }
    }
    spec.starts_with('.') && path.len() > 1 && path[0] == "commands"
}

/// A module the browser runs importing a server-only one: its specifier.
/// (`import type …` and imports of types only are fine: they are erased.)
/// `from`: the module's path in the app (app/commands is server-only as a folder).
pub fn server_import(src: &str, from: &Path) -> Option<String> {
    let server_only = |spec: &str| {
        let file = spec.rsplit('/').next().unwrap_or(spec);
        (spec.starts_with('.') || spec.starts_with('/'))
            && (in_commands(from, spec)
                || file.ends_with(".server.ts")
                || file.ends_with(".server.js")
                || file.ends_with(".server")
                || matches!(
                    file,
                    "hooks.ts"
                        | "hooks.js"
                        | "+server.ts"
                        | "+socket.ts"
                        | "+page.ts"
                        | "+layout.ts"
                        | "+middleware.ts"
                ))
    };
    let b = src.as_bytes();
    let mut at = 0;
    while let Some(i) = src[at..].find("import") {
        let start = at + i;
        at = start + 6;
        if start > 0
            && (b[start - 1].is_ascii_alphanumeric()
                || b[start - 1] == b'_'
                || b[start - 1] == b'$'
                || b[start - 1] == b'.')
        {
            continue;
        }
        let rest = src[at..].trim_start();
        if rest.starts_with('.') || rest.starts_with("type ") || rest.starts_with("type{") {
            continue;
        }
        // The specifier: the first string after the clause (or right away: `import "x"`, `import("x")`).
        let Some(q) = rest.find(['"', '\'']) else {
            continue;
        };
        let clause = &rest[..q];
        if clause.contains(';') {
            continue;
        }
        let quote = rest.as_bytes()[q];
        let Some(len) = rest[q + 1..].find(quote as char) else {
            continue;
        };
        let spec = &rest[q + 1..q + 1 + len];
        // `import { type A, type B } from …`: types only.
        if let (Some(o), Some(c)) = (clause.find('{'), clause.find('}')) {
            let before = clause[..o].trim().trim_end_matches(',').trim();
            let only_types = clause[o + 1..c]
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .all(|s| s.starts_with("type "));
            if before.is_empty() && only_types {
                continue;
            }
        }
        if server_only(spec) {
            return Some(spec.to_string());
        }
    }
    re_exports(src).into_iter().find(|s| server_only(s))
}

/// The specifiers of `export { a } from "…"` and `export * from "…"` (not of types only).
fn re_exports(src: &str) -> Vec<String> {
    let mut out = vec![];
    for (i, word) in src.match_indices("export") {
        let start = src[..i].chars().next_back();
        if start.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.')) {
            continue;
        }
        let rest = src[i + word.len()..].trim_start();
        let after = if let Some(r) = rest.strip_prefix('{') {
            let Some((names, r)) = r.split_once('}') else {
                continue;
            };
            let mut names = names.split(',').map(str::trim).filter(|n| !n.is_empty());
            if names.all(|n| n.starts_with("type ")) {
                continue;
            }
            r
        } else if let Some(r) = rest.strip_prefix('*') {
            // `* as name`
            r.find("from").map_or("", |f| &r[f..])
        } else {
            continue;
        };
        let Some(spec) = after.trim_start().strip_prefix("from").map(str::trim_start) else {
            continue;
        };
        if let Some(q) = spec.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            out.extend(spec[1..].split(q).next().map(str::to_string));
        }
    }
    out
}

#[cfg(test)]
mod tests {

    #[test]
    fn url_like_url_can_parse() {
        // The results of Node's URL.canParse for the same strings.
        let spec: Map<String, Value> = serde_json::from_str(r#"{"type":"url"}"#).unwrap();
        for (raw, ok) in [
            ("https://example.com", true),
            ("file:local.db", true),
            ("https://", false),
            ("foo:", true),
            ("postgres://u:p@h:5432/db", true),
            ("mysql://root@localhost/app", true),
            ("http://[::1]:3000", true),
            ("not a url", false),
            ("/relative", false),
            ("localhost:3000", true),
            ("  https://a.b  ", true),
            ("https://exa mple.com", false),
            ("libsql://x.turso.io", true),
            ("mailto:a@b", true),
            ("http://a:99999", false),
        ] {
            assert_eq!(parse("X", raw, &spec).is_ok(), ok, "{raw:?}");
        }
    }
    use super::parse;
    use serde_json::{Map, Value};
    use std::path::Path;

    fn server_import(src: &str) -> Option<String> {
        super::server_import(src, Path::new("lib/a.ts"))
    }

    #[test]
    fn commands_are_server_only() {
        assert_eq!(
            server_import("import { run } from \"../commands/cleanup.ts\""),
            Some("../commands/cleanup.ts".into())
        );
        assert_eq!(server_import("import x from \"./commands/x.ts\""), None);
    }

    #[test]
    fn finds_server_imports_but_not_types() {
        assert_eq!(
            server_import("import { db } from \"../lib/db.server.ts\";"),
            Some("../lib/db.server.ts".into())
        );
        assert_eq!(
            server_import("import { env } from '../$env.server.ts'"),
            Some("../$env.server.ts".into())
        );
        assert_eq!(
            server_import("const m = await import(\"../hooks.ts\")"),
            Some("../hooks.ts".into())
        );
        for re in [
            "export { db } from './db.server.ts'",
            "export * from \"./db.server.ts\";",
            "export * as db from './db.server.ts'",
        ] {
            assert_eq!(server_import(re), Some("./db.server.ts".into()), "{re}");
        }
        for fine in [
            "export type { User } from './db.server.ts'",
            "export { type User } from './db.server.ts'",
            "export { a }; const from = './db.server.ts'",
            "export * from './db.ts'",
        ] {
            assert_eq!(server_import(fine), None, "{fine}");
        }
        assert_eq!(
            server_import("import type { User } from \"../lib/auth.server.ts\";"),
            None
        );
        assert_eq!(
            server_import("import { type User, type Role } from \"../lib/auth.server.ts\";"),
            None
        );
        assert_eq!(
            server_import("import type { Home } from \"./+page.ts\""),
            None
        );
        assert_eq!(
            server_import("import { env } from \"../$env.ts\"; import.meta.url"),
            None
        );
        assert_eq!(
            server_import("import X, { type T } from \"./a.server.ts\""),
            Some("./a.server.ts".into())
        );
        assert_eq!(
            server_import(
                "// reimport: \"x.server.ts\"\nimport Counter from \"../lib/Counter.wf\""
            ),
            None
        );
    }
}
