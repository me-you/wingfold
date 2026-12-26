//! Tests of a Rust app without a server: the real routes, hooks and components, called
//! in-process (as `@wingfold/kit/test`'s `testApp`). Cookies are kept between requests (as a browser).
//!
//! ```ignore
//! // src/tests.rs (`#[cfg(test)] mod tests;` in src/main.rs)
//! use wingfold_server::test::TestApp;
//!
//! #[tokio::test]
//! async fn home() {
//!     let t = TestApp::new(crate::app());
//!     let r = t.get("/").await;
//!     assert_eq!(r.status, 200);
//!     assert!(r.text().contains("Welcome"));
//!     let d: serde_json::Value = t.data("/users/1").await.json();   // the page's data (in-app navigation)
//!     let api: serde_json::Value = t.post_json("/api/hello", &serde_json::json!({ "name": "Wingfold" })).await.json();
//! }
//! ```

use std::collections::BTreeMap;
use std::sync::Mutex;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, Method, Request};

use crate::{App, State};

const ORIGIN: &str = "http://localhost";

pub struct TestApp {
    state: State,
    jar: Mutex<BTreeMap<String, String>>,
}

/// A response, whole (streamed values included).
pub struct TestResponse {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    /// The body as JSON (panics if it is not).
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text()))
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
    /// The page's props (`wf-data`) of an HTML page.
    pub fn props(&self) -> serde_json::Value {
        let t = self.text();
        let start = t
            .find("id=\"wf-data\">")
            .map(|i| i + "id=\"wf-data\">".len())
            .expect("not a page");
        let end = t[start..].find("</script>").unwrap() + start;
        serde_json::from_str(&t[start..end].replace("\\u003c", "<")).unwrap()
    }
}

impl TestApp {
    pub fn new(app: App) -> TestApp {
        TestApp {
            state: State::new(app),
            jar: Mutex::default(),
        }
    }
    /// Forgets the cookies.
    pub fn clear_cookies(&self) {
        self.jar.lock().unwrap().clear();
    }
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.jar.lock().unwrap().get(name).cloned()
    }

    /// A command of app/commands, with its arguments (fields of its `Args`): `t.run("cleanup", json!({ "days": 1 }))`.
    /// Err: what the command line would show.
    pub async fn run(&self, name: &str, args: serde_json::Value) -> Result<(), String> {
        crate::command::invoke(&self.state.app, name, args)
            .await
            .map_err(|f| crate::command::failure_text(&f))
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.request(Method::GET, path, &[], Bytes::new()).await
    }
    /// The page's data, as the client's router asks for it.
    pub async fn data(&self, path: &str) -> TestResponse {
        self.request(Method::GET, path, &[("x-wf-data", "1")], Bytes::new())
            .await
    }
    pub async fn post_json<T: serde::Serialize + ?Sized>(&self, path: &str, v: &T) -> TestResponse {
        self.request(
            Method::POST,
            path,
            &[("content-type", "application/json")],
            Bytes::from(serde_json::to_vec(v).unwrap()),
        )
        .await
    }
    /// A form post (`?/name` in `path` for a named action).
    pub async fn post_form(&self, path: &str, fields: &[(&str, &str)]) -> TestResponse {
        let body = serde_urlencoded::to_string(fields).unwrap();
        self.request(
            Method::POST,
            path,
            &[("content-type", "application/x-www-form-urlencoded")],
            Bytes::from(body),
        )
        .await
    }
    pub async fn delete(&self, path: &str) -> TestResponse {
        self.request(Method::DELETE, path, &[], Bytes::new()).await
    }
    /// Any request: from the site itself (`Origin`), with the cookies so far.
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Bytes,
    ) -> TestResponse {
        let mut req = Request::builder().method(method.clone()).uri(path);
        req = req.header(header::HOST, "localhost");
        if method != Method::GET && method != Method::HEAD {
            req = req.header(header::ORIGIN, ORIGIN);
        }
        let cookies: Vec<String> = self
            .jar
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        if !cookies.is_empty() {
            req = req.header(header::COOKIE, cookies.join("; "));
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = self.state.handle(req.body(Body::from(body)).unwrap()).await;
        let status = res.status().as_u16();
        let headers = res.headers().clone();
        for c in headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
        {
            let first = c.split(';').next().unwrap_or("");
            let Some((k, v)) = first.split_once('=') else {
                continue;
            };
            let mut jar = self.jar.lock().unwrap();
            if c.contains("Max-Age=0") || v.is_empty() {
                jar.remove(k);
            } else {
                jar.insert(k.to_string(), v.to_string());
            }
        }
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        TestResponse {
            status,
            headers,
            body,
        }
    }
}
