//! Commands of the app (app/commands/<name>.rs), in its own binary:
//!
//! ```sh
//! my-app run                      # the list
//! my-app run cleanup --days 7     # one of them
//! my-app cron                     # runs those with a SCHEDULE (start only one of these)
//! ```
//!
//! ```ignore
//! // app/commands/cleanup.rs
//! use wingfold_server::prelude::*;
//!
//! pub const DESCRIPTION: &str = "Delete old sessions";
//! pub const SCHEDULE: &str = "0 3 * * *";
//!
//! #[derive(Deserialize)]
//! pub struct Args { #[serde(default = "month")] days: u32, dry_run: bool }
//! fn month() -> u32 { 30 }
//!
//! pub async fn run(cmd: Command, args: Args) -> Result<()> { … }
//! ```
//!
//! [`crate::serve`] looks at the program's arguments; a `main` that serves the router itself calls
//! [`command`] first. The arguments, the exit codes and the schedules are those of the TypeScript
//! server (packages/kit/src/commands.ts, run.ts, cron.ts, schedule.ts).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use tokio::sync::watch;

use crate::{App, BoxFuture, Error};

/// What a command's `run` gets.
#[derive(Clone)]
pub struct Command {
    /// The time it was due, for a run by `SCHEDULE`; None when started by hand.
    pub scheduled_at: Option<SystemTime>,
    stop: watch::Receiver<bool>,
}

impl Command {
    /// Whether to stop (Ctrl+C, SIGTERM): the process ends 10 seconds after that.
    pub fn is_stopped(&self) -> bool {
        *self.stop.borrow()
    }

    /// Waits until it has to stop: `tokio::select! { _ = cmd.stopped() => …, r = work() => … }`.
    pub async fn stopped(&self) {
        let mut stop = self.stop.clone();
        if stop.wait_for(|s| *s).await.is_err() {
            // Nobody can stop it any more (in a test).
            std::future::pending::<()>().await;
        }
    }
}

/// What an argument takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `--dry-run`
    Flag,
    Number,
    Text,
    /// May be given several times.
    Numbers,
    Texts,
}

/// A field of the command's `Args`.
pub struct Arg {
    /// `dry-run`
    pub flag: &'static str,
    /// The field, as serde names it.
    pub field: &'static str,
    pub kind: Kind,
    pub required: bool,
    /// Its `///` comment.
    pub doc: &'static str,
}

/// Why a command did not do its work.
pub enum Failure {
    /// Wrong arguments: exit code 2.
    Usage(String),
    Failed(Error),
}

/// What wingfold_build writes for each file of app/commands.
pub struct Entry {
    pub name: &'static str,
    pub description: Option<&'static str>,
    pub schedule: Option<&'static str>,
    pub args: &'static [Arg],
    /// Whether the arguments fit.
    pub check: fn(Value) -> std::result::Result<(), Failure>,
    pub run: fn(Command, Value) -> BoxFuture<'static, std::result::Result<(), Failure>>,
}

/// `dry_run` and `dryRun` → `dry-run`.
fn flag_of(field: &str) -> String {
    let mut out = String::new();
    for c in field.chars() {
        match c {
            '_' => out.push('-'),
            c if c.is_ascii_uppercase() => {
                out.push('-');
                out.push(c.to_ascii_lowercase());
            }
            c => out.push(c),
        }
    }
    out
}

/// The arguments as the command's struct.
pub fn args<T: serde::de::DeserializeOwned>(v: Value) -> std::result::Result<T, Failure> {
    serde_path_to_error::deserialize(v).map_err(|e| {
        let path = e.path().to_string();
        let message = e.inner().to_string();
        Failure::Usage(if path == "." {
            message
        } else {
            format!("--{}: {message}", flag_of(&path))
        })
    })
}

