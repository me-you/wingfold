//! What the generated render functions call: writing HTML (escaped as the
//! JS server runtime does), JS's conversions (`String(x)`, truthiness, number
//! formatting) and the string and array methods with JS's rules.

pub use serde::{Deserialize, Serialize};
pub use serde_json::{Map as JsonMap, Value as Json};
use std::borrow::Cow;
use std::cmp::Ordering;

/// Page data written as JSON by code `wingfold_build` generates for plain structs
/// (`#[derive(Serialize)]` with the usual attributes): the same JSON as serde_json's.
pub trait WriteJson {
    fn write_json(&self, out: &mut String) -> Result<(), serde_json::Error>;
}

/// What the generated `WriteJson` code calls (each the same text as serde_json writes).
pub mod json {
    /// A JSON string: `"` and `\\` escaped, and the control characters (`\b \f \n \r \t`, the rest as `\u00xx`).
    pub fn str(out: &mut String, s: &str) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        // SAFETY: the bytes of `s` are copied in order and only ASCII is added, so `out` stays UTF-8.
        let v = unsafe { out.as_mut_vec() };
        v.reserve(s.len() + 2);
        v.push(b'"');
        let b = s.as_bytes();
        let mut start = 0;
        for (i, &c) in b.iter().enumerate() {
            let esc: &[u8] = match c {
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                b'\n' => b"\\n",
                b'\r' => b"\\r",
                b'\t' => b"\\t",
                0x08 => b"\\b",
                0x0c => b"\\f",
                0x00..=0x1f => {
                    v.extend_from_slice(&b[start..i]);
                    v.extend_from_slice(&[
                        b'\\',
                        b'u',
                        b'0',
                        b'0',
                        HEX[(c >> 4) as usize],
                        HEX[(c & 0xf) as usize],
                    ]);
                    start = i + 1;
                    continue;
                }
                _ => continue,
            };
            v.extend_from_slice(&b[start..i]);
            v.extend_from_slice(esc);
            start = i + 1;
        }
        v.extend_from_slice(&b[start..]);
        v.push(b'"');
    }
    /// A signed integer in decimal.
    pub fn int(out: &mut String, n: i64) {
        if n < 0 {
            out.push('-');
        }
        uint(out, n.unsigned_abs());
    }
    /// An unsigned integer in decimal.
    pub fn uint(out: &mut String, mut n: u64) {
        let mut buf = [0u8; 20];
        let mut i = buf.len();
        loop {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        // SAFETY: digits only.
        out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[i..]) });
    }
    /// Any other value, through serde_json.
    pub fn serde<T: serde::Serialize + ?Sized>(
        out: &mut String,
        v: &T,
    ) -> Result<(), serde_json::Error> {
        // SAFETY: serde_json writes UTF-8; on an error the caller drops what was written.
        serde_json::to_writer(unsafe { out.as_mut_vec() }, v)
    }
}

/// The HTML being written.
#[derive(Default)]
pub struct R {
    pub out: String,
    /// `$context.set` of the components being rendered (innermost last).
    pub ctx: Vec<(&'static str, Json)>,
}

impl R {
    pub fn new() -> Self {
        R {
            out: String::with_capacity(8192),
            ctx: Vec::new(),
        }
    }
    /// `$context.set(key, value)`: seen by the components rendered after it, until `ctx_pop`.
    pub fn ctx_push(&mut self, key: &'static str, value: Json) {
        self.ctx.push((key, value));
    }
    /// The end of the component that set `n` values.
    pub fn ctx_pop(&mut self, n: usize) {
        let keep = self.ctx.len().saturating_sub(n);
        self.ctx.truncate(keep);
    }
    /// `$context.get<T>(key)`: the innermost value set for `key`, in the type the reader declares.
    pub fn ctx_get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let (_, v) = self.ctx.iter().rev().find(|(k, _)| *k == key)?;
        serde_json::from_value(v.clone()).ok()
    }
    #[inline]
    pub fn push(&mut self, s: &str) {
        self.out.push_str(s);
    }
    /// `{expr}`: as the client shows it, `&<>` escaped.
    pub fn text<T: Js + ?Sized>(&mut self, v: &T) {
        v.text_escaped(&mut self.out, false);
    }
    /// `name={expr}`: absent for null / false, bare for true, else `&"` escaped.
    pub fn attr<T: Js + ?Sized>(&mut self, name: &str, v: &T) {
        match v.attr_kind() {
            AttrKind::Absent => {}
            AttrKind::Bare => {
                self.out.push(' ');
                self.out.push_str(name);
            }
            AttrKind::Value => {
                self.out.push(' ');
                self.out.push_str(name);
                self.out.push_str("=\"");
                if name == "class" {
                    let start = self.out.len();
                    v.text(&mut self.out);
                    trim_from(&mut self.out, start);
                    escape_from(&mut self.out, start, true);
                } else {
                    v.text_escaped(&mut self.out, true);
                }
                self.out.push('"');
            }
        }
    }
    /// The content of a `<select>` (`out` from `start` on) with `selected` on the options that have
    /// the value `v` (an array: one of the values), as `$.select` of the JS server runtime.
    /// `spread`: `v` is a field of `{...obj}`, and null leaves the options as they are.
    pub fn select<T: Js + ?Sized>(&mut self, start: usize, v: &T, spread: bool) {
        if spread && v.is_null() {
            return;
        }
        let mut want = Vec::new();
        let many = v.choices(&mut want);
        if let Some(html) = select_options(&self.out[start..], &want, many) {
            self.out.truncate(start);
            self.out.push_str(&html);
        }
    }
    /// `class={expr}` with the component's scope class added.
    pub fn class_attr<T: Js + ?Sized>(&mut self, v: &T, scope: &str) {
        let mut s = String::new();
        if !matches!(v.attr_kind(), AttrKind::Absent) {
            v.text(&mut s);
        }
        s.push(' ');
        s.push_str(scope);
        self.attr("class", s.as_str());
    }
}

