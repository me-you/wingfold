//! wingfold — the Wingfold command (also installed as `wf`)
//!
//!   wingfold create <dir> [--no-ai] [--db sqlite|postgres|mysql] [--orm drizzle|prisma] [--ci github]   a new Wingfold Kit app (with AGENTS.md and the wingfold-kit skill; a database with Drizzle or Prisma)
//!   wingfold create <dir> --rust [--shuttle] [--wingfold-path <Wingfold checkout> | --wingfold-git <url> | --wingfold-version <version>]   the same with a Rust server
//!   wingfold --version
//!   wingfold parse <file.wf>              syntax tree as JSON
//!   wingfold ir <file.wf>                 IR as JSON (diagnostics on stderr)
//!   wingfold check <files|dirs…> [--explain] [--perf] [--json] [--types [--emit-dts] [--tsc <path>] [--root <dir>]]
//!                                   diagnostics; --explain also lists where
//!                                   each value, function and binding runs;
//!                                   --types also type-checks with the project's
//!                                   tsc (errors placed in the .wf source);
//!                                   --emit-dts writes <Name>.d.wf.ts per component
//!   wingfold shadow <file.wf> [--json] [--stdin]
//!                                   the TypeScript --types checks for a component;
//!                                   --json adds the position map and Wingfold's diagnostics
//!                                   (UTF-16 offsets), --stdin reads the text from stdin
//!   wingfold fmt <files|dirs…> [--check] [--stdin] [--indent <n> | --tabs]
//!                                   re-indents the markup of .wf files (children and
//!                                   block bodies one level in); <script> and <style>
//!                                   are left to the editor. --check lists files that
//!                                   would change (exit 1), --stdin formats stdin to stdout
//!   wingfold kit build <app> --out <dir> [--title <text>] [--no-minify] [--no-compress] [--no-hash] [--adapter vercel|netlify] [--runtime node,bun,deno,workers]
//!   wingfold kit dev <app> [--port 3000] [--runtime node|bun|deno] [--title <text>]
//!                                   development server: rebuilds when a file in the
//!                                   app changes, restarts the server, reloads the page
//!                                   an app (app/routes/…) for Bun, Node.js and
//!                                   Cloudflare Workers (and Deno): server rendering, API
//!                                   endpoints, client builds
//!   wingfold test [<files|dirs…>] [--watch] [--app <dir>] [--frontend | --backend] [--name <text|/regex/>] [--workers <n>] [--isolate] [--reporter <name>]
//!                                   runs *.test.ts (node:test) against the app, built once
//!   wingfold build <files|dirs…> --out <dir> [--runtime <spec>] [--ssr | --auto | --static-js | --wasm | --dynamic-js] [--wasm-load fetch|import|embed] [--worker-files] [--wat] [--dev]
//!                                   compile .wf / .wf.ts to JS modules.
//!                                   Default (--auto): per component, the numeric
//!                                   part in WebAssembly where that is faster
//!                                   (sorting, deriveds that walk arrays, long
//!                                   chains), else on a compiled schedule in JS.
//!                                   --static-js / --wasm: one of them for all,
//!                                   --dynamic-js tracks dependencies at run time
//!                                   (baseline), --wat also writes the WASM as text.
//!                                   --wasm-load: fetch `<Name>.wasm` (default),
//!                                   `import` it (Cloudflare Workers, bundlers), or
//!                                   embed it in the JS. --ssr: server rendering
//!                                   (components return their HTML; --runtime
//!                                   names the server runtime)

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod create;
mod run;
mod test;

use wingfold_ir::*;
use wingfold_js::EngineChoice;

pub(crate) fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V" | "version") => {
            println!("wingfold {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("create") => return create_cmd(&args[1..]),
        Some("build") => return build_cmd(&args[1..]),
        Some("check") => return check_cmd(&args[1..]),
        Some("fmt") => return fmt_cmd(&args[1..]),
        Some("convert") => return convert_cmd(&args[1..]),
        Some("test") => return test::test_cmd(&args[1..]),
        Some("kit") if args.get(1).map(String::as_str) == Some("build") => {
            return kit_build_cmd(&args[2..])
        }
        Some("kit") if args.get(1).map(String::as_str) == Some("dev") => {
            return kit_dev_cmd(&args[2..])
        }
        Some("kit") if args.get(1).map(String::as_str) == Some("run") => {
            return run::kit_run_cmd(&args[2..])
        }
        _ => {}
    }
    let (cmd, file) = match (args.first(), args.get(1)) {
        (Some(c), Some(f)) => (c.as_str(), f.as_str()),
        _ => return usage(),
    };

    // `--stdin`: the text comes from stdin (an editor's unsaved buffer); `file` names it.
    let from_stdin = args.iter().any(|a| a == "--stdin");
    let read = if from_stdin {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map(|_| s)
    } else {
        std::fs::read_to_string(file)
    };
    let source = match read {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let name = component_name(file);

    match cmd {
        "parse" => match wingfold_syntax::parse(&source) {
            Ok(doc) => {
                println!("{}", serde_json::to_string_pretty(&doc).unwrap());
                ExitCode::SUCCESS
            }
            Err(e) => {
                print_diagnostic(
                    file,
                    &source,
                    &Diagnostic::error("WF001", e.message, e.span),
                );
                ExitCode::FAILURE
            }
        },
        "ir" => {
            let out = build(&source, &name);
            for d in &out.diagnostics {
                print_diagnostic(file, &source, d);
            }
            if let Some(ir) = &out.ir {
                println!("{}", serde_json::to_string_pretty(ir).unwrap());
            }
            exit_for(&out)
        }
        "shadow" if args.iter().any(|a| a == "--json") => {
            // For the language server: the shadow, its map and Wingfold's own diagnostics, in UTF-16 offsets.
            let u16_at = |b: u32| {
                source[..(b as usize).min(source.len())]
                    .encode_utf16()
                    .count()
            };
            let out = build(&source, &name);
            let diags: Vec<serde_json::Value> = out
                .diagnostics
                .iter()
                .map(|d| {
                    serde_json::json!({
                        "severity": if d.severity == Severity::Error { "error" } else { "warning" },
                        "code": d.code,
                        "message": d.message,
                        "help": d.help,
                        "start": u16_at(d.span.start),
                        "end": u16_at(d.span.end.max(d.span.start)),
                    })
                })
                .collect();
            let shadow = wingfold_syntax::parse(&source)
                .ok()
                .map(|doc| wingfold_types::shadow(&source, &doc));
            let json = serde_json::json!({
                "code": shadow.as_ref().map(|s| s.code.clone()),
                "map": shadow.as_ref().map(|s| s.map_utf16(&source)),
                "diagnostics": diags,
            });
            println!("{json}");
            ExitCode::SUCCESS
        }
        // The component as Rust (wingfold_rs): `--props <json>` (repeatable) adds `pub fn props_N()`.
        "rs" => {
            let dir = std::path::Path::new(file)
                .parent()
                .unwrap_or(std::path::Path::new("."))
                .to_path_buf();
            let world = RsDir(dir);
            let out = wingfold_rs::compile(&source, &world);
            for d in &out.diagnostics {
                print_diagnostic(file, &source, d);
            }
            if !out.diagnostics.is_empty() {
                return ExitCode::FAILURE;
            }
            print!("{}", out.code);
            let sig = wingfold_rs::signature(&source, &world).unwrap_or_default();
            let mut i = 0;
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if a == "--props" {
                    let json: serde_json::Value = match it.next().map(|j| serde_json::from_str(j)) {
                        Some(Ok(v)) => v,
                        _ => {
                            eprintln!("cannot parse the --props JSON");
                            return ExitCode::FAILURE;
                        }
                    };
                    match wingfold_rs::props_literal(&sig, &json) {
                        Ok(lit) => println!("pub fn props_{i}() -> Props<'static> {{ {lit} }}"),
                        Err(e) => {
                            eprintln!("--props: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                    i += 1;
                }
            }
            ExitCode::SUCCESS
        }
        "shadow" => match wingfold_syntax::parse(&source) {
            Ok(doc) => {
                print!("{}", wingfold_types::shadow(&source, &doc).code);
                ExitCode::SUCCESS
            }
            Err(e) => {
                print_diagnostic(
                    file,
                    &source,
                    &Diagnostic::error("WF001", e.message, e.span),
                );
                ExitCode::FAILURE
            }
        },
        _ => usage(),
    }
}

/// `wingfold rs`: components imported from the same folder are sibling modules (`super::counter`).
struct RsDir(std::path::PathBuf);
impl wingfold_rs::World for RsDir {
    fn struct_def(&self, _: &str) -> Option<&wingfold_rs::StructDef> {
        None
    }
    fn import_type(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn import_component(&self, spec: &str) -> Option<(String, wingfold_rs::Signature)> {
        let path = self.0.join(spec);
        let src = std::fs::read_to_string(&path).ok()?;
        let sig = wingfold_rs::signature(&src, self).ok()?;
        let stem = path
            .file_stem()?
            .to_str()?
            .to_lowercase()
            .replace(['-', '.'], "_");
        Some((format!("super::{stem}"), sig))
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "usage:\n  wingfold create <dir> [--no-ai] [--db sqlite|postgres|mysql [--orm drizzle|prisma]] [--ci github] [--rust [--shuttle] [--wingfold-path <dir> | --wingfold-git <url> | --wingfold-version <v>]]\n  wingfold --version\n  wingfold parse <file.wf>\n  wingfold ir <file.wf>\n  wingfold check <files|dirs…> [--explain] [--perf] [--json] [--types [--emit-dts] [--tsc <path>] [--root <dir>]]\n  wingfold shadow <file.wf>\n  wingfold rs <file.wf> [--props <json>]\n  wingfold fmt <files|dirs…> [--check] [--stdin] [--indent <n> | --tabs]\n  wingfold convert <files|dirs…> [--out <dir>] [--json] [--no-check]   (.vue, .jsx, .tsx → .wf)\n  wingfold kit build <app> --out <dir> [--title <text>] [--no-minify] [--no-compress] [--no-hash] [--adapter vercel|netlify] [--runtime node,bun,deno,workers]\n  wingfold kit dev <app> [--port 3000] [--runtime node|bun|deno] [--title <text>]\n  wingfold kit run <app> [--runtime node|bun|deno] [<command> [--<argument> <value> …]]   (app/commands)\n  wingfold test [<files|dirs…>] [--app <dir>] [--frontend | --backend] [--name <text|/regex/>] [--workers <n>] [--isolate] [--reporter <name>] [--watch]\n  wingfold build <files|dirs…> --out <dir> [--runtime <spec>] [--ssr | --auto | --static-js | --wasm | --dynamic-js] [--wasm-load fetch|import|embed] [--worker-files] [--wat] [--dev]\n\n`wf` is a short alias of `wingfold`."
    );
    ExitCode::from(2)
}

fn fmt_cmd(args: &[String]) -> ExitCode {
    let mut opts = wingfold_syntax::FormatOptions::default();
    let (mut check, mut stdin) = (false, false);
    let mut paths = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--check" => check = true,
            "--stdin" => stdin = true,
            "--tabs" => opts.indent = "\t".into(),
            "--indent" => {
                let n: usize = it.next().and_then(|v| v.parse().ok()).unwrap_or(2);
                opts.indent = " ".repeat(n);
                opts.tab_width = n.max(1);
            }
            _ => paths.push(a.clone()),
        }
    }
    let show = |file: &str, src: &str, e: &wingfold_syntax::ParseError| {
        let (l, c) = wingfold_syntax::line_col(src, e.span.start);
        eprintln!(
            "{file}:{l}:{c}: not formatted because of a syntax error: {}",
            e.message
        );
    };
    if stdin {
        let mut src = String::new();
        if std::io::Read::read_to_string(&mut std::io::stdin(), &mut src).is_err() {
            return ExitCode::from(2);
        }
        return match wingfold_syntax::format_markup(&src, &opts) {
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                show("<stdin>", &src, &e);
                ExitCode::FAILURE
            }
        };
    }
    let files: Vec<_> = collect(&paths)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "wf"))
        .collect();
    if files.is_empty() {
        return usage();
    }
    let (mut changed, mut failed) = (0, 0);
    for f in &files {
        let name = f.display().to_string();
        let Ok(src) = std::fs::read_to_string(f) else {
            eprintln!("{name}: cannot read");
            failed += 1;
            continue;
        };
        match wingfold_syntax::format_markup(&src, &opts) {
            Ok(out) if out != src => {
                changed += 1;
                if check {
                    println!("{name}");
                } else if std::fs::write(f, out).is_err() {
                    eprintln!("{name}: cannot write");
                    failed += 1;
                }
            }
            Ok(_) => {}
            Err(e) => {
                show(&name, &src, &e);
                failed += 1;
            }
        }
    }
    let verb = if check {
        "need formatting"
    } else {
        "formatted"
    };
    eprintln!(
        "{} files: {verb} {changed}{}",
        files.len(),
        if failed > 0 {
            format!(", failed {failed}")
        } else {
            String::new()
        }
    );
    if failed > 0 || (check && changed > 0) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `.wf` and `.wf.ts` files named, or found under the directories named.
