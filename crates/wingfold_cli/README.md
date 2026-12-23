# wingfold_cli

The `wingfold` command (and its short alias `wf`): create apps, check, format and build `.wf` components, build and serve Wingfold Kit apps, convert Vue and React components, and run the language tools.

Part of [Wingfold](https://github.com/me-you/wingfold), an adaptive, compiler-first web framework.

```sh
cargo install wingfold_cli     # installs `wingfold` and `wf`
wingfold create my-app
```

Without Rust, the same command is on npm with prebuilt binaries: `npx @wingfold/cli create my-app`.

### Faster AVIF images on Intel and AMD CPUs

`wingfold kit build` makes AVIF files of your images. On Intel and AMD CPUs, the command above does that 1.1 to 1.6 times slower than the npm package's binary, with the same files as the result. With [nasm](https://nasm.us) installed, this is as fast:

```sh
cargo install wingfold_cli --features avif-asm
```

Converted images are kept for the next build, and the speed of your pages is the same either way. ARM (such as Apple silicon) is fast without it.

## Links

- [Wingfold on GitHub](https://github.com/me-you/wingfold)
- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))
- [API documentation](https://docs.rs/wingfold_cli)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
