# {{name}}

English | [日本語](README.ja.md)

A Wingfold Kit app with a Rust server. Pages in `app/routes/` are `.wf` (the view) and `.rs` (data and APIs).

```sh
cargo run                  # http://localhost:3000 (change it with PORT)
wingfold kit dev app       # rebuilds on change and reloads the page (needs the wingfold command)
cargo test                 # src/tests.rs (runs routes without starting a server)
npm install && npm test    # tests/*.test.ts (components, with Node.js) and cargo test
cargo build --release      # one binary (target/release/{{name}}), client files included
```

- `app/routes/+page.rs`: `load` (the page's data), `title`, `meta`, and `pub mod actions { … }` (forms)
- `app/routes/api/hello/+server.rs`: `get`, `post` and so on (arguments: `&mut Ctx`, `Query<T>`, `Json<T>`, `Form<T>`, `Path<T>`)
- `app/commands/<name>.rs`: commands (`cargo run -- run <name>`) and scheduled jobs (`cargo run -- cron`)
- `app/routes/**/$types.ts` and `app/$api.ts`: written by the build from the Rust types (do not edit)
- `"env"` in `app/wf.json`: typed environment variables (`crate::env().NAME`, checked at start)
- Also: sessions (`wingfold_server::Sessions`), streaming (`Defer<T>`), page caching (`pub const CACHE`), prerendering (`pub const PRERENDER`), i18n (`"i18n"`), WebSocket (`+socket.rs`), OpenAPI (`"openapi"`), uploads (`ctx.multipart()`). See "The Rust server" in the Wingfold guide

Deploy with Docker (`Dockerfile`), Leapcell (build `cargo build --release`, start `./target/release/{{name}}`), Shuttle (the `wingfold create --rust --shuttle` layout) or a VPS (copy the binary and run it).
