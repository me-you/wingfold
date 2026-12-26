//! app/commands: programs that run without the server, by hand (`wingfold kit run`,
//! `dist/server/run.js`) or on a schedule.
//!
//! ```text
//! app/commands/cleanup.ts   → cleanup
//! app/commands/db/seed.ts   → db:seed
//! app/commands/_shared.ts   (a name with `_`: not a command)
//! ```
//!
//! `export const description` and `export const schedule` are read here without running the file, so they
//! are plain strings. A schedule is in the timezone of app/wf.json's `"timezone"` (UTC without it).
//! Only what every platform reads the same is accepted; Cloudflare and Netlify, whose schedulers know
//! only UTC, get an expression made from it ([`to_utc`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Component, Path};

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, Declaration, Expression, Statement};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// One command of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// `db:seed`
    pub name: String,
    /// The built module, from dist/server (`app/commands/db/seed.js`).
    pub module: String,
    pub description: Option<String>,
    pub schedule: Option<String>,
}

impl Command {
    /// The name where `:` is not allowed (Vercel's schedules, Netlify's functions): `db_seed`.
    /// (Names have no `_` of their own.)
    pub fn id(&self) -> String {
        self.name.replace(':', "_")
    }
}

/// Whether an app file (its path from the app folder) is under app/commands.
pub fn inside(rel: &Path) -> bool {
    rel.starts_with("commands")
}

/// `commands/db/seed.ts` → `db:seed`. None: not a command (a name with `_`: a shared file).
pub fn name_of(rel: &Path) -> Option<Result<String, String>> {
    let rest = rel.strip_prefix("commands").ok()?;
    let parts: Vec<&str> = rest
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    if parts.iter().any(|p| p.starts_with('_')) {
        return None;
    }
    let (file, dirs) = parts.split_last()?;
    let stem = file
        .strip_suffix(".ts")
        .or_else(|| file.strip_suffix(".rs"))?;
    let mut names = dirs.to_vec();
    names.push(stem);
    let ok = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if let Some(bad) = names.iter().find(|n| !ok(n)) {
        return Some(Err(format!("{bad:?} cannot be part of a command's name: use lowercase letters, digits and - (for a file that is not a command, start its name with _, or keep it outside app/commands)")));
    }
    Some(Ok(names.join(":")))
}

/// The string of `export const <name> = "…"`. Err: it is exported, but not as a plain string.
fn string_export(source: &str, name: &str) -> Option<Result<String, String>> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, source, SourceType::ts().with_module(true)).parse();
    for s in &ret.program.body {
        let Statement::ExportDeclaration(e) = s else {
            continue;
        };
        if let Declaration::VariableDeclaration(d) = &e.declaration {
            for v in &d.declarations {
                if !matches!(&v.id, BindingPattern::BindingIdentifier(i) if i.name == name) {
                    continue;
                }
                let mut init = v.init.as_ref();
                while let Some(Expression::TSAsExpression(a)) = init {
                    init = Some(&a.expression);
                }
                return Some(match init {
                    Some(Expression::StringLiteral(s)) => {
                        Ok(s.value.as_str().unwrap_or("").to_string())
                    }
                    Some(Expression::TemplateLiteral(t)) if t.expressions.is_empty() => {
                        Ok(t.quasis[0].value.cooked.and_then(|c| c.as_str()).unwrap_or("").to_string())
                    }
                    _ => Err(format!("{name} must be a plain string (export const {name} = \"…\"): it is read without running the file")),
                });
            }
        }
    }
    None
}

/// A command from its source (`rel`: from the app folder). None: not a command.
pub fn read(rel: &Path, module: String, source: &str) -> Option<Result<Command, String>> {
    let name = match name_of(rel)? {
        Ok(n) => n,
        Err(e) => return Some(Err(e)),
    };
    if !crate::exports_name(source, "run") {
        return Some(Err("a command must have `export async function run()` or `export const run = command(…)` (for a file that is not a command, start its name with _, or keep it outside app/commands)".into()));
    }
    let text = |what: &str| string_export(source, what).transpose();
    let (description, schedule) = match (text("description"), text("schedule")) {
        (Ok(d), Ok(s)) => (d, s),
        (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
    };
    if let Some(Err(e)) = schedule.as_deref().map(check) {
        return Some(Err(e));
    }
    Some(Ok(Command {
        name,
        module,
        description,
        schedule,
    }))
}

// --------------------------------------------------------------- schedules

const FIELDS: [(&str, u32, u32); 5] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day of the month", 1, 31),
    ("month", 1, 12),
    ("day of the week", 0, 6),
];

