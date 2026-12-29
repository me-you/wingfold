# AGENTS.md

A Wingfold Kit app with a Rust server. Browser-side components (`.wf`) are written in TypeScript.

- Pages: `app/routes/<path>/+page.wf` (the view) and `+page.rs` (`pub fn load(ctx: &mut Ctx) -> Result<Data>`, `title`, `meta`, `links`, `jsonld`). Components get the types with `import type { Data } from "./$types"`
- Forms: `pub mod actions { pub fn default(ctx: &mut Ctx, Form(f): Form<T>) -> Result<V> }` in `+page.rs`. `?/name` for other actions; `fail(400, v)` and `Issues` for messages per field
- APIs: `get`, `post`, `put`, `patch`, `delete` in `+server.rs`. Call them typed with `api("/path").GET(…)` from `app/$api.ts`
- Errors: `Err(error(404, "…"))`; redirects: `Err(redirect(303, "/"))`
- Hooks: `pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply>` in `app/hooks.rs` and `+middleware.rs`
- Components' server rendering is translated to Rust. The build stops with WF601 on syntax it cannot translate (with the reason and a rewrite). Components rendered only in the browser use `<script lang="ts" ssr="client">`
- Sessions: `static AUTH: LazyLock<wingfold_server::Sessions<User>>`. `AUTH.set(ctx, &u)?`, `AUTH.require(ctx)?`, `AUTH.destroy(ctx)`
- Values sent later: make a field of `Data` a `Defer<T>` and use `{#await data.x}` in the component. Caching: `pub const CACHE: Cache`; prerendering: `pub const PRERENDER: bool = true`
- i18n: `"i18n"` in `app/wf.json` and `app/i18n/*.json` (`t`, `href`, `n` in components, `ctx.t` on the server). WebSocket: `open`, `message`, `close` in `+socket.rs`. Uploads: `ctx.multipart().await?`
- Commands and scheduled jobs: `pub async fn run(cmd: Command, args: Args) -> Result<()>` in `app/commands/<name>.rs`, `pub const SCHEDULE: &str = "0 3 * * *"` to run by itself. `cargo run -- run <name>`; `cargo run -- cron` runs the scheduled ones
- Components: `tests/*.test.ts` with `node:test` and `render` from `@wingfold/runtime/testing`; `npm install` once, then `npm test` (`wingfold test`: these and `cargo test`)
- To check: `cargo build` (types and the translation of components), `cargo test` (`src/tests.rs`, running routes through `wingfold_server::test::TestApp`), `cargo run` to start it
