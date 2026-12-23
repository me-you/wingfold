# wingfold_server

The runtime of a Wingfold Kit app with a Rust server: server rendering helpers (what `wingfold_rs`'s output calls), routes, actions and validation, sessions, caching, i18n, WebSocket and test helpers, on axum.

Part of [Wingfold](https://github.com/me-you/wingfold), an adaptive, compiler-first web framework.

```sh
wingfold create my-app --rust   # a Cargo project with wingfold_server and wingfold_build
cd my-app && cargo run
```

See "The Rust server" in the [guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md).

## Links

- [Wingfold on GitHub](https://github.com/me-you/wingfold)
- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))
- [API documentation](https://docs.rs/wingfold_server)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