/// What `run` may return: nothing, or a `Result`.
pub trait Outcome {
    fn outcome(self) -> std::result::Result<(), Failure>;
}
impl Outcome for () {
    fn outcome(self) -> std::result::Result<(), Failure> {
        Ok(())
    }
}
impl<T, E: Into<Error>> Outcome for std::result::Result<T, E> {
    fn outcome(self) -> std::result::Result<(), Failure> {
        match self.map_err(Into::into) {
            Ok(_) => Ok(()),
            // `Issues`: a check of the arguments that serde cannot make.
            Err(Error::Invalid { issues, .. }) => Err(Failure::Usage(
                issues
                    .iter()
                    .map(|i| format!("--{}: {}", flag_of(&i.path), i.message))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
            Err(e) => Err(Failure::Failed(e)),
        }
    }
}

fn text_of(e: &Error) -> String {
    match e {
        Error::Http { message, .. } => message.clone(),
        Error::Other(e) => {
            let mut text = e.to_string();
            let mut source = e.source();
            while let Some(s) = source {
                text += &format!("\n  caused by: {s}");
                source = s.source();
            }
            text
        }
        e => format!("{e:?}"),
    }
}

/// `["--days", "30", "--dry-run"]` → `{ "days": 30, "dry_run": true }`.
fn parse(argv: &[String], specs: &[Arg]) -> std::result::Result<Value, String> {
    let mut out = Map::new();
    let mut argv = argv.iter().peekable();
    while let Some(a) = argv.next() {
        let Some(rest) = a.strip_prefix("--").filter(|r| !r.is_empty()) else {
            return Err(format!(
                "unexpected argument: {a} (arguments are written --name value)"
            ));
        };
        let (flag, given) = match rest.split_once('=') {
            Some((f, v)) => (f, Some(v.to_string())),
            None => (rest, None),
        };
        let Some(spec) = specs.iter().find(|s| s.flag == flag) else {
            return Err(format!("unknown argument: --{flag}"));
        };
        let value = if spec.kind == Kind::Flag {
            match given.as_deref() {
                None | Some("true") => Value::Bool(true),
                Some("false") => Value::Bool(false),
                Some(_) => {
                    return Err(format!(
                        "--{flag} is true or false (--{flag} alone is true)"
                    ))
                }
            }
        } else {
            let text = match given {
                Some(t) => t,
                None => argv
                    .next_if(|n| !n.starts_with("--"))
                    .cloned()
                    .ok_or_else(|| format!("--{flag} needs a value"))?,
            };
            match spec.kind {
                // (What is no number stays text, and serde says so.)
                Kind::Number | Kind::Numbers => serde_json::from_str::<serde_json::Number>(&text)
                    .map(Value::Number)
                    .unwrap_or(Value::String(text)),
                _ => Value::String(text),
            }
        };
        if matches!(spec.kind, Kind::Numbers | Kind::Texts) {
            let list = out
                .entry(spec.field)
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(l) = list {
                l.push(value);
            }
        } else if out.insert(spec.field.to_string(), value).is_some() {
            return Err(format!("--{flag} is given twice"));
        }
    }
    Ok(Value::Object(out))
}

/// A flag that is not given is false, a list empty; what is required has to be there.
fn fill(mut v: Value, specs: &[Arg]) -> std::result::Result<Value, String> {
    if let Value::Object(o) = &mut v {
        if let Some(k) = o.keys().find(|k| !specs.iter().any(|s| s.field == *k)) {
            return Err(format!("unknown argument: --{}", flag_of(k)));
        }
        for s in specs {
            if o.contains_key(s.field) {
                continue;
            }
            match s.kind {
                _ if s.required => return Err(format!("--{} is required", s.flag)),
                Kind::Flag => {
                    o.insert(s.field.to_string(), Value::Bool(false));
                }
                Kind::Numbers | Kind::Texts => {
                    o.insert(s.field.to_string(), Value::Array(Vec::new()));
                }
                _ => {}
            }
        }
    }
    Ok(v)
}

fn table(rows: &[(String, String)]) -> String {
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    rows.iter()
        .map(|(a, b)| format!("  {a:<width$}  {b}").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn list_text(app: &App) -> String {
    let rows: Vec<_> = app
        .commands
        .iter()
        .map(|c| {
            let schedule = c.schedule.map(|s| format!("({s} {})", app.timezone));
            let notes: Vec<String> = c
                .description
                .map(str::to_string)
                .into_iter()
                .chain(schedule)
                .collect();
            (c.name.to_string(), notes.join("  "))
        })
        .collect();
    format!("Commands:\n{}", table(&rows))
}

fn help_text(app: &App, c: &Entry) -> String {
    let rows: Vec<_> = c
        .args
        .iter()
        .map(|a| {
            let kind = match a.kind {
                Kind::Flag => "",
                Kind::Number | Kind::Numbers => " <number>",
                Kind::Text | Kind::Texts => " <text>",
            };
            let notes: Vec<&str> = [a.doc, if a.required { "required" } else { "" }]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            (format!("--{}{kind}", a.flag), notes.join(", "))
        })
        .collect();
    let mut parts: Vec<String> = c.description.map(str::to_string).into_iter().collect();
    parts.push(format!(
        "Usage: {}{}",
        c.name,
        if rows.is_empty() { "" } else { " [arguments]" }
    ));
    if !rows.is_empty() {
        parts.push(table(&rows));
    }
    if let Some(s) = c.schedule {
        parts.push(format!("Schedule: {s} ({})", app.timezone));
    }
    parts.join("\n\n")
}

/// Runs a command with its arguments as JSON (`TestApp::run`).
pub(crate) async fn invoke(app: &App, name: &str, args: Value) -> std::result::Result<(), Failure> {
    let Some(c) = app.commands.iter().find(|c| c.name == name) else {
        return Err(Failure::Usage(format!("there is no command {name}")));
    };
    let (_keep, stop) = watch::channel(false);
    let cmd = Command {
        scheduled_at: None,
        stop,
    };
    let args = fill(args, c.args).map_err(Failure::Usage)?;
    (c.run)(cmd, args).await
}

pub(crate) fn failure_text(f: &Failure) -> String {
    match f {
        Failure::Usage(m) => m.clone(),
        Failure::Failed(e) => text_of(e),
    }
}

/// When the program was started for a command (`my-app run …`, `my-app cron`): runs it and ends the
/// process. Otherwise returns at once. [`crate::serve`] calls it; call it yourself before serving
/// [`crate::router`]: `let app = app(); wingfold_server::command(&app).await;`.
/// (An app without app/commands has no such arguments.)
pub async fn command(app: &App) {
    if app.commands.is_empty() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("run") => run(app, &args[1..]).await,
        Some("cron") => cron(app).await,
        _ => return,
    };
    std::process::exit(code);
}

/// Resolves with the exit code of a signal: 130 (Ctrl+C) or 143 (SIGTERM). They count from this call on
/// (not from the first poll), so nothing that is printed after it comes too early for them.
#[cfg(unix)]
fn signal() -> impl std::future::Future<Output = i32> {
    use tokio::signal::unix::{signal, SignalKind};
    let int = signal(SignalKind::interrupt());
    let term = signal(SignalKind::terminate());
    async move {
        let (Ok(mut int), Ok(mut term)) = (int, term) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = int.recv() => 130,
            _ = term.recv() => 143,
        }
    }
}
#[cfg(not(unix))]
async fn signal() -> i32 {
    let _ = tokio::signal::ctrl_c().await;
    130
}

async fn run(app: &App, args: &[String]) -> i32 {
    let Some((name, argv)) = args
        .split_first()
        .filter(|(n, _)| *n != "--help" && *n != "-h")
    else {
        println!("{}", list_text(app));
        return 0;
    };
    let Some(c) = app.commands.iter().find(|c| c.name == name) else {
        eprintln!("{name}: there is no command {name}\n\n{}", list_text(app));
        return 2;
    };
    if argv.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", help_text(app, c));
        return 0;
    }
    let args = match parse(argv, c.args).and_then(|v| fill(v, c.args)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{name}: {e}");
            return 2;
        }
    };
    let (stop, stopped) = watch::channel(false);
    let scheduled_at = std::env::var("WF_SCHEDULED_AT")
        .ok()
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map(SystemTime::from);
    let code = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0));
    let by_signal = code.clone();
    let first = signal();
    tokio::spawn(async move {
        let c = first.await;
        by_signal.store(c, std::sync::atomic::Ordering::SeqCst);
        let _ = stop.send(true);
        // Ctrl+C reaches the whole process group, and whoever started this may pass it on as well: once.
        tokio::time::sleep(Duration::from_millis(500)).await;
        tokio::select! {
            _ = signal() => {}
            _ = tokio::time::sleep(Duration::from_millis(9_500)) => {}
        }
        std::process::exit(c);
    });
    let cmd = Command {
        scheduled_at,
        stop: stopped,
    };
    let result = (c.run)(cmd, args).await;
    let signalled = code.load(std::sync::atomic::Ordering::SeqCst);
    match result {
        // Stopping with an error is not a failure to report.
        _ if signalled != 0 => signalled,
        Ok(()) => 0,
        Err(f) => {
            eprintln!("{name}: {}", failure_text(&f));
            if matches!(f, Failure::Usage(_)) {
                2
            } else {
                1
            }
        }
    }
}

