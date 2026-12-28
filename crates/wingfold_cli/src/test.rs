//! `wingfold test`: the project's tests, a few processes for all files.
//!
//! A Kit app is built once; in a project without one, the components are compiled. Node runs the test files with `node:test`, one after another in the same
//! process, each with its own copy of the app's modules, page and environment (test_runner.mjs).
//! With a Rust server, `cargo test` runs too.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const RUNNER: &str = include_str!("test_runner.mjs");
/// The comment that gives a test file a process of its own.
const ISOLATE: &str = "@wingfold-test isolate";
/// Files in one process, at most: the modules of each stay in memory.
const PER_PROCESS: usize = 100;
/// Files that make another process worth its start.
const PER_WORKER: usize = 10;

const USAGE: &str = "usage: wingfold test [<files|dirs…>] [--app <dir>] [--frontend | --backend] [--name <text|/regex/>] [--workers <n>] [--isolate] [--reporter spec|dot|tap|junit|…] [--watch]";

/// Which tests: the ones that render components, or the others.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Frontend,
    Backend,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Frontend => "frontend",
            Side::Backend => "backend",
        }
    }
}

struct Options {
    /// None: `app`, if there is one.
    app: Option<String>,
    paths: Vec<PathBuf>,
    name: Option<String>,
    side: Option<Side>,
    workers: Option<usize>,
    isolate: bool,
    reporter: String,
    watch: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        app: None,
        paths: vec![],
        name: None,
        side: None,
        workers: None,
        isolate: false,
        reporter: "spec".into(),
        watch: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--app" => o.app = Some(value()?),
            "--name" => o.name = Some(value()?),
            "--reporter" => o.reporter = value()?,
            "--workers" => {
                let v = value()?;
                o.workers = match v.parse() {
                    Ok(n) if n > 0 => Some(n),
                    _ => return Err(format!("--workers is a number from 1 ({v})")),
                };
            }
            "--isolate" => o.isolate = true,
            "--watch" => o.watch = true,
            "--frontend" | "--backend" => {
                let side = if a == "--backend" {
                    Side::Backend
                } else {
                    Side::Frontend
                };
                if o.side.is_some_and(|s| s != side) {
                    return Err("--frontend or --backend: without them both run".into());
                }
                o.side = Some(side);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => o.paths.push(PathBuf::from(a)),
        }
    }
    Ok(o)
}

