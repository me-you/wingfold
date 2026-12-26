//! Wingfold Kit's server in Rust: what an app built by `wingfold_build` runs.
//!
//! The app's routes (`+page.rs`, `+layout.rs`, `+server.rs`) are plain Rust
//! modules; `wingfold_build` (in the app's `build.rs`) compiles the components to
//! render functions and writes the code that ties them together. This crate
//! has the rest: [`Ctx`], errors and redirects, the page around the
//! rendered HTML (the same as the TypeScript server's, so the client
//! hydrates it), the client files, and the axum server.

/// `wingfold_server = { …, features = ["mimalloc"] }`: mimalloc as the program's memory
/// allocator (a few to about 10% more requests per second for pages, the same memory).
/// An app with a `#[global_allocator]` of its own leaves the feature off.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod cache;
pub mod command;
pub mod env;
pub mod i18n;
pub use cache::{entries_of, invalidate, Cache};
pub use command::command;
pub mod session;
pub mod socket;
pub mod test;
pub mod trace;
pub use session::{hash_password, verify_password, Sessions};
pub mod rt;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use axum::body::{Body, Bytes};
use axum::http::{
    header, HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode,
};
use axum::response::IntoResponse;

pub use serde;
pub use serde_json;

/// What a route module usually needs: `use wingfold_server::prelude::*;`.
pub mod prelude {
    pub use crate::command::Command;
    pub use crate::{
        error, fail, redirect, Cache, CookieOptions, Ctx, Defer, Error, Form, Issues, Json,
        Multipart, Next, Path, Query, Reply, Result, SameSite, Upload,
    };
    pub use serde::{Deserialize, Serialize};
    pub use serde_json::{self, json};
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ------------------------------------------------------------------ errors

/// `Err(error(404, "…"))`, `Err(redirect(303, "/"))`, or any other error (500).
#[derive(Debug)]
pub enum Error {
    /// The nearest `+error.wf` is shown with this status (an endpoint answers `{ "message" }`).
    Http { status: u16, message: String },
    /// The browser goes elsewhere.
    Redirect { status: u16, location: String },
    /// Something failed: logged, and a 500 with a fixed message (nothing of the error reaches the client).
    Other(Box<dyn std::error::Error + Send + Sync>),
    /// `fail(400, data)` from an action: the page again with this status and `form` = data (JSON).
    Fail { status: u16, json: String },
    /// Input that does not fit (`Form` / `Json` / `Query`, or `Issues`): 400 with a message per field.
    /// `place`: "query" / "body".
    Invalid {
        place: &'static str,
        issues: Vec<Issue>,
    },
}

/// One field that does not fit: its path (`name`, `items.0.price`) and a message for people.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Issue {
    pub path: String,
    pub message: String,
}

/// From an action: the page again with `status`, its `form` prop set to `data`.
pub fn fail<T: serde::Serialize>(status: u16, data: T) -> Error {
    match serde_json::to_string(&data) {
        Ok(json) => Error::Fail { status, json },
        Err(e) => Error::Other(Box::new(e)),
    }
}

/// Checks of your own, gathered and answered like a form that does not fit:
/// `let mut v = Issues::new(); v.check(ok, "name", "…"); v.done()?;`
#[derive(Default)]
pub struct Issues(Vec<Issue>);

impl Issues {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Issue {
            path: path.into(),
            message: message.into(),
        });
    }
    /// Adds the message when `ok` is false.
    pub fn check(&mut self, ok: bool, path: impl Into<String>, message: impl Into<String>) {
        if !ok {
            self.add(path, message);
        }
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Err (400, a message per field) when something was added.
    pub fn done(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Invalid {
                place: "body",
                issues: self.0,
            })
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Like `anyhow`: `?` on any error is a 500.
impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(e: E) -> Self {
        Error::Other(Box::new(e))
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Error",
        _ => "Error",
    }
}

/// Stop and answer with an error. An empty message is the status's reason (`Not Found`).
pub fn error(status: u16, message: impl Into<String>) -> Error {
    let message = message.into();
    Error::Http {
        status,
        message: if message.is_empty() {
            reason(status).to_string()
        } else {
            message
        },
    }
}

/// Stop and send the browser elsewhere (after a form post, always as 303).
pub fn redirect(status: u16, location: impl Into<String>) -> Error {
    Error::Redirect {
        status,
        location: location.into(),
    }
}

// ----------------------------------------------------------------- inputs

/// A `multipart/form-data` body.
pub struct Multipart {
    pub fields: Vec<(String, String)>,
    pub files: Vec<Upload>,
}

impl Multipart {
    /// The first text field of that name.
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    /// The first file of that field.
    pub fn file(&self, name: &str) -> Option<&Upload> {
        self.files.iter().find(|f| f.field == name)
    }
}

/// One uploaded file (whole, in memory; the body may be up to 16 MB).
pub struct Upload {
    pub field: String,
    pub file_name: String,
    pub content_type: String,
    pub data: Bytes,
}

/// `Json(body): Json<T>` as an endpoint's argument; `Json(v)` as its answer.
pub struct Json<T>(pub T);
/// `Query(q): Query<T>`: the query string (`?name=Wingfold`).
pub struct Query<T>(pub T);
/// `Form(f): Form<T>`: an `application/x-www-form-urlencoded` body.
pub struct Form<T>(pub T);
/// `Path(p): Path<T>`: the route's parameters as a struct (`struct P { id: i32 }`).
pub struct Path<T>(pub T);

// -------------------------------------------------------------------- ctx

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SameSite {
    #[default]
    Lax,
    Strict,
    None,
}

/// What `ctx.cookies().set(…)` writes: HttpOnly, Secure (not on localhost),
/// SameSite=Lax and Path=/ unless said otherwise.
#[derive(Clone, Debug, Default)]
pub struct CookieOptions {
    pub path: Option<String>,
    pub domain: Option<String>,
    /// Seconds.
    pub max_age: Option<i64>,
    pub http_only: Option<bool>,
    pub secure: Option<bool>,
    pub same_site: SameSite,
}