fn collect(paths: &[String]) -> Vec<std::path::PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if !name.starts_with('.') && name != "node_modules" && name != "target" {
                    walk(&p, out);
                }
            } else if name.ends_with(".wf") || name.ends_with(".wf.ts") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for p in paths {
        let path = Path::new(p);
        if path.is_dir() {
            walk(path, &mut out);
        } else {
            out.push(path.to_path_buf());
        }
    }
    out
}

/// A folder whose build.rs calls wingfold_build: the crate of a Rust server (its app is a folder in it).
fn is_rust_server(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("build.rs")).is_ok_and(|t| t.contains("wingfold_build"))
}

/// The Kit apps the files belong to: the folder that holds the outermost `routes` above a file. The
/// search ends at the project (package.json or Cargo.toml), which may itself be under a `routes`.
fn kit_apps(files: &[PathBuf]) -> std::collections::BTreeSet<PathBuf> {
    let mut apps = std::collections::BTreeSet::new();
    let mut seen = std::collections::HashSet::new();
    for f in files {
        let Some(dir) = f
            .canonicalize()
            .ok()
            .and_then(|f| f.parent().map(Path::to_path_buf))
        else {
            continue;
        };
        if !seen.insert(dir.clone()) {
            continue;
        }
        let app = dir
            .ancestors()
            .take_while(|d| !d.join("package.json").exists() && !d.join("Cargo.toml").exists())
            .filter(|d| d.file_name().is_some_and(|n| n == "routes"))
            .last()
            .and_then(Path::parent);
        apps.extend(app.map(Path::to_path_buf));
    }
    apps
}

/// `wingfold kit dev`: the app server it runs. Replaced on every good build, and stopped when
/// Wingfold stops — on Ctrl+C, SIGTERM or SIGHUP (the handler below), and on Linux even when Wingfold
/// is killed outright (the server is started with PR_SET_PDEATHSIG).
static DEV_SERVER: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);

/// Stops the running app server (if any) and keeps `next` as the running one.
fn dev_server_set(next: Option<std::process::Child>) {
    let old = std::mem::replace(
        &mut *DEV_SERVER.lock().unwrap_or_else(|e| e.into_inner()),
        next,
    );
    if let Some(mut s) = old {
        let _ = s.kill();
        let _ = s.wait();
    }
}

/// On Ctrl+C / SIGTERM / SIGHUP: the app server first, then wf.
fn dev_server_stop_on_signal() {
    let _ = ctrlc::set_handler(|| {
        dev_server_set(None);
        std::process::exit(130);
    });
}

/// A command for the app server: on Linux it gets SIGTERM when Wingfold goes away, however it ends.
fn dev_server_command(program: &std::ffi::OsStr) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: only prctl (async-signal-safe) runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    cmd
}