pub(crate) fn test_cmd(args: &[String]) -> ExitCode {
    // test_runner.mjs asks for a component that was not compiled before.
    if let [flag, file] = args {
        if flag == "--compile" {
            return match compile(Path::new(file)) {
                Ok(code) => {
                    print!("{code}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    let opts = match parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let cwd = match std::env::current_dir().and_then(|d| d.canonicalize()) {
        Ok(d) => plain(d),
        Err(e) => {
            eprintln!("the current folder: {e}");
            return ExitCode::from(2);
        }
    };
    // A Kit app, or components on their own.
    let name = opts.app.as_deref().unwrap_or("app");
    let app = Some(cwd.join(name)).filter(|a| a.join("routes").is_dir());
    if let (Some(name), None) = (&opts.app, &app) {
        eprintln!("{name}: there is no routes folder");
        return ExitCode::from(2);
    }
    let project = Project {
        rust: app.is_some() && super::is_rust_server(&cwd),
        cwd,
        app,
    };
    if opts.watch {
        return watch(&opts, &project);
    }
    ExitCode::from(run(&opts, &project, &opts.paths))
}

struct Project {
    cwd: PathBuf,
    /// The folder of its Kit app.
    app: Option<PathBuf>,
    /// The app's server is Rust: `cargo test` has its tests.
    rust: bool,
}

/// Runs, and again after each change of the project: only the test files, when nothing else changed.
fn watch(opts: &Options, project: &Project) -> ExitCode {
    use super::run::STOPPED;
    use std::sync::atomic::Ordering;
    if std::env::var_os("CI").is_some_and(|v| !v.is_empty() && v != "false") {
        eprintln!("--watch does not end by itself: not in a CI");
        return ExitCode::from(2);
    }
    let mut paths = opts.paths.clone();
    // What changed while the tests ran last time: the same files again are what the tests write.
    let mut written = vec![];
    loop {
        let before = stamps(&project.cwd);
        run(opts, project, &paths);
        if STOPPED.load(Ordering::SeqCst) {
            return ExitCode::from(130);
        }
        let mut seen = stamps(&project.cwd);
        let mut changed = differing(&before, &seen);
        if changed == written {
            changed.clear();
        } else {
            written.clone_from(&changed);
        }
        if changed.is_empty() {
            eprintln!("\nwatching {} (Ctrl+C to stop)", project.cwd.display());
        }
        while changed.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if STOPPED.load(Ordering::SeqCst) {
                return ExitCode::from(130);
            }
            let now = stamps(&project.cwd);
            if now != seen {
                // (An editor may write several files.)
                std::thread::sleep(std::time::Duration::from_millis(50));
                let now = stamps(&project.cwd);
                changed = differing(&seen, &now);
                seen = now;
            }
        }
        let asked = test_files(&project.cwd, &opts.paths).unwrap_or_default();
        paths = if changed.iter().all(|f| asked.contains(f)) {
            changed
        } else {
            opts.paths.clone()
        };
        eprintln!();
    }
}

type Stamps = std::collections::BTreeMap<PathBuf, std::time::SystemTime>;

/// The files that are new, changed or gone.
fn differing(old: &Stamps, new: &Stamps) -> Vec<PathBuf> {
    old.keys()
        .chain(new.keys().filter(|f| !old.contains_key(*f)))
        .filter(|f| old.get(*f) != new.get(*f))
        .cloned()
        .collect()
}

/// The project's files and when they changed, without what builds write (`app/$api.ts`, `$types.ts`).
fn stamps(cwd: &Path) -> Stamps {
    let mut files = vec![];
    collect(cwd, &mut files, &|n| !n.starts_with('$'));
    files
        .into_iter()
        .filter_map(|f| {
            let t = f.metadata().and_then(|m| m.modified()).ok()?;
            Some((f, t))
        })
        .collect()
}

/// The exit code of the test files when no test was asked for by name or side.
const NONE: u8 = 3;

/// The test files, and `cargo test` of a Rust server. 0: all passed, 1: a test failed, 2: nothing could run.
fn run(opts: &Options, project: &Project, paths: &[PathBuf]) -> u8 {
    // (Files or folders asked for are test files.)
    let cargo = project.rust && opts.side != Some(Side::Frontend) && paths.is_empty();
    let files = match test_files(&project.cwd, paths) {
        Ok(f) => f,
        Err(_) if cargo => vec![],
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let mut files = of_side(files, opts.side);
    if cargo && opts.side.is_some() && !project.cwd.join("node_modules").is_dir() {
        // `--backend` of a Rust server does not need Node.
        if !files.files.is_empty() {
            eprintln!("only cargo test: npm install, for the test files");
        }
        files.files.clear();
    }
    let node = if files.files.is_empty() {
        NONE
    } else {
        run_files(opts, project, &files)
    };
    let cargo = (cargo && !super::run::STOPPED.load(std::sync::atomic::Ordering::SeqCst))
        .then(|| cargo_test(project, opts.name.as_deref()))
        .flatten();
    let word = |code: u8| match code {
        0 => "passed",
        1 => "failed",
        NONE => "none",
        _ => "could not run",
    };
    match cargo {
        Some(c) => {
            eprintln!("\ntest files: {}, cargo test: {}", word(node), word(c));
            let codes = [node, c];
            if codes.contains(&2) {
                2
            } else {
                u8::from(codes.iter().any(|&x| x != 0 && x != NONE))
            }
        }
        None if node == NONE => {
            let side = opts
                .side
                .map_or(String::new(), |s| format!("{} ", s.name()));
            match &opts.name {
                Some(n) => eprintln!("no {side}test matches {n}"),
                None if side.is_empty() => eprintln!("the files have no tests"),
                None => eprintln!("there are no {side}tests"),
            }
            2
        }
        None => node,
    }
}

/// `cargo test`, by name as far as Cargo can (None: it cannot).
fn cargo_test(project: &Project, name: Option<&str>) -> Option<u8> {
    let mut cmd = Command::new("cargo");
    cmd.arg("test").current_dir(&project.cwd);
    if let Some(name) = name {
        if name.starts_with('/') {
            eprintln!("cargo test has no regular expressions: only the test files");
            return None;
        }
        // (`sign in` as a function's name.)
        cmd.arg("--").arg(name.replace(' ', "_"));
    }
    Some(match super::run::wait_code(cmd, "cargo") {
        0 => 0,
        c if c > 128 => c,
        _ => 1,
    })
}

fn run_files(opts: &Options, project: &Project, files: &Files) -> u8 {
    if let Err(e) = check_node() {
        eprintln!("{e}");
        return 2;
    }
    let wf = project.cwd.join(".wf");
    super::run::remove_left_over(&wf, "test-");
    // The name @wingfold/kit/test gives the folder of a process too: whichever comes later removes a
    // folder whose process is gone.
    let dir = wf.join(format!("test-{}-0", std::process::id()));
    let code = run_node(opts, project, files, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    code
}

/// What the test files need, built.
#[derive(Default)]
struct Built {
    app: Option<(PathBuf, PathBuf)>,
    server: Option<PathBuf>,
    components: serde_json::Value,
}

fn build(project: &Project, files: &Files, dir: &Path) -> Result<Built, String> {
    let mut built = Built {
        components: serde_json::json!({}),
        ..Default::default()
    };
    let Some(app) = &project.app else {
        built.components = compile_all(&project.cwd, dir)?;
        return Ok(built);
    };
    // (A test that calls it through a helper: `testApp()` builds then.)
    let uses_app = |f: &PathBuf| {
        std::fs::read_to_string(f)
            .is_ok_and(|t| t.contains("testApp") || t.contains("@wingfold/kit/test"))
    };
    if files.files.iter().any(uses_app) {
        let out = dir.join("app");
        build_app(&project.cwd, app, &out)?;
        let real = |p: &Path| p.canonicalize().map_or_else(|_| p.to_path_buf(), plain);
        built.app = Some((real(app), real(&out)));
        if project.rust {
            built.server = Some(build_server(&project.cwd)?);
        }
    }
    Ok(built)
}

/// The program of a Rust server.
fn build_server(cwd: &Path) -> Result<PathBuf, String> {
    let out = Command::new("cargo")
        .args(["build", "--message-format=json-render-diagnostics"])
        .current_dir(cwd)
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot start cargo: {e}"))?;
    if !out.status.success() {
        return Err("cargo build failed".into());
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find_map(|m| {
            let of = Path::new(m["manifest_path"].as_str()?).parent()?;
            (plain(of.canonicalize().ok()?) == cwd).then_some(())?;
            Some(PathBuf::from(m["executable"].as_str()?))
        })
        .ok_or_else(|| "cargo build made no program".into())
}

fn run_node(opts: &Options, project: &Project, files: &Files, dir: &Path) -> u8 {
    let built = match build(project, files, dir) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}", e.trim_end());
            return 2;
        }
    };

    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let shards = shards(&files.files, opts.isolate, opts.workers, cores);
    // Tests of a database server share one database: at the same time they would empty each other's
    // tables. (With a database for each WF_TEST_WORKER, `--workers` says so.)
    let one_database = std::env::var_os("TEST_DATABASE_URL").is_some_and(|v| !v.is_empty());
    let workers = match opts.workers {
        Some(n) => n,
        None if one_database => 1,
        None => cores,
    };
    let shared = serde_json::json!({
        "cwd": project.cwd,
        "app": built.app.as_ref().map(|a| &a.0), "out": built.app.as_ref().map(|a| &a.1),
        "server": built.server, "whole": files.whole, "compiled": built.components,
    });
    if let Err(e) = write_scripts(dir, &shared, &shards, workers, &opts.reporter) {
        eprintln!("{}: {e}", dir.display());
        return 2;
    }
    let mut cmd = Command::new("node");
    cmd.arg(dir.join("main.mjs")).current_dir(&project.cwd);
    // (Called from a test of `node --test`, Node would take this for a part of it and run nothing.)
    cmd.env_remove("NODE_TEST_CONTEXT");
    match &opts.name {
        Some(n) => cmd.env("WF_TEST_NAME", n),
        None => cmd.env_remove("WF_TEST_NAME"),
    };
    match opts.side {
        Some(s) => cmd.env("WF_TEST_SIDE", s.name()),
        None => cmd.env_remove("WF_TEST_SIDE"),
    };
    // (`testApp()` of another app of the project builds with this Wingfold.)
    if std::env::var_os("WF_BINARY").is_none() {
        if let Ok(exe) = std::env::current_exe() {
            cmd.env("WF_BINARY", exe);
        }
    }
    super::run::wait_code(cmd, "node")
}

/// The app, as `testApp()` builds it.
fn build_app(cwd: &Path, app: &Path, out: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("cannot build {}: {e}", app.display());
    let o = Command::new(std::env::current_exe().map_err(failed)?)
        .args(["kit", "build"])
        // (As it was given: the messages name files under it.)
        .arg(app.strip_prefix(cwd).unwrap_or(app))
        .arg("--out")
        .arg(out)
        .args(["--no-hash", "--no-minify", "--no-compress"])
        .current_dir(cwd)
        .output()
        .map_err(failed)?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).into_owned())
    }
}

