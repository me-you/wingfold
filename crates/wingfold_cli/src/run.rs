//! `wingfold kit run <app> [<command> …]`: a command of app/commands, from the source.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The process of the command, for the signal handler (0: none).
static CHILD: AtomicU32 = AtomicU32::new(0);
/// Ctrl+C or SIGTERM came (`wingfold test --watch` ends).
pub(crate) static STOPPED: AtomicBool = AtomicBool::new(false);

pub(crate) fn kit_run_cmd(args: &[String]) -> ExitCode {
    // Options come before the command's name: what follows it is the command's.
    let mut runtime = "node".to_string();
    let mut app = None;
    let mut rest: &[String] = &[];
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--runtime" => {
                i += 1;
                runtime = args.get(i).cloned().unwrap_or(runtime);
            }
            a if app.is_none() && !a.starts_with("--") => app = Some(PathBuf::from(a)),
            _ => {
                rest = &args[i..];
                break;
            }
        }
        i += 1;
    }
    let Some(app) = app else {
        return super::usage();
    };
    if !["node", "bun", "deno"].contains(&runtime.as_str()) {
        eprintln!("--runtime is node, bun or deno ({runtime})");
        return ExitCode::from(2);
    }
    if !app.join("routes").is_dir() {
        eprintln!("{}: there is no routes folder", app.display());
        return ExitCode::from(2);
    }
    let project = std::fs::canonicalize(&app)
        .ok()
        .and_then(|a| a.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    if super::is_rust_server(&project) {
        // The app's own binary has the commands (wingfold_server::serve). Without any it would start the server.
        if !app.join("commands").is_dir() {
            eprintln!(
                "there are no commands: write one in {}",
                app.join("commands/<name>.rs").display()
            );
            return ExitCode::from(2);
        }
        let mut cmd = Command::new("cargo");
        cmd.args(["run", "--quiet", "--", "run"])
            .args(rest)
            .current_dir(&project);
        return wait(cmd, "cargo");
    }

    // A build of its own, in the project (its node_modules are found from there), so that it does not
    // touch the one `wingfold kit dev` serves.
    let wf = project.join(".wf");
    remove_left_over(&wf, "run-");
    let out = wf.join(format!("run-{}", std::process::id()));
    let mut opts = wingfold_kit::KitOptions::new(&app, &out, "Wingfold");
    opts.runtimes = Some(vec![runtime.clone()]);
    opts.minify = false;
    opts.compress = false;
    opts.hash = false;
    opts.for_command = true;
    let code = match wingfold_kit::build(&opts) {
        Ok(r) if r.commands.is_empty() => {
            eprintln!(
                "there are no commands: write one in {}",
                app.join("commands/<name>.ts").display()
            );
            ExitCode::from(2)
        }
        Ok(_) => {
            let mut cmd = Command::new(&runtime);
            if runtime == "deno" {
                cmd.args(["run", "-A"]);
            }
            cmd.arg(out.join("server/run.js")).args(rest);
            // app/.env, as `wingfold kit dev` gives it (what the environment already has wins).
            for (k, v) in wingfold_kit::dotenv(&app) {
                if std::env::var_os(&k).is_none() {
                    cmd.env(k, v);
                }
            }
            wait(cmd, &runtime)
        }
        Err(problems) => {
            super::print_problems(problems);
            ExitCode::FAILURE
        }
    };
    let _ = std::fs::remove_dir_all(&out);
    code
}

/// Runs it to its end, whatever signals come: Ctrl+C reaches the command too, which may take a moment to stop.
pub(crate) fn wait(cmd: Command, program: &str) -> ExitCode {
    ExitCode::from(wait_code(cmd, program))
}

/// `wait`, the exit code as a number.
pub(crate) fn wait_code(mut cmd: Command, program: &str) -> u8 {
    let _ = ctrlc::set_handler(|| {
        STOPPED.store(true, Ordering::SeqCst);
        let pid = CHILD.load(Ordering::SeqCst);
        #[cfg(unix)]
        if pid != 0 {
            // For a signal sent to this process alone. (After Ctrl+C this is its second one: run.js
            // counts two within half a second as one.)
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: kill has no memory effects; the process is our child.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        #[cfg(not(unix))]
        let _ = pid;
    });
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot start {program}: {e}");
            return 1;
        }
    };
    CHILD.store(child.id(), Ordering::SeqCst);
    let status = child.wait();
    CHILD.store(0, Ordering::SeqCst);
    match status {
        Ok(s) => {
            #[cfg(unix)]
            let signal = std::os::unix::process::ExitStatusExt::signal(&s);
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            s.code().or(signal.map(|n| 128 + n)).unwrap_or(1) as u8
        }
        Err(e) => {
            eprintln!("{program}: {e}");
            1
        }
    }
}

/// The builds of runs that were killed (`.wf/run-<pid>`, `.wf/test-<pid>-0` of a process that is gone).
pub(crate) fn remove_left_over(wf: &Path, prefix: &str) {
    #[cfg(unix)]
    for e in std::fs::read_dir(wf).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix))
            .and_then(|n| n.split('-').next()?.parse::<i32>().ok())
        else {
            continue;
        };
        // SAFETY: signal 0 only asks whether the process exists.
        let gone = unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    #[cfg(not(unix))]
    let _ = (wf, prefix);
}

/// After `wingfold kit build`: the commands, and what their schedules need.
pub(crate) fn report(r: &wingfold_kit::Report, out: &str, built: &dyn Fn(&str) -> bool) {
    if r.commands.is_empty() {
        return;
    }
    let names: Vec<&str> = r.commands.iter().map(|c| c.name.as_str()).collect();
    eprintln!("commands: {}", names.join(", "));
    let program = ["node", "bun", "deno"].into_iter().find(|p| built(p));
    if let Some(p) = program {
        let run = if p == "deno" { "deno run -A" } else { p };
        eprintln!("  {run} {out}/server/run.js <command>");
        if r.commands.iter().any(|c| c.schedule.is_some()) {
            eprintln!("  {run} {out}/server/cron.js runs the scheduled ones (start only one)");
        }
    }
    // Workers: the triggers are in the Wrangler configuration, which is the user's.
    if !built("workers") {
        return;
    }
    let Some((file, text)) = ["wrangler.jsonc", "wrangler.json", "wrangler.toml"]
        .iter()
        .find_map(|f| std::fs::read_to_string(f).ok().map(|t| (*f, t)))
    else {
        return;
    };
    let crons = wingfold_kit::commands::worker_crons(&r.commands, &r.timezone).unwrap_or_default();
    let missing = crons
        .keys()
        .any(|c| !text.contains(&format!("\"{c}\"")) && !text.contains(&format!("'{c}'")));
    if missing {
        let list = crons
            .keys()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("warning: {file} lacks cron triggers of the scheduled commands, which will not run on Cloudflare without them. Set (in UTC):");
        if file.ends_with(".toml") {
            eprintln!("  [triggers]\n  crons = [{list}]");
        } else {
            eprintln!("  \"triggers\": {{ \"crons\": [{list}] }}");
        }
    }
}
