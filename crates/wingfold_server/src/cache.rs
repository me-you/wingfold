//! Page cache: a page rendered once is served again from memory for a while
//! (as the TypeScript server's `export const cache`).
//!
//! ```ignore
//! // +page.rs (or +layout.rs: every page under it)
//! pub const CACHE: Cache = Cache::seconds(60);
//! pub const CACHE: Cache = Cache { max_age: 60, stale_while_revalidate: 600, vary: &["accept-language"] };
//! ```
//!
//! - Fresh (younger than `max_age`): served as it is, without `load` or rendering.
//! - Stale (within `stale_while_revalidate` after that): served as it is, and
//!   rendered again in the background for the next requests.
//! - Only GET / HEAD (the HTML and the data for in-app navigation, each by path
//!   and query), only 200, and never a visitor's own page: a response that sets
//!   cookies, or that read the cookies of a request that had some, is not kept.
//!   One that read them when there were none is kept for requests without cookies only.
//! - `Cache-Control: public, max-age=0, s-maxage=…` on what may be kept (a CDN keeps it too),
//!   not on pages that read cookies.
//! - `invalidate(Some(path))` drops pages; a form action that succeeds drops its own page.
//!
//! In the server process's memory, at most 1000 pages (the least recently used go first).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use axum::body::Bytes;
use axum::http::{header, HeaderName, HeaderValue};

use crate::{Ctx, Reply};

/// How long a page is kept (`pub const CACHE: Cache` in +page.rs / +layout.rs).
#[derive(Clone, Copy, Debug)]
pub struct Cache {
    /// Seconds it is served without rendering it again.
    pub max_age: u64,
    /// Seconds after that it is still served while being rendered again.
    pub stale_while_revalidate: u64,
    /// Request headers the page depends on (each value is kept apart).
    pub vary: &'static [&'static str],
}

impl Cache {
    pub const fn seconds(max_age: u64) -> Cache {
        Cache {
            max_age,
            stale_while_revalidate: 0,
            vary: &[],
        }
    }
    /// Kept until the server stops (prerendered pages).
    pub const FOREVER: Cache = Cache {
        max_age: u64::MAX / 4,
        stale_while_revalidate: 0,
        vary: &[],
    };
    fn control(&self) -> String {
        let mut c = format!(
            "public, max-age=0, s-maxage={}",
            self.max_age.min(31_536_000)
        );
        if self.stale_while_revalidate > 0 {
            c += &format!(", stale-while-revalidate={}", self.stale_while_revalidate);
        }
        c
    }
}

#[derive(Clone)]
pub(crate) struct Stored {
    status: u16,
    content_type: &'static str,
    body: Bytes,
    headers: Vec<(HeaderName, HeaderValue)>,
}

impl Stored {
    /// The reply, with `age` and `x-wf-cache` after the stored headers.
    fn reply(&self, age: u64, state: &'static str) -> Reply {
        let mut headers = Vec::with_capacity(self.headers.len() + 2);
        for (k, v) in &self.headers {
            if k != header::AGE && k.as_str() != "x-wf-cache" {
                headers.push((k.clone(), v.clone()));
            }
        }
        headers.push((header::AGE, HeaderValue::from(age)));
        headers.push((
            HeaderName::from_static("x-wf-cache"),
            HeaderValue::from_static(state),
        ));
        Reply {
            status: self.status,
            content_type: self.content_type,
            body: self.body.clone(),
            headers,
            stream: None,
        }
    }
}

struct Entry {
    path: String,
    stored: Arc<Stored>,
    at: Instant,
    /// When it was last served (for dropping the least recently used).
    used: AtomicU64,
    /// Made while reading cookies (there were none): only for requests without cookies.
    cookieless: bool,
    refreshing: AtomicBool,
}

const MAX: usize = 1000;

/// Looked up under a read lock (requests do not wait for each other), changed under a write lock.
#[derive(Default)]
struct Store {
    entries: HashMap<String, Entry>,
    clock: AtomicU64,
}

fn store() -> &'static RwLock<Store> {
    static S: std::sync::OnceLock<RwLock<Store>> = std::sync::OnceLock::new();
    S.get_or_init(RwLock::default)
}

/// Drops cached pages: one path (`Some("/todos")`), or all (`None`). Returns how many.
pub fn invalidate(path: Option<&str>) -> usize {
    let mut s = store().write().unwrap();
    let before = s.entries.len();
    s.entries.retain(|_, e| path.is_some_and(|p| e.path != p));
    before - s.entries.len()
}

pub(crate) fn key_of(ctx: &Ctx, c: &Cache) -> String {
    if ctx.query_string().is_empty() {
        // The same key as below, without parsing an empty query.
        let mut k = String::with_capacity(ctx.path().len() + 2 + c.vary.len() * 16);
        k.push(if ctx.wants_data() { 'D' } else { 'H' });
        k.push_str(ctx.path());
        k.push('?');
        for h in c.vary {
            k.push('\0');
            k += ctx.header(h).unwrap_or("");
        }
        return k;
    }
    let mut q: Vec<(String, String)> = form_urlencoded::parse(ctx.query_string().as_bytes())
        .into_owned()
        .collect();
    q.sort_by(|a, b| a.0.cmp(&b.0));
    let mut k = format!(
        "{}{}?{}",
        if ctx.wants_data() { "D" } else { "H" },
        ctx.path(),
        serde_urlencoded::to_string(&q).unwrap_or_default()
    );
    for h in c.vary {
        k.push('\0');
        k += ctx.header(h).unwrap_or("");
    }
    k
}

