//! `wingfold test`: the project's tests, a few processes for all files.
//!
//! The app is built once. Node runs the test files with `node:test`, one after another in the same
//! process, each with its own copy of the app's modules, page and environment (test_runner.mjs).

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const RUNNER: &str = include_str!("test_runner.mjs");
/// The comment that gives a test file a process of its own.
const ISOLATE: &str = "@wingfold-test isolate";
/// Files in one process, at most: the modules of each stay in memory.
const PER_PROCESS: usize = 100;
/// Files that make another process worth its start.
const PER_WORKER: usize = 10;

const USAGE: &str = "usage: wingfold test [<files|dirs…>] [--app <dir>] [--frontend | --backend] [--name <text|/regex/>] [--workers <n>] [--isolate] [--reporter spec|dot|tap|junit|…]";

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
    app: String,
    paths: Vec<PathBuf>,
    name: Option<String>,
    side: Option<Side>,
    workers: Option<usize>,
    isolate: bool,
    reporter: String,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        app: "app".into(),
        paths: vec![],
        name: None,
        side: None,
        workers: None,
        isolate: false,
        reporter: "spec".into(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--app" => o.app = value()?,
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
    let app = cwd.join(&opts.app);
    if !app.join("routes").is_dir() {
        eprintln!(
            "{}: there is no routes folder (--app <dir> names the app)",
            opts.app
        );
        return ExitCode::from(2);
    }
    let files = match test_files(&cwd, &opts.paths) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let Files { files, whole } = of_side(files, opts.side);
    if files.is_empty() {
        eprintln!("there are no {} tests", opts.side.map_or("", Side::name));
        return ExitCode::from(2);
    }
    if let Err(e) = check_node() {
        eprintln!("{e}");
        return ExitCode::from(2);
    }

    let wf = cwd.join(".wf");
    super::run::remove_left_over(&wf, "test-");
    // The name @wingfold/kit/test gives the folder of a process too: whichever comes later removes a
    // folder whose process is gone.
    let dir = wf.join(format!("test-{}-0", std::process::id()));
    let code = run(&opts, &cwd, &app, &files, &whole, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    code
}

fn run(
    opts: &Options,
    cwd: &Path,
    app: &Path,
    files: &[PathBuf],
    whole: &[PathBuf],
    dir: &Path,
) -> ExitCode {
    let out = dir.join("app");
    // As `testApp()` builds it.
    let built = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .args(["kit", "build", &opts.app, "--out"])
            .arg(&out)
            .args(["--no-hash", "--no-minify", "--no-compress"])
            .current_dir(cwd)
            .output()
    });
    match built {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            eprint!("{}", String::from_utf8_lossy(&o.stderr));
            return ExitCode::from(2);
        }
        Err(e) => {
            eprintln!("cannot build {}: {e}", opts.app);
            return ExitCode::from(2);
        }
    }

    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let shards = shards(files, opts.isolate, opts.workers, cores);
    // Tests of a database server share one database: at the same time they would empty each other's tables.
    let one_database = std::env::var_os("TEST_DATABASE_URL").is_some_and(|v| !v.is_empty());
    let workers = match opts.workers {
        Some(n) => n,
        None if one_database => 1,
        None => cores,
    };
    let real = |p: &Path| p.canonicalize().map_or_else(|_| p.to_path_buf(), plain);
    let project =
        serde_json::json!({ "cwd": cwd, "app": real(app), "out": real(&out), "whole": whole });
    if let Err(e) = write_scripts(dir, &project, &shards, workers, &opts.reporter) {
        eprintln!("{}: {e}", dir.display());
        return ExitCode::from(2);
    }
    let mut cmd = Command::new("node");
    cmd.arg(dir.join("main.mjs")).current_dir(cwd);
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
    super::run::wait(cmd, "node")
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
        collect(cwd, &mut files);
    }
    for p in paths {
        let full = cwd.join(p);
        if full.is_dir() {
            collect(&full, &mut files);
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

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // (Links are not followed: they may lead back up.)
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            let skip = name.starts_with('.')
                || ["node_modules", "dist", "target"].contains(&name.as_str());
            if !skip {
                collect(&path, files);
            }
        } else if is_test(&name) {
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