/// `wingfold kit dev`: build (no minify, no compression), run the server, and on every
/// change in the app folder rebuild, restart it and tell the open pages to reload.
fn kit_dev_cmd(args: &[String]) -> ExitCode {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant, SystemTime};

    let (mut app, mut port, mut runtime, mut title) =
        (None, 3000u16, "node".to_string(), "Wingfold".to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => port = it.next().and_then(|p| p.parse().ok()).unwrap_or(port),
            "--runtime" => runtime = it.next().cloned().unwrap_or(runtime),
            "--title" => title = it.next().cloned().unwrap_or(title),
            _ => app = Some(std::path::PathBuf::from(a)),
        }
    }
    let Some(app) = app else { return usage() };
    // Two output folders, used in turn: a failed build leaves the running one alone.
    // In the project (.wf/dev-0, -1, next to the app folder): the server's imports of npm
    // packages find its node_modules from there (not from a temporary folder).
    let project = std::fs::canonicalize(&app)
        .ok()
        .and_then(|a| a.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let outs = [0, 1].map(|n| project.join(".wf").join(format!("dev-{n}")));
    let mut turn = 0;

    // The reload channel: an event stream on a port of its own.
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot open the port for reloading: {e}");
            return ExitCode::FAILURE;
        }
    };
    let reload_url = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
    {
        let clients = clients.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let ok = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\naccess-control-allow-origin: *\r\n\r\n: wingfold dev\n\n");
                if ok.is_ok() {
                    clients.lock().unwrap().push(s);
                }
            }
        });
    }
    // One message per rebuild to every open page (runtime/hmr.js reads it).
    let send = |msg: &serde_json::Value| {
        let line = format!("data: {msg}\n\n");
        let mut list = clients.lock().unwrap();
        list.retain_mut(|s| s.write_all(line.as_bytes()).is_ok());
    };

    // A Rust server (the app's folder next to a build.rs that calls wingfold_build): cargo builds it.
    let crate_dir = std::fs::canonicalize(&app)
        .ok()
        .and_then(|a| a.parent().map(Path::to_path_buf));
    if let Some(dir) = crate_dir.filter(|d| is_rust_server(d)) {
        return rust_dev(&dir, &app, port, &reload_url, &send);
    }

    let mut opts = wingfold_kit::KitOptions::new(&app, &outs[0], title);
    // `kit dev` runs the build itself with Node, Bun or Deno, whatever app/wf.json lists.
    opts.runtimes = Some(
        wingfold_kit::RUNTIMES
            .iter()
            .map(|r| r.to_string())
            .collect(),
    );
    opts.minify = false;
    opts.compress = false;
    opts.dev_reload = Some(reload_url);
    // Ok, or what went wrong (also shown over the open pages).
    let build = |opts: &wingfold_kit::KitOptions| -> Result<(), String> {
        let t = Instant::now();
        match wingfold_kit::build(opts) {
            Ok(r) => {
                eprintln!(
                    "built in {} ms ({} routes)",
                    t.elapsed().as_millis(),
                    r.routes.len()
                );
                Ok(())
            }
            Err(problems) => {
                let mut text = String::new();
                for p in problems {
                    let file = p
                        .file
                        .strip_prefix(&app)
                        .unwrap_or(&p.file)
                        .to_string_lossy()
                        .into_owned();
                    for d in &p.diagnostics {
                        print_diagnostic(&file, &p.source, d);
                        let (line, col) = wingfold_syntax::line_col(&p.source, d.span.start);
                        let mut one = format!("{file}:{line}:{col}: {}\n", d.message);
                        if let Some(h) = &d.help {
                            one += &format!("  = {h}\n");
                        }
                        // The server and the browser builds of a file report the same.
                        if !text.contains(&one) {
                            text += &one;
                        }
                    }
                    if let Some(m) = p.message {
                        eprintln!("{file}: {m}");
                        text += &format!("{file}: {m}\n");
                    }
                }
                eprintln!("the build failed; it builds again by itself once you fix it");
                Err(text)
            }
        }
    };
    // What each output file holds (a hash): what changed between two builds.
    fn digest(dir: &Path, root: &Path, out: &mut std::collections::BTreeMap<String, u64>) {
        use std::hash::{Hash as _, Hasher as _};
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                digest(&p, root, out);
            } else if let Ok(bytes) = std::fs::read(&p) {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                bytes.hash(&mut h);
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, h.finish());
            }
        }
    }
    type Digest = (
        std::collections::BTreeMap<String, u64>,
        std::collections::BTreeMap<String, u64>,
    );
    let digest_of = |out: &Path| -> Digest {
        let (mut c, mut s) = Default::default();
        digest(&out.join("client"), &out.join("client"), &mut c);
        digest(&out.join("server"), &out.join("server"), &mut s);
        (c, s)
    };
    // From one build to the next: the message for the pages (None: nothing they show changed).
    let changes = |before: &Digest, after: &Digest, out: &Path| -> Option<serde_json::Value> {
        let changed = |a: &std::collections::BTreeMap<String, u64>,
                       b: &std::collections::BTreeMap<String, u64>|
         -> Vec<String> {
            let mut v: Vec<String> = b
                .iter()
                .filter(|(k, h)| a.get(*k) != Some(h))
                .map(|(k, _)| k.clone())
                .collect();
            v.extend(a.keys().filter(|k| !b.contains_key(*k)).cloned());
            v
        };
        let (mut modules, mut css, mut reload, mut pages) =
            (Vec::new(), Vec::new(), Vec::new(), false);
        for rel in changed(&before.0, &after.0) {
            let url = format!("/{rel}");
            let text = std::fs::read_to_string(out.join("client").join(&rel)).unwrap_or_default();
            if rel.ends_with(".css") && after.0.contains_key(&rel) {
                css.push(url);
            } else if rel.ends_with(".js") && text.contains("__wf_register(import.meta.url") {
                modules.push(url);
            } else if !rel.starts_with("_wf/")
                && (rel.ends_with(".html") || rel.ends_with("__data.json"))
            {
                // A prerendered page: its data, fetched again like a server change.
                pages = true;
            } else {
                reload.push(rel);
            }
        }
        // The server side of a swapped component is not a change of data.
        let data = pages
            || changed(&before.1, &after.1)
                .iter()
                .any(|rel| !modules.contains(&format!("/_wf/{rel}")));
        if modules.is_empty() && css.is_empty() && !data && reload.is_empty() {
            return None;
        }
        Some(if !reload.is_empty() {
            eprintln!(
                "reloading (changes that cannot be swapped in: {})",
                reload.join(", ")
            );
            serde_json::json!({ "reload": true })
        } else {
            serde_json::json!({ "modules": modules, "css": css, "data": data })
        })
    };
    let start = |out: &Path| {
        let entry = out.join("server").join(match runtime.as_str() {
            "bun" => "bun.js",
            "deno" => "deno.js",
            _ => "node.js",
        });
        let mut cmd = dev_server_command(runtime.as_ref());
        if runtime == "deno" {
            cmd.args(["run", "-A"]);
        }
        // app/.env for the server (what the environment already has wins).
        for (k, v) in wingfold_kit::dotenv(&app) {
            if std::env::var_os(&k).is_none() {
                cmd.env(k, v);
            }
        }
        let child = cmd
            .arg(&entry)
            .env("PORT", port.to_string())
            .stdout(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(c) => {
                dev_server_set(Some(c));
                // Ready when the port answers.
                let t = Instant::now();
                while t.elapsed() < Duration::from_secs(10)
                    && TcpStream::connect(("127.0.0.1", port)).is_err()
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Err(e) => eprintln!("cannot start {runtime}: {e}"),
        }
    };

    // Every file under the app (not hidden folders, not node_modules) and when it last changed.
    fn stamp(dir: &Path, out: &mut Vec<(std::path::PathBuf, SystemTime)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            if p.is_dir() {
                stamp(&p, out);
            } else if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                out.push((p, m));
            }
        }
    }
    let snapshot = || {
        let mut v = Vec::new();
        stamp(&app, &mut v);
        v.sort();
        v
    };

    let mut last: Option<Digest> = None;
    let mut failed = false;
    dev_server_stop_on_signal();
    match build(&opts) {
        Ok(()) => {
            last = Some(digest_of(&outs[0]));
            start(&outs[0]);
        }
        Err(_) => failed = true,
    }
    eprintln!(
        "http://localhost:{port}  (watching {}; Ctrl+C to stop)",
        app.display()
    );
    let mut seen = snapshot();
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let now = snapshot();
        if now == seen {
            continue;
        }
        // Let an editor finish writing (several files saved at once).
        std::thread::sleep(Duration::from_millis(50));
        seen = snapshot();
        turn = 1 - turn;
        opts.out = outs[turn].clone();
        match build(&opts) {
            Ok(()) => {
                // The new build is good: stop the old server, start the new one, update the pages.
                dev_server_set(None);
                start(&outs[turn]);
                let now = digest_of(&outs[turn]);
                let mut msg = match &last {
                    Some(before) => changes(before, &now, &outs[turn]),
                    None => Some(serde_json::json!({ "reload": true })),
                };
                if failed {
                    let m = msg.get_or_insert_with(|| serde_json::json!({}));
                    m["error"] = serde_json::Value::Null;
                }
                if let Some(m) = msg {
                    send(&m);
                }
                last = Some(now);
                failed = false;
            }
            Err(text) => {
                turn = 1 - turn;
                failed = true;
                send(&serde_json::json!({ "error": text }));
            }
        }
    }
}