/// `html` with `selected` on the options whose value is in `want` (not `many`: on the first).
/// None: `html` is not what the generated code writes.
fn select_options(html: &str, want: &[String], many: bool) -> Option<String> {
    let b = html.as_bytes();
    let find = |s: &str, from: usize| html.get(from..)?.find(s).map(|i| i + from);
    let mut out = String::with_capacity(html.len() + 16);
    let mut last = 0; // `html` up to here is in `out`
    let mut found = false;
    let mut i = 0;
    while let Some(at) = find("<", i) {
        i = at;
        if html[i..].starts_with("<!--") {
            i += 4;
            continue;
        }
        let option = html[i..].starts_with("<option") && matches!(b.get(i + 7), Some(b' ' | b'>'));
        while i < b.len() && !matches!(b[i], b' ' | b'>') {
            i += 1;
        }
        let mut value = None;
        while b.get(i) == Some(&b' ') {
            let from = i;
            i += 1;
            while i < b.len() && !matches!(b[i], b' ' | b'=' | b'>') {
                i += 1;
            }
            let name = &html[from + 1..i];
            let mut of = "";
            if b.get(i) == Some(&b'=') {
                let end = find("\"", i + 2)?;
                of = &html[i + 2..end];
                i = end + 1;
            }
            if option && name == "value" {
                value = Some(Cow::Borrowed(of));
            } else if option && name == "selected" {
                out.push_str(&html[last..from]);
                last = i;
            }
        }
        if !option || (found && !many) {
            continue;
        }
        let value = match value {
            Some(v) => v,
            // Without `value`, the text is the value.
            None => Cow::Owned(tag_text(html.get(i + 1..find("</option", i)?)?)),
        };
        let value = value
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        if want.contains(&value) {
            out.push_str(&html[last..i]);
            out.push_str(" selected");
            last = i;
            found = true;
        }
    }
    out.push_str(&html[last..]);
    Some(out)
}

/// The text of `html` without tags and comments, its white space collapsed.
fn tag_text(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => text.push(c),
            _ => {}
        }
    }
    text.split([' ', '\t', '\n', '\x0c', '\r'])
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn trim_from(out: &mut String, start: usize) {
    let t = out[start..].trim().to_string();
    out.truncate(start);
    out.push_str(&t);
}

#[inline]
fn special(b: u8, attr: bool) -> bool {
    b == b'&'
        || if attr {
            b == b'"'
        } else {
            b == b'<' || b == b'>'
        }
}

/// `s` escaped onto `out` (what comes before the first character to escape is copied whole).
pub(crate) fn push_escaped(out: &mut String, s: &str, attr: bool) {
    let b = s.as_bytes();
    let Some(first) = b.iter().position(|&c| special(c, attr)) else {
        out.push_str(s);
        return;
    };
    // SAFETY: the bytes of `s` are copied in order and only ASCII is added, so `out` stays UTF-8.
    let v = unsafe { out.as_mut_vec() };
    v.reserve(b.len() + 16);
    v.extend_from_slice(&b[..first]);
    for &c in &b[first..] {
        match c {
            b'&' => v.extend_from_slice(b"&amp;"),
            b'<' if !attr => v.extend_from_slice(b"&lt;"),
            b'>' if !attr => v.extend_from_slice(b"&gt;"),
            b'"' if attr => v.extend_from_slice(b"&quot;"),
            c => v.push(c),
        }
    }
}

/// Escapes `out[start..]` in place: one scan when nothing needs escaping, and no new
/// string when something does (the text is widened once and filled from the end).
fn escape_from(out: &mut String, start: usize, attr: bool) {
    let bytes = out.as_bytes();
    let Some(first) = bytes[start..].iter().position(|&b| special(b, attr)) else {
        return;
    };
    let first = start + first;
    let extra: usize = bytes[first..]
        .iter()
        .map(|&b| match b {
            b'&' => 4,
            b'<' | b'>' if !attr => 3,
            b'"' if attr => 5,
            _ => 0,
        })
        .sum();
    let old = out.len();
    // SAFETY: the bytes are only moved, and what is inserted is ASCII (the zeros of the
    // widening too), so the string stays UTF-8 at every step.
    let v = unsafe { out.as_mut_vec() };
    v.resize(old + extra, 0);
    let (mut r, mut w) = (old, old + extra);
    while r > first {
        let p = first
            + v[first..r]
                .iter()
                .rposition(|&b| special(b, attr))
                .expect("first is special");
        let run = r - (p + 1);
        w -= run;
        v.copy_within(p + 1..r, w);
        let rep: &[u8] = match v[p] {
            b'&' => b"&amp;",
            b'<' => b"&lt;",
            b'>' => b"&gt;",
            _ => b"&quot;",
        };
        w -= rep.len();
        v[w..w + rep.len()].copy_from_slice(rep);
        r = p;
    }
    debug_assert_eq!(w, first);
}

/// An `i32` in decimal, without the formatting machinery.
fn push_i32(out: &mut String, v: i32) {
    let mut buf = [0u8; 11];
    let mut i = buf.len();
    let mut n = v.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if v < 0 {
        i -= 1;
        buf[i] = b'-';
    }
    // SAFETY: digits and '-' only.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[i..]) });
}

pub enum AttrKind {
    Absent,
    Bare,
    Value,
}

/// A value of the generated code, with JS's conversions.
pub trait Js {
    /// As the template shows it (`str()` of the JS runtime: null → "").
    fn text(&self, out: &mut String);
    /// `text`, escaped for HTML text (`&<>`) or, with `attr`, for an attribute value (`&"`).
    /// Strings escape as they are written; numbers and booleans have nothing to escape.
    fn text_escaped(&self, out: &mut String, attr: bool) {
        let start = out.len();
        self.text(out);
        escape_from(out, start, attr);
    }
    /// `String(x)` / `"" + x` (null → "null").
    fn to_js(&self, out: &mut String) {
        self.text(out)
    }
    fn truthy(&self) -> bool;
    fn attr_kind(&self) -> AttrKind {
        AttrKind::Value
    }
    /// null / undefined.
    fn is_null(&self) -> bool {
        false
    }
    /// The values a `<select>` with this `value` has. True: an array (`multiple`).
    fn choices(&self, out: &mut Vec<String>) -> bool {
        let mut s = String::new();
        self.text(&mut s);
        out.push(s);
        false
    }
}

