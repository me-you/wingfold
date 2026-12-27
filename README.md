# Wingfold

English | [日本語](README.ja.md)

**Start small. Grow freely.**

Wingfold is an adaptive, compiler-first web framework. Use it for a single component, an entire frontend, or a full-stack application with a TypeScript or Rust server.

- **No virtual DOM.** When state changes, only the DOM nodes that need it are updated directly; no virtual DOM of the whole screen is built and compared.
- **An engine per component.** Components with just a few values get JavaScript that tracks dependencies at run time, the smallest output. Components that hold a list of records get static JavaScript with the update order fixed at compile time; sorting, deriveds over large arrays and long chains of deriveds run in WebAssembly. The compiler chooses, and you can override it.
- **Small by default.** The UI benchmark component ships 4.5 KB of JavaScript (brotli).
- **A server only when you need one.** Wingfold Kit adds routing, server rendering, API endpoints, forms, sessions, i18n and more — on Node.js, Bun, Deno and Cloudflare Workers, or as a Rust server that renders the same components.

> Wingfold is in early development (0.x). APIs may change before 1.0.

## Quick start

```sh
npx @wingfold/cli create my-app
cd my-app && npm install
npm run dev          # http://localhost:3000, with hot reload
npm run check        # Wingfold diagnostics and TypeScript errors
npm run build && npm start
```

Works with npm, yarn, pnpm and Bun. The command is `wingfold`; `wf` is a short alias for the same command.

## A component

Components are `.wf` files. The syntax is close to Svelte 5.

```html
<script lang="ts">
  let { title }: { title: string } = $props()
  let count = $state<i32>(0)
  let query = $state("")
  let items = $state([{ id: 1, name: "Wingfold" }])
  let visible = $derived(items.filter((i) => i.name.includes(query)))
</script>

<h2>{title}</h2>
<input bind:value={query} />
<button onclick={() => count++}>Clicked {count} times</button>

{#each visible as item (item.id)}
  <p>{item.name}</p>
{:else}
  <p>Nothing found</p>
{/each}

<style>
  p { color: gray }
</style>
```

`wingfold check` reports code written from memory of Svelte (`on:click`, `export let`, `$:` …) as errors with a hint, so it never compiles silently into something that does not work.

## Features

**Compiler**
- Fine-grained reactivity: `$state`, `$derived`, `$derived.heavy` (computed in a worker), `$effect`, `$context`, `$props`
- Adaptive output: static JavaScript, WebAssembly, or runtime-tracked JavaScript, chosen per component (`--auto`, the default) or forced (`--static-js`, `--wasm`, `--dynamic-js`)
- Type checking with your project's own `tsc` (TypeScript 7 and 5.9), errors reported at `.wf` positions
- Scoped CSS, split per page, unused rules removed, class names shortened
- `wingfold check --json` for editors, CI and AI agents

**Wingfold Kit** (optional)
- File-based routing with nested layouts, client-side navigation and hydration
- `load`, form actions, validation (built-in schemas or any Standard Schema library), typed API client
- Clicks, typing and submits made before the page has started are kept and handled once it has
- Streaming, prerendering, page caching, Early Hints, hashed file names, brotli and gzip
- Sessions, CSRF protection, WebSocket, OpenAPI generation, typed environment variables, i18n
- Commands with typed arguments, and scheduled jobs (`schedule = "0 3 * * *"`) on your own server and Cloudflare Workers (experimental on Vercel and Netlify)
- Adapters: Node.js, Bun, Deno, Cloudflare Workers; output for Vercel, Netlify and Leapcell
- A Rust server (axum) that renders the same components, giving the same HTML as the TypeScript server for the syntax it supports (tests compare it byte by byte)