/// `wingfold kit dev` of a Rust server: `cargo build` (build.rs runs wingfold_build in dev mode), run the
/// binary; on a change of app/ or src/, build again, restart it and reload the pages.
fn rust_dev(
    dir: &Path,
    app: &Path,
    port: u16,
    reload_url: &str,
    send: &dyn Fn(&serde_json::Value),
) -> ExitCode {
    use std::net::TcpStream;
    use std::time::{Duration, Instant, SystemTime};
    // Ok(the binary), or the compiler's messages.
    let build = || -> Result<std::path::PathBuf, String> {
        let t = Instant::now();
        let out = std::process::Command::new("cargo")
            .args(["build", "--message-format=json-diagnostic-rendered-ansi"])
            .current_dir(dir)
            .env("WF_DEV_RELOAD", reload_url)
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_err(|e| format!("cannot start cargo: {e}"))?;
        let mut exe = None;
        let mut text = String::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Ok(m) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            match m["reason"].as_str() {
                Some("compiler-artifact")
                    if m["executable"].is_string()
                        && m["manifest_path"]
                            .as_str()
                            .is_some_and(|p| Path::new(p).parent() == Some(dir)) =>
                {
                    exe = m["executable"].as_str().map(std::path::PathBuf::from);
                }
                Some("compiler-message") if m["message"]["level"] == "error" => {
                    let r = m["message"]["rendered"].as_str().unwrap_or("");
                    eprint!("{r}");
                    // Without the terminal's colors, for the page.
                    let mut plain = String::new();
                    let mut esc = false;
                    for c in r.chars() {
                        match (esc, c) {
                            (false, '\u{1b}') => esc = true,
                            (true, 'm') => esc = false,
                            (true, _) => {}
                            (false, c) => plain.push(c),
                        }
                    }
                    text += &plain;
                }
                _ => {}
            }
        }
        if !out.status.success() {
            eprintln!("the build failed; it builds again by itself once you fix it");
            return Err(if text.is_empty() {
                "the build failed (see the terminal)".into()
            } else {
                text
            });
        }
        eprintln!("built in {} ms", t.elapsed().as_millis());
        exe.ok_or_else(|| "the executable was not found".to_string())
    };
    let start = |exe: &Path| {
        let child = dev_server_command(exe.as_os_str())
            .current_dir(dir)
            .env("PORT", port.to_string())
            .stdout(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(c) => {
                dev_server_set(Some(c));
                let t = Instant::now();
                while t.elapsed() < Duration::from_secs(10)
                    && TcpStream::connect(("127.0.0.1", port)).is_err()
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Err(e) => eprintln!("cannot start {}: {e}", exe.display()),
        }
    };
    fn stamp(dir: &Path, out: &mut Vec<(std::path::PathBuf, SystemTime)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                continue;
            }
            if p.is_dir() {
                stamp(&p, out);
            } else if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                out.push((p, m));
            }
        }
    }
    let snapshot = || {
        let mut v = Vec::new();
        stamp(app, &mut v);
        stamp(&dir.join("src"), &mut v);
        if let Ok(m) = std::fs::metadata(dir.join("Cargo.toml")).and_then(|m| m.modified()) {
            v.push((dir.join("Cargo.toml"), m));
        }
        v.sort();
        v
    };
    let mut failed = false;
    dev_server_stop_on_signal();
    match build() {
        Ok(exe) => start(&exe),
        Err(_) => failed = true,
    }
    eprintln!(
        "http://localhost:{port}  (watching {} and src/; Ctrl+C to stop)",
        app.display()
    );
    // After the build: what it wrote into app/ ($types.ts, $api.ts) is not a change.
    let mut seen = snapshot();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        if snapshot() == seen {
            continue;
        }
        std::thread::sleep(Duration::from_millis(50));
        match build() {
            Ok(exe) => {
                dev_server_set(None);
                start(&exe);
                let mut m = serde_json::json!({ "reload": true });
                if failed {
                    m["error"] = serde_json::Value::Null;
                }
                send(&m);
                failed = false;
            }
            Err(text) => {
                failed = true;
                send(&serde_json::json!({ "error": text }));
            }
        }
        seen = snapshot();
    }
}

/// The problems of a Kit build.
fn print_problems(problems: Vec<wingfold_kit::Problem>) {
    for p in problems {
        let file = p.file.to_string_lossy();
        for d in &p.diagnostics {
            print_diagnostic(&file, &p.source, d);
        }
        if let Some(m) = p.message {
            eprintln!("{file}: {m}");
        }
    }
}

