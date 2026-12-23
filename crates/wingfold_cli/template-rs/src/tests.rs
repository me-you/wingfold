//! `cargo test`: the app's routes, called without a server (wingfold_server::test).

use wingfold_server::test::TestApp;

#[tokio::test]
async fn home_page() {
    let t = TestApp::new(crate::app());
    let r = t.get("/").await;
    assert_eq!(r.status, 200);
    assert!(r.text().contains("Welcome"));
    assert_eq!(r.props()["data"]["items"].as_array().map(|a| a.len()), Some(3));
}

#[tokio::test]
async fn hello_api() {
    let t = TestApp::new(crate::app());
    let r: serde_json::Value = t.get("/api/hello?name=Wingfold").await.json();
    assert_eq!(r["hello"], "Wingfold");
    assert_eq!(t.get(&format!("/api/hello?name={}", "x".repeat(51))).await.status, 400);
}
