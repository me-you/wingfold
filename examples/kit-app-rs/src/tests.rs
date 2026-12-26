//! The app's own tests: `cargo test -p kit-app-rs` (wingfold_server::test: no server, the real routes).

use serde_json::{json, Value};
use wingfold_server::test::TestApp;

fn app() -> TestApp {
    TestApp::new(crate::app())
}

#[tokio::test]
async fn pages_and_data() {
    let t = app();
    let home = t.get("/").await;
    assert_eq!(home.status, 200);
    assert!(home.text().contains("Welcome"));
    assert_eq!(home.props()["data"]["total"], 2);
    let d: Value = t.data("/about").await.json();
    assert_eq!(d["title"], "About this site");
    assert_eq!(t.get("/users/9").await.status, 404);
}

#[tokio::test]
async fn sessions_keep_the_cookie() {
    let t = app();
    assert_eq!(t.get("/api/me").await.status, 401);
    let bad = t
        .post_json("/api/login", &json!({ "name": "Ada", "password": "nope" }))
        .await;
    assert_eq!(bad.status, 401);
    let ok = t
        .post_json("/api/login", &json!({ "name": "Ada", "password": "pw" }))
        .await;
    assert_eq!(ok.status, 200);
    assert!(t.cookie("wf_session").is_some());
    let me: Value = t.get("/api/me").await.json();
    assert_eq!(me, json!({ "id": 1, "name": "Ada" }));
    assert_eq!(t.delete("/api/login").await.status, 204);
    assert_eq!(t.get("/api/me").await.status, 401);
}

#[tokio::test]
async fn actions_and_locales() {
    let t = app();
    let r = t
        .post_form("/signup", &[("name", "A"), ("age", "x"), ("plan", "free")])
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(r.props()["form"]["errors"]["age"], "Not a number");
    let en = t.get("/en").await;
    assert!(en.text().contains("<html lang=\"en\">"));
    assert!(en.text().contains("2 people"));
}

#[tokio::test]
async fn commands() {
    let t = app();
    let count = "users:count";
    assert_eq!(
        t.run(count, json!({ "max": 3, "tag": ["a"] })).await,
        Ok(())
    );
    assert_eq!(
        t.run(count, json!({ "max": 0 })).await,
        Err("--max: at least 1".into())
    );
    assert_eq!(
        t.run(count, json!({ "other": 1 })).await,
        Err("unknown argument: --other".into())
    );
    assert_eq!(t.run("fail", json!({})).await, Err("it broke".into()));
}