fn kit_build_cmd(args: &[String]) -> ExitCode {
    let mut app = None;
    let mut out = None;
    let mut title = "Wingfold".to_string();
    let (mut minify, mut compress, mut hash) = (true, true, true);
    let mut adapter: Option<String> = None;
    let mut runtimes: Option<Vec<String>> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().cloned(),
            "--title" => title = it.next().cloned().unwrap_or(title),
            "--no-minify" => minify = false,
            "--no-compress" => compress = false,
            "--no-hash" => hash = false,
            "--adapter" => adapter = it.next().cloned(),
            "--runtime" => {
                runtimes = it.next().map(|r| {
                    r.split(',')
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                })
            }
            _ => app = Some(a.clone()),
        }
    }
    let (Some(app), Some(out)) = (app, out) else {
        return usage();
    };
    let mut opts = wingfold_kit::KitOptions::new(&app, &out, title);
    opts.minify = minify;
    opts.compress = compress;
    opts.hash = hash;
    // Vercel / Netlify: named, or the platform the build runs on.
    let target = match adapter.as_deref() {
        Some(name) => match wingfold_kit::deploy::Target::parse(name) {
            Some(t) => Some(t),
            None => {
                eprintln!("--adapter is vercel or netlify ({name}). Node, Bun, Deno, Workers, Leapcell and others run without one");
                return ExitCode::FAILURE;
            }
        },
        None => wingfold_kit::deploy::Target::from_env(),
    };
    // The runtimes: --runtime, else app/wf.json's "runtimes", else all. Vercel runs the Node adapter.
    let mut runtimes = match runtimes {
        Some(r) => Some(r),
        None => match wingfold_kit::runtimes_setting(Path::new(&app)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{app}/wf.json: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    if let (Some(r), Some(wingfold_kit::deploy::Target::Vercel)) =
        (runtimes.as_mut(), target.as_ref())
    {
        if !r.iter().any(|x| x == "node") {
            r.push("node".into());
        }
    }
    opts.runtimes = runtimes;
    match wingfold_kit::build(&opts) {
        Ok(r) => {
            if let Some(t) = target {
                let root = std::env::current_dir().unwrap_or_default();
                let out_abs = std::fs::canonicalize(&out).unwrap_or_else(|_| root.join(&out));
                let root = std::fs::canonicalize(&root).unwrap_or(root);
                match wingfold_kit::deploy::write(
                    t,
                    &out_abs,
                    &root,
                    &r.prerendered,
                    &r.commands,
                    &r.timezone,
                ) {
                    Ok(lines) => {
                        for l in lines {
                            eprintln!("{l}");
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            eprintln!("{app} → {out} ({} files)", r.files);
            for p in &r.routes {
                eprintln!("  {p}");
            }
            if !r.prerendered.is_empty() {
                eprintln!("prerendered: {} pages", r.prerendered.len());
                for (p, n) in &r.prerendered {
                    eprintln!("  {p} ({:.1} KB)", *n as f64 / 1024.0);
                }
            }
            if r.client_bytes.0 > 0 {
                eprintln!(
                    "client files: {:.1} KB ({:.1} KB with brotli)",
                    r.client_bytes.0 as f64 / 1024.0,
                    r.client_bytes.1 as f64 / 1024.0
                );
            }
            if let Some((n, before, after)) = r.images {
                eprintln!(
                    "images: {n} <img> as WebP / AVIF in several widths ({:.1} KB → largest WebP {:.1} KB)",
                    before as f64 / 1024.0,
                    after as f64 / 1024.0
                );
            }
            if let Some((before, after, renamed)) = r.css {
                eprintln!(
                    "CSS: {:.1} KB → {:.1} KB (shared + per page{})",
                    before as f64 / 1024.0,
                    after as f64 / 1024.0,
                    if renamed > 0 {
                        format!(", {renamed} class names shortened")
                    } else {
                        String::new()
                    }
                );
            }
            // How to start each runtime that was built.
            let built = |r: &str| {
                opts.runtimes
                    .as_ref()
                    .is_none_or(|l| l.iter().any(|x| x == r))
            };
            let starts: Vec<String> = [
                ("node", format!("node {out}/server/node.js")),
                ("bun", format!("bun {out}/server/bun.js")),
                (
                    "deno",
                    format!("deno run --allow-net --allow-read --allow-env {out}/server/deno.js"),
                ),
                ("workers", format!("Workers: {out}/server/workers.js")),
            ]
            .into_iter()
            .filter(|(r, _)| built(r))
            .map(|(_, s)| s)
            .collect();
            eprintln!("  {}", starts.join("  /  "));
            run::report(&r, &out, &built);
            ExitCode::SUCCESS
        }
        Err(problems) => {
            print_problems(problems);
            ExitCode::FAILURE
        }
    }
}

fn create_cmd(args: &[String]) -> ExitCode {
    let ai = !args.iter().any(|a| a == "--no-ai");
    let (mut dir, mut wf_path, mut wf_git, mut wf_version) = (None, None, None, None::<String>);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--wingfold-path" => wf_path = it.next().cloned(),
            "--wingfold-git" => wf_git = it.next().cloned(),
            "--wingfold-version" => wf_version = it.next().cloned(),
            "--db" | "--orm" | "--ci" => {
                it.next();
            }
            s if !s.starts_with("--") => dir = Some(s.to_string()),
            _ => {}
        }
    }
    let Some(dir) = dir else {
        return usage();
    };
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .map(|i| args.get(i + 1).map(String::as_str))
    };
    let db = match value("--db") {
        None => None,
        Some(Some(v)) if create::Db::parse(v).is_some() => create::Db::parse(v),
        Some(other) => {
            eprintln!(
                "--db takes sqlite, postgres or mysql ({})",
                other.unwrap_or("no value")
            );
            return ExitCode::from(2);
        }
    };
    let orm = match value("--orm") {
        None => None,
        Some(Some(v)) if create::Orm::parse(v).is_some() => create::Orm::parse(v),
        Some(other) => {
            eprintln!(
                "--orm takes drizzle or prisma ({})",
                other.unwrap_or("no value")
            );
            return ExitCode::from(2);
        }
    };
    let ci = match value("--ci") {
        None => false,
        Some(Some("github")) => true,
        Some(other) => {
            eprintln!("--ci takes github ({})", other.unwrap_or("no value"));
            return ExitCode::from(2);
        }
    };
    let add_ci = |files: Vec<String>, rust: bool| -> Result<Vec<String>, String> {
        if !ci {
            return Ok(files);
        }
        let file = create::write_ci(Path::new(&dir), rust, db)?;
        Ok(files.into_iter().chain([file]).collect())
    };
    if orm.is_some() && db.is_none() {
        eprintln!("--orm goes with --db (for example --db postgres --orm prisma)");
        return ExitCode::from(2);
    }
    if args.iter().any(|a| a == "--rust" || a == "--shuttle") {
        let shuttle = args.iter().any(|a| a == "--shuttle");
        if shuttle && db.is_some() {
            eprintln!("--db and --shuttle cannot be used together (the Shuttle template has no database setup)");
            return ExitCode::from(2);
        }
        if orm.is_some() {
            eprintln!("--orm is for TypeScript apps; a Rust app uses SQLx");
            return ExitCode::from(2);
        }
        // By default the crates come from crates.io, in this command's own version.
        let git = wf_git.or_else(|| std::env::var("WF_GIT").ok());
        let source = match (wf_path, wf_version, git) {
            (Some(p), _, _) => {
                create::WfSource::Path(std::fs::canonicalize(&p).unwrap_or_else(|_| p.into()))
            }
            (None, Some(v), _) => create::WfSource::Version(v),
            (None, None, Some(url)) => create::WfSource::Git(url),
            (None, None, None) => create::WfSource::Version(env!("CARGO_PKG_VERSION").into()),
        };
        return match create::create_rust(
            Path::new(&dir),
            ai,
            &create::RustApp {
                shuttle,
                source,
                db,
            },
        )
        .and_then(|f| add_ci(f, true))
        {
            Ok(files) => {
                eprintln!(
                    "created a Wingfold Kit app with a Rust server{} in {dir} ({} files)\n",
                    if shuttle { " for Shuttle" } else { "" },
                    files.len()
                );
                eprintln!("  cd {dir}\n  cargo run              # http://localhost:3000\n  wingfold kit dev app   # rebuilds on change\n");
                if shuttle {
                    eprintln!("deploy to Shuttle: shuttle deploy");
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let with_orm = db.map(|d| (d, orm.unwrap_or(create::Orm::Drizzle)));
    let files = create::create(Path::new(&dir), ai, with_orm).and_then(|f| add_ci(f, false));
    let db = with_orm;
    match files {
        Ok(files) => {
            eprintln!(
                "created a Wingfold Kit app in {dir} ({} files{})\n",
                files.len(),
                match db {
                    Some((d, o)) => format!(", with a database ({} and {})", o.label(), d.label()),
                    None => String::new(),
                }
            );
            if matches!(db, Some((d, _)) if d != create::Db::Sqlite) {
                eprintln!("start the database first and set DATABASE_URL (or use the default in app/wf.json)");
            }
            eprintln!(
                "  cd {dir}\n  npm install\n  npm run dev        # http://localhost:3000{}\n",
                if db.is_some() {
                    " (applies the migrations first)"
                } else {
                    ""
                }
            );
            if ai {
                eprintln!("for AI assistants: AGENTS.md, CLAUDE.md, .claude/skills/wingfold-kit/ (--no-ai to leave them out)");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn check_cmd(args: &[String]) -> ExitCode {
    let mut paths = Vec::new();
    let (mut explain, mut types, mut emit_dts, mut json, mut perf) =
        (false, false, false, false, false);
    let mut tsc = None;
    let mut root = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--explain" => {
                explain = true;
                perf = true;
            }
            // WF201–WF204 (a value or function runs in JS, not WASM): performance notes, hidden unless asked.
            "--perf" => perf = true,
            // For tools and AI agents: one JSON document on stdout, nothing else.
            "--json" => json = true,
            "--types" => types = true,
            "--emit-dts" => {
                types = true;
                emit_dts = true;
            }
            "--tsc" => tsc = it.next().map(std::path::PathBuf::from),
            "--root" => root = it.next().map(std::path::PathBuf::from),
            _ => paths.push(a.clone()),
        }
    }
    let files = collect(&paths);
    if files.is_empty() {
        return usage();
    }
    let (mut errors, mut warnings, mut hidden) = (0, 0, 0);
    let mut sources = std::collections::HashMap::new();
    let mut records: Vec<serde_json::Value> = Vec::new();
    // One diagnostic: printed for people, or kept for --json.
    let report = |records: &mut Vec<serde_json::Value>,
                  file: &str,
                  source: &str,
                  d: &Diagnostic,
                  from: &str| {
        if !json {
            print_diagnostic(file, source, d);
            return;
        }
        let (line, column) = wingfold_syntax::line_col(source, d.span.start);
        let (end_line, end_column) =
            wingfold_syntax::line_col(source, d.span.end.max(d.span.start));
        records.push(serde_json::json!({
            "file": file,
            "line": line,
            "column": column,
            "endLine": end_line,
            "endColumn": end_column,
            "severity": if d.severity == Severity::Error { "error" } else { "warning" },
            "code": d.code,
            "message": d.message,
            "help": d.help,
            "source": from,
        }));
    };
    for f in &files {
        let file = f.to_string_lossy().into_owned();
        let source = match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {file}: {e}");
                errors += 1;
                continue;
            }
        };
        if file.ends_with(".wf.ts") {
            // A module has no template: what matters is that it compiles.
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            for d in wingfold_js::compile_module(&source, &name, &Default::default()).diagnostics {
                report(&mut records, &file, &source, &d, "wf");
                if d.severity == Severity::Error {
                    errors += 1;
                } else {
                    warnings += 1;
                }
            }
        }
        if file.ends_with(".wf") {
            let out = build(&source, &component_name(&file));
            for d in &out.diagnostics {
                if !perf && d.severity != Severity::Error && d.code.starts_with("WF20") {
                    hidden += 1;
                    continue;
                }
                report(&mut records, &file, &source, d, "wf");
                if d.severity == Severity::Error {
                    errors += 1;
                } else {
                    warnings += 1;
                }
            }
            if explain && !json {
                if let Some(ir) = &out.ir {
                    print_explain(ir);
                }
            }
        }
        sources.insert(f.clone(), source);
    }
    if types {
        let cwd = std::env::current_dir().unwrap_or_default();
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        // What the apps import but `kit build` / `kit dev` write ($api.ts, $env.ts, …): a new or
        // cloned app does not have them yet.
        let apps = kit_apps(&files);
        for app in &apps {
            let rust = app.parent().is_some_and(is_rust_server);
            let Err(problems) = wingfold_kit::generate(app, rust, wingfold_kit::GenerateFor::Check)
            else {
                continue;
            };
            for p in problems {
                errors += 1;
                let file = p.file.strip_prefix(&cwd).unwrap_or(&p.file).display();
                let message = p.message.unwrap_or_default();
                if json {
                    records.push(serde_json::json!({ "file": file.to_string(), "line": null, "column": null, "endLine": null, "endColumn": null, "severity": "error", "code": "KIT", "message": message, "help": null, "source": "wf" }));
                } else {
                    eprintln!("{file}: error[KIT]: {message}");
                }
            }
        }
        // Run inside an app (app/routes): the app is the root, so `../$api.ts` is in the project.
        let root = root.unwrap_or_else(|| {
            apps.iter()
                .find(|app| cwd.starts_with(app))
                .cloned()
                .unwrap_or(cwd)
        });
        // tsc's message names the module. In a Rust app, these two come from cargo.
        let help = |file: &Path, code: &str, message: &str| {
            let generated = code == "TS2307"
                && ["/$api.ts'", "/$types'", "/$types.ts'"]
                    .iter()
                    .any(|m| message.contains(m));
            (generated
                && file
                    .canonicalize()
                    .is_ok_and(|f| f.ancestors().any(is_rust_server)))
            .then_some("run cargo build once: it writes $api.ts and $types.ts")
        };
        let type_root = root.clone();
        match wingfold_types::check(
            &files,
            &wingfold_types::CheckOptions {
                root,
                tsc,
                emit_dts,
            },
        ) {
            Ok(diags) => {
                for d in diags {
                    errors += 1;
                    let code: &'static str = Box::leak(d.code.into_boxed_str());
                    match (&d.file, d.wf_offset) {
                        (Some(f), Some(at)) => {
                            let source = sources.get(f).map(String::as_str).unwrap_or("");
                            let help = help(f, code, &d.message);
                            let mut diag = Diagnostic::error(
                                code,
                                d.message,
                                wingfold_syntax::ast::Span::new(at, at + 1),
                            );
                            diag.help = help.map(String::from);
                            report(&mut records, &f.to_string_lossy(), source, &diag, "ts");
                        }
                        (Some(f), None) => {
                            let (l, c) = d.line_col.unwrap_or((1, 1));
                            // tsc names it from the root it ran in.
                            let help = help(&type_root.join(f), code, &d.message);
                            if json {
                                records.push(serde_json::json!({ "file": f.to_string_lossy(), "line": l, "column": c, "endLine": l, "endColumn": c, "severity": "error", "code": code, "message": d.message, "help": help, "source": "ts" }));
                            } else {
                                eprintln!("{}:{l}:{c}: error[{code}]: {}", f.display(), d.message);
                                if let Some(h) = help {
                                    eprintln!("       = help: {h}");
                                }
                            }
                        }
                        (None, _) => {
                            if json {
                                records.push(serde_json::json!({ "file": null, "line": null, "column": null, "endLine": null, "endColumn": null, "severity": "error", "code": code, "message": d.message, "help": null, "source": "ts" }));
                            } else {
                                eprintln!("error[{code}]: {}", d.message);
                            }
                        }
                    }
                }
            }
            Err(e) => {
                if json {
                    records.push(serde_json::json!({ "file": null, "line": null, "column": null, "endLine": null, "endColumn": null, "severity": "error", "code": "TYPES", "message": format!("type check: {e}"), "help": null, "source": "ts" }));
                } else {
                    eprintln!("type check: {e}");
                }
                errors += 1;
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({ "files": files.len(), "errors": errors, "warnings": warnings, "diagnostics": records })
        );
    } else {
        eprintln!(
            "{} files: {errors} errors, {warnings} warnings{}",
            files.len(),
            if hidden > 0 {
                format!(" ({hidden} more performance notes: shown with --perf)")
            } else {
                String::new()
            }
        );
    }
    if errors > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Where the dev half of the runtime is, next to the runtime given with --runtime.
fn dev_runtime(runtime: &str) -> String {
    wingfold_js::runtime_part(runtime, "dev")
}

/// `wingfold build --dev`: the component's default export goes through `register`
/// (the debug panel and the DevTools extension see it).
fn dev_module(code: &str, dev: &str, file: &str, names: &str) -> String {
    if !code.contains("export default function ") {
        return code.to_string();
    }
    let body = code.replacen(
        "export default function ",
        "const __wf_default = function ",
        1,
    );
    format!("import {{ register as __wf_register }} from {dev:?};\n{body}\nexport default __wf_register({file:?}, __wf_default, {names});\n")
}

fn build_cmd(args: &[String]) -> ExitCode {
    let mut files = Vec::new();
    let mut out_dir = None;
    let mut opts = wingfold_js::JsOptions::default();
    let mut emit_wat = false;
    let mut ssr = false;
    let mut dev = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ssr" => ssr = true,
            "--dev" => dev = true,
            "--wasm" => opts.engine = wingfold_js::Engine::Wasm,
            "--auto" => opts.engine = wingfold_js::Engine::Auto,
            "--static-js" => opts.engine = wingfold_js::Engine::StaticJs,
            "--dynamic-js" => opts.engine = wingfold_js::Engine::Js,
            "--wat" => emit_wat = true,
            // Workers as files (`<Name>.heavy.js`; `worker` components use worker.js next to the runtime).
            "--worker-files" => opts.worker_files = true,
            "--wasm-load" => {
                opts.wasm_load = match it.next().map(String::as_str) {
                    Some("fetch") => wingfold_js::WasmLoad::Fetch,
                    Some("import") => wingfold_js::WasmLoad::Import,
                    Some("embed") => wingfold_js::WasmLoad::Embed,
                    other => {
                        eprintln!(
                            "--wasm-load takes fetch, import or embed (got: {})",
                            other.unwrap_or("nothing")
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--out" => out_dir = it.next().cloned(),
            "--runtime" => opts.runtime = it.next().cloned().unwrap_or(opts.runtime),
            _ => files.push(a.clone()),
        }
    }
    opts.server = ssr;
    let Some(out_dir) = out_dir else {
        return usage();
    };
    if files.is_empty() {
        return usage();
    }
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("cannot create {out_dir}: {e}");
        return ExitCode::FAILURE;
    }
    // Folders: every .wf, .wf.ts and .ts inside. The output keeps the folders below the
    // inputs' common folder, so relative imports (`./lib/Card.wf` → `./lib/Card.js`) resolve.
    let from_stdin = args.iter().any(|a| a == "--stdin");
    let (files, base_dir) = if from_stdin {
        (files, PathBuf::new())
    } else {
        build_inputs(&files)
    };
    // Where each file goes under --out: its folder below the common one.
    let dest_dir_of = |file: &str| {
        let rel_dir = Path::new(file)
            .parent()
            .and_then(|p| p.strip_prefix(&base_dir).ok())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Path::new(&out_dir).join(rel_dir)
    };
    // Before anything is written: no two of them go to one file.
    let mut outputs = wingfold_ir::outputs::Outputs::default();
    let mut failed = false;
    for file in &files {
        let dest = dest_dir_of(file).join(format!("{}.js", build_stem(base_name(file))));
        if let Err(e) = outputs.claim(&dest, Path::new(file)) {
            eprintln!("error: {e}");
            failed = true;
        }
    }
    if failed {
        return ExitCode::FAILURE;
    }
    for file in &files {
        // `--stdin`: the text comes from stdin (an editor's unsaved buffer); `file` names it.
        let read = if from_stdin {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map(|_| s)
        } else {
            std::fs::read_to_string(file)
        };
        let source = match read {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {file}: {e}");
                failed = true;
                continue;
            }
        };
        let base = base_name(file);
        let dest_dir = dest_dir_of(file);
        if let Err(e) = std::fs::create_dir_all(&dest_dir) {
            eprintln!("cannot create {}: {e}", dest_dir.display());
            failed = true;
            continue;
        }
        let stem = build_stem(base);
        let out = if base.ends_with(".ts") {
            // .wf.ts, or a plain TypeScript module next to the components (types removed, imports rewritten)
            wingfold_js::compile_module(&source, base, &opts)
        } else if ssr {
            wingfold_js::compile_component_ssr(&source, stem, &opts)
        } else {
            wingfold_js::compile_component(&source, stem, &opts)
        };
        for d in &out.diagnostics {
            print_diagnostic(file, &source, d);
        }
        let wasm_bytes = out.wasm_file(opts.wasm_load).map(<[u8]>::to_vec);
        let is_component = !base.ends_with(".ts");
        let dev_names = out.dev_names_js();
        let in_worker = out
            .code
            .as_deref()
            .is_some_and(|c| c.contains("$engine_worker.wasm_load_worker("));
        if let Some(h) = &out.heavy_file {
            let dest = dest_dir.join(format!("{stem}.heavy.js"));
            if let Err(e) = outputs.claim(&dest, Path::new(file)) {
                eprintln!("error: {e}");
                failed = true;
            } else if let Err(e) = std::fs::write(&dest, h) {
                eprintln!("cannot write {}: {e}", dest.display());
                failed = true;
            }
        }
        match out.code {
            Some(code) => {
                // --dev: components tell the debug panel they were created (runtime/dev.ts).
                let code = if dev && !ssr && is_component {
                    dev_module(
                        &code,
                        &dev_runtime(&opts.runtime),
                        &file.replace('\\', "/"),
                        &dev_names,
                    )
                } else {
                    code
                };
                let dest = dest_dir.join(format!("{stem}.js"));
                if let Err(e) = std::fs::write(&dest, code) {
                    eprintln!("cannot write {}: {e}", dest.display());
                    failed = true;
                } else {
                    eprintln!("{file} → {}", dest.display());
                }
                if ssr {
                    continue;
                }
                if in_worker {
                    eprintln!("  worker → the WASM part runs in a Worker (the first render on the main thread)");
                }
                for why in &out.heavy_main {
                    eprintln!("  $derived.heavy on the main thread ({why})");
                }
                if let Some(why) = &out.dynamic_reason {
                    eprintln!("  auto → JS with run-time dependency tracking ({why})");
                }
                if let Some(plan) = &out.wasm {
                    let names: Vec<&str> = plan.slots.iter().map(|s| s.name.as_str()).collect();
                    let (label, size) = if out.engine == wingfold_js::Engine::Wasm {
                        ("WASM", format!(", {} bytes", plan.bytes.len()))
                    } else {
                        ("static JS", String::new())
                    };
                    if opts.engine == wingfold_js::Engine::Auto {
                        match &out.choice {
                            // `worker` already said where it goes (WASM, in the Worker).
                            EngineChoice::Component(how) if how == "worker" => {}
                            EngineChoice::Component(how) => {
                                eprintln!("  auto → {label} (the component sets {how})")
                            }
                            EngineChoice::Auto(why) => {
                                eprintln!("  auto → {label} ({why})");
                                if plan.heavy.is_some() {
                                    eprintln!("  hint: <script lang=\"ts\" worker> runs this computation in a Worker, so it doesn't block the main thread");
                                }
                            }
                            EngineChoice::Build => {}
                        }
                    }
                    eprintln!(
                        "  {label}: {} ({} handlers, {} bindings{size})",
                        names.join(", "),
                        plan.handler_count,
                        plan.root_bindings.len()
                    );
                    for (name, why) in &plan.fallbacks {
                        eprintln!("  JS:   {name} ← {why}");
                    }
                    if let Some(bytes) = &wasm_bytes {
                        let wasm = dest_dir.join(format!("{stem}.wasm"));
                        if let Err(e) = std::fs::write(&wasm, bytes) {
                            eprintln!("cannot write {}: {e}", wasm.display());
                            failed = true;
                        } else {
                            eprintln!("  → {}", wasm.display());
                        }
                    }
                    if emit_wat {
                        let _ = std::fs::write(dest_dir.join(format!("{stem}.wat")), &plan.wat);
                    }
                } else if opts.engine != wingfold_js::Engine::Js && base.ends_with(".wf") {
                    eprintln!(
                        "  {}: all JS with run-time tracking",
                        wingfold_js::NOTHING_COMPILED
                    );
                }
            }
            None => failed = true,
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn base_name(file: &str) -> &str {
    Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("out")
}

/// `Card.wf`, `Card.wf.ts` and `Card.ts` → `Card` (written to `Card.js`).
fn build_stem(base: &str) -> &str {
    [".wf.ts", ".ts", ".wf"]
        .iter()
        .find_map(|e| base.strip_suffix(e))
        .unwrap_or(base)
}

/// `wingfold build`'s inputs: files as given, folders expanded to the .wf, .wf.ts and .ts
/// files inside (not .d.ts, node_modules or hidden folders), with the folder they have in common.
fn build_inputs(args: &[String]) -> (Vec<String>, PathBuf) {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            if p.is_dir() {
                walk(&p, out);
            } else if is_build_input(name) {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    let mut files = Vec::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for a in args {
        let p = Path::new(a);
        if p.is_dir() {
            walk(p, &mut files);
            dirs.push(p.to_path_buf());
        } else {
            files.push(a.clone());
            dirs.push(p.parent().map(Path::to_path_buf).unwrap_or_default());
        }
    }
    // the deepest folder every input is under
    let mut base = dirs.first().cloned().unwrap_or_default();
    for d in &dirs[1.min(dirs.len())..] {
        while !d.starts_with(&base) {
            if !base.pop() {
                break;
            }
        }
    }
    (files, base)
}

fn is_build_input(name: &str) -> bool {
    name.ends_with(".wf")
        || (name.ends_with(".ts") && !name.ends_with(".d.ts") && !name.ends_with(".d.wf.ts"))
}

fn exit_for(out: &BuildOutput) -> ExitCode {
    if out.has_errors() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn component_name(file: &str) -> String {
    let stem = Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Component");
    stem.split('.').next().unwrap_or(stem).to_string()
}

fn print_diagnostic(file: &str, source: &str, d: &Diagnostic) {
    let (line, col) = wingfold_syntax::line_col(source, d.span.start);
    let level = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    eprintln!("{file}:{line}:{col}: {level}[{}]: {}", d.code, d.message);
    if let Some(text) = source.lines().nth(line - 1) {
        let width = (d.span.end.saturating_sub(d.span.start) as usize)
            .clamp(1, text.chars().count().saturating_sub(col - 1).max(1));
        eprintln!("  {line:>4} | {text}");
        eprintln!("       | {}{}", " ".repeat(col - 1), "^".repeat(width));
    }
    if let Some(h) = &d.help {
        eprintln!("       = help: {h}");
    }
}

fn place(p: &Placement) -> String {
    match p {
        Placement::Wasm => "WASM".into(),
        Placement::Js { reasons } => format!("JS   ← {}", reasons.join("; ")),
    }
}

fn print_explain(ir: &ComponentIr) {
    let name_of = |id: &u32| ir.signals[*id as usize].name.clone();
    let deps = |ids: &[u32]| {
        if ids.is_empty() {
            String::new()
        } else {
            format!(
                "  [deps: {}]",
                ids.iter().map(name_of).collect::<Vec<_>>().join(", ")
            )
        }
    };

    println!("== {} ==", ir.name);
    println!("\nvalues:");
    for s in &ir.signals {
        let kind = match s.kind {
            SignalKind::Prop => "prop",
            SignalKind::State => "state",
            SignalKind::Derived => "derived",
            SignalKind::DerivedHeavy => "derived.heavy",
            SignalKind::Imported => "import",
        };
        println!(
            "  {:<14} {:<14} {:<14} {}{}",
            s.name,
            kind,
            type_name(&s.ty),
            place(&s.placement),
            deps(&s.deps)
        );
    }
    if !ir.functions.is_empty() {
        println!("\nfunctions:");
        for f in &ir.functions {
            let writes = if f.writes.is_empty() {
                String::new()
            } else {
                format!(
                    "  [writes: {}]",
                    f.writes.iter().map(name_of).collect::<Vec<_>>().join(", ")
                )
            };
            println!("  {:<14} {}{}", f.name, place(&f.placement), writes);
        }
    }
    if !ir.host_exports.is_empty() {
        println!("\nhost (always JS): {}", ir.host_exports.join(", "));
    }
    println!("\ntemplate:");
    for b in &ir.template.blocks {
        println!("  block {}  {}", b.id, b.html);
        for bind in &b.bindings {
            let (what, e) = match &bind.kind {
                BindingKind::Text { value } => ("text", Some(value)),
                BindingKind::ElementText { value } => ("textContent", Some(value)),
                BindingKind::Attr { name, value } => (name.as_str(), Some(value)),
                BindingKind::Event { event, handler } => (event.as_str(), Some(handler)),
                BindingKind::Bind { target, .. } => ("bind", Some(target)),
                BindingKind::Spread { value } => ("spread", Some(value)),
                BindingKind::Select { value, .. } => ("select", Some(value)),
                BindingKind::If { .. } => ("if", None),
                BindingKind::Each { list, .. } => ("each", Some(list)),
                BindingKind::Await { promise, .. } => ("await", Some(promise)),
                BindingKind::Component { name, .. } => (name.as_str(), None),
                BindingKind::Render { call } => ("render", Some(call)),
            };
            let path = bind
                .path
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(".");
            match e {
                Some(e) => println!(
                    "    @{path:<8} {what:<12} {:<28} {}{}",
                    e.code,
                    place(&e.placement),
                    deps(&e.deps)
                ),
                None => println!("    @{path:<8} {what}"),
            }
        }
    }
}

fn type_name(t: &ValType) -> String {
    match t {
        ValType::I32 => "i32".into(),
        ValType::F64 => "f64".into(),
        ValType::Bool => "bool".into(),
        ValType::Str => "string".into(),
        ValType::Array { elem } => format!("{}[]", type_name(elem)),
        ValType::Struct { name } => name.clone(),
        ValType::Unknown { ts } if ts == "?" => "(inferred)".into(),
        ValType::Unknown { ts } => format!("?{ts}"),
    }
}

/// `wingfold convert`: Vue / React components → .wf (crates/wingfold_convert), then formatted and
/// checked here as `wingfold fmt` and `wingfold check` do. Reported in `wingfold check --json`'s shape.
fn convert_cmd(args: &[String]) -> ExitCode {
    use std::path::{Path, PathBuf};
    let (mut out, mut json, mut no_check) = (None::<PathBuf>, false, false);
    let mut paths: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().map(PathBuf::from),
            "--json" => json = true,
            "--no-check" => no_check = true,
            "-h" | "--help" => paths.clear(),
            _ => paths.push(a.clone()),
        }
        if a == "-h" || a == "--help" {
            break;
        }
    }
    if paths.is_empty() {
        println!(
            "usage: wingfold convert <files|dirs…> [--out <dir>] [--json] [--no-check]

  Rewrites .vue (Vue SFCs) and .jsx / .tsx (React function components) as .wf.
  Without --out, each result is written next to its source. Then wingfold fmt formats it and wingfold check checks it.
  What cannot be converted is reported as WF701–WF704 (--json gives the same shape as wingfold check --json)."
        );
        return if args.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }
    const SKIP: &[&str] = &[
        "node_modules",
        "dist",
        "build",
        ".git",
        ".next",
        ".nuxt",
        ".output",
    ];
    fn walk(p: &Path, acc: &mut Vec<PathBuf>) {
        if p.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(p)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            entries.sort();
            for e in entries {
                let n = e.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !SKIP.contains(&n) && !n.starts_with('.') {
                    walk(&e, acc);
                }
            }
        } else {
            let n = p.to_string_lossy();
            let ok = n.ends_with(".vue") || n.ends_with(".jsx") || n.ends_with(".tsx");
            let skip = [".test.", ".spec.", ".stories."]
                .iter()
                .any(|t| n.contains(t))
                && !n.ends_with(".vue");
            if ok && !skip {
                acc.push(p.to_path_buf());
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut inputs = Vec::new();
    for a in &paths {
        let p = Path::new(a);
        if !p.exists() {
            eprintln!("{a}: not found");
            return ExitCode::from(2);
        }
        walk(&cwd.join(p), &mut inputs);
    }
    // --out keeps the layout under the common folder of the inputs.
    let mut root: PathBuf = inputs
        .first()
        .and_then(|f| f.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default();
    for f in &inputs {
        while !f.starts_with(&root) {
            match root.parent() {
                Some(p) => root = p.to_path_buf(),
                None => break,
            }
        }
    }
    let show = |p: &Path| {
        p.strip_prefix(&cwd)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_string_lossy().into_owned())
    };
    // (file, source text, line, column, endLine, endColumn, error?, code, message, help, from)
    struct D {
        file: String,
        line: usize,
        column: usize,
        end_line: usize,
        end_column: usize,
        error: bool,
        code: String,
        message: String,
        help: Option<String>,
        from: &'static str,
    }
    let mut report: Vec<D> = Vec::new();
    let mut files: Vec<(String, Vec<String>)> = Vec::new();
    let mut sources: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut written: Vec<PathBuf> = Vec::new();
    for f in &inputs {
        let file = f.to_string_lossy().into_owned();
        let src = match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(e) => {
                report.push(D {
                    file: file.clone(),
                    line: 1,
                    column: 1,
                    end_line: 1,
                    end_column: 1,
                    error: true,
                    code: "WF702".into(),
                    message: format!("cannot read: {e}"),
                    help: None,
                    from: "wingfold convert",
                });
                files.push((file, vec![]));
                continue;
            }
        };
        let dir = match &out {
            Some(o) => cwd.join(o).join(
                f.parent()
                    .unwrap()
                    .strip_prefix(&root)
                    .unwrap_or(Path::new("")),
            ),
            None => f.parent().unwrap().to_path_buf(),
        };
        let mut outputs = Vec::new();
        match wingfold_convert::convert(&src, &file) {
            Err(e) => report.push(D {
                file: file.clone(),
                line: 1,
                column: 1,
                end_line: 1,
                end_column: 1,
                error: true,
                code: "WF702".into(),
                message: format!("cannot read: {e}"),
                help: None,
                from: "wingfold convert",
            }),
            Ok(parts) => {
                for c in parts {
                    for i in &c.issues {
                        let (line, column) = wingfold_syntax::line_col(&src, i.start as u32);
                        let (end_line, end_column) = wingfold_syntax::line_col(&src, i.end as u32);
                        report.push(D {
                            file: file.clone(),
                            line,
                            column,
                            end_line,
                            end_column,
                            error: i.code.is_error(),
                            code: i.code.as_str().into(),
                            message: i.message.clone(),
                            help: i.help.clone(),
                            from: "wingfold convert",
                        });
                    }
                    if c.code.is_empty() {
                        continue;
                    }
                    let _ = std::fs::create_dir_all(&dir);
                    let target = dir.join(format!("{}.wf", c.name));
                    // Tidied as wingfold fmt does; left as written when it does not parse (wingfold check says why).
                    let code = wingfold_syntax::format_markup(
                        &c.code,
                        &wingfold_syntax::FormatOptions::default(),
                    )
                    .unwrap_or(c.code);
                    if let Err(e) = std::fs::write(&target, &code) {
                        eprintln!("{}: cannot write ({e})", target.display());
                        continue;
                    }
                    outputs.push(target.to_string_lossy().into_owned());
                    written.push(target);
                }
            }
        }
        sources.insert(file.clone(), src);
        files.push((file, outputs));
    }
    // Check what was written (as wingfold check; WF20x performance notes hidden).
    let checked = !no_check && !written.is_empty();
    if checked {
        for t in &written {
            let file = t.to_string_lossy().into_owned();
            let Ok(source) = std::fs::read_to_string(t) else {
                continue;
            };
            let res = build(&source, &component_name(&file));
            for d in &res.diagnostics {
                if d.severity != Severity::Error && d.code.starts_with("WF20") {
                    continue;
                }
                let (line, column) = wingfold_syntax::line_col(&source, d.span.start);
                let (end_line, end_column) =
                    wingfold_syntax::line_col(&source, d.span.end.max(d.span.start));
                report.push(D {
                    file: file.clone(),
                    line,
                    column,
                    end_line,
                    end_column,
                    error: d.severity == Severity::Error,
                    code: d.code.to_string(),
                    message: d.message.clone(),
                    help: d.help.clone(),
                    from: "wf",
                });
            }
            sources.insert(file, source);
        }
    }
    let errors = report.iter().filter(|d| d.error).count();
    let warnings = report.len() - errors;
    if json {
        let diags: Vec<serde_json::Value> = report
            .iter()
            .map(|d| serde_json::json!({ "file": d.file, "line": d.line, "column": d.column, "endLine": d.end_line, "endColumn": d.end_column, "severity": if d.error { "error" } else { "warning" }, "code": d.code, "message": d.message, "help": d.help, "source": d.from }))
            .collect();
        let fs: Vec<serde_json::Value> = files
            .iter()
            .map(|(s, o)| serde_json::json!({ "source": s, "outputs": o }))
            .collect();
        println!(
            "{}",
            serde_json::json!({ "files": fs, "diagnostics": diags, "errors": errors, "warnings": warnings, "checked": checked })
        );
    } else {
        for (s, o) in &files {
            let o: Vec<String> = o.iter().map(|p| show(Path::new(p))).collect();
            println!(
                "{} → {}",
                show(Path::new(s)),
                if o.is_empty() {
                    "(not written)".into()
                } else {
                    o.join(", ")
                }
            );
        }
        if !report.is_empty() {
            println!();
        }
        for d in &report {
            println!(
                "{}:{}:{}: {}[{}]: {}",
                show(Path::new(&d.file)),
                d.line,
                d.column,
                if d.error { "error" } else { "warning" },
                d.code,
                d.message
            );
            if let Some(text) = sources.get(&d.file).and_then(|s| s.lines().nth(d.line - 1)) {
                println!("  {:>4} | {text}", d.line);
                println!("       | {}^", " ".repeat(d.column - 1));
            }
            if let Some(h) = &d.help {
                println!("       = help: {h}");
            }
            println!();
        }
        println!(
            "{} files → {} components: {errors} errors, {warnings} warnings{}",
            files.len(),
            written.len(),
            if checked {
                " (the conversion report and wingfold check)"
            } else {
                ""
            }
        );
    }
    if errors > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