// --------------------------------------------------------------- schedules

const RANGES: [(i8, i8); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)];

/// A schedule of a command. (wingfold_build has checked it: wingfold_kit::commands.)
struct Schedule {
    fields: Vec<BTreeSet<i8>>,
    tz: jiff::tz::TimeZone,
}

impl Schedule {
    fn new(text: &str, tz: &jiff::tz::TimeZone) -> Self {
        let fields = text
            .split(' ')
            .zip(RANGES)
            .map(|(field, (min, max))| {
                let mut out = BTreeSet::new();
                for part in field.split(',') {
                    let (range, step) = part.split_once('/').unwrap_or((part, "1"));
                    let n = |s: &str| s.parse::<i8>().unwrap_or(min);
                    let (a, b) = match range.split_once('-') {
                        _ if range == "*" => (min, max),
                        Some((a, b)) => (n(a), n(b)),
                        None => (n(range), n(range)),
                    };
                    out.extend((a..=b).step_by(step.parse().unwrap_or(1)));
                }
                out
            })
            .collect();
        Self {
            fields,
            tz: tz.clone(),
        }
    }

    fn clock(&self, seconds: i64) -> [i8; 5] {
        let t = jiff::Timestamp::from_second(seconds).unwrap_or_default();
        let d = self.tz.to_datetime(t);
        [
            d.minute(),
            d.hour(),
            d.day(),
            d.month(),
            d.weekday().to_sunday_zero_offset(),
        ]
    }

