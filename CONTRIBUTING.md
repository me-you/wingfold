# Contributing to Wingfold

Thank you for your interest in Wingfold. This document covers how the repository is organized, how to build and test it, and the conventions the code follows.

## Repository layout

```
crates/                  Rust (Cargo workspace)
  wingfold_syntax/       .wf parser (syntax tree) and `wingfold fmt`
  wingfold_ir/           syntax tree → IR, diagnostics (WF0xx–WF5xx; Svelte-syntax detection in compat.rs)
  wingfold_js/           IR → JavaScript (static, runtime-tracked, or calling WebAssembly) and server rendering (ssr.rs)
  wingfold_wasm/         the numeric part → WebAssembly
  wingfold_types/        type checking (a shadow TypeScript file per component, tsc results mapped back to .wf)
  wingfold_kit/          `wingfold kit build`: routes, server and client builds, $api.ts / $env*.ts / $i18n.ts, CSS, images, hashing, npm packages for the browser
  wingfold_css/          CSS splitting, unused-rule removal, class-name shortening, minifying (Lightning CSS)
  wingfold_rs/           components → Rust render functions (for the Rust server; `wingfold rs <file>`)
  wingfold_server/       the Rust server runtime (axum, actions, validation, sessions, cache, i18n, WebSocket, test helpers)
  wingfold_build/        the Rust server build (called from an app's build.rs)
  wingfold_convert/      `wingfold convert` (Vue SFCs and React components → .wf)
  wingfold_compiler/     the compiler as a WebAssembly module (npm only: `@wingfold/compiler`)
  wingfold_cli/          the `wingfold` command (and its `wf` alias); app templates in template*/
packages/                TypeScript (standard package.json workspaces)
  runtime/               browser runtime, router, HMR, debug panel, server rendering, islands (React / Vue), TanStack Table
  kit/                   Kit's server side: core and the Node.js / Bun / Deno / Workers adapters; test helpers in test/
  compiler/              `@wingfold/compiler`: JavaScript around the compiler's `.wasm` (built by `scripts/build-compiler.mjs`, not in git)
  vite/                  `@wingfold/vite`: the Vite plugin
  lsp/                   language server
  vscode/                VS Code extension
  devtools-extension/    Wingfold DevTools browser extension
examples/                sample components; kit-app/ (Kit) and kit-app-rs/ (Rust server) are used by most e2e tests
e2e/                     end-to-end tests (jsdom, Node / Bun / Deno, workerd, LSP, packaging)
compare/                 benchmarks against other frameworks (ui, fullstack, server)
docs/                    the guide (guide.md, guide.ja.md) and the AI-facing skill
llms.txt, llms-full.txt  documentation for AI assistants that write Wingfold apps
```

Wingfold does not depend on a particular package manager: only the standard `workspaces` field is used, so npm, yarn, pnpm and Bun all work.

## Building and testing

```sh
cargo build                                   # target/debug/wingfold (the e2e tests use it)
cargo fmt --all && cargo test -q              # Rust tests
cargo clippy --workspace --all-targets --all-features -- -D warnings
cd e2e && npm install && node --test          # all e2e tests (takes a few minutes)
cd e2e && node --test kit.test.mjs            # one file
cd e2e && node --test --test-name-pattern="i18n" kit.test.mjs
cd e2e/workers && npm test                    # workerd: run.mjs, kit.mjs, cron.mjs and bindings.mjs
e2e/node_modules/typescript/bin/tsc -p packages/kit   # type-check Kit (TypeScript 7; ts5/bin/tsc is 5.9, and so is .bin/tsc)
cargo build --release                         # compare/ uses the release build
```

The PostgreSQL and MySQL tests run when `WF_TEST_POSTGRES_URL` and `WF_TEST_MYSQL_URL` name a database for them (they leave their tables there); the CI has both. Set it in the environment or in `e2e/.env`, which is not in git: `WF_TEST_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/app`.

Before calling a change done, run the Rust tests, all e2e tests, the Workers tests and the type checks. If you only ran part of them, say so in the pull request.

## Branches, commits and pull requests

**Branches** start from `main` and are named `<kind>/<short-description>`, like `fix/changelog-test`. The kinds are `fix`, `feat`, `docs` and `chore` (tests, CI, dependencies, releases). They are deleted once merged.