/// One request: what `load`, an endpoint or an action gets.
pub struct Ctx {
    method: Method,
    path: String,
    query: String,
    params: Vec<(&'static str, String)>,
    headers: HeaderMap,
    body: Bytes,
    jar: Option<HashMap<String, String>>,
    out_headers: Vec<(HeaderName, HeaderValue)>,
    out_cookies: Vec<String>,
    locals: HashMap<std::any::TypeId, Box<dyn std::any::Any + Send + Sync>>,
    /// The cookies were read (a page made so is not kept for visitors with cookies).
    read_cookies: bool,
    /// app/wf.json "i18n", and the request's locale (from its path).
    i18n: Option<&'static i18n::I18n>,
    locale: Option<String>,
    /// `wingfold kit dev`: the request's timeline (trace.rs).
    trace: Option<trace::Shared>,
}

impl Ctx {
    /// A request as the server sees it (also for tests).
    pub fn new(
        method: Method,
        path: impl Into<String>,
        query: impl Into<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Self {
        Ctx {
            method,
            path: path.into(),
            query: query.into(),
            params: Vec::new(),
            headers,
            body,
            jar: None,
            out_headers: Vec::new(),
            out_cookies: Vec::new(),
            locals: HashMap::new(),
            read_cookies: false,
            i18n: None,
            locale: None,
            trace: None,
        }
    }

    /// `wingfold kit dev`: now, on the request's timeline (None when it is not recorded). With [`Ctx::span`]
    /// in the code wingfold_build writes.
    #[doc(hidden)]
    pub fn mark(&self) -> Option<f64> {
        self.trace.as_ref().map(|t| t.lock().unwrap().now())
    }

    /// `wingfold kit dev`: a step of the request's timeline, from `from` ([`Ctx::mark`]) until now.
    #[doc(hidden)]
    pub fn span(&self, from: Option<f64>, key: &str, label: impl Into<String>) {
        if let (Some(t), Some(start)) = (&self.trace, from) {
            trace::push_span(t, start, key, label.into(), false);
        }
    }
    pub fn method(&self) -> &str {
        self.method.as_str()
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    /// The query string without `?`.
    pub fn query_string(&self) -> &str {
        &self.query
    }
    /// A route parameter (`[id]`) parsed: a 404 when it is missing or does not parse.
    pub fn param<T: std::str::FromStr>(&self, name: &str) -> Result<T> {
        self.param_str(name)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| error(404, ""))
    }
    pub fn param_str(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn params(&self) -> &[(&'static str, String)] {
        &self.params
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    /// The query string as `T` (serde): a 400 with a message per field when it does not fit.
    pub fn query<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let pairs: Vec<(String, String)> = form_urlencoded::parse(self.query.as_bytes())
            .into_owned()
            .collect();
        from_pairs(&pairs, "query")
    }
    /// The body as JSON: a 400 (where it does not fit, and why) when it does not.
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let de = &mut serde_json::Deserializer::from_slice(&self.body);
        serde_path_to_error::deserialize(de).map_err(|e| {
            let path = e.path().to_string();
            let inner = e.into_inner();
            let message = if inner.is_syntax() || inner.is_eof() {
                "Not valid JSON".to_string()
            } else {
                friendly(&inner.to_string())
            };
            let syntax = inner.is_syntax() || inner.is_eof();
            let (path, message) = missing_field(&path, &inner.to_string()).unwrap_or((
                if path == "." || syntax {
                    String::new()
                } else {
                    path
                },
                message,
            ));
            Error::Invalid {
                place: "body",
                issues: vec![Issue { path, message }],
            }
        })
    }
    /// The body as a form (`application/x-www-form-urlencoded`): a 400 with a message per field when it does not fit.
    pub fn form<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        from_pairs(&self.form_pairs(), "body")
    }
    /// The body as a form, urlencoded or `multipart/form-data` (its text fields; the files: `ctx.multipart()`).
    pub async fn form_any<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        if self.is_multipart() {
            let m = self.multipart().await?;
            return from_pairs(&m.fields, "body");
        }
        self.form()
    }
    fn is_multipart(&self) -> bool {
        self.header("content-type")
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("multipart/form-data"))
    }
    /// A `multipart/form-data` body: its text fields and its files (a 400 if it is not one).
    pub async fn multipart(&self) -> Result<Multipart> {
        let ct = self.header("content-type").unwrap_or("");
        let boundary =
            multer::parse_boundary(ct).map_err(|_| error(400, "not multipart/form-data"))?;
        let body = self.body.clone();
        let stream =
            futures_util::stream::once(async move { Ok::<Bytes, std::convert::Infallible>(body) });
        let mut mp = multer::Multipart::new(stream, boundary);
        let mut out = Multipart {
            fields: Vec::new(),
            files: Vec::new(),
        };
        while let Some(field) = mp
            .next_field()
            .await
            .map_err(|e| error(400, e.to_string()))?
        {
            let name = field.name().unwrap_or("").to_string();
            match field.file_name().map(String::from) {
                Some(file_name) => {
                    let content_type = field
                        .content_type()
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "application/octet-stream".into());
                    let data = field.bytes().await.map_err(|e| error(400, e.to_string()))?;
                    // An empty file input: no file.
                    if file_name.is_empty() && data.is_empty() {
                        continue;
                    }
                    out.files.push(Upload {
                        field: name,
                        file_name,
                        content_type,
                        data,
                    });
                }
                None => {
                    let v = field.text().await.map_err(|e| error(400, e.to_string()))?;
                    out.fields.push((name, v));
                }
            }
        }
        Ok(out)
    }
    /// The form's fields as sent (strings).
    pub fn form_pairs(&self) -> Vec<(String, String)> {
        form_urlencoded::parse(&self.body).into_owned().collect()
    }
    /// The route's parameters as a struct: a 404 when they do not fit (as `param`).
    pub fn path_params<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let pairs: Vec<(&str, &str)> = self.params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let q = serde_urlencoded::to_string(&pairs).map_err(|e| error(404, e.to_string()))?;
        serde_urlencoded::from_str(&q).map_err(|_| error(404, ""))
    }
    /// A value for the rest of this request (set by a hook or middleware, read by loads and
    /// endpoints), one per type: `ctx.set_local(Visitor("Ada".into()))`, `ctx.local::<Visitor>()`.
    pub fn set_local<T: Send + Sync + 'static>(&mut self, v: T) {
        self.locals.insert(std::any::TypeId::of::<T>(), Box::new(v));
    }
    pub fn local<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.locals
            .get(&std::any::TypeId::of::<T>())
            .and_then(|b| b.downcast_ref())
    }
    pub fn local_mut<T: Send + Sync + 'static>(&mut self) -> Option<&mut T> {
        self.locals
            .get_mut(&std::any::TypeId::of::<T>())
            .and_then(|b| b.downcast_mut())
    }
    /// The request's locale (app/wf.json "i18n"): the path's first segment, or the default.
    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }
    /// A message of app/i18n/<locale>.json in the request's locale: `ctx.t("cart.items", &[("count", 3.into())])`.
    pub fn t(&self, key: &str, params: &[(&str, i18n::I18nArg)]) -> String {
        match (self.i18n, self.locale()) {
            (Some(i), Some(l)) => {
                i18n::render(l, i.messages.get(l).and_then(|m| m.get(key)), key, params)
            }
            _ => key.to_string(),
        }
    }
    /// Asked by the client's router: the page's data as JSON instead of HTML.
    pub fn wants_data(&self) -> bool {
        self.headers.contains_key("x-wf-data")
    }
    /// A header added to the response (whatever it turns out to be).
    pub fn set_header(&mut self, name: &str, value: &str) {
        let (Ok(n), Ok(v)) = (
            HeaderName::try_from(name.to_ascii_lowercase()),
            HeaderValue::try_from(value),
        ) else {
            panic!("a character that cannot be in a header: {name}: {value}");
        };
        assert!(
            n != header::SET_COOKIE,
            "set cookies with ctx.cookies().set, not set_header"
        );
        self.out_headers.retain(|(k, _)| *k != n);
        self.out_headers.push((n, v));
    }
    pub fn cookies(&mut self) -> Cookies<'_> {
        self.read_cookies = true;
        if self.jar.is_none() {
            self.jar = Some(parse_cookies(self.header("cookie").unwrap_or("")));
        }
        Cookies { ctx: self }
    }
    fn on_localhost(&self) -> bool {
        let host = self.header("host").unwrap_or("");
        let name = host
            .rsplit_once(':')
            .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
            .map(|(h, _)| h)
            .unwrap_or(host);
        matches!(name, "localhost" | "127.0.0.1" | "[::1]")
    }
}

pub struct Cookies<'c> {
    ctx: &'c mut Ctx,
}

impl Cookies<'_> {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.ctx.jar.as_ref().unwrap().get(name).map(String::as_str)
    }
    pub fn set(&mut self, name: &str, value: &str, o: CookieOptions) {
        let line = serialize_cookie(name, value, &o, self.ctx.on_localhost());
        self.ctx.out_cookies.push(line);
        self.ctx
            .jar
            .as_mut()
            .unwrap()
            .insert(name.to_string(), value.to_string());
    }
    pub fn delete(&mut self, name: &str, o: CookieOptions) {
        let o = CookieOptions {
            max_age: Some(0),
            ..o
        };
        let mut line = serialize_cookie(name, "", &o, self.ctx.on_localhost());
        line = line.replacen(
            "; Max-Age=0",
            "; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            1,
        );
        self.ctx.out_cookies.push(line);
        self.ctx.jar.as_mut().unwrap().remove(name);
    }
}

fn parse_cookies(h: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for part in h.split(';') {
        let Some((name, v)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || out.contains_key(name) {
            continue;
        }
        let mut v = v.trim();
        if v.len() > 1 && v.starts_with('"') && v.ends_with('"') {
            v = &v[1..v.len() - 1];
        }
        out.insert(
            name.to_string(),
            percent_decode(v).unwrap_or_else(|| v.to_string()),
        );
    }
    out
}

fn serialize_cookie(name: &str, value: &str, o: &CookieOptions, local: bool) -> String {
    assert!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)),
        "a character that cannot be in a cookie name: {name:?}"
    );
    let mut c = format!(
        "{name}={}; Path={}",
        encode_uri_component(value),
        o.path.as_deref().unwrap_or("/")
    );
    if let Some(d) = &o.domain {
        c += &format!("; Domain={d}");
    }
    if let Some(m) = o.max_age {
        c += &format!("; Max-Age={m}");
    }
    if o.http_only.unwrap_or(true) {
        c += "; HttpOnly";
    }
    if o.secure.unwrap_or(!local) {
        c += "; Secure";
    }
    c += match o.same_site {
        SameSite::Lax => "; SameSite=Lax",
        SameSite::Strict => "; SameSite=Strict",
        SameSite::None => "; SameSite=None",
    };
    c
}

/// JS's `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// `%xx` decoded (None when it is not valid UTF-8 or a `%` is not followed by two hex digits).
pub fn percent_decode(s: &str) -> Option<String> {
    if !s.contains('%') {
        return Some(s.to_string());
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `missing field \`x\`` at `path` → (`path.x`, "Required").
fn missing_field(path: &str, msg: &str) -> Option<(String, String)> {
    let name = msg.strip_prefix("missing field `")?.split('`').next()?;
    let full = if path.is_empty() || path == "." {
        name.to_string()
    } else {
        format!("{path}.{name}")
    };
    Some((full, "Required".into()))
}

/// serde's messages, for people.
fn friendly(msg: &str) -> String {
    let m = msg.split(" at line ").next().unwrap_or(msg);
    if m.contains("invalid digit")
        || m.contains("invalid float")
        || m.contains("cannot parse integer")
        || m.contains("expected i")
        || m.contains("expected u")
        || m.contains("expected f")
    {
        return "Not a number".into();
    }
    if m.contains("number too large")
        || m.contains("number too small")
        || m.contains("out of range")
    {
        return "Too large or too small".into();
    }
    if m.contains("provided string was not `true` or `false`") || m.contains("expected a boolean") {
        return "Not a boolean".into();
    }
    if m.starts_with("unknown variant `") {
        let opts = expected(m);
        if opts.len() > 1 {
            return format!("Must be one of {}", opts.join(", "));
        }
        if let Some(o) = opts.first() {
            return format!("Must be {o}");
        }
    }
    if m.contains("invalid type: string") && m.contains("expected a sequence") {
        return "Must be a list of values".into();
    }
    m.to_string()
}

/// The values serde says it expected (`expected \`a\` or \`b\``, `expected one of \`a\`, \`b\``).
fn expected(msg: &str) -> Vec<String> {
    let Some((_, rest)) = msg.split_once("expected ") else {
        return Vec::new();
    };
    rest.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// Fields → `T`, with a message for each field that does not fit (not only the first):
/// after one fails, it is given stand-in values until the rest can be checked.
fn from_pairs<T: serde::de::DeserializeOwned>(
    pairs: &[(String, String)],
    place: &'static str,
) -> Result<T> {
    const STAND_INS: [&str; 4] = ["0", "false", "", "x"];
    let mut pairs = pairs.to_vec();
    let mut issues: Vec<Issue> = Vec::new();
    let mut tried: HashMap<String, usize> = HashMap::new();
    for _ in 0..256 {
        let enc = serde_urlencoded::to_string(&pairs).unwrap_or_default();
        let de = serde_urlencoded::Deserializer::new(form_urlencoded::parse(enc.as_bytes()));
        match serde_path_to_error::deserialize::<_, T>(de) {
            Ok(v) if issues.is_empty() => return Ok(v),
            Ok(_) => break,
            Err(e) => {
                let path = e.path().to_string();
                let msg = e.into_inner().to_string();
                let (field, message) = missing_field(&path, &msg).unwrap_or((
                    if path == "." { String::new() } else { path },
                    friendly(&msg),
                ));
                if !issues.iter().any(|i| i.path == field) {
                    issues.push(Issue {
                        path: field.clone(),
                        message,
                    });
                }
                let n = tried.entry(field.clone()).or_insert(0);
                // A value serde named (an enum's variant) first, then the usual stand-ins.
                let named = expected(&msg).into_iter().next();
                let stand_in = match (&named, *n) {
                    (Some(v), 0) => Some(v.clone()),
                    (Some(_), k) => STAND_INS.get(k - 1).map(|s| s.to_string()),
                    (None, k) => STAND_INS.get(k).map(|s| s.to_string()),
                };
                let Some(stand_in) = stand_in.filter(|_| !field.is_empty()) else {
                    break;
                };
                pairs.retain(|(k, _)| *k != field);
                pairs.push((field, stand_in));
                *n += 1;
            }
        }
    }
    Err(Error::Invalid { place, issues })
}

/// A checkbox (`on` when ticked, absent when not) as a bool: `#[serde(default, deserialize_with = "wingfold_server::checkbox")]`.
pub fn checkbox<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    let s = <String as serde::Deserialize>::deserialize(d)?;
    Ok(matches!(s.as_str(), "on" | "true" | "1" | "yes"))
}

// ---------------------------------------------------------------- streaming

type Settled = BoxFuture<'static, (usize, std::result::Result<serde_json::Value, String>)>;

thread_local! {
    /// While a page's props are being written: the deferred values met, to send after the page.
    static PENDING: std::cell::RefCell<Option<Vec<Settled>>> = const { std::cell::RefCell::new(None) };
}

/// A value of the page's data that comes later: the page goes at once (`{#await}` shows its
/// pending part), the value follows when it is ready. `Promise<T>` in the component.
///
/// ```ignore
/// pub struct Data { pub user: User, pub posts: Defer<Vec<Post>> }
/// Data { user, posts: Defer::new(async move { db::posts(id).await }) }
/// ```
pub struct Defer<T> {
    /// The value to come (until it is sent), and its number in the page.
    state: std::sync::Mutex<(Option<Later>, Option<usize>)>,
    _t: std::marker::PhantomData<fn() -> T>,
}

type Later = BoxFuture<'static, std::result::Result<serde_json::Value, String>>;

impl<T: serde::Serialize + Send + 'static> Defer<T> {
    pub fn new<F: Future<Output = Result<T>> + Send + 'static>(f: F) -> Self {
        let fut: BoxFuture<'static, std::result::Result<serde_json::Value, String>> =
            Box::pin(async move {
                match f.await {
                    Ok(v) => serde_json::to_value(&v).map_err(|e| e.to_string()),
                    // As the TypeScript server: the message of an error() goes to the client, others do not.
                    Err(Error::Http { message, .. }) => Err(message),
                    Err(e) => {
                        eprintln!("{e:?}");
                        Err(reason(500).to_string())
                    }
                }
            });
        Defer {
            state: std::sync::Mutex::new((Some(fut), None)),
            _t: std::marker::PhantomData,
        }
    }
}