type Set = BTreeSet<u32>;

fn parse_field(text: &str, (what, min, max): (&str, u32, u32)) -> Result<Set, String> {
    let bad = || {
        format!("{text:?} is not a {what}: numbers from {min} to {max}, *, lists (1,2), ranges (1-5) and steps (*/2, 0-30/10)")
    };
    let number = |s: &str| -> Result<u32, String> {
        if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let n: u32 = s.parse().map_err(|_| bad())?;
        if (min..=max).contains(&n) {
            Ok(n)
        } else {
            Err(bad())
        }
    };
    let mut out = Set::new();
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, Some(s)),
            None => (part, None),
        };
        let (a, b) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((a, b)) => (number(a)?, number(b)?),
            // (`5/10` means different things to different schedulers.)
            None if step.is_some() => return Err(bad()),
            None => (number(range)?, number(range)?),
        };
        let step = match step {
            None => 1,
            Some(s) => s
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=max).contains(n) && s.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(bad)?,
        };
        if a > b {
            return Err(bad());
        }
        out.extend((a..=b).step_by(step as usize));
    }
    Ok(out)
}

fn parse(schedule: &str) -> Result<Vec<(String, Set)>, String> {
    let parts: Vec<&str> = schedule.split(' ').collect();
    if parts.len() != 5 || parts.iter().any(|p| p.is_empty()) {
        return Err(format!("schedule {schedule:?}: five fields with one space between them (minute, hour, day of the month, month, day of the week), such as \"0 3 * * *\""));
    }
    parts
        .iter()
        .zip(FIELDS)
        .map(|(p, f)| Ok((p.to_string(), parse_field(p, f)?)))
        .collect::<Result<_, String>>()
        .map_err(|e| format!("schedule {schedule:?}: {e}"))
}

/// Whether every platform reads the schedule, and the same way.
pub fn check(schedule: &str) -> Result<(), String> {
    let f = parse(schedule)?;
    if f[2].0 != "*" && f[4].0 != "*" {
        return Err(format!("schedule {schedule:?}: a day of the month and a day of the week cannot be combined (schedulers differ on what that means): leave one of them as *"));
    }
    Ok(())
}

/// app/wf.json's `"timezone"` (an IANA name, `"Asia/Tokyo"`): what the schedules are in. UTC without it.
pub fn timezone(app: &Path) -> Result<String, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok("UTC".into());
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let name = match &v["timezone"] {
        serde_json::Value::Null => return Ok("UTC".into()),
        serde_json::Value::String(s) => s,
        _ => return Err("timezone is a name such as \"Asia/Tokyo\"".into()),
    };
    if name.eq_ignore_ascii_case("utc") {
        return Ok("UTC".into());
    }
    let tz = jiff::tz::TimeZone::get(name).map_err(|_| {
        format!("timezone: there is no timezone {name:?} (an IANA name, such as \"Asia/Tokyo\")")
    })?;
    Ok(tz.iana_name().unwrap_or(name).to_string())
}

/// Minutes a timezone is ahead of UTC, over the coming two years (two with daylight saving time).
fn offsets(timezone: &str) -> Result<BTreeSet<i32>, String> {
    if timezone == "UTC" {
        return Ok([0].into());
    }
    let tz = jiff::tz::TimeZone::get(timezone).map_err(|e| e.to_string())?;
    let now = jiff::Timestamp::now().as_second();
    (0..730)
        .map(|day| {
            jiff::Timestamp::from_second(now + day * 86_400)
                .map(|t| tz.to_offset(t).seconds().div_euclid(60))
                .map_err(|e| e.to_string())
        })
        .collect()
}

