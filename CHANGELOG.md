# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project follows [Semantic Versioning](https://semver.org/).

## [0.3.1] - 2027-01-01

### Fixed

- New apps with MySQL (`wingfold create --db mysql`) connect to a local MySQL 8 or later again: mysql2 3.26 no longer
  sends a password without TLS unless `DATABASE_URL` ends in `?allowPublicKeyRetrieval=true`. In an app made before,
  add it to the default in `app/wf.json` and in `drizzle.config.ts`, and to `TEST_DATABASE_URL`, for a database on your
  computer only.

## [0.3.0] - 2026-12-29

### Added

- `wingfold test` runs the tests of a project, with or without Kit. Test files import `.wf` components as they are and
  share processes, and still each file has its own copy of the project's modules, page and environment. Tests written for
  `node --test` run as they are. `--frontend` and `--backend` run one side only, `--name` the tests of a name. `npm test`
  of new apps uses it. `--watch` runs them again after each change. With a Rust server it runs `cargo test` too, and
  `testApp()` calls the server's own program, also from a component's `fetch`.
- `@wingfold/runtime/testing`: `render(Component, props)` mounts a component in a test, to click, type and read. It works in
  `wingfold test` and, with `@wingfold/vite`, in Vitest.
- `wingfold create --ci github` writes a workflow that checks and tests the app, with its database.

### Changed

- The published `wingfold` binaries are about a third smaller.
- Kit's production build serves only the parts of the runtime an app uses: 7.0 KB instead of 8.9 KB (brotli) for a new
  app. A build with `--no-hash` keeps all of it.
- Production builds, Kit's and those with `@wingfold/vite`, leave out the hooks of the debug panel.
- Components that use only common events (`onclick`, `oninput`, …) no longer ship the code for the others when
  a bundler builds the app. Compiled components need the `@wingfold/runtime` of the same version.

### Fixed

- `export { a } from "./b.ts"`, `export * from "./b.ts"` and the like in an app's modules work: the build left the name of
  the source file, and the server did not start.
- `import("./Late.wf")` and `import("./b.ts")` load the built file, in scripts, templates and modules. They asked for the
  source file, a 404.
- Functions named `on…` in `{...obj}` on an element are its handlers. They were written into the page as attributes and
  never called.
- The styles of a component that an app reaches through a `.ts` module, `export … from` or `import()` are served.
- A server-only module (`*.server.ts` and the like) that a module of the browser exports again stops the build, as an import does.
- Server rendering with `@wingfold/vite` finds the components a component imports.

## [0.2.1] - 2026-12-28

### Fixed

- Going to a page that imports more than 25 modules downloads them ahead again. `routes.js` had their names
  without the hashes, so each of those requests was a 404 (the page still loaded, later).
- The shapes in an `{#if}`, `{#each}`, `{#await}`, snippet or component inside an `<svg>` are drawn. They were
  made as HTML elements, which show nothing, and a server-rendered page with them was rendered again. The same
  for `<math>`.
- `bind:value` and `value` of a `<select>` choose the right option when the options come from `{#each}`, `{#if}` or a
  component, have a `value={…}`, or arrive or change later. The first option showed instead, or none. The server's
  HTML has it `selected` too: the first option showed until the JavaScript ran.
- `value` in `{...obj}` on a `<select>` chooses the option.
- `bind:value` on a `<select multiple>` reads and writes an array. It chose nothing, and the user's choice replaced
  the array with a string.

## [0.2.0] - 2026-12-27

### Added

- Commands: `app/commands/<name>.ts` (`.rs` with a Rust server) runs without the server, with typed and
  checked arguments. `wingfold kit run app <name>` runs it from the source, `node dist/server/run.js <name>`
  (or `my-app run <name>`) from a build, `app.run()` in tests.
- Scheduled commands: `export const schedule = "0 3 * * *"`, in the `"timezone"` of `app/wf.json`. They run
  with `node dist/server/cron.js` (or `my-app cron`), Cloudflare cron triggers, Vercel Schedules and
  Netlify Scheduled Functions. Vercel and Netlify are experimental: they have not been tried on real
  deployments yet.
- `wingfold kit run` gives commands the bindings of Cloudflare Workers (KV, D1, …) with the local data of
  `wrangler dev`, when the project has Wrangler installed.

### Changed

- `app/commands` is reserved for commands. An app that has other files there gets a build error: move them,
  or start their names with `_` (they are server-only there).

## [0.1.2] - 2026-12-27

### Fixed

- Handlers of events that do not bubble (`onclose`, `oncancel`, `onload`, `onerror`, `onfocus`,
  `onblur`, `onscroll`, custom events and so on) are called. They never were.
- `event.currentTarget` in a handler is the element the handler is written on, not `document`.
- With `engine="wasm"`, an event a custom element sends as it is placed by an `{#if}` or `{#each}`
  reaches its handler.
- The VS Code extension no longer colors the `>` of a comparison or an arrow function as an unmatched
  bracket.
- The debug panel and the DevTools extension count (`×N`) and flash the updates of components whose
  engine writes the page itself (WebAssembly, static JS).

### Added

- The debug panel and the DevTools extension show the engine each component runs on (`JS`,
  `static JS`, `Wasm`) and why.
- With the debug panel, the console and the panel say when Wasm was picked for a component whose
  arrays are too small to benefit.

## [0.1.1] - 2026-12-24

### Fixed

- `wingfold check --types` writes the generated files of a Kit app (`$api.ts`, `$env.ts`,
  `$env.server.ts`, `$i18n.ts`), so a new or cloned app has no type errors before its first build.
  Public environment variables need no values for it, and the values of the last build are kept.
- `wingfold check --types` works from a folder inside an app (`app/routes`).
- `$api.ts` of an app with a WebSocket (`+socket.ts`) has no type errors with TypeScript 7.

### Changed

- `wingfold check --types` reports a mistake in `app/wf.json` or `app/i18n/*.json` as an error (`KIT`).
- With a Rust server, a missing `$api.ts` or `$types` says to run `cargo build` once.

## [0.1.0] - 2026-12-23

- Initial release.