impl<T> rt::Thenable for Defer<T> {}

impl<T> serde::Serialize for Defer<T> {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut st = self.state.lock().unwrap();
        let id = match st.1 {
            Some(id) => id,
            None => {
                let id = PENDING.with(|p| {
                    let mut p = p.borrow_mut();
                    let list = p.as_mut()?;
                    let fut = st.0.take()?;
                    let id = list.len();
                    list.push(Box::pin(async move { (id, fut.await) }));
                    Some(id)
                });
                let Some(id) = id else {
                    return Err(serde::ser::Error::custom(
                        "Defer can only be used in a page's data",
                    ));
                };
                st.1 = Some(id);
                id
            }
        };
        let mut m = ser.serialize_map(Some(1))?;
        m.serialize_entry("__wf_p", &id)?;
        m.end()
    }
}

// ------------------------------------------------------------------ replies

/// A finished response (before the headers and cookies the handlers set).
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Bytes,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    /// Sent after `body`, as they come (streamed page data); then the response ends.
    pub stream: Option<futures_util::stream::BoxStream<'static, Bytes>>,
}

pub const TEXT: &str = "text/plain; charset=utf-8";
pub const JSON: &str = "application/json";
pub const HTML: &str = "text/html; charset=utf-8";

impl Reply {
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Bytes>) -> Reply {
        Reply {
            status,
            content_type,
            body: body.into(),
            headers: Vec::new(),
            stream: None,
        }
    }
    pub fn text(status: u16, s: impl Into<String>) -> Reply {
        Reply::new(status, TEXT, s.into())
    }
    pub fn json(status: u16, json: String) -> Reply {
        Reply::new(status, JSON, json)
    }
    pub fn html(status: u16, html: String) -> Reply {
        Reply::new(status, HTML, html)
    }
    pub fn empty(status: u16) -> Reply {
        Reply::new(status, "", Bytes::new())
    }
    pub fn header(mut self, name: HeaderName, value: &str) -> Reply {
        if let Ok(v) = HeaderValue::try_from(value) {
            self.headers.push((name, v));
        }
        self
    }
    pub fn not_allowed(allow: &str) -> Reply {
        Reply::text(405, "Method Not Allowed").header(header::ALLOW, allow)
    }
    /// Sets a header (replacing one of the same name): for a hook or middleware on the way out.
    pub fn set_header(&mut self, name: &str, value: &str) {
        let (Ok(n), Ok(v)) = (
            HeaderName::try_from(name.to_ascii_lowercase()),
            HeaderValue::try_from(value),
        ) else {
            panic!("a character that cannot be in a header: {name}: {value}");
        };
        self.headers.retain(|(k, _)| *k != n);
        self.headers.push((n, v));
    }
    pub fn get_header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.as_str().eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.to_str().ok())
    }
}

/// What an endpoint may return: text, `Json(…)`, `()` (204), a `Reply`, or a `Result` of them.
pub trait IntoReply {
    fn into_reply(self) -> Result<Reply>;
}
impl IntoReply for Reply {
    fn into_reply(self) -> Result<Reply> {
        Ok(self)
    }
}
impl IntoReply for String {
    fn into_reply(self) -> Result<Reply> {
        Ok(Reply::text(200, self))
    }
}
impl IntoReply for &'static str {
    fn into_reply(self) -> Result<Reply> {
        Ok(Reply::new(200, TEXT, self))
    }
}
impl IntoReply for () {
    fn into_reply(self) -> Result<Reply> {
        Ok(Reply::empty(204))
    }
}
impl<T: serde::Serialize> IntoReply for Json<T> {
    fn into_reply(self) -> Result<Reply> {
        Ok(Reply::json(
            200,
            serde_json::to_string(&self.0).map_err(|e| Error::Other(Box::new(e)))?,
        ))
    }
}
impl<T: IntoReply> IntoReply for Result<T> {
    fn into_reply(self) -> Result<Reply> {
        self.and_then(IntoReply::into_reply)
    }
}

// -------------------------------------------------------------------- pages

/// The JSON of a value, for a `<script>` (`<` escaped so it can't close the tag).
pub fn script_json(json: &str) -> String {
    json.replace('<', "\\u003c")
}

/// A string as JSON, onto `out`.
fn push_json_str(out: &mut String, s: &str) {
    // SAFETY: serde_json writes UTF-8, and writing a string into a Vec cannot fail.
    let _ = serde_json::to_writer(unsafe { out.as_mut_vec() }, s);
}

/// `script_json` written straight into `out` (no string of its own).
fn push_script_json(out: &mut String, json: &str) {
    let mut rest = json;
    while let Some(i) = rest.bytes().position(|b| b == b'<') {
        out.push_str(&rest[..i]);
        out.push_str("\\u003c");
        rest = &rest[i + 1..];
    }
    out.push_str(rest);
}

fn escape_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            c => o.push(c),
        }
    }
    o
}

fn escape_attr(s: &str) -> String {
    escape_html(s).replace('"', "&quot;")
}

/// The page's CSS from the build: inline (if it fit) and its files.
pub struct Css {
    pub inline: Option<&'static str>,
    pub files: &'static [&'static str],
}

/// What every page shares: the client's entry modules, the app's title.
pub struct Shell {
    pub title: &'static str,
    pub runtime: &'static str,
    pub routes: &'static str,
    /// `wingfold kit dev`: the event stream of hot updates.
    pub dev: Option<&'static str>,
    /// For views without CSS of their own (error pages): the shared file.
    pub css: Option<Css>,
}

/// A page or an error page: its client modules (layouts, then the page), the parts of the runtime they use and their .wasm.
pub struct View {
    pub client: &'static [&'static str],
    pub preload: &'static [&'static str],
    pub css: Option<Css>,
    prepared: OnceLock<Prepared>,
}

struct Prepared {
    early: String,
    /// The `Link` header (modulepreload), made once.
    link: Option<HeaderValue>,
    tail: String,
    css: String,
}

impl View {
    pub const fn new(
        client: &'static [&'static str],
        preload: &'static [&'static str],
        css: Option<Css>,
    ) -> View {
        View {
            client,
            preload,
            css,
            prepared: OnceLock::new(),
        }
    }
    fn prepared(&self, shell: &Shell) -> &Prepared {
        self.prepared.get_or_init(|| {
            let mut early = String::new();
            let mut links = Vec::new();
            for m in [shell.runtime, shell.routes].iter().chain(self.client).chain(self.preload.iter().filter(|u| u.ends_with(".js"))) {
                early += &format!("<link rel=\"modulepreload\" href=\"{}\">", escape_attr(m));
                links.push(format!("<{m}>; rel=modulepreload"));
            }
            for u in self.preload.iter().filter(|u| !u.ends_with(".js")) {
                early += &format!("<link rel=\"preload\" href=\"{}\" as=\"fetch\" type=\"application/wasm\" crossorigin>", escape_attr(u));
                links.push(format!("<{u}>; rel=preload; as=fetch; crossorigin"));
            }
            early += &format!("<script>{EARLY_EVENTS}</script>");
            // (A long header is refused by some proxies: the first ones, the rest is in the HTML.)
            links.truncate(MAX_LINKS);
            let link = HeaderValue::try_from(links.join(", ")).ok();
            Prepared { early, link, tail: tail(shell, self.client), css: css_tags(self.css.as_ref().or(shell.css.as_ref())) }
        })
    }
}

