# wingfold_build

The build of a Wingfold Kit app with a Rust server, called from the app's `build.rs`: it builds the client and writes the Rust code of the routes and components.

Part of [Wingfold](https://github.com/me-you/wingfold), an adaptive, compiler-first web framework.

```sh
cargo add wingfold_server
cargo add --build wingfold_build
```

```rust
// build.rs
fn main() {
    wingfold_build::app("app").title("My app").build();
}
```

`wingfold create my-app --rust` makes a project set up this way.

The build also makes AVIF files of your images. On Intel and AMD CPUs, the `avif-asm` feature makes that faster (the files are the same); it needs [nasm](https://nasm.us) on the machine that builds: `cargo add --build wingfold_build --features avif-asm`.

## Links

- [Wingfold on GitHub](https://github.com/me-you/wingfold)
- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))
- [API documentation](https://docs.rs/wingfold_build)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
