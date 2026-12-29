# {{name}}

[English](README.md) | 日本語

Wingfold Kit のアプリ（サーバーは Rust）。ページは `app/routes/` の `.wf`（画面）と `.rs`（データ・API）。

```sh
cargo run                  # http://localhost:3000（PORT で変えられる）
wingfold kit dev app       # 変更を見てビルドし直し、ページを読み直す（wingfold コマンドが要る）
cargo test                 # src/tests.rs（サーバーを起動せずにルートを通す）
npm install && npm test    # tests/*.test.ts（コンポーネント。Node.js が要る）と cargo test
cargo build --release      # 1 つのバイナリ（target/release/{{name}}）。クライアントのファイルも中に入る
```

- `app/routes/+page.rs`：`load`（ページのデータ）・`title`・`meta`、`pub mod actions { … }`（フォーム）
- `app/routes/api/hello/+server.rs`：`get`・`post` など（引数は `&mut Ctx`・`Query<T>`・`Json<T>`・`Form<T>`・`Path<T>`）
- `app/commands/<名前>.rs`：コマンド（`cargo run -- run <名前>`）と定期実行（`cargo run -- cron`）
- `app/routes/**/$types.ts`・`app/$api.ts`：ビルドが Rust の型から作る（書き換えない）
- `app/wf.json` の `"env"`：型付きの環境変数（`crate::env().NAME`。起動時に確かめる）
- そのほか：セッション（`wingfold_server::Sessions`）、ストリーミング（`Defer<T>`）、ページのキャッシュ（`pub const CACHE`）、事前描画（`pub const PRERENDER`）、多言語（`"i18n"`）、WebSocket（`+socket.rs`）、OpenAPI（`"openapi"`）、アップロード（`ctx.multipart()`）。書き方は Wingfold のガイドの「Rust のサーバー」にある

配置：Docker（`Dockerfile`）、Leapcell（ビルド `cargo build --release`、起動 `./target/release/{{name}}`）、Shuttle（`wingfold create --rust --shuttle` の形）、VPS（バイナリを置いて起動）。