**Commits**

- In English. The first line says what changes, starting with a verb ("Keep the state of a moved row"), without a prefix like `fix:`. The body says what and why, when the first line is not enough.
- One purpose per commit. `Fixes #123` in the body closes the issue; with several, each needs its own "fixes".

**Pull requests**

- One purpose per pull request. Closely related issues can share one, with a commit for each.
- Say what changes, why, and how you tested it, including what you did not run.
- If users notice the change, add it to `CHANGELOG.md` under `## [Unreleased]` (add the heading if it is not there), in words for users: `### Added`, `### Changed`, `### Fixed` or `### Removed`. The section becomes the notes of the release. Tests, refactoring and dependency updates stay out.
- Update the guides in the same pull request (see "Conventions").
- Merge when `lint` and `test` are green, with "Squash and merge". Use "Rebase and merge" when the commits stand on their own (one per issue). `main` keeps a linear history, so there are no merge commits.
- Maintainers can bypass the rules of `main`. That is for releases, not for a pull request whose checks have not passed.

## Maintenance scripts

| Command | What it does |
|---|---|
| `node scripts/sync-crate-assets.mjs [--check]` | Copies the files crates embed with `include_str!` (runtime and Kit TypeScript, `llms-full.txt`, the skill's `SKILL.md`) into each crate's `assets/`, so every crate can be published on its own |
| `node scripts/sync-ai-docs.mjs` | Copies `llms-full.txt` into the skill and packs `docs/ai/wingfold-kit.skill` |
| `node scripts/version.mjs <version> \| --check` | Sets the version across Cargo, npm and the DevTools extension |
| `node scripts/release-files.mjs --bins <dir> --out dist-release` | Makes the files of a GitHub release: an archive per platform, the extensions, `SHA256SUMS` |
| `node scripts/changelog.mjs --version <version> --write` | Gives the `[Unreleased]` section of `CHANGELOG.md` its version and date. Without `--write`: prints a version's section, the notes of its GitHub release |
| `node scripts/npm-pack.mjs --bin linux-x64=target/release/wingfold --out dist-npm` | Builds the npm packages (`e2e/dist.test.mjs` installs and tries them) |
| `node scripts/release-run.mjs` | Finds the `release` run by hand on this commit, whose files a tag publishes (`release.yml` runs it) |
| `node scripts/publish-crates.mjs [--list]` | Publishes the crates in the order of their dependencies, waiting at crates.io's limit for new crates (`release.yml` runs it; `--list` only prints them) |

## Releasing

1. `node scripts/version.mjs <version>` and `node scripts/changelog.mjs --version <version> --write`
2. Commit as `Wingfold <version>` and push to `main` (maintainers can; everything else goes through a pull request). To try the whole release without publishing, run the `release` workflow by hand (Actions → release → Run workflow). When it is green, push a `v<version>` tag on the same commit: the release publishes the files of that run, without testing and building again. Without such a run it does everything itself.
3. `.github/workflows/release.yml` checks that the tag is the version, runs every test of `ci.yml`, builds the binaries for five platforms and makes every file of the release. Only then does it publish the npm packages (`NPM_TOKEN`) and the crates (`CARGO_REGISTRY_TOKEN`), and create a GitHub release with the binaries, the VS Code extension, the DevTools extension and `SHA256SUMS`. `NPM_TOKEN` is a granular access token with read and write access to the `@wingfold` scope and "Bypass 2FA"; `CARGO_REGISTRY_TOKEN` needs `publish-new` and `publish-update`. Steps whose token is missing are skipped. crates.io takes 5 new crates at once and then one every 10 minutes: `scripts/publish-crates.mjs` waits, and a failed job can be run again (what is published is skipped).
4. Publish the VS Code extension and the DevTools extension (below).

### The VS Code extension

The extension is published by hand (the release workflow only attaches the `.vsix` to the GitHub release). Its ID is `wingfold.wingfold-vscode` (`publisher` + `name` in `packages/vscode/package.json`).

Each release:

1. `cd packages/vscode && npm run package` makes `wingfold.vsix` (the version is the one `scripts/version.mjs` wrote).
2. Install it in VS Code ("Install from VSIX…") and open a `.wf` file: highlighting, errors, hover and completion should work.
3. Marketplace: on the publisher page, "…" → "Update" → upload `wingfold.vsix`. It takes a few minutes to appear.
4. Open VSX: `npx ovsx publish wingfold.vsix -p <token>`.

The Marketplace rejects SVG icons and SVG images in the README; images need `https` URLs. The icon is `packages/vscode/icon.png` (256×256). The README's screenshots are in `docs/store/vscode/`, read from `main` on GitHub: push them before publishing.

### The DevTools extension (Chrome Web Store)

Also by hand: the release workflow attaches `wingfold-devtools-v<version>.zip` to the GitHub release, which is the file the store takes.

Each release:

1. Make the zip: `cd packages/devtools-extension && zip -r ../../wingfold-devtools.zip manifest.json devtools.html devtools.js panel.html panel.js icons` (or take it from the GitHub release). The version is `manifest.json`'s, which `scripts/version.mjs` writes.
2. Try it: "Load unpacked" in `chrome://extensions`, then open DevTools on a `wingfold kit dev` page.
3. On the developer dashboard, the item's "Package" tab → "Upload new package", then "Submit for review".

The extension asks for no permissions and sends no data: it only reads `window.__wf_devtools` of the inspected page through `chrome.devtools.inspectedWindow.eval`.

The listing's images are in `docs/store/chrome/`: screenshots (1280×800) and the promo tiles (440×280, 1400×560).

Edge users can install from the Chrome Web Store. To also list it in Edge Add-ons, the same zip goes to the Microsoft Partner Center (<https://partner.microsoft.com/dashboard/microsoftedge>).

### Icons

The PNG icons are made from the SVGs in `scripts/icons/` (the logo on a dark tile):

```sh
rsvg-convert -w 256 -h 256 scripts/icons/vscode.svg -o packages/vscode/icon.png
rsvg-convert scripts/icons/chrome.svg -o packages/devtools-extension/icons/icon-128.png   # 96×96 artwork with 16 px of padding, as the store asks
for s in 16 32 48; do rsvg-convert -w $s -h $s scripts/icons/chrome-small.svg -o packages/devtools-extension/icons/icon-$s.png; done
```

### The language server (`@wingfold/lsp`)

Published with the other npm packages: `scripts/npm-pack.mjs` bundles `packages/lsp/src/server.ts` into one `server.cjs` (`packages/lsp/bundle.mjs`, the same bundle as the VS Code extension's) with TypeScript's lib files and `wf-env.d.ts`, so the package has no dependencies.

## Conventions

- **Keep the documentation in step.** Update `docs/guide.md` (and `docs/guide.ja.md`) for every user-facing change (usage and limitations). If app-facing behavior changes, update `llms-full.txt` too and run `node scripts/sync-ai-docs.mjs`; `e2e/ai-docs.test.mjs` builds its examples.
- **Svelte compatibility.** When deciding to support (or not) a Svelte construct, update both `crates/wingfold_ir/src/compat.rs` and section 3 of `llms-full.txt`.
- **Diagnostics.** Put the fix in `Diagnostic.help`; it becomes `help` in `wingfold check --json`. Messages are in English.
- **Size matters.** The runtime and router ship to browsers: measure before adding (tens of bytes in brotli count). Development-only code goes in separate files, like `hmr.ts`.
- **Erasable TypeScript.** The runtime is written with `erasableSyntaxOnly`: no constructor parameter properties, enums or namespace values, so Node, Deno and Bun can load it directly.
- **Four runtimes.** Node, Bun, Deno and Workers must behave the same. If one cannot, document it as a limitation.

## Pitfalls

- **Adding a Kit module:** update both places in `crates/wingfold_kit/src/lib.rs` — the `include_str!` constants (`KIT_…`) with the copy list, and the import rewrite tables (`("./x.ts", "./x.js")`, one for core and one for the other modules). Otherwise the build passes but the server fails at run time trying to load a `.ts` file.
- **CSRF is on by default:** POST requests in tests need an `Origin` header (`fetch` and `raw()` in `e2e/kit.test.mjs`, and `get()` in the Workers `kit.mjs`, add one).
- **Writing `wf.json` in a test:** merge with the original (`{ ...JSON.parse(original), css: … }`). The samples rely on `"env"` and other keys.
- **Adding an API or page to a sample** changes other tests' expectations (the OpenAPI path list, the `x-wf-data` JSON, …). Run all e2e tests afterwards.
- **Generated files** (`examples/kit-app/$api.ts`, `$env.ts`, `$env.server.ts`, `$i18n.ts`) are rewritten by the build. They may be committed, but are never edited by hand.
- **Workers limitations:** a WebSocket cannot be written to from another request; environment variables come from `cloudflare:workers` (`workers.ts`).
- **Benchmarks** in `compare/` use `target/release/wingfold`: run `cargo build --release` first. Revert the `compare/*/results/*.json` files a run rewrites unless you are updating the comparison.
- **`packages/kit/test/` (`@wingfold/kit/test`) is plain JavaScript with `.d.ts`**, because Node does not run `.ts` inside `node_modules`.
- **Schedules are read in three places:** `crates/wingfold_kit/src/commands.rs` (the check, and UTC for the platforms), `packages/kit/src/schedule.ts` and `crates/wingfold_server/src/command.rs`. They must agree.
- **Deployment output** lives in `crates/wingfold_kit/src/deploy.rs` (Vercel's `.vercel/output`, Netlify's `.netlify/v1`).
- **e2e ports:** `kit.test.mjs` uses 3201–3215, `dist.test.mjs` 3216, `deploy.test.mjs` 3217, `dev.test.mjs` 3471. New tests take a free number.
- **The Rust server's HTML must match the TypeScript server's byte for byte** (`e2e/rs-ssr.test.mjs`). If you change the output of `wingfold_js/src/ssr.rs`, change `wingfold_rs` the same way.
- **Templates and AI docs are embedded in the binary** (`crates/wingfold_cli/template*/`, `llms-full.txt`, the skill). Rebuild after editing them, and run `node scripts/sync-crate-assets.mjs` after editing `packages/runtime/src`, `packages/kit/src`, `llms-full.txt` or the skill's `SKILL.md`. New apps must stay at zero warnings and zero errors (`dist.test.mjs` checks).
- **HMR:** development builds do not hash file names or inline CSS. The HMR tests are in `e2e/dev.test.mjs`.
- **`@wingfold/compiler` is built, not committed**: `rustup target add wasm32-unknown-unknown` once, then `node scripts/build-compiler.mjs` after changing the compiler (`e2e/vite.test.mjs` and `dist.test.mjs` use it). Tools rely on its output being `export default function Name($$props)` with props as functions; `e2e/vite.test.mjs` checks that a plugin can wrap it.
- **The WASM command format is [ByteMod](https://github.com/me-you/bytemod).** `wingfold_wasm` takes the command values from the `bytemod-proto` crate. The runtime keeps its own small copy in `packages/runtime/src/ops.ts` (importing `@bytemod/applier` would add about 6 KB brotli to every page); `e2e/bytemod.test.mjs` checks that copy against `@bytemod/applier` and validates the batches real components write. A new command needs both places. Modules that build blocks (`{#if}`, `{#each}`) are applied by ByteMod's light applier, bundled into `packages/runtime/src/bytemod-core.js` by `node scripts/vendor-bytemod.mjs` from the version pinned in `packages/runtime/package.json` (`--check` runs in CI); the runtime loads it, with `packages/runtime/src/blocks.ts` (block building and hydration of those blocks), only for those modules.

## Documentation for AI assistants

| File | Audience |
|---|---|
| `llms.txt` | Entry point (llmstxt.org format). `e2e/ai-docs.test.mjs` checks its links |
| `llms-full.txt` | Assistants writing Wingfold apps. Examples marked `check:` are built as an app; examples marked `wrong:` must produce the stated error |
| `docs/ai/skills/wingfold-kit/` | An agent skill (`SKILL.md` and a copy of `llms-full.txt` in `references/`); `docs/ai/wingfold-kit.skill` is its zip |

## License

By contributing, you agree that your contributions are dual licensed under the [Apache License, Version 2.0](LICENSE-APACHE) and the [MIT license](LICENSE-MIT), without any additional terms or conditions.
