//! Translations for a Rust server: app/wf.json `"i18n"` and app/i18n/<locale>.json, as the
//! TypeScript server has them. The locale is the path's first segment (`/en/about`), or the
//! default (no prefix); routes match the path without it. Components call `t()`, `href()`,
//! `n()`, `locale()` of app/$i18n.ts, and server code `ctx.t(key, &[…])`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value};

pub struct I18n {
    pub locales: Vec<String>,
    pub default: String,
    /// Locale → key → message (a string, or an object of plural forms); the default's filled in.
    pub messages: HashMap<String, Arc<Map<String, Value>>>,
    /// The JSON of each locale's messages (for the page's props).
    json: HashMap<String, String>,
}

impl I18n {
    /// `{ "locales": […], "default": "ja", "messages": { "ja": {…}, … } }` (written by wingfold_build).
    pub fn from_json(text: &str) -> I18n {
        let v: Value = serde_json::from_str(text).expect("i18n");
        let locales: Vec<String> = v["locales"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let default = v["default"].as_str().unwrap_or("en").to_string();
        let mut messages = HashMap::new();
        let mut json = HashMap::new();
        for (l, m) in v["messages"].as_object().cloned().unwrap_or_default() {
            json.insert(l.clone(), m.to_string());
            messages.insert(l, Arc::new(m.as_object().cloned().unwrap_or_default()));
        }
        I18n {
            locales,
            default,
            messages,
            json,
        }
    }
    /// The locale of a path: its first segment if that is a locale (not the default), else the default.
    pub fn locale_of(&self, path: &str) -> &str {
        let seg = path.split('/').nth(1).unwrap_or("");
        if seg != self.default && self.locales.iter().any(|l| l == seg) {
            self.locales.iter().find(|l| *l == seg).unwrap()
        } else {
            &self.default
        }
    }
    /// The path without its locale: `/en/about` → `/about`.
    pub fn strip<'p>(&self, path: &'p str) -> &'p str {
        let seg = path.split('/').nth(1).unwrap_or("");
        if seg != self.default && self.locales.iter().any(|l| l == seg) {
            let rest = &path[seg.len() + 1..];
            if rest.is_empty() {
                "/"
            } else {
                rest
            }
        } else {
            path
        }
    }
    pub(crate) fn props_json(&self, locale: &str) -> String {
        format!(
            "{{\"locale\":{},\"locales\":{},\"default\":{},\"messages\":{}}}",
            serde_json::to_string(locale).unwrap(),
            serde_json::to_string(&self.locales).unwrap(),
            serde_json::to_string(&self.default).unwrap(),
            self.json.get(locale).map(String::as_str).unwrap_or("{}")
        )
    }
}

/// A parameter of a message: numbers are written for the locale (`1,234`).
#[derive(Clone, Debug)]
pub enum I18nArg {
    Num(f64),
    Text(String),
}

impl From<f64> for I18nArg {
    fn from(v: f64) -> Self {
        I18nArg::Num(v)
    }
}
impl From<i32> for I18nArg {
    fn from(v: i32) -> Self {
        I18nArg::Num(v as f64)
    }
}
impl From<i64> for I18nArg {
    fn from(v: i64) -> Self {
        I18nArg::Num(v as f64)
    }
}
impl From<usize> for I18nArg {
    fn from(v: usize) -> Self {
        I18nArg::Num(v as f64)
    }
}
impl From<&str> for I18nArg {
    fn from(v: &str) -> Self {
        I18nArg::Text(v.to_string())
    }
}
impl From<String> for I18nArg {
    fn from(v: String) -> Self {
        I18nArg::Text(v)
    }
}