/// Keeps clicks, typing and submits until the client has started (the same text as in core.ts).
const EARLY_EVENTS: &str = r#"(()=>{const q=[],t=["click","input","change","keydown","submit"],f=e=>{const n=e.target,k=e.type,b=e.submitter,l=q[q.length-1];if(k=="keydown"&&e.key!="Enter")return;if(k=="submit"){if(["action","method"].some(a=>n.hasAttribute(a)||b&&b.hasAttribute("form"+a)))return;e.preventDefault()}if(k=="input"&&l&&l.type==k&&l.target==n)q.pop();q.push(e)},off=()=>t.forEach(k=>removeEventListener(k,f,!0));t.forEach(k=>addEventListener(k,f,!0));__wf_q={q,off,fail(e){off();for(const s of q.splice(0))s.type=="submit"&&s.target.requestSubmit(s.submitter);throw e}}})()"#;
const MAX_LINKS: usize = 24;
const STREAM_REGISTRY: &str = "var __wf = window.__wf || (window.__wf = { v: {}, r: {}, s(i, ok, x) { const r = this.r[i]; if (r) { delete this.r[i]; r[ok ? 0 : 1](x); } else this.v[i] = [ok, x]; } });";

fn tail(shell: &Shell, mods: &[&str]) -> String {
    let imports: Vec<String> = [shell.runtime, shell.routes]
        .iter()
        .chain(mods)
        .map(|m| format!("import({})", serde_json::to_string(m).unwrap()))
        .collect();
    let mut t = format!(
        "</div><script>{STREAM_REGISTRY}Promise.all([{}]).then(([r, routes, ...c]) => r.start(routes, c.map((m) => m.default))).catch(__wf_q.fail);</script>",
        imports.join(", ")
    );
    if let Some(dev) = shell.dev {
        let hmr = shell.runtime.trim_end_matches("index.js").to_string() + "hmr.js";
        t += &format!(
            "<script type=\"module\">import({}).then((m) => m.connect({}));</script>",
            serde_json::to_string(&hmr).unwrap(),
            serde_json::to_string(dev).unwrap()
        );
    }
    t
}

fn css_tags(css: Option<&Css>) -> String {
    let Some(css) = css else { return String::new() };
    if let Some(inline) = css.inline {
        let mut s = format!(
            "<style data-wf-css>{}</style>",
            inline
                .replace("</style", "<\\/style")
                .replace("</STYLE", "<\\/STYLE")
        );
        for f in css.files {
            s += &format!(
                "<link rel=\"prefetch\" href=\"{}\" as=\"style\">",
                escape_attr(f)
            );
        }
        return s;
    }
    css.files
        .iter()
        .map(|f| format!("<link rel=\"stylesheet\" href=\"{}\">", escape_attr(f)))
        .collect()
}

/// Open Graph and friends use `property`, the rest `name`.
fn meta_attr(key: &str) -> &'static str {
    let prefix = key.split(':').next().unwrap_or("");
    if key.contains(':')
        && matches!(
            prefix,
            "og" | "article" | "book" | "profile" | "fb" | "music" | "video"
        )
    {
        "property"
    } else {
        "name"
    }
}

/// The props of a page as the client reads them (`wf-data`): built as JSON
/// in the order the TypeScript server writes them.
pub struct Props {
    json: String,
    pub title: Option<String>,
    pub meta: Vec<(String, String)>,
    /// What an action returned (JSON), and whether it was `fail(…)` (sent to the client's router only).
    pub form: Option<String>,
    pub failed: bool,
    links: Vec<serde_json::Value>,
    scripts: Vec<serde_json::Value>,
    jsonld: Vec<serde_json::Value>,
    pending: Vec<Settled>,
    i18n: Option<(String, String)>,
}

/// A page's props, written: the JSON, `<title>`, `<meta>` and the rest of `<head>`, and the values still to come.
pub struct PageProps {
    pub json: String,
    /// `"i18n": { locale, locales, default, messages }`: for the page's HTML only.
    i18n: Option<String>,
    locale: Option<String>,
    pub title: Option<String>,
    pub meta: Vec<(String, String)>,
    pending: Vec<Settled>,
}

/// What `jsonld()` may return: one object or several.
pub trait JsonLd {
    fn items(self) -> Vec<serde_json::Value>;
}
impl JsonLd for serde_json::Value {
    fn items(self) -> Vec<serde_json::Value> {
        match self {
            serde_json::Value::Array(a) => a,
            serde_json::Value::Null => Vec::new(),
            v => vec![v],
        }
    }
}
impl JsonLd for Vec<serde_json::Value> {
    fn items(self) -> Vec<serde_json::Value> {
        self
    }
}
impl JsonLd for Option<serde_json::Value> {
    fn items(self) -> Vec<serde_json::Value> {
        self.map(JsonLd::items).unwrap_or_default()
    }
}

impl Props {
    /// `{"params":{…}`.
    pub fn new(ctx: &Ctx) -> Props {
        let mut json = String::with_capacity(1024);
        json.push_str("{\"params\":{");
        for (i, (k, v)) in ctx.params.iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            push_json_str(&mut json, k);
            json.push(':');
            push_json_str(&mut json, v);
        }
        json.push('}');
        let i18n = match (ctx.i18n, ctx.locale()) {
            (Some(i), Some(l)) => Some((l.to_string(), i.props_json(l))),
            _ => None,
        };
        Props {
            json,
            title: None,
            meta: Vec::new(),
            form: None,
            failed: false,
            links: Vec::new(),
            scripts: Vec::new(),
            jsonld: Vec::new(),
            pending: Vec::new(),
            i18n,
        }
    }
    /// A field with a value already in JSON.
    pub fn raw(&mut self, key: &str, json: &str) {
        self.json.push_str(",\"");
        self.json.push_str(key);
        self.json.push_str("\":");
        self.json.push_str(json);
    }
    pub fn field<T: serde::Serialize + ?Sized>(&mut self, key: &str, v: &T) -> Result<()> {
        let start = self.json.len();
        self.json.push_str(",\"");
        self.json.push_str(key);
        self.json.push_str("\":");
        PENDING.with(|p| *p.borrow_mut() = Some(std::mem::take(&mut self.pending)));
        // SAFETY: serde_json writes UTF-8; on an error the JSON is cut back to where it was.
        let r = serde_json::to_writer(unsafe { self.json.as_mut_vec() }, v);
        self.pending = PENDING.with(|p| p.borrow_mut().take()).unwrap_or_default();
        if let Err(e) = r {
            self.json.truncate(start);
            return Err(Error::Other(Box::new(e)));
        }
        Ok(())
    }
    /// `field`, for page data with generated JSON writing (`rt::WriteJson`): the same JSON.
    pub fn field_json<T: rt::WriteJson + ?Sized>(&mut self, key: &str, v: &T) -> Result<()> {
        let start = self.json.len();
        self.json.push_str(",\"");
        self.json.push_str(key);
        self.json.push_str("\":");
        PENDING.with(|p| *p.borrow_mut() = Some(std::mem::take(&mut self.pending)));
        let r = v.write_json(&mut self.json);
        self.pending = PENDING.with(|p| p.borrow_mut().take()).unwrap_or_default();
        if let Err(e) = r {
            self.json.truncate(start);
            return Err(Error::Other(Box::new(e)));
        }
        Ok(())
    }
    /// A value as JSON, its `Defer`s kept to stream after the page.
    pub fn json<T: serde::Serialize + ?Sized>(&mut self, v: &T) -> Result<String> {
        PENDING.with(|p| *p.borrow_mut() = Some(std::mem::take(&mut self.pending)));
        let j = serde_json::to_string(v);
        self.pending = PENDING.with(|p| p.borrow_mut().take()).unwrap_or_default();
        j.map_err(|e| Error::Other(Box::new(e)))
    }
    /// `meta()` of a layout or the page: later ones replace earlier keys in place (as `{ ...a, ...b }`).
    pub fn add_meta<K: Into<String>, V: Into<String>>(
        &mut self,
        m: impl IntoIterator<Item = (K, V)>,
    ) {
        for (k, v) in m {
            let (k, v) = (k.into(), v.into());
            match self.meta.iter_mut().find(|(x, _)| *x == k) {
                Some(slot) => slot.1 = v,
                None => self.meta.push((k, v)),
            }
        }
    }
    /// `links()`: `[json!({ "rel": "icon", "href": "/favicon.svg" })]` (layouts' first, no repeats).
    pub fn add_links(&mut self, ls: Vec<serde_json::Value>) {
        for l in ls {
            if !self.links.contains(&l) {
                self.links.push(l);
            }
        }
    }
    /// `scripts()`: `[json!({ "src": "…", "async": true })]` (one per src).
    pub fn add_scripts(&mut self, ss: Vec<serde_json::Value>) {
        for sc in ss {
            if !self.scripts.iter().any(|x| x["src"] == sc["src"]) {
                self.scripts.push(sc);
            }
        }
    }
    /// `jsonld()`: an object or several (`<script type="application/ld+json">`).
    pub fn add_jsonld(&mut self, j: impl JsonLd) {
        self.jsonld.extend(j.items());
    }
    /// The JSON, with `title` and `meta` at the end.
    pub fn finish(mut self) -> PageProps {
        if let Some(t) = &self.title {
            let t = serde_json::to_string(t).unwrap();
            self.raw("title", &t);
        }
        if !self.meta.is_empty() {
            let m: serde_json::Map<String, serde_json::Value> = self
                .meta
                .iter()
                .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                .collect();
            let m = serde_json::to_string(&m).unwrap();
            self.raw("meta", &m);
        }
        let mut head = String::new();
        for l in &self.links {
            head += "<link";
            for (k, v) in l.as_object().into_iter().flatten() {
                let k: String = k
                    .chars()
                    .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                let v = match v {
                    serde_json::Value::String(s) => s.clone(),
                    v => v.to_string(),
                };
                head += &format!(" {k}=\"{}\"", escape_attr(&v));
            }
            head += " data-wf>";
        }
        for j in &self.jsonld {
            head += &format!(
                "<script type=\"application/ld+json\" data-wf>{}</script>",
                script_json(&j.to_string())
            );
        }
        for sc in &self.scripts {
            head += "<script";
            for (k, v) in sc.as_object().into_iter().flatten() {
                let k: String = k
                    .chars()
                    .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                match v {
                    serde_json::Value::Bool(false) => {}
                    serde_json::Value::Bool(true) => head += &format!(" {k}"),
                    serde_json::Value::String(s) => head += &format!(" {k}=\"{}\"", escape_attr(s)),
                    v => head += &format!(" {k}=\"{}\"", escape_attr(&v.to_string())),
                }
            }
            head += " data-wf></script>";
        }
        let lists: Vec<(&str, String)> = [
            ("links", &self.links),
            ("scripts", &self.scripts),
            ("jsonld", &self.jsonld),
        ]
        .into_iter()
        .filter(|(_, l)| !l.is_empty())
        .map(|(k, l)| (k, serde_json::to_string(l).unwrap()))
        .collect();
        for (key, j) in lists {
            self.raw(key, &j);
        }
        if let Some((l, _)) = &self.i18n {
            let l = serde_json::to_string(l).unwrap();
            self.raw("locale", &l);
        }
        if !head.is_empty() {
            self.meta.push(("\0head".into(), head));
        }
        if let Some(f) = self.form.take() {
            self.raw("form", &f);
        }
        if self.failed {
            self.raw("failed", "true");
        }
        self.json.push('}');
        let (locale, i18n) = match self.i18n {
            Some((l, j)) => (Some(l), Some(j)),
            None => (None, None),
        };
        PageProps {
            json: self.json,
            title: self.title,
            meta: self.meta,
            pending: self.pending,
            i18n,
            locale,
        }
    }
}