impl Js for f64 {
    fn text_escaped(&self, out: &mut String, _: bool) {
        self.text(out)
    }
    fn text(&self, out: &mut String) {
        push_num(out, *self);
    }
    fn truthy(&self) -> bool {
        *self != 0.0 && !self.is_nan()
    }
}
impl Js for i32 {
    fn text_escaped(&self, out: &mut String, _: bool) {
        self.text(out)
    }
    fn text(&self, out: &mut String) {
        push_i32(out, *self);
    }
    fn truthy(&self) -> bool {
        *self != 0
    }
}
impl Js for bool {
    fn text_escaped(&self, out: &mut String, _: bool) {
        self.text(out)
    }
    fn text(&self, out: &mut String) {
        out.push_str(if *self { "true" } else { "false" });
    }
    fn truthy(&self) -> bool {
        *self
    }
    fn attr_kind(&self) -> AttrKind {
        if *self {
            AttrKind::Bare
        } else {
            AttrKind::Absent
        }
    }
}
impl Js for str {
    fn text(&self, out: &mut String) {
        out.push_str(self);
    }
    fn text_escaped(&self, out: &mut String, attr: bool) {
        push_escaped(out, self, attr)
    }
    fn truthy(&self) -> bool {
        !self.is_empty()
    }
}
impl Js for String {
    fn text(&self, out: &mut String) {
        out.push_str(self);
    }
    fn text_escaped(&self, out: &mut String, attr: bool) {
        push_escaped(out, self, attr)
    }
    fn truthy(&self) -> bool {
        !self.is_empty()
    }
}
impl Js for Cow<'_, str> {
    fn text(&self, out: &mut String) {
        out.push_str(self);
    }
    fn text_escaped(&self, out: &mut String, attr: bool) {
        push_escaped(out, self, attr)
    }
    fn truthy(&self) -> bool {
        !self.is_empty()
    }
}
impl<T: Js> Js for Option<T> {
    fn text(&self, out: &mut String) {
        if let Some(v) = self {
            v.text(out)
        }
    }
    fn text_escaped(&self, out: &mut String, attr: bool) {
        if let Some(v) = self {
            v.text_escaped(out, attr)
        }
    }
    fn to_js(&self, out: &mut String) {
        match self {
            Some(v) => v.to_js(out),
            None => out.push_str("null"),
        }
    }
    fn truthy(&self) -> bool {
        self.as_ref().is_some_and(|v| v.truthy())
    }
    fn attr_kind(&self) -> AttrKind {
        match self {
            Some(v) => v.attr_kind(),
            None => AttrKind::Absent,
        }
    }
    fn is_null(&self) -> bool {
        self.as_ref().is_none_or(|v| v.is_null())
    }
    fn choices(&self, out: &mut Vec<String>) -> bool {
        match self {
            Some(v) => v.choices(out),
            None => {
                out.push(String::new());
                false
            }
        }
    }
}
/// null on the server (an element that does not exist yet).
impl Js for () {
    fn text(&self, _: &mut String) {}
    fn to_js(&self, out: &mut String) {
        out.push_str("null");
    }
    fn truthy(&self) -> bool {
        false
    }
    fn attr_kind(&self) -> AttrKind {
        AttrKind::Absent
    }
    fn is_null(&self) -> bool {
        true
    }
}

/// An array shows as its items joined with commas (JS's `Array.prototype.toString`).
impl<T: Js> Js for Vec<T> {
    fn text(&self, out: &mut String) {
        for (i, v) in self.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            v.to_js(out);
        }
    }
    fn truthy(&self) -> bool {
        true
    }
    fn choices(&self, out: &mut Vec<String>) -> bool {
        for v in self {
            v.choices(out);
        }
        true
    }
}
/// A struct (by reference): JS shows `[object Object]`.
impl<T: Struct> Js for &T {
    fn text(&self, out: &mut String) {
        out.push_str("[object Object]");
    }
    fn truthy(&self) -> bool {
        true
    }
}
/// Rust types the generated code treats as objects.
pub trait Struct {}

/// A value given to `$context.set`, as JSON.
pub fn to_json<T: Serialize + ?Sized>(v: &T) -> Json {
    serde_json::to_value(v).unwrap_or(Json::Null)
}

/// `Record<string, T>`: an object.
impl<T> Js for &std::collections::HashMap<String, T> {
    fn text(&self, out: &mut String) {
        out.push_str("[object Object]");
    }
    fn truthy(&self) -> bool {
        true
    }
}

#[inline]
pub fn truthy<T: Js + ?Sized>(v: &T) -> bool {
    v.truthy()
}

/// `s += x` with JS's `String(x)`.
pub fn push_js<T: Js + ?Sized>(s: &mut String, v: &T) {
    v.to_js(s);
}
/// Inside a quoted attribute (`class="a {b}"`): as the template shows it.
pub fn push_text<T: Js + ?Sized>(s: &mut String, v: &T) {
    v.text(s);
}
pub fn js_string<T: Js + ?Sized>(v: &T) -> String {
    let mut s = String::new();
    v.to_js(&mut s);
    s
}

/// A number as JS writes it (`Number.prototype.toString`).
pub fn push_num(out: &mut String, x: f64) {
    if x.is_nan() {
        out.push_str("NaN");
    } else if x.is_infinite() {
        out.push_str(if x > 0.0 { "Infinity" } else { "-Infinity" });
    } else if x == 0.0 {
        out.push('0');
    } else if x.fract() == 0.0 && x.abs() < 1e15 {
        use std::fmt::Write;
        let _ = write!(out, "{}", x as i64);
    } else {
        let mut b = ryu_js::Buffer::new();
        out.push_str(b.format_finite(x));
    }
}

pub fn num(x: f64) -> String {
    let mut s = String::new();
    push_num(&mut s, x);
    s
}

/// `Math.round`: halves go up (JS), not away from zero (Rust).
pub fn round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.0
    } else {
        f
    }
}
pub fn max(xs: &[f64]) -> f64 {
    xs.iter().copied().fold(f64::NEG_INFINITY, |a, b| {
        if a.is_nan() || b.is_nan() {
            f64::NAN
        } else {
            a.max(b)
        }
    })
}
pub fn min(xs: &[f64]) -> f64 {
    xs.iter().copied().fold(f64::INFINITY, |a, b| {
        if a.is_nan() || b.is_nan() {
            f64::NAN
        } else {
            a.min(b)
        }
    })
}

/// `x.toFixed(d)`: ties round up (away from zero for the magnitude), as JS does on the exact value.
pub fn to_fixed(x: f64, d: f64) -> String {
    let d = d.clamp(0.0, 100.0) as usize;
    if !x.is_finite() {
        return num(x);
    }
    if x.abs() >= 1e21 {
        return num(x);
    }
    // The exact decimal expansion (an f64 has at most 1074 fraction digits; ties need far fewer).
    let exact = format!("{:.*}", d + 30, x.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let keep = &frac[..d];
    let rest = &frac[d..];
    let mut digits: Vec<u8> = format!("{int}{keep}").bytes().map(|b| b - b'0').collect();
    let up = rest.as_bytes().first().is_some_and(|&c| c >= b'5');
    if up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let s: String = digits.iter().map(|d| (b'0' + d) as char).collect();
    let (ip, fp) = s.split_at(s.len() - d);
    let mut out = String::new();
    // JS: "-" for any negative x, even when the digits round to zero ((-0.004).toFixed(2) is "-0.00").
    if x < 0.0 {
        out.push('-');
    }
    out.push_str(if ip.is_empty() { "0" } else { ip });
    if d > 0 {
        out.push('.');
        out.push_str(fp);
    }
    out
}

/// `Number(s)` / `+s`.
pub fn to_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(h, 16)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.contains(|c: char| c.is_alphabetic() && c != 'e' && c != 'E') => f64::NAN,
        _ => t.parse().unwrap_or(f64::NAN),
    }
}

