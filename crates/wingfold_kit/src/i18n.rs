//! Translations: `"i18n": { "locales": ["ja", "en"], "default": "ja" }` in
//! app/wf.json and a catalog per locale, `app/i18n/<locale>.json`:
//!
//! ```json
//! { "hello": "Hello, {name}",
//!   "cart": { "items": { "=0": "Empty", "other": "{count} items" } } }
//! ```
//!
//! Nested objects are namespaces (`cart.items`); an object of plural forms
//! (`zero` `one` `two` `few` `many` `other`, `=N`; `other` required) is one
//! message chosen by `count`. The build checks the catalogs against the
//! default one (missing or extra keys, other placeholders: listed in the
//! terminal; a missing message falls back to the default locale's) and writes
//! `app/$i18n.ts`: `t(key, params)` with the keys and their parameters as
//! types, `href(path, locale)`, `n()` / `d()` (Intl), `translator(locale)`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

const FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

pub struct I18n {
    pub locales: Vec<String>,
    pub default: String,
    /// Locale → key → message (the default locale's filled in where missing).
    pub messages: BTreeMap<String, Map<String, Value>>,
}

fn is_plural(o: &Map<String, Value>) -> bool {
    o.contains_key("other")
        && o.iter().all(|(k, v)| {
            v.is_string()
                && (FORMS.contains(&k.as_str())
                    || (k.starts_with('=') && k[1..].parse::<f64>().is_ok()))
        })
}

fn flatten(
    prefix: &str,
    v: &Map<String, Value>,
    out: &mut Map<String, Value>,
    file: &str,
) -> Result<(), String> {
    for (k, x) in v {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match x {
            Value::String(_) => {
                out.insert(key, x.clone());
            }
            Value::Object(o) if is_plural(o) => {
                out.insert(key, x.clone());
            }
            Value::Object(o) => flatten(&key, o, out, file)?,
            _ => {
                return Err(format!(
                "{file}: {key} must be a string, a nested object, or a plural object (with other)"
            ))
            }
        }
    }
    Ok(())
}

/// `{name}` placeholders of a message (all forms of a plural).
fn placeholders(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut scan = |s: &str| {
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            rest = &rest[i + 1..];
            if let Some(j) = rest.find('}') {
                let name = &rest[..j];
                if !name.is_empty()
                    && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                    && !out.iter().any(|n| n == name)
                {
                    out.push(name.to_string());
                }
                rest = &rest[j + 1..];
            }
        }
    };
    match v {
        Value::String(s) => scan(s),
        Value::Object(o) => o.values().filter_map(Value::as_str).for_each(&mut scan),
        _ => {}
    }
    out
}

/// The setting and the catalogs (None: no "i18n"). Prints what the catalogs lack.
pub fn load(app: &Path) -> Result<Option<I18n>, String> {
    let Some((i, notes)) = read(app)? else {
        return Ok(None);
    };
    for n in notes {
        eprintln!("note: {n}");
    }
    Ok(Some(i))
}