/// The value of a prop as the component's own struct (its type written in the component).
pub fn convert<T: serde::Serialize + ?Sized, U: serde::de::DeserializeOwned>(v: &T) -> U {
    let j = serde_json::to_value(v).expect("a value that cannot be JSON");
    serde_json::from_value(j).unwrap_or_else(|e| {
        panic!("the value given does not match the type of the component's props: {e}")
    })
}

/// The whole HTML of a page: the head, the rendered body in one region, the data, the client's start.
pub fn page(shell: &Shell, view: &View, status: u16, props: PageProps, body: &str) -> Reply {
    let PageProps {
        mut json,
        title,
        meta,
        pending,
        i18n,
        locale,
    } = props;
    if let Some(i) = i18n {
        // The page's locale and its messages, for the browser's t().
        json.pop();
        json += ",\"i18n\":";
        json += &i;
        json.push('}');
    }
    let p = view.prepared(shell);
    let mut h = String::with_capacity(
        body.len() + json.len() + p.early.len() + p.tail.len() + p.css.len() + 512,
    );
    h += "<!doctype html><html";
    if let Some(l) = &locale {
        h += &format!(" lang=\"{}\"", escape_attr(l));
    }
    h += "><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>";
    rt::push_escaped(&mut h, title.as_deref().unwrap_or(shell.title), false);
    h += "</title>";
    for (k, v) in &meta {
        if k == "\0head" {
            // links(), JSON-LD, scripts(): written by Props::finish.
            h += v;
            continue;
        }
        h += &format!(
            "<meta {}=\"{}\" content=\"{}\" data-wf>",
            meta_attr(k),
            escape_attr(k),
            escape_attr(v)
        );
    }
    h += &p.early;
    h += &p.css;
    h += "</head><body><div id=\"wf-app\"><!--[-->";
    h += body;
    h += "<!--]--><script type=\"application/json\" id=\"wf-data\">";
    push_script_json(&mut h, &json);
    h += "</script>";
    h += &p.tail;
    let stream = if pending.is_empty() {
        h += END;
        None
    } else {
        // `{#await}` showed these as pending: each value follows as a script when it settles.
        Some(settle(
            pending,
            |id, r| match r {
                Ok(v) => format!(
                    "<script>__wf.s({id}, true, {})</script>",
                    script_json(&v.to_string())
                ),
                Err(m) => format!(
                    "<script>__wf.s({id}, false, {})</script>",
                    script_json(&serde_json::json!({ "message": m }).to_string())
                ),
            },
            END,
        ))
    };
    let mut r = Reply::html(status, h);
    r.stream = stream;
    if let Some(v) = &p.link {
        r.headers.push((header::LINK, v.clone()));
    }
    r
}

/// An error page with only the error component (its layouts could not load): the client starts it alone.
const END: &str = "</body></html>";

/// The values in the order they settle, each written by `line`, then `end`.
fn settle(
    pending: Vec<Settled>,
    line: impl Fn(usize, std::result::Result<serde_json::Value, String>) -> String + Send + 'static,
    end: &'static str,
) -> futures_util::stream::BoxStream<'static, Bytes> {
    use futures_util::StreamExt;
    let all: futures_util::stream::FuturesUnordered<Settled> = pending.into_iter().collect();
    Box::pin(
        all.map(move |(id, r)| Bytes::from(line(id, r)))
            .chain(futures_util::stream::once(async move {
                Bytes::from_static(end.as_bytes())
            })),
    )
}

/// The page's props for the client's router: JSON, or (with streamed values) the props first,
/// then one line per value as it settles (NDJSON).
pub fn data_reply(status: u16, props: PageProps) -> Reply {
    if props.pending.is_empty() {
        return Reply::json(status, props.json);
    }
    let mut r = Reply::new(status, "application/x-ndjson", props.json + "\n");
    r.stream = Some(settle(
        props.pending,
        |id, r| {
            let line = match r {
                Ok(v) => serde_json::json!({ "p": id, "ok": true, "v": v }),
                Err(m) => serde_json::json!({ "p": id, "ok": false, "v": { "message": m } }),
            };
            line.to_string() + "\n"
        },
        "",
    ));
    r
}

pub fn bare_page(shell: &Shell, view: &View, status: u16, props: PageProps, body: &str) -> Reply {
    let alone = View::new(
        &view.client[view.client.len().saturating_sub(1)..],
        view.preload,
        None,
    );
    page(shell, &alone, status, props, body)
}

/// What happened in a page's handler: the page, or the error page / redirect.
pub type ErrorView = for<'c> fn(&'c mut Ctx, u16, String) -> BoxFuture<'c, Reply>;

/// A redirect, an endpoint's error (`{ "message" }`), or the error page.
pub async fn caught(ctx: &mut Ctx, e: Error, page: bool, view: Option<ErrorView>) -> Reply {
    let (status, message) = match e {
        Error::Redirect { status, location } => {
            if ctx.wants_data() {
                return Reply::json(200, serde_json::json!({ "redirect": location }).to_string());
            }
            let status = if ctx.method == Method::POST && page && status != 307 && status != 308 {
                303
            } else {
                status
            };
            return Reply::empty(status).header(header::LOCATION, &location);
        }
        Error::Http { status, message } => (status, message),
        Error::Invalid { place, issues } if !page => {
            let body = serde_json::json!({ "error": "invalid", "where": place, "issues": issues });
            return Reply::json(400, body.to_string());
        }
        Error::Invalid { issues, .. } => (
            400,
            issues
                .first()
                .map(|i| i.message.clone())
                .unwrap_or_else(|| reason(400).into()),
        ),
        Error::Fail { status, json } => (status, json),
        Error::Other(e) => {
            eprintln!("{e}");
            (500, reason(500).to_string())
        }
    };
    if !page {
        return Reply::json(
            status,
            serde_json::json!({ "message": message }).to_string(),
        );
    }
    match view {
        Some(v) => v(ctx, status, message).await,
        None if ctx.wants_data() => Reply::json(
            status,
            format!("{{\"error\":{}}}", error_json(status, &message)),
        ),
        None => Reply::text(status, message),
    }
}

/// The action a form post names: `?/login` → `login`, else `default`.
pub fn action_name(ctx: &Ctx) -> String {
    for (k, _) in form_urlencoded::parse(ctx.query.as_bytes()) {
        if let Some(n) = k.strip_prefix('/') {
            return n.to_string();
        }
    }
    "default".into()
}

/// What an action returned, as JSON (`()` and `None` are `null`: no `form`).
pub fn to_json<T: serde::Serialize + ?Sized>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| Error::Other(Box::new(e)))
}

/// An action's outcome for the page: (form JSON, status, failed). `fail(…)` and input that
/// does not fit (`{ invalid, issues, errors, values }`, 400) are shown on the page; other errors go on.
pub fn action_result(ctx: &Ctx, r: Result<String>) -> Result<(String, u16, bool)> {
    match r {
        Ok(j) => {
            // The page's data changed: what was kept of it goes.
            cache::invalidate(Some(ctx.path()));
            Ok((j, 200, false))
        }
        Err(Error::Fail { status, json }) => Ok((json, status, true)),
        Err(Error::Invalid { issues, .. }) => {
            let mut errors = serde_json::Map::new();
            for i in &issues {
                errors
                    .entry(i.path.clone())
                    .or_insert_with(|| serde_json::Value::String(i.message.clone()));
            }
            let mut values = serde_json::Map::new();
            for (k, v) in ctx.form_pairs() {
                values.entry(k).or_insert(serde_json::Value::String(v));
            }
            let body = serde_json::json!({ "invalid": true, "issues": issues, "errors": errors, "values": values });
            Ok((body.to_string(), 400, true))
        }
        Err(e) => Err(e),
    }
}

/// The JSON of `{ status, message }` (an error page's `error`).
pub fn error_json(status: u16, message: &str) -> String {
    format!(
        "{{\"status\":{status},\"message\":{}}}",
        serde_json::to_string(message).unwrap()
    )
}

/// The route's parameters as a JSON object (a component's `params`).
pub fn params_json(ctx: &Ctx) -> serde_json::Value {
    serde_json::Value::Object(
        ctx.params
            .iter()
            .map(|(k, v)| (k.to_string(), serde_json::Value::String(v.clone())))
            .collect(),
    )
}

// ------------------------------------------------------------------ the app

/// A route's handler: the page (its loads, then the render) or the endpoint.
pub type Handler = for<'c> fn(&'c mut Ctx) -> BoxFuture<'c, Reply>;

/// `handle` of app/hooks.rs or a +middleware.rs, as wingfold_build wraps it.
pub type Handle = for<'c> fn(&'c mut Ctx, Next) -> BoxFuture<'c, Result<Reply>>;

/// What comes after a hook or middleware: `let r = next.run(ctx).await;`.
pub struct Next {
    chain: &'static [Handle],
    /// The files of `chain` (app/hooks.rs, …/+middleware.rs), for the timeline.
    names: &'static [&'static str],
    end: Handler,
    /// For an error a hook returns: a page route (its error page) or an endpoint (JSON).
    page: bool,
    error: Option<ErrorView>,
}