/// Every component of the project, for the tests that import them: file → `{ file }`, the JavaScript,
/// or `{ error }`, which only the tests that import it see.
fn compile_all(cwd: &Path, dir: &Path) -> Result<serde_json::Value, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let mut files = vec![];
    collect(cwd, &mut files, &|n| {
        n.ends_with(".wf") || n.ends_with(".wf.ts")
    });
    let mut map = serde_json::Map::new();
    for (i, file) in files.iter().enumerate() {
        let made = match compile(file) {
            Ok(code) => {
                let to = dir.join(format!("{i}.js"));
                std::fs::write(&to, code).map_err(failed)?;
                serde_json::json!({ "file": to })
            }
            Err(e) => serde_json::json!({ "error": e }),
        };
        map.insert(file.to_string_lossy().into_owned(), made);
    }
    Ok(map.into())
}

/// A component or a `.wf.ts` module as one ES module, its imports as they are written.
fn compile(file: &Path) -> Result<String, String> {
    let name = file.to_string_lossy();
    let source = std::fs::read_to_string(file).map_err(|e| format!("cannot read {name}: {e}"))?;
    let opts = wingfold_js::JsOptions {
        keep_imports: true,
        wasm_load: wingfold_js::WasmLoad::Embed,
        ..Default::default()
    };
    let base = super::base_name(&name);
    let out = if base.ends_with(".ts") {
        wingfold_js::compile_module(&source, base, &opts)
    } else {
        wingfold_js::compile_component(&source, super::build_stem(base), &opts)
    };
    out.code.ok_or_else(|| {
        out.diagnostics
            .iter()
            .filter(|d| d.severity == wingfold_ir::Severity::Error)
            .map(|d| {
                let (line, column) = wingfold_syntax::line_col(&source, d.span.start);
                let help = d.help.iter().map(|h| format!("\n  {h}"));
                format!(
                    "{name}:{line}:{column}: {} ({}){}",
                    d.message,
                    d.code,
                    help.collect::<String>()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// Which files run in which process. More processes than workers when there are many files: each
/// ends after its share, and its memory is free again.
fn shards(
    files: &[PathBuf],
    isolate: bool,
    workers: Option<usize>,
    cores: usize,
) -> Vec<Vec<PathBuf>> {
    let (own, together): (Vec<_>, Vec<_>) = files
        .iter()
        .cloned()
        .partition(|f| isolate || wants_isolation(f));
    let mut out = vec![];
    if !together.is_empty() {
        let n = workers
            .unwrap_or_else(|| cores.min(together.len().div_ceil(PER_WORKER)))
            .max(together.len().div_ceil(PER_PROCESS))
            .min(together.len());
        out = vec![vec![]; n];
        for (i, f) in together.into_iter().enumerate() {
            out[i % n].push(f);
        }
    }
    out.extend(own.into_iter().map(|f| vec![f]));
    out
}

struct Files {
    files: Vec<PathBuf>,
    /// Those that say at their top that all their tests are of the side asked for.
    whole: Vec<PathBuf>,
}

/// The files that can have tests of a side. Which tests they are, test_runner.mjs tells.
fn of_side(files: Vec<PathBuf>, side: Option<Side>) -> Files {
    let mut out = Files {
        files: vec![],
        whole: vec![],
    };
    let Some(side) = side else {
        out.files = files;
        return out;
    };
    for f in files {
        let said = [Side::Frontend, Side::Backend]
            .into_iter()
            .find(|s| says(&f, &format!("@wingfold-test {}", s.name())));
        match said {
            Some(s) if s == side => out.whole.push(f.clone()),
            Some(_) => continue,
            // A test that renders has `render(` in it, and so has its file.
            None if side == Side::Frontend
                && std::fs::read_to_string(&f).is_ok_and(|t| !t.contains("render")) =>
            {
                continue
            }
            None => {}
        }
        out.files.push(f);
    }
    out
}

/// `// @wingfold-test isolate` in the comments at the top.
fn wants_isolation(file: &Path) -> bool {
    says(file, ISOLATE)
}

/// Whether a comment at the top of the file has this text.
fn says(file: &Path, text: &str) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .take_while(|l| {
                l.is_empty() || ["//", "/*", "*", "#!"].iter().any(|c| l.starts_with(c))
            })
            .any(|l| l.contains(text))
    })
}

fn write_scripts(
    dir: &Path,
    project: &serde_json::Value,
    shards: &[Vec<PathBuf>],
    workers: usize,
    reporter: &str,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("runner.mjs"), RUNNER)?;
    let mut scripts = vec![];
    for (i, files) in shards.iter().enumerate() {
        let path = dir.join(format!("shard-{}.mjs", i + 1));
        let files = serde_json::json!(files);
        std::fs::write(
            &path,
            format!(
                "import {{ shard }} from \"./runner.mjs\";\nawait shard({files}, {project});\n"
            ),
        )?;
        scripts.push(path);
    }
    let main = serde_json::json!({ "shards": scripts, "workers": workers, "reporter": reporter });
    std::fs::write(
        dir.join("main.mjs"),
        format!("import {{ main }} from \"./runner.mjs\";\nawait main({main});\n"),
    )
}

/// The test files of the paths given (none: the project), sorted.
fn test_files(cwd: &Path, paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut files = vec![];
    if paths.is_empty() {
        collect(cwd, &mut files, &is_test);
    }
    for p in paths {
        let full = cwd.join(p);
        if full.is_dir() {
            collect(&full, &mut files, &is_test);
        } else if full.is_file() {
            // (Named: whatever it is called.)
            files.push(full);
        } else {
            return Err(format!("{}: no such file or folder", p.display()));
        }
    }
    let mut files: Vec<PathBuf> = files
        .into_iter()
        .map(|f| f.canonicalize().map_or(f, plain))
        .collect();
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Err("there are no test files (*.test.ts, *.test.js, …)".into());
    }
    Ok(files)
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>, wanted: &dyn Fn(&str) -> bool) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // (Links are not followed: they may lead back up.)
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            let skip = name.starts_with('.')
                || ["node_modules", "dist", "target"].contains(&name.as_str());
            if !skip {
                collect(&path, files, wanted);
            }
        } else if wanted(&name) {
            files.push(path);
        }
    }
}

