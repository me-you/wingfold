//! WebSocket routes: `routes/**/+socket.rs`, as the TypeScript server's +socket.ts.
//!
//! ```ignore
//! // routes/chat/[room]/+socket.rs
//! pub async fn open(ws: &mut Socket) -> Result<()> { ws.subscribe(&room(ws)); Ok(()) }
//! pub async fn message(ws: &mut Socket, m: Said) -> Result<()> { publish(&room(ws), &Event { … }); Ok(()) }
//! pub async fn close(ws: &mut Socket) { … }
//! pub type Out = Event; // what the server sends (the typed client's type)
//! ```
//!
//! Before the connection is accepted the request goes through what an HTTP request does:
//! the Origin check (a page of another site may not open it with the visitor's cookies),
//! app/hooks.rs and +middleware.rs (one that answers itself — 401, say — refuses it).
//! Messages are JSON both ways; one that does not fit the type of `message` is not passed
//! on, the client gets `{ "error": "invalid", "issues": […] }` back. Topics are kept in
//! this process's memory.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::{BoxFuture, Ctx, Issue, Result};

enum Out {
    Msg(Message),
    Close(u16, String),
}

/// One connection.
pub struct Socket {
    /// The request that opened it: params, query, cookies, locals (what the hooks left).
    pub ctx: Ctx,
    id: u64,
    tx: UnboundedSender<Out>,
    topics: HashSet<String>,
}

/// Topic → its connections, by id.
type Topics = HashMap<String, HashMap<u64, UnboundedSender<Out>>>;

fn topics() -> &'static Mutex<Topics> {
    static T: OnceLock<Mutex<Topics>> = OnceLock::new();
    T.get_or_init(Mutex::default)
}

fn text_of<T: serde::Serialize + ?Sized>(v: &T) -> Message {
    Message::Text(Utf8Bytes::from(
        serde_json::to_string(v).unwrap_or_else(|_| "null".into()),
    ))
}

impl Socket {
    /// A route parameter (`[room]`).
    pub fn param(&self, name: &str) -> &str {
        self.ctx.param_str(name).unwrap_or("")
    }
    /// The query string as `T`.
    pub fn query<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        self.ctx.query()
    }
    /// A value as JSON to this connection.
    pub fn send<T: serde::Serialize + ?Sized>(&self, v: &T) {
        let _ = self.tx.send(Out::Msg(text_of(v)));
    }
    /// Bytes as a binary message.
    pub fn send_bytes(&self, b: Vec<u8>) {
        let _ = self.tx.send(Out::Msg(Message::Binary(b.into())));
    }
    pub fn close(&self, code: u16, reason: &str) {
        let _ = self.tx.send(Out::Close(code, reason.to_string()));
    }
    pub fn subscribe(&mut self, topic: &str) {
        self.topics.insert(topic.to_string());
        topics()
            .lock()
            .unwrap()
            .entry(topic.to_string())
            .or_default()
            .insert(self.id, self.tx.clone());
    }
    pub fn unsubscribe(&mut self, topic: &str) {
        self.topics.remove(topic);
        let mut t = topics().lock().unwrap();
        if let Some(set) = t.get_mut(topic) {
            set.remove(&self.id);
            if set.is_empty() {
                t.remove(topic);
            }
        }
    }
    /// The topics it is subscribed to.
    pub fn topics(&self) -> &HashSet<String> {
        &self.topics
    }
    /// To everyone on `topic` but this connection.
    pub fn publish_others<T: serde::Serialize + ?Sized>(&self, topic: &str, v: &T) -> usize {
        send_all(topic, v, Some(self.id))
    }
}

fn send_all<T: serde::Serialize + ?Sized>(topic: &str, v: &T, except: Option<u64>) -> usize {
    let msg = text_of(v);
    let t = topics().lock().unwrap();
    let Some(set) = t.get(topic) else { return 0 };
    set.iter()
        .filter(|(id, _)| Some(**id) != except)
        .filter(|(_, tx)| tx.send(Out::Msg(msg.clone())).is_ok())
        .count()
}