    /// Whether it is due in the minute that starts at `seconds`. When the clocks go back an hour, a
    /// schedule at set hours runs the first time only; one for every hour goes on.
    fn is_due(&self, seconds: i64) -> bool {
        let now = self.clock(seconds);
        self.fields.iter().zip(now).all(|(f, n)| f.contains(&n))
            && (self.fields[1].len() == 24 || self.clock(seconds - 3600) != now)
    }
}

fn log(name: &str, text: &str) {
    println!("{:.0} {name}: {text}", jiff::Timestamp::now());
}

fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Runs the commands that have a `SCHEDULE`, each in a process of its own (this program, `run <name>`).
async fn cron(app: &App) -> i32 {
    let tz = if app.timezone == "UTC" {
        jiff::tz::TimeZone::UTC
    } else {
        match jiff::tz::TimeZone::get(app.timezone) {
            Ok(tz) => tz,
            Err(_) => {
                eprintln!("the timezone {} is not on this system: install its timezone database (the package tzdata)", app.timezone);
                return 1;
            }
        }
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("cannot find this program: {e}");
            return 1;
        }
    };
    let stop = signal();
    let mut jobs = Vec::new();
    for c in app.commands {
        let Some(s) = c.schedule else { continue };
        // Said now, not at three in the morning.
        let fits = fill(Value::Object(Map::new()), c.args)
            .map_err(Failure::Usage)
            .and_then(c.check);
        if let Err(f) = fits {
            eprintln!(
                "{}: a command with a schedule runs without arguments: {}",
                c.name,
                failure_text(&f)
            );
            return 1;
        }
        println!("{}  {s}", c.name);
        jobs.push((c.name, Schedule::new(s, &tz)));
    }
    println!(
        "{} scheduled command{} ({}). Run only one of these.",
        jobs.len(),
        if jobs.len() == 1 { "" } else { "s" },
        app.timezone
    );

    let mut running: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut ends = tokio::task::JoinSet::new();
    let mut last = unix_time().as_secs() / 60;
    tokio::pin!(stop);
    loop {
        let wait = Duration::from_secs((last + 1) * 60).saturating_sub(unix_time());
        tokio::select! {
            _ = &mut stop => break,
            Some(r) = ends.join_next(), if !ends.is_empty() => {
                if let Ok(name) = r {
                    running.remove(name);
                }
            }
            _ = tokio::time::sleep(wait) => {
                let now = unix_time().as_secs() / 60;
                // (A timer may be a little early; after a sleep, only the current minute counts.)
                if now <= last {
                    continue;
                }
                last = now;
                let at = (now * 60) as i64;
                for (name, schedule) in &jobs {
                    if !schedule.is_due(at) {
                        continue;
                    }
                    if running.contains_key(name) {
                        log(name, "skipped (the run before is not finished)");
                        continue;
                    }
                    let due = jiff::Timestamp::from_second(at).unwrap_or_default();
                    let child = tokio::process::Command::new(&exe)
                        .args(["run", name])
                        .env("WF_SCHEDULED_AT", due.to_string())
                        .spawn();
                    let name = *name;
                    match child {
                        Err(e) => log(name, &format!("failed ({e})")),
                        Ok(mut child) => {
                            log(name, "started");
                            running.insert(name, child.id().unwrap_or(0));
                            let began = std::time::Instant::now();
                            ends.spawn(async move {
                                let how = match child.wait().await {
                                    Ok(s) if s.success() => "finished".to_string(),
                                    Ok(s) => format!("failed ({s})"),
                                    Err(e) => format!("failed ({e})"),
                                };
                                log(name, &format!("{how} after {:.1} s", began.elapsed().as_secs_f64()));
                                name
                            });
                        }
                    }
                }
            }
        }
    }
    // They end by themselves, 10 seconds from now at the latest.
    #[cfg(unix)]
    for pid in running.values().filter(|p| **p != 0) {
        // SAFETY: kill has no memory effects; the process is a child not yet waited for.
        unsafe { libc::kill(*pid as i32, libc::SIGTERM) };
    }
    while ends.join_next().await.is_some() {}
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules() {
        let due = |text: &str, tz: &str, from: &str, minutes: i64| -> Vec<String> {
            let s = Schedule::new(text, &jiff::tz::TimeZone::get(tz).unwrap());
            let from = from.parse::<jiff::Timestamp>().unwrap().as_second();
            (0..minutes)
                .map(|m| from + m * 60)
                .filter(|t| s.is_due(*t))
                .map(|t| jiff::Timestamp::from_second(t).unwrap().to_string()[5..16].to_string())
                .collect()
        };
        let day = 24 * 60;
        assert_eq!(
            due("0-30/15 3 * * *", "UTC", "2027-01-04T00:00:00Z", day),
            ["01-04T03:00", "01-04T03:15", "01-04T03:30"]
        );
        assert_eq!(
            due("0 3 * * 1", "Asia/Tokyo", "2027-01-01T00:00:00Z", 7 * day),
            ["01-03T18:00"]
        );
        // 7 November 2027 in New York: 01:30 comes at 05:30 and at 06:30 UTC.
        let new_york = "America/New_York";
        assert_eq!(
            due("30 1 * * *", new_york, "2027-11-07T00:00:00Z", day),
            ["11-07T05:30"]
        );
        assert_eq!(
            due("30 * * * *", new_york, "2027-11-07T00:00:00Z", day).len(),
            24
        );
    }

    #[test]
    fn arguments() {
        let arg = |flag, field, kind| Arg {
            flag,
            field,
            kind,
            required: false,
            doc: "",
        };
        let specs = [
            arg("days", "days", Kind::Number),
            arg("dry-run", "dryRun", Kind::Flag),
            arg("to", "to", Kind::Texts),
        ];
        let p = |a: &[&str]| {
            parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &specs)
                .and_then(|v| fill(v, &specs))
        };
        assert_eq!(
            p(&["--days", "-3", "--dry-run", "--to=a", "--to", "b=c"]).unwrap(),
            serde_json::json!({ "days": -3, "dryRun": true, "to": ["a", "b=c"] })
        );
        assert_eq!(
            p(&[]).unwrap(),
            serde_json::json!({ "dryRun": false, "to": [] })
        );
        for (a, message) in [
            (&["--days"][..], "needs a value"),
            (&["--days", "1", "--days", "2"], "given twice"),
            (&["--dry-run", "x"], "unexpected argument: x"),
            (&["--dry-run=x"], "true or false"),
            (&["--other"], "unknown argument: --other"),
        ] {
            assert!(p(a).unwrap_err().contains(message), "{a:?}");
        }
    }
}
