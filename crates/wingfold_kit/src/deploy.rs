//! Platforms that read their own folder after the build (`wingfold kit build --adapter …`,
//! or found from the build's environment: `VERCEL=1`, `NETLIFY=true`):
//!
//! ```text
//! vercel   .vercel/output/            Build Output API v3
//!            static/                  dist/client (without .br / .gz / _headers: Vercel compresses)
//!            functions/index.func/    dist/server + index.mjs (node:http handler) + the npm
//!                                     packages the server imports (a .func folder must hold
//!                                     everything it runs)
//!            config.json              _headers → headers, prerendered pages, files, then the function
//! netlify  .netlify/v1/functions/wf-server.mjs
//!                                     the fetch handler over dist/server (Netlify bundles it);
//!                                     dist/client is the publish folder (_headers read as is)
//!          netlify.toml               written once if there is none: publish = "dist/client"
//! ```
//!
//! Node-server platforms (Leapcell, Render, Railway, Fly.io …) need nothing here:
//! `node dist/server/node.js` listens on $PORT.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Vercel,
    Netlify,
}

impl Target {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "vercel" => Some(Self::Vercel),
            "netlify" => Some(Self::Netlify),
            _ => None,
        }
    }

    /// The platform the build runs on, from the variables it sets.
    pub fn from_env() -> Option<Self> {
        if std::env::var("VERCEL").is_ok_and(|v| v == "1") {
            Some(Self::Vercel)
        } else if std::env::var("NETLIFY").is_ok_and(|v| v == "true") {
            Some(Self::Netlify)
        } else {
            None
        }
    }
}

/// Writes the platform's files under `root` (the project folder) from the build in `out`.
/// Returns lines to show.
pub fn write(
    target: Target,
    out: &Path,
    root: &Path,
    prerendered: &[(String, usize)],
) -> Result<Vec<String>, String> {
    match target {
        Target::Vercel => vercel(out, root, prerendered),
        Target::Netlify => netlify(out, root),
    }
}

fn copy_filtered(from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) -> Result<usize, String> {
    let mut n = 0;
    let rd = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        if !keep(&p) {
            continue;
        }
        let dest = to.join(e.file_name());
        // Follows symbolic links (pnpm's node_modules): the copy holds the files themselves.
        let meta = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if meta.is_dir() {
            n += copy_filtered(&p, &dest, keep)?;
        } else {
            std::fs::copy(&p, &dest).map_err(|e| format!("{}: {e}", p.display()))?;
            n += 1;
        }
    }
    Ok(n)
}

fn json(path: &Path, v: &serde_json::Value) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap() + "\n")
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// `_headers` (Workers / Netlify syntax) → [(path glob, [(name, value)])].
fn headers_file(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            out.push((line.trim().to_string(), Vec::new()));
        } else if let (Some(last), Some((k, v))) = (out.last_mut(), line.trim().split_once(':')) {
            last.1.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// `/_wf/*` → `^/_wf/.*$` (the route syntax of Vercel's config.json).
fn glob_regex(glob: &str) -> String {
    let mut r = String::from("^");
    for c in glob.chars() {
        match c {
            '*' => r.push_str(".*"),
            '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '\\' => {
                r.push('\\');
                r.push(c);
            }
            _ => r.push(c),
        }
    }
    r.push('$');
    r
}

const BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

/// The npm packages a JS file imports (`from "x"`, `import("x")`, `import "x"`): package names only.
fn bare_imports(code: &str, into: &mut BTreeSet<String>) {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '.';
    for (i, word) in code
        .match_indices("from")
        .chain(code.match_indices("import"))
    {
        // A keyword, not part of a name (`importKey(`, `x.from(`).
        if code[..i].chars().next_back().is_some_and(ident) {
            continue;
        }
        let rest = &code[i + word.len()..];
        let rest = match rest.chars().next() {
            Some('(') if word == "import" => &rest[1..],
            Some(c) if c.is_whitespace() || c == '"' || c == '\'' => rest,
            _ => continue,
        };
        let rest = rest.trim_start();
        let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let Some(end) = rest[1..].find(q) else {
            continue;
        };
        let spec = &rest[1..1 + end];
        if spec.is_empty()
            || spec.starts_with('.')
            || spec.starts_with('/')
            || spec.contains(':')
            || spec.contains(char::is_whitespace)
        {
            continue;
        }
        let mut parts = spec.split('/');
        let name = match parts.next() {
            Some(s) if s.starts_with('@') => match parts.next() {
                Some(n) => format!("{s}/{n}"),
                None => continue,
            },
            Some(s) => s.to_string(),
            None => continue,
        };
        let base = name.split('/').next().unwrap_or("");
        if BUILTINS.contains(&base) {
            continue;
        }
        into.insert(name);
    }
}