/// JS's whitespace (`String.prototype.trim`).
fn js_ws(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}
pub fn trim(s: &str) -> &str {
    s.trim_matches(js_ws)
}
pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(js_ws)
}
pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(js_ws)
}

/// `.length`: UTF-16 code units, as in JS.
pub fn str_len(s: &str) -> f64 {
    s.encode_utf16().count() as f64
}

fn utf16_index(len: usize, i: f64) -> usize {
    if i.is_nan() {
        0
    } else if i < 0.0 {
        (len as f64 + i).max(0.0) as usize
    } else {
        (i as usize).min(len)
    }
}

/// `s.slice(a, b)` in UTF-16 units (negatives count from the end).
pub fn str_slice(s: &str, a: f64, b: Option<f64>) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    let start = utf16_index(u.len(), a);
    let end = b.map(|b| utf16_index(u.len(), b)).unwrap_or(u.len());
    if start >= end {
        return String::new();
    }
    String::from_utf16_lossy(&u[start..end])
}

/// `s.substring(a, b)`: negatives are 0, and the two swap if reversed.
pub fn str_substring(s: &str, a: f64, b: Option<f64>) -> String {
    let n = str_len(s);
    let clamp = |x: f64| if x.is_nan() { 0.0 } else { x.clamp(0.0, n) };
    let (a, b) = (clamp(a), clamp(b.unwrap_or(n)));
    let (a, b) = if a > b { (b, a) } else { (a, b) };
    str_slice(s, a, Some(b))
}

pub fn str_index_of(s: &str, needle: &str) -> f64 {
    match s.find(needle) {
        Some(byte) => s[..byte].encode_utf16().count() as f64,
        None => -1.0,
    }
}

pub fn pad_start(s: &str, n: f64, fill: &str) -> String {
    pad(s, n, fill, true)
}
pub fn pad_end(s: &str, n: f64, fill: &str) -> String {
    pad(s, n, fill, false)
}
fn pad(s: &str, n: f64, fill: &str, start: bool) -> String {
    let len = s.encode_utf16().count();
    let n = if n.is_nan() { 0 } else { n.max(0.0) as usize };
    if n <= len || fill.is_empty() {
        return s.to_string();
    }
    let f: Vec<u16> = fill.encode_utf16().collect();
    let pad: Vec<u16> = f.iter().copied().cycle().take(n - len).collect();
    let pad = String::from_utf16_lossy(&pad);
    if start {
        pad + s
    } else {
        s.to_string() + &pad
    }
}

pub fn split<'a>(s: &str, sep: &str) -> Vec<Cow<'a, str>> {
    if sep.is_empty() {
        return s.chars().map(|c| Cow::Owned(c.to_string())).collect();
    }
    s.split(sep).map(|p| Cow::Owned(p.to_string())).collect()
}

/// `a.join(sep)`: JS's `String(item)`, null and undefined as "".
pub fn join<I: Iterator<Item = T>, T: Js>(it: I, sep: &str) -> String {
    let mut s = String::new();
    for (i, v) in it.enumerate() {
        if i > 0 {
            s.push_str(sep);
        }
        v.text(&mut s);
    }
    s
}

/// `a.slice(x, y)` on an array.
pub fn slice<T>(v: Vec<T>, a: f64, b: Option<f64>) -> Vec<T> {
    let n = v.len();
    let start = utf16_index(n, a);
    let end = b.map(|b| utf16_index(n, b)).unwrap_or(n);
    if start >= end {
        return Vec::new();
    }
    v.into_iter().skip(start).take(end - start).collect()
}

/// `a[i]` / `a.at(i)`.
pub fn at<T: Clone>(v: &[T], i: f64) -> Option<T> {
    if i.is_nan() {
        return v.first().cloned();
    }
    let i = if i < 0.0 { v.len() as f64 + i } else { i };
    if i < 0.0 {
        return None;
    }
    v.get(i as usize).cloned()
}