/// `load` without printing: the notes are returned.
pub fn read(app: &Path) -> Result<Option<(I18n, Vec<String>)>, String> {
    let Ok(text) = std::fs::read_to_string(app.join("wf.json")) else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let Some(cfg) = v.get("i18n") else {
        return Ok(None);
    };
    let locales: Vec<String> = cfg["locales"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("i18n.locales is the list of languages ([\"en\", \"ja\"])")?
        .iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .ok_or("i18n.locales must be an array of strings")
        })
        .collect::<Result<_, _>>()?;
    for l in &locales {
        if !(2..=12).contains(&l.len())
            || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || l.starts_with('-')
        {
            return Err(format!(
                "i18n: {l} must be a language code (en, ja, zh-TW, …)"
            ));
        }
    }
    let default = cfg
        .get("default")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| locales[0].clone());
    if !locales.contains(&default) {
        return Err(format!("i18n.default {default} is not in locales"));
    }
    let mut raw = BTreeMap::new();
    for l in &locales {
        let file = app.join("i18n").join(format!("{l}.json"));
        let text = std::fs::read_to_string(&file)
            .map_err(|_| format!("i18n: {} is missing", file.display()))?;
        let v: Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        let o = v
            .as_object()
            .ok_or(format!("{}: must be an object", file.display()))?;
        let mut flat = Map::new();
        flatten("", o, &mut flat, &format!("i18n/{l}.json"))?;
        raw.insert(l.clone(), flat);
    }
    // Against the default catalog: what is missing, extra, or takes other parameters.
    let base = raw[&default].clone();
    let mut notes = Vec::new();
    let mut messages = BTreeMap::new();
    for l in &locales {
        let mut m = raw[l].clone();
        if l != &default {
            let missing: Vec<&String> = base.keys().filter(|k| !m.contains_key(*k)).collect();
            if !missing.is_empty() {
                notes.push(format!(
                    "i18n/{l}.json: missing translations ({default}'s text is used): {}",
                    missing
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let extra: Vec<&String> = m.keys().filter(|k| !base.contains_key(*k)).collect();
            if !extra.is_empty() {
                notes.push(format!(
                    "i18n/{l}.json: keys that {default} does not have: {}",
                    extra
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            for (k, v) in &m {
                if let Some(b) = base.get(k) {
                    let (mut a, mut c) = (placeholders(v), placeholders(b));
                    a.sort();
                    c.sort();
                    if a != c {
                        notes.push(format!(
                            "i18n/{l}.json: the {{…}} in {k} differ from {default} ({} and {})",
                            a.join(","),
                            c.join(",")
                        ));
                    }
                }
            }
            for (k, v) in &base {
                m.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        messages.insert(l.clone(), m);
    }
    Ok(Some((
        I18n {
            locales,
            default,
            messages,
        },
        notes,
    )))
}

const RUNTIME: &str = r#"
type Msg = string | Record<string, string>;
interface State {
  locale: Locale;
  messages: Record<string, Msg>;
}
// Set by Kit: on the server around each page's rendering, in the browser from the page.
const g = globalThis as unknown as { __wf_i18n?: State; __wf_i18n_all?: Record<string, Record<string, Msg>> };

const numbers = new Map<string, Intl.NumberFormat>();
const plurals = new Map<string, Intl.PluralRules>();
const num = (l: string, v: number) => {
  let f = numbers.get(l);
  if (!f) numbers.set(l, (f = new Intl.NumberFormat(l)));
  return f.format(v);
};

function render(l: string, msg: Msg | undefined, key: string, params: Record<string, unknown> = {}): string {
  if (msg === undefined) return key;
  let text: string;
  if (typeof msg === "string") text = msg;
  else {
    const count = Number(params.count ?? 0);
    let p = plurals.get(l);
    if (!p) plurals.set(l, (p = new Intl.PluralRules(l)));
    text = msg["=" + count] ?? msg[p.select(count)] ?? msg.other;
  }
  return text.replace(/\{(\w+)\}/g, (all, name: string) => {
    const v = params[name];
    return v === undefined ? all : typeof v === "number" ? num(l, v) : String(v);
  });
}

/** The page's locale. */
export function locale(): Locale {
  return g.__wf_i18n?.locale ?? defaultLocale;
}

/** The message `key` in the page's locale, with its parameters filled in (numbers formatted for the locale). */
export function t<K extends MessageKey>(key: K, ...[params]: Args<K>): string {
  const s = g.__wf_i18n;
  return render(s?.locale ?? defaultLocale, s?.messages[key], key, params as Record<string, unknown>);
}

/** `path` in `to` (default: the page's locale): `/about` → `/en/about`; the default locale has no prefix. */
export function href(path: string, to: Locale = locale()): string {
  const seg = path.split("/")[1];
  const bare = (locales as readonly string[]).includes(seg) ? path.slice(seg.length + 1) || "/" : path;
  return to === defaultLocale ? bare : "/" + to + (bare === "/" ? "" : bare);
}

/** A number for the page's locale (`Intl.NumberFormat`). */
export function n(value: number, o?: Intl.NumberFormatOptions, l: Locale = locale()): string {
  return new Intl.NumberFormat(l, o).format(value);
}

/** A date for the page's locale (`Intl.DateTimeFormat`). */
export function d(value: Date | number | string, o?: Intl.DateTimeFormatOptions, l: Locale = locale()): string {
  return new Intl.DateTimeFormat(l, o).format(typeof value === "string" ? new Date(value) : value);
}

/** For server code that runs apart from rendering (`load`, actions, endpoints): `translator(ctx.locale)`. */
export function translator(l: Locale) {
  const m = g.__wf_i18n_all?.[l] ?? (g.__wf_i18n?.locale === l ? g.__wf_i18n.messages : undefined);
  return {
    locale: l,
    t: <K extends MessageKey>(key: K, ...[params]: Args<K>): string => render(l, m?.[key], key, params as Record<string, unknown>),
    n: (value: number, o?: Intl.NumberFormatOptions) => n(value, o, l),
    d: (value: Date | number | string, o?: Intl.DateTimeFormatOptions) => d(value, o, l),
  };
}
"#;

/// Writes `app/$i18n.ts` (or removes the one it wrote, with no "i18n").
pub fn write(app: &Path, i: Option<&I18n>) -> Result<(), String> {
    let target = app.join("$i18n.ts");
    let head = "// Written by `wingfold kit build` from app/wf.json \"i18n\" and app/i18n/*.json. Do not edit: it is written again on each build.\n";
    let Some(i) = i else {
        if std::fs::read_to_string(&target).is_ok_and(|t| t.starts_with(head)) {
            let _ = std::fs::remove_file(&target);
        }
        return Ok(());
    };
    let mut params = String::new();
    for (k, v) in &i.messages[&i.default] {
        let names = placeholders(v);
        let plural = v.is_object();
        let mut fields: Vec<String> = names
            .iter()
            .filter(|n| !(plural && *n == "count"))
            .map(|n| format!("{n}: string | number"))
            .collect();
        if plural {
            fields.insert(0, "count: number".into());
        }
        let ty = if fields.is_empty() {
            "never".to_string()
        } else {
            format!("{{ {} }}", fields.join("; "))
        };
        params.push_str(&format!("  {}: {ty};\n", serde_json::to_string(k).unwrap()));
    }
    let text = format!(
        "{head}\nexport type Locale = {};\nexport const locales = {} as const;\nexport const defaultLocale: Locale = {};\n\n/** Each message key and its parameters (from i18n/{}.json). */\nexport type Messages = {{\n{params}}};\nexport type MessageKey = keyof Messages;\ntype Args<K extends MessageKey> = [Messages[K]] extends [never] ? [] : [params: Messages[K]];\n{RUNTIME}",
        i.locales.iter().map(|l| serde_json::to_string(l).unwrap()).collect::<Vec<_>>().join(" | "),
        serde_json::to_string(&i.locales).unwrap(),
        serde_json::to_string(&i.default).unwrap(),
        i.default,
    );
    if std::fs::read_to_string(&target).ok().as_deref() != Some(text.as_str()) {
        crate::replace_file(&target, &text)?;
    }
    Ok(())
}

/// The app's `i18n` field (app.js): locales, default, every catalog.
pub fn field(i: &I18n) -> String {
    format!(
        ", i18n: {{ locales: {}, default: {}, messages: {} }}",
        serde_json::to_string(&i.locales).unwrap(),
        serde_json::to_string(&i.default).unwrap(),
        serde_json::to_string(&i.messages).unwrap()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_flattened_checked_and_filled_from_the_default() {
        let dir = std::env::temp_dir().join(format!("wf-i18n-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("i18n")).unwrap();
        std::fs::write(
            dir.join("wf.json"),
            r#"{ "i18n": { "locales": ["ja", "en"] } }"#,
        )
        .unwrap();
        std::fs::write(dir.join("i18n/ja.json"), r#"{ "a": { "b": "{x} と {y}" }, "n": { "=0": "なし", "other": "{count} 個" }, "only": "日本語だけ" }"#).unwrap();
        std::fs::write(dir.join("i18n/en.json"), r#"{ "a": { "b": "{x} and {y}" }, "n": { "one": "{count} thing", "other": "{count} things" } }"#).unwrap();
        let i = load(&dir).unwrap().unwrap();
        assert_eq!(i.default, "ja", "the first locale by default");
        let en = &i.messages["en"];
        assert_eq!(en["a.b"], "{x} and {y}");
        assert!(en["n"].is_object(), "plural forms: one message");
        assert_eq!(en["only"], "日本語だけ", "missing: the default's");
        write(&dir, Some(&i)).unwrap();
        let ts = std::fs::read_to_string(dir.join("$i18n.ts")).unwrap();
        assert!(ts.contains("\"a.b\": { x: string | number; y: string | number };"));
        assert!(ts.contains("\"n\": { count: number };"));
        assert!(ts.contains("\"only\": never;"));
        std::fs::write(
            dir.join("wf.json"),
            r#"{ "i18n": { "locales": ["ja"], "default": "fr" } }"#,
        )
        .unwrap();
        assert!(load(&dir).err().unwrap().contains("fr"));
        std::fs::write(
            dir.join("wf.json"),
            r#"{ "i18n": { "locales": ["ja", "de"] } }"#,
        )
        .unwrap();
        assert!(load(&dir).err().unwrap().contains("de.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