/// A schedule in `timezone` as one in UTC. With daylight saving time (and at the ends of months) it may
/// name more times than the schedule has, never fewer: when one comes, the server asks the schedule
/// itself (packages/kit/src/schedule.ts).
pub fn to_utc(schedule: &str, timezone: &str) -> Result<String, String> {
    let fields = parse(schedule)?;
    let offsets = offsets(timezone)?;
    let (mut minutes, mut hours, mut shifts) = (Set::new(), Set::new(), BTreeSet::new());
    for o in &offsets {
        for h in &fields[1].1 {
            for m in &fields[0].1 {
                let t = (h * 60 + m) as i32 - o;
                // The day in UTC, counted from the local one: -1, 0 or 1.
                shifts.insert(t.div_euclid(1440));
                let t = t.rem_euclid(1440) as u32;
                hours.insert(t / 60);
                minutes.insert(t % 60);
            }
        }
    }
    let mut days = Set::new();
    let mut months = Set::new();
    let mut week = Set::new();
    for s in &shifts {
        for d in &fields[2].1 {
            match s {
                -1 if *d == 1 => days.extend(28..=31),
                -1 => {
                    days.insert(d - 1);
                }
                1 => {
                    if *d < 31 {
                        days.insert(d + 1);
                    }
                    if *d >= 28 {
                        days.insert(1);
                    }
                }
                _ => {
                    days.insert(*d);
                }
            }
        }
        for m in &fields[3].1 {
            months.insert(*m);
            match s {
                -1 => months.insert(if *m == 1 { 12 } else { m - 1 }),
                1 => months.insert(if *m == 12 { 1 } else { m + 1 }),
                _ => true,
            };
        }
        for d in &fields[4].1 {
            week.insert((*d as i32 + s).rem_euclid(7) as u32);
        }
    }
    let out: Vec<String> = [minutes, hours, days, months, week]
        .into_iter()
        .zip(&fields)
        .zip(FIELDS)
        .map(|((set, (text, before)), (_, min, max))| {
            if set == *before {
                text.clone()
            } else if set.len() as u32 == max - min + 1 {
                "*".into()
            } else {
                list(&set)
            }
        })
        .collect();
    Ok(out.join(" "))
}