/// The folder of an installed package, looked for in node_modules from `from` upwards.
fn find_package(name: &str, from: &Path) -> Option<PathBuf> {
    let mut dir = Some(from);
    while let Some(d) = dir {
        let p = d.join("node_modules").join(name);
        if p.join("package.json").exists() {
            return Some(std::fs::canonicalize(&p).unwrap_or(p));
        }
        dir = d.parent();
    }
    None
}

/// Copies the packages the server imports, and theirs, into `<func>/node_modules`.
fn copy_packages(server: &Path, root: &Path, func: &Path) -> Result<Vec<String>, String> {
    let mut names = BTreeSet::new();
    let mut files = Vec::new();
    let mut stack = vec![server.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "js" || x == "mjs") {
                files.push(p);
            }
        }
    }
    for f in &files {
        if let Ok(code) = std::fs::read_to_string(f) {
            bare_imports(&code, &mut names);
        }
    }
    let mut todo: Vec<(String, PathBuf)> =
        names.into_iter().map(|n| (n, root.to_path_buf())).collect();
    let mut done = BTreeSet::new();
    let mut missing = Vec::new();
    while let Some((name, from)) = todo.pop() {
        if !done.insert(name.clone()) {
            continue;
        }
        let Some(dir) = find_package(&name, &from) else {
            missing.push(name);
            continue;
        };
        copy_filtered(&dir, &func.join("node_modules").join(&name), &|p| {
            p.file_name().is_none_or(|n| n != "node_modules")
        })?;
        let pkg: serde_json::Value = std::fs::read_to_string(dir.join("package.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        for key in ["dependencies", "optionalDependencies", "peerDependencies"] {
            if let Some(deps) = pkg.get(key).and_then(|d| d.as_object()) {
                for dep in deps.keys() {
                    // Optional and peer dependencies only when installed.
                    if key == "dependencies" || find_package(dep, &dir).is_some() {
                        todo.push((dep.clone(), dir.clone()));
                    }
                }
            }
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "npm packages that the server code imports are not in node_modules: {} (build after npm install)",
            missing.join(", ")
        ));
    }
    Ok(done.into_iter().collect())
}

fn vercel(out: &Path, root: &Path, prerendered: &[(String, usize)]) -> Result<Vec<String>, String> {
    let base = root.join(".vercel/output");
    if base.exists() {
        std::fs::remove_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    }
    let client = out.join("client");
    let statics = copy_filtered(&client, &base.join("static"), &|p| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        !(n.ends_with(".br")
            || n.ends_with(".gz")
            || (n == "_headers" && p.parent() == Some(client.as_path())))
    })?;
    let func = base.join("functions/index.func");
    copy_filtered(&out.join("server"), &func.join("server"), &|_| true)?;
    std::fs::write(
        func.join("index.mjs"),
        "// Vercel's Node.js launcher calls the default export with node:http's (req, res).\nimport { handler } from \"./server/_wf/kit/node.js\";\nimport app from \"./server/app.js\";\n\nexport default handler(app);\n",
    )
    .map_err(|e| e.to_string())?;
    json(
        &func.join("package.json"),
        &serde_json::json!({ "type": "module" }),
    )?;
    let runtime = std::env::var("WF_VERCEL_RUNTIME").unwrap_or_else(|_| "nodejs22.x".into());
    json(
        &func.join(".vc-config.json"),
        &serde_json::json!({ "runtime": runtime, "handler": "index.mjs", "launcherType": "Nodejs", "supportsResponseStreaming": true }),
    )?;
    let packages = copy_packages(&func.join("server"), root, &func)?;

    // Headers first (they go on and match the files too), then prerendered pages by their clean path,
    // the files themselves, and everything else to the function.
    let mut routes = Vec::new();
    if let Ok(text) = std::fs::read_to_string(client.join("_headers")) {
        for (glob, hs) in headers_file(&text) {
            let h: serde_json::Map<String, serde_json::Value> = hs
                .into_iter()
                .map(|(k, v)| (k.to_lowercase(), v.into()))
                .collect();
            routes.push(
                serde_json::json!({ "src": glob_regex(&glob), "headers": h, "continue": true }),
            );
        }
    }
    for (path, _) in prerendered {
        if path != "/" {
            let file = format!("{}.html", path.trim_end_matches('/'));
            if client.join(file.trim_start_matches('/')).exists() {
                let src = glob_regex(path.trim_end_matches('/')).replace('$', "/?$");
                routes.push(serde_json::json!({ "src": src, "dest": file }));
            }
        }
    }
    routes.push(serde_json::json!({ "handle": "filesystem" }));
    routes.push(serde_json::json!({ "src": "^/.*$", "dest": "/index" }));
    json(
        &base.join("config.json"),
        &serde_json::json!({ "version": 3, "routes": routes }),
    )?;

    let mut lines = vec![format!(
        "Vercel: {} ({statics} static files, function index.func {runtime})",
        base.strip_prefix(root).unwrap_or(&base).display()
    )];
    if !packages.is_empty() {
        lines.push(format!(
            "  npm packages put in the function: {}",
            packages.join(", ")
        ));
    }
    Ok(lines)
}

