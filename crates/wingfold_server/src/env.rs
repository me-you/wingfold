//! Typed environment variables (app/wf.json "env") for a Rust server: read when the
//! server starts and checked as the TypeScript server does; a missing or wrong value
//! stops it with the list. `wingfold_build` writes the `Env` struct and `env()`.

use serde_json::{Map, Value};

/// `KEY=value` lines of `.env` in the working directory (values from the environment win).
fn dotenv() -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(".env") else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let l = l.strip_prefix("export ").unwrap_or(l);
            let (k, v) = l.split_once('=')?;
            let v = v.trim();
            let v = if v.len() >= 2
                && ((v.starts_with('"') && v.ends_with('"'))
                    || (v.starts_with('\'') && v.ends_with('\'')))
            {
                &v[1..v.len() - 1]
            } else {
                v
            };
            Some((k.trim().to_string(), v.to_string()))
        })
        .collect()
}

fn parse(name: &str, raw: &str, s: &Map<String, Value>) -> Result<Value, String> {
    let num = |k: &str| s.get(k).and_then(Value::as_f64);
    let range = |n: f64, what: &str| -> Result<(), String> {
        if let Some(m) = num("min").filter(|m| n < *m) {
            return Err(format!("{name}: the {what} must be at least {m}"));
        }
        if let Some(m) = num("max").filter(|m| n > *m) {
            return Err(format!("{name}: the {what} must be at most {m}"));
        }
        Ok(())
    };
    match s.get("type").and_then(Value::as_str).unwrap_or("string") {
        "int" => {
            let n: i64 = raw
                .trim()
                .parse()
                .map_err(|_| format!("{name} must be an integer"))?;
            range(n as f64, "value")?;
            Ok(Value::from(n))
        }
        "number" => {
            let n: f64 = raw
                .trim()
                .parse()
                .ok()
                .filter(|n: &f64| n.is_finite())
                .ok_or(format!("{name} must be a number"))?;
            range(n, "value")?;
            Ok(Value::from(n))
        }
        "boolean" => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" | "" => Ok(Value::Bool(false)),
            _ => Err(format!("{name} must be true or false")),
        },
        "enum" => {
            let values: Vec<&str> = s
                .get("values")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if values.contains(&raw) {
                Ok(Value::from(raw))
            } else {
                Err(format!("{name} must be one of {}", values.join(" / ")))
            }
        }
        t => {
            // URL.canParse of the TypeScript server: the WHATWG URL parser (also file:local.db).
            if t == "url" && url::Url::parse(raw).is_err() {
                return Err(format!("{name} must be a URL"));
            }
            range(raw.chars().count() as f64, "length")?;
            Ok(Value::from(raw))
        }
    }
}

/// The variables of `spec` (JSON of app/wf.json's "env"), checked, as `T`; the public ones
/// are the values fixed at build time (`publics`). On a problem: the list, and the process stops.
pub fn read<T: serde::de::DeserializeOwned>(spec: &str, publics: &str) -> T {
    let spec: Map<String, Value> = serde_json::from_str(spec).expect("the env spec");
    let publics: Map<String, Value> = serde_json::from_str(publics).expect("the public values");
    let dot = dotenv();
    let mut out = Map::new();
    let mut problems = Vec::new();
    for (name, s) in &spec {
        let s = s.as_object().cloned().unwrap_or_default();
        if s.get("public").and_then(Value::as_bool) == Some(true) {
            out.insert(
                name.clone(),
                publics.get(name).cloned().unwrap_or(Value::Null),
            );
            continue;
        }
        let raw = std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| {
                dot.iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.clone())
                    .filter(|v| !v.is_empty())
            });
        match raw {
            None => match s.get("default") {
                Some(d) => {
                    out.insert(name.clone(), d.clone());
                }
                None if s.get("optional").and_then(Value::as_bool) == Some(true) => {
                    out.insert(name.clone(), Value::Null);
                }
                None => problems.push(format!("{name} is missing")),
            },
            Some(r) => match parse(name, &r, &s) {
                Ok(v) => {
                    out.insert(name.clone(), v);
                }
                Err(e) => problems.push(e),
            },
        }
    }
    if !problems.is_empty() {
        eprintln!(
            "invalid environment variables (\"env\" in app/wf.json):\n  {}",
            problems.join("\n  ")
        );
        std::process::exit(1);
    }
    serde_json::from_value(Value::Object(out)).unwrap_or_else(|e| {
        eprintln!("environment variables: {e}");
        std::process::exit(1)
    })
}