/// A comparator's number → the order (NaN: equal).
pub fn order(c: f64) -> Ordering {
    if c < 0.0 {
        Ordering::Less
    } else if c > 0.0 {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// `toSorted()` with no comparator: by `String(item)` in UTF-16 order.
pub fn sort_default<T: Js>(mut v: Vec<T>) -> Vec<T> {
    v.sort_by_cached_key(|x| js_string(x).encode_utf16().collect::<Vec<u16>>());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The escaping before it was done in place: split off the tail, push it back char by char.
    fn escape_old(out: &mut String, start: usize, attr: bool) {
        let tail = out.split_off(start);
        for c in tail.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' if !attr => out.push_str("&lt;"),
                '>' if !attr => out.push_str("&gt;"),
                '"' if attr => out.push_str("&quot;"),
                c => out.push(c),
            }
        }
    }

    #[test]
    fn escapes_like_before() {
        let long = format!("{}<{}&", "x".repeat(300), "y".repeat(300));
        let cases = [
            "",
            "plain",
            "&",
            "<>",
            "a<b>&c\"d",
            "\"\"",
            "日本語 <タグ> & \"引用\"",
            "é&é<é>é",
            "<<<&&&>>>",
            long.as_str(),
            "末尾&",
        ];
        for prefix in ["", "kept <&> ", "前置き"] {
            for c in cases {
                for attr in [false, true] {
                    let mut a = format!("{prefix}{c}");
                    let mut b = a.clone();
                    let mut d = prefix.to_string();
                    escape_from(&mut a, prefix.len(), attr);
                    escape_old(&mut b, prefix.len(), attr);
                    push_escaped(&mut d, c, attr);
                    assert_eq!(a, b, "{prefix:?} {c:?} attr={attr}");
                    assert_eq!(d, b, "push_escaped {prefix:?} {c:?} attr={attr}");
                }
            }
        }
    }

    #[test]
    fn json_writes_what_serde_json_writes() {
        let mut all = String::new();
        for c in 0u32..0x80 {
            all.push(char::from_u32(c).unwrap());
        }
        let long = "x".repeat(500) + "\"\\\n";
        for s in [
            all.as_str(),
            "",
            "plain",
            "a\"b\\c",
            "日本語 é \u{2028} \u{1F600}",
            "</script>",
            long.as_str(),
        ] {
            let mut o = String::from("pre");
            json::str(&mut o, s);
            assert_eq!(
                o,
                format!("pre{}", serde_json::to_string(s).unwrap()),
                "{s:?}"
            );
        }
        for n in [
            0i64,
            1,
            -1,
            9,
            10,
            -10,
            12345,
            i64::MAX,
            i64::MIN,
            i32::MIN as i64,
        ] {
            let mut o = String::new();
            json::int(&mut o, n);
            assert_eq!(o, serde_json::to_string(&n).unwrap());
        }
        for n in [0u64, 7, 10, 999, u64::MAX] {
            let mut o = String::new();
            json::uint(&mut o, n);
            assert_eq!(o, serde_json::to_string(&n).unwrap());
        }
    }

    #[test]
    fn writes_i32_like_display() {
        for v in [0, 1, -1, 9, 10, 99, 100, 12345, -12345, i32::MAX, i32::MIN] {
            let mut s = String::from("x");
            push_i32(&mut s, v);
            assert_eq!(s, format!("x{v}"));
        }
    }

    #[test]
    fn text_and_attributes_escape_as_before() {
        let mut r = R::new();
        r.text(&42i32);
        r.text(&-1.5f64);
        r.text(&true);
        r.text("a<b");
        r.text(&Some(String::from("&")));
        r.text(&Some(7i32));
        assert_eq!(r.out, "42-1.5truea&lt;b&amp;7");
        let mut r = R::new();
        r.attr("title", "a\"<&");
        r.attr("class", "  x\"y  ");
        r.attr("data-n", &3i32);
        r.attr("hidden", &true);
        assert_eq!(
            r.out,
            " title=\"a&quot;<&amp;\" class=\"x&quot;y\" data-n=\"3\" hidden"
        );
    }

    #[test]
    fn numbers_as_js_writes_them() {
        for (x, s) in [
            (1.0, "1"),
            (-0.0, "0"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (123456789012345680000.0, "123456789012345680000"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
            (2.5, "2.5"),
            (-42.0, "-42"),
        ] {
            assert_eq!(num(x), s, "{x}");
        }
    }

    #[test]
    fn to_fixed_as_js() {
        for (x, d, s) in [
            (2.5, 0.0, "3"),
            (1.005, 2.0, "1.00"),
            (1.45, 1.0, "1.4"),
            (0.5, 0.0, "1"),
            (-1.5, 0.0, "-2"),
            (123.456, 2.0, "123.46"),
            (0.0, 2.0, "0.00"),
            (-0.004, 2.0, "-0.00"),
            (-0.0, 2.0, "0.00"),
            (99.995, 2.0, "100.00"),
            (8.345, 2.0, "8.35"),
            (1.25, 1.0, "1.3"),
            (1e-7, 3.0, "0.000"),
        ] {
            assert_eq!(to_fixed(x, d), s, "({x}).toFixed({d})");
        }
    }

    #[test]
    fn escaping() {
        let mut r = R::new();
        r.text("<a & b>");
        r.attr("title", "\"x\" & <y>");
        r.attr("hidden", &true);
        r.attr("checked", &false);
        r.attr("value", &None::<f64>);
        r.attr("class", "  a b ");
        assert_eq!(
            r.out,
            "&lt;a &amp; b&gt; title=\"&quot;x&quot; &amp; <y>\" hidden class=\"a b\""
        );
    }

    #[test]
    fn strings_in_utf16_units() {
        assert_eq!(str_len("日本😀"), 4.0);
        assert_eq!(str_slice("abcdef", -3.0, None), "def");
        assert_eq!(str_slice("abcdef", 1.0, Some(-1.0)), "bcde");
        assert_eq!(pad_start("7", 3.0, "0"), "007");
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(2.5), 3.0);
    }
}

/// A value streamed after the page (`Promise<T>` in a component): pending while it renders.
pub trait Thenable {}

/// `Promise<T>` in a component's own struct (the value comes later, on the client).
#[derive(Clone, Default)]
pub struct Pending;

impl<'de> serde::Deserialize<'de> for Pending {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(d)?;
        Ok(Pending)
    }
}

impl Thenable for Pending {}

impl Js for &dyn Thenable {
    fn text(&self, out: &mut String) {
        out.push_str("[object Promise]");
    }
    fn truthy(&self) -> bool {
        true
    }
}

pub use crate::i18n::I18nArg;

/// `t(key, { … })` of app/$i18n.ts, in the page's locale.
pub fn t(key: &str, params: &[(&str, I18nArg)]) -> String {
    crate::i18n::CURRENT.with(|c| match &*c.borrow() {
        Some(cur) => crate::i18n::render(&cur.locale, cur.messages.get(key), key, params),
        None => crate::i18n::render("en", None, key, params),
    })
}

/// `href(path, to?)`: `path` in a locale (the page's by default); the default locale has no prefix.
pub fn href(path: &str, to: Option<&str>) -> String {
    crate::i18n::CURRENT.with(|c| {
        let c = c.borrow();
        let Some(cur) = c.as_ref() else {
            return path.to_string();
        };
        let to = to.unwrap_or(&cur.locale);
        let seg = path.split('/').nth(1).unwrap_or("");
        let bare = if cur.locales.iter().any(|l| l == seg) {
            let r = &path[seg.len() + 1..];
            if r.is_empty() {
                "/"
            } else {
                r
            }
        } else {
            path
        };
        if to == cur.default {
            bare.to_string()
        } else {
            format!("/{to}{}", if bare == "/" { "" } else { bare })
        }
    })
}

/// `n(value)`: a number for the page's locale.
pub fn n(v: f64) -> String {
    crate::i18n::CURRENT.with(|c| {
        crate::i18n::number(
            c.borrow()
                .as_ref()
                .map(|c| c.locale.as_str())
                .unwrap_or("en"),
            v,
        )
    })
}

/// `locale()`: the page's locale.
pub fn locale() -> String {
    crate::i18n::CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .map(|c| c.locale.clone())
            .unwrap_or_default()
    })
}

// ------------------------------------------------------------ Date and localeCompare

/// `Date` in server rendering: milliseconds since 1970 (NaN: an invalid date), read in the
/// server's time zone as Node does (`TZ`, else the system's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JsDate {
    pub ms: f64,
}

impl JsDate {
    pub fn now() -> Self {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(f64::NAN);
        JsDate { ms }
    }

    /// `new Date(ms)`.
    pub fn from_ms(ms: f64) -> Self {
        JsDate {
            ms: if ms.is_finite() && ms.abs() <= 8.64e15 {
                ms.trunc() + 0.0
            } else {
                f64::NAN
            },
        }
    }