impl Next {
    pub fn run(self, ctx: &mut Ctx) -> BoxFuture<'_, Reply> {
        Box::pin(async move {
            match self.chain.split_first() {
                None => (self.end)(ctx).await,
                Some((h, rest)) => {
                    let (name, names) = match self.names.split_first() {
                        Some((n, r)) => (Some(*n), r),
                        None => (None, self.names),
                    };
                    let next = Next {
                        chain: rest,
                        names,
                        ..self
                    };
                    let start = ctx.mark();
                    let r = match h(ctx, next).await {
                        Ok(r) => r,
                        Err(e) => caught(ctx, e, self.page, self.error).await,
                    };
                    if let Some(n) = name {
                        let key = if n == "app/hooks.rs" {
                            "hooks".to_string()
                        } else {
                            format!(
                                "middleware-{}",
                                n.trim_start_matches("app/routes/")
                                    .trim_end_matches("+middleware.rs")
                                    .trim_end_matches('/')
                                    .replace('/', "-")
                            )
                        };
                        ctx.span(start, key.trim_end_matches('-'), n);
                    }
                    r
                }
            }
        })
    }
}

/// `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy` (as the
/// TypeScript `securityHeaders()`): `wingfold_server::security_headers(ctx, next).await` in a hook.
pub async fn security_headers(ctx: &mut Ctx, next: Next) -> Result<Reply> {
    let mut r = next.run(ctx).await;
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "SAMEORIGIN"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
    ] {
        if r.get_header(k).is_none() {
            r.set_header(k, v);
        }
    }
    Ok(r)
}

/// The parameters of one path: name, value.
pub type PathParams = Vec<(String, String)>;

pub struct Route {
    /// `/users/:id`
    pub path: &'static str,
    pub handler: Handler,
    /// app/hooks.rs's `handle`, then each +middleware.rs from routes/ down to the route's folder.
    pub around: &'static [Handle],
    /// Their files (`app/hooks.rs`, `app/routes/admin/+middleware.rs`), for the `wingfold kit dev` timeline.
    pub around_names: &'static [&'static str],
    /// A page (an error from `around` shows its error page) or an endpoint.
    pub page: bool,
    pub error: Option<ErrorView>,
    /// `pub const CACHE` of the page or its nearest layout.
    pub cache: Option<Cache>,
    /// `pub const PRERENDER: bool = true`: the parameters of each page to render at start
    /// (`entries()`, or the one page of a path without parameters).
    pub prerender: Option<fn() -> Vec<PathParams>>,
    /// `+socket.rs`: a WebSocket at this path (its handler runs before accepting: hooks, middleware).
    pub socket: Option<&'static socket::Handlers>,
}

/// A file of the build: `/_wf/…` (client files) or app/static.
pub struct File {
    pub path: &'static str,
    pub body: &'static [u8],
    pub br: Option<&'static [u8]>,
    pub gz: Option<&'static [u8]>,
}

/// What `wingfold_build` generates: `wingfold_server::serve(app())`.
pub struct App {
    pub routes: &'static [Route],
    pub not_found: Option<ErrorView>,
    /// app/hooks.rs's `handle`: around every request but files (also when no route matches).
    pub hooks: &'static [Handle],
    pub files: &'static [File],
    /// app/wf.json "csrf": `false` turns the check off; `allow`: origins that may post too.
    pub csrf: bool,
    pub csrf_allow: &'static [&'static str],
    /// app/wf.json "i18n".
    pub i18n: Option<&'static i18n::I18n>,
    /// app/wf.json "openapi".
    pub openapi: Option<OpenApi>,
    /// Built by `wingfold kit dev`: requests are recorded (the timeline, trace.rs).
    pub dev: bool,
    /// app/commands.
    pub commands: &'static [command::Entry],
    /// app/wf.json "timezone": what the commands' schedules are in.
    pub timezone: &'static str,
}

/// The OpenAPI document of the endpoints (made by wingfold_build), and where it is served.
pub struct OpenApi {
    pub path: &'static str,
    pub json: &'static str,
    /// Swagger UI's page.
    pub docs: Option<&'static str>,
    pub title: &'static str,
}