fn netlify(out: &Path, root: &Path) -> Result<Vec<String>, String> {
    let out_rel = out.strip_prefix(root).map_err(|_| {
        format!(
            "Netlify: the build output {} is outside the project folder",
            out.display()
        )
    })?;
    let rel = out_rel.to_string_lossy().replace('\\', "/");
    let dir = root.join(".netlify/v1/functions");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // `config` must be literal values (Netlify reads it without running the file).
    let code = format!(
        "// Netlify Functions: the web-standard handler over the Wingfold Kit build in {rel}/.\nimport {{ handler }} from \"../../../{rel}/server/_wf/kit/fetch.js\";\nimport app from \"../../../{rel}/server/app.js\";\n\nconst h = handler(app);\n\nexport default (req) => h.fetch(req);\n\nexport const config = {{\n  path: \"/*\",\n  preferStatic: true,\n  name: \"Wingfold Kit\",\n  generator: \"wf@{}\",\n  includedFiles: [\"{rel}/server/**\"],\n}};\n",
        env!("CARGO_PKG_VERSION")
    );
    std::fs::write(dir.join("wf-server.mjs"), code).map_err(|e| e.to_string())?;
    let mut lines = vec![format!(
        "Netlify: .netlify/v1/functions/wf-server.mjs (the published folder is {rel}/client)"
    )];
    let toml = root.join("netlify.toml");
    if !toml.exists() {
        std::fs::write(
            &toml,
            format!("# Written by wingfold kit build (Netlify reads it before the build, so commit it)\n[build]\n  command = \"npm run build\"\n  publish = \"{rel}/client\"\n"),
        )
        .map_err(|e| e.to_string())?;
        lines.push("  wrote netlify.toml (commit it)".into());
    } else if !std::fs::read_to_string(&toml)
        .unwrap_or_default()
        .contains(&format!("{rel}/client"))
    {
        lines.push(format!(
            "  set [build] publish in netlify.toml to \"{rel}/client\""
        ));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_npm_imports() {
        let mut s = BTreeSet::new();
        bare_imports(
            "import a from \"zod\";\nimport { x } from '@scope/pkg/sub';\nimport \"side\";\nconst m = await import(\"lazy/x.js\");\nimport fs from \"node:fs\";\nimport p from \"path\";\nimport r from \"./rel.js\";\nimport { env } from \"cloudflare:workers\";\n// information from somewhere\nawait crypto.subtle.importKey(\"raw\", k);\nArray.from(\"abc\");\n",
            &mut s,
        );
        assert_eq!(
            s.into_iter().collect::<Vec<_>>(),
            ["@scope/pkg", "lazy", "side", "zod"]
        );
    }

    #[test]
    fn headers_to_routes() {
        let h = headers_file("/_wf/*\n  Cache-Control: public, max-age=31536000, immutable\n");
        assert_eq!(
            h,
            [(
                "/_wf/*".to_string(),
                vec![(
                    "Cache-Control".to_string(),
                    "public, max-age=31536000, immutable".to_string()
                )]
            )]
        );
        assert_eq!(glob_regex("/_wf/*"), "^/_wf/.*$");
    }
}