fn list(set: &Set) -> String {
    set.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// For Cloudflare, where 1 is Sunday (0-6 from Sunday elsewhere): the days of the week by name.
pub fn cloudflare(schedule: &str) -> String {
    let (rest, week) = schedule.rsplit_once(' ').unwrap_or((schedule, "*"));
    let names = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    match parse_field(week, FIELDS[4]) {
        Ok(days) if week != "*" => {
            let days: Vec<&str> = days.iter().map(|d| names[*d as usize]).collect();
            format!("{rest} {}", days.join(","))
        }
        _ => schedule.to_string(),
    }
}

/// The cron triggers a Worker needs, each with the commands it starts.
pub fn worker_crons(
    commands: &[Command],
    timezone: &str,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in commands {
        if let Some(s) = &c.schedule {
            out.entry(cloudflare(&to_utc(s, timezone)?))
                .or_default()
                .push(c.name.clone());
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ output

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// dist/server/commands.js: the modules are loaded when their command runs (the web server never reads this file).
pub fn table(commands: &[Command], timezone: &str) -> String {
    let mut out = format!(
        "// Generated by wingfold kit build: the app's commands (app/commands).\nexport const timezone = {};\nexport const commands = {{\n",
        js(timezone)
    );
    for c in commands {
        let _ = write!(out, "  {}: {{ ", js(&c.name));
        if let Some(d) = &c.description {
            let _ = write!(out, "description: {}, ", js(d));
        }
        if let Some(s) = &c.schedule {
            let _ = write!(out, "schedule: {}, ", js(s));
        }
        let _ = writeln!(
            out,
            "load: () => import({}) }},",
            js(&format!("./{}", c.module))
        );
    }
    out + "};\n"
}

pub const RUN_ENTRY: &str = "import { main } from \"./_wf/kit/run.js\";\nimport { commands, timezone } from \"./commands.js\";\n\nawait main(commands, timezone);\n";

pub const CRON_ENTRY: &str = "import { fileURLToPath } from \"node:url\";\nimport { serve } from \"./_wf/kit/cron.js\";\nimport { commands, timezone } from \"./commands.js\";\n\nawait serve(commands, timezone, fileURLToPath(new URL(\"./run.js\", import.meta.url)));\n";

/// dist/server/workers.js of an app with scheduled commands.
pub fn workers_entry(crons: &BTreeMap<String, Vec<String>>) -> String {
    format!(
        "import {{ handler }} from \"./_wf/kit/workers.js\";\nimport {{ workersScheduled }} from \"./_wf/kit/schedule.js\";\nimport app from \"./app.js\";\nimport {{ commands, timezone }} from \"./commands.js\";\n\n// The cron triggers of the Wrangler configuration (UTC) → the commands they start.\nconst crons = {};\n\nexport default {{ ...handler(app), scheduled: workersScheduled(commands, crons, timezone) }};\n",
        serde_json::to_string(crons).unwrap()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_ts(rel: &str, source: &str) -> Option<Result<Command, String>> {
        read(Path::new(rel), "m.js".into(), source)
    }

    #[test]
    fn names() {
        let name = |p: &str| name_of(Path::new(p));
        assert_eq!(name("commands/cleanup.ts"), Some(Ok("cleanup".to_string())));
        assert_eq!(
            name("commands/db/seed-all.rs"),
            Some(Ok("db:seed-all".to_string()))
        );
        assert_eq!(name("commands/_shared.ts"), None);
        assert_eq!(name("commands/_lib/x.ts"), None);
        assert_eq!(name("lib/commands/x.ts"), None);
        assert!(name("commands/cleanUp.ts").unwrap().is_err());
        assert!(name("commands/db_seed.ts").unwrap().is_err());
    }

    #[test]
    fn reads_the_exports() {
        let c = read_ts(
            "commands/a.ts",
            "// export const schedule = \"wrong\";\nexport const description = 'Does \"it\"' as const;\nexport const schedule: string = \"0 3 * * 1-5\";\nexport async function run() {}",
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.description.as_deref(), Some("Does \"it\""));
        assert_eq!(c.schedule.as_deref(), Some("0 3 * * 1-5"));
        let e = |s: &str| read_ts("commands/a.ts", s).unwrap().unwrap_err();
        assert!(e("export const x = 1;").contains("export async function run()"));
        assert!(
            e("export const schedule = `${h} 3 * * *`; export function run() {}")
                .contains("plain string")
        );
        assert!(
            e("export const schedule = \"@daily\"; export function run() {}")
                .contains("five fields")
        );
    }

    #[test]
    fn accepts_what_every_platform_reads_the_same() {
        for s in [
            "0 3 * * *",
            "*/5 * * * *",
            "0-30/10 8-18 * 1,6 *",
            "0 0 1 * *",
            "0 0 * * 0",
        ] {
            assert_eq!(check(s), Ok(()), "{s}");
        }
        for s in [
            "0 3 * *",
            "0  3 * * *",
            "0 3 * * MON",
            "0 3 * * 7",
            "60 3 * * *",
            "0 24 * * *",
            "5/10 * * * *",
            "*/0 * * * *",
            "30-10 * * * *",
            "0 3 1 * 1",
            "0 3 L * *",
            "+1 3 * * *",
        ] {
            assert!(check(s).is_err(), "{s}");
        }
    }

    #[test]
    fn schedules_in_utc() {
        let utc = |s: &str, tz: &str| to_utc(s, tz).unwrap();
        assert_eq!(utc("0 3 * * 1-5", "UTC"), "0 3 * * 1-5");
        assert_eq!(utc("0 3 * * *", "Asia/Tokyo"), "0 18 * * *");
        assert_eq!(utc("0 12 * * 1-5", "Asia/Tokyo"), "0 3 * * 1-5");
        // Monday 03:00 in Tokyo is Sunday in UTC; the first of a month, the last day of the one before.
        assert_eq!(utc("0 3 * * 1", "Asia/Tokyo"), "0 18 * * 0");
        assert_eq!(utc("0 3 1 * *", "Asia/Tokyo"), "0 18 28,29,30,31 * *");
        assert_eq!(utc("0 3 1 1 *", "Asia/Tokyo"), "0 18 28,29,30,31 1,12 *");
        assert_eq!(utc("*/5 * * * *", "Asia/Tokyo"), "*/5 * * * *");
        assert_eq!(utc("0 9 * * *", "Asia/Kolkata"), "30 3 * * *");
        // Both offsets of a timezone with daylight saving time.
        assert_eq!(utc("0 3 * * *", "America/New_York"), "0 7,8 * * *");
        assert_eq!(utc("0 22 * * 6", "America/New_York"), "0 2,3 * * 0");
    }

    #[test]
    fn cloudflare_counts_the_days_of_the_week_from_1() {
        assert_eq!(cloudflare("0 3 * * *"), "0 3 * * *");
        assert_eq!(cloudflare("0 3 * * 1-5"), "0 3 * * MON,TUE,WED,THU,FRI");
        assert_eq!(cloudflare("0 18 * * 0"), "0 18 * * SUN");
    }
}