**Tooling**
- Language server and VS Code extension: diagnostics, hover, completion, go to definition, rename, formatting
- `wingfold kit dev`: hot module replacement, in-page debug panel, server timeline
- Wingfold DevTools browser extension
- `wingfold convert`: Vue SFCs and React function components to `.wf`
- React and Vue islands, and npm packages in the browser
- Testing helpers: `@wingfold/kit/test`
- `wingfold create --db sqlite|postgres|mysql [--orm prisma]`: a database-backed app (Drizzle or Prisma, or SQLx for Rust)
- AI-friendly by design: `llms.txt`, `llms-full.txt` and an agent skill in every new app

## Performance

Measured with the apps in [`compare/`](compare) (2-core VM, Chrome 158, Node 22.23, Bun 1.4):

| | Wingfold | Others |
|---|---|---|
| Server rendering (30-item page, req/s) | **7,508** | SvelteKit 1,084 · Nuxt 345 · Next.js 162 |
| JavaScript on the home page (brotli) | **9.4 KB** | SvelteKit 32.8 · Nuxt 68.7 · Next.js 116.7 KB |
| Time to interactive (4× CPU slowdown) | **279 ms** | SvelteKit 415 · Nuxt 442 · Next.js 852 ms |
| UI JavaScript (brotli) | **4.5 KB** | Svelte 14.6 · Solid 21.3 · Vue 23.2 · React 57.8 KB |
| time for UI updates (vanilla JS = 1.00, geometric mean of 9 operations; lower is faster) | **1.20** | Solid 1.26 · Svelte 1.40 · Vue 2.07 · React 2.20 |

Numbers depend on the machine; each directory in `compare/` has the scripts to reproduce them.

## Packages

| Package | What it is |
|---|---|
| [`@wingfold/cli`](https://www.npmjs.com/package/@wingfold/cli) | The `wingfold` command (and `wf`). Installs a prebuilt binary for your platform; Rust is not needed |
| [`@wingfold/runtime`](https://www.npmjs.com/package/@wingfold/runtime) | The runtime of components: reactivity, DOM updates, hydration, router, server rendering |
| [`@wingfold/kit`](https://www.npmjs.com/package/@wingfold/kit) | The server side of Kit apps, its adapters and testing helpers |
| [`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite) | The Vite plugin: `.wf` in Vite's dev server and builds |
| [`@wingfold/compiler`](https://www.npmjs.com/package/@wingfold/compiler) | The compiler for JavaScript tools |
| [`@wingfold/lsp`](https://www.npmjs.com/package/@wingfold/lsp) | The language server, for editors other than VS Code |
| [`wingfold_cli`](https://crates.io/crates/wingfold_cli) | The same command from crates.io: `cargo install wingfold_cli` |
| [`wingfold_server`](https://crates.io/crates/wingfold_server), [`wingfold_build`](https://crates.io/crates/wingfold_build) | The Rust server and its build (`wingfold create my-app --rust`) |
| other `wingfold_*` crates | The compiler's parts ([crates](crates)) |

**Editor and browser tools**

- [VS Code extension](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode) (also on [Open VSX](https://open-vsx.org/extension/wingfold/wingfold-vscode) for Cursor, VSCodium and others)
- Wingfold DevTools for Chrome and Edge: search for "Wingfold DevTools" in the [Chrome Web Store](https://chromewebstore.google.com/)

WebAssembly components write their DOM changes in the [ByteMod](https://github.com/me-you/bytemod) command format, and build their `{#if}` and keyed `{#each}` blocks from ByteMod templates (applied by ByteMod's light applier, loaded only by those components).

## Documentation

- [Guide](docs/guide.md) ([日本語](docs/guide.ja.md)) — the full reference: syntax, Kit, outputs, Rust server, tooling
- [`llms-full.txt`](llms-full.txt) — a compact reference written for AI assistants
- [Contributing](CONTRIBUTING.md) — building, testing and the repository layout
- [Changelog](CHANGELOG.md)

## Build and test

Needs Rust 1.97 or later and Node.js 22 or later (Chrome for the browser tests).

```sh
cargo build                     # target/debug/wingfold (and wf)
cargo test
cd e2e && npm install && node --test
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