struct Matcher {
    fixed: HashMap<&'static str, usize>,
    by_len: HashMap<usize, Vec<(usize, Vec<&'static str>)>>,
}

impl Matcher {
    fn new(routes: &[Route]) -> Matcher {
        let mut fixed = HashMap::new();
        let mut by_len: HashMap<usize, Vec<(usize, Vec<&'static str>)>> = HashMap::new();
        for (i, r) in routes.iter().enumerate() {
            if r.path.contains(':') {
                let segs: Vec<&'static str> = r.path.split('/').collect();
                by_len.entry(segs.len()).or_default().push((i, segs));
            } else {
                fixed.insert(r.path, i);
            }
        }
        // More fixed segments first: /users/new before /users/:id.
        for v in by_len.values_mut() {
            v.sort_by_key(|(_, segs)| {
                std::cmp::Reverse(segs.iter().filter(|s| !s.starts_with(':')).count())
            });
        }
        Matcher { fixed, by_len }
    }
    fn find(&self, path: &str) -> Option<(usize, Vec<(&'static str, String)>)> {
        let path = if path.len() > 1 {
            path.strip_suffix('/').unwrap_or(path)
        } else {
            path
        };
        if let Some(i) = self.fixed.get(path) {
            return Some((*i, Vec::new()));
        }
        let p: Vec<&str> = path.split('/').collect();
        'routes: for (i, segs) in self.by_len.get(&p.len())? {
            let mut params = Vec::new();
            for (j, s) in segs.iter().enumerate().skip(1) {
                match s.strip_prefix(':') {
                    Some(name) => {
                        if p[j].is_empty() {
                            continue 'routes;
                        }
                        params.push((
                            name,
                            percent_decode(p[j]).unwrap_or_else(|| p[j].to_string()),
                        ));
                    }
                    None if *s == p[j] => {}
                    None => continue 'routes,
                }
            }
            return Some((*i, params));
        }
        None
    }
}

struct Served {
    body: Bytes,
    br: Option<Bytes>,
    gz: Option<Bytes>,
    content_type: &'static str,
    immutable: bool,
}

struct State {
    app: App,
    matcher: Matcher,
    files: HashMap<&'static str, Served>,
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" | "map" => JSON,
        "html" => HTML,
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "txt" => TEXT,
        "xml" => "application/xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// `name.0123456789.js`: a new build means new names, so these never change.
fn is_hashed(path: &str) -> bool {
    let Some((stem, ext)) = path.rsplit_once('.') else {
        return false;
    };
    let Some((_, hash)) = stem.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "js" | "wasm" | "css" | "webp" | "avif")
        && hash.len() == 10
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

const IMMUTABLE: &str = "public, max-age=31536000, immutable";

fn file_reply(f: &Served, accept: &str) -> Response<Body> {
    let mut b = Response::builder()
        .status(200)
        .header(header::CONTENT_TYPE, f.content_type);
    if f.immutable {
        b = b.header(header::CACHE_CONTROL, IMMUTABLE);
    }
    let mut body = f.body.clone();
    if f.br.is_some() || f.gz.is_some() {
        b = b.header(header::VARY, "accept-encoding");
        if let (Some(br), true) = (&f.br, accept.contains("br")) {
            body = br.clone();
            b = b.header(header::CONTENT_ENCODING, "br");
        } else if let (Some(gz), true) = (&f.gz, accept.contains("gzip")) {
            body = gz.clone();
            b = b.header(header::CONTENT_ENCODING, "gzip");
        }
    }
    b.body(Body::from(body)).unwrap()
}

/// The files `path` may be served from: `/about` → `/about`, `/about.html`, `/about/index.html`.
fn file_paths(path: &str) -> Vec<String> {
    let Some(rel) = percent_decode(path) else {
        return Vec::new();
    };
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return vec!["/index.html".into()];
    }
    let segs: Vec<&str> = rel.trim_end_matches('/').split('/').collect();
    if segs
        .iter()
        .any(|s| s.is_empty() || s.starts_with('.') || s.contains('\\'))
        || matches!(segs[0], "_wf" | "_headers" | "_redirects")
    {
        return Vec::new();
    }
    let r = segs.join("/");
    if rel.ends_with('/') {
        vec![format!("/{r}/index.html")]
    } else {
        vec![
            format!("/{r}"),
            format!("/{r}.html"),
            format!("/{r}/index.html"),
        ]
    }
}

/// A form post (or a `text/plain` body) another site's page could send, from another origin.
fn cross_site(ctx: &Ctx, allow: &[&str]) -> bool {
    if matches!(ctx.method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    let t = ctx
        .header("content-type")
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !t.is_empty()
        && !matches!(
            t.as_str(),
            "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
        )
    {
        return false;
    }
    if ctx.header("sec-fetch-site") == Some("same-origin") {
        return false;
    }
    let Some(from) = ctx.header("origin") else {
        return true;
    };
    let host = ctx.header("host").unwrap_or("");
    !((!host.is_empty() && (from == format!("https://{host}") || from == format!("http://{host}")))
        || allow.contains(&from))
}

impl State {
    fn new(app: App) -> State {
        let matcher = Matcher::new(app.routes);
        let mut files = HashMap::new();
        for f in app.files {
            files.insert(
                f.path,
                Served {
                    body: Bytes::from_static(f.body),
                    br: f.br.map(Bytes::from_static),
                    gz: f.gz.map(Bytes::from_static),
                    content_type: content_type(f.path),
                    immutable: f.path.starts_with("/_wf/") && is_hashed(f.path),
                },
            );
        }
        State {
            app,
            matcher,
            files,
        }
    }

    async fn handle(&self, req: Request<Body>) -> Response<Body> {
        let (mut parts, body) = req.into_parts();
        let mut path = parts.uri.path().to_string();
        // A prerendered page's data, as a static host would have it: `/a/b/__data.json`.
        if let Some(p) = path.strip_suffix("/__data.json") {
            path = if p.is_empty() {
                "/".into()
            } else {
                p.to_string()
            };
            parts
                .headers
                .insert("x-wf-data", HeaderValue::from_static("1"));
        }
        let query = parts.uri.query().unwrap_or("").to_string();
        let accept = parts
            .headers
            .get(header::ACCEPT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        // A locale's prefix (`/en/about`): the route of `/about`, in that locale.
        let locale = self.app.i18n.map(|i| i.locale_of(&path).to_string());
        if let Some(o) = self
            .app
            .openapi
            .as_ref()
            .filter(|_| matches!(parts.method, Method::GET | Method::HEAD))
        {
            if path == o.path {
                let r = Reply::new(
                    200,
                    "application/json; charset=utf-8",
                    Bytes::from_static(o.json.as_bytes()),
                )
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
                return respond(
                    Ctx::new(Method::GET, "", "", HeaderMap::new(), Bytes::new()),
                    r,
                );
            }
            if o.docs == Some(path.as_str()) {
                let ui = "https://cdn.jsdelivr.net/npm/swagger-ui-dist@5";
                let html = format!(
                    "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title><link rel=\"stylesheet\" href=\"{ui}/swagger-ui.css\"></head><body><div id=\"swagger-ui\"></div><script src=\"{ui}/swagger-ui-bundle.js\"></script><script>SwaggerUIBundle({{ url: {}, dom_id: \"#swagger-ui\" }});</script></body></html>",
                    escape_html(o.title),
                    script_json(&serde_json::to_string(o.path).unwrap())
                );
                return respond(
                    Ctx::new(Method::GET, "", "", HeaderMap::new(), Bytes::new()),
                    Reply::html(200, html),
                );
            }
        }
        // `wingfold kit dev`: the server's timeline, for the debug panel (trace.rs).
        if self.app.dev && path == "/__wf_dev/timeline" {
            let since = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("since="))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            return respond(
                Ctx::new(Method::GET, "", "", HeaderMap::new(), Bytes::new()),
                Reply::new(200, JSON, trace::timeline_json(since)),
            );
        }
        let found = match self.app.i18n {
            Some(i) => self.matcher.find(i.strip(&path)),
            None => self.matcher.find(&path),
        };
        let get = matches!(parts.method, Method::GET | Method::HEAD);
        if found.is_none() && get {
            if path.starts_with("/_wf/") {
                return match self.files.get(path.as_str()) {
                    Some(f) => file_reply(f, &accept),
                    None => plain(404, "Not Found"),
                };
            }
            for p in file_paths(&path) {
                if let Some(f) = self.files.get(p.as_str()) {
                    return file_reply(f, &accept);
                }
            }
        }
        // A WebSocket: the Origin check, then hooks and middleware (they may refuse it), then accepted.
        if let Some((i, params)) = found
            .as_ref()
            .filter(|(i, _)| self.app.routes[*i].socket.is_some())
        {
            use axum::extract::FromRequestParts;
            let r = &self.app.routes[*i];
            let up = axum::extract::ws::WebSocketUpgrade::from_request_parts(&mut parts, &()).await;
            let Ok(up) = up else {
                return plain(426, "Upgrade Required: WebSocket");
            };
            let origin = parts
                .headers
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
                .map(String::from);
            let host = parts
                .headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            if let Some(o) = origin {
                if self.app.csrf
                    && o != format!("https://{host}")
                    && o != format!("http://{host}")
                    && !self.app.csrf_allow.contains(&o.as_str())
                {
                    return plain(403, "Forbidden: WebSocket from another site");
                }
            }
            let mut ctx = Ctx::new(
                parts.method.clone(),
                path,
                query,
                parts.headers.clone(),
                Bytes::new(),
            );
            ctx.params = params.clone();
            ctx.i18n = self.app.i18n;
            ctx.locale = locale;
            let reply = run_route(r, &mut ctx).await;
            if reply.status != 101 {
                return respond(ctx, reply);
            }
            let h = r.socket.unwrap();
            return up
                .on_upgrade(move |ws| socket::run(ws, ctx, h))
                .into_response();
        }
        let body = if get {
            Bytes::new()
        } else {
            match axum::body::to_bytes(body, 16 * 1024 * 1024).await {
                Ok(b) => b,
                Err(_) => return plain(413, "Payload Too Large"),
            }
        };
        let mut ctx = Ctx::new(parts.method, path, query, parts.headers, body);
        ctx.i18n = self.app.i18n;
        ctx.locale = locale;
        if self.app.csrf && cross_site(&ctx, self.app.csrf_allow) {
            return plain(403, "Forbidden: cross-site form post");
        }
        let reply = match found {
            Some((i, params)) => {
                ctx.params = params;
                let r = &self.app.routes[i];
                // `wingfold kit dev`: the request's timeline (trace.rs).
                if self.app.dev {
                    let kind = if !r.page {
                        "api"
                    } else if ctx.method() == "POST" {
                        "action"
                    } else if ctx.wants_data() {
                        "data"
                    } else {
                        "page"
                    };
                    ctx.trace = Some(trace::begin(ctx.method(), &ctx.path, &ctx.query, kind));
                }
                let cache = r
                    .cache
                    .or(r.prerender.map(|_| Cache::FOREVER))
                    .filter(|_| get);
                match cache {
                    None => run_route(r, &mut ctx).await,
                    Some(c) => {
                        let key = cache::key_of(&ctx, &c);
                        match cache::lookup(&key, &ctx, &c) {
                            cache::Hit::Fresh(hit) => hit,
                            cache::Hit::Stale(hit, refresh) => {
                                if refresh {
                                    // Rendered again for the next requests (with this request's headers).
                                    let route: &'static Route = &self.app.routes[i];
                                    let mut again = Ctx::new(
                                        ctx.method.clone(),
                                        ctx.path.clone(),
                                        ctx.query.clone(),
                                        ctx.headers.clone(),
                                        Bytes::new(),
                                    );
                                    again.params = ctx.params.clone();
                                    again.i18n = ctx.i18n;
                                    again.locale = ctx.locale.clone();
                                    tokio::spawn(async move {
                                        let r = run_route(route, &mut again).await;
                                        let r = cache::keep(key.clone(), &again, &c, r);
                                        if let Some(mut s) = r.stream {
                                            use futures_util::StreamExt;
                                            while s.next().await.is_some() {}
                                        } else if r.status != 200 {
                                            cache::forget(&key);
                                        }
                                    });
                                }
                                hit
                            }
                            cache::Hit::Miss => {
                                if let Some(t) = &ctx.trace {
                                    t.lock().unwrap().cache = Some("miss".into());
                                }
                                let rep = run_route(r, &mut ctx).await;
                                cache::keep(key, &ctx, &c, rep)
                            }
                        }
                    }
                }
            }
            None if !self.app.hooks.is_empty() => {
                Next {
                    chain: self.app.hooks,
                    names: &["app/hooks.rs"],
                    end: not_found_view(self.app.not_found),
                    page: true,
                    error: self.app.not_found,
                }
                .run(&mut ctx)
                .await
            }
            None => match self.app.not_found {
                Some(v) => v(&mut ctx, 404, "Not Found".into()).await,
                None => Reply::text(404, "Not Found"),
            },
        };
        let reply = match ctx.trace.take() {
            Some(t) => trace::end(t, reply),
            None => reply,
        };
        respond(ctx, reply)
    }
}

/// A route's handler inside its hooks and middleware.
async fn run_route(r: &'static Route, ctx: &mut Ctx) -> Reply {
    if r.around.is_empty() {
        (r.handler)(ctx).await
    } else {
        Next {
            chain: r.around,
            names: r.around_names,
            end: r.handler,
            page: r.page,
            error: r.error,
        }
        .run(ctx)
        .await
    }
}

/// The 404 page as a route's handler (for hooks.rs around a path no route matches).
fn not_found_view(v: Option<ErrorView>) -> Handler {
    fn with_page<'c>(ctx: &'c mut Ctx) -> BoxFuture<'c, Reply> {
        Box::pin(async move {
            match NOT_FOUND.get().copied().flatten() {
                Some(v) => v(ctx, 404, "Not Found".into()).await,
                None => Reply::text(404, "Not Found"),
            }
        })
    }
    let _ = NOT_FOUND.set(v);
    with_page
}

static NOT_FOUND: OnceLock<Option<ErrorView>> = OnceLock::new();

fn plain(status: u16, body: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, TEXT)
        .body(Body::from(body))
        .unwrap()
}

/// The reply with the headers and cookies the handlers set.
fn respond(ctx: Ctx, r: Reply) -> Response<Body> {
    let body = match r.stream {
        None => Body::from(r.body),
        Some(rest) => {
            use futures_util::StreamExt;
            let first = futures_util::stream::once(async move { r.body });
            Body::from_stream(first.chain(rest).map(Ok::<Bytes, std::convert::Infallible>))
        }
    };
    let mut res = Response::new(body);
    *res.status_mut() = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let h = res.headers_mut();
    if !r.content_type.is_empty() {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(r.content_type),
        );
    }
    for (k, v) in ctx.out_headers {
        h.insert(k, v);
    }
    for (k, v) in r.headers {
        h.insert(k, v);
    }
    for c in ctx.out_cookies {
        if let Ok(v) = HeaderValue::try_from(c) {
            h.append(header::SET_COOKIE, v);
        }
    }
    res
}

impl State {
    /// One page, whole (its streamed values waited for): for prerendering.
    async fn render(&self, path: &str, data: bool) -> std::result::Result<Bytes, String> {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("localhost"));
        if data {
            headers.insert("x-wf-data", HeaderValue::from_static("1"));
        }
        let req = Request::builder()
            .uri(path)
            .method(Method::GET)
            .body(Body::empty())
            .map_err(|e| e.to_string())?;
        let (mut parts, body) = req.into_parts();
        parts.headers = headers;
        let res = self.handle(Request::from_parts(parts, body)).await;
        let status = res.status();
        if res.headers().contains_key(header::SET_COOKIE) {
            return Err(format!("{path}: a prerendered page cannot set cookies"));
        }
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .map_err(|e| e.to_string())?;
        if status != StatusCode::OK {
            return Err(format!(
                "{path}: {status} {}",
                String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
            ));
        }
        Ok(bytes)
    }

    /// The paths of the prerendered pages (`/users/:id` filled from `entries()`).
    fn prerendered_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in self.app.routes {
            let Some(entries) = r.prerender else { continue };
            for params in entries() {
                let mut p = r.path.to_string();
                for (k, v) in &params {
                    p = p.replace(&format!(":{k}"), &encode_uri_component(v));
                }
                if p.contains(':') {
                    eprintln!("{}: an item of entries() lacks parameters", r.path);
                    continue;
                }
                // app/wf.json "i18n": every other locale too (`/about` → `/ja/about`)
                let other: Vec<String> = match self.app.i18n {
                    Some(i) => i
                        .locales
                        .iter()
                        .filter(|l| **l != i.default)
                        .map(|l| {
                            if p == "/" {
                                format!("/{l}")
                            } else {
                                format!("/{l}{p}")
                            }
                        })
                        .collect(),
                    None => Vec::new(),
                };
                out.push(p);
                out.extend(other);
            }
        }
        out
    }

    /// Renders the prerendered pages (HTML and data) so that they are served from memory.
    async fn warm(&self) {
        for p in self.prerendered_paths() {
            for data in [false, true] {
                if let Err(e) = self.render(&p, data).await {
                    eprintln!("prerendering: {e}");
                }
            }
        }
    }
}