fn is_test(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        stem.ends_with(".test") && ["ts", "mts", "js", "mjs"].contains(&ext)
    })
}

/// Node 22.18: runs TypeScript as it is, and has `module.registerHooks`.
fn check_node() -> Result<(), String> {
    let out = Command::new("node")
        .arg("--version")
        .output()
        .map_err(|e| {
            format!("cannot start node: {e}. wingfold test needs Node.js 22.18 or later")
        })?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = text
        .trim_start_matches('v')
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0));
    let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    // (23 had neither until it ended; 24 has both.)
    if version >= (24, 0) || (version.0 == 22 && version.1 >= 18) {
        return Ok(());
    }
    Err(format!(
        "wingfold test needs Node.js 22.18 or later, or 24 (this is {text})"
    ))
}

/// Windows: `C:\…` rather than `\\?\C:\…`, which Node's URLs do not take.
fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC") => PathBuf::from(s),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: usize) -> Vec<PathBuf> {
        (0..n)
            .map(|i| PathBuf::from(format!("/none/{i}.test.ts")))
            .collect()
    }

    #[test]
    fn files_are_shared_out() {
        let count = |n, isolate, workers, cores| shards(&names(n), isolate, workers, cores).len();
        assert_eq!(count(5, false, None, 8), 1);
        assert_eq!(count(25, false, None, 8), 3);
        assert_eq!(count(500, false, None, 2), 5, "100 in one process at most");
        assert_eq!(count(3, false, Some(8), 2), 3);
        assert_eq!(count(5, true, None, 2), 5);
        let all: usize = shards(&names(25), false, None, 8)
            .iter()
            .map(Vec::len)
            .sum();
        assert_eq!(all, 25);
    }

    #[test]
    fn test_file_names() {
        assert!(is_test("a.test.ts") && is_test("a.b.test.mjs"));
        assert!(!is_test("test.ts") && !is_test("a.test.d.ts") && !is_test("a.test.wf"));
    }

    #[test]
    fn options() {
        let p = |a: &[&str]| parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let o = p(&["tests", "--name", "log in", "--workers", "2"])
            .ok()
            .unwrap();
        assert_eq!(
            (o.paths.len(), o.name.as_deref(), o.workers),
            (1, Some("log in"), Some(2))
        );
        assert_eq!(p(&["--backend"]).ok().unwrap().side, Some(Side::Backend));
        assert!(p(&["--backend", "--frontend"]).is_err());
        assert!(
            p(&["--workers", "0"]).is_err() && p(&["--nope"]).is_err() && p(&["--app"]).is_err()
        );
    }
}