    /// `new Date("…")`: ISO 8601 with an offset or `Z`; a date alone is UTC midnight; a date
    /// and time without an offset (`T` or a space between) is in the server's time zone.
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        if let Ok(ts) = s.parse::<jiff::Timestamp>() {
            return JsDate::from_ms(ts.as_millisecond() as f64);
        }
        if s.len() == 10 {
            if let Ok(d) = s.parse::<jiff::civil::Date>() {
                if let Ok(z) = d.to_zoned(jiff::tz::TimeZone::UTC) {
                    return JsDate::from_ms(z.timestamp().as_millisecond() as f64);
                }
            }
        }
        if let Ok(dt) = s.replacen(' ', "T", 1).parse::<jiff::civil::DateTime>() {
            if let Ok(z) = dt.to_zoned(jiff::tz::TimeZone::system()) {
                return JsDate::from_ms(z.timestamp().as_millisecond() as f64);
            }
        }
        JsDate { ms: f64::NAN }
    }

    fn zoned(self, utc: bool) -> Option<jiff::Zoned> {
        if self.ms.is_nan() {
            return None;
        }
        let ts = jiff::Timestamp::from_millisecond(self.ms as i64).ok()?;
        Some(ts.to_zoned(if utc {
            jiff::tz::TimeZone::UTC
        } else {
            jiff::tz::TimeZone::system()
        }))
    }

    /// `getFullYear()` and the like (`"FullYear"`, `"Month"` (from 0), `"Date"`, `"Day"` (0 = Sunday), …).
    pub fn part(self, which: &str, utc: bool) -> f64 {
        let Some(z) = self.zoned(utc) else {
            return f64::NAN;
        };
        (match which {
            "FullYear" => z.year() as i64,
            "Month" => z.month() as i64 - 1,
            "Date" => z.day() as i64,
            "Day" => z.weekday().to_sunday_zero_offset() as i64,
            "Hours" => z.hour() as i64,
            "Minutes" => z.minute() as i64,
            "Seconds" => z.second() as i64,
            "Milliseconds" => z.millisecond() as i64,
            _ => return f64::NAN,
        }) as f64
    }

    /// `toISOString()` (an invalid date: "Invalid Date", where JavaScript throws).
    pub fn to_iso_string(self) -> String {
        let Some(z) = self.zoned(true) else {
            return "Invalid Date".into();
        };
        let y = z.year();
        let year = if (0..=9999).contains(&y) {
            format!("{y:04}")
        } else if y < 0 {
            format!("-{:06}", -(y as i32))
        } else {
            format!("+{y:06}")
        };
        format!(
            "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            z.month(),
            z.day(),
            z.hour(),
            z.minute(),
            z.second(),
            z.millisecond()
        )
    }

    /// `toLocaleDateString(locale)` (`which` = "date"), `toLocaleTimeString` ("time") and
    /// `toLocaleString` ("both"), without options: the same text as Node's ICU for the locales
    /// wingfold_rs accepts.
    pub fn to_locale(self, which: &str, locale: &str) -> String {
        let Some(z) = self.zoned(false) else {
            return "Invalid Date".into();
        };
        let (y, mo, d) = (z.year(), z.month(), z.day());
        let (h, mi, s) = (z.hour(), z.minute(), z.second());
        let lang = locale.split('-').next().unwrap_or("");
        let date = match locale {
            "en-GB" | "fr" | "fr-FR" | "it" | "it-IT" | "pt-BR" => format!("{d:02}/{mo:02}/{y}"),
            _ => match lang {
                "ja" | "zh" => format!("{y}/{mo}/{d}"),
                "de" => format!("{d}.{mo}.{y}"),
                "ko" => format!("{y}. {mo}. {d}."),
                "es" => format!("{d}/{mo}/{y}"),
                _ => format!("{mo}/{d}/{y}"),
            },
        };
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        let time = match locale {
            "en" | "en-US" => format!("{h12}:{mi:02}:{s:02} {}", if h < 12 { "AM" } else { "PM" }),
            "zh-TW" => format!(
                "{}{h12}:{mi:02}:{s:02}",
                if h < 12 { "上午" } else { "下午" }
            ),
            _ => match lang {
                "ja" | "es" => format!("{h}:{mi:02}:{s:02}"),
                "ko" => format!(
                    "{} {h12}:{mi:02}:{s:02}",
                    if h < 12 { "오전" } else { "오후" }
                ),
                _ => format!("{h:02}:{mi:02}:{s:02}"),
            },
        };
        match which {
            "date" => date,
            "time" => time,
            _ => {
                // zh-TW puts a thin space (U+2009) between the date and the time.
                let sep = match locale {
                    "zh-TW" => "\u{2009}",
                    _ => match lang {
                        "ja" | "fr" | "zh" | "ko" => " ",
                        _ => ", ",
                    },
                };
                format!("{date}{sep}{time}")
            }
        }
    }
}

impl Js for JsDate {
    /// `String(date)`: Node's `Date.prototype.toString`, for UTC and other zones ("GMT+0900 (…)").
    fn text(&self, out: &mut String) {
        let Some(z) = self.zoned(false) else {
            out.push_str("Invalid Date");
            return;
        };
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let off = z.offset().seconds();
        let sign = if off < 0 { '-' } else { '+' };
        let off = off.abs();
        let name = if off == 0 {
            "Coordinated Universal Time".to_string()
        } else {
            z.time_zone().iana_name().unwrap_or("").to_string()
        };
        use std::fmt::Write;
        let _ = write!(
            out,
            "{} {} {:02} {:04} {:02}:{:02}:{:02} GMT{sign}{:02}{:02} ({name})",
            DAYS[z.weekday().to_sunday_zero_offset() as usize],
            MONTHS[z.month() as usize - 1],
            z.day(),
            z.year(),
            z.hour(),
            z.minute(),
            z.second(),
            off / 3600,
            off % 3600 / 60
        );
    }
    fn truthy(&self) -> bool {
        true
    }
}

impl<'de> serde::Deserialize<'de> for JsDate {
    /// A date in data: an ISO string or milliseconds.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(s) => Ok(JsDate::parse(&s)),
            serde_json::Value::Number(n) => Ok(JsDate::from_ms(n.as_f64().unwrap_or(f64::NAN))),
            _ => Ok(JsDate { ms: f64::NAN }),
        }
    }
}

impl serde::Serialize for JsDate {
    /// As `JSON.stringify` writes a Date.
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.ms.is_nan() {
            s.serialize_none()
        } else {
            s.serialize_str(&self.to_iso_string())
        }
    }
}