/// `<app> --prerender <dir>`: the prerendered pages (`index.html`, `about.html`, `about/__data.json`)
/// and the client files, for a static host.
pub async fn export(app: App, dir: &std::path::Path) -> std::io::Result<Vec<String>> {
    let state = State::new(app);
    let mut written = Vec::new();
    let write = |rel: &str, bytes: &[u8]| -> std::io::Result<()> {
        let p = dir.join(rel.trim_start_matches('/'));
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, bytes)
    };
    for f in state.app.files {
        write(f.path, f.body)?;
    }
    for path in state.prerendered_paths() {
        let rel = percent_decode(&path).unwrap_or_else(|| path.clone());
        let rel = rel.trim_start_matches('/');
        let html = state
            .render(&path, false)
            .await
            .map_err(std::io::Error::other)?;
        let data = state
            .render(&path, true)
            .await
            .map_err(std::io::Error::other)?;
        write(
            &if rel.is_empty() {
                "index.html".to_string()
            } else {
                format!("{rel}.html")
            },
            &html,
        )?;
        write(
            &if rel.is_empty() {
                "__data.json".to_string()
            } else {
                format!("{rel}/__data.json")
            },
            &data,
        )?;
        println!("{path}\t{}", html.len());
        written.push(path);
    }
    Ok(written)
}

/// The app as an axum `Router`: to serve yourself, or to mix with routes of your own.
/// The prerendered pages are rendered in the background as it starts.
pub fn router(app: App) -> axum::Router {
    let state = Arc::new(State::new(app));
    if state.app.routes.iter().any(|r| r.prerender.is_some()) {
        let s = state.clone();
        tokio::spawn(async move { s.warm().await });
    }
    axum::Router::new().fallback(move |req: Request<Body>| {
        let state = state.clone();
        async move { state.handle(req).await }
    })
}

/// Serves the app on `PORT` (3000 by default) until Ctrl-C.
/// Started as `my-app run <command>` or `my-app cron`: a command, or the scheduled ones, instead (command.rs).
/// `--prerender <dir>`: writes the prerendered pages and the client files there instead.
/// `WF_RUNTIME=per-core`: one single-threaded runtime per core (`WF_THREADS` of them,
/// the number of cores by default), each accepting its own connections. More requests per
/// second, but a busy thread is not helped by the others (a longer tail latency).
pub async fn serve(app: App) -> std::io::Result<()> {
    command(&app).await;
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--prerender") {
        let dir = args.get(i + 1).map(String::as_str).unwrap_or("dist");
        export(app, std::path::Path::new(dir)).await?;
        return Ok(());
    }
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    match std::env::var("WF_RUNTIME").as_deref() {
        Err(_) | Ok("") | Ok("multi-thread") => {}
        Ok("per-core") => {
            let threads = match std::env::var("WF_THREADS") {
                Ok(n) => n.parse::<usize>().ok().filter(|&n| n > 0).ok_or_else(|| {
                    std::io::Error::other(format!(
                        "WF_THREADS={n}: a number of threads (1 or more)"
                    ))
                })?,
                Err(_) => std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1),
            };
            return per_core::serve(router(app), port, threads).await;
        }
        Ok(other) => {
            return Err(std::io::Error::other(format!(
                "WF_RUNTIME={other}: per-core or multi-thread (the default)"
            )))
        }
    }
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    println!("http://localhost:{}", listener.local_addr()?.port());
    axum::serve(listener, router(app))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

/// `WF_RUNTIME=per-core`: thread-per-core serving.
mod per_core {
    use std::io;
    use tokio::sync::{oneshot, watch};

    /// One listening socket per thread. With SO_REUSEPORT (Unix) the kernel spreads new
    /// connections over them; elsewhere the threads accept from one shared socket.
    #[cfg(unix)]
    fn listen(
        port: u16,
        _shared: Option<std::net::TcpListener>,
    ) -> io::Result<tokio::net::TcpListener> {
        let s = tokio::net::TcpSocket::new_v4()?;
        s.set_reuseaddr(true)?;
        s.set_reuseport(true)?;
        s.bind(std::net::SocketAddr::from(([0, 0, 0, 0], port)))?;
        s.listen(1024)
    }
    #[cfg(not(unix))]
    fn listen(
        _port: u16,
        shared: Option<std::net::TcpListener>,
    ) -> io::Result<tokio::net::TcpListener> {
        tokio::net::TcpListener::from_std(shared.expect("a shared socket"))
    }

    /// Serves `router` on `threads` threads until Ctrl-C (or until one of them fails).
    /// The router (and the app's state) is shared; this runtime keeps the prerender warm-up
    /// `router()` started, and waits for the signal.
    pub async fn serve(router: axum::Router, port: u16, threads: usize) -> io::Result<()> {
        #[cfg(not(unix))]
        let shared = {
            let l = std::net::TcpListener::bind(("0.0.0.0", port))?;
            l.set_nonblocking(true)?;
            Some(l)
        };
        #[cfg(unix)]
        let shared: Option<std::net::TcpListener> = None;
        let (stop_tx, stop_rx) = watch::channel(false);
        let mut port = port;
        let mut done = Vec::with_capacity(threads);
        for i in 0..threads {
            let (ready_tx, ready_rx) = oneshot::channel::<io::Result<u16>>();
            let (done_tx, done_rx) = oneshot::channel::<io::Result<()>>();
            let router = router.clone();
            let mut stop = stop_rx.clone();
            let own = match &shared {
                Some(l) => Some(l.try_clone()?),
                None => None,
            };
            std::thread::Builder::new()
                .name(format!("wingfold-{i}"))
                .spawn(move || {
                    let rt = match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    let r = rt.block_on(async move {
                        let l = match listen(port, own) {
                            Ok(l) => l,
                            Err(e) => {
                                let _ = ready_tx.send(Err(e));
                                return Ok(());
                            }
                        };
                        let _ = ready_tx.send(l.local_addr().map(|a| a.port()));
                        axum::serve(l, router)
                            .with_graceful_shutdown(async move {
                                let _ = stop.wait_for(|s| *s).await;
                            })
                            .await
                    });
                    let _ = done_tx.send(r);
                })?;
            // The first thread's port (PORT=0 picks one) is the one the others bind.
            port = ready_rx
                .await
                .map_err(|_| io::Error::other("a server thread stopped while starting"))??;
            done.push(done_rx);
        }
        println!("http://localhost:{port}");
        let mut first = futures_util::future::select_all(done);
        let (result, rest) = tokio::select! {
            _ = tokio::signal::ctrl_c() => (Ok(()), None),
            (r, _, rest) = &mut first => (r.unwrap_or_else(|_| Err(io::Error::other("a server thread panicked"))), Some(rest)),
        };
        let _ = stop_tx.send(true);
        let rest = match rest {
            Some(rest) => rest,
            None => first.into_inner(),
        };
        for r in futures_util::future::join_all(rest).await {
            if let Ok(Err(e)) = r {
                if result.is_ok() {
                    return Err(e);
                }
            }
        }
        result
    }
}

/// `wingfold_server::include_app!()` in src/main.rs: the code `wingfold_build` wrote (`app()` and the route modules).
#[macro_export]
macro_rules! include_app {
    () => {
        include!(concat!(env!("OUT_DIR"), "/wf_app.rs"));
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_routes() {
        fn h<'c>(_: &'c mut Ctx) -> BoxFuture<'c, Reply> {
            Box::pin(async { Reply::empty(204) })
        }
        let routes = [
            Route {
                path: "/",
                handler: h,
                around: &[],
                around_names: &[],
                page: true,
                error: None,
                cache: None,
                prerender: None,
                socket: None,
            },
            Route {
                path: "/users/:id",
                handler: h,
                around: &[],
                around_names: &[],
                page: true,
                error: None,
                cache: None,
                prerender: None,
                socket: None,
            },
            Route {
                path: "/users/new",
                handler: h,
                around: &[],
                around_names: &[],
                page: true,
                error: None,
                cache: None,
                prerender: None,
                socket: None,
            },
        ];
        let m = Matcher::new(&routes);
        assert_eq!(m.find("/").unwrap().0, 0);
        assert_eq!(m.find("/users/new").unwrap().0, 2);
        assert_eq!(m.find("/users/new/").unwrap().0, 2);
        let (i, p) = m.find("/users/%E3%81%82").unwrap();
        assert_eq!((i, p[0].1.as_str()), (1, "あ"));
        assert!(m.find("/users/").is_none());
        assert!(m.find("/nope").is_none());
    }

    #[test]
    fn files_and_hashes() {
        assert!(is_hashed("/_wf/app/routes/+page.0123456789.js"));
        assert!(!is_hashed("/_wf/app/routes/+page.js"));
        assert_eq!(
            file_paths("/about"),
            ["/about", "/about.html", "/about/index.html"]
        );
        assert!(file_paths("/../x").is_empty());
        assert!(file_paths("/_wf/x").is_empty());
    }

    #[test]
    fn cookies_as_js_writes_them() {
        let c = serialize_cookie("a", "x y", &CookieOptions::default(), true);
        assert_eq!(c, "a=x%20y; Path=/; HttpOnly; SameSite=Lax");
        assert_eq!(parse_cookies("a=1; b=\"x%20y\"; a=2")["b"], "x y");
    }
}
