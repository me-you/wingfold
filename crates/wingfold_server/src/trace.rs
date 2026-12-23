//! `wingfold kit dev`: the server's timeline (the same as the TypeScript server's trace.ts).
//!
//! Each request to a route is recorded: app/hooks.rs and each +middleware.rs
//! (with what they wrapped), each `load`, an action, an endpoint, the
//! rendering, the page cache, and the values sent after the page. It goes out
//! as a `Server-Timing` header and is kept (the last 200) for the debug panel:
//! `GET /__wf_dev/timeline?since=<id>`.
//!
//! Only when the app runs under `wingfold kit dev`: otherwise a request has no trace,
//! [`Ctx::mark`] is `None` and [`Ctx::span`] does nothing.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::http;
use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct Span {
    /// For the Server-Timing header (ASCII).
    pub key: String,
    pub label: String,
    /// Milliseconds from the start of the request.
    pub start: f64,
    pub end: f64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub error: bool,
}

#[derive(Serialize, Clone)]
pub struct Trace {
    pub id: u64,
    /// When it came (ms since the epoch).
    pub at: u64,
    pub method: String,
    pub path: String,
    /// "page", "data", "action" or "api".
    pub kind: &'static str,
    pub status: u16,
    /// Until the response's headers.
    pub ms: f64,
    /// Until its last byte (a streamed page: when the last value went).
    pub done: Option<f64>,
    pub cache: Option<String>,
    pub spans: Vec<Span>,
    #[serde(skip)]
    t0: Option<Instant>,
}

pub(crate) type Shared = Arc<Mutex<Trace>>;

static RECORDS: Mutex<VecDeque<Shared>> = Mutex::new(VecDeque::new());
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

impl Trace {
    pub(crate) fn now(&self) -> f64 {
        round(
            self.t0
                .map(|t| t.elapsed().as_secs_f64() * 1000.0)
                .unwrap_or(0.0),
        )
    }
}

pub(crate) fn begin(method: &str, path: &str, query: &str, kind: &'static str) -> Shared {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Arc::new(Mutex::new(Trace {
        id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        at,
        method: method.to_string(),
        path: if query.is_empty() {
            path.to_string()
        } else {
            format!("{path}?{query}")
        },
        kind,
        status: 0,
        ms: 0.0,
        done: None,
        cache: None,
        spans: Vec::new(),
        t0: Some(Instant::now()),
    }))
}

pub(crate) fn push_span(t: &Shared, start: f64, key: &str, label: String, error: bool) {
    let mut t = t.lock().unwrap();
    let end = t.now();
    t.spans.push(Span {
        key: key.to_string(),
        label,
        start,
        end,
        error,
    });
}

/// The reply is ready: the header, the record; a stream is followed to its end.
pub(crate) fn end(t: Shared, mut r: crate::Reply) -> crate::Reply {
    let timing = {
        let mut g = t.lock().unwrap();
        g.ms = g.now();
        g.status = r.status;
        if let Some((_, v)) = r.headers.iter().find(|(k, _)| k.as_str() == "x-wf-cache") {
            g.cache = v.to_str().ok().map(String::from);
        }
        let mut parts: Vec<String> = g
            .spans
            .iter()
            .map(|s| format!("{};dur={}", s.key, round(s.end - s.start)))
            .collect();
        parts.push(format!("total;dur={}", g.ms));
        if r.stream.is_none() {
            g.done = Some(g.ms);
        }
        parts.join(", ")
    };
    if let Ok(v) = http::HeaderValue::from_str(&timing) {
        r.headers
            .push((http::HeaderName::from_static("server-timing"), v));
    }
    {
        let mut recs = RECORDS.lock().unwrap();
        recs.push_back(t.clone());
        while recs.len() > 200 {
            recs.pop_front();
        }
    }
    if let Some(stream) = r.stream.take() {
        use futures_util::StreamExt;
        // Each later value as it goes; the last chunk closes the page (not a value).
        let state = Arc::new(Mutex::new((0usize, None::<f64>)));
        let (t2, s2) = (t.clone(), state.clone());
        let counted = stream.map(move |c: Bytes| {
            let mut g = t2.lock().unwrap();
            let now = g.now();
            let ms = g.ms;
            let mut s = s2.lock().unwrap();
            if let Some(prev) = s.1 {
                s.0 += 1;
                let n = s.0;
                g.spans.push(Span {
                    key: format!("value-{}", n - 1),
                    label: format!("streamed value {n}"),
                    start: ms,
                    end: prev,
                    error: false,
                });
            }
            s.1 = Some(now);
            c
        });
        let t3 = t.clone();
        let finished = futures_util::stream::once(async move {
            let mut g = t3.lock().unwrap();
            g.done = Some(g.now());
            Bytes::new()
        });
        r.stream = Some(counted.chain(finished).boxed());
    }
    r
}

/// The records after `since`, as JSON (GET /__wf_dev/timeline).
pub(crate) fn timeline_json(since: u64) -> String {
    let recs = RECORDS.lock().unwrap();
    let list: Vec<Trace> = recs
        .iter()
        .map(|t| t.lock().unwrap().clone())
        .filter(|t| t.id > since)
        .collect();
    serde_json::json!({ "records": list }).to_string()
}