/// `a.localeCompare(b, locale)` (`""`: the default collation, as Node's): -1, 0 or 1.
pub fn locale_compare(a: &str, b: &str, locale: &str) -> f64 {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static COLLATORS: OnceLock<
        Mutex<HashMap<String, &'static icu_collator::CollatorBorrowed<'static>>>,
    > = OnceLock::new();
    let map = COLLATORS.get_or_init(|| Mutex::new(HashMap::new()));
    let c = {
        let mut m = map.lock().unwrap();
        *m.entry(locale.to_string()).or_insert_with(|| {
            let c = locale
                .parse::<icu_locale::Locale>()
                .ok()
                .and_then(|l| icu_collator::Collator::try_new(l.into(), Default::default()).ok())
                .unwrap_or_else(|| {
                    icu_collator::Collator::try_new(Default::default(), Default::default()).unwrap()
                });
            Box::leak(Box::new(c))
        })
    };
    match c.compare(a, b) {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    }
}

/// The table of `@wingfold/runtime/table` (TanStack Table) as the server draws it: the first
/// HTML of `createTable(…)` with flat columns, the initial sorting, pagination and column
/// visibility. The order and the numbers follow @tanstack/table-core 8.
pub mod table {
    use std::cmp::Ordering;

    #[derive(Clone, Debug)]
    pub struct Column {
        pub id: String,
        pub idx: usize,
        /// `getIsSorted()`: None (false), "asc" or "desc".
        pub sorted: Option<String>,
        pub sort_index: f64,
        pub can_sort: bool,
        pub visible: bool,
    }
    #[derive(Clone, Debug)]
    pub struct Header {
        pub id: String,
        pub index: f64,
        pub depth: f64,
        pub col_span: f64,
        pub row_span: f64,
        pub is_placeholder: bool,
        pub column: Column,
    }
    #[derive(Clone, Debug)]
    pub struct HeaderGroup {
        pub id: String,
        pub depth: f64,
        pub headers: Vec<Header>,
    }
    /// `cell.row`: the row a cell belongs to.
    #[derive(Clone, Debug)]
    pub struct RowRef {
        pub id: String,
        pub index: f64,
        /// The item's place in `data`.
        pub at: usize,
    }
    #[derive(Clone, Debug)]
    pub struct Cell {
        pub id: String,
        pub column: Column,
        pub row: RowRef,
    }
    #[derive(Clone, Debug)]
    pub struct Row {
        pub id: String,
        pub index: f64,
        pub depth: f64,
        pub at: usize,
        /// `getVisibleCells()`.
        pub cells: Vec<Cell>,
        /// `getAllCells()`.
        pub all_cells: Vec<Cell>,
    }
    #[derive(Clone, Debug, Default)]
    pub struct RowModel {
        pub rows: Vec<Row>,
    }
    #[derive(Clone, Debug)]
    pub struct Pagination {
        pub page_index: f64,
        pub page_size: f64,
    }
    #[derive(Clone, Debug)]
    pub struct Sort {
        pub id: String,
        pub desc: bool,
    }
    #[derive(Clone, Debug)]
    pub struct State {
        pub pagination: Pagination,
        pub sorting: Vec<Sort>,
    }
    #[derive(Clone, Debug)]
    pub struct Table {
        pub header_groups: Vec<HeaderGroup>,
        pub footer_groups: Vec<HeaderGroup>,
        /// `getRowModel()`: after sorting and the page.
        pub row_model: RowModel,
        pub core: RowModel,
        /// `getPrePaginationRowModel()` / `getSortedRowModel()`.
        pub sorted: RowModel,
        /// Visible leaf columns.
        pub columns: Vec<Column>,
        pub all_columns: Vec<Column>,
        pub state: State,
        pub page_count: f64,
        pub row_count: f64,
        pub can_prev: bool,
        pub can_next: bool,
    }

    /// A column's value, for sorting.
    #[derive(Clone, Debug)]
    pub enum Val {
        Str(String),
        Num(f64),
        Bool(bool),
        Date(f64),
    }

    /// What the component wrote for a column.
    pub struct ColSpec {
        pub id: String,
        pub has_accessor: bool,
        pub enable_sorting: Option<bool>,
        /// "auto", "alphanumeric", "alphanumericCaseSensitive", "text", "textCaseSensitive", "datetime", "basic".
        pub sorting_fn: String,
        pub invert_sorting: bool,
    }

    pub struct Options {
        pub enable_sorting: Option<bool>,
        /// `getSortedRowModel` was given.
        pub sorted_model: bool,
        pub manual_sorting: bool,
        /// `getPaginationRowModel` was given.
        pub paginated: bool,
        pub manual_pagination: bool,
        pub page_count: Option<f64>,
        pub row_count: Option<f64>,
        pub sorting: Vec<(String, bool)>,
        pub page_index: f64,
        pub page_size: f64,
        /// `columnVisibility`: the columns set to false.
        pub hidden: Vec<String>,
    }

    fn utf16_cmp(a: &str, b: &str) -> Ordering {
        a.encode_utf16().cmp(b.encode_utf16())
    }

    fn to_text(v: &Val) -> String {
        match v {
            Val::Str(s) => s.clone(),
            Val::Num(n) if n.is_finite() => super::js_string(n),
            _ => String::new(),
        }
    }

    fn gt(a: &Val, b: &Val) -> bool {
        match (a, b) {
            (Val::Str(a), Val::Str(b)) => utf16_cmp(a, b) == Ordering::Greater,
            (Val::Num(a), Val::Num(b)) | (Val::Date(a), Val::Date(b)) => a > b,
            (Val::Bool(a), Val::Bool(b)) => a > b,
            _ => false,
        }
    }