/// What `lookup` found.
pub(crate) enum Hit {
    Fresh(Reply),
    /// Stale: serve it, and render again (`true`: this request is the one to do it).
    Stale(Reply, bool),
    Miss,
}

pub(crate) fn lookup(key: &str, ctx: &Ctx, c: &Cache) -> Hit {
    let has_cookies = ctx.header("cookie").is_some();
    let s = store().read().unwrap();
    let clock = s.clock.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(e) = s.entries.get(key) else {
        return Hit::Miss;
    };
    if e.cookieless && has_cookies {
        return Hit::Miss;
    }
    let age = e.at.elapsed().as_secs();
    if age < c.max_age {
        e.used.store(clock, Ordering::Relaxed);
        let stored = e.stored.clone();
        drop(s);
        return Hit::Fresh(stored.reply(age, "hit"));
    }
    if age < c.max_age.saturating_add(c.stale_while_revalidate) {
        e.used.store(clock, Ordering::Relaxed);
        let refresh = !e.refreshing.swap(true, Ordering::Relaxed);
        let stored = e.stored.clone();
        drop(s);
        return Hit::Stale(stored.reply(age, "stale"), refresh);
    }
    // Too old: dropped, unless another request has put a new one since.
    let at = e.at;
    drop(s);
    let mut s = store().write().unwrap();
    if s.entries.get(key).is_some_and(|e| e.at == at) {
        s.entries.remove(key);
    }
    Hit::Miss
}

fn put(key: String, path: String, stored: Stored, cookieless: bool) {
    let mut s = store().write().unwrap();
    let used = s.clock.fetch_add(1, Ordering::Relaxed) + 1;
    s.entries.insert(
        key,
        Entry {
            path,
            stored: Arc::new(stored),
            at: Instant::now(),
            used: AtomicU64::new(used),
            cookieless,
            refreshing: AtomicBool::new(false),
        },
    );
    if s.entries.len() > MAX {
        if let Some(oldest) = s
            .entries
            .iter()
            .min_by_key(|(_, e)| e.used.load(Ordering::Relaxed))
            .map(|(k, _)| k.clone())
        {
            s.entries.remove(&oldest);
        }
    }
}

pub(crate) fn forget(key: &str) {
    store().write().unwrap().entries.remove(key);
}

/// After rendering: kept (when it may be), with `Cache-Control` for a CDN.
pub(crate) fn keep(key: String, ctx: &Ctx, c: &Cache, mut r: Reply) -> Reply {
    let read = ctx.read_cookies;
    let keepable =
        r.status == 200 && ctx.out_cookies.is_empty() && !(read && ctx.header("cookie").is_some());
    if !keepable {
        return r;
    }
    if !read && r.get_header("cache-control").is_none() {
        r.set_header("cache-control", &c.control());
    }
    // The headers the handlers set go with what is kept.
    let mut headers = r.headers.clone();
    for (k, v) in &ctx.out_headers {
        if !headers.iter().any(|(x, _)| x == k) {
            headers.push((k.clone(), v.clone()));
        }
    }
    let path = ctx.path().to_string();
    match r.stream.take() {
        None => {
            put(
                key,
                path,
                Stored {
                    status: r.status,
                    content_type: r.content_type,
                    body: r.body.clone(),
                    headers,
                },
                read,
            );
        }
        Some(rest) => {
            // A streamed page: passed on as it comes, and kept whole once it has ended.
            use futures_util::StreamExt;
            let parts = Arc::new(Mutex::new(vec![r.body.clone()]));
            let (p2, ct, status) = (parts.clone(), r.content_type, r.status);
            let tail = futures_util::stream::once(async move {
                let body: Vec<u8> = p2
                    .lock()
                    .unwrap()
                    .iter()
                    .flat_map(|b| b.iter().copied())
                    .collect();
                put(
                    key,
                    path,
                    Stored {
                        status,
                        content_type: ct,
                        body: Bytes::from(body),
                        headers,
                    },
                    read,
                );
                Bytes::new()
            });
            r.stream = Some(Box::pin(
                rest.map(move |b| {
                    parts.lock().unwrap().push(b.clone());
                    b
                })
                .chain(tail),
            ));
        }
    }
    r
}

/// The parameters of each page to prerender (`pub fn entries()` of a +page.rs):
/// `vec![vec![("id", "1")], vec![("id", "2")]]`.
pub fn entries_of<I, P, K, V>(list: I) -> Vec<Vec<(String, String)>>
where
    I: IntoIterator<Item = P>,
    P: IntoIterator<Item = (K, V)>,
    K: Into<String>,
    V: Into<String>,
{
    list.into_iter()
        .map(|p| p.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
        .collect()
}
