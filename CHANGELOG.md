# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project follows [Semantic Versioning](https://semver.org/).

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