/// The plural form of `n` (CLDR's rules for the usual languages; `other` for those without plurals).
pub fn plural(locale: &str, n: f64) -> &'static str {
    let lang = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let int = n.fract() == 0.0;
    let i = n.abs().trunc() as u64;
    match lang.as_str() {
        "ja" | "zh" | "ko" | "th" | "vi" | "id" | "ms" | "lo" | "my" => "other",
        "fr" | "pt" if lang == "fr" || locale.ends_with("BR") => {
            if i == 0 || i == 1 {
                "one"
            } else if int && i != 0 && i.is_multiple_of(1_000_000) {
                "many"
            } else {
                "other"
            }
        }
        "ru" | "uk" | "be" => {
            if !int {
                "other"
            } else if i % 10 == 1 && i % 100 != 11 {
                "one"
            } else if (2..=4).contains(&(i % 10)) && !(12..=14).contains(&(i % 100)) {
                "few"
            } else {
                "many"
            }
        }
        "pl" => {
            if !int {
                "other"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&(i % 10)) && !(12..=14).contains(&(i % 100)) {
                "few"
            } else {
                "many"
            }
        }
        "cs" | "sk" => {
            if !int {
                "many"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&i) {
                "few"
            } else {
                "other"
            }
        }
        "ar" => {
            let m = i % 100;
            if !int {
                "other"
            } else if i == 0 {
                "zero"
            } else if i == 1 {
                "one"
            } else if i == 2 {
                "two"
            } else if (3..=10).contains(&m) {
                "few"
            } else if (11..=99).contains(&m) {
                "many"
            } else {
                "other"
            }
        }
        _ => {
            if int && i == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

/// A number for the locale, as `Intl.NumberFormat(locale)` writes it (grouping, up to 3 decimals).
pub fn number(locale: &str, v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() {
            "NaN".into()
        } else if v > 0.0 {
            "∞".into()
        } else {
            "-∞".into()
        };
    }
    let lang = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let (group, dec, min_group): (&str, &str, usize) = match lang.as_str() {
        "de" | "it" | "nl" | "id" | "tr" | "da" | "el" | "ro" | "hr" | "sl" | "vi" => (".", ",", 1),
        "es" => (".", ",", 2),
        "pt" if locale.ends_with("PT") => ("\u{a0}", ",", 2),
        "pt" => (".", ",", 1),
        "fr" => ("\u{202f}", ",", 1),
        "ru" | "uk" | "cs" | "sk" | "sv" | "fi" | "nb" | "no" | "hu" | "bg" | "be" => {
            ("\u{a0}", ",", 1)
        }
        "pl" => ("\u{a0}", ",", 2),
        "de-ch" => ("’", ".", 1),
        _ => (",", ".", 1),
    };
    let rounded = (v.abs() * 1000.0).round() / 1000.0;
    let s = format!("{rounded:.3}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let frac = frac.trim_end_matches('0');
    let digits: Vec<char> = int.chars().collect();
    let mut out = String::new();
    if v < 0.0 && rounded != 0.0 {
        out.push('-');
    }
    if digits.len() >= 4 + (min_group - 1) {
        for (i, c) in digits.iter().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out += group;
            }
            out.push(*c);
        }
    } else {
        out.extend(digits);
    }
    if !frac.is_empty() {
        out += dec;
        out += frac;
    }
    out
}

/// A message with its parameters filled in.
pub fn render(locale: &str, msg: Option<&Value>, key: &str, params: &[(&str, I18nArg)]) -> String {
    let text = match msg {
        None => return key.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(forms)) => {
            let count = params
                .iter()
                .find(|(k, _)| *k == "count")
                .map(|(_, v)| match v {
                    I18nArg::Num(n) => *n,
                    I18nArg::Text(t) => t.parse().unwrap_or(0.0),
                });
            let count = count.unwrap_or(0.0);
            let exact = format!("={}", crate::rt::num(count));
            forms
                .get(&exact)
                .or_else(|| forms.get(plural(locale, count)))
                .or_else(|| forms.get("other"))
                .and_then(Value::as_str)
                .unwrap_or(key)
                .to_string()
        }
        Some(_) => return key.to_string(),
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find('{') {
        out += &rest[..i];
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j)
                if !after[..j].is_empty()
                    && after[..j].chars().all(|c| c.is_alphanumeric() || c == '_') =>
            {
                let name = &after[..j];
                match params.iter().find(|(k, _)| *k == name) {
                    Some((_, I18nArg::Num(n))) => out += &number(locale, *n),
                    Some((_, I18nArg::Text(t))) => out += t,
                    None => {
                        out.push('{');
                        out += name;
                        out.push('}');
                    }
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out += rest;
    out
}

pub(crate) struct Current {
    pub locale: String,
    pub default: String,
    pub locales: Vec<String>,
    pub messages: Arc<Map<String, Value>>,
}

thread_local! {
    /// The page's locale while it renders (rendering is synchronous: as globalThis on the TS server).
    pub(crate) static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// While a page renders: its locale for `t()` in the components. Dropped: none.
pub struct Entered(());

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.with(|c| *c.borrow_mut() = None);
    }
}

/// The page's locale for the components' `t()` (wingfold_build calls it around the rendering).
pub fn enter(ctx: &crate::Ctx) -> Entered {
    if let (Some(i), Some(l)) = (ctx.i18n, ctx.locale()) {
        CURRENT.with(|c| {
            *c.borrow_mut() = Some(Current {
                locale: l.to_string(),
                default: i.default.clone(),
                locales: i.locales.clone(),
                messages: i.messages.get(l).cloned().unwrap_or_default(),
            })
        });
    }
    Entered(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_plurals() {
        assert_eq!(number("en", 1234567.891), "1,234,567.891");
        assert_eq!(number("ja", 1234.5), "1,234.5");
        assert_eq!(number("de", 1234.5), "1.234,5");
        assert_eq!(number("es", 1234.0), "1234");
        assert_eq!(number("es", 12345.0), "12.345");
        assert_eq!(number("en", -0.0001), "0");
        assert_eq!(plural("en", 1.0), "one");
        assert_eq!(plural("ja", 1.0), "other");
        assert_eq!(plural("ru", 3.0), "few");
        let forms =
            serde_json::json!({ "=0": "none", "one": "{count} item", "other": "{count} items" });
        assert_eq!(
            render("en", Some(&forms), "k", &[("count", 0.into())]),
            "none"
        );
        assert_eq!(
            render("en", Some(&forms), "k", &[("count", 1.into())]),
            "1 item"
        );
        assert_eq!(
            render("en", Some(&forms), "k", &[("count", 1200.into())]),
            "1,200 items"
        );
        assert_eq!(
            render(
                "ja",
                Some(&serde_json::json!("こんにちは {name} {x}")),
                "k",
                &[("name", "A".into())]
            ),
            "こんにちは A {x}"
        );
    }
}
