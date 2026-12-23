//! The bench routes with other Rust servers (see run-rs.mjs):
//!   /           "Hello, World!"
//!   /json       {"message":"Hello, World!"}
//!   /users/{id} {"id":"<id>"}
//!   /page/{id}  an HTML page: 20 items, the same document as Wingfold Kit's /page/{id}
//!               (head with module preloads, the list, its data as JSON, a start script)
//! Usage: bench-rs-others <axum|actix|leptos|dioxus>   (PORT from the environment)

use serde::Serialize;

#[derive(Serialize, Clone)]
struct Item {
    id: u32,
    name: String,
    price: u32,
}

#[derive(Serialize)]
struct PageData {
    id: String,
    items: Vec<Item>,
}

fn page_data(id: &str) -> PageData {
    let items = (0..20).map(|i| Item { id: i, name: format!("Item {i} <&>"), price: i * 100 }).collect();
    PageData { id: id.to_string(), items }
}

const HEAD: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>bench</title><link rel=\"modulepreload\" href=\"/_app/router.js\"><link rel=\"modulepreload\" href=\"/_app/routes.js\"><link rel=\"modulepreload\" href=\"/_app/runtime.js\"><link rel=\"modulepreload\" href=\"/_app/ops.js\"><link rel=\"modulepreload\" href=\"/_app/page.js\"></head><body><div id=\"app\">";

/// The document around a rendered body: the data for hydration and a start script (as Wingfold sends).
fn document(body: &str, data: &PageData) -> String {
    let json = serde_json::to_string(data).unwrap().replace('<', "\\u003c");
    let mut out = String::with_capacity(4096);
    out.push_str(HEAD);
    out.push_str(body);
    out.push_str("<script type=\"application/json\" id=\"data\">");
    out.push_str(&json);
    out.push_str("</script></div><script type=\"module\">import(\"/_app/page.js\").then((m) => m.start());</script></body></html>");
    out
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// By hand (as with axum or actix-web and no template engine).
fn page_by_hand(id: &str) -> String {
    let data = page_data(id);
    let mut body = String::with_capacity(2048);
    body.push_str("<h1>Page ");
    escape(&data.id, &mut body);
    body.push_str("</h1><ul>");
    for it in &data.items {
        body.push_str("<li class=\"item\"><span>");
        escape(&it.name, &mut body);
        body.push_str("</span> <b>");
        body.push_str(&it.price.to_string());
        body.push_str("</b></li>");
    }
    body.push_str("</ul>");
    document(&body, &data)
}

mod leptos_page {
    use leptos::prelude::*;

    #[component]
    fn Page(id: String, items: Vec<super::Item>) -> impl IntoView {
        view! {
            <h1>"Page " {id}</h1>
            <ul>
                <For each=move || items.clone() key=|it| it.id let:it>
                    <li class="item"><span>{it.name}</span> " " <b>{it.price}</b></li>
                </For>
            </ul>
        }
    }

    pub fn render(id: &str) -> String {
        let data = super::page_data(id);
        let owner = Owner::new();
        let body = owner.with(|| view! { <Page id=data.id.clone() items=data.items.clone() /> }.to_html());
        super::document(&body, &data)
    }
}

mod dioxus_page {
    use dioxus::prelude::*;

    #[derive(Props, Clone, PartialEq)]
    struct PageProps {
        id: String,
        items: Vec<super::Item>,
    }

    impl PartialEq for super::Item {
        fn eq(&self, o: &Self) -> bool {
            self.id == o.id && self.name == o.name && self.price == o.price
        }
    }

    #[allow(non_snake_case)]
    fn Page(p: PageProps) -> Element {
        rsx! {
            h1 { "Page {p.id}" }
            ul {
                for it in p.items.iter() {
                    li { key: "{it.id}", class: "item", span { "{it.name}" } " " b { "{it.price}" } }
                }
            }
        }
    }

    pub fn render(id: &str) -> String {
        let data = super::page_data(id);
        let mut vdom = VirtualDom::new_with_props(Page, PageProps { id: data.id.clone(), items: data.items.clone() });
        vdom.rebuild_in_place();
        let body = dioxus_ssr::render(&vdom);
        super::document(&body, &data)
    }
}

fn render(kind: &str, id: &str) -> String {
    match kind {
        "leptos" => leptos_page::render(id),
        "dioxus" => dioxus_page::render(id),
        _ => page_by_hand(id),
    }
}

fn port() -> u16 {
    std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(3000)
}

async fn axum_main(kind: &'static str) {
    use axum::{extract::Path, response::Html, routing::get, Json, Router};
    let app = Router::new()
        .route("/", get(|| async { "Hello, World!" }))
        .route("/json", get(|| async { Json(serde_json::json!({ "message": "Hello, World!" })) }))
        .route("/users/{id}", get(|Path(id): Path<String>| async move { Json(serde_json::json!({ "id": id })) }))
        .route("/page/{id}", get(move |Path(id): Path<String>| async move { Html(render(kind, &id)) }));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port())).await.unwrap();
    println!("http://127.0.0.1:{}", port());
    axum::serve(listener, app).await.unwrap();
}

fn actix_main() -> std::io::Result<()> {
    use actix_web::{web, App, HttpResponse, HttpServer};
    actix_web::rt::System::new().block_on(async {
        let server = HttpServer::new(|| {
            App::new()
                .route("/", web::get().to(|| async { "Hello, World!" }))
                .route("/json", web::get().to(|| async { HttpResponse::Ok().json(serde_json::json!({ "message": "Hello, World!" })) }))
                .route("/users/{id}", web::get().to(|id: web::Path<String>| async move { HttpResponse::Ok().json(serde_json::json!({ "id": id.into_inner() })) }))
                .route("/page/{id}", web::get().to(|id: web::Path<String>| async move { HttpResponse::Ok().content_type("text/html; charset=utf-8").body(page_by_hand(&id)) }))
        })
        .bind(("127.0.0.1", port()))?;
        println!("http://127.0.0.1:{}", port());
        server.run().await
    })
}

fn main() -> std::io::Result<()> {
    let kind = std::env::args().nth(1).unwrap_or_else(|| "axum".into());
    match kind.as_str() {
        "actix" => actix_main(),
        k => {
            let k: &'static str = Box::leak(k.to_string().into_boxed_str());
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(axum_main(k));
            Ok(())
        }
    }
}