/// Sends `v` (JSON) to every connection subscribed to `topic` (in this process). From any
/// server code (an endpoint, an action). Returns how many got it.
pub fn publish<T: serde::Serialize + ?Sized>(topic: &str, v: &T) -> usize {
    send_all(topic, v, None)
}

/// How many connections are subscribed to `topic` (in this process).
pub fn subscribers(topic: &str) -> usize {
    topics()
        .lock()
        .unwrap()
        .get(topic)
        .map(|s| s.len())
        .unwrap_or(0)
}

type OnOpen = for<'s> fn(&'s mut Socket) -> BoxFuture<'s, Result<()>>;
type OnMessage = for<'s> fn(&'s mut Socket, String) -> BoxFuture<'s, Result<()>>;
type OnClose = for<'s> fn(&'s mut Socket, u16, String) -> BoxFuture<'s, ()>;

/// A +socket.rs, as wingfold_build wraps it.
pub struct Handlers {
    pub open: Option<OnOpen>,
    /// The text of a message: parsed into the type of `message` (or the issues).
    pub message: Option<OnMessage>,
    pub close: Option<OnClose>,
}

/// A message's text as `T`, or what the client gets back (`{ error: "invalid", issues }`).
pub fn parse<T: serde::de::DeserializeOwned>(ws: &Socket, text: &str) -> Option<T> {
    let de = &mut serde_json::Deserializer::from_str(text);
    match serde_path_to_error::deserialize::<_, T>(de) {
        Ok(v) => Some(v),
        Err(e) => {
            let path = e.path().to_string();
            let inner = e.into_inner();
            let msg = inner.to_string();
            let (path, message) = crate::missing_field(&path, &msg).unwrap_or_else(|| {
                let m = if inner.is_syntax() || inner.is_eof() {
                    "Not valid JSON".to_string()
                } else {
                    crate::friendly(&msg)
                };
                (if path == "." { String::new() } else { path }, m)
            });
            let issue = Issue { path, message };
            ws.send(&serde_json::json!({ "error": "invalid", "issues": [issue] }));
            None
        }
    }
}

static IDS: AtomicU64 = AtomicU64::new(1);

/// Runs one accepted connection to its end.
pub(crate) async fn run(socket: WebSocket, ctx: Ctx, h: &'static Handlers) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = unbounded_channel::<Out>();
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            match m {
                Out::Msg(m) => {
                    if sink.send(m).await.is_err() {
                        break;
                    }
                }
                Out::Close(code, reason) => {
                    let _ = sink
                        .send(Message::Close(Some(CloseFrame {
                            code,
                            reason: Utf8Bytes::from(reason),
                        })))
                        .await;
                    break;
                }
            }
        }
    });
    let mut ws = Socket {
        ctx,
        id: IDS.fetch_add(1, Ordering::Relaxed),
        tx,
        topics: HashSet::new(),
    };
    let fail = |ws: &Socket, e: crate::Error| {
        eprintln!("WebSocket {}: {e:?}", ws.ctx.path());
        ws.close(1011, "server error");
    };
    if let Some(open) = h.open {
        if let Err(e) = open(&mut ws).await {
            fail(&ws, e);
        }
    }
    let (mut code, mut reason) = (1005u16, String::new());
    while let Some(Ok(m)) = stream.next().await {
        match m {
            Message::Text(t) => {
                if let Some(f) = h.message {
                    if let Err(e) = f(&mut ws, t.to_string()).await {
                        fail(&ws, e);
                    }
                }
            }
            Message::Close(c) => {
                if let Some(c) = c {
                    code = c.code;
                    reason = c.reason.to_string();
                }
                break;
            }
            _ => {}
        }
    }
    for t in ws.topics.clone() {
        ws.unsubscribe(&t);
    }
    if let Some(close) = h.close {
        close(&mut ws, code, reason).await;
    }
    drop(ws);
    let _ = writer.await;
}

/// What `open` / `message` / `close` may return: nothing, or a `Result`.
pub trait Done {
    fn done(self) -> Result<()>;
}
impl Done for () {
    fn done(self) -> Result<()> {
        Ok(())
    }
}
impl Done for Result<()> {
    fn done(self) -> Result<()> {
        self
    }
}
