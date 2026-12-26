# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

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