    /// `compareBasic`: `a === b ? 0 : a > b ? 1 : -1` (two Dates are never `===`).
    fn basic(a: &Val, b: &Val) -> i32 {
        let same = match (a, b) {
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::Num(a), Val::Num(b)) => a == b,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            _ => false,
        };
        if same {
            0
        } else if gt(a, b) {
            1
        } else {
            -1
        }
    }

    fn split_digits(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut digits = false;
        for ch in s.chars() {
            let d = ch.is_ascii_digit();
            if !cur.is_empty() && d != digits {
                out.push(std::mem::take(&mut cur));
            }
            digits = d;
            cur.push(ch);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    /// `parseInt(x, 10)` of a chunk: chunks are runs of digits or of other characters.
    fn parse_chunk(s: &str) -> f64 {
        if s.starts_with(|c: char| c.is_ascii_digit()) {
            s.parse::<f64>().unwrap_or(f64::NAN)
        } else {
            f64::NAN
        }
    }

    fn alphanumeric(a: &str, b: &str) -> i32 {
        let mut a: std::collections::VecDeque<String> = split_digits(a).into();
        let mut b: std::collections::VecDeque<String> = split_digits(b).into();
        while !a.is_empty() && !b.is_empty() {
            let (aa, bb) = (a.pop_front().unwrap(), b.pop_front().unwrap());
            let (an, bn) = (parse_chunk(&aa), parse_chunk(&bb));
            if an.is_nan() && bn.is_nan() {
                match utf16_cmp(&aa, &bb) {
                    Ordering::Greater => return 1,
                    Ordering::Less => return -1,
                    Ordering::Equal => continue,
                }
            }
            if an.is_nan() || bn.is_nan() {
                return if an.is_nan() { -1 } else { 1 };
            }
            if an > bn {
                return 1;
            }
            if bn > an {
                return -1;
            }
        }
        (a.len() as i32) - (b.len() as i32)
    }

    fn sort_with(name: &str, a: &Val, b: &Val) -> i32 {
        match name {
            "alphanumeric" => alphanumeric(&to_text(a).to_lowercase(), &to_text(b).to_lowercase()),
            "alphanumericCaseSensitive" => alphanumeric(&to_text(a), &to_text(b)),
            "text" => basic(
                &Val::Str(to_text(a).to_lowercase()),
                &Val::Str(to_text(b).to_lowercase()),
            ),
            "textCaseSensitive" => basic(&Val::Str(to_text(a)), &Val::Str(to_text(b))),
            "datetime" => {
                if gt(a, b) {
                    1
                } else if gt(b, a) {
                    -1
                } else {
                    0
                }
            }
            _ => basic(a, b),
        }
    }

    pub fn build(
        n: usize,
        specs: Vec<ColSpec>,
        o: Options,
        value: impl Fn(usize, usize) -> Val,
        row_id: impl Fn(usize) -> String,
    ) -> Table {
        let sort_of = |id: &str| o.sorting.iter().position(|(s, _)| s == id);
        let all_columns: Vec<Column> = specs
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let si = sort_of(&s.id);
                Column {
                    id: s.id.clone(),
                    idx,
                    sorted: si.map(|i| {
                        if o.sorting[i].1 {
                            "desc".to_string()
                        } else {
                            "asc".to_string()
                        }
                    }),
                    sort_index: si.map(|i| i as f64).unwrap_or(-1.0),
                    can_sort: s.enable_sorting.unwrap_or(true)
                        && o.enable_sorting.unwrap_or(true)
                        && s.has_accessor,
                    visible: !o.hidden.contains(&s.id),
                }
            })
            .collect();
        let columns: Vec<Column> = all_columns.iter().filter(|c| c.visible).cloned().collect();
        let headers: Vec<Header> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| Header {
                id: c.id.clone(),
                index: i as f64,
                depth: 1.0,
                col_span: 1.0,
                row_span: 0.0,
                is_placeholder: false,
                column: c.clone(),
            })
            .collect();
        let group = HeaderGroup {
            id: "0".into(),
            depth: 0.0,
            headers,
        };
        let make_row = |at: usize| {
            let id = row_id(at);
            let rref = RowRef {
                id: id.clone(),
                index: at as f64,
                at,
            };
            let cell = |c: &Column| Cell {
                id: format!("{id}_{}", c.id),
                column: c.clone(),
                row: rref.clone(),
            };
            Row {
                id: id.clone(),
                index: at as f64,
                depth: 0.0,
                at,
                cells: columns.iter().map(cell).collect(),
                all_cells: all_columns.iter().map(cell).collect(),
            }
        };
        let core: Vec<usize> = (0..n).collect();
        let mut order = core.clone();
        if o.sorted_model && !o.manual_sorting && n > 0 && !o.sorting.is_empty() {
            // The sortings of columns that exist and can sort, each with its function.
            let mut active: Vec<(usize, bool, String, bool)> = Vec::new();
            for (id, desc) in &o.sorting {
                let Some(c) = all_columns.iter().find(|c| &c.id == id && c.can_sort) else {
                    continue;
                };
                let spec = &specs[c.idx];
                let f = if spec.sorting_fn == "auto" {
                    // getAutoSortingFn reads the rows after the first ten.
                    let mut f = "basic";
                    let mut is_string = false;
                    for at in 10..n {
                        match value(at, c.idx) {
                            Val::Date(_) => {
                                f = "datetime";
                                break;
                            }
                            Val::Str(s) => {
                                is_string = true;
                                if split_digits(&s)
                                    .iter()
                                    .any(|x| x.starts_with(|c: char| c.is_ascii_digit()))
                                {
                                    f = "alphanumeric";
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if f == "basic" && is_string {
                        f = "text";
                    }
                    f.to_string()
                } else {
                    spec.sorting_fn.clone()
                };
                active.push((c.idx, *desc, f, spec.invert_sorting));
            }
            order.sort_by(|&a, &b| {
                for (col, desc, f, invert) in &active {
                    let mut s = sort_with(f, &value(a, *col), &value(b, *col));
                    if s != 0 {
                        if *desc {
                            s = -s;
                        }
                        if *invert {
                            s = -s;
                        }
                        return s.cmp(&0);
                    }
                }
                a.cmp(&b)
            });
        }
        let row_count = o.row_count.unwrap_or(order.len() as f64);
        let page_count = o
            .page_count
            .unwrap_or_else(|| (row_count / o.page_size).ceil());
        let page: Vec<usize> = if o.paginated && !o.manual_pagination {
            let start = (o.page_size * o.page_index).max(0.0) as usize;
            let end = start.saturating_add(o.page_size.max(0.0) as usize);
            order
                .iter()
                .skip(start)
                .take(end - start)
                .copied()
                .collect()
        } else {
            order.clone()
        };
        let model = |ids: &[usize]| RowModel {
            rows: ids.iter().map(|&at| make_row(at)).collect(),
        };
        Table {
            footer_groups: vec![group.clone()],
            header_groups: vec![group],
            row_model: model(&page),
            core: model(&core),
            sorted: model(&order),
            columns,
            all_columns,
            state: State {
                pagination: Pagination {
                    page_index: o.page_index,
                    page_size: o.page_size,
                },
                sorting: o
                    .sorting
                    .iter()
                    .map(|(id, desc)| Sort {
                        id: id.clone(),
                        desc: *desc,
                    })
                    .collect(),
            },
            page_count,
            row_count,
            can_prev: o.page_index > 0.0,
            can_next: if page_count == -1.0 {
                true
            } else if page_count == 0.0 {
                false
            } else {
                o.page_index < page_count - 1.0
            },
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn alphanumeric_like_tanstack() {
            assert_eq!(alphanumeric("item2", "item10"), -1);
            assert_eq!(alphanumeric("a", "1"), -1);
            assert_eq!(alphanumeric("1", "a"), 1);
            assert_eq!(alphanumeric("x", "x1"), -1);
            assert_eq!(alphanumeric("b", "a"), 1);
        }
    }
}
